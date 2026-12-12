//! Operations the compiler expands where they are called, named as values
//! (04 §11.02.11 "Function values"): each is a function whose body is the
//! expansion over its own parameters, made once per parameter type list, or
//! once per place for one that can abort.

use super::{FnLowerer, Lowered};
use crate::ast::Expression;
use crate::ir::{IrType, Operand, Place, TerminatorKind};
use crate::project::IndexCheck;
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
        let Some(Type::Function(parameters, _)) = self.checked_type(self.key(expression.id)) else {
            return Err(self.error(expression.span, "an operation value that isn't a function"));
        };
        let IrType::Fn(signature) = self.type_of(expression)? else {
            return Err(self.error(expression.span, "an operation value that isn't a function"));
        };
        // An operation that can abort names the place that named it, so it
        // has a function per place; another, one per parameter type list.
        let symbol = match operation {
            Operation::Length => self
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
            piped: None,
            plans: std::collections::HashMap::new(),
            chains: Vec::new(),
            bind_log: None,
            derived: None,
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
        };
        if let Some(value) = value {
            body.terminate(TerminatorKind::Return(value), at);
        }
        let function = body.finish(span)?;
        self.cx.module.functions.push(function);
        Ok(Some(symbol))
    }
}
