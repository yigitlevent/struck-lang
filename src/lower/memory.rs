//! Lowering what reaches the runtime (04 §11.02): `print`,
//! the global allocator behind `Box`, and text comparison, each a call to
//! a C function of `runtime/struck_rt.c` declared once per module; and
//! `RawBuffer`'s operations, which become the IR's buffer forms.

use super::{FnLowerer, Lowered, Lowerer, Value};
use crate::ast::Expression;
use crate::ir::{
    self, Callee, Constant, IntKind, IrType, Loc, Operand, Place, Projection, Rvalue, SliceKind,
    StatementKind, TerminatorKind,
};
use crate::project::BufferOp;

pub use crate::runtime::PANIC_VALUE;

impl Lowerer<'_> {
    /// Declares the runtime function `symbol` the first time it is used.
    pub(super) fn runtime_extern(&mut self, symbol: &str, params: Vec<IrType>, result: IrType) {
        if self.module.externs.iter().any(|item| item.symbol == symbol) {
            return;
        }
        self.module.externs.push(ir::Extern {
            symbol: symbol.to_owned(),
            abi: ir::Abi::C,
            signature: ir::Signature { params, result },
        });
    }
}

impl Lowerer<'_> {
    /// `panic` used as a value: a function of `signature` that calls the
    /// runtime's `struck_panic_value`, made once per module. The abort
    /// names the place that called the value, as the interpreter's does:
    /// every indirect call records its location first (04 §11.02).
    pub(super) fn panic_value(&mut self, signature: ir::Signature) -> String {
        let symbol = PANIC_VALUE.to_owned();
        if !self.queued.insert(symbol.clone()) {
            return symbol;
        }
        let text = IrType::ptr(false, IrType::Str);
        self.runtime_extern("struck_panic_value", vec![text.clone()], IrType::Never);
        let locals = vec![ir::Local {
            ty: text,
            name: Some("message".to_owned()),
        }];
        let blocks = vec![ir::Block {
            statements: Vec::new(),
            terminator: ir::Terminator {
                kind: TerminatorKind::Call {
                    callee: Callee::Direct("struck_panic_value".to_owned()),
                    args: vec![Operand::Copy(Place::local(0))],
                    destination: None,
                    next: None,
                },
                loc: None,
            },
            inlined_at: None,
        }];
        self.module.functions.push(ir::Function {
            symbol: symbol.clone(),
            linkage: ir::Linkage::Internal,
            abi: ir::Abi::Struck,
            params: 1,
            locals,
            result: signature.result,
            blocks,
            loc: None,
            instance: None,
        });
        symbol
    }

    /// `print` used as a value: a function of `signature` that calls the
    /// runtime's `print`, made once per module.
    pub(super) fn print_value(&mut self, signature: ir::Signature) -> String {
        let symbol = "struck.print.value".to_owned();
        if !self.queued.insert(symbol.clone()) {
            return symbol;
        }
        let text = Operand::Copy(Place::local(0));
        let mut locals = vec![ir::Local {
            ty: IrType::ptr(false, IrType::Str),
            name: Some("message".to_owned()),
        }];
        let terminator = |kind| ir::Terminator { kind, loc: None };
        self.runtime_extern("struck_print", vec![locals[0].ty.clone()], IrType::Unit);
        locals.push(ir::Local {
            ty: IrType::Unit,
            name: None,
        });
        let blocks = vec![
            ir::Block {
                statements: Vec::new(),
                terminator: terminator(TerminatorKind::Call {
                    callee: Callee::Direct("struck_print".to_owned()),
                    args: vec![text],
                    destination: Some(Place::local(1)),
                    next: Some(1),
                }),
                inlined_at: None,
            },
            ir::Block {
                statements: Vec::new(),
                terminator: terminator(TerminatorKind::Return(Operand::Const(Constant::Unit))),
                inlined_at: None,
            },
        ];
        self.module.functions.push(ir::Function {
            symbol: symbol.clone(),
            linkage: ir::Linkage::Internal,
            abi: ir::Abi::Struck,
            params: 1,
            locals,
            result: signature.result,
            blocks,
            loc: None,
            instance: None,
        });
        symbol
    }
}

