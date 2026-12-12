//! Glue functions the compiler writes for a type: showing a value and
//! destroying one.

use super::{quote, shown_name, Body, Emitter, Glue, ENTRY_DROP};
use crate::ir::{FloatKind, IntKind, IrType, TypeDefKind};
use std::fmt::Write as _;

impl<'m> Emitter<'m> {
    /// The symbol of a generated routine, queued the first time.
    pub(super) fn glue_symbol(&mut self, kind: Glue, ty: &IrType) -> String {
        if let Some(symbol) = self.glue.get(&(kind, ty.clone())) {
            return symbol.clone();
        }
        let symbol = format!(
            "struck.{}.{}",
            if kind == Glue::Show { "show" } else { "drop" },
            self.glue.len()
        );
        self.glue.insert((kind, ty.clone()), symbol.clone());
        self.pending.push_back((kind, ty.clone(), symbol.clone()));
        symbol
    }

    /// Drops a table's rows, column by column from the last and last row
    /// first within each (02 §07.04), frees its memory unless an arena holds
    /// it, then drops its handles.
    pub(super) fn drop_table(
        &mut self,
        body: &mut Body,
        base: &str,
        ty: &IrType,
        row: u32,
    ) -> Result<(), String> {
        let fields = self.fields(ty, None)?;
        let [(memory_type, memory_at), (_, count_at), (_, capacity_at), rest @ ..] =
            fields.as_slice()
        else {
            return Err(format!("a table `{ty:?}` without its header"));
        };
        let in_arena = matches!(memory_type, IrType::ArenaBuffer(_));
        let memory_field = body.offset(base, *memory_at);
        let memory = body.value(format!("load ptr, ptr {memory_field}"));
        let at = body.offset(base, *count_at);
        let count = body.value(format!("load i64, ptr {at}"));
        let at = body.offset(base, *capacity_at);
        let capacity = body.value(format!("load i64, ptr {at}"));
        let columns = self.columns(row)?;
        for (column, (element, _, _)) in columns.iter().enumerate().rev() {
            if !self.needs_drop(element) {
                continue;
            }
            let items = self.column_address(body, row, column as u32, &memory, &capacity)?;
            let drop = self.glue_symbol(Glue::Drop, element);
            self.each_element(
                body,
                &items,
                &count,
                element,
                true,
                &mut |_, body, at, _| {
                    body.line(format!("call void @{}(ptr {at})", quote(&drop)));
                },
            )?;
        }
        if !in_arena {
            let (layout, n) = self.table_layout(row)?;
            body.line(format!(
                "call void @struck_table_resize(ptr {memory_field}, ptr null, i64 0, i64 {capacity}, i64 0, ptr {layout}, i64 {n}, ptr null)"
            ));
        }
        for (field, offset) in rest {
            if self.needs_drop(field) {
                let at = body.offset(base, *offset);
                let symbol = self.glue_symbol(Glue::Drop, field);
                body.line(format!("call void @{}(ptr {at})", quote(&symbol)));
            }
        }
        Ok(())
    }

    /// Writes literal text.
    pub(super) fn text(&mut self, body: &mut Body, text: &str) {
        let name = self.bytes(text.as_bytes());
        body.line(format!(
            "call void @struck_w_bytes(ptr {name}, i64 {})",
            text.len()
        ));
    }

