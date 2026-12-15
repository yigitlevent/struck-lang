//! Places: the place an expression names, the checks on reading, writing
//! and indexing it, and access to private fields.

use super::super::cfg::Op;
use super::{CfgBuilder, Sides, BOTH, OWNERSHIP};
use crate::ast::{RecordInitializer, UnaryOperator};
use crate::ownership::*;

impl<'c, 'a> CfgBuilder<'c, 'a> {
    pub(super) fn local(&self, expression: &Expression) -> Option<Place> {
        let ExpressionKind::Name(_) = &expression.kind else {
            return None;
        };
        let ReferenceTarget::Local {
            name,
            declaration,
            node,
        } = self.context.references.get(&self.key(expression.id))?
        else {
            return None;
        };
        Some(Place {
            declaration: *node,
            declared_at: (declaration.path.clone(), declaration.start_byte),
            name: name.clone(),
            projections: Vec::new(),
        })
    }

    /// The reference local `expression` names, if any.
    pub(super) fn reference_local(&self, expression: &Expression) -> Option<NodeKey> {
        self.is_reference(expression)
            .then(|| self.local(expression))
            .flatten()
            .map(|place| place.declaration)
    }

    /// The local of a view type (a row view or a sequence) `expression`
    /// names, if any.
    pub(super) fn view_local(&self, expression: &Expression) -> Option<NodeKey> {
        self.is_row_view(expression)
            .then(|| self.local(expression))
            .flatten()
            .map(|place| place.declaration)
    }

    /// The closure local `expression` names, if any.
    pub(super) fn closure_local(&self, expression: &Expression) -> Option<NodeKey> {
        (matches!(self.ty(expression), Some(Type::Closure { .. }))
            || self.is_borrowing_box(expression))
        .then(|| self.local(expression))
        .flatten()
        .map(|place| place.declaration)
    }

    /// The place an expression names without a dereference.
    pub(super) fn place(&self, expression: &Expression) -> Option<Place> {
        match &expression.kind {
            ExpressionKind::Name(_) => self.local(expression),
            ExpressionKind::Field { value, name } => {
                let mut place = self.place(value)?;
                if self.reads_through_to(value, name) {
                    place.projections.push(Projection::Deref);
                }
                self.push_field(&mut place, value, name);
                Some(place)
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                operand,
            } if self.is_box_value(operand) => {
                let mut place = self.place(operand)?;
                place.projections.push(Projection::Deref);
                Some(place)
            }
            ExpressionKind::Index { value, .. } => {
                let mut place = self.place(value)?;
                place.projections.push(Projection::Index);
                Some(place)
            }
            _ => None,
        }
    }

