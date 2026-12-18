//! Operations the compiler expands where they are called, named as values
//! (04 §11.02.11 "Function values"): each is a function whose body is the
//! expansion over its own parameters, made once per parameter type list, or
//! once per place for one that can abort.

use super::{FnLowerer, Lowered};
use crate::ast::Expression;
use crate::ir::{IrType, Operand, Place, TerminatorKind};
use crate::project::{IndexCheck, PointerOp, Primitive};
use crate::resolver::SymbolKey;
use crate::typecheck::Type;

/// Which expansion a value's function holds.
enum Operation {
    /// `String.len`, `Slice.len`: the view's length.
    Length,
    /// `Table.row`, `Table.rowMut`: the row view after its check.
    Row,
    /// An index-checked operation (`Vec.remove`): the check, then the
    /// operation's body `symbol`.
    Checked { strict: bool, symbol: String },
    /// A number conversion, a box constructor, `Array.len`,
    /// `Array.filled`, `Vec.from`, `Slice.splitAt`, `Slice.splitAtMut`,
    /// `Slice.swap`,
    /// `String.fromUtf8`, `String.fromUtf8Lossy`, `Row.toOwned` or a
    /// pointer operation other than `of`: the call's expansion over the
    /// function's parameters.
    Expansion,
}

/// Whether `ty.name` expands at its call as an `Operation::Expansion`.
fn expands_over_operands(ty: &SymbolKey, name: &str) -> bool {
    if crate::typecheck::conversions::is_number_conversion(name)
        && crate::typecheck::is_number_type_name(&ty.name)
    {
        return true;
    }
    let is = |type_name| crate::typecheck::is_prelude_type(ty, type_name);
    (crate::typecheck::is_box(ty) && crate::typecheck::is_box_constructor_name(name))
        || (is("Array") && matches!(name, "len" | "filled"))
        || (is("Vec") && name == "from")
        || (is("Slice") && matches!(name, "splitAt" | "splitAtMut" | "swap"))
        || (is("String") && matches!(name, "fromUtf8" | "fromUtf8Lossy"))
        || (is("Row") && name == "toOwned")
        || pointer_operation(ty, name).is_some()
}

/// The pointer operation `ty.name` names, other than `of`, which takes a
/// place and so has no function (02 §06.06).
fn pointer_operation(ty: &SymbolKey, name: &str) -> Option<PointerOp> {
    match crate::project::primitive(&ty.name, name) {
        Some(Primitive::Pointer(op)) if op != PointerOp::Of && super::is_prelude(ty) => Some(op),
        _ => None,
    }
}

impl<'a> FnLowerer<'_, 'a> {
    /// The function of `ty.name` named as a value at `expression`, for an
    /// operation the compiler expands where it is called; `None` for an
    /// operation that has no such function.
    pub(super) fn operation_value(
        &mut self,
        expression: &'a Expression,
        ty: &SymbolKey,
        name: &str,
        type_arguments: &[Type],
    ) -> Lowered<Option<String>> {
        let is = |type_name| crate::typecheck::is_prelude_type(ty, type_name);
        let operation = if (is("String") || is("Slice")) && name == "len" {
            Operation::Length
        } else if is("Table") && matches!(name, "row" | "rowMut") {
            Operation::Row
        } else if expands_over_operands(ty, name) {
            Operation::Expansion
        } else {
            let strict = match crate::project::index_check(&ty.name, name) {
                IndexCheck::None => return Ok(None),
                IndexCheck::AtMostLength => false,
                IndexCheck::BelowLength => true,
            };
            if !super::is_prelude(ty) {
                return Ok(None);
            }
            let symbol = self
                .cx
                .method_symbol(ty, name, type_arguments)
                .map_err(|error| self.at(expression.span, error))?;
            Operation::Checked { strict, symbol }
        };
        let Some(Type::Function(parameters, checked_result)) =
            self.checked_type(self.key(expression.id))
        else {
            return Err(self.error(expression.span, "an operation value that isn't a function"));
        };
        let IrType::Fn(signature) = self.type_of(expression)? else {
            return Err(self.error(expression.span, "an operation value that isn't a function"));
        };
        // An operation that can abort names the place that named it, so it
        // has a function per place; another, one per parameter type list.
        let symbol = match operation {
            Operation::Length | Operation::Expansion => self
                .cx
                .instance_symbol(&format!("struck.{}.{name}", ty.name), &parameters),
            Operation::Row | Operation::Checked { .. } => {
                format!("{}.{}.{name}.{}", self.symbol, ty.name, expression.id.0)
            }
        };
        if !self.cx.queued.insert(symbol.clone()) {
            return Ok(Some(symbol));
        }
        let span = expression.span;
        let result = signature.result.clone();
        let mut body = super::FnLowerer {
            cx: &mut *self.cx,
            module: self.module,
            function: None,
            initializer: None,
            symbol: symbol.clone(),
            params: signature.params.len() as u32,
            locals: Vec::new(),
            blocks: Vec::new(),
            current: 0,
            vars: std::collections::HashMap::new(),
            result: result.clone(),
            stack: Vec::new(),
            subst: super::Subst::clone(&self.subst),
            lambda: None,
            captured: std::collections::HashMap::new(),
            evaluated: std::collections::HashMap::new(),
            piped: None,
            preset: None,
            plans: std::collections::HashMap::new(),
            sequences: Vec::new(),
            chains: Vec::new(),
            bind_log: None,
            derived: None,
            writing: false,
        };
        // The function has the position of the value that named it.
        let at = body.loc(span);
        body.new_block();
        let typed: Vec<(Operand, IrType)> = signature
            .params
            .iter()
            .map(|ty| {
                let local = Place::local(body.local(ty.clone(), None));
                let operand = match ty {
                    IrType::Named(_) | IrType::Array(..) | IrType::Tuple(_) => Operand::Move(local),
                    _ => Operand::Copy(local),
                };
                (operand, ty.clone())
            })
            .collect();
        let value = match operation {
            Operation::Length => {
                let Some((pointer, pointer_type)) = typed.into_iter().next() else {
                    return Err(body.error(span, format!("`{name}` without its argument")));
                };
                Some(body.view_length(pointer, pointer_type, at))
            }
            Operation::Row => body.row_of(span, name, typed, result, at)?,
            Operation::Checked { strict, symbol } => {
                body.checked_vector(span, name, &symbol, strict, typed, result, at)?
            }
            Operation::Expansion => body.expansion(
                expression,
                ty,
                name,
                (typed, result),
                *checked_result,
                type_arguments,
                at,
            )?,
        };
        if let Some(value) = value {
            body.terminate(TerminatorKind::Return(value), at);
        }
        let function = body.finish(span)?;
        self.cx.module.functions.push(function);
        Ok(Some(symbol))
    }
}

