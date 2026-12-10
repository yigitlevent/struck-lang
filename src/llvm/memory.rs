//! Calls into the runtime's allocator: boxes and the buffers of collections
//! and tables.

use super::FnEmitter;
use crate::ir::{IrType, Loc, Operand, Place};

impl FnEmitter<'_, '_> {
    /// `place = box(value)`: memory from the runtime, which reports running
    /// out at `loc`, with the value moved in.
    pub(super) fn box_new(
        &mut self,
        place: &Place,
        operands: &[Operand],
        loc: Option<Loc>,
    ) -> Result<(), String> {
        let (operand, arena) = match operands {
            [operand] => (operand, None),
            [operand, arena] => (operand, Some(arena)),
            _ => return Err("a box holds one value".to_owned()),
        };
        let ty = self.operand_type(operand)?;
        let layout = self.emitter.layout(&ty)?;
        let at = self.allocation_site(loc);
        let pointer = match arena {
            None => self.value(format!(
                "call ptr @struck_alloc(i64 {}, i64 {}, ptr {at})",
                layout.size, layout.align
            )),
            Some(arena) => {
                let (arena, _) = self.operand(arena)?;
                self.value(format!(
                    "call ptr @struck_arena_alloc(ptr {arena}, i64 {}, i64 {}, ptr {at})",
                    layout.size, layout.align
                ))
            }
        };
        self.write(operand, &pointer, &ty)?;
        let (address, _) = self.address(place)?;
        self.line(format!("store ptr {pointer}, ptr {address}"));
        Ok(())
    }

    /// `resize buffer, old, new`: the runtime moves the slots to memory for
    /// `new`, and reports running out at `loc`.
    /// With `ok`, it reports running out there instead (`try_resize`).
    pub(super) fn resize(
        &mut self,
        buffer: &Place,
        old: &Operand,
        new: &Operand,
        ok: Option<&Place>,
        loc: Option<Loc>,
    ) -> Result<(), String> {
        let (address, ty) = self.address(buffer)?;
        let (element, arena) = match ty {
            IrType::Buffer(element) => (element, None),
            // An arena buffer's arena follows its address.
            IrType::ArenaBuffer(element) => {
                let at = self.body.offset(&address, 8);
                (element, Some(self.value(format!("load ptr, ptr {at}"))))
            }
            ty => return Err(format!("`resize` of a `{ty:?}`")),
        };
        let layout = self.emitter.layout(&element)?;
        let (size, align) = (layout.size, layout.align.max(1));
        let (old, _) = self.operand(old)?;
        let (new, _) = self.operand(new)?;
        if let Some(ok) = ok {
            let done = match &arena {
                None => self.value(format!(
                    "call i8 @struck_try_resize(ptr {address}, i64 {old}, i64 {new}, i64 {size}, i64 {align})"
                )),
                Some(arena) => self.value(format!(
                    "call i8 @struck_arena_try_resize(ptr {arena}, ptr {address}, i64 {old}, i64 {new}, i64 {size}, i64 {align})"
                )),
            };
            let flag = self.value(format!("trunc i8 {done} to i1"));
            let (target, _) = self.address(ok)?;
            self.line(format!("store i1 {flag}, ptr {target}"));
            return Ok(());
        }
        let at = self.allocation_site(loc);
        let pointer = self.value(format!("load ptr, ptr {address}"));
        let moved = match &arena {
            None => self.value(format!(
                "call ptr @struck_resize(ptr {pointer}, i64 {old}, i64 {new}, i64 {size}, i64 {align}, ptr {at})"
            )),
            Some(arena) => self.value(format!(
                "call ptr @struck_arena_resize(ptr {arena}, ptr {pointer}, i64 {old}, i64 {new}, i64 {size}, i64 {align}, ptr {at})"
            )),
        };
        self.line(format!("store ptr {moved}, ptr {address}"));
        Ok(())
    }

    /// A table's memory from `old` rows of capacity to `new`, keeping the
    /// first `count` rows of each column: the runtime lays it out again.
    pub(super) fn table_resize(
        &mut self,
        row: u32,
        columns: &Place,
        [count, old, new]: [&Operand; 3],
        ok: Option<&Place>,
        loc: Option<Loc>,
    ) -> Result<(), String> {
        let (address, ty) = self.address(columns)?;
        let arena = match ty {
            IrType::Buffer(_) => "null".to_owned(),
            IrType::ArenaBuffer(_) => {
                let at = self.body.offset(&address, 8);
                self.value(format!("load ptr, ptr {at}"))
            }
            ty => return Err(format!("a table's memory of type `{ty:?}`")),
        };
        let (layout, n) = self.emitter.table_layout(row)?;
        let (count, _) = self.operand(count)?;
        let (old, _) = self.operand(old)?;
        let (new, _) = self.operand(new)?;
        let common = format!(
            "ptr {address}, ptr {arena}, i64 {count}, i64 {old}, i64 {new}, ptr {layout}, i64 {n}"
        );
        match ok {
            Some(ok) => {
                let done = self.value(format!("call i8 @struck_table_try_resize({common})"));
                let flag = self.value(format!("trunc i8 {done} to i1"));
                let (target, _) = self.address(ok)?;
                self.line(format!("store i1 {flag}, ptr {target}"));
            }
            None => {
                let at = self.allocation_site(loc);
                self.line(format!(
                    "call void @struck_table_resize({common}, ptr {at})"
                ));
            }
        }
        Ok(())
    }

    /// Frees a box's memory at `pointer`, holding a `target`.
    pub(super) fn free(&mut self, pointer: &str, target: &IrType) -> Result<(), String> {
        let layout = self.emitter.layout(target)?;
        self.line(format!(
            "call void @struck_free(ptr {pointer}, i64 {}, i64 {})",
            layout.size, layout.align
        ));
        Ok(())
    }
}