    /// The place an expression reaches, seeing through `*r` and `r.field`
    /// for a reference local `r` with a known target, and the reference it
    /// goes through.
    pub(super) fn borrow_place(&self, expression: &Expression) -> Option<(Place, Option<NodeKey>)> {
        match &expression.kind {
            ExpressionKind::Name(_) => self.local(expression).map(|place| (place, None)),
            ExpressionKind::Field { value, name } => {
                let (mut place, through) = self.target_place(value)?;
                if self.reads_through_to(value, name) {
                    place.projections.push(Projection::Deref);
                }
                self.push_field(&mut place, value, name);
                Some((place, through))
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                operand,
            } if self.is_box_value(operand) => {
                let (mut place, through) = self.target_place(operand)?;
                place.projections.push(Projection::Deref);
                Some((place, through))
            }
            ExpressionKind::Index { value, .. } => {
                let (mut place, through) = self.target_place(value)?;
                place.projections.push(Projection::Index);
                Some((place, through))
            }
            // A reference held in a field: the loan is on the field's
            // place, followed (02 §06.01.06 "Lending at a call").
            ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                operand,
            } if matches!(operand.kind, ExpressionKind::Field { .. }) => {
                let (mut place, through) = self.borrow_place(operand)?;
                place.projections.push(Projection::Deref);
                Some((place, through))
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                operand,
            } => {
                let reference = self.local(operand)?.declaration;
                Some((self.references.get(&reference)?.clone(), Some(reference)))
            }
            _ => None,
        }
    }

    /// The place a reference local points at, with the reference; for any
    /// other expression, its [`Self::borrow_place`].
    pub(super) fn target_place(&self, expression: &Expression) -> Option<(Place, Option<NodeKey>)> {
        // A row view's field is reached through the view, which holds the
        // table's borrow: a borrow of `r.health` keeps it (02 §07.02).
        if self.is_row_view(expression) {
            if let Some(local) = self.local(expression) {
                let declaration = local.declaration;
                return Some((local, Some(declaration)));
            }
        }
        if self.is_reference(expression) {
            if let Some(local) = self.local(expression) {
                if let Some(target) = self.references.get(&local.declaration) {
                    return Some((target.clone(), Some(local.declaration)));
                }
            }
        }
        self.borrow_place(expression)
    }

    /// Whether `expression` names a value reached through a reference: an
    /// explicit dereference `*r`, or a field or index projection whose base
    /// has a reference type (automatic dereference).
    pub(super) fn is_behind_reference(&self, expression: &Expression) -> bool {
        match &expression.kind {
            // `*b` of a box is owned: behind a reference only if `b` is.
            // An `Rc`'s value is shared, as behind `&T` (02 §06.04).
            ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                operand,
            } if self.is_box_value(operand) => {
                !self.owns_value(operand) || self.is_behind_reference(operand)
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                ..
            } => true,
            // `g[i]` is `*g.index(i)`: `Index` gives a reference.
            ExpressionKind::Index { .. } => true,
            // A row view reaches its fields as a reference does (02 §07.02).
            ExpressionKind::Field { value, name } => {
                self.is_reference(value)
                    || self.is_row_view(value)
                    || (self.reads_through_to(value, name) && !self.owns_value(value))
                    || self.is_behind_reference(value)
            }
            _ => false,
        }
    }

    /// The record whose field `value.f` names: the row type of a table
    /// (a column) or of a row view, and the element of a flattened
    /// field's column (`t.position.x`), as well as `value`'s own type.
    pub(super) fn field_owner(&self, value: &Expression) -> Option<SymbolKey> {
        let ty = match self.ty(value)? {
            Type::Reference { target, .. } => &**target,
            ty => ty,
        };
        match ty {
            Type::Named(key, arguments)
                if ["Table", "Row", "RowMut", "Slice"]
                    .iter()
                    .any(|name| crate::typecheck::is_prelude_type(key, name)) =>
            {
                named_type_key(arguments.first()).cloned()
            }
            Type::Named(key, _) => Some(key.clone()),
            _ => None,
        }
    }

    /// Whether `expression` is a `Row` or `RowMut` view.
    /// Adds the field step `.name` to the place of `value`. In a table
    /// column's element (`t.position[i].x`), the field goes before the
    /// element's index: the place is the element of the column
    /// `t.position.x` (`t.position.x[i]`), so the two spellings overlap and
    /// distinct subfield columns stay disjoint (02 §07.02).
    pub(super) fn push_field(&self, place: &mut Place, value: &Expression, name: &str) {
        let field = Projection::Field(name.to_owned());
        if self.in_column_element(value) {
            if let Some(at) = place
                .projections
                .iter()
                .rposition(|step| *step == Projection::Index)
            {
                place.projections.insert(at, field);
                return;
            }
        }
        place.projections.push(field);
    }

    /// Whether `expression` is an element of a table column (`t.f[i]`) or
    /// a field inside one (`t.f[i].x`).
    pub(super) fn in_column_element(&self, expression: &Expression) -> bool {
        match &expression.kind {
            ExpressionKind::Index { value, .. } => matches!(
                &value.kind,
                ExpressionKind::Field { value: table, .. }
                    if self.ty(table).and_then(crate::typecheck::tables::table_view).is_some_and(
                        |(view, _)| view == crate::typecheck::tables::TableView::Table
                    )
            ),
            ExpressionKind::Field { value, .. } => self.in_column_element(value),
            _ => false,
        }
    }

    pub(super) fn is_row_view(&self, expression: &Expression) -> bool {
        matches!(
            self.ty(expression),
            Some(Type::Named(key, _)) if super::setup::VIEW_TYPES
                .iter()
                .any(|name| crate::typecheck::is_prelude_type(key, name))
        )
    }

    /// Whether `expression` is, by value, a type that reads through to
    /// its value: a `Box` or an `Rc` (02 §06.04, 02 §07.06).
    pub(super) fn is_box_value(&self, expression: &Expression) -> bool {
        self.read_through(expression).is_some()
    }

    /// `Some(writable)` when `expression` is, by value, a type that reads
    /// through to its value.
    pub(super) fn read_through(&self, expression: &Expression) -> Option<bool> {
        match self.ty(expression) {
            Some(Type::Named(key, _)) => crate::typecheck::read_through(key),
            _ => None,
        }
    }

    /// Whether `expression` is, by value, a box: a read-through type that
    /// owns its value, so `*b` is an owned place.
    pub(super) fn owns_value(&self, expression: &Expression) -> bool {
        matches!(
            self.ty(expression),
            Some(Type::Named(key, _))
                if crate::typecheck::read_through_entry(key).is_some_and(|entry| entry.owns)
        )
    }

    /// Whether `value.name` reads through `value` to its value's field:
    /// `value` reads through and has no field `name` itself.
    pub(super) fn reads_through_to(&self, value: &Expression, name: &str) -> bool {
        let Some(Type::Named(key, _)) = self.ty(value) else {
            return false;
        };
        crate::typecheck::read_through(key).is_some()
            && !self
                .context
                .record_fields
                .get(key)
                .is_some_and(|record| record.fields.iter().any(|(field, _, _)| field == name))
    }

    /// Whether `expression` names a variant through its type
    /// (`Mode.Off`): a value made where it is written, not a place.
    pub(super) fn names_a_variant(&self, expression: &Expression) -> bool {
        let ExpressionKind::Field { value, .. } = &expression.kind else {
            return false;
        };
        matches!(
            self.context.references.get(&self.key(value.id)),
            Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Type
        )
    }

    pub(super) fn is_global_value(&self, expression: &Expression) -> bool {
        match &expression.kind {
            ExpressionKind::Name(_) => matches!(
                self.context.references.get(&self.key(expression.id)),
                Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Value
            ),
            ExpressionKind::Field { value, .. } | ExpressionKind::Index { value, .. } => {
                self.is_global_value(value)
            }
            _ => false,
        }
    }

    pub(super) fn receiver_mode(
        &self,
        receiver: &Expression,
        method: &str,
    ) -> Option<ReceiverMode> {
        // A method called through a trait bound: the checker recorded it.
        if let Some(mode) = self
            .context
            .types
            .bound_receivers
            .get(&self.key(receiver.id))
        {
            return Some(*mode);
        }
        let key = self.method_owner_of(receiver)?;
        self.context
            .receiver_modes
            .get(&(key, method.to_owned()))
            .copied()
    }

    /// The type whose impl holds `receiver.method(…)`: the receiver's type,
    /// or `str` for a `String` the checker read as its text (02 §07.06.15).
    pub(super) fn method_owner_of(&self, receiver: &Expression) -> Option<SymbolKey> {
        if self
            .context
            .types
            .text_receivers
            .contains(&self.key(receiver.id))
        {
            return crate::typecheck::method_owner(&crate::typecheck::Type::Str);
        }
        super::super::method_type_key(self.ty(receiver))
    }

    /// Writes `target`: checks the write against the live loans, then
    /// reinitializes the place.
    pub(super) fn write(&mut self, target: &'a Expression) {
        // `v[i].x = …` evaluates `i` and checks it against `v`'s length
        // first.
        self.place_indexes(target, BOTH);
        self.bounds_checks(target);
        if let Some((place, through)) = self.borrow_place(target) {
            self.push(Op::Access {
                place,
                range: self.range(target),
                access: BorrowAccess::Write,
                through,
            });
        }
        self.private_field_write(target);
        self.reinitialize(target);
    }

    /// Evaluates every index in the place `target`, innermost first:
    /// `v[i].w[j]` evaluates `i`, then `j`.
    pub(super) fn place_indexes(&mut self, target: &'a Expression, sides: Sides) {
        let mut indexes = Vec::new();
        let mut step = target;
        loop {
            match &step.kind {
                ExpressionKind::Index { value, index } => {
                    indexes.push(&**index);
                    step = value;
                }
                ExpressionKind::Field { value, .. } => step = value,
                ExpressionKind::Unary {
                    operator: UnaryOperator::Dereference,
                    operand,
                } => step = operand,
                _ => break,
            }
        }
        for index in indexes.into_iter().rev() {
            self.expression(index, false, sides);
        }
    }

    /// The `bounds_check` facts of each index in the place `target`.
    pub(super) fn bounds_checks(&mut self, target: &Expression) {
        let mut step = target;
        loop {
            self.bounds_check(step);
            match &step.kind {
                ExpressionKind::Field { value, .. } | ExpressionKind::Index { value, .. } => {
                    step = value;
                }
                ExpressionKind::Unary {
                    operator: UnaryOperator::Dereference,
                    operand,
                } => step = operand,
                _ => break,
            }
        }
    }

    /// A `bounds_check` fact for `v[i]` or `v[a..b]` on a `Vec`, `Array`
    /// or `Slice`: it aborts out of range (02 §07.04).
    pub(super) fn bounds_check(&mut self, expression: &Expression) {
        let ExpressionKind::Index { value, .. } = &expression.kind else {
            return;
        };
        let mut container = self.ty(value);
        while let Some(Type::Reference { target, .. }) = container {
            container = Some(target);
        }
        if container
            .and_then(crate::typecheck::sequence_element)
            .is_none()
        {
            return;
        }
        let place = self.borrow_place(value).map(|(place, _)| place);
        self.fact(
            self.range(expression),
            place.as_ref(),
            SafetyOperation::BoundsCheck,
            None,
            Vec::new(),
        );
    }

    pub(super) fn reinitialize(&mut self, target: &'a Expression) {
        if let ExpressionKind::Unary {
            operator: UnaryOperator::Dereference,
            operand,
        } = &target.kind
        {
            self.expression(operand, false, OWNERSHIP);
        }
        if let Some(place) = self.place(target) {
            self.push(Op::Reinit {
                place,
                range: self.range(target),
            });
        }
    }

    /// Checks every field a place reaches, `p.a.b[i].c`: a read is a use
    /// as much as a write is (06 §15.12).
    pub(super) fn check_private_place(&mut self, expression: &Expression) {
        match &expression.kind {
            ExpressionKind::Field { value, name } => {
                self.check_private_field(name, expression);
                self.check_private_place(value);
            }
            ExpressionKind::Index { value, .. }
            | ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                operand: value,
            } => self.check_private_place(value),
            _ => {}
        }
    }

    pub(super) fn private_field_write(&mut self, target: &Expression) {
        if let ExpressionKind::Field { name, .. } = &target.kind {
            self.check_private_field(name, target);
        }
    }

    /// Checks that a field access on a record type is allowed for the current
    /// module. A field that isn't `pub` can only be accessed from the module
    /// that declares its type (`types/foo.srd` and `src/foo.sr` share the
    /// module path `foo`).
    pub(super) fn check_private_field(&mut self, field_name: &str, expression: &Expression) {
        let ExpressionKind::Field { value, .. } = &expression.kind else {
            return;
        };
        if !self.private_checked.insert(self.key(expression.id)) {
            return;
        }
        let Some(key) = self.field_owner(value) else {
            return;
        };
        let range = self.range(expression);
        self.check_private_field_of(&key, field_name, range);
    }

    /// Checks the fields a record literal writes: building a value sets
    /// its fields, so a private one is R0024 outside its module, as a read
    /// is (06 §15.12 "Visibility, paths and discovery").
    pub(super) fn check_private_initializers(
        &mut self,
        record: &Expression,
        fields: &[RecordInitializer],
    ) {
        let Some(key) = self.field_owner(record) else {
            return;
        };
        for field in fields {
            if let RecordInitializer::Field {
                name, name_span, ..
            } = field
            {
                if name_span.start == name_span.end {
                    continue;
                }
                let range = span_range(self.path, *name_span);
                self.check_private_field_of(&key, name, range);
            }
        }
    }

    /// R0024 when `field_name` of the record `key` isn't `pub` and the
    /// current module is neither the record's nor its test module.
    fn check_private_field_of(&mut self, key: &SymbolKey, field_name: &str, range: SourceRange) {
        let Some(record) = self.context.record_fields.get(key) else {
            return;
        };
        let Some(index) = record
            .fields
            .iter()
            .position(|(name, _, _)| name == field_name)
        else {
            return;
        };
        // A test module reads the private fields of the module it mirrors
        // (05 §13.08).
        let mirrored = crate::project::mirrored_module(self.module_path)
            .is_some_and(|mirror| key.module == mirror);
        if record.fields[index].2 || key.module == self.module_path || mirrored {
            return;
        }
        let declared = record.declared.get(index).cloned();
        let mut diagnostic = Diagnostic::error(
            "R0024",
            format!(
                "non-public field `{}` cannot be accessed from module `{}`",
                field_name,
                self.module_path.join(":")
            ),
            range.clone(),
        );
        diagnostic.related.push(RelatedLocation {
            message: "private field declared here".to_owned(),
            range: declared.unwrap_or(range),
        });
        self.diagnostics.push(diagnostic);
    }
}
