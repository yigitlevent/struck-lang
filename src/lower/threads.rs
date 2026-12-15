//! `RawThread`'s operations (03 §10.01): a thread's block is a buffer of one
//! slot holding `((handle, entry, job), result)`. The runtime fills the
//! first part when it starts the thread, which runs `threadEntry` on the
//! job (04 §11.02).

use super::{FnLowerer, Lowered, Value};
use crate::ast::Expression;
use crate::ir::{
    Constant, IntKind, IrType, Loc, Operand, Place, Projection, Rvalue, StatementKind,
};
use crate::project::ThreadOp;
use crate::resolver::{SymbolKey, SymbolKind};
use crate::typecheck::Type;

/// The runtime's part of a thread's block: its handle, the function it
/// runs and that function's argument.
fn header() -> IrType {
    let word = IrType::Int(IntKind::Usize);
    IrType::Tuple(vec![word.clone(), word.clone(), word])
}

fn count(value: i128) -> Operand {
    Operand::Const(Constant::Int(value, IntKind::Usize))
}

impl<'a> FnLowerer<'_, 'a> {
    /// `RawThread.name(arguments)`.
    pub(super) fn raw_thread(
        &mut self,
        call: &'a Expression,
        op: ThreadOp,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let mut values = Vec::new();
        for argument in arguments {
            let Some(value) = self.expression(argument)? else {
                return Ok(None);
            };
            values.push(value);
        }
        let unit = Some(Operand::Const(Constant::Unit));
        if op == ThreadOp::Cores {
            let cores = self.runtime_call(
                crate::runtime::THREAD_CORES,
                Vec::new(),
                IrType::Int(IntKind::Usize),
                loc,
            );
            return Ok(Some(cores));
        }
        if op == ThreadOp::New {
            let ty = self.type_of(call)?;
            let IrType::Buffer(slot_type) = &ty else {
                return Err(self.error(call.span, "`RawThread.new` that isn't a block"));
            };
            let memory = self.local(ty.clone(), None);
            let empty = Rvalue::EmptyBuffer((**slot_type).clone(), None);
            self.assign(Place::local(memory), empty, loc);
            self.statement_kind(
                StatementKind::Resize {
                    buffer: Place::local(memory),
                    old: count(0),
                    new: count(1),
                    ok: None,
                },
                loc,
            );
            return Ok(Some(Operand::Move(Place::local(memory))));
        }
        let mut values = values.into_iter();
        let Some(first) = values.next() else {
            return Err(self.error(call.span, "a `RawThread` operation without its block"));
        };
        let first_type = self.type_of(&arguments[0])?;
        let holder = self.local(first_type.clone(), None);
        self.assign(Place::local(holder), Rvalue::Use(first), loc);
        let mut buffer = Place::local(holder);
        let block_type = match first_type {
            IrType::Ptr { target, .. } => {
                buffer.projections.push(Projection::Deref);
                *target
            }
            other => other,
        };
        let IrType::Buffer(slot_type) = block_type else {
            return Err(self.error(call.span, "a `RawThread` operation on a non-block"));
        };
        let IrType::Tuple(parts) = *slot_type else {
            return Err(self.error(call.span, "a `RawThread` block without its header"));
        };
        let result_type = parts.get(1).cloned().unwrap_or(IrType::Unit);
        let slot = self.shared_slot(buffer.clone(), loc);
        let part = |index: u32| {
            let mut place = slot.clone();
            place.projections.push(Projection::Field(index));
            place
        };
        let header_pointer = IrType::ptr(true, header());
        match op {
            ThreadOp::Start => {
                let (Some(job), Some(stack)) = (values.next(), values.next()) else {
                    return Err(self.error(
                        call.span,
                        "`RawThread.start` without its job and stack size",
                    ));
                };
                let entry = self.thread_entry(&arguments[1])?;
                let at = self.temp(
                    header_pointer.clone(),
                    Rvalue::Ref {
                        mutable: true,
                        place: part(0),
                    },
                    loc,
                );
                // The entry and the job reach C as `void *`.
                let any = IrType::ptr(true, IrType::Unit);
                self.runtime_call(
                    crate::runtime::THREAD_START,
                    vec![
                        (at, header_pointer),
                        (Operand::Const(Constant::Function(entry)), any.clone()),
                        (job, any),
                        (stack, IrType::Int(IntKind::Usize)),
                    ],
                    IrType::Unit,
                    loc,
                );
                Ok(unit)
            }
            ThreadOp::Put => {
                let Some(value) = values.next() else {
                    return Err(self.error(call.span, "`RawThread.put` without its value"));
                };
                self.assign(part(1), Rvalue::Use(value), loc);
                Ok(unit)
            }
            ThreadOp::Join => {
                let at = self.temp(
                    header_pointer.clone(),
                    Rvalue::Ref {
                        mutable: true,
                        place: part(0),
                    },
                    loc,
                );
                self.runtime_call(
                    crate::runtime::THREAD_JOIN,
                    vec![(at, header_pointer)],
                    IrType::Unit,
                    loc,
                );
                let result = self.temp(result_type, Rvalue::Use(Operand::Move(part(1))), loc);
                self.statement_kind(
                    StatementKind::Resize {
                        buffer,
                        old: count(1),
                        new: count(0),
                        ok: None,
                    },
                    loc,
                );
                Ok(Some(result))
            }
            ThreadOp::New | ThreadOp::Cores => {
                Err(self.error(call.span, "a `RawThread` operation lowered twice"))
            }
        }
    }

    /// The symbol of `threadEntry::<T, F>` for the job `job`, a
    /// `Box<ThreadJob<T, F>>`.
    fn thread_entry(&mut self, job: &Expression) -> Lowered<String> {
        let arguments = match self.checked_type(self.key(job.id)) {
            Some(Type::Named(_, mut boxed)) if !boxed.is_empty() => match boxed.swap_remove(0) {
                Type::Named(_, arguments) if arguments.len() == 2 => arguments,
                _ => return Err(self.error(job.span, "a thread's job that isn't a `ThreadJob`")),
            },
            _ => return Err(self.error(job.span, "a thread's job that isn't boxed")),
        };
        let key = SymbolKey {
            module: vec![crate::project::PRELUDE_MODULE.to_owned()],
            name: "threadEntry".to_owned(),
            kind: SymbolKind::Function,
        };
        self.cx
            .function_symbol(&key, &arguments)
            .map_err(|error| self.at(job.span, error))
    }
}
