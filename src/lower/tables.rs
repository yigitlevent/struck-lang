//! Tables in lowering (02 §07.01–§07.04): the IR
//! types of `Table<T>`, its row views and handles, the compiler-known
//! `RawTable` and `RawHandles` operations the prelude's `Table` bodies are
//! written over, `Table.row`/`rowMut` with their bounds check, and column
//! and row field places.
//!
//! A table is one allocation: column `j` of the row record's fields starts
//! where column `j - 1`'s `capacity` slots end, rounded up to its
//! alignment (the IR's `column`). A row view is the table's memory, its
//! capacity and the row's index.

use super::{FnLowerer, Lowered, Lowerer, Value};
use crate::ast::Expression;
use crate::ir::{
    self, AggregateKind, BinOp, CastKind, CmpOp, Collection, Constant, IntKind, IrType, Loc,
    Operand, Place, Projection, Rvalue, StatementKind, TerminatorKind, TypeDefKind,
};
use crate::project::{HandlesOp, TableOp};
use crate::resolver::{SymbolKey, SymbolKind};
use crate::source::Span;
use crate::typecheck::Type;

const USIZE: IrType = IrType::Int(IntKind::Usize);
const U32: IrType = IrType::Int(IntKind::U32);

impl Lowerer<'_> {
    /// The IR record of a row view, `Row<T>` or `RowMut<T>`: the table's
    /// memory, its capacity and the row's index. `None` for another type.
    pub(super) fn row_view_type(
        &mut self,
        key: &SymbolKey,
        arguments: &[Type],
    ) -> Option<Result<IrType, String>> {
        let mutable = crate::typecheck::is_prelude_type(key, "RowMut");
        if !mutable && !crate::typecheck::is_prelude_type(key, "Row") {
            return None;
        }
        let source = Type::Named(key.clone(), arguments.to_vec());
        if let Some(index) = self.type_ids.get(&source) {
            return Some(Ok(IrType::Named(*index)));
        }
        Some((|| {
            let row = arguments.first().ok_or("a row view without its row")?;
            let row = match row {
                Type::Named(variant, _) if variant.kind == SymbolKind::Variant => {
                    self.variant_row(variant)?
                }
                row => match self.ir_type(row)? {
                    IrType::Named(row)
                        if matches!(
                            self.module.types[row as usize].kind,
                            TypeDefKind::Record(_)
                        ) =>
                    {
                        row
                    }
                    _ => return Err("a row view whose row type isn't a record".to_owned()),
                },
            };
            let label = self.type_label(&source);
            let index = self.module.types.len() as u32;
            self.type_ids.insert(source, index);
            let field = |name: &str, ty: IrType| ir::Field {
                name: name.to_owned(),
                ty,
            };
            self.module.types.push(ir::TypeDef {
                name: format!("core.{label}"),
                repr: ir::Repr::Default,
                align: None,
                flatten: Vec::new(),
                kind: TypeDefKind::Record(vec![
                    field(
                        "columns",
                        IrType::Buffer(Box::new(IrType::Int(IntKind::U8))),
                    ),
                    field("capacity", USIZE),
                    field("index", USIZE),
                ]),
                drop: None,
                collection: None,
            });
            if !mutable {
                self.copy_types.insert(index);
            }
            self.row_views.insert(index, row);
            Ok(IrType::Named(index))
        })())
    }

    /// `RawHandles<T>`'s IR type. A `@handles` table's is one record the
    /// runtime keeps, shared by every row type so that one runtime
    /// function takes any; another table's is a record of nothing. `None`
    /// for another type.
    pub(super) fn raw_handles_type(
        &mut self,
        key: &SymbolKey,
        arguments: &[Type],
    ) -> Option<Result<u32, String>> {
        if !crate::typecheck::is_prelude_type(key, "RawHandles") {
            return None;
        }
        let handles = match arguments.first() {
            Some(Type::Named(row, _)) => self
                .layout_table
                .records
                .get(row)
                .is_some_and(|entry| entry.handles),
            _ => false,
        };
        let source = Type::Named(
            key.clone(),
            if handles {
                Vec::new()
            } else {
                arguments.to_vec()
            },
        );
        if let Some(index) = self.type_ids.get(&source) {
            return Some(Ok(*index));
        }
        let index = self.module.types.len() as u32;
        self.type_ids.insert(source.clone(), index);
        let field = |name: &str, ty: IrType| ir::Field {
            name: name.to_owned(),
            ty,
        };
        let (name, fields, collection) = if handles {
            (
                "core.RawHandles".to_owned(),
                vec![
                    field("rows", USIZE),
                    field("slots", USIZE),
                    field("used", U32),
                    field("free", U32),
                ],
                Some(Collection::Handles),
            )
        } else {
            (
                format!("core.{}", self.type_label(&source)),
                Vec::new(),
                None,
            )
        };
        self.module.types.push(ir::TypeDef {
            name,
            repr: ir::Repr::Default,
            align: None,
            flatten: Vec::new(),
            kind: TypeDefKind::Record(fields),
            drop: None,
            collection,
        });
        Some(Ok(index))
    }

    /// The collection a prelude record is in IR: a table (with its row
    /// record) or a handle. `None` for another.
    pub(super) fn table_collection(
        &mut self,
        key: &SymbolKey,
        arguments: &[Type],
    ) -> Result<Option<Collection>, String> {
        if crate::typecheck::is_prelude_type(key, "Handle") {
            return Ok(Some(Collection::Handle));
        }
        if !crate::typecheck::is_prelude_type(key, "Table") {
            return Ok(None);
        }
        let row = arguments.first().ok_or("a table without its row type")?;
        if let Type::Named(variant, _) = row {
            if variant.kind == SymbolKind::Variant {
                return Ok(Some(Collection::Table(self.variant_row(variant)?)));
            }
        }
        match self.ir_type(row)? {
            IrType::Named(row)
                if matches!(self.module.types[row as usize].kind, TypeDefKind::Record(_)) =>
            {
                Ok(Some(Collection::Table(row)))
            }
            _ => Err("a table whose row type isn't a record".to_owned()),
        }
    }

    /// The row record of a sub-table of a table of a union: the fields of
    /// `variant`, flattened as its declaration says (02 §07.01). A value of
    /// the variant is its union's, so a row goes in and out of the
    /// columns through the union's variant.
    pub(super) fn variant_row(&mut self, variant: &SymbolKey) -> Result<u32, String> {
        if let Some(index) = self.variant_row_ids.get(variant) {
            return Ok(*index);
        }
        let union_key = Self::union_of(variant);
        let union = self.named(&union_key, &[])?;
        let (_, name) = variant
            .split_member()
            .ok_or("a variant without its union")?;
        let at = self
            .variant(&IrType::Named(union), name)
            .ok_or_else(|| format!("no variant `{name}` to lower"))?;
        let TypeDefKind::Union(variants) = &self.module.types[union as usize].kind else {
            return Err("a variant of a type that isn't a union".to_owned());
        };
        let fields = variants[at as usize].fields.clone();
        let flattened = self
            .layout_table
            .unions
            .get(&union_key)
            .and_then(|entry| entry.flattened.get(name))
            .cloned()
            .unwrap_or_default();
        let flatten = fields
            .iter()
            .enumerate()
            .filter(|(_, field)| flattened.contains(&field.name))
            .map(|(index, _)| index as u32)
            .collect();
        let index = self.module.types.len() as u32;
        self.module.types.push(ir::TypeDef {
            name: format!("{}.{name}", self.module.types[union as usize].name),
            repr: ir::Repr::Default,
            align: None,
            flatten,
            kind: TypeDefKind::Record(fields),
            drop: None,
            collection: None,
        });
        if self.copy_types.contains(&union) {
            self.copy_types.insert(index);
        }
        self.variant_row_ids.insert(variant.clone(), index);
        self.variant_rows.insert(index, (union, at));
        Ok(index)
    }

    /// `Table<Shape>` of the union `Shape`: a record of one sub-table per
    /// variant, `Table<Shape.Circle>` and so on, in declaration order (02
    /// §07.01). `None` for a table of anything else.
    pub(super) fn union_table_type(
        &mut self,
        key: &SymbolKey,
        arguments: &[Type],
    ) -> Result<Option<u32>, String> {
        if !crate::typecheck::is_prelude_type(key, "Table") {
            return Ok(None);
        }
        let Some(variants) = self.union_row_variants(arguments.first()) else {
            return Ok(None);
        };
        let Some(Type::Named(row, _)) = arguments.first() else {
            return Ok(None);
        };
        let row = row.clone();
        let source = Type::Named(key.clone(), arguments.to_vec());
        let index = self.module.types.len() as u32;
        self.type_ids.insert(source.clone(), index);
        let name = format!("core.{}", self.type_label(&source));
        self.module.types.push(ir::TypeDef {
            name: name.clone(),
            repr: ir::Repr::Default,
            align: None,
            flatten: Vec::new(),
            kind: TypeDefKind::Record(Vec::new()),
            drop: None,
            collection: None,
        });
        let mut fields = Vec::new();
        for variant in variants {
            let mut sub_arguments = arguments.to_vec();
            sub_arguments[0] = Type::Named(row.member(&variant, SymbolKind::Variant), Vec::new());
            let ty = self.ir_type(&Type::Named(key.clone(), sub_arguments))?;
            fields.push(ir::Field { name: variant, ty });
        }
        self.module.types[index as usize].kind = TypeDefKind::Record(fields);
        if let Ok(facts) = crate::layout::type_layout(&source, &self.layout_table) {
            let ours = crate::ir::layout::layout(&self.module, &IrType::Named(index))?;
            if ours.size != facts.size || ours.align != facts.alignment {
                return Err(format!(
                    "`{name}`: a layout the backend doesn't make yet ({} bytes aligned to {}, not {} aligned to {})",
                    facts.size, facts.alignment, ours.size, ours.align
                ));
            }
        }
        Ok(Some(index))
    }

    /// The variant names of `row` when it is a union a table keeps one
    /// sub-table per variant of (02 §07.01).
    pub(super) fn union_row_variants(&self, row: Option<&Type>) -> Option<Vec<String>> {
        let Some(Type::Named(row, row_arguments)) = row else {
            return None;
        };
        if row.kind != SymbolKind::Type || !row_arguments.is_empty() {
            return None;
        }
        match &self.checked.analysis.types.declared_shapes.get(row)?.body {
            crate::typecheck::ShapeBody::Union(variants) => {
                Some(variants.iter().map(|(name, _)| name.clone()).collect())
            }
            crate::typecheck::ShapeBody::Record(_) => None,
        }
    }

    /// The row record of a table type, if it is one.
    pub(super) fn table_row(&self, ty: &IrType) -> Option<u32> {
        match ty {
            IrType::Named(index) => match self.module.types.get(*index as usize)?.collection {
                Some(Collection::Table(row)) => Some(row),
                _ => None,
            },
            _ => None,
        }
    }

    /// The columns of a table of `row`: its fields, a flattened one as
    /// one column per subfield (02 §07.01).
    pub(super) fn table_columns(&self, row: u32) -> Vec<ir::TableColumn> {
        self.module.table_columns(row).unwrap_or_default()
    }

    /// The field types of a row record, in order.
    pub(super) fn row_fields(&self, row: u32) -> Vec<(String, IrType)> {
        match &self.module.types[row as usize].kind {
            TypeDefKind::Record(fields) => fields
                .iter()
                .map(|field| (field.name.clone(), field.ty.clone()))
                .collect(),
            TypeDefKind::Union(_) => Vec::new(),
        }
    }
}

