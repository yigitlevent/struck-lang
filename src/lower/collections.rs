//! Collections in lowering: `v[i]` with its
//! bounds check, `&v[a..b]` views, `&Vec`/`&Array`/`&String` passed as
//! `&Slice`/`&str`, and `for` loops over a collection's elements, each in
//! the interpreter's order (02 §07.03–§07.04).

use super::{FnLowerer, Lowered, Value};
use crate::ast::{Block, Expression, ExpressionKind, NodeId};
use crate::ir::{
    AbortKind, BinOp, CmpOp, Collection, Constant, IntKind, IrType, Operand, Place, Projection,
    Rvalue, SliceKind, TerminatorKind,
};
use crate::project::IndexCheck;
use crate::source::Span;

/// The most elements `Array.filled` and `Vec.from` of an array lower one
/// by one; a longer array is a loop over its indices (04 §11.02.15).
const UNROLLED_LENGTH: u64 = 16;

/// Where a collection's elements are, and how many there are.
struct Extent {
    /// The place an element index (`[_i]`) follows.
    items: Place,
    length: Operand,
    element: IrType,
    /// Its elements are UTF-8 bytes (`String`, `str`).
    text: bool,
}

const USIZE: IrType = IrType::Int(IntKind::Usize);

impl<'a> FnLowerer<'_, 'a> {
    /// The collection a named type is (`Vec`, `String`), if any.
    pub(super) fn collection_kind(&self, ty: &IrType) -> Option<Collection> {
        match ty {
            IrType::Named(index) => self
                .cx
                .module
                .types
                .get(*index as usize)
                .and_then(|def| def.collection),
            _ => None,
        }
    }

    /// The elements of the collection at `place` (references and boxes
    /// already followed), read now.
    fn extent(&mut self, place: Place, ty: &IrType, span: Span) -> Lowered<Extent> {
        let loc = self.loc(span);
        let field = |index| {
            let mut field = place.clone();
            field.projections.push(Projection::Field(index));
            field
        };
        Ok(match ty {
            IrType::Named(_) => {
                let Some(kind) = self.collection_kind(ty) else {
                    return Err(self.error(span, "an index into a value that isn't a collection"));
                };
                let element = match self.cx.field_at(ty, None, 0) {
                    Some(IrType::Buffer(element) | IrType::ArenaBuffer(element)) => *element,
                    _ => return Err(self.error(span, "a collection with no buffer")),
                };
                Extent {
                    items: field(0),
                    length: Operand::Copy(field(1)),
                    element,
                    text: kind == Collection::Text,
                }
            }
            IrType::Array(element, count) => Extent {
                items: place.clone(),
                length: Operand::Const(Constant::Int(*count as i128, IntKind::Usize)),
                element: (**element).clone(),
                text: false,
            },
            IrType::Slice(element) => {
                let mut pointer = place.clone();
                pointer.projections.pop();
                let length = self.temp(USIZE, Rvalue::Length(Operand::Copy(pointer)), loc);
                Extent {
                    items: place.clone(),
                    length,
                    element: (**element).clone(),
                    text: false,
                }
            }
            // `deref_all` stops at a `&str`: its place is the pointer.
            IrType::Ptr { target, .. } if **target == IrType::Str => {
                let length = self.temp(USIZE, Rvalue::Length(Operand::Copy(place.clone())), loc);
                let mut items = place.clone();
                items.projections.push(Projection::Deref);
                Extent {
                    items,
                    length,
                    element: IrType::Int(IntKind::U8),
                    text: true,
                }
            }
            _ => return Err(self.error(span, "an index into a value that isn't a collection")),
        })
    }

    /// `value` into a fresh `usize` local.
    pub(super) fn usize_local(&mut self, value: Operand, span: Span) -> u32 {
        let loc = self.loc(span);
        let local = self.local(USIZE, None);
        self.assign(Place::local(local), Rvalue::Use(value), loc);
        local
    }

    /// Aborts as out of bounds when `index >= length` (`strict`) or
    /// `index > length`.
    pub(super) fn check_bounds(&mut self, index: u32, length: Operand, strict: bool, span: Span) {
        let loc = self.loc(span);
        let op = if strict { CmpOp::Ge } else { CmpOp::Gt };
        let outside = self.temp(
            IrType::Bool,
            Rvalue::Compare(op, Operand::Copy(Place::local(index)), length.clone()),
            loc,
        );
        self.abort_if(
            outside,
            AbortKind::Bounds {
                index: Operand::Copy(Place::local(index)),
                length,
            },
            loc,
        );
    }

    /// `value[index]` as a place, after its bounds check; `temporary`
    /// lets `value` be a temporary rather than a place. The index runs
    /// before the length is read (02 §07.04).
    pub(super) fn index_place(
        &mut self,
        site: &'a Expression,
        value: &'a Expression,
        index: &'a Expression,
        temporary: bool,
    ) -> Lowered<Option<(Place, IrType)>> {
        if matches!(index.kind, ExpressionKind::Range { .. }) {
            return Ok(None);
        }
        let span = site.span;
        let loc = self.loc(span);
        let base = if temporary {
            self.place_or_temporary(value, loc)?
        } else {
            self.place(value)?
        };
        let Some((base, ty)) = base else {
            return Ok(None);
        };
        let (base, ty) = self.deref_all(base, ty);
        let write = std::mem::replace(&mut self.writing, false);
        // An index that never finishes (`v[panic("x")]`) ends the block.
        let at = self.expression(index);
        self.writing = write;
        let Some(at) = at? else {
            return Ok(None);
        };
        if matches!(ty, IrType::Named(_)) && self.collection_kind(&ty).is_none() {
            return self.user_index(site, value, (base, ty), at, write);
        }
        let at = self.usize_local(at, span);
        let extent = self.extent(base, &ty, span)?;
        if extent.text {
            return Err(self.error(span, "an index into text by a single byte"));
        }
        self.check_bounds(at, extent.length, true, index.span);
        let mut items = extent.items;
        items.projections.push(Projection::Index(at));
        Ok(Some((items, extent.element)))
    }

    /// `g[i]` on a user type: `*g.index(i)`, or `*g.indexMut(i)` for a
    /// place written (01 §05.04), as the interpreter calls it.
    fn user_index(
        &mut self,
        site: &'a Expression,
        value: &'a Expression,
        (base, ty): (Place, IrType),
        at: Operand,
        write: bool,
    ) -> Lowered<Option<(Place, IrType)>> {
        let loc = self.loc(site.span);
        let element = self.type_of(site)?;
        let this = self.temp(
            IrType::ptr(write, ty),
            Rvalue::Ref {
                mutable: write,
                place: base,
            },
            loc,
        );
        let name = if write { "indexMut" } else { "index" };
        let view = IrType::ptr(write, element.clone());
        let Some(result) = self.operator_method((site, value), name, vec![this, at], view, loc)?
        else {
            return Ok(None);
        };
        let (Operand::Copy(mut place) | Operand::Move(mut place)) = result else {
            return Err(self.error(site.span, "an `Index` impl that returned no view"));
        };
        place.projections.push(Projection::Deref);
        Ok(Some((place, element)))
    }

    /// `value[index]` read by value.
    pub(super) fn index_value(
        &mut self,
        expression: &'a Expression,
        value: &'a Expression,
        index: &'a Expression,
    ) -> Lowered<Value> {
        if matches!(index.kind, ExpressionKind::Range { .. }) {
            return Err(self.unsupported(expression.span, "a range index that isn't borrowed"));
        }
        // A whole flattened element, `t.f[i]`, gathered from its columns
        // (02 §07.02).
        if let Some((place, ty)) = self.flattened_read(expression)? {
            let loc = self.loc(expression.span);
            return Ok(Some(self.read(place, ty, loc)));
        }
        // A base or index that never finishes ended the block.
        let Some((place, ty)) = self.index_place(expression, value, index, true)? else {
            return Ok(None);
        };
        let loc = self.loc(expression.span);
        if !self.cx.is_copy(&ty) {
            return Err(self.error(expression.span, "an element moved out of a collection"));
        }
        Ok(Some(self.read(place, ty, loc)))
    }

    /// Aborts when byte `offset` (at most the length) of the text at
    /// `items` is inside a character: a UTF-8 continuation byte.
    fn check_boundary(&mut self, items: &Place, offset: u32, length: &Operand, span: Span) {
        let loc = self.loc(span);
        let inside = self.temp(
            IrType::Bool,
            Rvalue::Compare(
                CmpOp::Lt,
                Operand::Copy(Place::local(offset)),
                length.clone(),
            ),
            loc,
        );
        let check = self.new_block();
        let next = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition: inside,
                then: check,
                otherwise: next,
            },
            loc,
        );
        self.switch_to(check);
        let mut byte = items.clone();
        byte.projections.push(Projection::Index(offset));
        let u8 = IrType::Int(IntKind::U8);
        let high = self.temp(
            u8.clone(),
            Rvalue::Binary(
                BinOp::And,
                Operand::Copy(byte),
                Operand::Const(Constant::Int(0xC0, IntKind::U8)),
            ),
            loc,
        );
        let continuation = self.temp(
            IrType::Bool,
            Rvalue::Compare(
                CmpOp::Eq,
                high,
                Operand::Const(Constant::Int(0x80, IntKind::U8)),
            ),
            loc,
        );
        self.abort_if(
            continuation,
            AbortKind::Boundary(Operand::Copy(Place::local(offset))),
            loc,
        );
        self.goto(next, loc);
        self.switch_to(next);
    }

    /// The `String` that `expression` gives, as a `&str` of its text,
    /// borrowed where it is (02 §07.06.05); `None` when lowering stopped.
    pub(super) fn string_as_str(&mut self, expression: &'a Expression) -> Lowered<Option<Operand>> {
        let loc = self.loc(expression.span);
        let Some((place, ty)) = self.place_or_temporary(expression, loc)? else {
            return Ok(None);
        };
        let (place, ty) = self.deref_all(place, ty);
        let extent = self.extent(place, &ty, expression.span)?;
        let zero = self.usize_local(
            Operand::Const(Constant::Int(0, IntKind::Usize)),
            expression.span,
        );
        let length = extent.length.clone();
        Ok(Some(self.view(
            &extent,
            zero,
            length,
            false,
            expression.span,
        )))
    }

    /// A view of `length` elements of `items` from `start`.
    fn view(
        &mut self,
        extent: &Extent,
        start: u32,
        length: Operand,
        mutable: bool,
        span: Span,
    ) -> Operand {
        let loc = self.loc(span);
        let mut items = extent.items.clone();
        items.projections.push(Projection::Index(start));
        let (kind, ty) = if extent.text {
            (SliceKind::Text, IrType::ptr(false, IrType::Str))
        } else if mutable {
            (
                SliceKind::Mutable,
                IrType::ptr(true, IrType::Slice(Box::new(extent.element.clone()))),
            )
        } else {
            (
                SliceKind::Shared,
                IrType::ptr(false, IrType::Slice(Box::new(extent.element.clone()))),
            )
        };
        self.temp(
            ty,
            Rvalue::MakeSlice {
                kind,
                start: items,
                length,
            },
            loc,
        )
    }

    /// `&value[low..high]` or `&mut value[low..high]`: the bounds checks
    /// the interpreter makes, in its order (`high` against the length,
    /// then `low` against `high`, then text's character boundaries), then
    /// the view. `None` when `operand` isn't a range index.
    pub(super) fn range_view(
        &mut self,
        operand: &'a Expression,
        mutable: bool,
        keep: bool,
    ) -> Lowered<Option<Value>> {
        let ExpressionKind::Index { value, index } = &operand.kind else {
            return Ok(None);
        };
        let ExpressionKind::Range { start, end } = &index.kind else {
            return Ok(None);
        };
        let span = operand.span;
        let loc = self.loc(span);
        let Some((base, ty)) = self.place_or_temporary(value, loc)? else {
            return Ok(Some(None));
        };
        if let (true, crate::ir::Root::Local(local)) = (keep, &base.root) {
            if let Some(entry) = self.stack.iter_mut().rev().find(|(l, _)| l == local) {
                entry.1 = true;
            }
        }
        let (base, ty) = self.deref_all(base, ty);
        let Some(low) = self.expression(start)? else {
            return Ok(Some(None));
        };
        let low = self.usize_local(low, span);
        let Some(high) = self.expression(end)? else {
            return Ok(Some(None));
        };
        let high = self.usize_local(high, span);
        let extent = self.extent(base, &ty, span)?;
        self.check_bounds(high, extent.length.clone(), false, index.span);
        self.check_bounds(low, Operand::Copy(Place::local(high)), false, index.span);
        if extent.text {
            self.check_boundary(&extent.items, low, &extent.length, index.span);
            self.check_boundary(&extent.items, high, &extent.length, index.span);
        }
        // `low <= high` now, so this never overflows.
        let count = self.temp(
            USIZE,
            Rvalue::Binary(
                BinOp::Sub,
                Operand::Copy(Place::local(high)),
                Operand::Copy(Place::local(low)),
            ),
            loc,
        );
        Ok(Some(Some(self.view(&extent, low, count, mutable, span))))
    }

    /// `value`, a `&Vec`, `&Array` or `&String` the checker passed as a
    /// `&Slice` or `&str` at `expression`, as that view; `None` when it
    /// made no such coercion there.
    pub(super) fn view_coercion(
        &mut self,
        expression: &'a Expression,
        value: &Operand,
    ) -> Lowered<Option<Operand>> {
        let key = self.key(expression.id);
        if !self.cx.checked.analysis.types.view_coercions.contains(&key) {
            return Ok(None);
        }
        // The checker's type here is the view's; the value is still the
        // container's reference.
        let ty = match value {
            Operand::Copy(place) | Operand::Move(place) => self.place_type(place),
            Operand::Const(_) => self.type_of(expression)?,
        };
        let IrType::Ptr { mutable, target } = ty.clone() else {
            return Err(self.error(expression.span, "a view of a value that isn't borrowed"));
        };
        let loc = self.loc(expression.span);
        let mut place = self.operand_place(value.clone(), ty, loc);
        place.projections.push(Projection::Deref);
        let extent = self.extent(place, &target, expression.span)?;
        let zero = self.usize_local(
            Operand::Const(Constant::Int(0, IntKind::Usize)),
            expression.span,
        );
        let length = extent.length.clone();
        Ok(Some(self.view(
            &extent,
            zero,
            length,
            mutable,
            expression.span,
        )))
    }

    /// `for (let x in e)` over a `Vec`, `Array` or slice `e` names (or a
    /// reference to one): `x` borrows each element in index order. The
    /// borrow checker keeps the length fixed, so it is read once.
    pub(super) fn for_each(
        &mut self,
        binding_id: NodeId,
        name: &str,
        iterable: &'a Expression,
        body: &'a Block,
        span: Span,
    ) -> Lowered<bool> {
        if self.is_chain_loop(iterable) {
            return self.chain_loop(binding_id, name, iterable, body, span);
        }
        let loc = self.loc(span);
        let Some((base, ty)) = self.place_or_temporary(iterable, loc)? else {
            return Ok(false);
        };
        let mutable = matches!(ty, IrType::Ptr { mutable: true, .. });
        let (base, ty) = self.deref_all(base, ty);
        // Over a table, `x` is a view of each row (02 §07.02).
        let row_view = match self.cx.table_row(&ty) {
            Some(_) => match self.checked_type(self.key(binding_id)) {
                Some(view) => Some(self.ir_type(&view, span)?),
                None => return Err(self.error(span, "a row with no checked type")),
            },
            None => None,
        };
        let table = base.clone();
        let extent = self.extent(base, &ty, iterable.span)?;
        if extent.text {
            return Err(self.error(iterable.span, "a `for` loop over text"));
        }
        let length = self.usize_local(extent.length.clone(), span);
        let index = self.usize_local(Operand::Const(Constant::Int(0, IntKind::Usize)), span);
        let header = self.new_block();
        self.goto(header, loc);
        self.switch_to(header);
        let more = self.temp(
            IrType::Bool,
            Rvalue::Compare(
                CmpOp::Lt,
                Operand::Copy(Place::local(index)),
                Operand::Copy(Place::local(length)),
            ),
            loc,
        );
        let inside = self.new_block();
        let exit = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition: more,
                then: inside,
                otherwise: exit,
            },
            loc,
        );
        self.switch_to(inside);
        if let Some(IrType::Named(view)) = row_view {
            let variable = self.local(IrType::Named(view), Some(name.to_owned()));
            let key = self.key(binding_id);
            self.vars.insert(key, variable);
            let row = self.table_view(&table, view, index, loc);
            self.assign(Place::local(variable), row, loc);
        } else {
            // A read view of an element that is itself a read view of text
            // or a slice is that view (02 §06.01.07): it is copied.
            let copied = !mutable
                && matches!(&extent.element, IrType::Ptr { mutable: false, target } if matches!(**target, IrType::Str | IrType::Slice(_)));
            let variable_type = if copied {
                extent.element.clone()
            } else {
                IrType::ptr(mutable, extent.element.clone())
            };
            let variable = self.local(variable_type, Some(name.to_owned()));
            let key = self.key(binding_id);
            self.vars.insert(key, variable);
            let mut element = extent.items.clone();
            element.projections.push(Projection::Index(index));
            let value = if copied {
                Rvalue::Use(Operand::Copy(element))
            } else {
                Rvalue::Ref {
                    mutable,
                    place: element,
                }
            };
            self.assign(Place::local(variable), value, loc);
        }
        if self.block(body)?.is_some() {
            // The index is below the length, so adding one never overflows.
            self.assign(
                Place::local(index),
                Rvalue::Binary(
                    BinOp::Add,
                    Operand::Copy(Place::local(index)),
                    Operand::Const(Constant::Int(1, IntKind::Usize)),
                ),
                loc,
            );
            self.goto(header, loc);
        }
        self.switch_to(exit);
        Ok(true)
    }
}

