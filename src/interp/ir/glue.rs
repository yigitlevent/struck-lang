//! What the native backend generates per type, here run over memory:
//! field offsets, variants, showing a value and destroying one
//! (04 §11.02).

use super::scalar;
use super::{Machine, Step, Stop};
use crate::ir::layout::{Shape, Tag};
use crate::ir::{Collection, FloatKind, IrType, TypeDefKind};

impl<'m> Machine<'m> {
    /// The fields of a value of type `ty`, or of its variant `variant`:
    /// each one's type and offset from the value's start.
    pub(super) fn fields(
        &mut self,
        ty: &IrType,
        variant: Option<u32>,
    ) -> Step<'m, Vec<(IrType, u64)>> {
        let layout = self.layout(ty)?;
        let fault = || Stop::Fault(format!("the fields of `{ty:?}`"));
        let types: Vec<IrType> = match (ty, variant) {
            (IrType::Tuple(elements), None) => elements.clone(),
            (IrType::Named(index), variant) => {
                match (&self.module.types[*index as usize].kind, variant) {
                    (TypeDefKind::Record(fields), None) => {
                        fields.iter().map(|f| f.ty.clone()).collect()
                    }
                    (TypeDefKind::Union(variants), Some(variant)) => variants
                        .get(variant as usize)
                        .ok_or_else(fault)?
                        .fields
                        .iter()
                        .map(|f| f.ty.clone())
                        .collect(),
                    _ => return Err(fault()),
                }
            }
            _ => return Err(fault()),
        };
        let offsets: Vec<u64> = match (&layout.shape, variant) {
            (Shape::Fields(offsets), None) => offsets.clone(),
            (Shape::Union(union), Some(variant)) => union.variants[variant as usize]
                .iter()
                .map(|offset| union.payload_offset + offset)
                .collect(),
            _ => return Err(fault()),
        };
        Ok(types.into_iter().zip(offsets).collect())
    }

    /// Which variant the union of type `ty` at `address` holds.
    pub(super) fn discriminant(&mut self, address: u64, ty: &IrType) -> Step<'m, u32> {
        let layout = self.layout(ty)?;
        let Shape::Union(union) = &layout.shape else {
            return Err(Stop::Fault(format!("the discriminant of `{ty:?}`")));
        };
        Ok(match &union.tag {
            Tag::None => 0,
            Tag::Int { kind, codes } => {
                let bytes = self.memory.read(address, u64::from(kind.bits() / 8))?;
                match codes {
                    None => scalar::unsigned(bytes, kind.bits()) as u32,
                    Some(codes) => {
                        let tag = scalar::int(bytes, *kind);
                        // The last variant with the code, as the
                        // backend's chain of selects picks it.
                        codes
                            .iter()
                            .enumerate()
                            .rev()
                            .find(|(_, code)| {
                                scalar::int(&scalar::int_bytes(**code, *kind), *kind) == tag
                            })
                            .map_or(0, |(at, _)| at as u32)
                    }
                }
            }
            Tag::Niche {
                offset,
                empty,
                full,
            } => {
                if self.memory.word(address + offset)? == 0 {
                    *empty
                } else {
                    *full
                }
            }
        })
    }

    /// Writes which variant the union of type `ty` at `address` holds.
    pub(super) fn set_variant(&mut self, address: u64, ty: &IrType, variant: u32) -> Step<'m, ()> {
        let layout = self.layout(ty)?;
        let Shape::Union(union) = &layout.shape else {
            return Err(Stop::Fault(format!("a variant of `{ty:?}`")));
        };
        match &union.tag {
            Tag::None => {}
            Tag::Int { kind, codes } => {
                let value = match codes {
                    Some(codes) => codes[variant as usize],
                    None => i128::from(variant),
                };
                self.memory
                    .write(address, &scalar::int_bytes(value, *kind))?;
            }
            Tag::Niche { offset, empty, .. } => {
                if variant == *empty {
                    self.memory.set_word(address + offset, 0)?;
                }
            }
        }
        Ok(())
    }

    fn text_out(&mut self, text: &str) {
        self.out.extend_from_slice(text.as_bytes());
    }

    /// `struck_w_str`: text shown quoted.
    pub(super) fn write_str(&mut self, bytes: &[u8]) {
        self.out
            .extend_from_slice(format!("\u{1}s{}:", bytes.len()).as_bytes());
        self.out.extend_from_slice(bytes);
    }

    /// The buffer, count and capacity of the collection at `address`, and
    /// its element type.
    fn collection_parts(&mut self, address: u64, ty: &IrType) -> Step<'m, (u64, u64, u64, IrType)> {
        let fields = self.fields(ty, None)?;
        let [(IrType::Buffer(element) | IrType::ArenaBuffer(element), items), (_, count), (_, capacity)] =
            fields.as_slice()
        else {
            return Err(Stop::Fault(format!(
                "a collection `{ty:?}` isn't a buffer, a count and a capacity"
            )));
        };
        Ok((
            self.memory.word(address + items)?,
            self.memory.word(address + count)?,
            self.memory.word(address + capacity)?,
            (**element).clone(),
        ))
    }

    /// Writes the value of type `ty` at `address` as the interpreter shows
    /// it, through the writers.
    pub(super) fn show(&mut self, ty: &IrType, address: u64) -> Step<'m, ()> {
        match ty {
            IrType::Unit => self.text_out("unit"),
            IrType::Bool => {
                let value = self.memory.read(address, 1)?[0] & 1;
                self.text_out(if value == 1 { "true" } else { "false" });
            }
            IrType::Char => {
                let code = scalar::unsigned(self.memory.read(address, 4)?, 32);
                self.text_out(&format!("\u{1}c{code};"));
            }
            IrType::Int(kind) => {
                let bytes = self.memory.read(address, u64::from(kind.bits() / 8))?;
                let text = if kind.signed() {
                    scalar::int(bytes, *kind).to_string()
                } else {
                    scalar::unsigned(bytes, kind.bits()).to_string()
                };
                self.text_out(&text);
            }
            IrType::Float(FloatKind::F64) => {
                let bits = self.memory.word(address)?;
                self.text_out(&format!("\u{1}d{bits:016x}"));
            }
            IrType::Float(kind) => {
                let value = scalar::float(
                    self.memory.read(address, u64::from(kind.bits() / 8))?,
                    *kind,
                );
                let bits = (value as f32).to_bits();
                self.text_out(&format!("\u{1}f{bits:08x}"));
            }
            IrType::Ptr { target, .. } if **target == IrType::Str => {
                let fat = self.memory.read(address, 16)?.to_vec();
                let bytes = self.text(&fat)?;
                self.write_str(&bytes);
            }
            IrType::Ptr { target, .. } if target.is_sized() => {
                self.text_out("&");
                let pointee = self.memory.word(address)?;
                self.show(target, pointee)?;
            }
            IrType::Box(target) | IrType::ArenaBox(target) => {
                self.text_out("Box(");
                let pointee = self.memory.word(address)?;
                self.show(target, pointee)?;
                self.text_out(")");
            }
            IrType::Tuple(_) => {
                self.text_out("(");
                for (index, (field, offset)) in self.fields(ty, None)?.into_iter().enumerate() {
                    if index > 0 {
                        self.text_out(", ");
                    }
                    self.show(&field, address + offset)?;
                }
                self.text_out(")");
            }
            IrType::Named(index) => self.show_named(ty, *index, address)?,
            other => {
                return Err(Stop::Fault(format!("showing a value of `{other:?}`")));
            }
        }
        Ok(())
    }

    fn show_named(&mut self, ty: &IrType, index: u32, address: u64) -> Step<'m, ()> {
        let def = &self.module.types[index as usize];
        match def.collection {
            Some(Collection::Arena) => self.text_out("Arena"),
            Some(Collection::Text) => {
                let (items, count, _, _) = self.collection_parts(address, ty)?;
                let bytes = self.memory.read(items, count)?.to_vec();
                self.write_str(&bytes);
            }
            Some(Collection::Handle) => {
                self.text_out("Handle(");
                for (at, (field, offset)) in self.fields(ty, None)?.into_iter().enumerate() {
                    if at > 0 {
                        self.text_out(", ");
                    }
                    self.show(&field, address + offset)?;
                }
                self.text_out(")");
            }
            Some(Collection::Table(row)) => self.show_table(ty, row, address)?,
            Some(Collection::List) => {
                let (items, count, _, element) = self.collection_parts(address, ty)?;
                let size = self.layout(&element)?.size;
                self.text_out("[");
                for at in 0..count {
                    if at > 0 {
                        self.text_out(", ");
                    }
                    self.show(&element, items + at * size)?;
                }
                self.text_out("]");
            }
            None | Some(Collection::Cell) => {
                let name = crate::ir::shown_name(&def.name).to_owned();
                match &def.kind {
                    TypeDefKind::Record(fields) => {
                        let names: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
                        self.text_out(&name);
                        let fields = self.fields(ty, None)?;
                        self.show_fields(address, &names, fields)?;
                    }
                    TypeDefKind::Union(variants) => {
                        let which = self.discriminant(address, ty)?;
                        let Some(variant) = variants.get(which as usize) else {
                            return Ok(());
                        };
                        let names: Vec<String> =
                            variant.fields.iter().map(|f| f.name.clone()).collect();
                        self.text_out(&format!("{name}.{}", variant.name));
                        let fields = self.fields(ty, Some(which))?;
                        self.show_fields(address, &names, fields)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// ` { a: 1, b: 2 }`, or nothing for no fields.
    fn show_fields(
        &mut self,
        address: u64,
        names: &[String],
        fields: Vec<(IrType, u64)>,
    ) -> Step<'m, ()> {
        if fields.is_empty() {
            return Ok(());
        }
        self.text_out(" { ");
        for (index, ((ty, offset), name)) in fields.into_iter().zip(names).enumerate() {
            let separator = if index > 0 { ", " } else { "" };
            self.text_out(&format!("{separator}{name}: "));
            self.show(&ty, address + offset)?;
        }
        self.text_out(" }");
        Ok(())
    }

    /// `Table [P { a: 1 }, …]`: a flattened field's columns show as its
    /// record.
    fn show_table(&mut self, ty: &IrType, row: u32, address: u64) -> Step<'m, ()> {
        let fields = self.fields(ty, None)?;
        let memory = self.memory.word(address + fields[0].1)?;
        let count = self.memory.word(address + fields[1].1)?;
        let capacity = self.memory.word(address + fields[2].1)?;
        let module = self.module;
        let field_names: Vec<(String, IrType)> = match &module.types[row as usize].kind {
            TypeDefKind::Record(fields) => fields
                .iter()
                .map(|f| (f.name.clone(), f.ty.clone()))
                .collect(),
            TypeDefKind::Union(_) => Vec::new(),
        };
        let layout_columns = module.table_columns(row).unwrap_or_default();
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
                        return Err(Stop::Fault(
                            "a flattened field that isn't a record".to_owned(),
                        ));
                    };
                    let inner = &module.types[*inner as usize];
                    let subname = match &inner.kind {
                        TypeDefKind::Record(subfields) => subfields[sub as usize].name.clone(),
                        TypeDefKind::Union(_) => String::new(),
                    };
                    let before = if sub == 0 {
                        format!(
                            "{separator}{field}: {} {{ {subname}: ",
                            crate::ir::shown_name(&inner.name)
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
        let name = crate::ir::shown_name(&module.types[row as usize].name).to_owned();
        let columns = self.columns(row)?;
        let mut starts = Vec::new();
        for column in 0..columns.len() {
            starts.push(memory.wrapping_add(self.column_offset(row, column as u32, capacity)?));
        }
        self.text_out("Table [");
        for index in 0..count {
            if index > 0 {
                self.text_out(", ");
            }
            self.text_out(&name);
            if !columns.is_empty() {
                self.text_out(" { ");
            }
            for (((element, size, _), start), (before, after)) in
                columns.iter().zip(&starts).zip(&around)
            {
                self.text_out(before);
                self.show(element, start + index * size)?;
                self.text_out(after);
            }
            if !columns.is_empty() {
                self.text_out(" }");
            }
        }
        self.text_out("]");
        Ok(())
    }

    /// Destroys the value of type `ty` at `address`: its destructor,
    /// logged with the value, then its fields, last declared first
    /// (02 §06.05). A box drops its value, then frees it.
    pub(super) fn drop_value(&mut self, ty: &IrType, address: u64) -> Step<'m, ()> {
        match ty {
            // A box of a `dyn` value: its vtable's drop slot, then, in
            // `Global`, its memory with the vtable's size.
            IrType::Box(target) | IrType::ArenaBox(target) if !target.is_sized() => {
                let IrType::Dyn(index) = **target else {
                    return Err(Stop::Fault(format!("a box of `{target:?}`")));
                };
                let slots = self.module.dyns[index as usize].methods.len() as u64;
                let pointer = self.memory.word(address)?;
                let table = self.memory.word(address + 8)?;
                let drop = self.memory.word(table + slots * 8)?;
                self.call_address(drop, vec![pointer.to_le_bytes().to_vec()])?;
                if let IrType::Box(_) = ty {
                    let size = self.memory.word(table + (slots + 1) * 8)?;
                    self.free(pointer, size)?;
                }
                return Ok(());
            }
            IrType::Box(target) | IrType::ArenaBox(target) => {
                let pointer = self.memory.word(address)?;
                if self.needs_drop(target) {
                    self.drop_value(target, pointer)?;
                }
                // A box in an arena leaves its memory to the arena.
                if let IrType::Box(_) = ty {
                    let size = self.layout(target)?.size;
                    self.free(pointer, size)?;
                }
                return Ok(());
            }
            _ => {}
        }
        if let IrType::Named(index) = ty {
            let def = &self.module.types[*index as usize];
            match def.collection {
                Some(Collection::Arena) => return self.arena_free(address),
                Some(Collection::Table(row)) => return self.drop_table(ty, row, address),
                Some(Collection::Handle) => return Ok(()),
                Some(Collection::List | Collection::Text) => {
                    return self.drop_collection(ty, address)
                }
                Some(Collection::Cell) | None => {}
            }
            if let Some(destructor) = &def.drop {
                // The prelude's own destructors (`Rc`'s) are not logged.
                let prelude = format!("{}.", crate::project::PRELUDE_MODULE);
                if !def.name.starts_with(&prelude) {
                    self.begin(crate::runtime::ENTRY_DROP);
                    self.show(ty, address)?;
                    self.end();
                }
                let target = self.function_address(destructor)?;
                self.call_address(target, vec![address.to_le_bytes().to_vec()])?;
            }
        }
        let union = match ty {
            IrType::Named(index) => match &self.module.types[*index as usize].kind {
                TypeDefKind::Union(_) => true,
                TypeDefKind::Record(_) => false,
            },
            _ => false,
        };
        let fields = if union {
            let which = self.discriminant(address, ty)?;
            self.fields(ty, Some(which))?
        } else {
            self.fields(ty, None)?
        };
        for (field, offset) in fields.into_iter().rev() {
            if self.needs_drop(&field) {
                self.drop_value(&field, address + offset)?;
            }
        }
        Ok(())
    }

    /// Drops a collection's elements, last first, then frees its buffer,
    /// unless an arena holds it.
    fn drop_collection(&mut self, ty: &IrType, address: u64) -> Step<'m, ()> {
        let in_arena = matches!(
            self.fields(ty, None)?.first(),
            Some((IrType::ArenaBuffer(_), _))
        );
        let (items, count, capacity, element) = self.collection_parts(address, ty)?;
        let size = self.layout(&element)?.size;
        if self.needs_drop(&element) {
            for at in (0..count).rev() {
                self.drop_value(&element, items + at * size)?;
            }
        }
        if in_arena {
            return Ok(());
        }
        self.free(items, capacity.wrapping_mul(size))
    }

    /// Drops a table's rows, column by column from the last and last row
    /// first within each (02 §07.04), frees its memory unless an arena
    /// holds it, then drops its handles.
    fn drop_table(&mut self, ty: &IrType, row: u32, address: u64) -> Step<'m, ()> {
        let fields = self.fields(ty, None)?;
        let [(memory_type, memory_at), (_, count_at), (_, capacity_at), rest @ ..] =
            fields.as_slice()
        else {
            return Err(Stop::Fault(format!("a table `{ty:?}` without its header")));
        };
        let in_arena = matches!(memory_type, IrType::ArenaBuffer(_));
        let memory = self.memory.word(address + memory_at)?;
        let count = self.memory.word(address + count_at)?;
        let capacity = self.memory.word(address + capacity_at)?;
        let columns = self.columns(row)?;
        for (column, (element, size, _)) in columns.iter().enumerate().rev() {
            if !self.needs_drop(element) {
                continue;
            }
            let items = memory.wrapping_add(self.column_offset(row, column as u32, capacity)?);
            for at in (0..count).rev() {
                self.drop_value(element, items + at * size)?;
            }
        }
        if !in_arena {
            self.table_resize(address + memory_at, None, 0, capacity, 0, row)?;
        }
        for (field, offset) in rest {
            if self.needs_drop(field) {
                self.drop_value(field, address + offset)?;
            }
        }
        Ok(())
    }
}
