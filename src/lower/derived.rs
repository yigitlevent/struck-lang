//! The derived `clone`, `eq`, `hash`, `cmp` and `show` of a record, a union or a
//! tuple (01 §05.04.07): one function per type and method, made the first
//! time a call or an operator needs it. A part is cloned, compared or
//! shown by its own method, by its derived one, or, for a number, text or
//! a collection, in place.

use super::compare::{DEPTH, EQUAL, GREATER, LESS, UNORDERED};
use super::{Body, FnLowerer, Lowered, Lowerer, Queued, Subst};
use crate::ir::{
    self, AggregateKind, BinOp, CmpOp, Constant, IntKind, IrType, Loc, Operand, Place, Projection,
    Root, Rvalue, TerminatorKind,
};
use crate::resolver::{ModuleId, SymbolKey, SymbolKind};
use crate::source::Span;
use crate::typecheck::{ShapeBody, Type};

/// The methods a type has from its parts.
const DERIVED_METHODS: [&str; 5] = ["clone", "eq", "hash", "cmp", "show"];

/// A derived method to lower: the type, the method, and the place of the
/// use that first needed it.
#[derive(Clone)]
pub(super) struct DerivedBody {
    pub ty: Type,
    pub name: &'static str,
    pub span: Span,
}

/// A part of a record, a variant or a tuple: its field name (none for a
/// tuple's element), its index and its type.
type Part = (Option<String>, u32, Type);

impl<'a> Lowerer<'a> {
    /// Whether `ty`'s method `name` is derived: `ty` is a tuple, or a
    /// record or union with no method `name` of its own that the rule
    /// covers.
    pub(super) fn derives(&self, ty: &Type, name: &str) -> bool {
        if !DERIVED_METHODS.contains(&name) {
            return false;
        }
        match ty {
            Type::Tuple(_) => true,
            Type::Named(key, _) => {
                let key = Lowerer::union_of(key);
                !self
                    .index
                    .methods
                    .contains_key(&(key.clone(), name.to_owned()))
                    && self
                        .checked
                        .analysis
                        .types
                        .declared_shapes
                        .contains_key(&key)
                    && (!super::is_prelude(&key)
                        || crate::project::known::DERIVING_PRELUDE_TYPES
                            .contains(&key.name.as_str()))
            }
            _ => false,
        }
    }

    /// The symbol of `ty`'s derived method `name`, queued the first time.
    pub(super) fn derived_symbol(
        &mut self,
        ty: &Type,
        name: &str,
        module: ModuleId,
        span: Span,
    ) -> Lowered<String> {
        let name = DERIVED_METHODS
            .into_iter()
            .find(|method| *method == name)
            .unwrap_or("eq");
        let (ty, base, arguments) = match ty {
            Type::Named(key, arguments) => {
                let key = Lowerer::union_of(key);
                let base = super::mangle(&key.module, &format!("{}.{name}", key.name));
                (Type::Named(key, arguments.clone()), base, arguments.clone())
            }
            Type::Tuple(elements) => {
                let prelude = [crate::project::PRELUDE_MODULE.to_owned()];
                let base = super::mangle(&prelude, &format!("tuple.{name}"));
                (ty.clone(), base, elements.clone())
            }
            other => {
                return Err(super::LowerError {
                    range: Some(self.range(module, span)),
                    message: format!(
                        "a derived `{name}` of `{}`",
                        crate::typecheck::display_type(other)
                    ),
                })
            }
        };
        let symbol = self.instance_symbol(&base, &arguments);
        if self.queued.insert(symbol.clone()) {
            self.queue.push_back(Queued {
                symbol: symbol.clone(),
                module,
                body: Body::Derived(DerivedBody { ty, name, span }),
                subst: Subst::default(),
                instance: None,
            });
        }
        Ok(symbol)
    }