    /// `show` for `ty`: writes the value at its argument as the
    /// interpreter displays it.
    pub(super) fn show_glue(
        &mut self,
        ty: &IrType,
        symbol: &str,
        out: &mut String,
    ) -> Result<(), String> {
        let mut body = Body::default();
        let p = "%p";
        match ty {
            IrType::Unit => self.text(&mut body, "unit"),
            IrType::Bool => {
                let value = body.value(format!("load i1, ptr {p}"));
                let wide = body.value(format!("zext i1 {value} to i32"));
                body.line(format!("call void @struck_w_bool(i32 {wide})"));
            }
            IrType::Char => {
                let value = body.value(format!("load i32, ptr {p}"));
                body.line(format!("call void @struck_w_char(i32 {value})"));
            }
            IrType::Int(kind) => {
                let bits = kind.bits();
                let value = body.value(format!("load i{bits}, ptr {p}"));
                let wide = if bits == 128 {
                    value
                } else {
                    let how = if kind.signed() { "sext" } else { "zext" };
                    body.value(format!("{how} i{bits} {value} to i128"))
                };
                body.line(format!(
                    "call void @struck_w_int(i128 {wide}, i32 {})",
                    u8::from(kind.signed())
                ));
            }
            IrType::Float(FloatKind::F64) => {
                let value = body.value(format!("load double, ptr {p}"));
                body.line(format!("call void @struck_w_f64(double {value})"));
            }
            IrType::Float(FloatKind::F16) => {
                let half = body.value(format!("load half, ptr {p}"));
                let value = body.value(format!("fpext half {half} to float"));
                body.line(format!("call void @struck_w_f32(float {value})"));
            }
            IrType::Float(FloatKind::F32) => {
                let value = body.value(format!("load float, ptr {p}"));
                body.line(format!("call void @struck_w_f32(float {value})"));
            }
            IrType::Ptr { target, .. } if **target == IrType::Str => {
                let value = body.value(format!("load {{ ptr, i64 }}, ptr {p}"));
                let data = body.value(format!("extractvalue {{ ptr, i64 }} {value}, 0"));
                let length = body.value(format!("extractvalue {{ ptr, i64 }} {value}, 1"));
                body.line(format!("call void @struck_w_str(ptr {data}, i64 {length})"));
            }
            IrType::Ptr { target, .. } if target.is_sized() => {
                self.text(&mut body, "&");
                let pointee = body.value(format!("load ptr, ptr {p}"));
                let show = self.glue_symbol(Glue::Show, target);
                body.line(format!("call void @{}(ptr {pointee})", quote(&show)));
            }
            // As the interpreter shows one: `Box(1)`.
            IrType::Box(target) | IrType::ArenaBox(target) => {
                self.text(&mut body, "Box(");
                let pointee = body.value(format!("load ptr, ptr {p}"));
                let show = self.glue_symbol(Glue::Show, target);
                body.line(format!("call void @{}(ptr {pointee})", quote(&show)));
                self.text(&mut body, ")");
            }
            IrType::Tuple(_) => {
                self.text(&mut body, "(");
                for (index, (field, offset)) in self.fields(ty, None)?.into_iter().enumerate() {
                    if index > 0 {
                        self.text(&mut body, ", ");
                    }
                    self.show_field(&mut body, p, &field, offset);
                }
                self.text(&mut body, ")");
            }
            IrType::Named(index)
                if self.module.types[*index as usize].collection
                    == Some(crate::ir::Collection::Arena) =>
            {
                self.text(&mut body, "Arena");
            }
            IrType::Named(index)
                if self.module.types[*index as usize].collection
                    == Some(crate::ir::Collection::Text) =>
            {
                let (items, count, _, _) = self.collection_parts(&mut body, p, ty)?;
                body.line(format!("call void @struck_w_str(ptr {items}, i64 {count})"));
            }
            // As the interpreter shows a handle: `Handle(0, 1)`.
            IrType::Named(index)
                if self.module.types[*index as usize].collection
                    == Some(crate::ir::Collection::Handle) =>
            {
                self.text(&mut body, "Handle(");
                for (at, (field, offset)) in self.fields(ty, None)?.into_iter().enumerate() {
                    if at > 0 {
                        self.text(&mut body, ", ");
                    }
                    self.show_field(&mut body, p, &field, offset);
                }
                self.text(&mut body, ")");
            }
            // As the interpreter shows a table: `Table [P { a: 1 }, …]`.
            IrType::Named(index)
                if matches!(
                    self.module.types[*index as usize].collection,
                    Some(crate::ir::Collection::Table(_))
                ) =>
            {
                let Some(crate::ir::Collection::Table(row)) =
                    self.module.types[*index as usize].collection
                else {
                    unreachable!("matched above");
                };
                let fields = self.fields(ty, None)?;
                let at = body.offset(p, fields[0].1);
                let memory = body.value(format!("load ptr, ptr {at}"));
                let at = body.offset(p, fields[1].1);
                let count = body.value(format!("load i64, ptr {at}"));
                let at = body.offset(p, fields[2].1);
                let capacity = body.value(format!("load i64, ptr {at}"));
                // The text before and after each column's element: a
                // flattened field's columns show as its record.
                let field_names: Vec<(String, IrType)> = match &self.module.types[row as usize].kind
                {
                    TypeDefKind::Record(fields) => fields
                        .iter()
                        .map(|f| (f.name.clone(), f.ty.clone()))
                        .collect(),
                    TypeDefKind::Union(_) => Vec::new(),
                };
                let layout_columns = self.module.table_columns(row).unwrap_or_default();
                let mut around: Vec<(String, String)> = Vec::new();
                for (j, column) in layout_columns.iter().enumerate() {
                    let separator = if j > 0 { ", " } else { "" };
                    let (field, field_type) = &field_names[column.field as usize];
                    let last_of_field = layout_columns
                        .get(j + 1)
                        .is_none_or(|next| next.field != column.field);
                    let (before, after) = match column.sub {
                        None => (format!("{separator}{field}: "), String::new()),
                        Some(sub) => {
                            let IrType::Named(inner) = field_type else {
                                return Err("a flattened field that isn't a record".to_owned());
                            };
                            let inner = &self.module.types[*inner as usize];
                            let subname = match &inner.kind {
                                TypeDefKind::Record(subfields) => {
                                    subfields[sub as usize].name.clone()
                                }
                                TypeDefKind::Union(_) => String::new(),
                            };
                            let before = if sub == 0 {
                                format!(
                                    "{separator}{field}: {} {{ {subname}: ",
                                    shown_name(&inner.name)
                                )
                            } else {
                                format!(", {subname}: ")
                            };
                            (
                                before,
                                if last_of_field {
                                    " }".to_owned()
                                } else {
                                    String::new()
                                },
                            )
                        }
                    };
                    around.push((before, after));
                }
                let name = shown_name(&self.module.types[row as usize].name).to_owned();
                let columns = self.columns(row)?;
                let mut starts = Vec::new();
                for column in 0..columns.len() {
                    starts.push(self.column_address(
                        &mut body,
                        row,
                        column as u32,
                        &memory,
                        &capacity,
                    )?);
                }
                self.text(&mut body, "Table [");
                let unit = IrType::Unit;
                self.each_element(
                    &mut body,
                    &memory,
                    &count,
                    &unit,
                    false,
                    &mut |this, body, _, index| {
                        let (first, comma, next) =
                            (body.fresh("first"), body.fresh("comma"), body.fresh("item"));
                        let is_first = body.value(format!("icmp eq i64 {index}, 0"));
                        body.line(format!("br i1 {is_first}, label %{first}, label %{comma}"));
                        body.label(&comma);
                        this.text(body, ", ");
                        body.line(format!("br label %{next}"));
                        body.label(&first);
                        body.line(format!("br label %{next}"));
                        body.label(&next);
                        this.text(body, &name);
                        if !columns.is_empty() {
                            this.text(body, " { ");
                        }
                        for (((element, size, _), start), (before, after)) in
                            columns.iter().zip(&starts).zip(&around)
                        {
                            this.text(body, before);
                            let at = body.value(format!(
                                "getelementptr inbounds [{size} x i8], ptr {start}, i64 {index}"
                            ));
                            let show = this.glue_symbol(Glue::Show, element);
                            body.line(format!("call void @{}(ptr {at})", quote(&show)));
                            if !after.is_empty() {
                                this.text(body, after);
                            }
                        }
                        if !columns.is_empty() {
                            this.text(body, " }");
                        }
                    },
                )?;
                self.text(&mut body, "]");
            }
            // As the interpreter shows a `Vec`: `[1, 2]`.
            IrType::Named(index)
                if self.module.types[*index as usize].collection
                    == Some(crate::ir::Collection::List) =>
            {
                let (items, count, _, element) = self.collection_parts(&mut body, p, ty)?;
                self.text(&mut body, "[");
                let show = self.glue_symbol(Glue::Show, &element);
                self.each_element(
                    &mut body,
                    &items,
                    &count,
                    &element,
                    false,
                    &mut |this, body, at, index| {
                        let (first, comma, next) =
                            (body.fresh("first"), body.fresh("comma"), body.fresh("item"));
                        let is_first = body.value(format!("icmp eq i64 {index}, 0"));
                        body.line(format!("br i1 {is_first}, label %{first}, label %{comma}"));
                        body.label(&comma);
                        this.text(body, ", ");
                        body.line(format!("br label %{next}"));
                        body.label(&first);
                        body.line(format!("br label %{next}"));
                        body.label(&next);
                        body.line(format!("call void @{}(ptr {at})", quote(&show)));
                    },
                )?;
                self.text(&mut body, "]");
            }
            IrType::Named(index) => {
                let def = &self.module.types[*index as usize];
                let name = shown_name(&def.name).to_owned();
                match &def.kind {
                    TypeDefKind::Record(fields) => {
                        let names: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
                        self.text(&mut body, &name);
                        let fields = self.fields(ty, None)?;
                        self.show_fields(&mut body, p, &names, fields);
                    }
                    TypeDefKind::Union(variants) => {
                        let variants: Vec<(String, Vec<String>)> = variants
                            .iter()
                            .map(|v| {
                                (
                                    v.name.clone(),
                                    v.fields.iter().map(|f| f.name.clone()).collect(),
                                )
                            })
                            .collect();
                        let which = self.discriminant(&mut body, p, ty)?;
                        let done = body.fresh("done");
                        let labels: Vec<String> =
                            variants.iter().map(|_| body.fresh("v")).collect();
                        let cases: Vec<String> = labels
                            .iter()
                            .enumerate()
                            .map(|(at, label)| format!("i32 {at}, label %{label}"))
                            .collect();
                        body.line(format!(
                            "switch i32 {which}, label %{done} [ {} ]",
                            cases.join(" ")
                        ));
                        for (at, ((variant, names), label)) in
                            variants.into_iter().zip(labels).enumerate()
                        {
                            body.label(&label);
                            self.text(&mut body, &format!("{name}.{variant}"));
                            let fields = self.fields(ty, Some(at as u32))?;
                            self.show_fields(&mut body, p, &names, fields);
                            body.line(format!("br label %{done}"));
                        }
                        body.label(&done);
                    }
                }
            }
            other => {
                return Err(format!(
                    "showing a value of `{other:?}` (not in the native backend yet)"
                ))
            }
        }
        body.line("ret void");
        let _ = writeln!(
            out,
            "define internal void @{}(ptr %p) {{\nstart:",
            quote(symbol)
        );
        for alloca in &body.allocas {
            let _ = writeln!(out, "  {alloca}");
        }
        out.push_str(&body.out);
        out.push_str("}\n");
        Ok(())
    }

