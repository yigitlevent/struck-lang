//! Flattened fields of tables in lowering (02
//! §07.01–§07.02): a row record's `@flatten` field has no column of its own,
//! only one per field of its record. `t.f.x` is such a column, `t.f[i].x`
//! and `row.f.x` its element, and `t.f[i]` and `row.f` are read whole by
//! gathering the subfields (the checker allows it for `Copy` types) and
//! written whole by scattering them.

use super::{FnLowerer, Lowered};

/// A flattened field's first column, and each column's place and type.
type FlatPlaces = (u32, Vec<(Place, IrType)>);
use crate::ast::{Expression, ExpressionKind};
use crate::ir::{
    AggregateKind, Constant, IntKind, IrType, Loc, Operand, Place, Projection, Rvalue, SliceKind,
};
use crate::source::Span;
use crate::typecheck::Type;

/// Where a flattened field lives: in a table (its columns) or in a row
/// view (one row of them).
struct Group {
    /// The table, or the row view.
    place: Place,
    in_table: bool,
    row: u32,
    /// The flattened field of the row record.
    field: u32,
}

impl<'a> FnLowerer<'_, 'a> {
    /// The flattened field `name` of the table or row view `base`, with
    /// `base`'s place lowered; `None` when `name` isn't one.
    fn group(&mut self, base: &'a Expression, name: &str) -> Lowered<Option<Group>> {
        let mut checked = self.checked_type(self.key(base.id));
        while let Some(Type::Reference { target, .. }) = checked {
            checked = Some(*target);
        }
        let Some(Type::Named(key, arguments)) = checked else {
            return Ok(None);
        };
        let in_table = crate::typecheck::is_prelude_type(&key, "Table");
        if !in_table
            && !crate::typecheck::is_prelude_type(&key, "Row")
            && !crate::typecheck::is_prelude_type(&key, "RowMut")
        {
            return Ok(None);
        }
        if arguments.is_empty() {
            return Ok(None);
        }
        // The row record as the table's or view's IR type has it: a
        // sub-table's is its variant's fields (02 §07.01).
        let mut ty = self.type_of(base)?;
        while let IrType::Ptr { target, .. } = ty {
            ty = *target;
        }
        let row = match (&ty, in_table) {
            (_, true) => self.cx.table_row(&ty),
            (IrType::Named(view), false) => self.cx.row_views.get(view).copied(),
            _ => None,
        };
        let Some(row) = row else {
            return Ok(None);
        };
        let Some(field) = self
            .cx
            .row_fields(row)
            .iter()
            .position(|(field, _)| field == name)
            .map(|field| field as u32)
            .filter(|field| self.cx.module.types[row as usize].flatten.contains(field))
        else {
            return Ok(None);
        };
        let loc = self.loc(base.span);
        let Some((place, ty)) = self.place_or_temporary(base, loc)? else {
            return Err(self.error(
                base.span,
                "a flattened field of a value that doesn't finish",
            ));
        };
        let (place, _) = self.deref_all(place, ty);
        Ok(Some(Group {
            place,
            in_table,
            row,
            field,
        }))
    }

    /// The table column of `group`'s subfield `sub`, and its element type.
    fn sub_column(&self, group: &Group, sub: u32) -> (u32, IrType) {
        let columns = self.cx.table_columns(group.row);
        let index = columns
            .iter()
            .position(|column| column.field == group.field && column.sub == Some(sub))
            .unwrap_or(0);
        (index as u32, columns[index].ty.clone())
    }

    /// The subfields of `group`'s record: their indexes and names.
    fn subfields(&self, group: &Group) -> (u32, Vec<String>) {
        let ty = &self.cx.row_fields(group.row)[group.field as usize].1;
        let IrType::Named(record) = ty else {
            return (0, Vec::new());
        };
        let names = match &self.cx.module.types[*record as usize].kind {
            crate::ir::TypeDefKind::Record(fields) => {
                fields.iter().map(|field| field.name.clone()).collect()
            }
            crate::ir::TypeDefKind::Union(_) => Vec::new(),
        };
        (*record, names)
    }

    /// The slot of subfield `sub` of `group` in row `index` (a local), or
    /// in the row view's own row when `index` is `None`.
    fn sub_slot(
        &mut self,
        group: &Group,
        sub: u32,
        index: Option<u32>,
        loc: Loc,
    ) -> (Place, IrType) {
        let (column, element) = self.sub_column(group, sub);
        let Some(index) = index else {
            return self.view_slot(&group.place, group.row, column, loc);
        };
        let items = self.column(&group.place, group.row, column, loc);
        let mut slot = items;
        slot.projections.push(Projection::Index(index));
        (slot, element)
    }

    /// `t.f[i]`'s index, checked against the table's length as the
    /// interpreter checks it.
    fn group_index(&mut self, group: &Group, index: &'a Expression) -> Lowered<Option<u32>> {
        let Some(value) = self.expression(index)? else {
            return Ok(None);
        };
        let local = self.usize_local(value, index.span);
        let mut length = group.place.clone();
        length.projections.push(Projection::Field(1));
        self.check_bounds(local, Operand::Copy(length), true, index.span);
        Ok(Some(local))
    }

    /// `t.f.x` (a column, as an unsized slice place), `t.f[i].x` or
    /// `row.f.x` (an element of one): `value.name` reaching a subfield of
    /// a flattened field. `None` for any other field access.
    pub(super) fn flattened_subfield(
        &mut self,
        value: &'a Expression,
        name: &str,
        span: Span,
    ) -> Lowered<Option<(Place, IrType)>> {
        let loc = self.loc(span);
        let (base, group_name, index) = match &value.kind {
            ExpressionKind::Field { value: base, name } => (base, name, None),
            ExpressionKind::Index {
                value: inner,
                index,
            } => match &inner.kind {
                ExpressionKind::Field { value: base, name } => (base, name, Some(index)),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        let Some(group) = self.group(base, group_name)? else {
            return Ok(None);
        };
        let (_, names) = self.subfields(&group);
        let Some(sub) = names.iter().position(|field| field == name) else {
            return Err(self.error(span, format!("no subfield `{name}` to lower")));
        };
        let sub = sub as u32;
        match (group.in_table, index) {
            (true, None) => {
                let (column, element) = self.sub_column(&group, sub);
                Ok(Some(self.column_slice(
                    &group.place,
                    group.row,
                    column,
                    element,
                    span,
                )))
            }
            (true, Some(index)) => {
                let Some(index) = self.group_index(&group, index)? else {
                    return Err(self.error(span, "an index that doesn't finish"));
                };
                Ok(Some(self.sub_slot(&group, sub, Some(index), loc)))
            }
            (false, None) => Ok(Some(self.sub_slot(&group, sub, None, loc))),
            (false, Some(_)) => Ok(None),
        }
    }

    /// The subfield slots of a whole flattened element, `t.f[i]` or
    /// `row.f`, and its record; `None` for any other expression.
    pub(super) fn flattened_whole(
        &mut self,
        expression: &'a Expression,
    ) -> Lowered<Option<FlatPlaces>> {
        let loc = self.loc(expression.span);
        let (base, name, index) = match &expression.kind {
            ExpressionKind::Field { value, name } => (value, name, None),
            ExpressionKind::Index { value, index } => match &value.kind {
                ExpressionKind::Field { value: base, name } => (base, name, Some(index)),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        let Some(group) = self.group(base, name)? else {
            return Ok(None);
        };
        let index = match (group.in_table, index) {
            (true, Some(index)) => match self.group_index(&group, index)? {
                Some(index) => Some(index),
                None => return Err(self.error(expression.span, "an index that doesn't finish")),
            },
            (false, None) => None,
            _ => return Ok(None),
        };
        let (record, names) = self.subfields(&group);
        let slots = (0..names.len() as u32)
            .map(|sub| self.sub_slot(&group, sub, index, loc))
            .collect();
        Ok(Some((record, slots)))
    }

    /// `t.f[i]` or `row.f` read whole: a new record of copies of its
    /// subfields.
    pub(super) fn flattened_read(
        &mut self,
        expression: &'a Expression,
    ) -> Lowered<Option<(Place, IrType)>> {
        let Some((record, slots)) = self.flattened_whole(expression)? else {
            return Ok(None);
        };
        let loc = self.loc(expression.span);
        let ty = IrType::Named(record);
        let local = self.local(ty.clone(), None);
        let parts = slots
            .into_iter()
            .map(|(slot, _)| Operand::Copy(slot))
            .collect();
        self.assign(
            Place::local(local),
            Rvalue::Aggregate(AggregateKind::Record(record), parts),
            loc,
        );
        Ok(Some((Place::local(local), ty)))
    }

    /// `t.f[i] = v` or `row.f = v`: each subfield of `v` replaces the
    /// one in its column, the old one dropped first. `false` when
    /// `target` isn't a whole flattened element.
    pub(super) fn flattened_assign(
        &mut self,
        target: &'a Expression,
        value: Operand,
        span: Span,
    ) -> Lowered<bool> {
        let Some((record, slots)) = self.flattened_whole(target)? else {
            return Ok(false);
        };
        let loc = self.loc(span);
        let source = self.operand_place(value, IrType::Named(record), loc);
        for (sub, (slot, ty)) in slots.into_iter().enumerate() {
            if self.cx.module.needs_drop(&ty) {
                self.push_drop(slot.clone(), loc);
            }
            let mut part = source.clone();
            part.projections.push(Projection::Field(sub as u32));
            self.assign(slot, Rvalue::Use(Operand::Move(part)), loc);
        }
        Ok(true)
    }

    /// Column `column` of the table at `table` as an unsized slice place
    /// over its rows.
    pub(super) fn column_slice(
        &mut self,
        table: &Place,
        row: u32,
        column: u32,
        element: IrType,
        span: Span,
    ) -> (Place, IrType) {
        let loc = self.loc(span);
        let items = self.column(table, row, column, loc);
        let zero = self.usize_local(Operand::Const(Constant::Int(0, IntKind::Usize)), span);
        let view = self.local(
            IrType::ptr(true, IrType::Slice(Box::new(element.clone()))),
            None,
        );
        let mut start = items;
        start.projections.push(Projection::Index(zero));
        let mut length = table.clone();
        length.projections.push(Projection::Field(1));
        self.assign(
            Place::local(view),
            Rvalue::MakeSlice {
                kind: SliceKind::Mutable,
                start,
                length: Operand::Copy(length),
            },
            loc,
        );
        let mut column = Place::local(view);
        column.projections.push(Projection::Deref);
        (column, IrType::Slice(Box::new(element)))
    }
}