impl<'a> FnLowerer<'_, 'a> {
    /// A standard collection operation lowered here rather than called:
    /// `Slice.len` and `String.len` read a view's length, and
    /// `Slice.splitAt`/`splitAtMut` make the two halves after the
    /// interpreter's check (`mid > len` aborts at the call). `None` for
    /// any other.
    pub(super) fn known_collection_call(
        &mut self,
        call: &'a Expression,
        ty: &crate::resolver::SymbolKey,
        name: &str,
        arguments: &'a [Expression],
    ) -> Lowered<Option<Value>> {
        let is = |type_name| crate::typecheck::is_prelude_type(ty, type_name);
        let split = matches!(name, "splitAt" | "splitAtMut");
        let swap = name == "swap";
        let array = is("Array") && matches!(name, "filled" | "len");
        let vec_from = is("Vec") && name == "from";
        if !(array
            || vec_from
            || (is("Slice") && (name == "len" || split || swap))
            || (is("String") && matches!(name, "len" | "byteAt")))
        {
            return Ok(None);
        }
        let Some((typed, result)) = self.call_values(call, arguments)? else {
            return Ok(Some(None));
        };
        if array {
            return self.array_call(call, name, typed, result).map(Some);
        }
        if vec_from {
            return self.vec_from_array(call, typed, result).map(Some);
        }
        let loc = self.loc(call.span);
        let (values, types): (Vec<_>, Vec<_>) = typed.into_iter().unzip();
        let Some(pointer) = values.first().cloned() else {
            return Err(self.error(call.span, format!("`{name}` without its arguments")));
        };
        let pointer_type = types[0].clone();
        if swap {
            return self.slice_swap(call, &values, pointer_type).map(Some);
        }
        if name == "byteAt" {
            return self
                .text_byte(call, &values, pointer, pointer_type)
                .map(Some);
        }
        if !split {
            return Ok(Some(Some(self.view_length(pointer, pointer_type, loc))));
        }
        let mut place = self.operand_place(pointer, pointer_type.clone(), loc);
        let IrType::Ptr { target, .. } = pointer_type else {
            return Err(self.error(call.span, "a split of a value that isn't borrowed"));
        };
        place.projections.push(Projection::Deref);
        let extent = self.extent(place, &target, call.span)?;
        let Some(mid) = values.get(1).cloned() else {
            return Err(self.error(call.span, "`splitAt` without its middle"));
        };
        let mid = self.usize_local(mid, call.span);
        self.check_bounds(mid, extent.length.clone(), false, call.span);
        let zero = self.usize_local(Operand::Const(Constant::Int(0, IntKind::Usize)), call.span);
        let mutable = name == "splitAtMut";
        let first = self.view(
            &extent,
            zero,
            Operand::Copy(Place::local(mid)),
            mutable,
            call.span,
        );
        let rest = self.temp(
            USIZE,
            Rvalue::Binary(
                BinOp::Sub,
                extent.length.clone(),
                Operand::Copy(Place::local(mid)),
            ),
            loc,
        );
        let second = self.view(&extent, mid, rest, mutable, call.span);
        let half = IrType::ptr(mutable, IrType::Slice(Box::new(extent.element.clone())));
        Ok(Some(Some(self.temp(
            IrType::Tuple(vec![half.clone(), half]),
            Rvalue::Aggregate(crate::ir::AggregateKind::Tuple, vec![first, second]),
            loc,
        ))))
    }

    /// `Slice.swap(s, i, j)` (02 §07.06.04 "Swapping"): both bounds checks,
    /// then the element at `i` moves to a temporary, the one at `j` into
    /// its place, and the temporary into `j`.
    fn slice_swap(
        &mut self,
        call: &'a Expression,
        values: &[Operand],
        pointer_type: IrType,
    ) -> Lowered<Value> {
        let loc = self.loc(call.span);
        let [pointer, first, second] = values else {
            return Err(self.error(call.span, "`swap` without its three arguments"));
        };
        let mut place = self.operand_place(pointer.clone(), pointer_type.clone(), loc);
        let IrType::Ptr { target, .. } = pointer_type else {
            return Err(self.error(call.span, "a swap in a value that isn't borrowed"));
        };
        place.projections.push(Projection::Deref);
        let extent = self.extent(place, &target, call.span)?;
        let first = self.usize_local(first.clone(), call.span);
        let second = self.usize_local(second.clone(), call.span);
        self.check_bounds(first, extent.length.clone(), true, call.span);
        self.check_bounds(second, extent.length.clone(), true, call.span);
        let at = |index| {
            let mut element = extent.items.clone();
            element.projections.push(Projection::Index(index));
            element
        };
        let held = self.temp(
            extent.element.clone(),
            Rvalue::Use(Operand::Move(at(first))),
            loc,
        );
        self.assign(at(first), Rvalue::Use(Operand::Move(at(second))), loc);
        self.assign(at(second), Rvalue::Use(held), loc);
        Ok(Some(Operand::Const(Constant::Unit)))
    }

    /// `Vec.from(a)` (02 §07.06.03): a `Vec` with room for the `N`
    /// elements of the array `a`, each moved in by a push, in index order.
    fn vec_from_array(
        &mut self,
        call: &'a Expression,
        values: Vec<(Operand, IrType)>,
        result: IrType,
    ) -> Lowered<Value> {
        let loc = self.loc(call.span);
        let Some((value, ty)) = values.into_iter().next() else {
            return Err(self.error(call.span, "`Vec.from` without its argument"));
        };
        let IrType::Array(_, count) = ty.clone() else {
            return Err(self.error(call.span, "`Vec.from` of a value that isn't an array"));
        };
        let Some(crate::typecheck::Type::Named(vec_key, arguments)) = self.call_type(call) else {
            return Err(self.error(call.span, "`Vec.from` with no checked type"));
        };
        let Some(element) = arguments.first().cloned() else {
            return Err(self.error(call.span, "`Vec.from` without its element type"));
        };
        let with_capacity = self
            .cx
            .method_symbol(&vec_key, "withCapacity", std::slice::from_ref(&element))
            .map_err(|error| self.at(call.span, error))?;
        let push = self
            .cx
            .method_symbol(&vec_key, "push", &arguments)
            .map_err(|error| self.at(call.span, error))?;
        let source = self.operand_place(value, ty, loc);
        let room = Operand::Const(Constant::Int(i128::from(count), IntKind::Usize));
        let out = self.call_symbol(with_capacity, vec![room], result.clone(), loc);
        let out = self.operand_place(out, result.clone(), loc);
        let push_at = |this: &mut Self, at: u32| {
            let target = this.temp(
                IrType::ptr(true, result.clone()),
                Rvalue::Ref {
                    mutable: true,
                    place: out.clone(),
                },
                loc,
            );
            let mut element = source.clone();
            element.projections.push(Projection::Index(at));
            this.call_symbol(
                push.clone(),
                vec![target, Operand::Move(element)],
                IrType::Unit,
                loc,
            );
        };
        if count > UNROLLED_LENGTH {
            self.each_index(count, loc, push_at);
        } else {
            for index in 0..count {
                let at = self.usize_local(
                    Operand::Const(Constant::Int(i128::from(index), IntKind::Usize)),
                    call.span,
                );
                push_at(self, at);
            }
        }
        Ok(Some(Operand::Move(out)))
    }

    /// `Slice.len(s)` and `String.len(s)`: the length of the view
    /// `pointer` reaches, the core of a call and of the operation named
    /// as a value (04 §11.02.11).
    pub(super) fn view_length(
        &mut self,
        pointer: Operand,
        pointer_type: IrType,
        loc: crate::ir::Loc,
    ) -> Operand {
        let place = self.operand_place(pointer, pointer_type, loc);
        self.temp(USIZE, Rvalue::Length(Operand::Copy(place)), loc)
    }

    /// `String.byteAt(s, at)`: the byte at `at` of the text's bytes, checked
    /// as an index is (02 §07.06.05).
    fn text_byte(
        &mut self,
        call: &'a Expression,
        values: &[Operand],
        text: Operand,
        text_type: IrType,
    ) -> Lowered<Value> {
        let loc = self.loc(call.span);
        let Some(at) = values.get(1).cloned() else {
            return Err(self.error(call.span, "`String.byteAt` without its offset"));
        };
        let at = self.usize_local(at, call.span);
        let place = self.operand_place(text, text_type, loc);
        let length = self.temp(USIZE, Rvalue::Length(Operand::Copy(place.clone())), loc);
        self.check_bounds(at, length, true, call.span);
        let mut byte = place;
        byte.projections.push(Projection::Deref);
        byte.projections.push(Projection::Index(at));
        Ok(Some(self.temp(
            IrType::Int(IntKind::U8),
            Rvalue::Use(Operand::Copy(byte)),
            loc,
        )))
    }

    /// `Array.filled(x)`, `N` copies of `x`, and `Array.len(a)`, `N`.
    fn array_call(
        &mut self,
        call: &'a Expression,
        name: &str,
        values: Vec<(Operand, IrType)>,
        result: IrType,
    ) -> Lowered<Value> {
        let loc = self.loc(call.span);
        let Some((value, ty)) = values.into_iter().next() else {
            return Err(self.error(call.span, format!("`Array.{name}` without its argument")));
        };
        if name == "len" {
            let IrType::Ptr { target, .. } = ty else {
                return Err(self.error(call.span, "`Array.len` of a value that isn't borrowed"));
            };
            let IrType::Array(_, count) = *target else {
                return Err(self.error(call.span, "`Array.len` of a value that isn't an array"));
            };
            return Ok(Some(Operand::Const(Constant::Int(
                i128::from(count),
                IntKind::Usize,
            ))));
        }
        let ty = result;
        let IrType::Array(element, count) = ty.clone() else {
            return Err(self.error(call.span, "`Array.filled` that isn't an array"));
        };
        if count <= UNROLLED_LENGTH {
            let copies = vec![value; count as usize];
            return Ok(Some(self.temp(
                ty,
                Rvalue::Aggregate(crate::ir::AggregateKind::Array(*element), copies),
                loc,
            )));
        }
        // `x` is `Copy`: each slot takes a copy of it.
        Ok(Some(self.temp(ty, Rvalue::Repeat(value, count), loc)))
    }

    /// Runs `body` with each index from 0 up to `count`, in order, as a
    /// loop: `body` gets the `usize` local that holds the index.
    fn each_index(
        &mut self,
        count: u64,
        loc: crate::ir::Loc,
        mut body: impl FnMut(&mut Self, u32),
    ) {
        let at = self.local(USIZE, None);
        self.assign(
            Place::local(at),
            Rvalue::Use(Operand::Const(Constant::Int(0, IntKind::Usize))),
            loc,
        );
        let head = self.new_block();
        let inside = self.new_block();
        let done = self.new_block();
        self.goto(head, loc);
        self.switch_to(head);
        let length = Operand::Const(Constant::Int(i128::from(count), IntKind::Usize));
        let more = self.temp(
            IrType::Bool,
            Rvalue::Compare(CmpOp::Lt, Operand::Copy(Place::local(at)), length),
            loc,
        );
        self.terminate(
            TerminatorKind::Branch {
                condition: more,
                then: inside,
                otherwise: done,
            },
            loc,
        );
        self.switch_to(inside);
        body(self, at);
        self.increment(at, loc);
        self.goto(head, loc);
        self.switch_to(done);
    }

    /// An operation the known table gives an index check (`insert`,
    /// `remove`) checks its index at the call, after evaluating every
    /// argument, so an abort names the caller's line as the interpreter's
    /// does; then the Struck body runs. `None` for any other call.
    pub(super) fn checked_vector_call(
        &mut self,
        call: &'a Expression,
        ty: &crate::resolver::SymbolKey,
        name: &str,
        symbol: &str,
        arguments: &'a [Expression],
    ) -> Lowered<Option<Value>> {
        if ty.module != [crate::project::PRELUDE_MODULE] {
            return Ok(None);
        }
        let strict = match crate::project::index_check(&ty.name, name) {
            IndexCheck::None => return Ok(None),
            IndexCheck::AtMostLength => false,
            IndexCheck::BelowLength => true,
        };
        let loc = self.loc(call.span);
        let Some((typed, result)) = self.call_values(call, arguments)? else {
            return Ok(Some(None));
        };
        self.checked_vector(call.span, name, symbol, strict, typed, result, loc)
            .map(Some)
    }

    /// The index check of `name`, `strict` for an index below the length,
    /// then the call of its body `symbol` on `typed`: the core of a call
    /// and of the operation named as a value (04 §11.02.11).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn checked_vector(
        &mut self,
        span: crate::source::Span,
        name: &str,
        symbol: &str,
        strict: bool,
        typed: Vec<(Operand, IrType)>,
        result: IrType,
        loc: crate::ir::Loc,
    ) -> Lowered<Value> {
        let (mut values, types): (Vec<_>, Vec<_>) = typed.into_iter().unzip();
        if values.len() < 2 {
            return Err(self.error(span, format!("`{name}` without its arguments")));
        }
        let pointer_type = types[0].clone();
        let IrType::Ptr { target, .. } = pointer_type.clone() else {
            return Err(self.error(span, "a `Vec` operation on a non-reference"));
        };
        let mut place = self.operand_place(values[0].clone(), pointer_type, loc);
        values[0] = Operand::Copy(place.clone());
        place.projections.push(Projection::Deref);
        let extent = self.extent(place, &target, span)?;
        let at = self.usize_local(values[1].clone(), span);
        values[1] = Operand::Copy(Place::local(at));
        self.check_bounds(at, extent.length, strict, span);
        Ok(self.finish_call(
            crate::ir::Callee::Direct(symbol.to_owned()),
            values,
            result,
            loc,
        ))
    }
}
