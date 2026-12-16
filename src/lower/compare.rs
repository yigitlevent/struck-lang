//! Lowering `==`, `!=` and the orderings on records, unions and tuples.
//! A type with its own `eq` or `cmp` is compared through it (01 §05.04
//! "Operators"), and a type with a derived impl through its generated
//! method (01 §05.04.07), which compares variants in declaration order and
//! then each part. Within a part, a `Box`, a `Vec` and text compare what
//! they hold; NaN and different text are unordered, so of all the
//! comparisons only `!=` holds for them.

use super::{FnLowerer, Lowered, Lowerer, Value};
use crate::ast::{BinaryOperator, Expression, ReceiverMode};
use crate::ir::{
    self, BinOp, CmpOp, Constant, IntKind, IrType, Loc, Operand, Place, Projection, Rvalue,
    TerminatorKind, TypeDefKind,
};
use crate::resolver::{SymbolKey, SymbolKind};
use crate::source::Span;
use crate::typecheck::Type;

/// How a field-by-field comparison ended, as a `u8`.
pub(super) const LESS: i128 = 0;
pub(super) const EQUAL: i128 = 1;
pub(super) const GREATER: i128 = 2;
pub(super) const UNORDERED: i128 = 3;

/// How deeply a comparison looks into fields before it stops.
pub(super) const DEPTH: usize = 64;