    pub(super) fn show_field(&mut self, body: &mut Body, base: &str, ty: &IrType, offset: u64) {
        let at = body.offset(base, offset);
        let show = self.glue_symbol(Glue::Show, ty);
        body.line(format!("call void @{}(ptr {at})", quote(&show)));
    }

    /// ` { a: 1, b: 2 }`, or nothing for no fields.
    pub(super) fn show_fields(
        &mut self,
        body: &mut Body,
        base: &str,
        names: &[String],
        fields: Vec<(IrType, u64)>,
    ) {
        if fields.is_empty() {
            return;
        }
        self.text(body, " { ");
        for (index, ((ty, offset), name)) in fields.into_iter().zip(names).enumerate() {
            let separator = if index > 0 { ", " } else { "" };
            self.text(body, &format!("{separator}{name}: "));
            self.show_field(body, base, &ty, offset);
        }
        self.text(body, " }");
    }

    /// `drop` for `ty`: its destructor, logged with the value, then its
    /// fields, last declared first (02 §06.05). A box drops its value,
    /// then frees it.
    pub(super) fn drop_glue(
        &mut self,
        ty: &IrType,
        symbol: &str,
        out: &mut String,
    ) -> Result<(), String> {
        let mut body = Body::default();
        let p = "%p";
        // A box of a `dyn` value: its vtable's drop slot, then, in
        // `Global`, `struck_free` with the vtable's size and alignment.
        if let (IrType::Box(target) | IrType::ArenaBox(target), true) = (
            ty,
            matches!(ty, IrType::Box(t) | IrType::ArenaBox(t) if !t.is_sized()),
        ) {
            let IrType::Dyn(index) = **target else {
                return Err(format!("a box of `{target:?}`"));
            };
            let slots = self.module.dyns[index as usize].methods.len();
            let fat = body.value(format!("load {{ ptr, ptr }}, ptr {p}"));
            let pointer = body.value(format!("extractvalue {{ ptr, ptr }} {fat}, 0"));
            let table = body.value(format!("extractvalue {{ ptr, ptr }} {fat}, 1"));
            let slot = body.value(format!(
                "getelementptr inbounds ptr, ptr {table}, i64 {slots}"
            ));
            let drop = body.value(format!("load ptr, ptr {slot}"));
            body.line(format!("call void {drop}(ptr {pointer})"));
            if let IrType::Box(_) = ty {
                let at = body.value(format!(
                    "getelementptr inbounds ptr, ptr {table}, i64 {}",
                    slots + 1
                ));
                let size = body.value(format!("load i64, ptr {at}"));
                let at = body.value(format!(
                    "getelementptr inbounds ptr, ptr {table}, i64 {}",
                    slots + 2
                ));
                let align = body.value(format!("load i64, ptr {at}"));
                body.line(format!(
                    "call void @struck_free(ptr {pointer}, i64 {size}, i64 {align})"
                ));
            }
        } else if let IrType::Box(target) | IrType::ArenaBox(target) = ty {
            let pointer = body.value(format!("load ptr, ptr {p}"));
            if self.needs_drop(target) {
                let drop = self.glue_symbol(Glue::Drop, target);
                body.line(format!("call void @{}(ptr {pointer})", quote(&drop)));
            }
            // A box in an arena leaves its memory to the arena.
            if let IrType::Box(_) = ty {
                let layout = self.layout(target)?;
                body.line(format!(
                    "call void @struck_free(ptr {pointer}, i64 {}, i64 {})",
                    layout.size, layout.align
                ));
            }
        }
        if let IrType::Named(index) = ty {
            let collection = self.module.types[*index as usize]
                .collection
                .filter(|collection| *collection != crate::ir::Collection::Cell);
            if let Some(collection) = collection {
                match collection {
                    crate::ir::Collection::Arena => {
                        body.line(format!("call void @struck_arena_free(ptr {p})"));
                    }
                    crate::ir::Collection::Handles => {
                        body.line(format!("call void @struck_handles_free(ptr {p})"));
                    }
                    crate::ir::Collection::Table(row) => self.drop_table(&mut body, p, ty, row)?,
                    crate::ir::Collection::Handle => {}
                    _ => self.drop_collection(&mut body, p, ty)?,
                }
                body.line("ret void");
                let _ = writeln!(
                    out,
                    "define internal void @{}(ptr %p) {{\nstart:",
                    quote(symbol)
                );
                for alloca in &body.allocas {
                    let _ = writeln!(out, "  {alloca}");
                }
                out.push_str(&body.out);
                out.push_str("}\n");
                return Ok(());
            }
            if let Some(destructor) = self.module.types[*index as usize].drop.clone() {
                // The prelude's own destructors (`Rc`'s) are not logged, as
                // a collection's destruction isn't.
                let prelude = format!("{}.", crate::project::PRELUDE_MODULE);
                if !self.module.types[*index as usize]
                    .name
                    .starts_with(&prelude)
                {
                    let show = self.glue_symbol(Glue::Show, ty);
                    body.line(format!("call void @struck_w_begin(i32 {ENTRY_DROP})"));
                    body.line(format!("call void @{}(ptr {p})", quote(&show)));
                    body.line("call void @struck_w_end()");
                }
                body.line(format!("call {{}} @{}(ptr {p})", quote(&destructor)));
            }
        }
        let union = match ty {
            IrType::Named(index) => match &self.module.types[*index as usize].kind {
                TypeDefKind::Union(variants) => Some(variants.len()),
                TypeDefKind::Record(_) => None,
            },
            _ => None,
        };
        match union {
            None if matches!(ty, IrType::Box(_) | IrType::ArenaBox(_)) => {}
            None => {
                let fields = self.fields(ty, None)?;
                self.drop_fields(&mut body, p, fields);
            }
            Some(count) => {
                let which = self.discriminant(&mut body, p, ty)?;
                let done = body.fresh("done");
                let labels: Vec<String> = (0..count).map(|_| body.fresh("v")).collect();
                let cases: Vec<String> = labels
                    .iter()
                    .enumerate()
                    .map(|(at, label)| format!("i32 {at}, label %{label}"))
                    .collect();
                body.line(format!(
                    "switch i32 {which}, label %{done} [ {} ]",
                    cases.join(" ")
                ));
                for (at, label) in labels.into_iter().enumerate() {
                    body.label(&label);
                    let fields = self.fields(ty, Some(at as u32))?;
                    self.drop_fields(&mut body, p, fields);
                    body.line(format!("br label %{done}"));
                }
                body.label(&done);
            }
        }
        body.line("ret void");
        let _ = writeln!(
            out,
            "define internal void @{}(ptr %p) {{\nstart:",
            quote(symbol)
        );
        out.push_str(&body.out);
        out.push_str("}\n");
        Ok(())
    }