    /// The parts of a record or tuple, or of each variant of a union (a
    /// variant without fields has none), with `ty`'s arguments in place.
    fn derived_parts(&self, ty: &Type) -> Vec<(Option<String>, Vec<Part>)> {
        let types = &self.checked.analysis.types;
        match ty {
            Type::Tuple(elements) => vec![(
                None,
                elements
                    .iter()
                    .enumerate()
                    .map(|(index, element)| (None, index as u32, element.clone()))
                    .collect(),
            )],
            Type::Named(key, arguments) => {
                let Some(shape) = types.declared_shapes.get(key) else {
                    return Vec::new();
                };
                let map: std::collections::HashMap<_, _> = shape
                    .parameters
                    .iter()
                    .copied()
                    .zip(arguments.iter().cloned())
                    .collect();
                let parts = |fields: &[crate::typecheck::ShapeField]| -> Vec<Part> {
                    fields
                        .iter()
                        .enumerate()
                        .map(|(index, field)| {
                            (
                                Some(field.name.clone()),
                                index as u32,
                                types.instantiate(&field.ty, &map),
                            )
                        })
                        .collect()
                };
                match &shape.body {
                    ShapeBody::Record(fields) => vec![(None, parts(fields))],
                    ShapeBody::Union(variants) => variants
                        .iter()
                        .map(|(variant, fields)| {
                            (
                                Some(variant.clone()),
                                fields.as_deref().map(parts).unwrap_or_default(),
                            )
                        })
                        .collect(),
                }
            }
            _ => Vec::new(),
        }
    }
}

impl<'l, 'a> FnLowerer<'l, 'a> {
    /// The lowerer of a derived method: `this`, then `other` (`eq`, `cmp`),
    /// `out` (`show`) or `state` (`hash`), each by reference.
    pub(super) fn derived(cx: &'l mut Lowerer<'a>, queued: Queued<'a>) -> Lowered<Self> {
        let Queued {
            symbol,
            module,
            body: Body::Derived(body),
            ..
        } = queued
        else {
            unreachable!("only derived methods are lowered here")
        };
        let mut this = FnLowerer::initializer_like(cx, symbol, module);
        let ty = this.ir_type(&body.ty, body.span)?;
        this.local(IrType::ptr(false, ty.clone()), Some("this".to_owned()));
        this.result = match body.name {
            "clone" => ty.clone(),
            "eq" => IrType::Bool,
            "cmp" => this.ordering_type(body.span)?,
            _ => IrType::Unit,
        };
        match body.name {
            "eq" | "cmp" => {
                this.local(IrType::ptr(false, ty), Some("other".to_owned()));
            }
            "show" => {
                let string = this.string_type(body.span)?;
                this.local(IrType::ptr(true, string), Some("out".to_owned()));
            }
            "hash" => {
                let state = this.ir_type(&prelude_named("Hash64", Vec::new()), body.span)?;
                this.local(IrType::ptr(true, state), Some("state".to_owned()));
            }
            _ => {}
        }
        this.params = this.locals.len() as u32;
        this.derived = Some(body);
        Ok(this)
    }

    fn ordering_type(&mut self, span: Span) -> Lowered<IrType> {
        self.ir_type(&prelude_named("Ordering", Vec::new()), span)
    }

    /// `String<Global>`.
    fn string_type(&mut self, span: Span) -> Lowered<IrType> {
        self.ir_type(&string_type(), span)
    }

    /// The body of a derived method.
    pub(super) fn lower_derived(&mut self, body: &DerivedBody) -> Lowered<()> {
        let loc = self.loc(body.span);
        let this = pointee(0);
        let parts = self.cx.derived_parts(&body.ty);
        let ty = self.ir_type(&body.ty, body.span)?;
        match body.name {
            "clone" => {
                let value = self.clone_whole(this, &ty, parts, body.span, loc)?;
                self.ret(value, loc);
            }
            "show" => {
                self.show_whole(this, &body.ty, parts, body.span, loc)?;
                self.ret(Operand::Const(Constant::Unit), loc);
            }
            "hash" => {
                self.hash_whole(this, parts, body.span, loc)?;
                self.ret(Operand::Const(Constant::Unit), loc);
            }
            name => {
                let equality = name == "eq";
                let order = self.local(IrType::Int(IntKind::U8), None);
                let done = self.new_block();
                let sides = (this, pointee(1));
                self.order_whole(sides, &ty, parts, (order, done), equality, body.span, loc)?;
                self.set_order(order, EQUAL, loc);
                self.goto(done, loc);
                self.switch_to(done);
                let value = self.order_result(order, equality, body.span, loc)?;
                self.ret(value, loc);
            }
        }
        Ok(())
    }

    /// The `Ordering` of a sorted table's key columns against a key, a
    /// prefix of it or another row's (02 §07.02.06): each pair in turn by
    /// its type's `cmp`, as a derived `cmp` compares its parts.
    pub(super) fn order_key(
        &mut self,
        pairs: Vec<(Place, Place, Type)>,
        span: Span,
        loc: Loc,
    ) -> Lowered<Operand> {
        let order = self.local(IrType::Int(IntKind::U8), None);
        let done = self.new_block();
        for (x, y, ty) in pairs {
            self.order_part((x, y), &ty, (order, done), false, span, loc)?;
        }
        self.set_order(order, EQUAL, loc);
        self.goto(done, loc);
        self.switch_to(done);
        self.order_result(order, false, span, loc)
    }

