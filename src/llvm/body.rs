//! A function's body: places, operands, assignments, rvalues and
//! terminators.

use super::{
    c_extension, c_result, c_word, int_text, is_memory, is_text, llvm_type, param_type, quote,
    return_type, FnEmitter, Glue, ABORT_ASSERT, ABORT_BOUNDARY, ABORT_BOUNDS, ABORT_DIVIDE_BY_ZERO,
    ABORT_OVERFLOW, ABORT_PANIC, ABORT_UNREACHABLE, ENTRY_ASSERT_LEFT, ENTRY_ASSERT_RIGHT,
};
use crate::ir::layout;
use crate::ir::{
    Abi, AbortKind, AggregateKind, BinOp, Callee, CastKind, CmpOp, Constant, IntKind, IrType, Loc,
    Operand, Place, Projection, Root, Rvalue, Signature, TerminatorKind, UnOp,
};

impl FnEmitter<'_, '_> {
    /// The source location an abort reports, as a C string constant.
    pub(super) fn location(&mut self, loc: Option<Loc>) -> String {
        let at = match loc {
            Some(loc) => (self.emitter.locate)(loc),
            None => self.function.symbol.clone(),
        };
        let mut at = at.into_bytes();
        at.push(0);
        self.emitter.bytes(&at)
    }

    /// The place a failed allocation or an abort names: `loc`, or in a
    /// prelude function the call in the program that ran it. Code of the
    /// program inlined into a prelude function keeps its own place, and
    /// prelude code inlined into the program names the call it replaces.
    pub(super) fn allocation_site(&mut self, loc: Option<Loc>) -> String {
        let in_program = loc.is_some_and(|loc| {
            self.emitter
                .module
                .files
                .get(loc.file as usize)
                .map(String::as_str)
                != Some(crate::project::PRELUDE_CODE_PATH)
        });
        match self.site.clone() {
            // A drop in the program stores no place: the destructor names
            // its own.
            Some(site) if !in_program => {
                let own = self.location(loc);
                let none = self.value(format!("icmp eq ptr {site}, null"));
                self.value(format!("select i1 {none}, ptr {own}, ptr {site}"))
            }
            None if loc.is_some() && !in_program && self.inlined_at.is_some() => {
                self.location(self.inlined_at)
            }
            _ => self.location(loc),
        }
    }

    /// `eq` or `ne` of two `&str` by their bytes: the lengths are equal,
    /// and `memcmp` of that many bytes gives 0.
    pub(super) fn text_equality(&mut self, op: CmpOp, a: &str, b: &str) -> Result<String, String> {
        self.emitter
            .intrinsics
            .insert("declare i32 @memcmp(ptr, ptr, i64)".to_owned());
        let mut parts = |text: &str| {
            (
                self.value(format!("extractvalue {{ ptr, i64 }} {text}, 0")),
                self.value(format!("extractvalue {{ ptr, i64 }} {text}, 1")),
            )
        };
        let (a_data, a_length) = parts(a);
        let (b_data, b_length) = parts(b);
        let same = self.value(format!("icmp eq i64 {a_length}, {b_length}"));
        let length = self.value(format!("select i1 {same}, i64 {a_length}, i64 0"));
        let order = self.value(format!(
            "call i32 @memcmp(ptr {a_data}, ptr {b_data}, i64 {length})"
        ));
        let bytes = self.value(format!("icmp eq i32 {order}, 0"));
        let equal = self.value(format!("and i1 {same}, {bytes}"));
        Ok(match op {
            CmpOp::Ne => self.value(format!("xor i1 {equal}, true")),
            _ => equal,
        })
    }

    pub(super) fn line(&mut self, text: String) {
        self.body.line(text);
    }

    /// A fresh SSA name holding `instruction`.
    pub(super) fn value(&mut self, instruction: String) -> String {
        self.body.value(instruction)
    }

    pub(super) fn copy(&mut self, to: &str, from: &str, ty: &IrType) -> Result<(), String> {
        self.emitter.copy(&mut self.body, to, from, ty)
    }

    /// Stores a register value of type `ty`.
    pub(super) fn store(&mut self, ty: &IrType, value: &str, address: &str) -> Result<(), String> {
        if *ty != IrType::Unit {
            self.line(format!("store {} {value}, ptr {address}", llvm_type(ty)?));
        }
        Ok(())
    }

    pub(super) fn root_type(&self, root: &Root) -> Result<IrType, String> {
        Ok(match root {
            Root::Local(index) => self.function.locals[*index as usize].ty.clone(),
            Root::Global(symbol) => self
                .emitter
                .module
                .globals
                .iter()
                .find(|global| global.symbol == *symbol)
                .map(|global| global.ty.clone())
                .ok_or_else(|| format!("no global `{symbol}`"))?,
        })
    }