impl<'a> FnLowerer<'_, 'a> {
    /// `left op right` on values that aren't scalars. Both operands are
    /// borrowed: a place is compared where it is, any other value is a
    /// temporary.
    pub(super) fn compare_values(
        &mut self,
        operator: BinaryOperator,
        left: &'a Expression,
        right: &'a Expression,
        expression: &'a Expression,
        loc: Loc,
    ) -> Lowered<Value> {
        let Some((a, a_ty)) = self.place_or_temporary(left, loc)? else {
            return Ok(None);
        };
        let Some((b, b_ty)) = self.place_or_temporary(right, loc)? else {
            return Ok(None);
        };
        let (a, ty) = self.deref_all(a, a_ty);
        let (b, _) = self.deref_all(b, b_ty);
        let checked = self.checked_type(self.key(left.id));
        self.compare_places(operator, (a, b, ty), checked, expression.span, loc)
    }

    /// `left op right` on scalars that one side or both reach through a
    /// reference, as a generic value read by reference does.
    pub(super) fn compare_scalars_behind_references(
        &mut self,
        operator: BinaryOperator,
        left: &'a Expression,
        right: &'a Expression,
        loc: Loc,
    ) -> Lowered<Value> {
        let Some((a, a_ty)) = self.place_or_temporary(left, loc)? else {
            return Ok(None);
        };
        let Some((b, b_ty)) = self.place_or_temporary(right, loc)? else {
            return Ok(None);
        };
        let (a, _) = self.deref_all(a, a_ty);
        let (b, _) = self.deref_all(b, b_ty);
        let op = match operator {
            BinaryOperator::Equal => CmpOp::Eq,
            BinaryOperator::NotEqual => CmpOp::Ne,
            BinaryOperator::Less => CmpOp::Lt,
            BinaryOperator::LessEqual => CmpOp::Le,
            BinaryOperator::Greater => CmpOp::Gt,
            _ => CmpOp::Ge,
        };
        Ok(Some(self.temp(
            IrType::Bool,
            Rvalue::Compare(op, Operand::Copy(a), Operand::Copy(b)),
            loc,
        )))
    }

    /// Whether `left == right` compares a `String` with a `&str` (02
    /// §07.06.05): `Some(true)` when the `String` is on the left.
    pub(super) fn string_against_str(&self, left: &Expression, right: &Expression) -> Option<bool> {
        let text = |expression: &Expression| match self.checked_type(self.key(expression.id))? {
            Type::Named(key, _) if crate::typecheck::is_prelude_type(&key, "String") => Some(true),
            Type::Reference { target, .. } if *target == Type::Str => Some(false),
            _ => None,
        };
        let (a, b) = (text(left)?, text(right)?);
        (a != b).then_some(a)
    }

    /// `left op right`, an equality of a `String` and a `&str`: the
    /// `String`'s text, borrowed in place, against the `&str`.
    pub(super) fn compare_string_with_str(
        &mut self,
        operator: BinaryOperator,
        left: &'a Expression,
        right: &'a Expression,
        string_left: bool,
        loc: Loc,
    ) -> Lowered<Value> {
        let (string, text) = if string_left {
            (left, right)
        } else {
            (right, left)
        };
        let (a, b) = if string_left {
            let Some(a) = self.string_as_str(string)? else {
                return Ok(None);
            };
            let Some(b) = self.expression(text)? else {
                return Ok(None);
            };
            (a, b)
        } else {
            let Some(a) = self.expression(text)? else {
                return Ok(None);
            };
            let Some(b) = self.string_as_str(string)? else {
                return Ok(None);
            };
            (a, b)
        };
        let op = if operator == BinaryOperator::Equal {
            CmpOp::Eq
        } else {
            CmpOp::Ne
        };
        Ok(Some(self.temp(
            IrType::Bool,
            Rvalue::Compare(op, a, b),
            loc,
        )))
    }

    /// `a op b` on the values at two places of type `ty`, whose checker
    /// type is `checked`, as [`Self::compare_values`] compares them.
    pub(super) fn compare_places(
        &mut self,
        operator: BinaryOperator,
        (a, b, ty): (Place, Place, IrType),
        checked: Option<Type>,
        span: Span,
        loc: Loc,
    ) -> Lowered<Value> {
        let mut checked = checked;
        let equality = matches!(operator, BinaryOperator::Equal | BinaryOperator::NotEqual);
        let name = if equality { "eq" } else { "cmp" };
        // References and boxes compare what they reach, as `deref_all`
        // reaches it.
        let checked = loop {
            match checked {
                Some(Type::Reference { target, .. }) => checked = Some(*target),
                Some(Type::Named(key, mut arguments))
                    if crate::typecheck::read_through_entry(&key)
                        .is_some_and(|entry| entry.owns)
                        && !arguments.is_empty() =>
                {
                    checked = Some(arguments.swap_remove(0));
                }
                other => break other,
            }
        };
        if let Some(Type::Named(key, arguments)) = &checked {
            let key = Lowerer::union_of(key);
            if self
                .cx
                .index
                .methods
                .contains_key(&(key.clone(), name.to_owned()))
            {
                let owner = Type::Named(key, arguments.clone());
                return self.compare_by_method(operator, owner, name, (a, b, ty), span, loc);
            }
        }
        // A record's, a union's or a tuple's derived `eq` or `cmp` (01
        // §05.04.07).
        if let Some(checked) = checked
            .clone()
            .filter(|checked| self.cx.derives(checked, name))
        {
            let symbol = self.cx.derived_symbol(&checked, name, self.module, span)?;
            return self.compare_with(
                operator,
                symbol,
                ReceiverMode::Shared,
                (a, b, ty),
                name,
                span,
                loc,
            );
        }
        let order = self.local(IrType::Int(IntKind::U8), None);
        let done = self.new_block();
        // A `Vec` compares each element through the element's own `eq` or
        // `cmp`, so its elements may hold `Vec`s of their own type.
        let element = match &checked {
            Some(checked) => self.list_element(checked, span)?,
            None => None,
        };
        match element {
            Some(element) => {
                self.order_list((a, b), &element, (order, done), equality, span, loc)?
            }
            None => self.order_fields(a, b, ty, order, done, (DEPTH, equality), span, loc)?,
        }
        self.set_order(order, EQUAL, loc);
        self.terminate(TerminatorKind::Goto(done), loc);
        self.switch_to(done);
        let order = Operand::Copy(Place::local(order));
        let is = |this: &mut Self, value: i128, op: CmpOp| {
            this.temp(
                IrType::Bool,
                Rvalue::Compare(
                    op,
                    order.clone(),
                    Operand::Const(Constant::Int(value, IntKind::U8)),
                ),
                loc,
            )
        };
        Ok(Some(match operator {
            BinaryOperator::Equal => is(self, EQUAL, CmpOp::Eq),
            BinaryOperator::NotEqual => is(self, EQUAL, CmpOp::Ne),
            BinaryOperator::Less => is(self, LESS, CmpOp::Eq),
            BinaryOperator::Greater => is(self, GREATER, CmpOp::Eq),
            BinaryOperator::LessEqual => is(self, EQUAL, CmpOp::Le),
            _ => {
                let equal = is(self, EQUAL, CmpOp::Eq);
                let greater = is(self, GREATER, CmpOp::Eq);
                self.temp(IrType::Bool, Rvalue::Binary(BinOp::Or, equal, greater), loc)
            }
        }))
    }

    /// `a op b` through the type's own `eq` or `cmp`: `!=` is not `eq`, and
    /// an ordering reads the `Ordering` that `cmp` returns.
    fn compare_by_method(
        &mut self,
        operator: BinaryOperator,
        owner: Type,
        name: &str,
        (a, b, ty): (Place, Place, IrType),
        span: Span,
        loc: Loc,
    ) -> Lowered<Value> {
        let Type::Named(key, arguments) = &owner else {
            return Ok(None);
        };
        let entry = (key.clone(), name.to_owned());
        let mode = self
            .cx
            .index
            .signatures
            .get(&entry)
            .and_then(|signature| signature.declared_receiver())
            .unwrap_or(ReceiverMode::Shared);
        let symbol = self
            .cx
            .method_symbol(key, name, arguments)
            .map_err(|error| self.at(span, error))?;
        self.compare_with(operator, symbol, mode, (a, b, ty), name, span, loc)
    }

    /// `a op b` by calling `symbol`, an `eq` or a `cmp` that takes `this`
    /// as `mode` says.
    #[allow(clippy::too_many_arguments)]
    fn compare_with(
        &mut self,
        operator: BinaryOperator,
        symbol: String,
        mode: ReceiverMode,
        (a, b, ty): (Place, Place, IrType),
        name: &str,
        span: Span,
        loc: Loc,
    ) -> Lowered<Value> {
        let this = match mode {
            ReceiverMode::Consume => self.read(a, ty.clone(), loc),
            mode => {
                let mutable = mode == ReceiverMode::Mutable;
                self.temp(
                    IrType::ptr(mutable, ty.clone()),
                    Rvalue::Ref { mutable, place: a },
                    loc,
                )
            }
        };
        let other = self.temp(
            IrType::ptr(false, ty),
            Rvalue::Ref {
                mutable: false,
                place: b,
            },
            loc,
        );
        let result = if name == "eq" {
            IrType::Bool
        } else {
            let ordering = Type::Named(
                SymbolKey {
                    module: vec![crate::project::PRELUDE_MODULE.to_owned()],
                    name: "Ordering".to_owned(),
                    kind: SymbolKind::Type,
                },
                Vec::new(),
            );
            self.cx
                .ir_type(&ordering)
                .map_err(|message| self.error(span, message))?
        };
        let destination = self.local(result.clone(), None);
        let next = self.new_block();
        self.terminate(
            TerminatorKind::Call {
                callee: ir::Callee::Direct(symbol),
                args: vec![this, other],
                destination: Some(Place::local(destination)),
                next: Some(next),
            },
            loc,
        );
        self.switch_to(next);
        let value = Operand::Copy(Place::local(destination));
        if name == "eq" {
            return Ok(Some(match operator {
                BinaryOperator::NotEqual => {
                    self.temp(IrType::Bool, Rvalue::Unary(ir::UnOp::Not, value), loc)
                }
                _ => value,
            }));
        }
        let variant = |name| self.cx.variant(&result, name).unwrap_or_default() as i128;
        let (op, name) = match operator {
            BinaryOperator::Less => (CmpOp::Eq, "Less"),
            BinaryOperator::Greater => (CmpOp::Eq, "Greater"),
            BinaryOperator::LessEqual => (CmpOp::Ne, "Greater"),
            _ => (CmpOp::Ne, "Less"),
        };
        let index = variant(name);
        let held = self.temp(
            IrType::Int(IntKind::U32),
            Rvalue::Discriminant(Place::local(destination)),
            loc,
        );
        Ok(Some(self.temp(
            IrType::Bool,
            Rvalue::Compare(op, held, Operand::Const(Constant::Int(index, IntKind::U32))),
            loc,
        )))
    }

    pub(super) fn set_order(&mut self, order: u32, value: i128, loc: Loc) {
        self.assign(
            Place::local(order),
            Rvalue::Use(Operand::Const(Constant::Int(value, IntKind::U8))),
            loc,
        );
    }

    /// Compares the values at `a` and `b`, of type `ty`: when they differ,
    /// sets `order` and jumps to `done`; when they are equal, carries on.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn order_fields(
        &mut self,
        a: Place,
        b: Place,
        ty: IrType,
        order: u32,
        done: u32,
        (depth, equality): (usize, bool),
        span: Span,
        loc: Loc,
    ) -> Lowered<()> {
        if depth == 0 {
            return Err(self.unsupported(span, "a comparison of a recursive type"));
        }
        let (b, _) = self.deref_all(b, ty.clone());
        let (a, ty) = self.deref_all(a, ty);
        let field = |place: &Place, variant: Option<u32>, index: usize| {
            let mut place = place.clone();
            if let Some(variant) = variant {
                place.projections.push(Projection::Variant(variant));
            }
            place.projections.push(Projection::Field(index as u32));
            place
        };
        match ty {
            IrType::Unit => {}
            // `cmp` orders floats by their keys (04 §11.02.13); `eq`
            // compares them as `==` does.
            IrType::Float(kind) if !equality => {
                let key = |this: &mut Self, place: Place| {
                    let key = this.total_order_key(Operand::Copy(place), kind, loc);
                    let int = match kind {
                        ir::FloatKind::F16 => IntKind::I16,
                        ir::FloatKind::F32 => IntKind::I32,
                        ir::FloatKind::F64 => IntKind::I64,
                    };
                    let local = this.local(IrType::Int(int), None);
                    this.assign(Place::local(local), Rvalue::Use(key), loc);
                    Place::local(local)
                };
                let (x, y) = (key(self, a), key(self, b));
                self.order_scalars(x, y, order, done, loc)
            }
            IrType::Int(_) | IrType::Float(_) | IrType::Bool | IrType::Char => {
                self.order_scalars(a, b, order, done, loc)
            }
            // Text has equality and no order: different text is unordered.
            IrType::Ptr { target, .. } if *target == IrType::Str => {
                let same = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(CmpOp::Eq, Operand::Copy(a), Operand::Copy(b)),
                    loc,
                );
                self.branch_or_set(same, order, UNORDERED, done, loc);
            }
            IrType::Tuple(elements) => {
                for (index, element) in elements.into_iter().enumerate() {
                    let (x, y) = (field(&a, None, index), field(&b, None, index));
                    self.order_fields(x, y, element, order, done, (depth - 1, equality), span, loc)?;
                }
            }
            // An array compares its elements in index order: both have the
            // same length.
            IrType::Array(element, length) => {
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
                let more = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(
                        CmpOp::Lt,
                        Operand::Copy(Place::local(position)),
                        Operand::Const(Constant::Int(i128::from(length), IntKind::Usize)),
                    ),
                    loc,
                );
                self.terminate(
                    TerminatorKind::Branch {
                        condition: more,
                        then: inside,
                        otherwise: after,
                    },
                    loc,
                );
                self.switch_to(inside);
                let mut x = a.clone();
                x.projections.push(Projection::Index(position));
                let mut y = b.clone();
                y.projections.push(Projection::Index(position));
                self.order_fields(x, y, *element, order, done, (depth - 1, equality), span, loc)?;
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
            }
            // A `String` compares as the text it holds: a `&str` over its
            // buffer (field 0) and length (field 1).
            IrType::Named(index)
                if self.cx.module.types[index as usize].collection
                    == Some(ir::Collection::Text) =>
            {
                let zero = self.local(IrType::Int(IntKind::Usize), None);
                self.assign(
                    Place::local(zero),
                    Rvalue::Use(Operand::Const(Constant::Int(0, IntKind::Usize))),
                    loc,
                );
                let text = |this: &mut Self, place: &Place| {
                    let mut start = field(place, None, 0);
                    start.projections.push(Projection::Index(zero));
                    this.temp(
                        IrType::ptr(false, IrType::Str),
                        Rvalue::MakeSlice {
                            kind: ir::SliceKind::Text,
                            start,
                            length: Operand::Copy(field(place, None, 1)),
                        },
                        loc,
                    )
                };
                let (x, y) = (text(self, &a), text(self, &b));
                let same = self.temp(IrType::Bool, Rvalue::Compare(CmpOp::Eq, x, y), loc);
                self.branch_or_set(same, order, UNORDERED, done, loc);
            }
            // A `Vec` compares its elements in index order, then its
            // length, as the interpreter does.
            IrType::Named(index)
                if self.cx.module.types[index as usize].collection
                    == Some(ir::Collection::List) =>
            {
                let TypeDefKind::Record(fields) = self.cx.module.types[index as usize].kind.clone()
                else {
                    return Err(self.unsupported(span, "a `Vec` that isn't a record"));
                };
                let IrType::Buffer(element) = fields[0].ty.clone() else {
                    return Err(self.unsupported(span, "a `Vec` without its buffer"));
                };
                let (count_a, count_b) = (field(&a, None, 1), field(&b, None, 1));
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
                let in_a = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(
                        CmpOp::Lt,
                        Operand::Copy(Place::local(position)),
                        Operand::Copy(count_a.clone()),
                    ),
                    loc,
                );
                let in_b = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(
                        CmpOp::Lt,
                        Operand::Copy(Place::local(position)),
                        Operand::Copy(count_b.clone()),
                    ),
                    loc,
                );
                let both = self.temp(IrType::Bool, Rvalue::Binary(BinOp::And, in_a, in_b), loc);
                self.terminate(
                    TerminatorKind::Branch {
                        condition: both,
                        then: inside,
                        otherwise: after,
                    },
                    loc,
                );
                self.switch_to(inside);
                let mut x = field(&a, None, 0);
                x.projections.push(Projection::Index(position));
                let mut y = field(&b, None, 0);
                y.projections.push(Projection::Index(position));
                self.order_fields(x, y, *element, order, done, (depth - 1, equality), span, loc)?;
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
                self.order_scalars(count_a, count_b, order, done, loc);
            }
            IrType::Named(index) => match self.cx.module.types[index as usize].kind.clone() {
                TypeDefKind::Record(fields) => {
                    for (index, member) in fields.into_iter().enumerate() {
                        let (x, y) = (field(&a, None, index), field(&b, None, index));
                        self.order_fields(x, y, member.ty, order, done, (depth - 1, equality), span, loc)?;
                    }
                }
                TypeDefKind::Union(variants) => {
                    let held = |this: &mut Self, place: Place| {
                        this.temp(IrType::Int(IntKind::U32), Rvalue::Discriminant(place), loc)
                    };
                    let x = held(self, a.clone());
                    let y = held(self, b.clone());
                    let same = self.temp(IrType::Bool, Rvalue::Compare(CmpOp::Eq, x.clone(), y), loc);
                    self.branch_or_set(same, order, UNORDERED, done, loc);
                    let after = self.new_block();
                    for (variant, member) in variants.into_iter().enumerate() {
                        if member.fields.is_empty() {
                            continue;
                        }
                        let this_one = self.temp(
                            IrType::Bool,
                            Rvalue::Compare(
                                CmpOp::Eq,
                                x.clone(),
                                Operand::Const(Constant::Int(variant as i128, IntKind::U32)),
                            ),
                            loc,
                        );
                        let inside = self.new_block();
                        let other = self.new_block();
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
                        for (index, member) in member.fields.into_iter().enumerate() {
                            let (x, y) = (field(&a, variant, index), field(&b, variant, index));
                            self.order_fields(x, y, member.ty, order, done, (depth - 1, equality), span, loc)?;
                        }
                        self.terminate(TerminatorKind::Goto(after), loc);
                        self.switch_to(other);
                    }
                    self.terminate(TerminatorKind::Goto(after), loc);
                    self.switch_to(after);
                }
            },
            _ => {
                return Err(self.unsupported(
                    span,
                    "a comparison of values that aren't numbers, `bool`, `char`, text, records, unions or tuples",
                ))
            }
        }
        Ok(())
    }

    /// Two scalars: equal carries on; otherwise less, greater or, for NaN,
    /// unordered.
    fn order_scalars(&mut self, a: Place, b: Place, order: u32, done: u32, loc: Loc) {
        let compare = |this: &mut Self, op| {
            this.temp(
                IrType::Bool,
                Rvalue::Compare(op, Operand::Copy(a.clone()), Operand::Copy(b.clone())),
                loc,
            )
        };
        let equal = compare(self, CmpOp::Eq);
        let differ = self.new_block();
        let next = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition: equal,
                then: next,
                otherwise: differ,
            },
            loc,
        );
        self.switch_to(differ);
        let less = compare(self, CmpOp::Lt);
        let not_less = self.new_block();
        let is_less = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition: less,
                then: is_less,
                otherwise: not_less,
            },
            loc,
        );
        self.switch_to(is_less);
        self.set_order(order, LESS, loc);
        self.terminate(TerminatorKind::Goto(done), loc);
        self.switch_to(not_less);
        let greater = compare(self, CmpOp::Gt);
        let is_greater = self.new_block();
        let unordered = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition: greater,
                then: is_greater,
                otherwise: unordered,
            },
            loc,
        );
        self.switch_to(is_greater);
        self.set_order(order, GREATER, loc);
        self.terminate(TerminatorKind::Goto(done), loc);
        self.switch_to(unordered);
        self.set_order(order, UNORDERED, loc);
        self.terminate(TerminatorKind::Goto(done), loc);
        self.switch_to(next);
    }

    /// Carries on when `condition` holds; otherwise sets `order` to
    /// `value` and jumps to `done`.
    pub(super) fn branch_or_set(
        &mut self,
        condition: Operand,
        order: u32,
        value: i128,
        done: u32,
        loc: Loc,
    ) {
        let next = self.new_block();
        let fail = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition,
                then: next,
                otherwise: fail,
            },
            loc,
        );
        self.switch_to(fail);
        self.set_order(order, value, loc);
        self.terminate(TerminatorKind::Goto(done), loc);
        self.switch_to(next);
    }
}