    /// The parts of a record, with their field indices and types.
    pub(super) fn record_parts(&self, ty: &Type) -> Vec<(String, u32, Type)> {
        self.cx
            .derived_parts(ty)
            .into_iter()
            .next()
            .map(|(_, parts)| {
                parts
                    .into_iter()
                    .filter_map(|(name, index, ty)| Some((name?, index, ty)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `eq`'s `bool`, or `cmp`'s `Ordering`, from how the parts compared:
    /// an unordered part (NaN) gives `Greater`, as `f64.cmp` does.
    fn order_result(
        &mut self,
        order: u32,
        equality: bool,
        span: Span,
        loc: Loc,
    ) -> Lowered<Operand> {
        let is = |this: &mut Self, value: i128| {
            this.temp(
                IrType::Bool,
                Rvalue::Compare(
                    CmpOp::Eq,
                    Operand::Copy(Place::local(order)),
                    Operand::Const(Constant::Int(value, IntKind::U8)),
                ),
                loc,
            )
        };
        if equality {
            return Ok(is(self, EQUAL));
        }
        let ordering = self.ordering_type(span)?;
        let IrType::Named(union) = ordering else {
            return Err(self.error(span, "`Ordering` is not a union"));
        };
        let variant = |this: &Self, name| {
            Rvalue::Aggregate(
                AggregateKind::Variant(union, this.cx.variant(&ordering, name).unwrap_or_default()),
                Vec::new(),
            )
        };
        let result = self.local(ordering.clone(), None);
        let (less, equal) = (is(self, LESS), is(self, EQUAL));
        let (is_less, is_equal, is_greater) = (
            variant(self, "Less"),
            variant(self, "Equal"),
            variant(self, "Greater"),
        );
        let not_less = self.pick(ordering.clone(), equal, is_equal, is_greater, loc);
        let picked = self.pick(ordering, less, is_less, Rvalue::Use(not_less), loc);
        self.assign(Place::local(result), Rvalue::Use(picked), loc);
        Ok(Operand::Copy(Place::local(result)))
    }

    // ----- eq and cmp --------------------------------------------------

    /// Compares two whole values part by part; a union's variants first,
    /// in declaration order.
    #[allow(clippy::too_many_arguments)]
    fn order_whole(
        &mut self,
        (a, b): (Place, Place),
        ty: &IrType,
        parts: Vec<(Option<String>, Vec<Part>)>,
        (order, done): (u32, u32),
        equality: bool,
        span: Span,
        loc: Loc,
    ) -> Lowered<()> {
        let union = matches!(ty, IrType::Named(index)
            if matches!(self.cx.module.types[*index as usize].kind, crate::ir::TypeDefKind::Union(_)));
        if !union {
            for (_, parts) in parts {
                for (_, index, part) in parts {
                    let (x, y) = (field(&a, None, index), field(&b, None, index));
                    self.order_part((x, y), &part, (order, done), equality, span, loc)?;
                }
            }
            return Ok(());
        }
        let held = |this: &mut Self, place: Place| {
            this.temp(IrType::Int(IntKind::U32), Rvalue::Discriminant(place), loc)
        };
        let (x, y) = (held(self, a.clone()), held(self, b.clone()));
        let same = self.temp(
            IrType::Bool,
            Rvalue::Compare(CmpOp::Eq, x.clone(), y.clone()),
            loc,
        );
        if equality {
            self.branch_or_set(same, order, UNORDERED, done, loc);
        } else {
            let (differ, next) = (self.new_block(), self.new_block());
            self.terminate(
                TerminatorKind::Branch {
                    condition: same,
                    then: next,
                    otherwise: differ,
                },
                loc,
            );
            self.switch_to(differ);
            let after = self.temp(IrType::Bool, Rvalue::Compare(CmpOp::Gt, x.clone(), y), loc);
            self.branch_or_set(after, order, LESS, done, loc);
            self.set_order(order, GREATER, loc);
            self.goto(done, loc);
            self.switch_to(next);
        }
        let after = self.new_block();
        for (variant, (_, parts)) in parts.into_iter().enumerate() {
            if parts.is_empty() {
                continue;
            }
            let (inside, other) = (self.new_block(), self.new_block());
            let this_one = self.temp(
                IrType::Bool,
                Rvalue::Compare(
                    CmpOp::Eq,
                    x.clone(),
                    Operand::Const(Constant::Int(variant as i128, IntKind::U32)),
                ),
                loc,
            );
            self.terminate(
                TerminatorKind::Branch {
                    condition: this_one,
                    then: inside,
                    otherwise: other,
                },
                loc,
            );
            self.switch_to(inside);
            let variant = Some(variant as u32);
            for (_, index, part) in parts {
                let (x, y) = (field(&a, variant, index), field(&b, variant, index));
                self.order_part((x, y), &part, (order, done), equality, span, loc)?;
            }
            self.goto(after, loc);
            self.switch_to(other);
        }
        self.goto(after, loc);
        self.switch_to(after);
        Ok(())
    }

    /// Compares one part: by its own method, its derived one, or in place.
    fn order_part(
        &mut self,
        (mut x, mut y): (Place, Place),
        ty: &Type,
        (order, done): (u32, u32),
        equality: bool,
        span: Span,
        loc: Loc,
    ) -> Lowered<()> {
        let mut ty = ty.clone();
        loop {
            match ty {
                // A `&str` compares as text, where it is.
                Type::Reference { ref target, .. } if **target == Type::Str => break,
                Type::Reference { target, .. } => ty = *target,
                Type::Named(key, mut arguments) if is_box(&key) && !arguments.is_empty() => {
                    ty = arguments.swap_remove(0);
                }
                _ => break,
            }
            x.projections.push(Projection::Deref);
            y.projections.push(Projection::Deref);
        }
        if let Some(element) = self.list_element(&ty, span)? {
            return self.order_list((x, y), &element, (order, done), equality, span, loc);
        }
        let name = if equality { "eq" } else { "cmp" };
        let symbol = match &ty {
            Type::Named(key, arguments)
                if self
                    .cx
                    .index
                    .methods
                    .contains_key(&(Lowerer::union_of(key), name.to_owned())) =>
            {
                let key = Lowerer::union_of(key);
                Some(
                    self.cx
                        .method_symbol(&key, name, arguments)
                        .map_err(|error| self.at(span, error))?,
                )
            }
            ty if self.cx.derives(ty, name) => {
                Some(self.cx.derived_symbol(ty, name, self.module, span)?)
            }
            _ => None,
        };
        let ir = self.ir_type(&ty, span)?;
        let Some(symbol) = symbol else {
            return self.order_fields(x, y, ir, order, done, (DEPTH, equality), span, loc);
        };
        let refer = |this: &mut Self, place| {
            this.temp(
                IrType::ptr(false, ir.clone()),
                Rvalue::Ref {
                    mutable: false,
                    place,
                },
                loc,
            )
        };
        let args = vec![refer(self, x), refer(self, y)];
        if equality {
            let same = self.call_symbol(symbol, args, IrType::Bool, loc);
            self.branch_or_set(same, order, UNORDERED, done, loc);
            return Ok(());
        }
        let ordering = self.ordering_type(span)?;
        let result = self.local(ordering.clone(), None);
        let value = self.call_symbol(symbol, args, ordering.clone(), loc);
        self.assign(Place::local(result), Rvalue::Use(value), loc);
        let held = self.temp(
            IrType::Int(IntKind::U32),
            Rvalue::Discriminant(Place::local(result)),
            loc,
        );
        for (variant, value) in [("Less", LESS), ("Greater", GREATER)] {
            let index = self.cx.variant(&ordering, variant).unwrap_or_default();
            let other = self.temp(
                IrType::Bool,
                Rvalue::Compare(
                    CmpOp::Ne,
                    held.clone(),
                    Operand::Const(Constant::Int(index as i128, IntKind::U32)),
                ),
                loc,
            );
            self.branch_or_set(other, order, value, done, loc);
        }
        Ok(())
    }

    /// The element type of `ty` when it is a `Vec`.
    pub(super) fn list_element(&mut self, ty: &Type, span: Span) -> Lowered<Option<Type>> {
        let Type::Named(_, arguments) = ty else {
            return Ok(None);
        };
        let Some(element) = arguments.first() else {
            return Ok(None);
        };
        let IrType::Named(index) = self.ir_type(ty, span)? else {
            return Ok(None);
        };
        let list = self.cx.module.types[index as usize].collection == Some(ir::Collection::List);
        Ok(list.then(|| element.clone()))
    }

    /// Two `Vec`s: their elements in index order, each through its own
    /// `eq` or `cmp`, then their lengths, as the interpreter compares them.
    /// An element of the type being compared calls the method being made,
    /// so a type that holds a `Vec` of itself compares at any depth.
    pub(super) fn order_list(
        &mut self,
        (x, y): (Place, Place),
        element: &Type,
        (order, done): (u32, u32),
        equality: bool,
        span: Span,
        loc: Loc,
    ) -> Lowered<()> {
        let (count_x, count_y) = (field(&x, None, 1), field(&y, None, 1));
        let usize = IrType::Int(IntKind::Usize);
        let position = self.local(usize, None);
        self.assign(
            Place::local(position),
            Rvalue::Use(Operand::Const(Constant::Int(0, IntKind::Usize))),
            loc,
        );
        let (head, inside, after) = (self.new_block(), self.new_block(), self.new_block());
        self.terminate(TerminatorKind::Goto(head), loc);
        self.switch_to(head);
        let below = |this: &mut Self, count: &Place| {
            this.temp(
                IrType::Bool,
                Rvalue::Compare(
                    CmpOp::Lt,
                    Operand::Copy(Place::local(position)),
                    Operand::Copy(count.clone()),
                ),
                loc,
            )
        };
        let in_x = below(self, &count_x);
        let in_y = below(self, &count_y);
        let both = self.temp(IrType::Bool, Rvalue::Binary(BinOp::And, in_x, in_y), loc);
        self.terminate(
            TerminatorKind::Branch {
                condition: both,
                then: inside,
                otherwise: after,
            },
            loc,
        );
        self.switch_to(inside);
        let mut a = field(&x, None, 0);
        a.projections.push(Projection::Index(position));
        let mut b = field(&y, None, 0);
        b.projections.push(Projection::Index(position));
        self.order_part((a, b), element, (order, done), equality, span, loc)?;
        self.assign(
            Place::local(position),
            Rvalue::Binary(
                BinOp::Add,
                Operand::Copy(Place::local(position)),
                Operand::Const(Constant::Int(1, IntKind::Usize)),
            ),
            loc,
        );
        self.terminate(TerminatorKind::Goto(head), loc);
        self.switch_to(after);
        let ir = IrType::Int(IntKind::Usize);
        self.order_fields(
            count_x,
            count_y,
            ir,
            order,
            done,
            (DEPTH, equality),
            span,
            loc,
        )
    }

    // ----- clone -------------------------------------------------------

    /// A new value with a clone of each part of the value at `this`.
    fn clone_whole(
        &mut self,
        this: Place,
        ty: &IrType,
        parts: Vec<(Option<String>, Vec<Part>)>,
        span: Span,
        loc: Loc,
    ) -> Lowered<Operand> {
        let index = match ty {
            IrType::Named(index) => Some(*index),
            _ => None,
        };
        let union = index.is_some_and(|index| {
            matches!(
                self.cx.module.types[index as usize].kind,
                crate::ir::TypeDefKind::Union(_)
            )
        });
        if !union {
            let parts = parts.into_iter().next().map(|(_, parts)| parts);
            let mut values = Vec::new();
            for (_, field_index, part) in parts.unwrap_or_default() {
                values.push(self.clone_part(field(&this, None, field_index), &part, span, loc)?);
            }
            let kind = match index {
                Some(index) => AggregateKind::Record(index),
                None => AggregateKind::Tuple,
            };
            return Ok(self.temp(ty.clone(), Rvalue::Aggregate(kind, values), loc));
        }
        let union = index.unwrap_or_default();
        let result = self.local(ty.clone(), None);
        let held = self.temp(
            IrType::Int(IntKind::U32),
            Rvalue::Discriminant(this.clone()),
            loc,
        );
        let after = self.new_block();
        for (variant, (_, parts)) in parts.into_iter().enumerate() {
            let (inside, other) = (self.new_block(), self.new_block());
            let this_one = self.temp(
                IrType::Bool,
                Rvalue::Compare(
                    CmpOp::Eq,
                    held.clone(),
                    Operand::Const(Constant::Int(variant as i128, IntKind::U32)),
                ),
                loc,
            );
            self.terminate(
                TerminatorKind::Branch {
                    condition: this_one,
                    then: inside,
                    otherwise: other,
                },
                loc,
            );
            self.switch_to(inside);
            let mut values = Vec::new();
            for (_, field_index, part) in parts {
                let place = field(&this, Some(variant as u32), field_index);
                values.push(self.clone_part(place, &part, span, loc)?);
            }
            let kind = AggregateKind::Variant(union, variant as u32);
            self.assign(Place::local(result), Rvalue::Aggregate(kind, values), loc);
            self.goto(after, loc);
            self.switch_to(other);
        }
        self.terminate(
            TerminatorKind::Abort(crate::ir::AbortKind::Unreachable),
            loc,
        );
        self.switch_to(after);
        Ok(Operand::Move(Place::local(result)))
    }

    /// A clone of one part: a copy, its own `clone` or its derived one.
    fn clone_part(&mut self, place: Place, ty: &Type, span: Span, loc: Loc) -> Lowered<Operand> {
        let ir = self.ir_type(ty, span)?;
        if self.cx.is_copy(&ir) {
            return Ok(self.read(place, ir, loc));
        }
        let symbol = match ty {
            Type::Named(key, arguments)
                if self
                    .cx
                    .index
                    .methods
                    .contains_key(&(Lowerer::union_of(key), "clone".to_owned())) =>
            {
                let key = Lowerer::union_of(key);
                self.cx
                    .method_symbol(&key, "clone", arguments)
                    .map_err(|error| self.at(span, error))?
            }
            ty if self.cx.derives(ty, "clone") => {
                self.cx.derived_symbol(ty, "clone", self.module, span)?
            }
            ty => {
                return Err(self.error(
                    span,
                    format!("a clone of `{}`", crate::typecheck::display_type(ty)),
                ))
            }
        };
        let this = self.temp(
            IrType::ptr(false, ir.clone()),
            Rvalue::Ref {
                mutable: false,
                place,
            },
            loc,
        );
        Ok(self.call_symbol(symbol, vec![this], ir, loc))
    }

    // ----- show --------------------------------------------------------

    /// Writes the value at `this`: `Name { field: value, … }`, a variant's
    /// name alone when it has no fields, `(a, b)` for a tuple.
    fn show_whole(
        &mut self,
        this: Place,
        ty: &Type,
        parts: Vec<(Option<String>, Vec<Part>)>,
        span: Span,
        loc: Loc,
    ) -> Lowered<()> {
        let record_name = match ty {
            Type::Named(key, _) => Some(key.name.clone()),
            _ => None,
        };
        let union = parts.first().is_some_and(|(variant, _)| variant.is_some());
        if !union {
            let parts = parts.into_iter().next().map(|(_, parts)| parts);
            return self.show_parts(
                &this,
                None,
                record_name,
                parts.unwrap_or_default(),
                span,
                loc,
            );
        }
        let held = self.temp(
            IrType::Int(IntKind::U32),
            Rvalue::Discriminant(this.clone()),
            loc,
        );
        let after = self.new_block();
        for (variant, (name, parts)) in parts.into_iter().enumerate() {
            let (inside, other) = (self.new_block(), self.new_block());
            let this_one = self.temp(
                IrType::Bool,
                Rvalue::Compare(
                    CmpOp::Eq,
                    held.clone(),
                    Operand::Const(Constant::Int(variant as i128, IntKind::U32)),
                ),
                loc,
            );
            self.terminate(
                TerminatorKind::Branch {
                    condition: this_one,
                    then: inside,
                    otherwise: other,
                },
                loc,
            );
            self.switch_to(inside);
            let name = name.unwrap_or_default();
            if parts.is_empty() {
                self.push_text(&name, span, loc)?;
            } else {
                self.show_parts(&this, Some(variant as u32), Some(name), parts, span, loc)?;
            }
            self.goto(after, loc);
            self.switch_to(other);
        }
        self.goto(after, loc);
        self.switch_to(after);
        Ok(())
    }

    /// The parts of a record or variant named `name`, or of a tuple.
    fn show_parts(
        &mut self,
        this: &Place,
        variant: Option<u32>,
        name: Option<String>,
        parts: Vec<Part>,
        span: Span,
        loc: Loc,
    ) -> Lowered<()> {
        let Some(name) = name else {
            self.push_text("(", span, loc)?;
            for (_, index, part) in parts {
                if index > 0 {
                    self.push_text(", ", span, loc)?;
                }
                self.show_part(field(this, variant, index), &part, span, loc)?;
            }
            return self.push_text(")", span, loc);
        };
        if parts.is_empty() {
            return self.push_text(&format!("{name} {{}}"), span, loc);
        }
        self.push_text(&format!("{name} {{"), span, loc)?;
        for (field_name, index, part) in parts {
            let lead = if index == 0 { " " } else { ", " };
            let field_name = field_name.unwrap_or_default();
            self.push_text(&format!("{lead}{field_name}: "), span, loc)?;
            self.show_part(field(this, variant, index), &part, span, loc)?;
        }
        self.push_text(" }", span, loc)
    }

    /// Writes one part: text quoted, any other by its own `show` or its
    /// derived one.
    fn show_part(&mut self, mut place: Place, ty: &Type, span: Span, loc: Loc) -> Lowered<()> {
        let mut ty = ty.clone();
        while let Type::Reference { target, .. } = ty {
            if *target == Type::Str {
                let text = self.read(place, IrType::ptr(false, IrType::Str), loc);
                return self.call_prelude("pushQuoted", text, span, loc);
            }
            place.projections.push(Projection::Deref);
            ty = *target;
        }
        if ty == Type::Char {
            let c = self.read(place, IrType::Char, loc);
            return self.call_prelude("pushQuotedChar", c, span, loc);
        }
        if let Type::Named(key, _) = &ty {
            if crate::typecheck::is_prelude_type(key, "String") {
                let text = self.text_of_string(&place, loc);
                return self.call_prelude("pushQuoted", text, span, loc);
            }
        }
        let owner = crate::typecheck::method_owner(&ty).map(|key| Lowerer::union_of(&key));
        let symbol = match (&owner, &ty) {
            (Some(key), _)
                if self
                    .cx
                    .index
                    .methods
                    .contains_key(&(key.clone(), "show".to_owned())) =>
            {
                let arguments = match &ty {
                    Type::Named(_, arguments) => arguments.clone(),
                    _ => Vec::new(),
                };
                self.cx
                    .method_symbol(key, "show", &arguments)
                    .map_err(|error| self.at(span, error))?
            }
            (_, ty) if self.cx.derives(ty, "show") => {
                self.cx.derived_symbol(ty, "show", self.module, span)?
            }
            (_, ty) => {
                return Err(self.error(
                    span,
                    format!("a `show` of `{}`", crate::typecheck::display_type(ty)),
                ))
            }
        };
        let ir = self.ir_type(&ty, span)?;
        let this = self.temp(
            IrType::ptr(false, ir),
            Rvalue::Ref {
                mutable: false,
                place,
            },
            loc,
        );
        let out = Operand::Copy(Place::local(1));
        self.call_symbol(symbol, vec![this, out], IrType::Unit, loc);
        Ok(())
    }

    // ----- hash ---------------------------------------------------------

    /// Gives each part to the state in declaration order; a union's
    /// variant index first, as a `u64` (02 §07.06.12).
    fn hash_whole(
        &mut self,
        this: Place,
        parts: Vec<(Option<String>, Vec<Part>)>,
        span: Span,
        loc: Loc,
    ) -> Lowered<()> {
        let union = parts.first().is_some_and(|(variant, _)| variant.is_some());
        if !union {
            for (_, parts) in parts {
                for (_, index, part) in parts {
                    self.hash_part(field(&this, None, index), &part, span, loc)?;
                }
            }
            return Ok(());
        }
        let held = self.temp(
            IrType::Int(IntKind::U32),
            Rvalue::Discriminant(this.clone()),
            loc,
        );
        let after = self.new_block();
        for (variant, (_, parts)) in parts.into_iter().enumerate() {
            let (inside, other) = (self.new_block(), self.new_block());
            let this_one = self.temp(
                IrType::Bool,
                Rvalue::Compare(
                    CmpOp::Eq,
                    held.clone(),
                    Operand::Const(Constant::Int(variant as i128, IntKind::U32)),
                ),
                loc,
            );
            self.terminate(
                TerminatorKind::Branch {
                    condition: this_one,
                    then: inside,
                    otherwise: other,
                },
                loc,
            );
            self.switch_to(inside);
            let index = Operand::Const(Constant::Int(variant as i128, IntKind::U64));
            self.call_prelude("hashWord", index, span, loc)?;
            for (_, field_index, part) in parts {
                let place = field(&this, Some(variant as u32), field_index);
                self.hash_part(place, &part, span, loc)?;
            }
            self.goto(after, loc);
            self.switch_to(other);
        }
        self.goto(after, loc);
        self.switch_to(after);
        Ok(())
    }

    /// Gives one part to the state by its own `hash` or its derived one.
    fn hash_part(&mut self, mut place: Place, ty: &Type, span: Span, loc: Loc) -> Lowered<()> {
        let mut ty = ty.clone();
        while let Type::Reference { target, .. } = ty {
            place.projections.push(Projection::Deref);
            ty = *target;
        }
        let owner = crate::typecheck::method_owner(&ty).map(|key| Lowerer::union_of(&key));
        let symbol = match (&owner, &ty) {
            (Some(key), _)
                if self
                    .cx
                    .index
                    .methods
                    .contains_key(&(key.clone(), "hash".to_owned())) =>
            {
                let arguments = match &ty {
                    Type::Named(_, arguments) => arguments.clone(),
                    _ => Vec::new(),
                };
                self.cx
                    .method_symbol(key, "hash", &arguments)
                    .map_err(|error| self.at(span, error))?
            }
            (_, ty) if self.cx.derives(ty, "hash") => {
                self.cx.derived_symbol(ty, "hash", self.module, span)?
            }
            (_, ty) => {
                return Err(self.error(
                    span,
                    format!("a `hash` of `{}`", crate::typecheck::display_type(ty)),
                ))
            }
        };
        let ir = self.ir_type(&ty, span)?;
        let this = self.temp(
            IrType::ptr(false, ir),
            Rvalue::Ref {
                mutable: false,
                place,
            },
            loc,
        );
        let state = Operand::Copy(Place::local(1));
        self.call_symbol(symbol, vec![this, state], IrType::Unit, loc);
        Ok(())
    }

    /// A `&str` of the text a `String` at `place` holds: its buffer
    /// (field 0) and length (field 1).
    fn text_of_string(&mut self, place: &Place, loc: Loc) -> Operand {
        let zero = self.local(IrType::Int(IntKind::Usize), None);
        self.assign(
            Place::local(zero),
            Rvalue::Use(Operand::Const(Constant::Int(0, IntKind::Usize))),
            loc,
        );
        let mut start = field(place, None, 0);
        start.projections.push(Projection::Index(zero));
        self.temp(
            IrType::ptr(false, IrType::Str),
            Rvalue::MakeSlice {
                kind: crate::ir::SliceKind::Text,
                start,
                length: Operand::Copy(field(place, None, 1)),
            },
            loc,
        )
    }

    /// `String.push(out, text)`.
    fn push_text(&mut self, text: &str, span: Span, loc: Loc) -> Lowered<()> {
        let string = SymbolKey {
            module: vec![crate::project::PRELUDE_MODULE.to_owned()],
            name: "String".to_owned(),
            kind: SymbolKind::Type,
        };
        let symbol = self
            .cx
            .method_symbol(&string, "push", &[prelude_named("Global", Vec::new())])
            .map_err(|error| self.at(span, error))?;
        let out = Operand::Copy(Place::local(1));
        let text = Operand::Const(Constant::Str(text.to_owned()));
        self.call_symbol(symbol, vec![out, text], IrType::Unit, loc);
        Ok(())
    }

    /// The prelude function `name(out, value)`.
    fn call_prelude(&mut self, name: &str, value: Operand, span: Span, loc: Loc) -> Lowered<()> {
        let key = SymbolKey {
            module: vec![crate::project::PRELUDE_MODULE.to_owned()],
            name: name.to_owned(),
            kind: SymbolKind::Function,
        };
        let symbol = self
            .cx
            .function_symbol(&key, &[])
            .map_err(|error| self.at(span, error))?;
        let out = Operand::Copy(Place::local(1));
        self.call_symbol(symbol, vec![out, value], IrType::Unit, loc);
        Ok(())
    }
}

/// The value a pointer parameter points at.
fn pointee(parameter: u32) -> Place {
    Place {
        root: Root::Local(parameter),
        projections: vec![Projection::Deref],
    }
}

/// Field `index` of the value at `place`, in `variant` for a union.
fn field(place: &Place, variant: Option<u32>, index: u32) -> Place {
    let mut place = place.clone();
    if let Some(variant) = variant {
        place.projections.push(Projection::Variant(variant));
    }
    place.projections.push(Projection::Field(index));
    place
}

fn is_box(key: &SymbolKey) -> bool {
    crate::typecheck::read_through_entry(key).is_some_and(|entry| entry.owns)
}

fn prelude_named(name: &str, arguments: Vec<Type>) -> Type {
    Type::Named(
        SymbolKey {
            module: vec![crate::project::PRELUDE_MODULE.to_owned()],
            name: name.to_owned(),
            kind: SymbolKind::Type,
        },
        arguments,
    )
}

/// `String<Global>`.
fn string_type() -> Type {
    prelude_named("String", vec![prelude_named("Global", Vec::new())])
}