    /// A place's address and type.
    pub(super) fn address(&mut self, place: &Place) -> Result<(String, IrType), String> {
        let mut address = match &place.root {
            Root::Local(index) => format!("%l{index}"),
            Root::Global(symbol) => format!("@{}", quote(symbol)),
        };
        let mut ty = self.root_type(&place.root)?;
        let mut variant = None;
        for projection in &place.projections {
            match projection {
                // An arena buffer's memory is its first word.
                Projection::Field(0) if matches!(ty, IrType::ArenaBuffer(_)) => {
                    let IrType::ArenaBuffer(element) = ty else {
                        unreachable!("matched above");
                    };
                    ty = IrType::Buffer(element);
                }
                Projection::Field(index) => {
                    let fields = self.emitter.fields(&ty, variant.take())?;
                    let (field, offset) = fields
                        .get(*index as usize)
                        .cloned()
                        .ok_or_else(|| format!("no field {index} of `{ty:?}`"))?;
                    address = self.body.offset(&address, offset);
                    ty = field;
                }
                Projection::Variant(index) => variant = Some(*index),
                Projection::Deref => match ty {
                    IrType::Ptr { target, .. } | IrType::Box(target) | IrType::ArenaBox(target)
                        if target.is_sized() =>
                    {
                        address = self.value(format!("load ptr, ptr {address}"));
                        ty = *target;
                    }
                    // A `&[T]`, `&str`, `&dyn` or box of a `dyn` value
                    // holds its data's address first.
                    IrType::Ptr { target, .. } | IrType::Box(target) | IrType::ArenaBox(target)
                        if matches!(*target, IrType::Slice(_) | IrType::Str | IrType::Dyn(_)) =>
                    {
                        address = self.value(format!("load ptr, ptr {address}"));
                        ty = *target;
                    }
                    other => {
                        return Err(format!(
                            "a dereference of `{other:?}` (not in the native backend yet)"
                        ))
                    }
                },
                Projection::Index(local) => {
                    let element = match ty {
                        IrType::Array(element, _) | IrType::Slice(element) => *element,
                        IrType::Str => IrType::Int(IntKind::U8),
                        IrType::Buffer(element) | IrType::ArenaBuffer(element) => {
                            address = self.value(format!("load ptr, ptr {address}"));
                            *element
                        }
                        other => return Err(format!("an index into `{other:?}`")),
                    };
                    let size = self.emitter.layout(&element)?.size;
                    let index = self.value(format!("load i64, ptr %l{local}"));
                    address = self.value(format!(
                        "getelementptr inbounds [{size} x i8], ptr {address}, i64 {index}"
                    ));
                    ty = element;
                }
            }
        }
        Ok((address, ty))
    }

    pub(super) fn operand_type(&mut self, operand: &Operand) -> Result<IrType, String> {
        Ok(match operand {
            Operand::Copy(place) | Operand::Move(place) => {
                let saved = std::mem::take(&mut self.body.out);
                let next = self.body.next;
                let ty = self.address(place).map(|(_, ty)| ty);
                self.body.out = saved;
                self.body.next = next;
                ty?
            }
            Operand::Const(constant) => match constant {
                Constant::Unit => IrType::Unit,
                Constant::Bool(_) => IrType::Bool,
                Constant::Char(_) => IrType::Char,
                Constant::Int(_, kind) => IrType::Int(*kind),
                Constant::Float(_, kind) => IrType::Float(*kind),
                Constant::Str(_) => IrType::ptr(false, IrType::Str),
                Constant::Bytes(bytes) => {
                    IrType::Array(Box::new(IrType::Int(IntKind::U8)), bytes.len() as u64)
                }
                Constant::Function(symbol) => IrType::Fn(Box::new(
                    self.emitter
                        .signatures
                        .get(symbol.as_str())
                        .cloned()
                        .ok_or_else(|| format!("no function `{symbol}`"))?,
                )),
            },
        })
    }

    /// A register operand's value and type.
    pub(super) fn operand(&mut self, operand: &Operand) -> Result<(String, IrType), String> {
        match operand {
            Operand::Copy(place) | Operand::Move(place) => {
                let (address, ty) = self.address(place)?;
                if is_memory(&ty) {
                    return Err(format!("a `{ty:?}` value in a register"));
                }
                if ty == IrType::Unit {
                    return Ok(("zeroinitializer".to_owned(), ty));
                }
                let value = self.value(format!("load {}, ptr {address}", llvm_type(&ty)?));
                Ok((value, ty))
            }
            Operand::Const(constant) => {
                let ty = self.operand_type(operand)?;
                Ok((self.emitter.constant(constant)?, ty))
            }
        }
    }

    /// An argument as passed: a register value, or the address of a value
    /// in memory, which the callee copies.
    pub(super) fn argument(&mut self, operand: &Operand) -> Result<String, String> {
        match operand {
            Operand::Copy(place) | Operand::Move(place) => {
                let (address, ty) = self.address(place)?;
                if is_memory(&ty) {
                    return Ok(address);
                }
                if ty == IrType::Unit {
                    return Ok("zeroinitializer".to_owned());
                }
                Ok(self.value(format!("load {}, ptr {address}", llvm_type(&ty)?)))
            }
            Operand::Const(_) => Ok(self.operand(operand)?.0),
        }
    }