impl<'a> FnLowerer<'_, 'a> {
    /// The body of an `Operation::Expansion`: the call's lowering, given
    /// the function's parameters `typed` in place of the call's arguments.
    #[allow(clippy::too_many_arguments)]
    fn expansion(
        &mut self,
        expression: &'a Expression,
        ty: &SymbolKey,
        name: &str,
        (typed, result): (Vec<(Operand, IrType)>, IrType),
        checked_result: Type,
        type_arguments: &[Type],
        at: crate::ir::Loc,
    ) -> Lowered<super::Value> {
        let span = expression.span;
        if crate::typecheck::conversions::is_number_conversion(name)
            && crate::typecheck::is_number_type_name(&ty.name)
        {
            let Some(mut argument) = typed.into_iter().next() else {
                return Err(self.error(span, format!("`{name}` without its number")));
            };
            // A bound that views the number lends it (03 §09.01 rule 2).
            if let (pointer, IrType::Ptr { target, .. }) = argument.clone() {
                let pointer_type = IrType::Ptr {
                    mutable: false,
                    target: target.clone(),
                };
                let mut place = self.operand_place(pointer, pointer_type, at);
                place.projections.push(crate::ir::Projection::Deref);
                let value = self.temp(
                    (*target).clone(),
                    crate::ir::Rvalue::Use(Operand::Copy(place)),
                    at,
                );
                argument = (value, *target);
            }
            return self.convert(span, name, argument, &checked_result, at);
        }
        if let Some(op) = pointer_operation(ty, name) {
            let mut typed = typed.into_iter();
            let Some(pointer) = typed.next() else {
                return Err(self.error(span, format!("`{name}` without its pointer")));
            };
            let second = typed.next().map(|(operand, _)| operand);
            return self.pointer_op(span, op, pointer, second, result, at);
        }
        if crate::typecheck::is_box(ty) {
            let mut typed = typed.into_iter();
            let Some(value) = typed.next() else {
                return Err(self.error(span, format!("`Box.{name}` without a value")));
            };
            let arena = typed.next().map(|(pointer, pointer_type)| {
                self.temp(pointer_type, crate::ir::Rvalue::Use(pointer), at)
            });
            return self.box_of(span, name, value, arena, result, at);
        }
        self.preset = Some((self.key(expression.id), (typed, result), checked_result));
        if let Some(value) = self.known_collection_call(expression, ty, name, &[])? {
            return Ok(value);
        }
        if let Some(value) = self.reorder_call(expression, ty, name, &[], type_arguments, at)? {
            return Ok(value);
        }
        Err(self.error(span, format!("`{}.{name}` with no expansion", ty.name)))
    }
}