    /// A collection's buffer, count and capacity, loaded from `base`, and
    /// its element type.
    pub(super) fn collection_parts(
        &mut self,
        body: &mut Body,
        base: &str,
        ty: &IrType,
    ) -> Result<(String, String, String, IrType), String> {
        let fields = self.fields(ty, None)?;
        let [(IrType::Buffer(element) | IrType::ArenaBuffer(element), items), (_, count), (_, capacity)] =
            fields.as_slice()
        else {
            return Err(format!(
                "a collection `{ty:?}` isn't a buffer, a count and a capacity"
            ));
        };
        let element = (**element).clone();
        let at = body.offset(base, *items);
        let items = body.value(format!("load ptr, ptr {at}"));
        let at = body.offset(base, *count);
        let count = body.value(format!("load i64, ptr {at}"));
        let at = body.offset(base, *capacity);
        let capacity = body.value(format!("load i64, ptr {at}"));
        Ok((items, count, capacity, element))
    }

    /// A loop over a collection's elements, last first when `backward`:
    /// `each` gets the body and the element's address.
    pub(super) fn each_element(
        &mut self,
        body: &mut Body,
        items: &str,
        count: &str,
        element: &IrType,
        backward: bool,
        each: &mut dyn FnMut(&mut Self, &mut Body, &str, &str),
    ) -> Result<(), String> {
        let size = self.layout(element)?.size;
        let counter = body.alloca(&self.layout(&IrType::Int(IntKind::Usize))?);
        let (head, step, done) = (body.fresh("head"), body.fresh("step"), body.fresh("done"));
        body.line(format!("store i64 0, ptr {counter}"));
        body.line(format!("br label %{head}"));
        body.label(&head);
        let at = body.value(format!("load i64, ptr {counter}"));
        let more = body.value(format!("icmp ult i64 {at}, {count}"));
        body.line(format!("br i1 {more}, label %{step}, label %{done}"));
        body.label(&step);
        let index = if backward {
            let last = body.value(format!("sub i64 {count}, 1"));
            body.value(format!("sub i64 {last}, {at}"))
        } else {
            at.clone()
        };
        let address = body.value(format!(
            "getelementptr inbounds [{size} x i8], ptr {items}, i64 {index}"
        ));
        each(self, body, &address, &at);
        let next = body.value(format!("add i64 {at}, 1"));
        body.line(format!("store i64 {next}, ptr {counter}"));
        body.line(format!("br label %{head}"));
        body.label(&done);
        Ok(())
    }

