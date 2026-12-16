//! Lowering of data: places, fields, records,
//! tuples, union variants, references, `match` and destructuring
//! patterns, method calls, and `toRepr`/`tryFromRepr`. Each follows the
//! interpreter's order of evaluation and of destruction.

use super::{FnLowerer, Lowered, Value};
use crate::ast::{
    BinaryOperator, Expression, ExpressionKind, FieldPattern, MatchArm, Pattern, PatternKind,
    ReceiverMode, RecordInitializer, UnaryOperator, VariantPayload,
};
use crate::driver::Method;
use crate::ir::{
    AbortKind, AggregateKind, CastKind, CmpOp, Constant, IntKind, IrType, Loc, Operand, Place,
    Projection, Root, Rvalue, StatementKind, TerminatorKind,
};
use crate::resolver::{NodeKey, ReferenceTarget, SymbolKey, SymbolKind};
use crate::source::Span;
use crate::typecheck::{MethodVia, Type};

impl<'a> FnLowerer<'_, 'a> {
    /// The type a name expression names (`Shape` in `Shape.Circle`).
    pub(super) fn named_type(&self, expression: &Expression) -> Option<SymbolKey> {
        let expression = match &expression.kind {
            ExpressionKind::Turbofish { value, .. } => value,
            _ => expression,
        };
        if !matches!(expression.kind, ExpressionKind::Name(_)) {
            return None;
        }
        match self.cx.index.references.get(&self.key(expression.id)) {
            Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Type => Some(key.clone()),
            _ => None,
        }
    }

    /// The place an expression names, and its type, without evaluating
    /// anything but a global's initializer: a local, a global, a field of
    /// a place (through references), or a dereference of a place.
    pub(super) fn place(&mut self, expression: &'a Expression) -> Lowered<Option<(Place, IrType)>> {
        if let Some(found) = self.evaluated.get(&self.key(expression.id)) {
            return Ok(Some(found.clone()));
        }
        match &expression.kind {
            ExpressionKind::Name(_) => {
                match self.cx.index.references.get(&self.key(expression.id)) {
                    // A variable a lambda captured lives in its environment.
                    Some(ReferenceTarget::Local { node, .. })
                        if self.captured.contains_key(node) =>
                    {
                        let place = self.captured[node].clone();
                        let ty = self.place_type(&place);
                        Ok(Some((place, ty)))
                    }
                    Some(ReferenceTarget::Local { node, .. }) => {
                        Ok(self.vars.get(node).map(|local| {
                            (
                                Place::local(*local),
                                self.locals[*local as usize].ty.clone(),
                            )
                        }))
                    }
                    Some(ReferenceTarget::Global(symbol)) if symbol.kind == SymbolKind::Value => {
                        let global = self.cx.global_symbol(symbol)?;
                        if let Some(init) = global.init {
                            let loc = self.loc(expression.span);
                            self.call_init(init, loc);
                        }
                        let place = Place {
                            root: Root::Global(global.symbol),
                            projections: Vec::new(),
                        };
                        let ty = self.place_type(&place);
                        Ok(Some((place, ty)))
                    }
                    _ => Ok(None),
                }
            }
            ExpressionKind::Field { value, name } => {
                if self.named_type(value).is_some() {
                    return Ok(None);
                }
                // A flattened field's subfield, or a row view's whole
                // flattened field (02 §07.02).
                if let Some(found) = self.flattened_subfield(value, name, expression.span)? {
                    return Ok(Some(found));
                }
                if let Some(found) = self.flattened_read(expression)? {
                    return Ok(Some(found));
                }
                let Some((place, ty)) = self.place(value)? else {
                    return Ok(None);
                };
                let checked = self.checked_type(self.key(value.id));
                let loc = self.loc(expression.span);
                let (place, ty) =
                    self.read_through(place, ty, checked, super::shared::Member::Field(name), loc);
                // A table's column, or a row view's field (02 §07.02).
                let column = matches!(
                    self.checked_type(self.key(expression.id)),
                    Some(Type::Named(key, _)) if crate::typecheck::is_prelude_type(&key, "Slice")
                );
                if let Some(found) =
                    self.table_field_place(&place, &ty, name, column, expression.span)?
                {
                    return Ok(Some(found));
                }
                self.field_place(place, &ty, value, name, expression.span)
                    .map(Some)
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                operand,
            } => {
                let Some((mut place, ty)) = self.place(operand)? else {
                    return Ok(None);
                };
                // `*rc` is the value the `Rc` shares (02 §06.04).
                let shared = matches!(
                    self.checked_type(self.key(operand.id)),
                    Some(Type::Named(key, _))
                if crate::typecheck::read_through_entry(&key).is_some_and(|entry| !entry.owns)
                );
                if shared {
                    let loc = self.loc(expression.span);
                    return Ok(self.shared_value(place, &ty, loc));
                }
                let mut ty = ty;
                // A box receiver (`this` of an impl for `Box`) is passed by
                // reference: `*this` reads through that reference first.
                if let IrType::Ptr { target, .. } = &ty {
                    let receiver = matches!(**target, IrType::Box(_) | IrType::ArenaBox(_))
                        && !matches!(
                            self.checked_type(self.key(operand.id)),
                            Some(Type::Reference { .. })
                        );
                    if receiver {
                        place.projections.push(Projection::Deref);
                        ty = (**target).clone();
                    }
                }
                let (IrType::Ptr { target, .. } | IrType::Box(target) | IrType::ArenaBox(target)) =
                    ty
                else {
                    return Err(self.error(expression.span, "a dereference of a non-reference"));
                };
                place.projections.push(Projection::Deref);
                Ok(Some((place, *target)))
            }
            ExpressionKind::Index { value, index } => {
                if let Some(found) = self.flattened_read(expression)? {
                    return Ok(Some(found));
                }
                self.index_place(expression, value, index, false)
            }
            _ => Ok(None),
        }
    }

    /// Runs a global's initializer if it hasn't run.
    fn call_init(&mut self, symbol: String, loc: Loc) {
        let next = self.new_block();
        self.terminate(
            TerminatorKind::Call {
                callee: crate::ir::Callee::Direct(symbol),
                args: Vec::new(),
                destination: None,
                next: Some(next),
            },
            loc,
        );
        self.switch_to(next);
    }

    /// Follows references and boxes down to the value they point at.
    pub(super) fn deref_all(&self, mut place: Place, mut ty: IrType) -> (Place, IrType) {
        while let IrType::Ptr { target, .. } | IrType::Box(target) | IrType::ArenaBox(target) = ty {
            if *target == IrType::Str {
                return (
                    place,
                    IrType::Ptr {
                        mutable: false,
                        target,
                    },
                );
            }
            place.projections.push(Projection::Deref);
            ty = *target;
        }
        (place, ty)
    }

    /// A record's or tuple's field named `name`, or a variant's when
    /// `base`'s type is one (`some.value` with `some: Option.Some<T>`).
    fn field_place(
        &self,
        mut place: Place,
        ty: &IrType,
        base: &Expression,
        name: &str,
        span: Span,
    ) -> Lowered<(Place, IrType)> {
        let mut checked = self.checked_type(self.key(base.id));
        while let Some(Type::Reference { target, .. }) = checked {
            checked = Some(*target);
        }
        let variant = match &checked {
            Some(Type::Named(key, _)) if key.kind == SymbolKind::Variant => key
                .split_member()
                .and_then(|(_, variant)| self.cx.variant(ty, variant)),
            _ => None,
        };
        let Some((index, field)) = self.cx.field(ty, variant, name) else {
            return Err(self.error(span, format!("no field `{name}` to lower")));
        };
        if let Some(variant) = variant {
            place.projections.push(Projection::Variant(variant));
        }
        place.projections.push(Projection::Field(index));
        Ok((place, field))
    }

    /// The place an operand reads: its own, or a new local for a constant.
    pub(super) fn operand_place(&mut self, operand: Operand, ty: IrType, loc: Loc) -> Place {
        match operand {
            Operand::Copy(place) | Operand::Move(place) => place,
            constant => {
                let local = self.local(ty, None);
                self.assign(Place::local(local), Rvalue::Use(constant), loc);
                Place::local(local)
            }
        }
    }

    /// The place an expression names, or a temporary holding its value
    /// that lives until the statement ends; `None` when it diverged.
    pub(super) fn place_or_temporary(
        &mut self,
        expression: &'a Expression,
        loc: Loc,
    ) -> Lowered<Option<(Place, IrType)>> {
        if let Some(found) = self.place(expression)? {
            return Ok(Some(found));
        }
        // A field of a temporary is read where it is, not moved out of a
        // view the temporary may be.
        if let ExpressionKind::Field { value, name } = &expression.kind {
            if self.named_type(value).is_none() && self.parameter_type(value).is_none() {
                return self.temporary_field_place(expression, value, name, loc);
            }
        }
        let Some(value) = self.expression(expression)? else {
            return Ok(None);
        };
        let ty = self.type_of(expression)?;
        Ok(Some((self.operand_place(value, ty.clone(), loc), ty)))
    }

    /// `value.name`: a unit variant of a type, a field of a place, or a
    /// field moved out of a temporary whose rest lives until the statement
    /// ends.
    pub(super) fn field(
        &mut self,
        expression: &'a Expression,
        value: &'a Expression,
        name: &str,
        loc: Loc,
    ) -> Lowered<Value> {
        if self.named_type(value).is_some() {
            let ty = self.type_of(expression)?;
            if self.cx.variant(&ty, name).is_some() {
                return self.unit_variant(expression, name, loc).map(Some);
            }
            return self.method_value(expression, value, name);
        }
        if self.parameter_type(value).is_some() {
            return self.method_value(expression, value, name);
        }
        if let Some((place, ty)) = self.place(expression)? {
            return Ok(Some(self.read(place, ty, loc)));
        }
        let Some((place, ty)) = self.temporary_field_place(expression, value, name, loc)? else {
            return Ok(None);
        };
        Ok(Some(self.read(place, ty, loc)))
    }

    /// The place of `value.name` where `value` is a temporary, which lives
    /// until the statement ends.
    fn temporary_field_place(
        &mut self,
        expression: &'a Expression,
        value: &'a Expression,
        name: &str,
        loc: Loc,
    ) -> Lowered<Option<(Place, IrType)>> {
        let Some((place, ty)) = self.place_or_temporary(value, loc)? else {
            return Ok(None);
        };
        let (place, ty) = self.deref_all(place, ty);
        // A row view's field (`Table.row(&t, 0).x`): its slot in its column.
        if let Some(found) = self.table_field_place(&place, &ty, name, false, expression.span)? {
            return Ok(Some(found));
        }
        Ok(Some(self.field_place(
            place,
            &ty,
            value,
            name,
            expression.span,
        )?))
    }

    /// A union's unit variant, typed as the checker typed `expression`.
    pub(super) fn unit_variant(
        &mut self,
        expression: &'a Expression,
        name: &str,
        loc: Loc,
    ) -> Lowered<Operand> {
        let ty = self.type_of(expression)?;
        let (IrType::Named(index), Some(variant)) = (&ty, self.cx.variant(&ty, name)) else {
            return Err(self.error(expression.span, format!("no variant `{name}` to lower")));
        };
        let kind = AggregateKind::Variant(*index, variant);
        Ok(self.temp(ty, Rvalue::Aggregate(kind, Vec::new()), loc))
    }

    pub(super) fn tuple(
        &mut self,
        expression: &'a Expression,
        elements: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let ty = self.type_of(expression)?;
        let mut values = Vec::new();
        for element in elements {
            let Some(value) = self.expression(element)? else {
                return Ok(None);
            };
            values.push(value);
        }
        Ok(Some(self.temp(
            ty,
            Rvalue::Aggregate(AggregateKind::Tuple, values),
            loc,
        )))
    }

    /// `[a, b, c]` (02 §07.03.01): one aggregate of `Array<T, N>`, its
    /// elements in written order.
    pub(super) fn array_literal(
        &mut self,
        expression: &'a Expression,
        elements: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let ty = self.type_of(expression)?;
        let IrType::Array(element, _) = ty.clone() else {
            return Err(self.error(expression.span, "an array literal that isn't an array"));
        };
        let mut values = Vec::new();
        for value in elements {
            let Some(value) = self.expression(value)? else {
                return Ok(None);
            };
            values.push(value);
        }
        Ok(Some(self.temp(
            ty,
            Rvalue::Aggregate(AggregateKind::Array(*element), values),
            loc,
        )))
    }

    /// Which variant `{ ... }` builds, if its type is a union: the one it
    /// names, or the anonymous one with its field names.
    fn record_variant(
        &mut self,
        expression: &'a Expression,
        ty: &IrType,
        names: &[&str],
    ) -> Lowered<Option<u32>> {
        let key = self.key(expression.id);
        let named = match self.cx.index.references.get(&key) {
            Some(ReferenceTarget::Global(symbol)) if symbol.kind == SymbolKind::Variant => {
                symbol.name.rsplit('.').next().map(str::to_owned)
            }
            Some(ReferenceTarget::GlobalVariant(_, variant)) => Some(variant.clone()),
            Some(ReferenceTarget::Global(_)) => return Ok(None),
            _ => match self.checked_type(key) {
                Some(Type::Named(symbol, _)) if symbol.kind == SymbolKind::Variant => {
                    symbol.name.rsplit('.').next().map(str::to_owned)
                }
                _ => None,
            },
        };
        if let Some(name) = named {
            return match self.cx.variant(ty, &name) {
                Some(variant) => Ok(Some(variant)),
                None => Err(self.error(expression.span, format!("no variant `{name}` to lower"))),
            };
        }
        Ok(self.anonymous_variant(ty, names))
    }

    /// The anonymous variant of a union whose fields are `names`.
    fn anonymous_variant(&self, ty: &IrType, names: &[&str]) -> Option<u32> {
        let IrType::Named(index) = ty else {
            return None;
        };
        let crate::ir::TypeDefKind::Union(variants) = &self.cx.module.types[*index as usize].kind
        else {
            return None;
        };
        let mut wanted = names.to_vec();
        wanted.sort_unstable();
        variants
            .iter()
            .position(|variant| {
                let mut have: Vec<&str> = variant.fields.iter().map(|f| f.name.as_str()).collect();
                have.sort_unstable();
                !have.is_empty() && have == wanted
            })
            .map(|index| index as u32)
    }

    /// `T { a: x; ...base }`: the written fields in the order written,
    /// then the base's other fields taken; a base that isn't copied has
    /// its replaced fields destroyed, last declared first. The value holds
    /// its fields in declaration order.
    pub(super) fn record(
        &mut self,
        expression: &'a Expression,
        fields: &'a [RecordInitializer],
        loc: Loc,
    ) -> Lowered<Value> {
        // The fields first: a lambda among them makes the closure type
        // the record's type may take as an argument (`Holder<F>`).
        let mut values: Vec<(String, Operand)> = Vec::new();
        for field in fields {
            if let RecordInitializer::Field { name, value, .. } = field {
                let Some(value) = self.expression(value)? else {
                    return Ok(None);
                };
                values.push((name.clone(), value));
            }
        }
        let ty = self.type_of(expression)?;
        let IrType::Named(index) = ty else {
            return Err(self.error(expression.span, "a record whose type isn't named"));
        };
        let names: Vec<&str> = fields
            .iter()
            .filter_map(|field| match field {
                RecordInitializer::Field { name, .. } => Some(name.as_str()),
                RecordInitializer::Update(_) => None,
            })
            .collect();
        let variant = self.record_variant(expression, &ty, &names)?;
        let declared = self.cx.field_names(&ty, variant);
        for field in fields {
            let RecordInitializer::Update(base) = field else {
                continue;
            };
            let Some((place, base_ty)) = self.place_or_temporary(base, loc)? else {
                return Ok(None);
            };
            // A variant's update reads the base as that variant: its type
            // is the variant's, so it holds no other.
            let (mut place, base_ty) = self.deref_all(place, base_ty);
            if base_ty != ty {
                return Err(self.error(base.span, "an update whose base has another type"));
            }
            if let Some(variant) = variant {
                place.projections.push(Projection::Variant(variant));
            }
            for (position, name) in declared.iter().enumerate() {
                if values.iter().any(|(written, _)| written == name) {
                    continue;
                }
                let mut field = place.clone();
                field.projections.push(Projection::Field(position as u32));
                let field_ty = self.place_type(&field);
                let value = self.read(field, field_ty, loc);
                values.push((name.clone(), value));
            }
            if !self.cx.is_copy(&base_ty) {
                for (position, name) in declared.iter().enumerate().rev() {
                    let mut field = place.clone();
                    field.projections.push(Projection::Field(position as u32));
                    if names.contains(&name.as_str())
                        && self.cx.module.needs_drop(&self.place_type(&field))
                    {
                        self.push_drop(field, loc);
                    }
                }
            }
        }
        values.sort_by_key(|(name, _)| {
            declared
                .iter()
                .position(|field| field == name)
                .unwrap_or(usize::MAX)
        });
        let kind = match variant {
            Some(variant) => AggregateKind::Variant(index, variant),
            None => AggregateKind::Record(index),
        };
        let operands = values.into_iter().map(|(_, value)| value).collect();
        Ok(Some(self.temp(ty, Rvalue::Aggregate(kind, operands), loc)))
    }

    pub(super) fn push_drop(&mut self, place: Place, loc: Loc) {
        if self.live() {
            self.blocks[self.current as usize]
                .statements
                .push(crate::ir::Statement {
                    kind: StatementKind::Drop(place),
                    loc: Some(loc),
                });
        }
    }

    /// `&e` or `&mut e`: a reference to a place, or to a temporary that
    /// lives until the statement ends, or until the scope closes for a
    /// borrowing `let` (`keep`).
    pub(super) fn borrow(
        &mut self,
        operand: &'a Expression,
        mutable: bool,
        keep: bool,
        loc: Loc,
    ) -> Lowered<Value> {
        if let Some(view) = self.range_view(operand, mutable, keep)? {
            return Ok(view);
        }
        let place = match self.place(operand)? {
            Some((place, _)) => place,
            None => {
                // A temporary by value the checker coerced to a `dyn` (a
                // lambda as a `&dyn Fn`) is borrowed as it is: the checker
                // records the coercion on the reference too, which makes
                // the `&dyn`.
                let Some(value) = self.uncoerced(operand)? else {
                    return Ok(None);
                };
                let ty = self.type_of(operand)?;
                let by_value = !matches!(
                    ty,
                    IrType::Ptr { .. } | IrType::Box(_) | IrType::ArenaBox(_)
                );
                let value = if by_value {
                    value
                } else {
                    match self.coerce(operand, Some(value))? {
                        Some(value) => value,
                        None => return Ok(None),
                    }
                };
                let place = self.operand_place(value, ty, loc);
                if let (true, Root::Local(local)) = (keep, &place.root) {
                    if let Some(entry) = self.stack.iter_mut().rev().find(|(l, _)| l == local) {
                        entry.1 = true;
                    }
                }
                place
            }
        };
        // A receiver taken by reference (`this` in `let f(this)`) is a
        // local holding `&Self` that the checker types as `Self`: `&this`
        // is that reference, not one to the local.
        let pointer = self.place_type(&place);
        if let IrType::Ptr { target, .. } = &pointer {
            let by_reference = match self.checked_type(self.key(operand.id)) {
                Some(Type::Str) => **target == IrType::Str,
                Some(Type::Reference { .. }) | None => false,
                Some(checked) => self.ir_type(&checked, operand.span)? == **target,
            };
            // A shared borrow of a `mut this` reads through it.
            if by_reference && !mutable && matches!(pointer, IrType::Ptr { mutable: true, .. }) {
                let target = (**target).clone();
                let mut place = place;
                place.projections.push(Projection::Deref);
                return Ok(Some(self.temp(
                    IrType::ptr(false, target),
                    Rvalue::Ref {
                        mutable: false,
                        place,
                    },
                    loc,
                )));
            }
            if by_reference {
                return Ok(Some(self.temp(
                    pointer.clone(),
                    Rvalue::Use(Operand::Copy(place)),
                    loc,
                )));
            }
        }
        // `View<str>` is `str` (02 §06.01.07): reading a `View<T>` element
        // of a generic body at `T = str` passes the `str` itself.
        if let (
            false,
            Some(Type::Reference {
                mutable: false,
                target,
            }),
        ) = (mutable, self.checked_type(self.key(operand.id)))
        {
            if crate::typecheck::is_unsized_view_target(&target) {
                return Ok(Some(self.temp(
                    pointer.clone(),
                    Rvalue::Use(Operand::Copy(place)),
                    loc,
                )));
            }
        }
        // An unsized place (a table's column, `*s`) is borrowed again
        // through the view it comes from.
        if let (IrType::Slice(element), Some((Projection::Deref, view))) =
            (self.place_type(&place), place.projections.split_last())
        {
            let view = Place {
                root: place.root.clone(),
                projections: view.to_vec(),
            };
            let length = self.temp(
                IrType::Int(crate::ir::IntKind::Usize),
                Rvalue::Length(Operand::Copy(view)),
                loc,
            );
            let zero = self.local(IrType::Int(crate::ir::IntKind::Usize), None);
            self.assign(
                Place::local(zero),
                Rvalue::Use(Operand::Const(crate::ir::Constant::Int(
                    0,
                    crate::ir::IntKind::Usize,
                ))),
                loc,
            );
            let mut start = place.clone();
            start.projections.push(Projection::Index(zero));
            let kind = if mutable {
                crate::ir::SliceKind::Mutable
            } else {
                crate::ir::SliceKind::Shared
            };
            return Ok(Some(self.temp(
                IrType::ptr(mutable, IrType::Slice(element)),
                Rvalue::MakeSlice {
                    kind,
                    start,
                    length,
                },
                loc,
            )));
        }
        let target = self.place_type(&place);
        Ok(Some(self.temp(
            IrType::ptr(mutable, target),
            Rvalue::Ref { mutable, place },
            loc,
        )))
    }

    /// `*e` read by value.
    pub(super) fn dereference(
        &mut self,
        expression: &'a Expression,
        operand: &'a Expression,
        loc: Loc,
    ) -> Lowered<Value> {
        let Some(place) = self.dereferenced(operand, loc)? else {
            return Ok(None);
        };
        let ty = self.type_of(expression)?;
        Ok(Some(self.read(place, ty, loc)))
    }

    /// The place `*operand` names: `operand`'s own place, or a temporary
    /// holding its pointer, followed once. A dereference inside is
    /// followed the same way, so `**(&b)` reads nothing but the value.
    fn dereferenced(&mut self, operand: &'a Expression, loc: Loc) -> Lowered<Option<Place>> {
        let mut place = if let Some((place, _)) = self.place(operand)? {
            place
        } else if let ExpressionKind::Unary {
            operator: UnaryOperator::Dereference,
            operand: inner,
        } = &operand.kind
        {
            match self.dereferenced(inner, loc)? {
                Some(place) => place,
                None => return Ok(None),
            }
        } else {
            let Some(value) = self.expression(operand)? else {
                return Ok(None);
            };
            let pointer = self.type_of(operand)?;
            self.operand_place(value, pointer, loc)
        };
        // `*rc` is the value the `Rc` shares (02 §06.04).
        let shared = matches!(
            self.checked_type(self.key(operand.id)),
            Some(Type::Named(key, _))
                if crate::typecheck::read_through_entry(&key).is_some_and(|entry| !entry.owns)
        );
        if shared {
            let ty = self.type_of(operand)?;
            return Ok(self.shared_value(place, &ty, loc).map(|(place, _)| place));
        }
        place.projections.push(Projection::Deref);
        Ok(Some(place))
    }

    /// `value |> try`: `Some` and `Ok` give their `value`; `None` returns
    /// `None`, and `Err` returns an `Err` of the function's own result
    /// type that carries the same `error`. Every path moves the whole
    /// operand, so it is never dropped.
    pub(super) fn try_expression(
        &mut self,
        expression: &'a Expression,
        operand: &'a Expression,
        loc: Loc,
    ) -> Lowered<Value> {
        let ty = self.type_of(operand)?;
        let Some(value) = self.expression(operand)? else {
            return Ok(None);
        };
        let holder = self.local(ty.clone(), None);
        self.assign(Place::local(holder), Rvalue::Use(value), loc);
        let place = Place::local(holder);
        let (good, bad) = match (self.cx.variant(&ty, "Some"), self.cx.variant(&ty, "Ok")) {
            (Some(good), _) => (good, "None"),
            (None, Some(good)) => (good, "Err"),
            (None, None) => return Err(self.unsupported(expression.span, "`try` on this type")),
        };
        let fail = self.new_block();
        self.check_variant(place.clone(), good, fail, loc);
        let (index, value_ty) = self
            .cx
            .field(&ty, Some(good), "value")
            .ok_or_else(|| self.error(expression.span, "`try` without a `value`".to_owned()))?;
        let mut inner = place.clone();
        inner.projections.push(Projection::Variant(good));
        inner.projections.push(Projection::Field(index));
        let value = self.read(inner, value_ty, loc);
        let next = self.new_block();
        self.terminate(TerminatorKind::Goto(next), loc);
        self.switch_to(fail);
        let result = self.result.clone();
        let (IrType::Named(union), Some(variant)) = (&result, self.cx.variant(&result, bad)) else {
            return Err(self.unsupported(expression.span, "`try` in this function"));
        };
        let union = *union;
        let fields = match self.cx.variant(&ty, bad) {
            Some(failed) if bad == "Err" => {
                let (index, error_ty) =
                    self.cx.field(&ty, Some(failed), "error").ok_or_else(|| {
                        self.error(expression.span, "`try` without an `error`".to_owned())
                    })?;
                let mut inner = place;
                inner.projections.push(Projection::Variant(failed));
                inner.projections.push(Projection::Field(index));
                vec![self.read(inner, error_ty, loc)]
            }
            _ => Vec::new(),
        };
        let returned = self.temp(
            result,
            Rvalue::Aggregate(AggregateKind::Variant(union, variant), fields),
            loc,
        );
        self.ret(returned, loc);
        self.switch_to(next);
        Ok(Some(value))
    }

    // ----- patterns ----------------------------------------------------

    /// `match (scrutinee) { arms }`: a place is inspected where it is, any
    /// other value is a temporary that lives until the statement ends. The
    /// first arm whose pattern matches binds in a new scope, whose
    /// bindings are destroyed after the arm's block.
    pub(super) fn match_expression(
        &mut self,
        expression: &'a Expression,
        scrutinee: &'a Expression,
        arms: &'a [MatchArm],
        loc: Loc,
    ) -> Lowered<Value> {
        let ty = self.type_of(expression)?;
        let Some((place, scrutinee_ty)) = self.place_or_temporary(scrutinee, loc)? else {
            return Ok(None);
        };
        let result = match ty {
            IrType::Unit | IrType::Never => None,
            ty => Some(self.local(ty, None)),
        };
        let mut join = None;
        for arm in arms {
            let scope = self.stack.len();
            let fail =
                self.arm_bindings(&arm.pattern, arm.guard.as_ref(), &place, &scrutinee_ty, loc)?;
            match self.block(&arm.block)? {
                Some(value) => {
                    let value = self.detach(value, loc);
                    self.close_scope(scope, loc);
                    if let Some(result) = result {
                        self.assign(Place::local(result), Rvalue::Use(value), loc);
                    }
                    self.join(&mut join, loc);
                }
                None => self.stack.truncate(scope),
            }
            self.switch_to(fail);
        }
        self.terminate(TerminatorKind::Abort(AbortKind::Unreachable), loc);
        if !self.continue_at(join) {
            return Ok(None);
        }
        Ok(Some(match result {
            Some(result) => self.hold(result),
            None => Operand::Const(Constant::Unit),
        }))
    }

    /// Tests and binds an arm's patterns at `place`, and returns the block
    /// to go on in when none matches. Each pattern of an or-pattern binds
    /// into the same locals (06 §15.05 "Or-patterns"). A guard sees copies
    /// of the bindings, which take their values only once it holds
    /// ("Guards").
    fn arm_bindings(
        &mut self,
        pattern: &'a Pattern,
        guard: Option<&'a Expression>,
        place: &Place,
        ty: &IrType,
        loc: Loc,
    ) -> Lowered<u32> {
        let alternatives: Vec<&'a Pattern> = match &pattern.kind {
            PatternKind::Or(alternatives) => alternatives.iter().collect(),
            _ => vec![pattern],
        };
        let body = (alternatives.len() > 1).then(|| self.new_block());
        let mut shared: Vec<(NodeKey, u32)> = Vec::new();
        let mut fail = self.current;
        for alternative in alternatives {
            fail = self.new_block();
            self.test(alternative, place.clone(), ty.clone(), fail, loc)?;
            let scope = self.stack.len();
            let outer = self.bind_log.replace(Vec::new());
            let guarded = guard.is_some();
            self.bind(alternative, place.clone(), ty.clone(), guarded, loc)?;
            let log = std::mem::replace(&mut self.bind_log, outer).unwrap_or_default();
            if let Some(guard) = guard {
                // The copies are only looked at: they own nothing.
                self.stack.truncate(scope);
                let mark = self.stack.len();
                let Some(holds) = self.expression(guard)? else {
                    self.switch_to(fail);
                    continue;
                };
                self.end_statement(mark, loc);
                self.branch_or_fail(holds, fail, loc);
                for (_, local, from) in &log {
                    if let Some(from) = from {
                        if !self.cx.is_copy(&self.locals[*local as usize].ty) {
                            self.assign(
                                Place::local(*local),
                                Rvalue::Use(Operand::Move(from.clone())),
                                loc,
                            );
                        }
                        self.own(*local, true);
                    }
                }
            }
            let Some(body) = body else {
                continue;
            };
            for (key, local, _) in &log {
                let ty = self.locals[*local as usize].ty.clone();
                let target = match shared.iter().find(|(shared_key, _)| shared_key == key) {
                    Some((_, target)) => *target,
                    None => {
                        let name = self.locals[*local as usize].name.clone();
                        let target = self.local(ty.clone(), name);
                        shared.push((*key, target));
                        target
                    }
                };
                let operand = if self.cx.is_copy(&ty) {
                    Operand::Copy(Place::local(*local))
                } else {
                    Operand::Move(Place::local(*local))
                };
                self.assign(Place::local(target), Rvalue::Use(operand), loc);
            }
            // Each binding moved on into its shared local.
            self.stack.truncate(scope);
            self.goto(body, loc);
            self.switch_to(fail);
        }
        if let Some(body) = body {
            self.switch_to(body);
            for (key, target) in shared {
                self.vars.insert(key, target);
                self.own(target, true);
            }
        }
        Ok(fail)
    }

    /// Jumps to `then` when `condition` holds and to `otherwise` when it
    /// doesn't; `false` when it diverged. An `is` test binds on the way to
    /// `then`, so its bindings are set wherever they are seen (01 §05.03
    /// "`is` expressions").
    pub(super) fn branch_on(
        &mut self,
        condition: &'a Expression,
        then: u32,
        otherwise: u32,
        loc: Loc,
    ) -> Lowered<bool> {
        match &condition.kind {
            ExpressionKind::Is { value, pattern } => {
                let Some((place, ty)) = self.place_or_temporary(value, loc)? else {
                    return Ok(false);
                };
                let fail = self.arm_bindings(pattern, None, &place, &ty, loc)?;
                self.goto(then, loc);
                self.switch_to(fail);
                self.goto(otherwise, loc);
                return Ok(true);
            }
            ExpressionKind::Binary {
                operator: operator @ (BinaryOperator::And | BinaryOperator::Or),
                left,
                right,
            } if condition.tests_pattern() => {
                let rest = self.new_block();
                let (left_then, left_otherwise) = if *operator == BinaryOperator::And {
                    (rest, otherwise)
                } else {
                    (then, rest)
                };
                if !self.branch_on(left, left_then, left_otherwise, loc)? {
                    return Ok(false);
                }
                self.switch_to(rest);
                return self.branch_on(right, then, otherwise, loc);
            }
            _ => {}
        }
        let Some(value) = self.expression(condition)? else {
            return Ok(false);
        };
        self.terminate(
            TerminatorKind::Branch {
                condition: value,
                then,
                otherwise,
            },
            loc,
        );
        Ok(true)
    }

    /// Branches on `condition` to two new blocks, `then` first; `None`
    /// when it diverged.
    pub(super) fn branch_blocks(
        &mut self,
        condition: &'a Expression,
        loc: Loc,
    ) -> Lowered<Option<(u32, u32)>> {
        if condition.tests_pattern() {
            let then = self.new_block();
            let otherwise = self.new_block();
            return Ok(self
                .branch_on(condition, then, otherwise, loc)?
                .then_some((then, otherwise)));
        }
        let Some(value) = self.expression(condition)? else {
            return Ok(None);
        };
        let then = self.new_block();
        let otherwise = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition: value,
                then,
                otherwise,
            },
            loc,
        );
        Ok(Some((then, otherwise)))
    }

    /// A condition with an `is` test as a `bool` value.
    pub(super) fn condition_value(
        &mut self,
        condition: &'a Expression,
        loc: Loc,
    ) -> Lowered<Value> {
        let result = self.local(IrType::Bool, None);
        let then = self.new_block();
        let otherwise = self.new_block();
        let join = self.new_block();
        if !self.branch_on(condition, then, otherwise, loc)? {
            return Ok(None);
        }
        for (block, holds) in [(then, true), (otherwise, false)] {
            self.switch_to(block);
            self.assign(
                Place::local(result),
                Rvalue::Use(Operand::Const(Constant::Bool(holds))),
                loc,
            );
            self.goto(join, loc);
        }
        self.switch_to(join);
        Ok(Some(Operand::Copy(Place::local(result))))
    }

    /// `let pattern = value;`: the value moves into a holder the pattern
    /// binds from; what the pattern leaves is destroyed at once.
    pub(super) fn destructure(
        &mut self,
        pattern: &'a Pattern,
        value: &'a Expression,
        span: Span,
    ) -> Lowered<bool> {
        let loc = self.loc(span);
        let Some(operand) = self.expression(value)? else {
            return Ok(false);
        };
        let ty = self.type_of(value)?;
        let holder = self.local(ty.clone(), None);
        self.assign(Place::local(holder), Rvalue::Use(operand), loc);
        self.bind(pattern, Place::local(holder), ty.clone(), false, loc)?;
        if self.cx.module.needs_drop(&ty) {
            self.push_drop(Place::local(holder), loc);
        }
        Ok(true)
    }

    /// Whether `pattern` is a literal naming a variant of the union `ty`
    /// holds, through any views (06 §15.05).
    fn is_literal_variant(&self, pattern: &Pattern, ty: &IrType) -> bool {
        let PatternKind::Literal(literal) = &pattern.kind else {
            return false;
        };
        let mut ty = ty;
        while let IrType::Ptr { target, .. } = ty {
            ty = target;
        }
        self.cx.variant(ty, &literal.source_text()).is_some()
    }

    /// Whether a pattern looks through references to the value.
    fn looks_through(pattern: &Pattern) -> bool {
        matches!(
            pattern.kind,
            PatternKind::Variant { .. } | PatternKind::Record(_) | PatternKind::Tuple(_)
        )
    }

    /// Continues in a new block when the value at `place` matches
    /// `pattern`, and jumps to `fail` when it doesn't.
    fn test(
        &mut self,
        pattern: &'a Pattern,
        place: Place,
        ty: IrType,
        fail: u32,
        loc: Loc,
    ) -> Lowered<()> {
        let (place, ty) = if Self::looks_through(pattern) || self.is_literal_variant(pattern, &ty) {
            self.deref_all(place, ty)
        } else {
            (place, ty)
        };
        match &pattern.kind {
            PatternKind::Variant { path, payload } => {
                let name = path.last().map(String::as_str).unwrap_or_default();
                let variant = self.cx.variant(&ty, name);
                if let Some(variant) = variant {
                    self.check_variant(place.clone(), variant, fail, loc);
                }
                if let VariantPayload::Record(fields) = payload {
                    self.test_fields(fields, &place, &ty, variant, fail, loc)?;
                }
            }
            PatternKind::Record(fields) => {
                let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
                let variant = self.anonymous_variant(&ty, &names);
                if let Some(variant) = variant {
                    self.check_variant(place.clone(), variant, fail, loc);
                }
                self.test_fields(fields, &place, &ty, variant, fail, loc)?;
            }
            // A literal variant tests the tag, as a named variant does.
            PatternKind::Literal(literal)
                if self.cx.variant(&ty, &literal.source_text()).is_some() =>
            {
                let variant = self.cx.variant(&ty, &literal.source_text());
                self.check_variant(place, variant.unwrap_or_default(), fail, loc);
            }
            PatternKind::Literal(literal) => {
                let checked = self.checked_type(self.key(pattern.id));
                let constant = match (
                    self.cx
                        .literal(literal, checked.as_ref(), self.module, pattern.span)?,
                    &ty,
                ) {
                    (Constant::Int(value, _), IrType::Int(kind)) => Constant::Int(value, *kind),
                    (constant, _) => constant,
                };
                // Text compares by its bytes (`Compare` on two `&str`).
                if !matches!(
                    ty,
                    IrType::Int(_) | IrType::Float(_) | IrType::Bool | IrType::Char
                ) && ty != IrType::ptr(false, IrType::Str)
                {
                    return Err(self.unsupported(pattern.span, "a literal pattern on this type"));
                }
                let equal = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(CmpOp::Eq, Operand::Copy(place), Operand::Const(constant)),
                    loc,
                );
                self.branch_or_fail(equal, fail, loc);
            }
            PatternKind::Tuple(elements) => {
                for (index, element) in elements.iter().enumerate() {
                    let mut inner = place.clone();
                    inner.projections.push(Projection::Field(index as u32));
                    let inner_ty = self.place_type(&inner);
                    self.test(element, inner, inner_ty, fail, loc)?;
                }
            }
            PatternKind::Move(inner) | PatternKind::Copy(inner) => {
                self.test(inner, place, ty, fail, loc)?
            }
            // Only a whole pattern is an or-pattern, which `arm_bindings`
            // tests one pattern at a time.
            PatternKind::Or(_) => {
                return Err(self.error(pattern.span, "an or-pattern inside a pattern"));
            }
            PatternKind::Binding { .. } | PatternKind::Ignore | PatternKind::Reference { .. } => {}
        }
        Ok(())
    }

    fn test_fields(
        &mut self,
        fields: &'a [FieldPattern],
        place: &Place,
        ty: &IrType,
        variant: Option<u32>,
        fail: u32,
        loc: Loc,
    ) -> Lowered<()> {
        for field in fields {
            let Some(pattern) = &field.pattern else {
                continue;
            };
            let (inner, inner_ty) = self.pattern_field(place, ty, variant, field)?;
            self.test(pattern, inner, inner_ty, fail, loc)?;
        }
        Ok(())
    }

    /// The place of a record pattern's field.
    fn pattern_field(
        &self,
        place: &Place,
        ty: &IrType,
        variant: Option<u32>,
        field: &FieldPattern,
    ) -> Lowered<(Place, IrType)> {
        let Some((index, field_ty)) = self.cx.field(ty, variant, &field.name) else {
            return Err(self.error(field.span, format!("no field `{}` to lower", field.name)));
        };
        let mut inner = place.clone();
        if let Some(variant) = variant {
            inner.projections.push(Projection::Variant(variant));
        }
        inner.projections.push(Projection::Field(index));
        Ok((inner, field_ty))
    }

    /// Jumps to `fail` unless the union at `place` holds `variant`.
    pub(super) fn check_variant(&mut self, place: Place, variant: u32, fail: u32, loc: Loc) {
        let held = self.temp(IrType::Int(IntKind::U32), Rvalue::Discriminant(place), loc);
        let equal = self.temp(
            IrType::Bool,
            Rvalue::Compare(
                CmpOp::Eq,
                held,
                Operand::Const(Constant::Int(variant as i128, IntKind::U32)),
            ),
            loc,
        );
        self.branch_or_fail(equal, fail, loc);
    }

    fn branch_or_fail(&mut self, condition: Operand, fail: u32, loc: Loc) {
        let next = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition,
                then: next,
                otherwise: fail,
            },
            loc,
        );
        self.switch_to(next);
    }

    /// Declares a matched pattern's bindings, each moved out of `place`,
    /// or copied when its type is copied or the pattern says `copy`.
    fn bind(
        &mut self,
        pattern: &'a Pattern,
        place: Place,
        ty: IrType,
        copied: bool,
        loc: Loc,
    ) -> Lowered<()> {
        let (place, ty) = if Self::looks_through(pattern) {
            self.deref_all(place, ty)
        } else {
            (place, ty)
        };
        match &pattern.kind {
            PatternKind::Variant { path, payload } => match payload {
                VariantPayload::None => {}
                VariantPayload::Binding(name, node, _) => {
                    self.bind_local(*node, name, place, ty, copied, loc)?
                }
                VariantPayload::Record(fields) => {
                    let name = path.last().map(String::as_str).unwrap_or_default();
                    let variant = self.cx.variant(&ty, name);
                    self.bind_fields(fields, &place, &ty, variant, copied, loc)?;
                }
                VariantPayload::Positional(_) => {
                    return Err(self.error(
                        pattern.span,
                        "a positional payload the checker didn't write out",
                    ));
                }
            },
            PatternKind::Or(_) => {
                return Err(self.error(pattern.span, "an or-pattern inside a pattern"));
            }
            PatternKind::Record(fields) => {
                let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
                let variant = self.anonymous_variant(&ty, &names);
                self.bind_fields(fields, &place, &ty, variant, copied, loc)?;
            }
            PatternKind::Binding { name } => {
                self.bind_local(pattern.id, name, place, ty, copied, loc)?
            }
            PatternKind::Reference { mutable, name } => {
                let local = self.local(IrType::ptr(*mutable, ty), Some(name.clone()));
                self.assign(
                    Place::local(local),
                    Rvalue::Ref {
                        mutable: *mutable,
                        place,
                    },
                    loc,
                );
                let key = self.key(pattern.id);
                self.vars.insert(key, local);
                if let Some(log) = &mut self.bind_log {
                    log.push((key, local, None));
                }
            }
            PatternKind::Move(inner) => self.bind(inner, place, ty, copied, loc)?,
            PatternKind::Copy(inner) => self.bind(inner, place, ty, true, loc)?,
            PatternKind::Literal(_) | PatternKind::Ignore => {}
            PatternKind::Tuple(elements) => {
                for (index, element) in elements.iter().enumerate() {
                    let mut inner = place.clone();
                    inner.projections.push(Projection::Field(index as u32));
                    let inner_ty = self.place_type(&inner);
                    self.bind(element, inner, inner_ty, copied, loc)?;
                }
            }
        }
        Ok(())
    }

    fn bind_fields(
        &mut self,
        fields: &'a [FieldPattern],
        place: &Place,
        ty: &IrType,
        variant: Option<u32>,
        copied: bool,
        loc: Loc,
    ) -> Lowered<()> {
        for field in fields {
            let (inner, inner_ty) = self.pattern_field(place, ty, variant, field)?;
            match &field.pattern {
                Some(pattern) => self.bind(pattern, inner, inner_ty, copied, loc)?,
                None => self.bind_local(field.id, &field.name, inner, inner_ty, copied, loc)?,
            }
        }
        Ok(())
    }

    /// A pattern's binding: a new local, owned until its scope closes.
    fn bind_local(
        &mut self,
        node: crate::ast::NodeId,
        name: &str,
        place: Place,
        ty: IrType,
        copied: bool,
        loc: Loc,
    ) -> Lowered<()> {
        let key = self.key(node);
        let logged = self.bind_log.is_some().then(|| place.clone());
        let operand = if copied || self.cx.is_copy(&ty) {
            Operand::Copy(place)
        } else {
            Operand::Move(place)
        };
        let local = self.local(ty, Some(name.to_owned()));
        self.assign(Place::local(local), Rvalue::Use(operand), loc);
        self.own(local, true);
        self.vars.insert(key, local);
        if let Some(log) = &mut self.bind_log {
            log.push((key, local, logged));
        }
        Ok(())
    }

    // ----- methods -----------------------------------------------------

    /// `receiver.name(arguments)` on a user type: the receiver is a place
    /// or a temporary, followed through references; the method takes a
    /// reference to it, or the value itself, as it declares `this`.
    pub(super) fn method_call(
        &mut self,
        call: &'a Expression,
        receiver: &'a Expression,
        callee: &'a Expression,
        name: &str,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let resolved = &self.cx.checked.analysis.types.method_calls[&self.key(callee.id)];
        let via = resolved.via;
        if via == MethodVia::Dynamic {
            return self.dynamic_method_call(call, receiver, name, arguments, loc);
        }
        // A `String` read as its text for a `this` method of `str`
        // (02 §07.06.15).
        if self
            .cx
            .checked
            .analysis
            .types
            .text_receivers
            .contains(&self.key(receiver.id))
        {
            let Some(text) = crate::typecheck::method_owner(&Type::Str) else {
                return Err(self.error(receiver.span, "no `str` impl"));
            };
            let symbol = self
                .cx
                .impl_method_symbol(&text, name, &[], None)
                .map_err(|error| self.at(call.span, error))?;
            let Some(this) = self.string_as_str(receiver)? else {
                return Ok(None);
            };
            return self.call_with(call, symbol, vec![this], arguments, loc);
        }
        // A method is found through references, boxes and `Rc`s, unless
        // the `Rc` has it itself (02 §06.04, 02 §07.06).
        let checked_receiver = self.checked_type(self.key(receiver.id));
        let mut receiver_ty = checked_receiver.clone();
        loop {
            receiver_ty = match receiver_ty {
                Some(Type::Reference { target, .. }) => Some(*target),
                Some(Type::Named(key, mut arguments))
                    if crate::typecheck::read_through(&key).is_some()
                        && !arguments.is_empty()
                        && !self
                            .cx
                            .index
                            .methods
                            .contains_key(&(key.clone(), name.to_owned())) =>
                {
                    Some(arguments.swap_remove(0))
                }
                other => break receiver_ty = other,
            };
        }
        // The impl the method comes from: the receiver type's own (a
        // named type, or a builtin one's `impl Shape for i32`), else a
        // blanket impl's, else a scalar's built-in method.
        let Some(receiver_ty) = receiver_ty else {
            return Err(self.error(receiver.span, "a receiver with no checked type"));
        };
        // A record's, a union's or a tuple's derived method (01 §05.04.07).
        if self.cx.derives(&receiver_ty, name) {
            let symbol = self
                .cx
                .derived_symbol(&receiver_ty, name, self.module, call.span)?;
            let Some((place, place_ty)) = self.place_or_temporary(receiver, loc)? else {
                return Ok(None);
            };
            let (place, place_ty) = self.deref_all(place, place_ty);
            let this = self.temp(
                IrType::ptr(false, place_ty),
                Rvalue::Ref {
                    mutable: false,
                    place,
                },
                loc,
            );
            return self.call_with(call, symbol, vec![this], arguments, loc);
        }
        let (mut ty, mut receiver_arguments) = match &receiver_ty {
            Type::Named(key, arguments) => (super::Lowerer::union_of(key), arguments.clone()),
            other => match crate::typecheck::method_owner(other) {
                Some(key) => (key, Vec::new()),
                None => return self.scalar_method(call, receiver, name, arguments, loc),
            },
        };
        if !self
            .cx
            .index
            .methods
            .contains_key(&(ty.clone(), name.to_owned()))
        {
            match self.cx.index.blankets.get(name) {
                Some(trait_key) => {
                    ty = trait_key.clone();
                    receiver_arguments = vec![receiver_ty.clone()];
                }
                None if !matches!(receiver_ty, Type::Named(..)) => {
                    return self.scalar_method(call, receiver, name, arguments, loc)
                }
                None => {}
            }
        }
        let entry = (ty.clone(), name.to_owned());
        let Some(Method { body, .. }) = self.cx.index.methods.get(&entry).copied() else {
            // `eq` on a type with no method of that name, a `String` in a
            // generic body: it compares as `==` does (01 §05.04.07).
            if let ("eq", [other]) = (name, arguments) {
                return self.compare_values(BinaryOperator::Equal, receiver, other, call, loc);
            }
            return Err(self.unsupported(call.span, &format!("the method `{}.{name}`", ty.name)));
        };
        // The method's arguments: the receiver type's (which bind its
        // impl's), then the method's own, which end the checker's list
        // (a call through a bound has only those).
        let checked = self.type_arguments(self.key(callee.id));
        let own_count = body.type_parameters.len().min(checked.len());
        let mut type_arguments = receiver_arguments;
        type_arguments.extend_from_slice(&checked[checked.len() - own_count..]);
        let _ = via;
        let mode = self
            .cx
            .index
            .signatures
            .get(&entry)
            .and_then(|signature| signature.declared_receiver())
            .or_else(|| body.declared_receiver())
            .unwrap_or(ReceiverMode::Shared);
        // The impl the checker picked, where the type has several.
        let wanted = self.picked_trait_arguments(callee);
        let symbol = self
            .cx
            .impl_method_symbol(&ty, name, &type_arguments, wanted.as_deref())
            .map_err(|error| self.at(call.span, error))?;
        let Some((place, place_ty)) = self.place_or_temporary(receiver, loc)? else {
            return Ok(None);
        };
        // A method of the box itself (`impl Show for Box<T>`) takes the
        // box: only references are followed.
        let own_box = matches!(
            &receiver_ty,
            Type::Named(key, _)
                if crate::typecheck::read_through_entry(key).is_some_and(|entry| entry.owns)
        );
        let (place, place_ty) = if own_box {
            let (mut place, mut place_ty) = (place, place_ty);
            while let IrType::Ptr { target, .. } = place_ty {
                place.projections.push(Projection::Deref);
                place_ty = *target;
            }
            (place, place_ty)
        } else {
            self.read_through(
                place,
                place_ty,
                checked_receiver,
                super::shared::Member::Method(name),
                loc,
            )
        };
        // `str` and `Slice<T>` are never places by value: a shared
        // receiver of one is the view's pointer itself (`impl T for &str`).
        let view = match (&place_ty, place.projections.split_last()) {
            (IrType::Ptr { target, .. }, _) if **target == IrType::Str => {
                Some((place.clone(), place_ty.clone()))
            }
            (IrType::Slice(_), Some((Projection::Deref, rest))) => {
                let pointer = Place {
                    root: place.root.clone(),
                    projections: rest.to_vec(),
                };
                let ty = self.place_type(&pointer);
                Some((pointer, ty))
            }
            _ => None,
        };
        let this = match (mode, view) {
            (ReceiverMode::Shared, Some((pointer, ty))) => self.read(pointer, ty, loc),
            (mode, _) => match mode {
                ReceiverMode::Shared | ReceiverMode::Mutable => {
                    let mutable = mode == ReceiverMode::Mutable;
                    self.temp(
                        IrType::ptr(mutable, place_ty),
                        Rvalue::Ref { mutable, place },
                        loc,
                    )
                }
                ReceiverMode::Consume => self.read(place, place_ty, loc),
            },
        };
        self.call_with(call, symbol, vec![this], arguments, loc)
    }

    /// `Union.toRepr(value)` and `Union.tryFromRepr(code)` (06 §15.05 "Numeric codes").
    pub(super) fn repr_call(
        &mut self,
        call: &'a Expression,
        ty: &SymbolKey,
        name: &str,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let Some(codes) = self.cx.checked.analysis.types.union_codes.get(ty) else {
            return Err(self.error(
                call.span,
                format!("`{}.{name}` on a union without codes", ty.name),
            ));
        };
        let codes = codes.codes.clone();
        let [argument] = arguments else {
            return Err(self.unsupported(call.span, "a partial application"));
        };
        let argument_ty = self.type_of(argument)?;
        let result_ty = self.type_of(call)?;
        let Some(value) = self.expression(argument)? else {
            return Ok(None);
        };
        let union_ty = self.cx.ir_type(&Type::Named(ty.clone(), Vec::new()));
        let union_ty = union_ty.map_err(|message| self.error(call.span, message))?;
        let result = self.local(result_ty.clone(), None);
        let join = self.new_block();
        let mut cases = Vec::new();
        let default = self.new_block();
        if name == "toRepr" {
            let IrType::Int(kind) = result_ty else {
                return Err(self.error(call.span, "`toRepr` that isn't an integer"));
            };
            if let IrType::Int(from) = argument_ty {
                let value = if from == kind {
                    value
                } else {
                    self.temp(
                        result_ty.clone(),
                        Rvalue::Cast(CastKind::IntToInt, value, result_ty.clone()),
                        loc,
                    )
                };
                self.assign(Place::local(result), Rvalue::Use(value), loc);
                self.goto(join, loc);
            } else {
                let place = self.operand_place(value, argument_ty, loc);
                let held = self.temp(IrType::Int(IntKind::U32), Rvalue::Discriminant(place), loc);
                let switch = self.current;
                for (variant, code) in &codes {
                    let Some(index) = self.cx.variant(&union_ty, variant) else {
                        continue;
                    };
                    let block = self.new_block();
                    self.switch_to(block);
                    self.assign(
                        Place::local(result),
                        Rvalue::Use(Operand::Const(Constant::Int(*code, kind))),
                        loc,
                    );
                    self.goto(join, loc);
                    cases.push((index as i128, block));
                }
                self.switch_to(switch);
                self.terminate(
                    TerminatorKind::Switch {
                        value: held,
                        cases,
                        default,
                    },
                    loc,
                );
                self.switch_to(default);
                self.terminate(TerminatorKind::Abort(AbortKind::Unreachable), loc);
            }
        } else {
            let (IrType::Named(option), IrType::Named(union_index)) = (&result_ty, &union_ty)
            else {
                return Err(self.error(call.span, "`tryFromRepr` that isn't an `Option`"));
            };
            let (option, union_index) = (*option, *union_index);
            let (Some(some), Some(none)) = (
                self.cx.variant(&result_ty, "Some"),
                self.cx.variant(&result_ty, "None"),
            ) else {
                return Err(self.error(call.span, "`tryFromRepr` that isn't an `Option`"));
            };
            let switch = self.current;
            for (variant, code) in &codes {
                let Some(index) = self.cx.variant(&union_ty, variant) else {
                    continue;
                };
                let block = self.new_block();
                self.switch_to(block);
                let found = self.local(union_ty.clone(), None);
                self.assign(
                    Place::local(found),
                    Rvalue::Aggregate(AggregateKind::Variant(union_index, index), Vec::new()),
                    loc,
                );
                self.assign(
                    Place::local(result),
                    Rvalue::Aggregate(
                        AggregateKind::Variant(option, some),
                        vec![Operand::Copy(Place::local(found))],
                    ),
                    loc,
                );
                self.goto(join, loc);
                cases.push((*code, block));
            }
            self.switch_to(switch);
            self.terminate(
                TerminatorKind::Switch {
                    value,
                    cases,
                    default,
                },
                loc,
            );
            self.switch_to(default);
            self.assign(
                Place::local(result),
                Rvalue::Aggregate(AggregateKind::Variant(option, none), Vec::new()),
                loc,
            );
            self.goto(join, loc);
        }
        self.switch_to(join);
        Ok(Some(self.hold(result)))
    }

    /// `Union.toText(value)` and `Union.tryFromText(text)` (06 §15.05.01
    /// "Text"): `toText` switches on the tag to each variant's constant
    /// text; `tryFromText` compares the text with each in declared order.
    pub(super) fn text_call(
        &mut self,
        call: &'a Expression,
        ty: &SymbolKey,
        name: &str,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let variants: Vec<(String, String)> = self
            .cx
            .index
            .type_declarations
            .get(ty)
            .and_then(|declaration| match &declaration.definition {
                crate::ast::TypeDefinition::Union(variants) => {
                    crate::typecheck::texts::union_texts(variants).map(|texts| {
                        variants
                            .iter()
                            .zip(texts)
                            .map(|(variant, text)| (variant.name.clone(), text.to_owned()))
                            .collect()
                    })
                }
                _ => None,
            })
            .ok_or_else(|| {
                self.error(
                    call.span,
                    format!("`{}.{name}` on a union that isn't text", ty.name),
                )
            })?;
        let [argument] = arguments else {
            return Err(self.unsupported(call.span, "a partial application"));
        };
        let argument_ty = self.type_of(argument)?;
        let result_ty = self.type_of(call)?;
        let Some(value) = self.expression(argument)? else {
            return Ok(None);
        };
        let union_ty = self.cx.ir_type(&Type::Named(ty.clone(), Vec::new()));
        let union_ty = union_ty.map_err(|message| self.error(call.span, message))?;
        let result = self.local(result_ty.clone(), None);
        let join = self.new_block();
        if name == "toText" {
            let place = self.operand_place(value, argument_ty, loc);
            let held = self.temp(IrType::Int(IntKind::U32), Rvalue::Discriminant(place), loc);
            let switch = self.current;
            let mut cases = Vec::new();
            for (variant, text) in &variants {
                let Some(index) = self.cx.variant(&union_ty, variant) else {
                    continue;
                };
                let block = self.new_block();
                self.switch_to(block);
                self.assign(
                    Place::local(result),
                    Rvalue::Use(Operand::Const(Constant::Str(text.clone()))),
                    loc,
                );
                self.goto(join, loc);
                cases.push((index as i128, block));
            }
            let default = self.new_block();
            self.switch_to(switch);
            self.terminate(
                TerminatorKind::Switch {
                    value: held,
                    cases,
                    default,
                },
                loc,
            );
            self.switch_to(default);
            self.terminate(TerminatorKind::Abort(AbortKind::Unreachable), loc);
        } else {
            let (IrType::Named(option), IrType::Named(union_index)) = (&result_ty, &union_ty)
            else {
                return Err(self.error(call.span, "`tryFromText` that isn't an `Option`"));
            };
            let (option, union_index) = (*option, *union_index);
            let (Some(some), Some(none)) = (
                self.cx.variant(&result_ty, "Some"),
                self.cx.variant(&result_ty, "None"),
            ) else {
                return Err(self.error(call.span, "`tryFromText` that isn't an `Option`"));
            };
            for (variant, text) in &variants {
                let Some(index) = self.cx.variant(&union_ty, variant) else {
                    continue;
                };
                let same = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(
                        CmpOp::Eq,
                        value.clone(),
                        Operand::Const(Constant::Str(text.clone())),
                    ),
                    loc,
                );
                let (found_block, next) = (self.new_block(), self.new_block());
                self.terminate(
                    TerminatorKind::Branch {
                        condition: same,
                        then: found_block,
                        otherwise: next,
                    },
                    loc,
                );
                self.switch_to(found_block);
                let found = self.local(union_ty.clone(), None);
                self.assign(
                    Place::local(found),
                    Rvalue::Aggregate(AggregateKind::Variant(union_index, index), Vec::new()),
                    loc,
                );
                self.assign(
                    Place::local(result),
                    Rvalue::Aggregate(
                        AggregateKind::Variant(option, some),
                        vec![Operand::Copy(Place::local(found))],
                    ),
                    loc,
                );
                self.goto(join, loc);
                self.switch_to(next);
            }
            self.assign(
                Place::local(result),
                Rvalue::Aggregate(AggregateKind::Variant(option, none), Vec::new()),
                loc,
            );
            self.goto(join, loc);
        }
        self.switch_to(join);
        Ok(Some(self.hold(result)))
    }
}
