//! Nominal types across the C ABI in lowering (04 §12.05): a nominal
//! value crosses as its base, so each argument of an imported function is
//! unwrapped to its base and its result is wrapped back.

use super::{FnLowerer, Value};
use crate::ir::{
    self, AggregateKind, IrType, Loc, Operand, Place, Projection, Rvalue, TerminatorKind,
};

/// How an imported function's nominal parameters and result cross.
#[derive(Clone, Debug)]
pub(super) struct NominalCrossing {
    /// For each parameter, the IR records of its nominal layers,
    /// outermost first; empty when it isn't nominal.
    pub(super) parameters: Vec<Vec<u32>>,
    /// The IR records of the result's nominal layers, outermost first.
    pub(super) result: Vec<u32>,
    /// The IR type the result crosses as.
    pub(super) base: IrType,
}

impl FnLowerer<'_, '_> {
    /// `args` of a call of `callee`, each nominal one replaced by its
    /// base, and, when the result is nominal, its layers and base.
    pub(super) fn nominal_arguments(
        &mut self,
        callee: &ir::Callee,
        args: Vec<Operand>,
    ) -> (Vec<Operand>, Option<(Vec<u32>, IrType)>) {
        let ir::Callee::Direct(symbol) = callee else {
            return (args, None);
        };
        let Some(crossing) = self.cx.foreign_nominals.get(symbol).cloned() else {
            return (args, None);
        };
        let args = args
            .into_iter()
            .zip(
                crossing
                    .parameters
                    .iter()
                    .map(Some)
                    .chain(std::iter::repeat(None)),
            )
            .map(|(arg, layers)| match (arg, layers) {
                (Operand::Copy(mut place) | Operand::Move(mut place), Some(layers))
                    if !layers.is_empty() =>
                {
                    for _ in layers {
                        place.projections.push(Projection::Field(0));
                    }
                    Operand::Copy(place)
                }
                (arg, _) => arg,
            })
            .collect();
        let wrapped = (!crossing.result.is_empty()).then_some((crossing.result, crossing.base));
        (args, wrapped)
    }

    /// Calls the imported `callee`, whose result crosses as `base`, and
    /// wraps the result in the nominal records `layers` (outermost first).
    pub(super) fn finish_nominal_call(
        &mut self,
        callee: ir::Callee,
        args: Vec<Operand>,
        layers: &[u32],
        base: IrType,
        loc: Loc,
    ) -> Value {
        let returned = self.local(base, None);
        let next = self.new_block();
        self.terminate(
            TerminatorKind::Call {
                callee,
                args,
                destination: Some(Place::local(returned)),
                next: Some(next),
            },
            loc,
        );
        self.switch_to(next);
        let mut local = returned;
        for layer in layers.iter().rev() {
            let wrapped = self.local(IrType::Named(*layer), None);
            self.assign(
                Place::local(wrapped),
                Rvalue::Aggregate(
                    AggregateKind::Record(*layer),
                    vec![Operand::Move(Place::local(local))],
                ),
                loc,
            );
            local = wrapped;
        }
        Some(self.hold(local))
    }
}
