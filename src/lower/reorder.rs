//! `String.fromUtf8`, `fromUtf8Lossy` and `Row.toOwned` (02 §07.04): each
//! lowers at its call, in the interpreter's order.

use super::{FnLowerer, Lowered, Value};
use crate::ast::Expression;
use crate::ir::{
    self, CmpOp, Constant, IntKind, IrType, Loc, Operand, Place, Projection, Rvalue, StatementKind,
    TerminatorKind,
};
use crate::resolver::SymbolKey;
use crate::typecheck::Type;

const USIZE: IrType = IrType::Int(IntKind::Usize);

fn zero() -> Operand {
    Operand::Const(Constant::Int(0, IntKind::Usize))
}

fn field(mut place: Place, index: u32) -> Place {
    place.projections.push(Projection::Field(index));
    place
}

/// `&[u8]`, or `&mut [u8]`.
fn byte_slice(mutable: bool) -> IrType {
    IrType::ptr(mutable, IrType::Slice(Box::new(IrType::Int(IntKind::U8))))
}

fn at(mut place: Place, index: u32) -> Place {
    place.projections.push(Projection::Index(index));
    place
}

impl<'a> FnLowerer<'_, 'a> {
    /// `String.fromUtf8`, `fromUtf8Lossy` and `Row.toOwned`; `None` for
    /// any other call.
    pub(super) fn reorder_call(
        &mut self,
        call: &'a Expression,
        ty: &SymbolKey,
        name: &str,
        arguments: &'a [Expression],
        type_arguments: &[Type],
        loc: Loc,
    ) -> Lowered<Option<Value>> {
        let is = |type_name| crate::typecheck::is_prelude_type(ty, type_name);
        let text = is("String") && matches!(name, "fromUtf8" | "fromUtf8Lossy");
        let owned = is("Row") && name == "toOwned";
        if !(text || owned) {
            return Ok(None);
        }
        let Some((values, result)) = self.call_values(call, arguments)? else {
            return Ok(Some(None));
        };
        if owned {
            return self.row_to_owned(call, values, result, type_arguments, loc);
        }
        self.string_from_utf8(call, name, values, result, loc)
            .map(Some)
    }

    /// `Row.toOwned(r)`: the row type's `clone`, given the row read out of
    /// its columns into a temporary that is never destroyed, as a
    /// reference to the row in place would be.
    fn row_to_owned(
        &mut self,
        call: &'a Expression,
        values: Vec<(Operand, IrType)>,
        result: IrType,
        type_arguments: &[Type],
        loc: Loc,
    ) -> Lowered<Option<Value>> {
        let Some((value, IrType::Named(view))) = values.into_iter().next() else {
            return Err(self.error(call.span, "`Row.toOwned` of a value that isn't a row view"));
        };
        let Some(row) = self.cx.row_views.get(&view).copied() else {
            return Err(self.error(call.span, "`Row.toOwned` of a value that isn't a row view"));
        };
        let Some(Type::Named(key, arguments)) = type_arguments.first().cloned() else {
            return Err(self.error(call.span, "`Row.toOwned` without its row type"));
        };
        // A record with no `clone` of its own has the derived one
        // (01 §05.04.07).
        let row_type = Type::Named(key.clone(), arguments.clone());
        let symbol = if self.cx.derives(&row_type, "clone") {
            self.cx
                .derived_symbol(&row_type, "clone", self.module, call.span)?
        } else {
            self.cx
                .method_symbol(&key, "clone", &arguments)
                .map_err(|error| self.at(call.span, error))?
        };
        let holder = self.local(IrType::Named(view), None);
        self.assign(Place::local(holder), Rvalue::Use(value), loc);
        let index = self.local(USIZE, None);
        self.assign(
            Place::local(index),
            Rvalue::Use(Operand::Copy(field(Place::local(holder), 2))),
            loc,
        );
        let operands = self.gather(row, loc, |this, column| {
            let element = this.cx.table_columns(row)[column as usize].ty.clone();
            let items = this.local(IrType::Buffer(Box::new(element)), None);
            this.assign(
                Place::local(items),
                Rvalue::Column {
                    row,
                    column,
                    columns: Operand::Copy(field(Place::local(holder), 0)),
                    capacity: Operand::Copy(field(Place::local(holder), 1)),
                },
                loc,
            );
            Operand::Move(at(Place::local(items), index))
        });
        // Not owned: it shares the columns' values.
        let read = self.local(IrType::Named(row), None);
        self.assign(
            Place::local(read),
            Rvalue::Aggregate(ir::AggregateKind::Record(row), operands),
            loc,
        );
        let read = Place::local(read);
        let this = self.temp(
            IrType::ptr(false, IrType::Named(row)),
            Rvalue::Ref {
                mutable: false,
                place: read,
            },
            loc,
        );
        Ok(Some(self.finish_call(
            ir::Callee::Direct(symbol),
            vec![this],
            result,
            loc,
        )))
    }

    /// `String.fromUtf8(b)`: `b`'s buffer as the string when its bytes are
    /// UTF-8, else `b` back in the error. `String.fromUtf8Lossy(b)`: a new
    /// string, each invalid sequence replaced by U+FFFD, with a buffer only
    /// when it isn't empty.
    fn string_from_utf8(
        &mut self,
        call: &'a Expression,
        name: &str,
        values: Vec<(Operand, IrType)>,
        result: IrType,
        loc: Loc,
    ) -> Lowered<Value> {
        let Some((value, ty)) = values.into_iter().next() else {
            return Err(self.error(call.span, format!("`String.{name}` without its bytes")));
        };
        let bytes = IrType::Buffer(Box::new(IrType::Int(IntKind::U8)));
        if name == "fromUtf8" {
            let vec = self.local(ty.clone(), None);
            self.assign(Place::local(vec), Rvalue::Use(value), loc);
            let start = self.slot(&field(Place::local(vec), 0), zero(), loc);
            let view = self.temp(
                byte_slice(false),
                Rvalue::MakeSlice {
                    kind: ir::SliceKind::Shared,
                    start,
                    length: Operand::Copy(field(Place::local(vec), 1)),
                },
                loc,
            );
            let valid = self.prelude_call("utf8Valid", vec![view], IrType::Bool, call.span, loc)?;
            let IrType::Named(union) = result else {
                return Err(self.error(call.span, "`String.fromUtf8` that isn't a `Result`"));
            };
            let (Some(ok), Some(err)) = (
                self.cx.variant(&result, "Ok"),
                self.cx.variant(&result, "Err"),
            ) else {
                return Err(self.error(call.span, "`String.fromUtf8` that isn't a `Result`"));
            };
            let string = match &self.cx.module.types[union as usize].kind {
                ir::TypeDefKind::Union(variants) => match variants[ok as usize].fields.first() {
                    Some(ir::Field {
                        ty: IrType::Named(index),
                        ..
                    }) => *index,
                    _ => return Err(self.error(call.span, "`String.fromUtf8` without its string")),
                },
                ir::TypeDefKind::Record(_) => {
                    return Err(self.error(call.span, "`String.fromUtf8` that isn't a `Result`"))
                }
            };
            let out = self.local(result.clone(), None);
            let (yes, no, join) = (self.new_block(), self.new_block(), self.new_block());
            self.terminate(
                TerminatorKind::Branch {
                    condition: valid,
                    then: yes,
                    otherwise: no,
                },
                loc,
            );
            self.switch_to(yes);
            let text = self.temp(
                IrType::Named(string),
                Rvalue::Aggregate(
                    ir::AggregateKind::Record(string),
                    (0..3)
                        .map(|index| Operand::Move(field(Place::local(vec), index)))
                        .collect(),
                ),
                loc,
            );
            self.assign(
                Place::local(out),
                Rvalue::Aggregate(ir::AggregateKind::Variant(union, ok), vec![text]),
                loc,
            );
            self.goto(join, loc);
            self.switch_to(no);
            self.assign(
                Place::local(out),
                Rvalue::Aggregate(
                    ir::AggregateKind::Variant(union, err),
                    vec![Operand::Move(Place::local(vec))],
                ),
                loc,
            );
            self.goto(join, loc);
            self.switch_to(join);
            return Ok(Some(self.hold(out)));
        }
        let view = self.local(ty.clone(), None);
        self.assign(Place::local(view), Rvalue::Use(value), loc);
        let length = self.prelude_call(
            "utf8LossyLength",
            vec![Operand::Copy(Place::local(view))],
            USIZE,
            call.span,
            loc,
        )?;
        let length = self.usize_local(length, call.span);
        let IrType::Named(string) = result else {
            return Err(self.error(call.span, "`String.fromUtf8Lossy` that isn't a string"));
        };
        let out = self.local(result.clone(), None);
        let empty = Operand::Const(Constant::Int(0, IntKind::Usize));
        // An empty buffer until it is resized, as `RawBuffer.empty` makes.
        let buffer = self.temp(
            bytes.clone(),
            Rvalue::EmptyBuffer(IrType::Int(IntKind::U8), None),
            loc,
        );
        self.assign(
            Place::local(out),
            Rvalue::Aggregate(
                ir::AggregateKind::Record(string),
                vec![buffer, empty.clone(), empty],
            ),
            loc,
        );
        let (grow, join) = (self.new_block(), self.new_block());
        let some = self.temp(
            IrType::Bool,
            Rvalue::Compare(CmpOp::Gt, Operand::Copy(Place::local(length)), zero()),
            loc,
        );
        self.terminate(
            TerminatorKind::Branch {
                condition: some,
                then: grow,
                otherwise: join,
            },
            loc,
        );
        self.switch_to(grow);
        self.statement_kind(
            StatementKind::Resize {
                buffer: field(Place::local(out), 0),
                old: zero(),
                new: Operand::Copy(Place::local(length)),
                ok: None,
            },
            loc,
        );
        let start = self.slot(&field(Place::local(out), 0), zero(), loc);
        let room = self.temp(
            byte_slice(true),
            Rvalue::MakeSlice {
                kind: ir::SliceKind::Mutable,
                start,
                length: Operand::Copy(Place::local(length)),
            },
            loc,
        );
        self.prelude_call(
            "utf8LossyWrite",
            vec![Operand::Copy(Place::local(view)), room],
            IrType::Unit,
            call.span,
            loc,
        )?;
        for index in [1, 2] {
            self.assign(
                field(Place::local(out), index),
                Rvalue::Use(Operand::Copy(Place::local(length))),
                loc,
            );
        }
        self.goto(join, loc);
        self.switch_to(join);
        Ok(Some(self.hold(out)))
    }
}
