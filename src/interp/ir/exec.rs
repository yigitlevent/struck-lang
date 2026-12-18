//! Places, operands, statements and terminators, as the native backend
//! runs them (04 §11.02): every local is bytes in its frame, and an
//! aggregate is written a field at a time.

use std::rc::Rc;

use super::memory::word;
use super::scalar;
use super::{FnInfo, Frame, Machine, Site, Step, Stop, EXTERN, FUNCTION, NO_DROP};
use crate::ir::{
    AbortKind, AggregateKind, AtomicOp, BinOp, Callee, CastKind, Constant, IntKind, IrType, Loc,
    Operand, Place, Projection, Root, Rvalue, Statement, StatementKind, Terminator, TerminatorKind,
};

/// Where a block goes when it ends.
enum Next {
    Block(u32),
    Return(Vec<u8>),
}

impl<'m> Machine<'m> {
    fn info(&mut self, index: usize) -> Step<'m, Rc<FnInfo>> {
        if let Some(info) = &self.infos[index] {
            return Ok(info.clone());
        }
        let function = &self.module.functions[index];
        let mut offsets = Vec::new();
        let mut size: u64 = 0;
        for local in &function.locals {
            if local.ty == IrType::Never {
                offsets.push(size);
                continue;
            }
            let layout = self.layout(&local.ty)?;
            let align = layout.align.max(1);
            size = size.div_ceil(align) * align;
            offsets.push(size);
            size += layout.size;
        }
        let library = function.loc.is_some_and(|loc| {
            self.module.files.get(loc.file as usize).map(String::as_str)
                == Some(crate::project::PRELUDE_CODE_PATH)
        });
        let info = Rc::new(FnInfo {
            offsets,
            size,
            library,
        });
        self.infos[index] = Some(info.clone());
        Ok(info)
    }

    /// Calls the function at `address`: one of the module's, an extern,
    /// or the drop slot of a type that drops nothing.
    pub(super) fn call_address(&mut self, address: u64, args: Vec<Vec<u8>>) -> Step<'m, Vec<u8>> {
        match address & 0xF000_0000_0000_0000 {
            FUNCTION => self.call_function((address & 0xffff_ffff) as usize, args),
            EXTERN => self.call_extern((address & 0xffff_ffff) as usize, args),
            NO_DROP => Ok(Vec::new()),
            _ => Err(Stop::Fault(format!(
                "a call of {address:#x}, which is no function"
            ))),
        }
    }

    pub(super) fn call_function(&mut self, index: usize, args: Vec<Vec<u8>>) -> Step<'m, Vec<u8>> {
        self.step()?;
        if self.depth_limit.is_some_and(|limit| self.depth >= limit) {
            return Err(Stop::Limit(super::Limit::Depth));
        }
        let info = self.info(index)?;
        let function = &self.module.functions[index];
        let base = self.memory.allocate(info.size);
        for (at, arg) in args.iter().enumerate() {
            self.memory.write(base + info.offsets[at], arg)?;
        }
        let mut frame = Frame {
            function,
            site: info.library.then_some(self.alloc_site),
            info,
            base,
            inlined_at: None,
        };
        self.depth += 1;
        let result = self.blocks(&mut frame);
        self.depth -= 1;
        self.memory.release(base)?;
        result
    }

    fn blocks(&mut self, frame: &mut Frame<'m>) -> Step<'m, Vec<u8>> {
        let mut current = 0;
        loop {
            let block = frame
                .function
                .blocks
                .get(current as usize)
                .ok_or_else(|| Stop::Fault(format!("no block {current}")))?;
            frame.inlined_at = block.inlined_at;
            for statement in &block.statements {
                self.step()?;
                match self.statement(frame, statement) {
                    Err(Stop::Full) => {
                        let site = self.allocation_site(frame, statement.loc);
                        return Err(self.out_of_memory(site));
                    }
                    ended => ended?,
                }
            }
            self.step()?;
            match self.terminator(frame, &block.terminator)? {
                Next::Block(next) => current = next,
                Next::Return(bytes) => return Ok(bytes),
            }
        }
    }

    // ----- places and operands ------------------------------------------

    fn root_type(&self, frame: &Frame<'m>, root: &Root) -> Step<'m, IrType> {
        Ok(match root {
            Root::Local(index) => frame.function.locals[*index as usize].ty.clone(),
            Root::Global(symbol) => self
                .module
                .globals
                .iter()
                .find(|global| global.symbol == *symbol)
                .map(|global| global.ty.clone())
                .ok_or_else(|| Stop::Fault(format!("no global `{symbol}`")))?,
        })
    }

    /// A place's address and type.
    pub(super) fn address(
        &mut self,
        frame: &Frame<'m>,
        place: &'m Place,
    ) -> Step<'m, (u64, IrType)> {
        // A local's field path is at the same offset in every frame.
        let simple = matches!(place.root, Root::Local(_))
            && place.projections.iter().all(|projection| {
                matches!(projection, Projection::Field(_) | Projection::Variant(_))
            });
        let key = std::ptr::from_ref(place) as usize;
        if simple {
            if let Some((offset, ty, _)) = self.places.get(&key) {
                return Ok((frame.base + offset, ty.clone()));
            }
        }
        let (address, ty) = self.resolve(frame, place)?;
        if simple {
            let size = self.layout(&ty)?.size;
            self.places
                .insert(key, (address - frame.base, ty.clone(), size));
        }
        Ok((address, ty))
    }

    fn resolve(&mut self, frame: &Frame<'m>, place: &Place) -> Step<'m, (u64, IrType)> {
        let mut address = match &place.root {
            Root::Local(index) => frame.base + frame.info.offsets[*index as usize],
            Root::Global(symbol) => match self.globals.get(symbol.as_str()) {
                Some((address, _)) => *address,
                None => {
                    return Err(Stop::Unsupported(format!(
                        "the global `{symbol}`, which another object defines"
                    )))
                }
            },
        };
        let mut ty = self.root_type(frame, &place.root)?;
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
                    let fields = self.fields(&ty, variant.take())?;
                    let (field, offset) = fields
                        .get(*index as usize)
                        .cloned()
                        .ok_or_else(|| Stop::Fault(format!("no field {index} of `{ty:?}`")))?;
                    address = address.wrapping_add(offset);
                    ty = field;
                }
                Projection::Variant(index) => variant = Some(*index),
                Projection::Deref => match ty {
                    IrType::Ptr { target, .. } | IrType::Box(target) | IrType::ArenaBox(target) => {
                        address = self.memory.word(address)?;
                        ty = *target;
                    }
                    other => {
                        return Err(Stop::Fault(format!("a dereference of `{other:?}`")));
                    }
                },
                Projection::Index(local) => {
                    let element = match ty {
                        IrType::Array(element, _) | IrType::Slice(element) => *element,
                        IrType::Str => IrType::Int(IntKind::U8),
                        IrType::Buffer(element) | IrType::ArenaBuffer(element) => {
                            address = self.memory.word(address)?;
                            *element
                        }
                        other => return Err(Stop::Fault(format!("an index into `{other:?}`"))),
                    };
                    let size = self.layout(&element)?.size;
                    let at = frame.base + frame.info.offsets[*local as usize];
                    let index = self.memory.word(at)?;
                    address = address.wrapping_add(index.wrapping_mul(size));
                    ty = element;
                }
            }
        }
        Ok((address, ty))
    }

    pub(super) fn operand_type(
        &mut self,
        frame: &Frame<'m>,
        operand: &'m Operand,
    ) -> Step<'m, IrType> {
        Ok(match operand {
            Operand::Copy(place) | Operand::Move(place) => self.address(frame, place)?.1,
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
                Constant::Function(symbol) => IrType::Fn(Box::new(self.signature(symbol)?)),
            },
        })
    }

    fn signature(&self, symbol: &str) -> Step<'m, crate::ir::Signature> {
        if let Some(index) = self.functions.get(symbol) {
            return Ok(self.module.functions[*index].signature());
        }
        if let Some(index) = self.externs.get(symbol) {
            return Ok(self.module.externs[*index].signature.clone());
        }
        Err(Stop::Fault(format!("no function `{symbol}`")))
    }

    /// An operand's bytes.
    pub(super) fn operand(&mut self, frame: &Frame<'m>, operand: &'m Operand) -> Step<'m, Vec<u8>> {
        match operand {
            Operand::Copy(place) | Operand::Move(place) => {
                let key = std::ptr::from_ref(place) as usize;
                if let Some((offset, _, size)) = self.places.get(&key) {
                    let (address, size) = (frame.base + offset, *size);
                    return Ok(self.memory.read(address, size)?.to_vec());
                }
                let (address, ty) = self.address(frame, place)?;
                let size = self.layout(&ty)?.size;
                Ok(self.memory.read(address, size)?.to_vec())
            }
            Operand::Const(constant) => self.constant(constant),
        }
    }

    pub(super) fn constant(&mut self, constant: &'m Constant) -> Step<'m, Vec<u8>> {
        Ok(match constant {
            Constant::Unit => Vec::new(),
            Constant::Bool(value) => vec![u8::from(*value)],
            Constant::Char(value) => (*value as u32).to_le_bytes().to_vec(),
            Constant::Int(value, kind) => scalar::int_bytes(*value, *kind),
            Constant::Float(value, kind) => scalar::float_bytes(*value, *kind),
            Constant::Str(text) => {
                let address = match self.texts.get(text.as_str()) {
                    Some(address) => *address,
                    None => {
                        let address = self.memory.allocate(text.len() as u64);
                        self.memory.write(address, text.as_bytes())?;
                        self.texts.insert(text.as_str(), address);
                        address
                    }
                };
                let mut bytes = address.to_le_bytes().to_vec();
                bytes.extend((text.len() as u64).to_le_bytes());
                bytes
            }
            Constant::Bytes(bytes) => bytes.clone(),
            Constant::Function(symbol) => self.function_address(symbol)?.to_le_bytes().to_vec(),
        })
    }

    /// Writes `bytes` at a place.
    fn store(&mut self, frame: &Frame<'m>, place: &'m Place, bytes: &[u8]) -> Step<'m, ()> {
        let (address, _) = self.address(frame, place)?;
        Ok(self.memory.write(address, bytes)?)
    }

    // ----- statements ---------------------------------------------------

    fn statement(&mut self, frame: &Frame<'m>, statement: &'m Statement) -> Step<'m, ()> {
        let loc = statement.loc;
        match &statement.kind {
            StatementKind::Assign(place, rvalue) => self.assign(frame, place, rvalue, loc),
            StatementKind::Free(place) => {
                let (address, ty) = self.address(frame, place)?;
                let IrType::Box(target) = ty else {
                    return Err(Stop::Fault(format!("`free` of a `{ty:?}`")));
                };
                let pointer = self.memory.word(address)?;
                let layout = self.layout(&target)?;
                self.free(pointer, layout.size)
            }
            StatementKind::Resize {
                buffer,
                old,
                new,
                ok,
            } => {
                let (address, ty) = self.address(frame, buffer)?;
                let (element, arena) = match ty {
                    IrType::Buffer(element) => (element, None),
                    IrType::ArenaBuffer(element) => (element, Some(self.memory.word(address + 8)?)),
                    ty => return Err(Stop::Fault(format!("`resize` of a `{ty:?}`"))),
                };
                let layout = self.layout(&element)?;
                let (size, align) = (layout.size, layout.align.max(1));
                let old = word(&self.operand(frame, old)?);
                let new = word(&self.operand(frame, new)?);
                let pointer = self.memory.word(address)?;
                let moved = match arena {
                    None => self.resize(pointer, old, new, size, align)?,
                    Some(arena) => self.arena_resize(arena, pointer, old, new, size, align)?,
                };
                match (ok, moved) {
                    (Some(ok), moved) => {
                        if let Some(moved) = moved {
                            self.memory.set_word(address, moved)?;
                        }
                        self.store(frame, ok, &[u8::from(moved.is_some())])
                    }
                    (None, Some(moved)) => Ok(self.memory.set_word(address, moved)?),
                    (None, None) => Err(self.out_of_memory(self.allocation_site(frame, loc))),
                }
            }
            StatementKind::TableResize {
                row,
                columns,
                count,
                old,
                new,
                ok,
            } => {
                let (address, ty) = self.address(frame, columns)?;
                let arena = match ty {
                    IrType::Buffer(_) => None,
                    IrType::ArenaBuffer(_) => Some(self.memory.word(address + 8)?),
                    ty => return Err(Stop::Fault(format!("a table's memory of type `{ty:?}`"))),
                };
                let count = word(&self.operand(frame, count)?);
                let old = word(&self.operand(frame, old)?);
                let new = word(&self.operand(frame, new)?);
                let done = self.table_resize(address, arena, count, old, new, *row)?;
                match ok {
                    Some(ok) => self.store(frame, ok, &[u8::from(done)]),
                    None if done => Ok(()),
                    None => Err(self.out_of_memory(self.allocation_site(frame, loc))),
                }
            }
            StatementKind::MoveSlots { from, to, count } => {
                let (source, ty) = self.address(frame, from)?;
                let (target, _) = self.address(frame, to)?;
                let count = word(&self.operand(frame, count)?);
                let size = self.layout(&ty)?.size;
                Ok(self.memory.copy(target, source, count.wrapping_mul(size))?)
            }
            StatementKind::AtomicStore(place, value) => {
                let value = self.operand(frame, value)?;
                self.store(frame, place, &value)
            }
            StatementKind::Drop(place) => {
                let (address, ty) = self.address(frame, place)?;
                if self.needs_drop(&ty) {
                    // A destructor a drop in the program runs names its
                    // own place (03 §09.05).
                    if frame.site.is_none() {
                        self.alloc_site = Site::Null;
                    }
                    self.drop_value(&ty, address)?;
                }
                Ok(())
            }
        }
    }

    fn assign(
        &mut self,
        frame: &Frame<'m>,
        place: &'m Place,
        rvalue: &'m Rvalue,
        loc: Option<Loc>,
    ) -> Step<'m, ()> {
        match rvalue {
            Rvalue::Aggregate(AggregateKind::Box, operands) => {
                let (operand, arena) = match operands.as_slice() {
                    [operand] => (operand, None),
                    [operand, arena] => (operand, Some(arena)),
                    _ => return Err(Stop::Fault("a box holds one value".to_owned())),
                };
                let ty = self.operand_type(frame, operand)?;
                let layout = self.layout(&ty)?;
                let site = self.allocation_site(frame, loc);
                let pointer = match arena {
                    None => self.alloc(layout.size, layout.align, site)?,
                    Some(arena) => {
                        let arena = word(&self.operand(frame, arena)?);
                        match self.arena_alloc(arena, layout.size, layout.align)? {
                            Some(pointer) => pointer,
                            None => return Err(self.out_of_memory(site)),
                        }
                    }
                };
                let value = self.operand(frame, operand)?;
                self.memory.write(pointer, &value)?;
                self.store(frame, place, &pointer.to_le_bytes())
            }
            Rvalue::Aggregate(kind, operands) => {
                let (address, ty) = self.address(frame, place)?;
                let variant = match kind {
                    AggregateKind::Tuple | AggregateKind::Record(_) => None,
                    AggregateKind::Variant(_, variant) => Some(*variant),
                    AggregateKind::Array(element) => {
                        let size = self.layout(element)?.size;
                        for (at, operand) in operands.iter().enumerate() {
                            let value = self.operand(frame, operand)?;
                            self.memory.write(address + at as u64 * size, &value)?;
                        }
                        return Ok(());
                    }
                    AggregateKind::Box => unreachable!("matched above"),
                };
                let fields = self.fields(&ty, variant)?;
                for (operand, (_, offset)) in operands.iter().zip(fields.iter()) {
                    let value = self.operand(frame, operand)?;
                    self.memory.write(address + offset, &value)?;
                }
                if let Some(variant) = variant {
                    self.set_variant(address, &ty, variant)?;
                }
                Ok(())
            }
            Rvalue::Repeat(operand, count) => {
                let (address, ty) = self.address(frame, place)?;
                let IrType::Array(element, _) = ty else {
                    return Err(Stop::Fault(format!("a repeat into `{ty:?}`")));
                };
                let size = self.layout(&element)?.size;
                if !self.memory.has_room(count.saturating_mul(size)) {
                    return Err(Stop::Full);
                }
                for at in 0..*count {
                    let value = self.operand(frame, operand)?;
                    self.memory.write(address + at * size, &value)?;
                }
                Ok(())
            }
            Rvalue::Checked(op, left, right) => {
                let IrType::Int(kind) = self.operand_type(frame, left)? else {
                    return Err(Stop::Fault("a checked operation on no integer".to_owned()));
                };
                let a = self.operand(frame, left)?;
                let b = self.operand(frame, right)?;
                let (value, overflowed) = scalar::checked(*op, kind, &a, &b);
                let (address, ty) = self.address(frame, place)?;
                let fields = self.fields(&ty, None)?;
                self.memory.write(address + fields[0].1, &value)?;
                self.memory
                    .write(address + fields[1].1, &[u8::from(overflowed)])?;
                Ok(())
            }
            Rvalue::CompareExchange {
                place: atomic,
                expected,
                new,
            } => {
                let (target, ty) = self.address(frame, atomic)?;
                let size = self.layout(&ty)?.size;
                let expected = self.operand(frame, expected)?;
                let new = self.operand(frame, new)?;
                let old = self.memory.read(target, size)?.to_vec();
                let same = old == expected;
                if same {
                    self.memory.write(target, &new)?;
                }
                let (address, result) = self.address(frame, place)?;
                let fields = self.fields(&result, None)?;
                self.memory.write(address + fields[0].1, &old)?;
                self.memory
                    .write(address + fields[1].1, &[u8::from(same)])?;
                Ok(())
            }
            Rvalue::Discriminant(union) => {
                let (from, ty) = self.address(frame, union)?;
                let index = self.discriminant(from, &ty)?;
                self.store(frame, place, &index.to_le_bytes())
            }
            // A borrow of a `dyn` value, text or a slice is the fat pointer
            // that reaches it.
            Rvalue::Ref { place: target, .. }
                if target.projections.last() == Some(&Projection::Deref)
                    && matches!(
                        self.address(frame, target)?.1,
                        IrType::Dyn(_) | IrType::Str | IrType::Slice(_)
                    ) =>
            {
                let mut holder = target.clone();
                holder.projections.pop();
                let (from, _) = self.resolve(frame, &holder)?;
                let fat = self.memory.read(from, 16)?.to_vec();
                self.store(frame, place, &fat)
            }
            Rvalue::Ref { place: target, .. } => {
                let (pointer, _) = self.address(frame, target)?;
                self.store(frame, place, &pointer.to_le_bytes())
            }
            rvalue => {
                let value = self.rvalue(frame, rvalue)?;
                self.store(frame, place, &value)
            }
        }
    }

    /// A register rvalue's bytes.
    fn rvalue(&mut self, frame: &Frame<'m>, rvalue: &'m Rvalue) -> Step<'m, Vec<u8>> {
        Ok(match rvalue {
            Rvalue::Use(operand) => self.operand(frame, operand)?,
            Rvalue::AtomicLoad(atomic) => {
                let (address, ty) = self.address(frame, atomic)?;
                let size = self.layout(&ty)?.size;
                self.memory.read(address, size)?.to_vec()
            }
            Rvalue::AtomicRmw(op, atomic, value) => {
                let (address, ty) = self.address(frame, atomic)?;
                let size = self.layout(&ty)?.size;
                let old = self.memory.read(address, size)?.to_vec();
                let value = self.operand(frame, value)?;
                let new = match op {
                    AtomicOp::Xchg => value,
                    AtomicOp::Add => binary(BinOp::Add, &ty, &old, &value)?,
                    AtomicOp::Sub => binary(BinOp::Sub, &ty, &old, &value)?,
                    AtomicOp::And => binary(BinOp::And, &ty, &old, &value)?,
                    AtomicOp::Or => binary(BinOp::Or, &ty, &old, &value)?,
                };
                self.memory.write(address, &new)?;
                old
            }
            Rvalue::Binary(op, left, right) => {
                let ty = self.operand_type(frame, left)?;
                let a = self.operand(frame, left)?;
                let b = self.operand(frame, right)?;
                binary(*op, &ty, &a, &b)?
            }
            Rvalue::Unary(op, operand) => {
                let ty = self.operand_type(frame, operand)?;
                let a = self.operand(frame, operand)?;
                scalar::unary(*op, &ty, &a)
                    .ok_or_else(|| Stop::Fault(format!("`{op:?}` of a `{ty:?}`")))?
            }
            Rvalue::Compare(op, left, right) => {
                let ty = self.operand_type(frame, left)?;
                let a = self.operand(frame, left)?;
                let b = self.operand(frame, right)?;
                let result = if matches!(&ty, IrType::Ptr { target, .. } if **target == IrType::Str)
                {
                    let same = self.text(&a)? == self.text(&b)?;
                    match op {
                        crate::ir::CmpOp::Ne => !same,
                        _ => same,
                    }
                } else {
                    scalar::compare(*op, &ty, &a, &b)
                };
                vec![u8::from(result)]
            }
            Rvalue::Cast(kind, operand, target) => {
                let source = self.operand_type(frame, operand)?;
                let value = self.operand(frame, operand)?;
                self.cast(*kind, &source, target, value)?
            }
            Rvalue::MakeDyn { pointer, vtable } => {
                let mut bytes = self.operand(frame, pointer)?;
                bytes.truncate(8);
                let table = *self
                    .vtables
                    .get(*vtable as usize)
                    .ok_or_else(|| Stop::Fault(format!("no vtable {vtable}")))?;
                bytes.extend(table.to_le_bytes());
                bytes
            }
            Rvalue::Length(operand) => {
                let fat = self.operand(frame, operand)?;
                fat.get(8..16)
                    .ok_or_else(|| Stop::Fault("the length of a thin pointer".to_owned()))?
                    .to_vec()
            }
            // No slots: the address is the alignment, never dereferenced.
            Rvalue::EmptyBuffer(element, arena) => {
                let align = self.layout(element)?.align.max(1);
                let mut bytes = align.to_le_bytes().to_vec();
                if let Some(arena) = arena {
                    bytes.extend(word(&self.operand(frame, arena)?).to_le_bytes());
                }
                bytes
            }
            Rvalue::Reserve(ty, arena) => {
                let layout = self.layout(ty)?;
                let done = match arena {
                    None => self.reserve(layout.size, layout.align)?,
                    Some(_) => !self.over_budget(),
                };
                vec![u8::from(done)]
            }
            Rvalue::MakeSlice { start, length, .. } => {
                let (data, _) = self.address(frame, start)?;
                let length = word(&self.operand(frame, length)?);
                let mut bytes = data.to_le_bytes().to_vec();
                bytes.extend(length.to_le_bytes());
                bytes
            }
            Rvalue::Column {
                row,
                column,
                columns,
                capacity,
            } => {
                let memory = word(&self.operand(frame, columns)?);
                let capacity = word(&self.operand(frame, capacity)?);
                let offset = self.column_offset(*row, *column, capacity)?;
                memory.wrapping_add(offset).to_le_bytes().to_vec()
            }
            other => return Err(Stop::Fault(format!("the rvalue `{other:?}` in a register"))),
        })
    }

    fn cast(
        &mut self,
        kind: CastKind,
        source: &IrType,
        target: &IrType,
        value: Vec<u8>,
    ) -> Step<'m, Vec<u8>> {
        let fault = || {
            Stop::Fault(format!(
                "the cast `{kind:?}` of `{source:?}` to `{target:?}`"
            ))
        };
        Ok(match (kind, source, target) {
            (CastKind::IntToInt, _, _) => {
                scalar::int_cast(source, target, &value).ok_or_else(fault)?
            }
            (CastKind::IntToFloat, IrType::Int(from), IrType::Float(to)) => {
                scalar::int_to_float(*from, *to, &value)
            }
            (CastKind::FloatToInt, IrType::Float(from), IrType::Int(to)) => {
                scalar::float_to_int(*from, *to, &value)
            }
            (CastKind::FloatToFloat, IrType::Float(from), IrType::Float(to)) => {
                scalar::float_bytes(scalar::float(&value, *from), *to)
            }
            (CastKind::Address | CastKind::Bits, _, _) => {
                let size = self.layout(target)?.size as usize;
                let mut bytes = value;
                bytes.resize(size, 0);
                bytes
            }
            _ => return Err(fault()),
        })
    }

    /// The bytes a `&str`'s fat pointer reaches.
    pub(super) fn text(&mut self, fat: &[u8]) -> Step<'m, Vec<u8>> {
        let (data, length) = (word(fat), word(&fat[8..]));
        Ok(self.memory.read(data, length)?.to_vec())
    }

    // ----- terminators --------------------------------------------------

    fn terminator(&mut self, frame: &Frame<'m>, terminator: &'m Terminator) -> Step<'m, Next> {
        let loc = terminator.loc;
        Ok(match &terminator.kind {
            TerminatorKind::Goto(target) => Next::Block(*target),
            TerminatorKind::Branch {
                condition,
                then,
                otherwise,
            } => {
                let value = self.operand(frame, condition)?;
                Next::Block(if value.first().is_some_and(|byte| byte & 1 == 1) {
                    *then
                } else {
                    *otherwise
                })
            }
            TerminatorKind::Switch {
                value,
                cases,
                default,
            } => {
                let ty = self.operand_type(frame, value)?;
                let bytes = self.operand(frame, value)?;
                let value = match &ty {
                    IrType::Int(kind) => scalar::int(&bytes, *kind),
                    other => match scalar::int_like(other) {
                        Some((bits, _)) => scalar::unsigned(&bytes, bits.max(8)) as i128,
                        None => return Err(Stop::Fault(format!("a switch on a `{ty:?}`"))),
                    },
                };
                let value = match &ty {
                    IrType::Bool => value & 1,
                    _ => value,
                };
                Next::Block(
                    cases
                        .iter()
                        .find(|(case, _)| *case == value)
                        .map_or(*default, |(_, target)| *target),
                )
            }
            TerminatorKind::Call {
                callee,
                args,
                destination,
                next,
            } => {
                self.call(frame, callee, args, destination.as_ref(), loc)?;
                match next {
                    Some(next) => Next::Block(*next),
                    None => {
                        return Err(Stop::Fault(
                            "a call of a function that never returns returned".to_owned(),
                        ))
                    }
                }
            }
            TerminatorKind::Return(operand) => Next::Return(self.operand(frame, operand)?),
            TerminatorKind::Abort(abort) => {
                // In a prelude function, the call in the program that ran
                // it (03 §09.05).
                let site = self.allocation_site(frame, loc);
                let number = |this: &mut Self, operand: &'m Operand| -> Step<'m, u64> {
                    Ok(word(&this.operand(frame, operand)?))
                };
                let (kind, message, index, length) = match abort {
                    AbortKind::Overflow => (crate::runtime::ABORT_OVERFLOW, Vec::new(), 0, 0),
                    AbortKind::DivideByZero => {
                        (crate::runtime::ABORT_DIVIDE_BY_ZERO, Vec::new(), 0, 0)
                    }
                    AbortKind::Bounds { index, length } => (
                        crate::runtime::ABORT_BOUNDS,
                        Vec::new(),
                        number(self, index)?,
                        number(self, length)?,
                    ),
                    AbortKind::Panic(message) => {
                        let fat = self.operand(frame, message)?;
                        (crate::runtime::ABORT_PANIC, self.text(&fat)?, 0, 0)
                    }
                    AbortKind::Boundary(offset) => (
                        crate::runtime::ABORT_BOUNDARY,
                        Vec::new(),
                        number(self, offset)?,
                        0,
                    ),
                    AbortKind::Unreachable => (crate::runtime::ABORT_UNREACHABLE, Vec::new(), 0, 0),
                    AbortKind::Assert(sides) => {
                        if let Some((left, right)) = sides {
                            self.assert_side(frame, crate::runtime::ENTRY_ASSERT_LEFT, left)?;
                            self.assert_side(frame, crate::runtime::ENTRY_ASSERT_RIGHT, right)?;
                        }
                        (crate::runtime::ABORT_ASSERT, Vec::new(), 0, 0)
                    }
                };
                return Err(Stop::Abort {
                    kind,
                    site,
                    message,
                    index,
                    length,
                });
            }
        })
    }

    /// Writes a false `assert`'s side as an entry of `kind` (05 §13.08).
    fn assert_side(&mut self, frame: &Frame<'m>, kind: u8, side: &'m Operand) -> Step<'m, ()> {
        let ty = self.operand_type(frame, side)?;
        let value = self.operand(frame, side)?;
        let slot = self.memory.allocate(value.len() as u64);
        self.memory.write(slot, &value)?;
        self.begin(kind);
        self.show(&ty, slot)?;
        self.end();
        Ok(self.memory.release(slot)?)
    }

    fn call(
        &mut self,
        frame: &Frame<'m>,
        callee: &'m Callee,
        args: &'m [Operand],
        destination: Option<&'m Place>,
        loc: Option<Loc>,
    ) -> Step<'m, ()> {
        let mut receiver = None;
        let (target, never) = match callee {
            Callee::Direct(symbol) => {
                let target = self.function_address(symbol)?;
                // A prelude function reads the place of this call on entry.
                if let Some(index) = self.functions.get(symbol.as_str()).copied() {
                    if self.info(index)?.library {
                        self.alloc_site = self.allocation_site(frame, loc);
                    }
                }
                (target, self.signature(symbol)?.result == IrType::Never)
            }
            // A function pointer; it may be `panic`, whose abort names
            // this call's place.
            Callee::Indirect(operand) => {
                let IrType::Fn(signature) = self.operand_type(frame, operand)? else {
                    return Err(Stop::Fault("an indirect call of no function".to_owned()));
                };
                if self.panic_value {
                    self.call_site = self.location(frame, loc);
                }
                let address = word(&self.operand(frame, operand)?);
                (address, signature.result == IrType::Never)
            }
            // The slot's function, from the vtable next to the address.
            Callee::Dynamic(slot) => {
                let first = args
                    .first()
                    .ok_or_else(|| Stop::Fault("a dynamic call without a receiver".to_owned()))?;
                let fat = self.operand(frame, first)?;
                let (address, table) = (word(&fat), word(&fat[8..]));
                receiver = Some(address);
                let function = self.memory.word(table + u64::from(*slot) * 8)?;
                (function, false)
            }
        };
        let mut values = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            match (receiver, index) {
                (Some(address), 0) => values.push(address.to_le_bytes().to_vec()),
                _ => values.push(self.operand(frame, arg)?),
            }
        }
        let result = self.call_address(target, values)?;
        if never {
            return Err(Stop::Fault(
                "a call of a function that never returns returned".to_owned(),
            ));
        }
        if let Some(place) = destination {
            self.store(frame, place, &result)?;
        }
        Ok(())
    }

    /// The place a failed allocation or an abort names, as the native
    /// backend's `allocation_site` gives it (04 §11.02).
    pub(super) fn allocation_site(&self, frame: &Frame<'m>, loc: Option<Loc>) -> Site<'m> {
        let in_program = loc.is_some_and(|loc| {
            self.module.files.get(loc.file as usize).map(String::as_str)
                != Some(crate::project::PRELUDE_CODE_PATH)
        });
        match frame.site {
            Some(Site::Null) if !in_program => self.location(frame, loc),
            Some(site) if !in_program => site,
            None if loc.is_some() && !in_program && frame.inlined_at.is_some() => {
                self.location(frame, frame.inlined_at)
            }
            _ => self.location(frame, loc),
        }
    }

    fn location(&self, frame: &Frame<'m>, loc: Option<Loc>) -> Site<'m> {
        Site::At(loc, frame.function.symbol.as_str())
    }

    pub(super) fn out_of_memory(&self, site: Site<'m>) -> Stop<'m> {
        Stop::Abort {
            kind: crate::runtime::ABORT_OUT_OF_MEMORY,
            site,
            message: Vec::new(),
            index: 0,
            length: 0,
        }
    }

    /// Column `column`'s offset in a table of `row` holding `capacity`
    /// rows: each column starts where the one before ends, rounded up to
    /// its alignment.
    pub(super) fn column_offset(&mut self, row: u32, column: u32, capacity: u64) -> Step<'m, u64> {
        let columns = self.columns(row)?;
        let mut offset: u64 = 0;
        for (at, (_, size, align)) in columns.iter().enumerate() {
            offset = offset.wrapping_add(align - 1) & !(align - 1);
            if at == column as usize {
                return Ok(offset);
            }
            offset = offset.wrapping_add(capacity.wrapping_mul(*size));
        }
        Err(Stop::Fault(format!(
            "a table's row type has no column {column}"
        )))
    }

    /// Each column of a table of `row`: its type, size and alignment.
    pub(super) fn columns(&mut self, row: u32) -> Step<'m, Vec<(IrType, u64, u64)>> {
        let Some(columns) = self.module.table_columns(row) else {
            return Err(Stop::Fault(format!(
                "a table whose row %#{row} isn't a record"
            )));
        };
        columns
            .into_iter()
            .map(|column| {
                let layout = self.layout(&column.ty)?;
                Ok((column.ty, layout.size, layout.align.max(1)))
            })
            .collect()
    }
}

fn binary<'m>(op: BinOp, ty: &IrType, a: &[u8], b: &[u8]) -> Step<'m, Vec<u8>> {
    scalar::binary(op, ty, a, b).ok_or_else(|| match ty {
        IrType::Int(_) => Stop::Fault("a division by zero lowering didn't check".to_owned()),
        _ => Stop::Fault(format!("`{op:?}` of a `{ty:?}`")),
    })
}