    /// Writes a false `assert`'s side as an entry of `kind`, rendered as
    /// the interpreter renders values (05 §13.08).
    fn assert_side(&mut self, kind: u8, side: &Operand) -> Result<(), String> {
        let ty = self.operand_type(side)?;
        let layout = self.emitter.layout(&ty)?;
        let slot = self.body.alloca(&layout);
        if layout.size > 0 {
            self.write(side, &slot, &ty)?;
        }
        let show = self.emitter.glue_symbol(Glue::Show, &ty);
        self.line(format!("call void @struck_w_begin(i32 {kind})"));
        self.line(format!("call void @{}(ptr {slot})", quote(&show)));
        self.line("call void @struck_w_end()".to_owned());
        Ok(())
    }

    /// Writes an operand of type `ty` at `address`.
    pub(super) fn write(
        &mut self,
        operand: &Operand,
        address: &str,
        ty: &IrType,
    ) -> Result<(), String> {
        if is_memory(ty) {
            let (Operand::Copy(place) | Operand::Move(place)) = operand else {
                return Err(format!("a constant of type `{ty:?}`"));
            };
            let (from, _) = self.address(place)?;
            return self.copy(address, &from, ty);
        }
        let (value, ty) = self.operand(operand)?;
        self.store(&ty, &value, address)
    }

    pub(super) fn assign(&mut self, place: &Place, rvalue: &Rvalue) -> Result<(), String> {
        match rvalue {
            Rvalue::Use(operand) => {
                let (address, ty) = self.address(place)?;
                self.write(operand, &address, &ty)
            }
            Rvalue::Aggregate(kind, operands) => {
                let (address, ty) = self.address(place)?;
                let variant = match kind {
                    AggregateKind::Tuple | AggregateKind::Record(_) => None,
                    AggregateKind::Variant(_, variant) => Some(*variant),
                    AggregateKind::Array(element) => {
                        let size = layout::layout(self.emitter.module, element)?.size;
                        let mut offset = 0;
                        for operand in operands {
                            let at = self.body.offset(&address, offset);
                            self.write(operand, &at, element)?;
                            offset += size;
                        }
                        return Ok(());
                    }
                    AggregateKind::Box => return Err("a box built outside a statement".to_owned()),
                };
                let fields = self.emitter.fields(&ty, variant)?;
                for (operand, (field, offset)) in operands.iter().zip(fields) {
                    let at = self.body.offset(&address, offset);
                    self.write(operand, &at, &field)?;
                }
                if let Some(variant) = variant {
                    self.emitter
                        .set_variant(&mut self.body, &address, &ty, variant)?;
                }
                Ok(())
            }
            Rvalue::Repeat(operand, count) => {
                let (address, ty) = self.address(place)?;
                let IrType::Array(element, _) = ty else {
                    return Err(format!("a repeat into `{ty:?}`, which isn't an array"));
                };
                let size = layout::layout(self.emitter.module, &element)?.size;
                let usize = layout::layout(self.emitter.module, &IrType::Int(IntKind::Usize))?;
                let counter = self.body.alloca(&usize);
                let (head, step, done) = (
                    self.body.fresh("head"),
                    self.body.fresh("step"),
                    self.body.fresh("done"),
                );
                self.line(format!("store i64 0, ptr {counter}"));
                self.line(format!("br label %{head}"));
                self.body.label(&head);
                let at = self.value(format!("load i64, ptr {counter}"));
                let more = self.value(format!("icmp ult i64 {at}, {count}"));
                self.line(format!("br i1 {more}, label %{step}, label %{done}"));
                self.body.label(&step);
                let slot = self.value(format!(
                    "getelementptr inbounds [{size} x i8], ptr {address}, i64 {at}"
                ));
                self.write(operand, &slot, &element)?;
                let next = self.value(format!("add i64 {at}, 1"));
                self.line(format!("store i64 {next}, ptr {counter}"));
                self.line(format!("br label %{head}"));
                self.body.label(&done);
                Ok(())
            }
            Rvalue::Checked(..) => {
                let pair = self.rvalue(rvalue)?;
                let (address, ty) = self.address(place)?;
                let fields = self.emitter.fields(&ty, None)?;
                let IrType::Int(kind) = fields[0].0 else {
                    return Err("a checked operation's result isn't an integer".to_owned());
                };
                let bits = kind.bits();
                let value = self.value(format!("extractvalue {{ i{bits}, i1 }} {pair}, 0"));
                let flag = self.value(format!("extractvalue {{ i{bits}, i1 }} {pair}, 1"));
                let at = self.body.offset(&address, fields[0].1);
                self.line(format!("store i{bits} {value}, ptr {at}"));
                let at = self.body.offset(&address, fields[1].1);
                self.line(format!("store i1 {flag}, ptr {at}"));
                Ok(())
            }
            Rvalue::CompareExchange {
                place: atomic,
                expected,
                new,
            } => {
                let (target, ty) = self.address(atomic)?;
                let llvm = llvm_type(&ty)?;
                let (expected, _) = self.operand(expected)?;
                let (new, _) = self.operand(new)?;
                let pair = self.value(format!(
                    "cmpxchg ptr {target}, {llvm} {expected}, {llvm} {new} seq_cst seq_cst"
                ));
                let old = self.value(format!("extractvalue {{ {llvm}, i1 }} {pair}, 0"));
                let flag = self.value(format!("extractvalue {{ {llvm}, i1 }} {pair}, 1"));
                let (address, result) = self.address(place)?;
                let fields = self.emitter.fields(&result, None)?;
                let at = self.body.offset(&address, fields[0].1);
                self.line(format!("store {llvm} {old}, ptr {at}"));
                let at = self.body.offset(&address, fields[1].1);
                self.line(format!("store i1 {flag}, ptr {at}"));
                Ok(())
            }
            Rvalue::Discriminant(union) => {
                let (from, ty) = self.address(union)?;
                let index = self.emitter.discriminant(&mut self.body, &from, &ty)?;
                let (address, _) = self.address(place)?;
                self.line(format!("store i32 {index}, ptr {address}"));
                Ok(())
            }
            // A borrow of a `dyn` value, text or a slice is the fat pointer
            // that reaches it, length or table included.
            Rvalue::Ref { place: target, .. }
                if target.projections.last() == Some(&Projection::Deref)
                    && matches!(
                        self.address(target)?.1,
                        IrType::Dyn(_) | IrType::Str | IrType::Slice(_)
                    ) =>
            {
                let mut holder = target.clone();
                holder.projections.pop();
                let (from, ty) = self.address(&holder)?;
                let fat_type = llvm_type(&ty)?;
                let fat = self.value(format!("load {fat_type}, ptr {from}"));
                let (address, _) = self.address(place)?;
                self.line(format!("store {fat_type} {fat}, ptr {address}"));
                Ok(())
            }
            Rvalue::Ref { place: target, .. } => {
                let (pointer, _) = self.address(target)?;
                let (address, _) = self.address(place)?;
                self.line(format!("store ptr {pointer}, ptr {address}"));
                Ok(())
            }
            rvalue => {
                let value = self.rvalue(rvalue)?;
                let (address, ty) = self.address(place)?;
                self.store(&ty, &value, &address)
            }
        }
    }

