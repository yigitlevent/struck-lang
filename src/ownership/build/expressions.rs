//! Expressions.

use super::super::cfg::Op;
use super::{call_parts, CfgBuilder, Sides, BORROW, OWNERSHIP};
use crate::ast::{BinaryOperator, RecordInitializer, UnaryOperator};
use crate::ownership::*;

impl<'c, 'a> CfgBuilder<'c, 'a> {
    // ---- expressions ----

    /// Lowers `expression` for `sides`. `consume` is true where the value is
    /// moved (a binding, argument, operand or return value) unless its type
    /// is `Copy`.
    pub(super) fn expression(&mut self, expression: &'a Expression, consume: bool, sides: Sides) {
        let mut sides = sides;
        let mut consume = consume;
        if sides.ownership {
            self.check_private_place(expression);
        }
        if sides.ownership && consume && !self.is_copy(expression) {
            if self.is_global_value(expression) {
                self.error(
                    "O0003",
                    "cannot move a non-Copy value out of module-level storage",
                    self.range(expression),
                );
                sides.ownership = false;
            } else if self.is_behind_reference(expression) {
                self.error(
                    "O0010",
                    "cannot move a non-Copy value out of a view: give a copy with `.clone()`",
                    self.range(expression),
                );
                consume = false;
            }
        }
        if !sides.ownership && !sides.borrow {
            return;
        }
        let mut moving = consume && !self.is_copy(expression);

        if let Some(place) = self.place(expression) {
            self.place_indexes(expression, sides);
            if sides.ownership {
                self.bounds_checks(expression);
            }
            let range = self.range(expression);
            if moving && !self.may_move_capture(&place, &range, sides.ownership) {
                moving = false;
            }
            if sides.ownership {
                self.push(Op::Use {
                    place: place.clone(),
                    range: range.clone(),
                    moving,
                });
            }
            if sides.borrow {
                match self.borrow_place(expression) {
                    // `r.field`: the access reaches `r`'s target.
                    Some((target, through @ Some(_))) => self.push(Op::Access {
                        place: target,
                        range,
                        access: if moving {
                            BorrowAccess::Move
                        } else {
                            BorrowAccess::Read
                        },
                        through,
                    }),
                    _ => self.borrow_use(place, range, moving),
                }
            }
            return;
        }
        if sides.borrow {
            if let Some((place, through)) = self.borrow_place(expression) {
                // `*r`, or a projection of it: the borrow side checks the
                // target; the ownership side reads `r` below.
                self.place_indexes(expression, BORROW);
                self.push(Op::Access {
                    place,
                    range: self.range(expression),
                    access: BorrowAccess::Read,
                    through,
                });
                sides.borrow = false;
                if !sides.ownership {
                    return;
                }
            }
        }

        match &expression.kind {
            // A `$` is a parameter of the closure the call makes: nothing is
            // evaluated for it here.
            ExpressionKind::Literal(_) | ExpressionKind::Name(_) | ExpressionKind::Placeholder => {}
            // Generic arguments name a function; they evaluate nothing.
            ExpressionKind::Turbofish { value, .. } => self.expression(value, consume, sides),
            // `&(x) => { … }` as a call argument: the lambda is made for the
            // call, so it is checked like a lambda; it is not a place.
            ExpressionKind::Unary {
                operator: UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable,
                operand,
            } if matches!(operand.kind, ExpressionKind::Lambda { .. }) => {
                self.expression(operand, false, sides);
            }
            ExpressionKind::Unary {
                operator: operator @ (UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable),
                operand,
            } => {
                if sides.ownership {
                    self.expression(operand, false, OWNERSHIP);
                }
                if sides.borrow {
                    let access = if *operator == UnaryOperator::BorrowMutable {
                        BorrowAccess::MutableBorrow
                    } else {
                        BorrowAccess::SharedBorrow
                    };
                    match self.borrow_place(operand) {
                        Some((place, through)) => {
                            self.push(Op::Access {
                                place,
                                range: self.range(expression),
                                access,
                                through,
                            });
                            self.place_indexes(operand, BORROW);
                        }
                        // A module-level `let` lives for the whole run and is
                        // never written: its borrow holds no loan (01 §04.01).
                        None if *operator == UnaryOperator::BorrowShared
                            && self.is_global_value(operand) => {}
                        None => self.report(
                            "O0004",
                            "borrow target is not a supported local place",
                            self.range(expression),
                        ),
                    }
                }
            }
            // `e |> try` takes `e` by value, then either continues with its
            // `Ok`/`Some` value or returns its `Err`/`None` (03 §09.05).
            ExpressionKind::Unary {
                operator: UnaryOperator::Try,
                operand,
            } => {
                self.expression(operand, true, sides);
                self.early_return();
            }
            // `-a` and `!a` take `a` by value: `Neg.neg(this: Self)`.
            ExpressionKind::Unary {
                operator: UnaryOperator::Negative | UnaryOperator::Not,
                operand,
            } => self.expression(operand, true, sides),
            ExpressionKind::Unary { operand, .. } => self.expression(operand, false, sides),
            // A range's ends are `usize` values, read in order.
            ExpressionKind::Range { start, end } => {
                self.expression(start, true, sides);
                self.expression(end, true, sides);
            }
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => {
                if *operator == BinaryOperator::Pipeline {
                    // The input is evaluated first (03 §09.04), whatever
                    // slot it fills.
                    if let Some((callee, mut arguments)) = call_parts(expression) {
                        arguments.retain(|argument| !std::ptr::eq(*argument, &**left));
                        arguments.insert(0, left);
                        self.mark_callbacks(callee, &arguments, sides);
                        self.call(expression, callee, &arguments, sides);
                        self.diverge(expression);
                    }
                    return;
                }
                // Arithmetic takes its operands by value (`Add.add(this:
                // Self, …)`); comparisons borrow them (`Eq.eq(this, other: &Self)`).
                let consume = !matches!(
                    operator,
                    BinaryOperator::Equal
                        | BinaryOperator::NotEqual
                        | BinaryOperator::Less
                        | BinaryOperator::LessEqual
                        | BinaryOperator::Greater
                        | BinaryOperator::GreaterEqual
                );
                self.expression(left, consume, sides);
                self.expression(right, consume, sides);
            }
            ExpressionKind::Conditional {
                condition,
                then_value,
                else_value,
            } => {
                self.expression(condition, false, sides);
                self.branch(&[&**then_value, &**else_value], |builder, value| {
                    builder.expression(value, true, sides);
                });
            }
            ExpressionKind::Call { callee, arguments } => {
                let arguments: Vec<&Expression> = arguments.iter().collect();
                self.mark_callbacks(callee, &arguments, sides);
                self.call(expression, callee, &arguments, sides);
                self.diverge(expression);
            }
            ExpressionKind::Field { value, .. } => {
                if sides.ownership {
                    self.temporary(value);
                }
                self.expression(value, false, sides);
            }
            ExpressionKind::Index { value, index } => {
                if sides.ownership {
                    self.temporary(value);
                    self.bounds_check(expression);
                }
                self.expression(value, false, sides);
                self.expression(index, false, sides);
            }
            ExpressionKind::Tuple(elements) | ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    self.expression(element, true, sides);
                }
            }
            ExpressionKind::Record { fields, .. } => {
                if sides.ownership {
                    self.check_private_initializers(expression, fields);
                }
                let written: Vec<&str> = fields
                    .iter()
                    .filter_map(|field| match field {
                        RecordInitializer::Field { name, .. } => Some(name.as_str()),
                        RecordInitializer::Update(_) => None,
                    })
                    .collect();
                for field in fields {
                    match field {
                        RecordInitializer::Field { value, .. } => {
                            if sides.ownership {
                                self.escaping_box(value, "stored in a record");
                            }
                            self.expression(value, true, sides);
                        }
                        RecordInitializer::Update(value) => {
                            if sides.ownership {
                                self.escaping_box(value, "stored in a record");
                            }
                            let moves = !self.spread_copies(value, &written);
                            self.expression(value, moves, sides);
                        }
                    }
                }
            }
            ExpressionKind::If {
                condition,
                then_block,
                else_block,
            } => {
                self.condition_scope(condition, expression.span, |builder| {
                    builder.expression(condition, false, sides);
                    builder.branch(&[then_block, else_block], |builder, block| {
                        builder.block_scope(block);
                    });
                });
            }
            ExpressionKind::Match { scrutinee, arms } => {
                self.inspect_scrutinee(scrutinee, sides);
                let arms = arms.iter().collect::<Vec<_>>();
                self.branch(&arms, |builder, arm| {
                    builder.block_scope_with(&arm.block, |builder| {
                        let values = builder.pattern_bindings(scrutinee, &arm.pattern, sides);
                        if let Some(guard) = &arm.guard {
                            let outer = std::mem::replace(
                                &mut builder.guarded,
                                values.into_iter().collect(),
                            );
                            builder.expression(guard, false, sides);
                            builder.guarded = outer;
                        }
                    });
                });
            }
            // A cheap variant is a record or a name once the checker wrote
            // it out (01 §05.03 "Cheap variants").
            ExpressionKind::Variant { .. } => {}
            ExpressionKind::Is { value, pattern } => self.is_test(value, pattern, sides),
            ExpressionKind::Lambda {
                parameters, body, ..
            } => self.lambda(expression, parameters, body, sides),
        }
    }
}