    /// Drops a collection's elements, last first, then frees its buffer,
    /// unless an arena holds it.
    pub(super) fn drop_collection(
        &mut self,
        body: &mut Body,
        base: &str,
        ty: &IrType,
    ) -> Result<(), String> {
        let in_arena = matches!(
            self.fields(ty, None)?.first(),
            Some((IrType::ArenaBuffer(_), _))
        );
        let (items, count, capacity, element) = self.collection_parts(body, base, ty)?;
        if self.needs_drop(&element) {
            let drop = self.glue_symbol(Glue::Drop, &element);
            self.each_element(
                body,
                &items,
                &count,
                &element,
                true,
                &mut |_, body, at, _| {
                    body.line(format!("call void @{}(ptr {at})", quote(&drop)));
                },
            )?;
        }
        if in_arena {
            return Ok(());
        }
        let layout = self.layout(&element)?;
        let bytes = body.value(format!("mul i64 {capacity}, {}", layout.size));
        body.line(format!(
            "call void @struck_free(ptr {items}, i64 {bytes}, i64 {})",
            layout.align.max(1)
        ));
        Ok(())
    }

    pub(super) fn drop_fields(&mut self, body: &mut Body, base: &str, fields: Vec<(IrType, u64)>) {
        for (ty, offset) in fields.into_iter().rev() {
            if self.needs_drop(&ty) {
                let at = body.offset(base, offset);
                let symbol = self.glue_symbol(Glue::Drop, &ty);
                body.line(format!("call void @{}(ptr {at})", quote(&symbol)));
            }
        }
    }
}