    /// A register rvalue's value.
    pub(super) fn rvalue(&mut self, rvalue: &Rvalue) -> Result<String, String> {
        Ok(match rvalue {
            Rvalue::Use(operand) => self.operand(operand)?.0,
            Rvalue::AtomicLoad(atomic) => {
                let (address, ty) = self.address(atomic)?;
                let align = self.emitter.layout(&ty)?.align;
                self.value(format!(
                    "load atomic {}, ptr {address} seq_cst, align {align}",
                    llvm_type(&ty)?
                ))
            }
            Rvalue::AtomicRmw(op, atomic, value) => {
                let (address, ty) = self.address(atomic)?;
                let (value, _) = self.operand(value)?;
                let name = match op {
                    crate::ir::AtomicOp::Add => "add",
                    crate::ir::AtomicOp::Sub => "sub",
                    crate::ir::AtomicOp::And => "and",
                    crate::ir::AtomicOp::Or => "or",
                    crate::ir::AtomicOp::Xchg => "xchg",
                };
                self.value(format!(
                    "atomicrmw {name} ptr {address}, {} {value} seq_cst",
                    llvm_type(&ty)?
                ))
            }
            Rvalue::Binary(op, left, right) => {
                let (a, ty) = self.operand(left)?;
                let (b, _) = self.operand(right)?;
                let instruction = match (&ty, op) {
                    (IrType::Float(_), BinOp::Add) => "fadd",
                    (IrType::Float(_), BinOp::Sub) => "fsub",
                    (IrType::Float(_), BinOp::Mul) => "fmul",
                    (IrType::Float(_), BinOp::Div) => "fdiv",
                    (IrType::Float(_), BinOp::Rem) => "frem",
                    (_, BinOp::Add) => "add",
                    (_, BinOp::Sub) => "sub",
                    (_, BinOp::Mul) => "mul",
                    (IrType::Int(kind), BinOp::Div) if kind.signed() => "sdiv",
                    (_, BinOp::Div) => "udiv",
                    (IrType::Int(kind), BinOp::Rem) if kind.signed() => "srem",
                    (_, BinOp::Rem) => "urem",
                    (_, BinOp::And) => "and",
                    (_, BinOp::Or) => "or",
                    (_, BinOp::Xor) => "xor",
                    (_, BinOp::Shl) => "shl",
                    (IrType::Int(kind), BinOp::Shr) if kind.signed() => "ashr",
                    (_, BinOp::Shr) => "lshr",
                };
                self.value(format!("{instruction} {} {a}, {b}", llvm_type(&ty)?))
            }
            Rvalue::Checked(op, left, right) => {
                let (a, ty) = self.operand(left)?;
                let (b, _) = self.operand(right)?;
                let IrType::Int(kind) = ty else {
                    return Err("a checked operation on a value that isn't an integer".to_owned());
                };
                let sign = if kind.signed() { "s" } else { "u" };
                let name = match op {
                    BinOp::Add => "add",
                    BinOp::Sub => "sub",
                    _ => "mul",
                };
                let bits = kind.bits();
                let intrinsic = format!("@llvm.{sign}{name}.with.overflow.i{bits}");
                self.emitter.intrinsics.insert(format!(
                    "declare {{ i{bits}, i1 }} {intrinsic}(i{bits}, i{bits})"
                ));
                self.value(format!(
                    "call {{ i{bits}, i1 }} {intrinsic}(i{bits} {a}, i{bits} {b})"
                ))
            }
            Rvalue::Unary(op, operand) => {
                let (value, ty) = self.operand(operand)?;
                let text = llvm_type(&ty)?;
                match (op, &ty) {
                    (UnOp::Neg, IrType::Float(_)) => self.value(format!("fneg {text} {value}")),
                    (UnOp::Neg, _) => self.value(format!("sub {text} 0, {value}")),
                    (UnOp::Not, IrType::Bool) => self.value(format!("xor i1 {value}, true")),
                    (UnOp::Not, _) => self.value(format!("xor {text} {value}, -1")),
                    (UnOp::Floor | UnOp::Ceil | UnOp::Round | UnOp::Trunc, _) => {
                        let name = match op {
                            UnOp::Floor => "floor",
                            UnOp::Ceil => "ceil",
                            UnOp::Round => "round",
                            _ => "trunc",
                        };
                        let suffix = if text == "float" { "f32" } else { "f64" };
                        let intrinsic = format!("@llvm.{name}.{suffix}");
                        self.emitter
                            .intrinsics
                            .insert(format!("declare {text} {intrinsic}({text})"));
                        self.value(format!("call {text} {intrinsic}({text} {value})"))
                    }
                }
            }
            Rvalue::Compare(op, left, right) => {
                let (a, ty) = self.operand(left)?;
                let (b, _) = self.operand(right)?;
                if matches!(&ty, IrType::Ptr { target, .. } if **target == IrType::Str) {
                    return self.text_equality(*op, &a, &b);
                }
                let predicate = match (&ty, op) {
                    // An ordered comparison is false on NaN; `!=` is true.
                    (IrType::Float(_), CmpOp::Eq) => "fcmp oeq",
                    (IrType::Float(_), CmpOp::Ne) => "fcmp une",
                    (IrType::Float(_), CmpOp::Lt) => "fcmp olt",
                    (IrType::Float(_), CmpOp::Le) => "fcmp ole",
                    (IrType::Float(_), CmpOp::Gt) => "fcmp ogt",
                    (IrType::Float(_), CmpOp::Ge) => "fcmp oge",
                    (_, CmpOp::Eq) => "icmp eq",
                    (_, CmpOp::Ne) => "icmp ne",
                    (IrType::Int(kind), CmpOp::Lt) if kind.signed() => "icmp slt",
                    (IrType::Int(kind), CmpOp::Le) if kind.signed() => "icmp sle",
                    (IrType::Int(kind), CmpOp::Gt) if kind.signed() => "icmp sgt",
                    (IrType::Int(kind), CmpOp::Ge) if kind.signed() => "icmp sge",
                    (_, CmpOp::Lt) => "icmp ult",
                    (_, CmpOp::Le) => "icmp ule",
                    (_, CmpOp::Gt) => "icmp ugt",
                    (_, CmpOp::Ge) => "icmp uge",
                };
                self.value(format!("{predicate} {} {a}, {b}", llvm_type(&ty)?))
            }
            Rvalue::Cast(kind, operand, target) => {
                let (value, source) = self.operand(operand)?;
                let from = llvm_type(&source)?;
                let to = llvm_type(target)?;
                match (kind, &source, target) {
                    (CastKind::IntToInt, _, IrType::Int(to_kind)) => {
                        let (bits, signed) = match &source {
                            IrType::Int(kind) => (kind.bits(), kind.signed()),
                            IrType::Char => (32, false),
                            _ => (1, false),
                        };
                        let to_bits = to_kind.bits();
                        if bits == to_bits {
                            value
                        } else if bits > to_bits {
                            self.value(format!("trunc {from} {value} to {to}"))
                        } else if signed {
                            self.value(format!("sext {from} {value} to {to}"))
                        } else {
                            self.value(format!("zext {from} {value} to {to}"))
                        }
                    }
                    (CastKind::IntToFloat, IrType::Int(kind), _) => {
                        let how = if kind.signed() { "sitofp" } else { "uitofp" };
                        self.value(format!("{how} {from} {value} to {to}"))
                    }
                    // Both are `i32`; the code is a scalar value.
                    (CastKind::IntToInt, _, IrType::Char) => value,
                    // Truncates toward zero and saturates; NaN is zero.
                    (CastKind::FloatToInt, _, IrType::Int(kind)) => {
                        let how = if kind.signed() { "fptosi" } else { "fptoui" };
                        let suffix = match source {
                            IrType::Float(kind) => kind.name(),
                            _ => "f64",
                        };
                        let intrinsic = format!("@llvm.{how}.sat.{to}.{suffix}");
                        self.emitter
                            .intrinsics
                            .insert(format!("declare {to} {intrinsic}({from})"));
                        self.value(format!("call {to} {intrinsic}({from} {value})"))
                    }
                    // Both are `ptr`.
                    (CastKind::Address, _, _) => value,
                    (CastKind::Bits, _, _) => self.value(format!("bitcast {from} {value} to {to}")),
                    (CastKind::FloatToFloat, _, _) if source == *target => value,
                    (CastKind::FloatToFloat, IrType::Float(from_kind), IrType::Float(to_kind))
                        if from_kind < to_kind =>
                    {
                        self.value(format!("fpext {from} {value} to {to}"))
                    }
                    (CastKind::FloatToFloat, _, _) => {
                        self.value(format!("fptrunc {from} {value} to {to}"))
                    }
                    (kind, _, _) => {
                        return Err(format!(
                            "the cast `{kind:?}` (not in the native backend yet)"
                        ))
                    }
                }
            }
            // A `&dyn` is the address, then the vtable's.
            Rvalue::MakeDyn { pointer, vtable } => {
                let (address, _) = self.operand(pointer)?;
                let half = self.value(format!(
                    "insertvalue {{ ptr, ptr }} undef, ptr {address}, 0"
                ));
                self.value(format!(
                    "insertvalue {{ ptr, ptr }} {half}, ptr @\"vtable.{vtable}\", 1"
                ))
            }
            Rvalue::Length(operand) => {
                let (value, _) = self.operand(operand)?;
                self.value(format!("extractvalue {{ ptr, i64 }} {value}, 1"))
            }
            // No slots: the address is the alignment, never dereferenced.
            Rvalue::EmptyBuffer(element, arena) => {
                let align = self.emitter.layout(element)?.align.max(1);
                let empty = self.value(format!("inttoptr i64 {align} to ptr"));
                match arena {
                    None => empty,
                    Some(arena) => {
                        let (arena, _) = self.operand(arena)?;
                        let half =
                            self.value(format!("insertvalue {{ ptr, ptr }} undef, ptr {empty}, 0"));
                        self.value(format!("insertvalue {{ ptr, ptr }} {half}, ptr {arena}, 1"))
                    }
                }
            }
            Rvalue::Reserve(ty, arena) => {
                let layout = self.emitter.layout(ty)?;
                let done = match arena {
                    None => self.value(format!(
                        "call i8 @struck_reserve(i64 {}, i64 {})",
                        layout.size, layout.align
                    )),
                    Some(arena) => {
                        let (arena, _) = self.operand(arena)?;
                        self.value(format!(
                            "call i8 @struck_arena_reserve(ptr {arena}, i64 {}, i64 {})",
                            layout.size, layout.align
                        ))
                    }
                };
                self.value(format!("trunc i8 {done} to i1"))
            }
            Rvalue::MakeSlice { start, length, .. } => {
                let (data, _) = self.address(start)?;
                let (length, _) = self.operand(length)?;
                let half = self.value(format!("insertvalue {{ ptr, i64 }} undef, ptr {data}, 0"));
                self.value(format!(
                    "insertvalue {{ ptr, i64 }} {half}, i64 {length}, 1"
                ))
            }
            Rvalue::Column {
                row,
                column,
                columns,
                capacity,
            } => {
                let (memory, ty) = self.operand(columns)?;
                let memory = match ty {
                    IrType::ArenaBuffer(_) => {
                        self.value(format!("extractvalue {{ ptr, ptr }} {memory}, 0"))
                    }
                    _ => memory,
                };
                let (capacity, _) = self.operand(capacity)?;
                self.emitter
                    .column_address(&mut self.body, *row, *column, &memory, &capacity)?
            }
            other => {
                return Err(format!(
                    "the rvalue `{other:?}` (not in the native backend yet)"
                ))
            }
        })
    }