impl<'a> FnLowerer<'_, 'a> {
    /// Calls the runtime function `symbol` and gives its result.
    pub(super) fn runtime_call(
        &mut self,
        symbol: &str,
        args: Vec<(Operand, IrType)>,
        result: IrType,
        loc: Loc,
    ) -> Operand {
        let params = args.iter().map(|(_, ty)| ty.clone()).collect();
        self.cx.runtime_extern(symbol, params, result.clone());
        let destination = self.local(result, None);
        let next = self.new_block();
        self.terminate(
            TerminatorKind::Call {
                callee: Callee::Direct(symbol.to_owned()),
                args: args.into_iter().map(|(operand, _)| operand).collect(),
                destination: Some(Place::local(destination)),
                next: Some(next),
            },
            loc,
        );
        self.switch_to(next);
        Operand::Copy(Place::local(destination))
    }

    /// A call of the prelude function `name`, which has no type
    /// parameters: a body written in Struck that lowering calls where it
    /// would otherwise call the runtime (04 §11.02.15).
    pub(super) fn prelude_call(
        &mut self,
        name: &str,
        args: Vec<Operand>,
        result: IrType,
        span: crate::source::Span,
        loc: Loc,
    ) -> Lowered<Operand> {
        let key = crate::resolver::SymbolKey {
            module: vec![crate::project::PRELUDE_MODULE.to_owned()],
            name: name.to_owned(),
            kind: crate::resolver::SymbolKind::Function,
        };
        let symbol = self
            .cx
            .function_symbol(&key, &[])
            .map_err(|error| self.at(span, error))?;
        let destination = self.local(result, None);
        let next = self.new_block();
        self.terminate(
            TerminatorKind::Call {
                callee: Callee::Direct(symbol),
                args,
                destination: Some(Place::local(destination)),
                next: Some(next),
            },
            loc,
        );
        self.switch_to(next);
        Ok(Operand::Copy(Place::local(destination)))
    }

    /// `Box.new(value)` and `Box.newIn(value, &arena)`: a box in `Global`
    /// or in the arena holding the value. Their `try` forms reserve the
    /// memory first and, without it, give the value back in an
    /// `AllocError` (02 §07.06).
    pub(super) fn box_new(
        &mut self,
        call: &'a Expression,
        name: &str,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let ty = self.type_of(call)?;
        let Some(argument) = arguments.first() else {
            return Err(self.error(call.span, format!("`Box.{name}` without a value")));
        };
        let Some(value) = self.expression(argument)? else {
            return Ok(None);
        };
        let value_type = self.type_of(argument)?;
        let arena = match arguments.get(1) {
            Some(allocator) if name.ends_with("In") => {
                let Some(pointer) = self.expression(allocator)? else {
                    return Ok(None);
                };
                let pointer_type = self.type_of(allocator)?;
                Some(self.temp(pointer_type, Rvalue::Use(pointer), loc))
            }
            _ => None,
        };
        self.box_of(call.span, name, (value, value_type), arena, ty, loc)
    }

    /// The box `Box.name` makes of `value`, in `arena` for an `In` form;
    /// `ty` is the call's type.
    pub(super) fn box_of(
        &mut self,
        span: crate::source::Span,
        name: &str,
        (value, value_type): (Operand, IrType),
        arena: Option<Operand>,
        ty: IrType,
        loc: Loc,
    ) -> Lowered<Value> {
        let boxed = |value: Operand| {
            let mut operands = vec![value];
            operands.extend(arena.clone());
            Rvalue::Aggregate(ir::AggregateKind::Box, operands)
        };
        if !name.starts_with("try") {
            // A box the checker coerces to a box of a `dyn` value holds the
            // argument's type until the coercion (`coerce`) makes it one.
            let ty = match ty {
                IrType::Box(target) if !target.is_sized() => {
                    IrType::Box(Box::new(value_type.clone()))
                }
                IrType::ArenaBox(target) if !target.is_sized() => {
                    IrType::ArenaBox(Box::new(value_type.clone()))
                }
                ty => ty,
            };
            return Ok(Some(self.temp(ty, boxed(value), loc)));
        }
        let (Some(ok), Some(err)) = (self.cx.variant(&ty, "Ok"), self.cx.variant(&ty, "Err"))
        else {
            return Err(self.error(span, format!("`Box.{name}` that isn't a `Result`")));
        };
        let IrType::Named(result_index) = ty else {
            return Err(self.error(span, format!("`Box.{name}` that isn't a `Result`")));
        };
        let field = |variant: u32| match &self.cx.module.types[result_index as usize].kind {
            ir::TypeDefKind::Union(variants) => variants[variant as usize].fields[0].ty.clone(),
            ir::TypeDefKind::Record(_) => IrType::Unit,
        };
        let (box_type, error_type) = (field(ok), field(err));
        let IrType::Named(error_index) = error_type else {
            return Err(self.error(span, "an `AllocError` that isn't a record"));
        };
        let held = self.local(value_type.clone(), None);
        self.assign(Place::local(held), Rvalue::Use(value), loc);
        let room = self.temp(
            IrType::Bool,
            Rvalue::Reserve(value_type, arena.clone()),
            loc,
        );
        let result = self.local(ty.clone(), None);
        let (fits, full, join) = (self.new_block(), self.new_block(), self.new_block());
        self.terminate(
            TerminatorKind::Branch {
                condition: room,
                then: fits,
                otherwise: full,
            },
            loc,
        );
        self.switch_to(fits);
        let made = self.temp(box_type, boxed(Operand::Move(Place::local(held))), loc);
        let done = Rvalue::Aggregate(ir::AggregateKind::Variant(result_index, ok), vec![made]);
        self.assign(Place::local(result), done, loc);
        self.goto(join, loc);
        self.switch_to(full);
        let error = self.temp(
            IrType::Named(error_index),
            Rvalue::Aggregate(
                ir::AggregateKind::Record(error_index),
                vec![Operand::Move(Place::local(held))],
            ),
            loc,
        );
        let failed = Rvalue::Aggregate(ir::AggregateKind::Variant(result_index, err), vec![error]);
        self.assign(Place::local(result), failed, loc);
        self.goto(join, loc);
        self.switch_to(join);
        Ok(Some(self.hold(result)))
    }

    /// `print(message)`: the runtime writes the message as one entry.
    pub(super) fn print(&mut self, arguments: &'a [Expression], loc: Loc) -> Lowered<Value> {
        let Some(argument) = arguments.first() else {
            return Ok(Some(Operand::Const(ir::Constant::Unit)));
        };
        let Some(message) = self.expression(argument)? else {
            return Ok(None);
        };
        let text = IrType::ptr(false, IrType::Str);
        Ok(Some(self.runtime_call(
            "struck_print",
            vec![(message, text)],
            IrType::Unit,
            loc,
        )))
    }

    /// `RawBuffer.name(arguments)`: the standard library's own memory. Each
    /// operation is one IR form over the buffer the first argument points
    /// to; none checks an index.
    pub(super) fn raw_buffer(
        &mut self,
        call: &'a Expression,
        op: BufferOp,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        if op == BufferOp::Empty {
            let ty = self.type_of(call)?;
            let IrType::Buffer(element) = &ty else {
                return Err(self.error(call.span, "`RawBuffer.empty` that isn't a buffer"));
            };
            let rvalue = Rvalue::EmptyBuffer((**element).clone(), None);
            return Ok(Some(self.temp(ty, rvalue, loc)));
        }
        // `emptyIn(a)`: no slots, in the allocator `a` points to.
        if op == BufferOp::EmptyIn {
            let ty = self.type_of(call)?;
            let Some(allocator) = arguments.first() else {
                return Err(self.error(call.span, "`RawBuffer.emptyIn` without its allocator"));
            };
            let Some(pointer) = self.expression(allocator)? else {
                return Ok(None);
            };
            let rvalue = match &ty {
                IrType::Buffer(element) => Rvalue::EmptyBuffer((**element).clone(), None),
                IrType::ArenaBuffer(element) => {
                    Rvalue::EmptyBuffer((**element).clone(), Some(pointer))
                }
                _ => return Err(self.error(call.span, "`RawBuffer.emptyIn` that isn't a buffer")),
            };
            return Ok(Some(self.temp(ty, rvalue, loc)));
        }
        // `scratch(n)`: `n` slots the budget doesn't count.
        if op == BufferOp::Scratch {
            let ty = self.type_of(call)?;
            let IrType::Buffer(element) = &ty else {
                return Err(self.error(call.span, "`RawBuffer.scratch` that isn't a buffer"));
            };
            let Some(slots) = arguments.first() else {
                return Err(self.error(call.span, "`RawBuffer.scratch` without its size"));
            };
            let Some(slots) = self.expression(slots)? else {
                return Ok(None);
            };
            let memory = self.local(ty.clone(), None);
            let empty = Rvalue::EmptyBuffer((**element).clone(), None);
            self.assign(Place::local(memory), empty, loc);
            self.counting(false, loc);
            self.statement_kind(
                StatementKind::Resize {
                    buffer: Place::local(memory),
                    old: Operand::Const(Constant::Int(0, IntKind::Usize)),
                    new: slots,
                    ok: None,
                },
                loc,
            );
            self.counting(true, loc);
            return Ok(Some(Operand::Move(Place::local(memory))));
        }
        // `emptyLike(b)`: no slots, in `b`'s allocator. Only a consuming
        // step calls it, and a `Vec` in an arena can't be passed by value
        // (O0005), so the allocator is `Global`.
        if op == BufferOp::EmptyLike {
            let ty = self.type_of(call)?;
            let IrType::Buffer(element) = &ty else {
                return Err(self.unsupported(call.span, "a transformation of a `Vec` in an arena"));
            };
            let rvalue = Rvalue::EmptyBuffer((**element).clone(), None);
            return Ok(Some(self.temp(ty, rvalue, loc)));
        }
        let mut values = Vec::new();
        for argument in arguments {
            let Some(value) = self.expression(argument)? else {
                return Ok(None);
            };
            values.push(value);
        }
        let mut values = values.into_iter();
        let (Some(pointer), Some(second)) = (values.next(), values.next()) else {
            return Err(self.error(call.span, "a `RawBuffer` operation without its arguments"));
        };
        let pointer_type = self.type_of(&arguments[0])?;
        let IrType::Ptr { target, .. } = pointer_type.clone() else {
            return Err(self.error(call.span, "a `RawBuffer` operation on a non-reference"));
        };
        let (IrType::Buffer(element) | IrType::ArenaBuffer(element)) = *target else {
            return Err(self.error(call.span, "a `RawBuffer` operation on a non-buffer"));
        };
        let element = *element;
        let holder = self.local(pointer_type, None);
        self.assign(Place::local(holder), Rvalue::Use(pointer), loc);
        let mut buffer = Place::local(holder);
        buffer.projections.push(Projection::Deref);
        let usize = IrType::Int(IntKind::Usize);
        let unit = Some(Operand::Const(Constant::Unit));
        match op {
            // `tryResize(b, old, new)`: `resize`, or `false` out of memory.
            BufferOp::TryResize => {
                let Some(new) = values.next() else {
                    return Err(self.error(call.span, "`RawBuffer.tryResize` without its size"));
                };
                let ok = self.local(IrType::Bool, None);
                self.statement_kind(
                    StatementKind::Resize {
                        buffer,
                        old: second,
                        new,
                        ok: Some(Place::local(ok)),
                    },
                    loc,
                );
                return Ok(Some(Operand::Copy(Place::local(ok))));
            }
            // `freeScratch(b, n)`: `free`, uncounted as `scratch` was.
            BufferOp::FreeScratch => {
                self.counting(false, loc);
                self.statement_kind(
                    StatementKind::Resize {
                        buffer,
                        old: second,
                        new: Operand::Const(Constant::Int(0, IntKind::Usize)),
                        ok: None,
                    },
                    loc,
                );
                self.counting(true, loc);
                return Ok(unit);
            }
            BufferOp::Resize | BufferOp::Free => {
                let new = match values.next() {
                    Some(new) if op == BufferOp::Resize => new,
                    _ => Operand::Const(Constant::Int(0, IntKind::Usize)),
                };
                self.statement_kind(
                    StatementKind::Resize {
                        buffer,
                        old: second,
                        new,
                        ok: None,
                    },
                    loc,
                );
                return Ok(unit);
            }
            // `shift(b, from, to, n)`: a memmove of `n` slots.
            BufferOp::Shift => {
                let (Some(to), Some(count)) = (values.next(), values.next()) else {
                    return Err(self.error(call.span, "`RawBuffer.shift` without its arguments"));
                };
                let from = self.slot(&buffer, second, loc);
                let to = self.slot(&buffer, to, loc);
                self.statement_kind(StatementKind::MoveSlots { from, to, count }, loc);
                return Ok(unit);
            }
            // `writeText(b, at, text)`: `text`'s bytes copied in.
            BufferOp::WriteText => {
                let Some(text) = values.next() else {
                    return Err(self.error(call.span, "`RawBuffer.writeText` without its text"));
                };
                let text_type = IrType::ptr(false, IrType::Str);
                let holder = self.local(text_type, None);
                self.assign(Place::local(holder), Rvalue::Use(text), loc);
                let count = self.temp(
                    usize.clone(),
                    Rvalue::Length(Operand::Copy(Place::local(holder))),
                    loc,
                );
                let mut bytes = Place::local(holder);
                bytes.projections.push(Projection::Deref);
                let from = self.slot(
                    &bytes,
                    Operand::Const(Constant::Int(0, IntKind::Usize)),
                    loc,
                );
                let to = self.slot(&buffer, second, loc);
                self.statement_kind(StatementKind::MoveSlots { from, to, count }, loc);
                return Ok(unit);
            }
            // `writeFloat(b, at, x, bits)`: the runtime writes the text at
            // the slot and gives its length (04 §11.02).
            BufferOp::WriteFloat => {
                let (Some(x), Some(bits)) = (values.next(), values.next()) else {
                    return Err(
                        self.error(call.span, "`RawBuffer.writeFloat` without its arguments")
                    );
                };
                let slot = self.slot(&buffer, second, loc);
                let pointer_type = IrType::ptr(true, element.clone());
                let at = self.temp(
                    pointer_type.clone(),
                    Rvalue::Ref {
                        mutable: true,
                        place: slot,
                    },
                    loc,
                );
                let length = self.runtime_call(
                    crate::runtime::FLOAT_TEXT,
                    vec![
                        (at, pointer_type),
                        (x, IrType::Float(crate::ir::FloatKind::F64)),
                        (bits, IrType::Int(IntKind::U8)),
                    ],
                    usize.clone(),
                    loc,
                );
                return Ok(Some(length));
            }
            // `writeFixed(b, at, x, decimals)`, as `writeFloat`.
            BufferOp::WriteFixed => {
                let (Some(x), Some(decimals)) = (values.next(), values.next()) else {
                    return Err(
                        self.error(call.span, "`RawBuffer.writeFixed` without its arguments")
                    );
                };
                let slot = self.slot(&buffer, second, loc);
                let pointer_type = IrType::ptr(true, element.clone());
                let at = self.temp(
                    pointer_type.clone(),
                    Rvalue::Ref {
                        mutable: true,
                        place: slot,
                    },
                    loc,
                );
                let length = self.runtime_call(
                    crate::runtime::FIXED_TEXT,
                    vec![
                        (at, pointer_type),
                        (x, IrType::Float(crate::ir::FloatKind::F64)),
                        (decimals, usize.clone()),
                    ],
                    usize.clone(),
                    loc,
                );
                return Ok(Some(length));
            }
            BufferOp::Empty
            | BufferOp::EmptyIn
            | BufferOp::EmptyLike
            | BufferOp::Scratch
            | BufferOp::Read
            | BufferOp::Write
            | BufferOp::At
            | BufferOp::AtMut
            | BufferOp::Slice
            | BufferOp::SliceMut => {}
        }
        let index = self.local(usize, None);
        self.assign(Place::local(index), Rvalue::Use(second), loc);
        let mut slot = buffer;
        slot.projections.push(Projection::Index(index));
        Ok(Some(match op {
            BufferOp::Read => self.temp(element, Rvalue::Use(Operand::Move(slot)), loc),
            BufferOp::Write => {
                let Some(value) = values.next() else {
                    return Err(self.error(call.span, "`RawBuffer.write` without a value"));
                };
                self.assign(slot, Rvalue::Use(value), loc);
                return Ok(unit);
            }
            BufferOp::At | BufferOp::AtMut => {
                let mutable = op == BufferOp::AtMut;
                let ty = IrType::ptr(mutable, element);
                self.temp(
                    ty,
                    Rvalue::Ref {
                        mutable,
                        place: slot,
                    },
                    loc,
                )
            }
            // The first `n` slots: `second` was their count.
            BufferOp::Slice | BufferOp::SliceMut => {
                let zero = Operand::Const(Constant::Int(0, IntKind::Usize));
                // The count is read before the index is set to 0.
                let count = Operand::Copy(Place::local(index));
                let length = self.local(IrType::Int(IntKind::Usize), None);
                self.assign(Place::local(length), Rvalue::Use(count), loc);
                self.assign(Place::local(index), Rvalue::Use(zero), loc);
                let mutable = op == BufferOp::SliceMut;
                let ty = IrType::ptr(mutable, IrType::Slice(Box::new(element)));
                let kind = if mutable {
                    SliceKind::Mutable
                } else {
                    SliceKind::Shared
                };
                self.temp(
                    ty,
                    Rvalue::MakeSlice {
                        kind,
                        start: slot,
                        length: Operand::Copy(Place::local(length)),
                    },
                    loc,
                )
            }
            // Each of these returned above.
            BufferOp::Empty
            | BufferOp::EmptyIn
            | BufferOp::EmptyLike
            | BufferOp::Scratch
            | BufferOp::FreeScratch
            | BufferOp::Resize
            | BufferOp::TryResize
            | BufferOp::Free
            | BufferOp::Shift
            | BufferOp::WriteText
            | BufferOp::WriteFloat
            | BufferOp::WriteFixed => {
                return Err(self.error(call.span, "a `RawBuffer` operation lowered twice"))
            }
        }))
    }

    /// `base[_i]`, with `index` held in a fresh `usize` local.
    pub(super) fn slot(&mut self, base: &Place, index: Operand, loc: Loc) -> Place {
        let local = self.local(IrType::Int(IntKind::Usize), None);
        self.assign(Place::local(local), Rvalue::Use(index), loc);
        let mut slot = base.clone();
        slot.projections.push(Projection::Index(local));
        slot
    }
}
