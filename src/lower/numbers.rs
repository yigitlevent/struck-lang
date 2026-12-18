//! Methods of numbers (06 §15.09):
//! the methods every scalar has built in, as the interpreter's
//! `builtin_method` runs them. `cmp`, `eq` and `clone` of any scalar; the
//! integer `wrapping…` operations wrap, `saturating…` stop at the type's
//! bounds, and `checked…` give `None` where `+` would abort.

use super::{FnLowerer, Lowered, Value};
use crate::ast::Expression;
use crate::ir::{
    AggregateKind, BinOp, CastKind, CmpOp, Constant, FloatKind, IntKind, IrType, Loc, Operand,
    Place, Projection, Root, Rvalue, TerminatorKind,
};
use crate::source::Span;
use crate::typecheck::Type;

/// The smallest and largest values of `kind`, as the IR writes them (a
/// 128-bit constant is its bits: `u128`'s largest is `-1`).
fn bounds(kind: IntKind) -> (i128, i128) {
    let bits = kind.bits();
    match (kind.signed(), bits) {
        (true, 128) => (i128::MIN, i128::MAX),
        (false, 128) => (0, -1),
        (true, _) => (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1),
        (false, _) => (0, (1i128 << bits) - 1),
    }
}

impl<'a> FnLowerer<'_, 'a> {
    /// An operator on a value of a user type (`a + b`, `-a`, `a += b`):
    /// a call of the operator trait's method `name` of `owner`'s type, of
    /// the impl the checker picked for the operator at `site` (01
    /// §05.04.02 "How an operator is resolved"), as the interpreter calls
    /// it. `None` when `owner`'s type isn't named.
    pub(super) fn operator_method(
        &mut self,
        (site, owner): (&'a Expression, &'a Expression),
        name: &str,
        args: Vec<Operand>,
        result: IrType,
        loc: Loc,
    ) -> Lowered<Value> {
        let mut checked = self.checked_type(self.key(owner.id));
        while let Some(Type::Reference { target, .. }) = checked {
            checked = Some(*target);
        }
        let Some(Type::Named(key, arguments)) = checked else {
            return Err(self.unsupported(owner.span, "an operator on this type"));
        };
        let types = &self.cx.checked.analysis.types;
        let wanted: Option<Vec<Type>> = types
            .operator_impls
            .get(&self.key(site.id))
            .filter(|picked| !picked.is_empty())
            .map(|picked| {
                picked
                    .iter()
                    .map(|argument| types.instantiate(argument, &self.subst))
                    .collect()
            });
        let symbol = self
            .cx
            .impl_method_symbol(
                &super::Lowerer::union_of(&key),
                name,
                &arguments,
                wanted.as_deref(),
            )
            .map_err(|error| self.at(owner.span, error))?;
        Ok(self.finish_call(crate::ir::Callee::Direct(symbol), args, result, loc))
    }

    /// An operand of an operator on a user type. A borrowed `this`
    /// (`let f(this)`), which the checker types as the value, is read
    /// through: a copy, since only a `Copy` type's operator can take it.
    pub(super) fn operator_operand(&mut self, operand: &'a Expression) -> Lowered<Value> {
        if let Some((place, ty @ IrType::Ptr { .. })) = self.place(operand)? {
            if matches!(self.type_of(operand)?, IrType::Named(_)) {
                let (place, _) = self.deref_all(place, ty);
                return Ok(Some(Operand::Copy(place)));
            }
        }
        self.expression(operand)
    }

    /// `value.name(arguments)` where `value` is a scalar (after its
    /// references): the built-in methods of numbers, `bool` and `char`.
    pub(super) fn scalar_method(
        &mut self,
        call: &'a Expression,
        receiver: &'a Expression,
        name: &str,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        if arguments
            .iter()
            .any(|argument| matches!(argument.kind, crate::ast::ExpressionKind::Placeholder))
        {
            return self.scalar_partial(call, receiver, name, arguments, loc);
        }
        let Some((place, ty)) = self.place_or_temporary(receiver, loc)? else {
            return Ok(None);
        };
        let (place, ty) = self.deref_all(place, ty);
        let a = self.temp(ty.clone(), Rvalue::Use(Operand::Copy(place)), loc);
        let mut values = Vec::new();
        for argument in arguments {
            let argument_type = self.type_of(argument)?;
            let Some(value) = self.expression(argument)? else {
                return Ok(None);
            };
            let holder = self.local(argument_type.clone(), None);
            self.assign(Place::local(holder), Rvalue::Use(value), loc);
            let (place, _) = self.deref_all(Place::local(holder), argument_type);
            values.push(Operand::Copy(place));
        }
        let result = self.type_of(call)?;
        self.scalar_operation(call.span, name, a, ty, values, result, loc)
            .map(Some)
    }

    /// `n.wrappingAdd($)`: a partial application of a scalar's method. A
    /// generated function per type and method does what the call would
    /// (`struck.i32.wrappingAdd`), and the closure holds the receiver and
    /// the arguments given, as any partial application's does.
    fn scalar_partial(
        &mut self,
        call: &'a Expression,
        receiver: &'a Expression,
        name: &str,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let Some((place, ty)) = self.place_or_temporary(receiver, loc)? else {
            return Ok(None);
        };
        let (place, ty) = self.deref_all(place, ty);
        let a = self.temp(ty.clone(), Rvalue::Use(Operand::Copy(place)), loc);
        let mut parameters = Vec::new();
        for argument in arguments {
            parameters.push(self.type_of(argument)?);
        }
        let Some(Type::Closure { result, .. }) = self.checked_type(self.key(call.id)) else {
            return Err(self.error(call.span, "a partial application with no closure type"));
        };
        let result = self.ir_type(&result, call.span)?;
        let owner = match &ty {
            IrType::Int(kind) => format!("{kind:?}").to_lowercase(),
            IrType::Float(kind) => format!("{kind:?}").to_lowercase(),
            IrType::Bool => "bool".to_owned(),
            IrType::Char => "char".to_owned(),
            _ => return Err(self.unsupported(call.span, "a partial application of this method")),
        };
        let symbol = format!("struck.{owner}.{name}");
        if self.cx.queued.insert(symbol.clone()) {
            let mut body = super::FnLowerer {
                cx: &mut *self.cx,
                module: self.module,
                function: None,
                initializer: None,
                symbol: symbol.clone(),
                params: 1 + parameters.len() as u32,
                locals: Vec::new(),
                blocks: Vec::new(),
                current: 0,
                vars: std::collections::HashMap::new(),
                result: result.clone(),
                stack: Vec::new(),
                subst: super::Subst::clone(&self.subst),
                lambda: None,
                captured: std::collections::HashMap::new(),
                evaluated: std::collections::HashMap::new(),
                piped: None,
                preset: None,
                plans: std::collections::HashMap::new(),
                sequences: Vec::new(),
                chains: Vec::new(),
                bind_log: None,
                derived: None,
                writing: false,
            };
            let at = body.loc(call.span);
            body.new_block();
            let this = body.local(ty.clone(), Some("this".to_owned()));
            let mut values = Vec::new();
            for parameter in &parameters {
                let local = body.local(parameter.clone(), None);
                let (place, _) = body.deref_all(Place::local(local), parameter.clone());
                values.push(Operand::Copy(place));
            }
            let value = body.scalar_operation(
                call.span,
                name,
                Operand::Copy(Place::local(this)),
                ty.clone(),
                values,
                result,
                at,
            )?;
            body.terminate(TerminatorKind::Return(value), at);
            let function = body.finish(call.span)?;
            self.cx.module.functions.push(function);
        }
        self.partial(
            call,
            crate::ir::Callee::Direct(symbol),
            vec![a],
            arguments,
            loc,
        )
    }

    /// What `a.name(values…)` gives, for a scalar `a` of type `ty`.
    #[allow(clippy::too_many_arguments)]
    fn scalar_operation(
        &mut self,
        span: crate::source::Span,
        name: &str,
        a: Operand,
        ty: IrType,
        values: Vec<Operand>,
        result: IrType,
        loc: Loc,
    ) -> Lowered<Operand> {
        let kind = match ty {
            IrType::Int(kind) => Some(kind),
            _ => None,
        };
        let value = match (name, values.as_slice(), kind) {
            ("eq", [b], _) => {
                self.temp(IrType::Bool, Rvalue::Compare(CmpOp::Eq, a, b.clone()), loc)
            }
            ("clone", [], _) => a,
            ("cmp", [b], _) => match &ty {
                IrType::Float(float) => {
                    let x = self.total_order_key(a, *float, loc);
                    let y = self.total_order_key(b.clone(), *float, loc);
                    self.scalar_cmp(x, y, result, loc)
                }
                _ => self.scalar_cmp(a, b.clone(), result, loc),
            },
            ("rotateLeft" | "rotateRight", [n], Some(kind)) => {
                self.rotate(kind, a, n.clone(), name == "rotateLeft", loc)
            }
            ("wrappingNeg", [], Some(kind)) => self.temp(
                ty,
                Rvalue::Binary(BinOp::Sub, Operand::Const(Constant::Int(0, kind)), a),
                loc,
            ),
            ("checkedNeg", [], Some(kind)) => self.checked_option(
                BinOp::Sub,
                kind,
                Operand::Const(Constant::Int(0, kind)),
                a,
                result,
                loc,
            ),
            (_, [b], Some(kind)) => {
                let Some((family, op)) = Self::named_operation(name) else {
                    return Err(
                        self.unsupported(span, &format!("the method `{name}` of an integer"))
                    );
                };
                match family {
                    "wrapping" => self.temp(ty, Rvalue::Binary(op, a, b.clone()), loc),
                    "saturating" => self.saturating(op, kind, a, b.clone(), loc),
                    _ => self.checked_option(op, kind, a, b.clone(), result, loc),
                }
            }
            _ => {
                return Err(
                    self.unsupported(span, &format!("the method `{name}` of a builtin type"))
                )
            }
        };
        Ok(value)
    }

    /// `wrappingAdd` is (`wrapping`, `Add`), and so on.
    fn named_operation(name: &str) -> Option<(&'static str, BinOp)> {
        let (family, rest) = ["wrapping", "saturating", "checked"]
            .into_iter()
            .find_map(|family| name.strip_prefix(family).map(|rest| (family, rest)))?;
        let op = match rest {
            "Add" => BinOp::Add,
            "Sub" => BinOp::Sub,
            "Mul" => BinOp::Mul,
            "Div" if family == "checked" => BinOp::Div,
            "Rem" if family == "checked" => BinOp::Rem,
            _ => return None,
        };
        Some((family, op))
    }

    /// A local set to `yes` when `condition` holds and to `no` otherwise.
    pub(super) fn pick(
        &mut self,
        ty: IrType,
        condition: Operand,
        yes: Rvalue,
        no: Rvalue,
        loc: Loc,
    ) -> Operand {
        let destination = self.local(ty, None);
        let then = self.new_block();
        let otherwise = self.new_block();
        let join = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition,
                then,
                otherwise,
            },
            loc,
        );
        for (block, value) in [(then, yes), (otherwise, no)] {
            self.switch_to(block);
            self.assign(Place::local(destination), value, loc);
            self.goto(join, loc);
        }
        self.switch_to(join);
        Operand::Copy(Place::local(destination))
    }

    /// The integer whose signed order is how `cmp` orders `value`, a float
    /// of `kind`: IEEE 754 `totalOrder` with every NaN taken as the positive
    /// quiet NaN (04 §11.02.13). The bits below the sign are flipped when
    /// the sign is set.
    pub(super) fn total_order_key(&mut self, value: Operand, kind: FloatKind, loc: Loc) -> Operand {
        let (int, unsigned, nan) = match kind {
            FloatKind::F16 => (IntKind::I16, IntKind::U16, 0x7e00),
            FloatKind::F32 => (IntKind::I32, IntKind::U32, 0x7fc0_0000),
            FloatKind::F64 => (IntKind::I64, IntKind::U64, 0x7ff8_0000_0000_0000),
        };
        let (signed_ty, unsigned_ty) = (IrType::Int(int), IrType::Int(unsigned));
        let bits = self.temp(
            signed_ty.clone(),
            Rvalue::Cast(CastKind::Bits, value.clone(), signed_ty.clone()),
            loc,
        );
        let width = i128::from(int.bits());
        let sign = self.temp(
            signed_ty.clone(),
            Rvalue::Binary(
                BinOp::Shr,
                bits.clone(),
                Operand::Const(Constant::Int(width - 1, int)),
            ),
            loc,
        );
        let sign = self.temp(
            unsigned_ty.clone(),
            Rvalue::Cast(CastKind::IntToInt, sign, unsigned_ty.clone()),
            loc,
        );
        let mask = self.temp(
            unsigned_ty,
            Rvalue::Binary(BinOp::Shr, sign, Operand::Const(Constant::Int(1, unsigned))),
            loc,
        );
        let mask = self.temp(
            signed_ty.clone(),
            Rvalue::Cast(CastKind::IntToInt, mask, signed_ty.clone()),
            loc,
        );
        let key = self.temp(
            signed_ty.clone(),
            Rvalue::Binary(BinOp::Xor, bits, mask),
            loc,
        );
        let is_nan = self.temp(
            IrType::Bool,
            Rvalue::Compare(CmpOp::Ne, value.clone(), value),
            loc,
        );
        self.pick(
            signed_ty,
            is_nan,
            Rvalue::Use(Operand::Const(Constant::Int(nan, int))),
            Rvalue::Use(key),
            loc,
        )
    }

    /// `a.cmp(&b)`: `Less`, `Equal` or `Greater`.
    fn scalar_cmp(&mut self, a: Operand, b: Operand, ordering: IrType, loc: Loc) -> Operand {
        let IrType::Named(union) = ordering else {
            return Operand::Const(Constant::Unit);
        };
        let variant = |this: &Self, name| {
            Rvalue::Aggregate(
                AggregateKind::Variant(union, this.cx.variant(&ordering, name).unwrap_or_default()),
                Vec::new(),
            )
        };
        let equal = self.temp(
            IrType::Bool,
            Rvalue::Compare(CmpOp::Eq, a.clone(), b.clone()),
            loc,
        );
        let (is_equal, is_greater) = (variant(self, "Equal"), variant(self, "Greater"));
        let other = self.local(ordering.clone(), None);
        let less = self.temp(IrType::Bool, Rvalue::Compare(CmpOp::Lt, a, b), loc);
        let (is_less, not_less) = (variant(self, "Less"), is_greater);
        let unequal = self.pick(ordering.clone(), less, is_less, not_less, loc);
        self.assign(Place::local(other), Rvalue::Use(unequal), loc);
        self.pick(
            ordering,
            equal,
            is_equal,
            Rvalue::Use(Operand::Copy(Place::local(other))),
            loc,
        )
    }

    /// `(result, overflowed)` of `a op b`.
    fn with_overflow(
        &mut self,
        op: BinOp,
        kind: IntKind,
        a: Operand,
        b: Operand,
        loc: Loc,
    ) -> (Operand, Operand) {
        let pair = self.local(IrType::Tuple(vec![IrType::Int(kind), IrType::Bool]), None);
        self.assign(Place::local(pair), Rvalue::Checked(op, a, b), loc);
        let field = |index| {
            Operand::Copy(Place {
                root: Root::Local(pair),
                projections: vec![Projection::Field(index)],
            })
        };
        (field(0), field(1))
    }

    /// `a.saturatingAdd(b)` and the like: on overflow, the bound the
    /// exact result passed (`b`'s sign says which, or the operands' signs
    /// for `Mul`), as the interpreter clamps.
    fn saturating(
        &mut self,
        op: BinOp,
        kind: IntKind,
        a: Operand,
        b: Operand,
        loc: Loc,
    ) -> Operand {
        let ty = IrType::Int(kind);
        let (result, overflowed) = self.with_overflow(op, kind, a.clone(), b.clone(), loc);
        let zero = Operand::Const(Constant::Int(0, kind));
        let upward = match op {
            BinOp::Add => self.temp(IrType::Bool, Rvalue::Compare(CmpOp::Gt, b, zero), loc),
            BinOp::Sub => self.temp(IrType::Bool, Rvalue::Compare(CmpOp::Lt, b, zero), loc),
            _ => {
                let a_negative = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(CmpOp::Lt, a, zero.clone()),
                    loc,
                );
                let b_negative = self.temp(IrType::Bool, Rvalue::Compare(CmpOp::Lt, b, zero), loc);
                self.temp(
                    IrType::Bool,
                    Rvalue::Compare(CmpOp::Eq, a_negative, b_negative),
                    loc,
                )
            }
        };
        let (min, max) = bounds(kind);
        let bound = self.pick(
            ty.clone(),
            upward,
            Rvalue::Use(Operand::Const(Constant::Int(max, kind))),
            Rvalue::Use(Operand::Const(Constant::Int(min, kind))),
            loc,
        );
        self.pick(ty, overflowed, Rvalue::Use(bound), Rvalue::Use(result), loc)
    }

    /// `a.checkedAdd(b)` and the like: `None` where the operator would
    /// abort (overflow, or division by zero), `Some` of the result
    /// otherwise.
    fn checked_option(
        &mut self,
        op: BinOp,
        kind: IntKind,
        a: Operand,
        b: Operand,
        option: IrType,
        loc: Loc,
    ) -> Operand {
        let IrType::Named(union) = option else {
            return Operand::Const(Constant::Unit);
        };
        let some = self.cx.variant(&option, "Some").unwrap_or_default();
        let none = self.cx.variant(&option, "None").unwrap_or_default();
        let (result, failed) = match op {
            BinOp::Div | BinOp::Rem => {
                let zero = Operand::Const(Constant::Int(0, kind));
                let mut failed = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(CmpOp::Eq, b.clone(), zero),
                    loc,
                );
                if kind.signed() {
                    let (min, _) = bounds(kind);
                    let is_min = self.temp(
                        IrType::Bool,
                        Rvalue::Compare(
                            CmpOp::Eq,
                            a.clone(),
                            Operand::Const(Constant::Int(min, kind)),
                        ),
                        loc,
                    );
                    let is_minus_one = self.temp(
                        IrType::Bool,
                        Rvalue::Compare(
                            CmpOp::Eq,
                            b.clone(),
                            Operand::Const(Constant::Int(-1, kind)),
                        ),
                        loc,
                    );
                    let both = self.temp(
                        IrType::Bool,
                        Rvalue::Binary(BinOp::And, is_min, is_minus_one),
                        loc,
                    );
                    failed = self.temp(IrType::Bool, Rvalue::Binary(BinOp::Or, failed, both), loc);
                }
                // Divide only where it can't trap: by one otherwise.
                let one = Operand::Const(Constant::Int(1, kind));
                let divisor = self.pick(
                    IrType::Int(kind),
                    failed.clone(),
                    Rvalue::Use(one),
                    Rvalue::Use(b),
                    loc,
                );
                let result = self.temp(IrType::Int(kind), Rvalue::Binary(op, a, divisor), loc);
                (result, failed)
            }
            _ => self.with_overflow(op, kind, a, b, loc),
        };
        self.pick(
            option,
            failed,
            Rvalue::Aggregate(AggregateKind::Variant(union, none), Vec::new()),
            Rvalue::Aggregate(AggregateKind::Variant(union, some), vec![result]),
            loc,
        )
    }

    /// `T.tryFrom(x)` for an integer `T`: `Some` of the value when it is
    /// in `T`'s range, as the interpreter decides. An integer goes to `T`
    /// and back unchanged, its sign kept; a float is finite and its whole
    /// part lies in `T`'s range. `T`'s bounds are a power of two (or 0)
    /// away from a float, so they compare exactly.
    ///
    /// `value` is of type `source`, and `result` is the `Option` made.
    pub(super) fn try_from(
        &mut self,
        span: Span,
        (value, source): (Operand, IrType),
        result: &Type,
        loc: Loc,
    ) -> Lowered<Value> {
        let option = self.ir_type(result, span)?;
        let IrType::Named(union) = option else {
            return Err(self.error(span, "`tryFrom` that doesn't make an `Option`"));
        };
        let some = self.cx.variant(&option, "Some").unwrap_or_default();
        let none = self.cx.variant(&option, "None").unwrap_or_default();
        let target = match Some(result.clone()) {
            Some(Type::Named(_, arguments)) if !arguments.is_empty() => {
                self.ir_type(&arguments[0], span)?
            }
            _ => return Err(self.error(span, "`tryFrom` with no target type")),
        };
        let IrType::Int(kind) = target else {
            return Err(self.error(span, "`tryFrom` to a type that isn't an integer"));
        };
        let value = self.temp(source.clone(), Rvalue::Use(value), loc);
        let (fits, converted) = match source {
            IrType::Int(from) => {
                let converted = self.temp(
                    target.clone(),
                    Rvalue::Cast(CastKind::IntToInt, value.clone(), target.clone()),
                    loc,
                );
                let back = self.temp(
                    source.clone(),
                    Rvalue::Cast(CastKind::IntToInt, converted.clone(), source.clone()),
                    loc,
                );
                let mut fits = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(CmpOp::Eq, back, value.clone()),
                    loc,
                );
                if from.signed() != kind.signed() {
                    // The one whose type is signed must not be negative.
                    let (signed, signed_kind) = if from.signed() {
                        (value.clone(), from)
                    } else {
                        (converted.clone(), kind)
                    };
                    let positive = self.temp(
                        IrType::Bool,
                        Rvalue::Compare(
                            CmpOp::Ge,
                            signed,
                            Operand::Const(Constant::Int(0, signed_kind)),
                        ),
                        loc,
                    );
                    fits = self.temp(
                        IrType::Bool,
                        Rvalue::Binary(BinOp::And, fits, positive),
                        loc,
                    );
                }
                (fits, converted)
            }
            IrType::Float(width) => self.float_into(value, width, &target, kind, loc),
            _ => return Err(self.error(span, "`tryFrom` of a value that isn't a number")),
        };
        Ok(Some(self.pick(
            option,
            fits,
            Rvalue::Aggregate(AggregateKind::Variant(union, some), vec![converted]),
            Rvalue::Aggregate(AggregateKind::Variant(union, none), Vec::new()),
            loc,
        )))
    }

    /// Whether the float `value` of `width`, truncated toward zero, is a
    /// value of the integer type `target` (of `kind`), and the conversion.
    /// `target`'s bounds are a power of two (or 0) away from a float, so
    /// they compare exactly.
    fn float_into(
        &mut self,
        value: Operand,
        width: FloatKind,
        target: &IrType,
        kind: IntKind,
        loc: Loc,
    ) -> (Operand, Operand) {
        let f64_ty = IrType::Float(FloatKind::F64);
        let wide = if width == FloatKind::F64 {
            value.clone()
        } else {
            self.temp(
                f64_ty.clone(),
                Rvalue::Cast(CastKind::FloatToFloat, value.clone(), f64_ty.clone()),
                loc,
            )
        };
        let bits = kind.bits();
        let float = |value: f64| Operand::Const(Constant::Float(value, FloatKind::F64));
        // The whole part is at least the minimum.
        let (low_op, low) = if !kind.signed() {
            (CmpOp::Gt, -1.0)
        } else if bits - 1 <= 52 {
            (CmpOp::Gt, -(2f64.powi(bits as i32 - 1)) - 1.0)
        } else {
            (CmpOp::Ge, -(2f64.powi(bits as i32 - 1)))
        };
        // It is below the maximum plus one.
        let high = if kind.signed() {
            2f64.powi(bits as i32 - 1)
        } else {
            2f64.powi(bits as i32)
        };
        let above = self.temp(
            IrType::Bool,
            Rvalue::Compare(low_op, wide.clone(), float(low)),
            loc,
        );
        let below = self.temp(
            IrType::Bool,
            Rvalue::Compare(CmpOp::Lt, wide, float(high)),
            loc,
        );
        let fits = self.temp(IrType::Bool, Rvalue::Binary(BinOp::And, above, below), loc);
        let converted = self.temp(
            target.clone(),
            Rvalue::Cast(CastKind::FloatToInt, value, target.clone()),
            loc,
        );
        (fits, converted)
    }

    /// `T.floor(x)` and the other roundings (06 §15.09 "Float to integer"):
    /// the float rounded to a whole float, then converted to the integer
    /// type `T` when it is in range, as `tryFrom` decides. The `try` form
    /// gives `None` out of range and the plain form panics.
    ///
    /// `value` is of type `source`, and `result` is the type made.
    pub(super) fn rounding(
        &mut self,
        span: Span,
        name: &str,
        (value, source): (Operand, IrType),
        result: &Type,
        loc: Loc,
    ) -> Lowered<Value> {
        let Some((rounding, tries)) = crate::typecheck::conversions::rounding(name) else {
            return Err(self.error(span, "a rounding with no name"));
        };
        let op = match rounding {
            "floor" => crate::ir::UnOp::Floor,
            "ceil" => crate::ir::UnOp::Ceil,
            "round" => crate::ir::UnOp::Round,
            _ => crate::ir::UnOp::Trunc,
        };
        let checked = Some(result.clone());
        let target_type = match (&checked, tries) {
            (Some(Type::Named(_, arguments)), true) if !arguments.is_empty() => {
                arguments[0].clone()
            }
            (Some(ty), false) => ty.clone(),
            _ => return Err(self.error(span, "a rounding with no target type")),
        };
        let target = self.ir_type(&target_type, span)?;
        let IrType::Int(kind) = target else {
            return Err(self.error(span, "a rounding to a type that isn't an integer"));
        };
        let IrType::Float(width) = source else {
            return Err(self.error(span, "a rounding of a value that isn't a float"));
        };
        let rounded = self.temp(source, Rvalue::Unary(op, value), loc);
        let (fits, converted) = self.float_into(rounded, width, &target, kind, loc);
        if tries {
            let option = self.ir_type(result, span)?;
            let IrType::Named(union) = option else {
                return Err(self.error(span, "a rounding that doesn't make an `Option`"));
            };
            let some = self.cx.variant(&option, "Some").unwrap_or_default();
            let none = self.cx.variant(&option, "None").unwrap_or_default();
            return Ok(Some(self.pick(
                option,
                fits,
                Rvalue::Aggregate(AggregateKind::Variant(union, some), vec![converted]),
                Rvalue::Aggregate(AggregateKind::Variant(union, none), Vec::new()),
                loc,
            )));
        }
        let outside = self.temp(IrType::Bool, Rvalue::Unary(crate::ir::UnOp::Not, fits), loc);
        let message = crate::typecheck::conversions::rounding_panic(name, &target_type);
        self.abort_if(
            outside,
            crate::ir::AbortKind::Panic(Operand::Const(Constant::Str(message))),
            loc,
        );
        Ok(Some(converted))
    }
}
