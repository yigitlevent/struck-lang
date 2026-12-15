//! `assert(condition)` (05 §13.08). A comparison's sides are evaluated
//! once, before they are compared, and a false assert's abort carries
//! them, so its report shows both as the interpreter does.

use super::{FnLowerer, Lowered, Value};
use crate::ast::{BinaryOperator, Expression, ExpressionKind};
use crate::ir::{AbortKind, Constant, Loc, Operand, TerminatorKind};

impl<'a> FnLowerer<'_, 'a> {
    pub(super) fn assert(
        &mut self,
        call: &'a Expression,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let [condition] = arguments else {
            return Err(self.error(call.span, "`assert` takes one condition"));
        };
        let mut sides = None;
        if let ExpressionKind::Binary {
            operator,
            left,
            right,
        } = &condition.kind
        {
            if matches!(
                operator,
                BinaryOperator::Equal
                    | BinaryOperator::NotEqual
                    | BinaryOperator::Less
                    | BinaryOperator::LessEqual
                    | BinaryOperator::Greater
                    | BinaryOperator::GreaterEqual
            ) {
                let Some(a) = self.place_or_temporary(left, loc)? else {
                    return Ok(None);
                };
                let Some(b) = self.place_or_temporary(right, loc)? else {
                    return Ok(None);
                };
                sides = Some((Operand::Copy(a.0.clone()), Operand::Copy(b.0.clone())));
                let (left, right) = (self.key(left.id), self.key(right.id));
                self.evaluated.insert(left, a);
                self.evaluated.insert(right, b);
            }
        }
        let holds = self.expression(condition);
        self.evaluated.clear();
        let Some(holds) = holds? else {
            return Ok(None);
        };
        let fails = self.new_block();
        let done = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition: holds,
                then: done,
                otherwise: fails,
            },
            loc,
        );
        self.switch_to(fails);
        self.terminate(TerminatorKind::Abort(AbortKind::Assert(sides)), loc);
        self.switch_to(done);
        Ok(Some(Operand::Const(Constant::Unit)))
    }
}