    pub(super) fn terminator(
        &mut self,
        kind: &TerminatorKind,
        loc: Option<Loc>,
    ) -> Result<(), String> {
        match kind {
            TerminatorKind::Goto(target) => self.line(format!("br label %bb{target}")),
            TerminatorKind::Branch {
                condition,
                then,
                otherwise,
            } => {
                let (value, _) = self.operand(condition)?;
                self.line(format!(
                    "br i1 {value}, label %bb{then}, label %bb{otherwise}"
                ));
            }
            TerminatorKind::Switch {
                value,
                cases,
                default,
            } => {
                let (value, ty) = self.operand(value)?;
                let text = llvm_type(&ty)?;
                let cases: Vec<String> = cases
                    .iter()
                    .map(|(case, target)| {
                        let case = match &ty {
                            IrType::Int(kind) => int_text(*case, *kind),
                            _ => case.to_string(),
                        };
                        format!("{text} {case}, label %bb{target}")
                    })
                    .collect();
                self.line(format!(
                    "switch {text} {value}, label %bb{default} [ {} ]",
                    cases.join(" ")
                ));
            }
            TerminatorKind::Call {
                callee,
                args,
                destination,
                next,
            } => {
                let mut receiver: Option<String> = None;
                let c = matches!(callee, Callee::Direct(symbol) if self.emitter.c_abi.contains(symbol.as_str()));
                // A prelude function reads the place of this call on
                // entry. One called from another is handed the outer
                // call's place again: a function the outer one called in
                // between may have set its own.
                if matches!(callee, Callee::Direct(symbol) if self.emitter.library.contains(symbol.as_str()))
                {
                    let at = self.allocation_site(loc);
                    self.line(format!("store ptr {at}, ptr @struck_alloc_site"));
                }
                let (target, signature) = match callee {
                    Callee::Direct(symbol) => (
                        format!("@{}", quote(symbol)),
                        self.emitter
                            .signatures
                            .get(symbol.as_str())
                            .cloned()
                            .ok_or_else(|| format!("no function `{symbol}`"))?,
                    ),
                    // A function pointer's signature is its type's.
                    Callee::Indirect(operand) => {
                        let IrType::Fn(signature) = self.operand_type(operand)? else {
                            return Err(
                                "an indirect call of a value that isn't a function".to_owned()
                            );
                        };
                        // The value may be `panic`, whose abort names
                        // this call's place.
                        if self
                            .emitter
                            .signatures
                            .contains_key(crate::runtime::PANIC_VALUE)
                        {
                            let at = self.location(loc);
                            self.line(format!("store ptr {at}, ptr @struck_call_site"));
                        }
                        (self.argument(operand)?, *signature)
                    }
                    // The slot's function, from the vtable next to the
                    // address; it takes the address alone.
                    Callee::Dynamic(slot) => {
                        let first = args
                            .first()
                            .ok_or_else(|| "a dynamic call without a receiver".to_owned())?;
                        let IrType::Ptr { target, .. } = self.operand_type(first)? else {
                            return Err(
                                "a dynamic call through a value that isn't `&dyn`".to_owned()
                            );
                        };
                        let IrType::Dyn(index) = *target else {
                            return Err(
                                "a dynamic call through a value that isn't `&dyn`".to_owned()
                            );
                        };
                        let method = self
                            .emitter
                            .module
                            .dyns
                            .get(index as usize)
                            .and_then(|def| def.methods.get(*slot as usize))
                            .cloned()
                            .ok_or_else(|| format!("no slot {slot} of dyn {index}"))?;
                        let fat = self.argument(first)?;
                        let address = self.value(format!("extractvalue {{ ptr, ptr }} {fat}, 0"));
                        let table = self.value(format!("extractvalue {{ ptr, ptr }} {fat}, 1"));
                        let entry = self.value(format!(
                            "getelementptr inbounds ptr, ptr {table}, i64 {slot}"
                        ));
                        let function = self.value(format!("load ptr, ptr {entry}"));
                        receiver = Some(address);
                        let mut params = vec![IrType::ptr(false, IrType::Unit)];
                        params.extend(method.params);
                        (
                            function,
                            Signature {
                                params,
                                result: method.result,
                            },
                        )
                    }
                };
                let mut values = Vec::new();
                // C returns `Option` of a raw pointer as its address.
                let in_memory = is_memory(&signature.result) && !c;
                let mut result_at = None;
                if in_memory {
                    // The callee writes its result where the caller says.
                    let at = match destination {
                        Some(place) if place.projections.is_empty() => self.address(place)?.0,
                        _ => {
                            let layout = self.emitter.layout(&signature.result)?;
                            self.body.alloca(&layout)
                        }
                    };
                    values.push(format!("ptr {at}"));
                    result_at = Some(at);
                }
                for (index, (arg, ty)) in args.iter().zip(&signature.params).enumerate() {
                    let value = match (&receiver, index) {
                        (Some(address), 0) => address.clone(),
                        _ => self.argument(arg)?,
                    };
                    if c && is_text(ty) {
                        // C takes `&str` as its address and length.
                        let address = self.value(format!("extractvalue {{ ptr, i64 }} {value}, 0"));
                        let length = self.value(format!("extractvalue {{ ptr, i64 }} {value}, 1"));
                        values.push(format!("ptr {address}"));
                        values.push(format!("i64 {length}"));
                    } else if c && is_memory(ty) {
                        // One word: a raw pointer or a handle (04 §12.06).
                        let word = c_word(ty, self.emitter.module);
                        let loaded = self.value(format!("load {word}, ptr {value}"));
                        values.push(format!("{word} {loaded}"));
                    } else if c {
                        let extension = c_extension(ty, self.emitter.extends_narrow);
                        values.push(format!("{}{extension} {value}", llvm_type(ty)?));
                    } else {
                        values.push(format!("{} {value}", param_type(ty)?));
                    }
                }
                let result = if c {
                    c_result(
                        &signature.result,
                        self.emitter.module,
                        self.emitter.extends_narrow,
                    )?
                } else {
                    return_type(&signature.result)?
                };
                let call = format!("call {result} {target}({})", values.join(", "));
                // A C function of `()` returns nothing to store.
                let nothing = c && signature.result == IrType::Unit;
                match (destination, signature.result == IrType::Never || nothing) {
                    (_, true) => self.line(call),
                    (destination, false) if in_memory => {
                        self.line(call);
                        if let (Some(place), Some(at)) = (destination, result_at) {
                            if !place.projections.is_empty() {
                                let (address, ty) = self.address(place)?;
                                self.copy(&address, &at, &ty)?;
                            }
                        }
                    }
                    (Some(place), false) if c && is_memory(&signature.result) => {
                        let word = c_word(&signature.result, self.emitter.module);
                        let result = self.value(call);
                        let (address, _) = self.address(place)?;
                        self.line(format!("store {word} {result}, ptr {address}"));
                    }
                    (Some(place), false) => {
                        let result = self.value(call);
                        let (address, ty) = self.address(place)?;
                        self.store(&ty, &result, &address)?;
                    }
                    (None, false) => {
                        let _ = self.value(call);
                    }
                }
                match next {
                    Some(next) => self.line(format!("br label %bb{next}")),
                    None => self.line("unreachable".to_owned()),
                }
            }
            TerminatorKind::Return(_)
                if self.function.abi == Abi::C && self.function.result == IrType::Unit =>
            {
                self.line("ret void".to_owned());
            }
            TerminatorKind::Return(Operand::Copy(place) | Operand::Move(place))
                if self.function.abi == Abi::C && is_memory(&self.function.result) =>
            {
                let word = c_word(&self.function.result, self.emitter.module);
                let (address, _) = self.address(place)?;
                let value = self.value(format!("load {word}, ptr {address}"));
                self.line(format!("ret {word} {value}"));
            }
            TerminatorKind::Return(operand) => {
                if is_memory(&self.function.result) {
                    let ty = self.function.result.clone();
                    self.write(operand, "%ret", &ty)?;
                    self.line("ret void".to_owned());
                } else {
                    let (value, ty) = self.operand(operand)?;
                    self.line(format!("ret {} {value}", llvm_type(&ty)?));
                }
            }
            TerminatorKind::Abort(abort) => {
                // In a prelude function, the call in the program that ran
                // it (03 §09.05).
                let at = self.allocation_site(loc);
                let (code, message, index, length) = match abort {
                    AbortKind::Overflow => (ABORT_OVERFLOW, None, None, None),
                    AbortKind::DivideByZero => (ABORT_DIVIDE_BY_ZERO, None, None, None),
                    AbortKind::Bounds { index, length } => {
                        (ABORT_BOUNDS, None, Some(index), Some(length))
                    }
                    AbortKind::Panic(message) => (ABORT_PANIC, Some(message), None, None),
                    AbortKind::Boundary(offset) => (ABORT_BOUNDARY, None, Some(offset), None),
                    AbortKind::Unreachable => (ABORT_UNREACHABLE, None, None, None),
                    AbortKind::Assert(sides) => {
                        if let Some((left, right)) = sides {
                            self.assert_side(ENTRY_ASSERT_LEFT, left)?;
                            self.assert_side(ENTRY_ASSERT_RIGHT, right)?;
                        }
                        (ABORT_ASSERT, None, None, None)
                    }
                };
                let (pointer, size) = match message {
                    Some(message) => {
                        let (value, _) = self.operand(message)?;
                        let pointer = self.value(format!("extractvalue {{ ptr, i64 }} {value}, 0"));
                        let size = self.value(format!("extractvalue {{ ptr, i64 }} {value}, 1"));
                        (pointer, size)
                    }
                    None => ("null".to_owned(), "0".to_owned()),
                };
                let mut word = |operand: Option<&crate::ir::Operand>| -> Result<String, String> {
                    match operand {
                        Some(operand) => Ok(self.operand(operand)?.0),
                        None => Ok("0".to_owned()),
                    }
                };
                let index = word(index)?;
                let length = word(length)?;
                self.line(format!(
                    "call void @struck_abort(i32 {code}, ptr {at}, ptr {pointer}, i64 {size}, i64 {index}, i64 {length})"
                ));
                self.line("unreachable".to_owned());
            }
        }
        Ok(())
    }
}