impl<'a> FnLowerer<'_, 'a> {
    /// Each argument's value, in order; `None` when one diverged.
    fn values(&mut self, arguments: &'a [Expression]) -> Lowered<Option<Vec<Operand>>> {
        let mut values = Vec::new();
        for argument in arguments {
            let Some(value) = self.expression(argument)? else {
                return Ok(None);
            };
            values.push(value);
        }
        Ok(Some(values))
    }

    /// The table `pointer` (of type `&Table` or `&mut Table`) points to,
    /// as a place, and its row record.
    fn table_place(
        &mut self,
        pointer: Operand,
        pointer_type: IrType,
        span: Span,
    ) -> Lowered<(Place, u32)> {
        let loc = self.loc(span);
        let IrType::Ptr { target, .. } = &pointer_type else {
            return Err(self.error(span, "a table operation on a non-reference"));
        };
        let Some(row) = self.cx.table_row(target) else {
            return Err(self.error(span, "a table operation on a non-table"));
        };
        let holder = self.local(pointer_type, None);
        self.assign(Place::local(holder), Rvalue::Use(pointer), loc);
        let mut table = Place::local(holder);
        table.projections.push(Projection::Deref);
        Ok((table, row))
    }

    /// A field of a place.
    fn field_of(place: &Place, index: u32) -> Place {
        let mut field = place.clone();
        field.projections.push(Projection::Field(index));
        field
    }

    /// Column `column` of the table at `table`: a buffer of its elements.
    pub(super) fn column(&mut self, table: &Place, row: u32, column: u32, loc: Loc) -> Place {
        let element = self.cx.table_columns(row)[column as usize].ty.clone();
        let local = self.local(IrType::Buffer(Box::new(element)), None);
        self.assign(
            Place::local(local),
            Rvalue::Column {
                row,
                column,
                columns: Operand::Copy(Self::field_of(table, 0)),
                capacity: Operand::Copy(Self::field_of(table, 2)),
            },
            loc,
        );
        Place::local(local)
    }

    /// `base[_i]`.
    fn slot_at(base: &Place, index: u32) -> Place {
        let mut slot = base.clone();
        slot.projections.push(Projection::Index(index));
        slot
    }

    /// `RawTable.name(t, …)`: whole rows moved in and out of every column,
    /// the memory laid out again, rows destroyed. None checks an index.
    pub(super) fn raw_table(
        &mut self,
        call: &'a Expression,
        op: TableOp,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let Some(values) = self.values(arguments)? else {
            return Ok(None);
        };
        let mut values = values.into_iter();
        let Some(pointer) = values.next() else {
            return Err(self.error(call.span, "a `RawTable` operation without its table"));
        };
        let pointer_type = self.type_of(&arguments[0])?;
        let (table, row) = self.table_place(pointer, pointer_type, call.span)?;
        let columns = self.cx.table_columns(row);
        let unit = Some(Operand::Const(Constant::Unit));
        let mut next = |this: &Self| {
            values.next().ok_or_else(|| {
                this.error(call.span, "a `RawTable` operation without its arguments")
            })
        };
        match op {
            TableOp::Read => {
                let index = next(self)?;
                let index = self.usize_local(index, call.span);
                let operands = self.gather(row, loc, |this, column| {
                    let items = this.column(&table, row, column, loc);
                    Operand::Move(Self::slot_at(&items, index))
                });
                // A sub-table's row is its variant's value (02 §07.01).
                let (ty, kind) = match self.cx.variant_rows.get(&row) {
                    Some(&(union, variant)) => {
                        (IrType::Named(union), AggregateKind::Variant(union, variant))
                    }
                    None => (IrType::Named(row), AggregateKind::Record(row)),
                };
                Ok(Some(self.temp(ty, Rvalue::Aggregate(kind, operands), loc)))
            }
            TableOp::Write => {
                let index = next(self)?;
                let index = self.usize_local(index, call.span);
                let value = next(self)?;
                let variant_row = self.cx.variant_rows.get(&row).copied();
                let value_type = IrType::Named(variant_row.map_or(row, |(union, _)| union));
                let mut value = self.operand_place(value, value_type, loc);
                if let Some((_, variant)) = variant_row {
                    value.projections.push(Projection::Variant(variant));
                }
                for (column, part) in columns.iter().enumerate() {
                    let items = self.column(&table, row, column as u32, loc);
                    let mut field = Self::field_of(&value, part.field);
                    if let Some(sub) = part.sub {
                        field = Self::field_of(&field, sub);
                    }
                    self.assign(
                        Self::slot_at(&items, index),
                        Rvalue::Use(Operand::Move(field)),
                        loc,
                    );
                }
                Ok(unit)
            }
            TableOp::Shift => {
                let source = next(self)?;
                let source = self.usize_local(source, call.span);
                let target = next(self)?;
                let target = self.usize_local(target, call.span);
                let count = next(self)?;
                let count = self.usize_local(count, call.span);
                for column in 0..columns.len() as u32 {
                    let items = self.column(&table, row, column, loc);
                    self.statement_kind(
                        StatementKind::MoveSlots {
                            from: Self::slot_at(&items, source),
                            to: Self::slot_at(&items, target),
                            count: Operand::Copy(Place::local(count)),
                        },
                        loc,
                    );
                }
                Ok(unit)
            }
            TableOp::Resize | TableOp::TryResize => {
                let new = next(self)?;
                let ok = (op == TableOp::TryResize).then(|| self.local(IrType::Bool, None));
                self.statement_kind(
                    StatementKind::TableResize {
                        row,
                        columns: Self::field_of(&table, 0),
                        count: Operand::Copy(Self::field_of(&table, 1)),
                        old: Operand::Copy(Self::field_of(&table, 2)),
                        new,
                        ok: ok.map(Place::local),
                    },
                    loc,
                );
                Ok(match ok {
                    Some(ok) => Some(Operand::Copy(Place::local(ok))),
                    None => unit,
                })
            }
            // The first `n` rows: columns last first, rows last first
            // within each (02 §07.04).
            TableOp::Destroy => {
                let count = next(self)?;
                for (column, part) in columns.iter().enumerate().rev() {
                    if !self.cx.module.needs_drop(&part.ty) {
                        continue;
                    }
                    let items = self.column(&table, row, column as u32, loc);
                    let left = self.usize_local(count.clone(), call.span);
                    let header = self.new_block();
                    self.goto(header, loc);
                    self.switch_to(header);
                    let more = self.temp(
                        IrType::Bool,
                        Rvalue::Compare(
                            CmpOp::Gt,
                            Operand::Copy(Place::local(left)),
                            Operand::Const(Constant::Int(0, IntKind::Usize)),
                        ),
                        loc,
                    );
                    let inside = self.new_block();
                    let exit = self.new_block();
                    self.terminate(
                        TerminatorKind::Branch {
                            condition: more,
                            then: inside,
                            otherwise: exit,
                        },
                        loc,
                    );
                    self.switch_to(inside);
                    self.assign(
                        Place::local(left),
                        Rvalue::Binary(
                            BinOp::Sub,
                            Operand::Copy(Place::local(left)),
                            Operand::Const(Constant::Int(1, IntKind::Usize)),
                        ),
                        loc,
                    );
                    self.statement_kind(StatementKind::Drop(Self::slot_at(&items, left)), loc);
                    self.goto(header, loc);
                    self.switch_to(exit);
                }
                Ok(unit)
            }
            TableOp::CompareKey | TableOp::CompareRow => {
                let index = next(self)?;
                let index = self.usize_local(index, call.span);
                let other = next(self)?;
                let result =
                    self.compare_key(call, (&table, row, index), other, op, arguments, loc)?;
                Ok(Some(result))
            }
            TableOp::IsSorted => {
                let sorted = !self.sort_key_of(&arguments[0]).is_empty();
                Ok(Some(Operand::Const(Constant::Bool(sorted))))
            }
        }
    }

    /// The key columns of the table `table` (an expression whose type is
    /// a table or a reference to one), in order; none when it is not
    /// sorted (02 §07.02.06).
    fn sort_key_of(&self, table: &Expression) -> Vec<String> {
        let Some(row) = self.table_row_type(table) else {
            return Vec::new();
        };
        let Type::Named(key, _) = row else {
            return Vec::new();
        };
        self.cx
            .checked
            .analysis
            .types
            .sort_keys
            .get(&key)
            .cloned()
            .unwrap_or_default()
    }

    /// The row type of the table `table` names, in this instantiation.
    fn table_row_type(&self, table: &Expression) -> Option<Type> {
        let mut ty = self.checked_type(self.key(table.id))?;
        while let Type::Reference { target, .. } = ty {
            ty = *target;
        }
        match ty {
            Type::Named(key, mut arguments)
                if crate::typecheck::is_prelude_type(&key, "Table") && !arguments.is_empty() =>
            {
                Some(arguments.swap_remove(0))
            }
            _ => None,
        }
    }

    /// `RawTable.compareKey(t, i, prefix)` or `RawTable.compareRow(t, i,
    /// row)`: row `i`'s key columns, where they are, against the first
    /// columns of a key (a tuple, or one column's value alone) or against
    /// another row's (02 §07.02.06).
    fn compare_key(
        &mut self,
        call: &'a Expression,
        (table, row, index): (&Place, u32, u32),
        other: Operand,
        op: TableOp,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Operand> {
        let span = call.span;
        let Some(row_type) = self.table_row_type(&arguments[0]) else {
            return Err(self.error(span, "a key of a table with no row type"));
        };
        let key = self.sort_key_of(&arguments[0]);
        let parts = self.record_parts(&row_type);
        let other_type = self.type_of(&arguments[2])?;
        let other = match other_type {
            IrType::Ptr { .. } => {
                let holder = self.local(other_type, None);
                self.assign(Place::local(holder), Rvalue::Use(other), loc);
                let mut place = Place::local(holder);
                place.projections.push(Projection::Deref);
                place
            }
            ty => self.operand_place(other, ty, loc),
        };
        let mut prefix = self.checked_type(self.key(arguments[2].id));
        while let Some(Type::Reference { target, .. }) = prefix {
            prefix = Some(*target);
        }
        let columns = self.cx.table_columns(row);
        let mut pairs = Vec::new();
        for (position, name) in key.iter().enumerate() {
            let Some((_, field, ty)) = parts.iter().find(|(part, ..)| part == name) else {
                return Err(self.error(span, format!("no key column `{name}`")));
            };
            let theirs = if op == TableOp::CompareRow {
                Self::field_of(&other, *field)
            } else {
                match &prefix {
                    // A tuple prefix, unless the first column is itself a
                    // tuple and the prefix is that column's value.
                    Some(Type::Tuple(elements))
                        if !matches!(
                            parts.iter().find(|(part, ..)| *part == key[0]),
                            Some((_, _, Type::Tuple(_)))
                        ) =>
                    {
                        if position >= elements.len() {
                            break;
                        }
                        Self::field_of(&other, position as u32)
                    }
                    _ if position > 0 => break,
                    _ => other.clone(),
                }
            };
            let Some(column) = columns
                .iter()
                .position(|column| column.field == *field && column.sub.is_none())
            else {
                return Err(self.error(span, format!("no column for the key `{name}`")));
            };
            let items = self.column(table, row, column as u32, loc);
            pairs.push((Self::slot_at(&items, index), theirs, ty.clone()));
        }
        self.order_key(pairs, span, loc)
    }

    /// `Table.new`, `push`, `tryPush`, `len` and `clear` on a table of a
    /// union (02 §07.01): `new` makes each sub-table, a push switches on the
    /// row's variant and pushes to its sub-table, `len` adds the
    /// sub-tables' counts and `clear` clears each. `None` for a table of
    /// anything else.
    pub(super) fn union_table_call(
        &mut self,
        call: &'a Expression,
        table: &SymbolKey,
        name: &str,
        type_arguments: &[Type],
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Option<Value>> {
        let Some(variants) = self.cx.union_row_variants(type_arguments.first()) else {
            return Ok(None);
        };
        let Some(Type::Named(row, _)) = type_arguments.first() else {
            return Ok(None);
        };
        let row = row.clone();
        let sub_arguments = |variant: &str| {
            let mut sub = type_arguments.to_vec();
            sub[0] = Type::Named(row.member(variant, SymbolKind::Variant), Vec::new());
            sub
        };
        let Some((values, result)) = self.call_values(call, arguments)? else {
            return Ok(Some(None));
        };
        if name == "new" {
            let IrType::Named(record) = result else {
                return Err(self.error(call.span, "a table of a union that isn't a record"));
            };
            let mut operands = Vec::new();
            for (at, variant) in variants.iter().enumerate() {
                let symbol = self
                    .cx
                    .method_symbol(table, "new", &sub_arguments(variant))
                    .map_err(|error| self.at(call.span, error))?;
                let ty = self.cx.row_fields(record)[at].1.clone();
                let Some(value) = self.finish_call(ir::Callee::Direct(symbol), Vec::new(), ty, loc)
                else {
                    return Ok(Some(None));
                };
                operands.push(value);
            }
            let value = self.temp(
                IrType::Named(record),
                Rvalue::Aggregate(AggregateKind::Record(record), operands),
                loc,
            );
            return Ok(Some(Some(value)));
        }
        let mut values = values.into_iter();
        let Some((pointer, pointer_type)) = values.next() else {
            return Err(self.error(call.span, "a table operation without its table"));
        };
        let IrType::Ptr { mutable, .. } = pointer_type else {
            return Err(self.error(call.span, "a table operation on a non-reference"));
        };
        let holder = self.local(pointer_type, None);
        self.assign(Place::local(holder), Rvalue::Use(pointer), loc);
        let mut whole = Place::local(holder);
        whole.projections.push(Projection::Deref);
        let sub_table = |this: &mut Self, at: usize| {
            let place = Self::field_of(&whole, at as u32);
            let ty = this.place_type(&place);
            this.temp(
                IrType::ptr(mutable, ty),
                Rvalue::Ref { mutable, place },
                loc,
            )
        };
        if let Some((value, value_type)) = values.next() {
            // `push` and `tryPush`: the sub-table of the row's variant.
            let value = self.operand_place(value, value_type, loc);
            let tag = self.temp(U32, Rvalue::Discriminant(value.clone()), loc);
            let destination = match result {
                IrType::Unit => None,
                ref ty => Some(self.local(ty.clone(), None)),
            };
            let exit = self.new_block();
            let blocks: Vec<u32> = variants.iter().map(|_| self.new_block()).collect();
            let cases = blocks
                .iter()
                .enumerate()
                .map(|(at, block)| (at as i128, *block))
                .collect();
            self.terminate(
                TerminatorKind::Switch {
                    value: tag,
                    cases,
                    default: *blocks.last().expect("a union has a variant"),
                },
                loc,
            );
            for (at, variant) in variants.iter().enumerate() {
                self.switch_to(blocks[at]);
                let symbol = self
                    .cx
                    .method_symbol(table, name, &sub_arguments(variant))
                    .map_err(|error| self.at(call.span, error))?;
                let sub = sub_table(self, at);
                self.terminate(
                    TerminatorKind::Call {
                        callee: ir::Callee::Direct(symbol),
                        args: vec![sub, Operand::Move(value.clone())],
                        destination: destination.map(Place::local),
                        next: Some(exit),
                    },
                    loc,
                );
            }
            self.switch_to(exit);
            return Ok(Some(Some(match destination {
                Some(local) => self.hold(local),
                None => Operand::Const(Constant::Unit),
            })));
        }
        if name == "len" {
            let mut total = Operand::Const(Constant::Int(0, IntKind::Usize));
            for at in 0..variants.len() {
                let count = Self::field_of(&Self::field_of(&whole, at as u32), 1);
                total = self.temp(
                    USIZE,
                    Rvalue::Binary(BinOp::Add, total, Operand::Copy(count)),
                    loc,
                );
            }
            return Ok(Some(Some(total)));
        }
        // `clear`: each sub-table.
        for (at, variant) in variants.iter().enumerate() {
            let symbol = self
                .cx
                .method_symbol(table, name, &sub_arguments(variant))
                .map_err(|error| self.at(call.span, error))?;
            let sub = sub_table(self, at);
            if self
                .finish_call(ir::Callee::Direct(symbol), vec![sub], IrType::Unit, loc)
                .is_none()
            {
                return Ok(Some(None));
            }
        }
        Ok(Some(Some(Operand::Const(Constant::Unit))))
    }

    /// `RawHandles.name(h, …)`: the runtime's handle bookkeeping for a
    /// `@handles` table; nothing for another.
    pub(super) fn raw_handles(
        &mut self,
        call: &'a Expression,
        op: HandlesOp,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        if op == HandlesOp::Empty {
            let ty = self.type_of(call)?;
            let IrType::Named(index) = ty else {
                return Err(self.error(call.span, "`RawHandles.empty` that isn't a record"));
            };
            let fields = match &self.cx.module.types[index as usize].kind {
                TypeDefKind::Record(fields) => fields.clone(),
                TypeDefKind::Union(_) => Vec::new(),
            };
            let zeros = fields
                .iter()
                .map(|field| match field.ty {
                    IrType::Int(kind) => Operand::Const(Constant::Int(0, kind)),
                    _ => Operand::Const(Constant::Unit),
                })
                .collect();
            return Ok(Some(self.temp(
                ty,
                Rvalue::Aggregate(AggregateKind::Record(index), zeros),
                loc,
            )));
        }
        let Some(values) = self.values(arguments)? else {
            return Ok(None);
        };
        let pointer_type = self.type_of(&arguments[0])?;
        let handles = matches!(&pointer_type, IrType::Ptr { target, .. }
            if matches!(**target, IrType::Named(index)
                if self.cx.module.types[index as usize].collection == Some(Collection::Handles)));
        let unit = Some(Operand::Const(Constant::Unit));
        if !handles {
            return match op {
                HandlesOp::Find => Ok(Some(Operand::Const(Constant::Int(
                    i128::from(u64::MAX),
                    IntKind::Usize,
                )))),
                HandlesOp::Issue => {
                    Err(self.error(call.span, "a handle of a table without `@handles`"))
                }
                _ => Ok(unit),
            };
        }
        let mut values = values.into_iter();
        let pointer = values
            .next()
            .ok_or_else(|| self.error(call.span, "a `RawHandles` operation without its handles"))?;
        let mut args = vec![(pointer, pointer_type)];
        let symbol = match op {
            HandlesOp::Empty => {
                return Err(self.error(call.span, "`RawHandles.empty` lowered twice"))
            }
            HandlesOp::Push => "struck_handles_push",
            HandlesOp::Issue => "struck_handles_issue",
            HandlesOp::Find => "struck_handles_find",
            HandlesOp::InsertAt => "struck_handles_insert_at",
            HandlesOp::RemoveAt => "struck_handles_remove_at",
            HandlesOp::SwapRemoveAt => "struck_handles_swap_remove_at",
            HandlesOp::Permute => "struck_handles_permute",
            HandlesOp::Clear => "struck_handles_clear",
        };
        if op == HandlesOp::Find {
            // A handle crosses as its slot and generation.
            let handle = values
                .next()
                .ok_or_else(|| self.error(call.span, "`RawHandles.find` without a handle"))?;
            let handle_type = self.type_of(&arguments[1])?;
            let place = self.operand_place(handle, handle_type, loc);
            args.push((Operand::Copy(Self::field_of(&place, 0)), U32));
            args.push((Operand::Copy(Self::field_of(&place, 1)), U32));
            return Ok(Some(self.runtime_call(symbol, args, USIZE, loc)));
        }
        if op == HandlesOp::Permute {
            // The order crosses as its buffer's memory.
            let order = values
                .next()
                .ok_or_else(|| self.error(call.span, "`RawHandles.permute` without its order"))?;
            let order_type = self.type_of(&arguments[1])?;
            let holder = self.local(order_type, None);
            self.assign(Place::local(holder), Rvalue::Use(order), loc);
            let mut memory = Place::local(holder);
            memory.projections.push(Projection::Deref);
            args.push((Operand::Copy(memory), IrType::Buffer(Box::new(USIZE))));
        }
        args.extend(values.map(|value| (value, USIZE)));
        if op != HandlesOp::Issue {
            self.runtime_call(symbol, args, IrType::Unit, loc);
            return Ok(unit);
        }
        // The runtime gives the slot in the low half, the generation in
        // the high one.
        let u64 = IrType::Int(IntKind::U64);
        let both = self.runtime_call(symbol, args, u64.clone(), loc);
        let slot = self.temp(
            U32,
            Rvalue::Cast(CastKind::IntToInt, both.clone(), U32),
            loc,
        );
        let high = self.temp(
            u64,
            Rvalue::Binary(
                BinOp::Shr,
                both,
                Operand::Const(Constant::Int(32, IntKind::U64)),
            ),
            loc,
        );
        let generation = self.temp(U32, Rvalue::Cast(CastKind::IntToInt, high, U32), loc);
        let ty = self.type_of(call)?;
        let IrType::Named(index) = ty else {
            return Err(self.error(call.span, "a handle that isn't a record"));
        };
        Ok(Some(self.temp(
            ty,
            Rvalue::Aggregate(AggregateKind::Record(index), vec![slot, generation]),
            loc,
        )))
    }

    /// `Table.row(t, i)` and `Table.rowMut(t, i)`: a view of row `i`,
    /// after the interpreter's check (`i >= len` aborts at the call).
    pub(super) fn table_row(
        &mut self,
        call: &'a Expression,
        name: &str,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let Some((values, ty)) = self.call_values(call, arguments)? else {
            return Ok(None);
        };
        self.row_of(call.span, name, values, ty, loc)
    }

    /// The row view of `values` (a table and an index) after its check:
    /// the core of a call and of the operation named as a value (04
    /// §11.02.11).
    pub(super) fn row_of(
        &mut self,
        span: Span,
        name: &str,
        values: Vec<(Operand, IrType)>,
        ty: IrType,
        loc: Loc,
    ) -> Lowered<Value> {
        let [(pointer, pointer_type), (index, _)] = values.as_slice() else {
            return Err(self.error(span, format!("`Table.{name}` without its arguments")));
        };
        let (table, _) = self.table_place(pointer.clone(), pointer_type.clone(), span)?;
        let index = self.usize_local(index.clone(), span);
        self.check_bounds(index, Operand::Copy(Self::field_of(&table, 1)), true, span);
        let IrType::Named(view) = ty else {
            return Err(self.error(span, "a row view that isn't a record"));
        };
        let row = self.table_view(&table, view, index, loc);
        Ok(Some(self.temp(ty, row, loc)))
    }

    /// A view (`Row`/`RowMut` record `view`) of row `_index` of the table
    /// at `table`.
    pub(super) fn table_view(&mut self, table: &Place, view: u32, index: u32, _loc: Loc) -> Rvalue {
        let memory = self.memory_of(table);
        Rvalue::Aggregate(
            AggregateKind::Record(view),
            vec![
                memory,
                Operand::Copy(Self::field_of(table, 2)),
                Operand::Copy(Place::local(index)),
            ],
        )
    }

    /// A table's memory as a plain buffer: an arena's without its arena.
    fn memory_of(&mut self, table: &Place) -> Operand {
        let memory = Self::field_of(table, 0);
        match self.place_type(&memory) {
            IrType::ArenaBuffer(_) => Operand::Copy(Self::field_of(&memory, 0)),
            _ => Operand::Copy(memory),
        }
    }

    /// `t.f` on a table (a column: an unsized slice place over its rows)
    /// or `r.f` on a row view (the field's slot in its column). `None`
    /// for any other field.
    pub(super) fn table_field_place(
        &mut self,
        place: &Place,
        ty: &IrType,
        name: &str,
        column: bool,
        span: Span,
    ) -> Lowered<Option<(Place, IrType)>> {
        let loc = self.loc(span);
        if let (true, Some(row)) = (column, self.cx.table_row(ty)) {
            let columns = self.cx.table_columns(row);
            let Some(index) = columns
                .iter()
                .position(|column| column.sub.is_none() && column.name == name)
            else {
                return Err(self.error(span, format!("no column `{name}` to lower")));
            };
            let element = columns[index].ty.clone();
            return Ok(Some(self.column_slice(
                place,
                row,
                index as u32,
                element,
                span,
            )));
        }
        let IrType::Named(view) = ty else {
            return Ok(None);
        };
        let Some(row) = self.cx.row_views.get(view).copied() else {
            return Ok(None);
        };
        let columns = self.cx.table_columns(row);
        let Some(index) = columns
            .iter()
            .position(|column| column.sub.is_none() && column.name == name)
        else {
            return Err(self.error(span, format!("no row field `{name}` to lower")));
        };
        Ok(Some(self.view_slot(place, row, index as u32, loc)))
    }

    /// The slot of column `column` in the row a row view at `view` sees,
    /// and its element type.
    pub(super) fn view_slot(
        &mut self,
        view: &Place,
        row: u32,
        column: u32,
        loc: Loc,
    ) -> (Place, IrType) {
        let element = self.cx.table_columns(row)[column as usize].ty.clone();
        let items = self.local(IrType::Buffer(Box::new(element.clone())), None);
        self.assign(
            Place::local(items),
            Rvalue::Column {
                row,
                column,
                columns: Operand::Copy(Self::field_of(view, 0)),
                capacity: Operand::Copy(Self::field_of(view, 1)),
            },
            loc,
        );
        let at = self.local(USIZE, None);
        self.assign(
            Place::local(at),
            Rvalue::Use(Operand::Copy(Self::field_of(view, 2))),
            loc,
        );
        (Self::slot_at(&Place::local(items), at), element)
    }

    /// A row record's field values, from each column's (`element(this,
    /// column)`): a flattened field's record is put together from its
    /// subfields' columns.
    pub(super) fn gather(
        &mut self,
        row: u32,
        loc: Loc,
        mut element: impl FnMut(&mut Self, u32) -> Operand,
    ) -> Vec<Operand> {
        let columns = self.cx.table_columns(row);
        let fields = self.cx.row_fields(row);
        let mut operands = Vec::new();
        for (field, (_, ty)) in fields.iter().enumerate() {
            let parts: Vec<Operand> = columns
                .iter()
                .enumerate()
                .filter(|(_, column)| column.field == field as u32)
                .map(|(index, _)| index as u32)
                .collect::<Vec<u32>>()
                .into_iter()
                .map(|index| element(self, index))
                .collect();
            let flattened = self.cx.module.types[row as usize]
                .flatten
                .contains(&(field as u32));
            match (flattened, ty) {
                (true, IrType::Named(record)) => {
                    let local = self.local(ty.clone(), None);
                    self.assign(
                        Place::local(local),
                        Rvalue::Aggregate(AggregateKind::Record(*record), parts),
                        loc,
                    );
                    operands.push(Operand::Move(Place::local(local)));
                }
                _ => operands.extend(parts),
            }
        }
        operands
    }
}

/// `arguments` of the type `key`, each variant type in them its union's
/// (`AllocError<Shape.Circle>` is `AllocError<Shape>`), except a table
/// type's row, which keeps its variant: a sub-table's row record is the
/// variant's fields (02 §07.01).
pub(super) fn variants_as_unions(key: &SymbolKey, arguments: &[Type]) -> Vec<Type> {
    const ROW_TYPES: [&str; 5] = ["Table", "Row", "RowMut", "Handle", "RawHandles"];
    let keeps_row = ROW_TYPES
        .iter()
        .any(|name| crate::typecheck::is_prelude_type(key, name));
    arguments
        .iter()
        .enumerate()
        .map(|(at, argument)| match argument {
            Type::Named(variant, _)
                if keeps_row && at == 0 && variant.kind == SymbolKind::Variant =>
            {
                argument.clone()
            }
            argument => as_union(argument),
        })
        .collect()
}

/// `ty` with each variant type in it its union's, but a table type's row.
fn as_union(ty: &Type) -> Type {
    match ty {
        Type::Named(key, arguments) => {
            let key = Lowerer::union_of(key);
            let arguments = variants_as_unions(&key, arguments);
            Type::Named(key, arguments)
        }
        Type::Reference { mutable, target } => Type::Reference {
            mutable: *mutable,
            target: Box::new(as_union(target)),
        },
        Type::Tuple(elements) => Type::Tuple(elements.iter().map(as_union).collect()),
        Type::Function(parameters, result) => Type::Function(
            parameters.iter().map(as_union).collect(),
            Box::new(as_union(result)),
        ),
        other => other.clone(),
    }
}
