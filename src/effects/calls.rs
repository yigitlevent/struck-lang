//! Call sites for the effects pass: the places of a body that may call a
//! function, what each call names, and which methods are destructors.

use super::*;
use crate::ast::UnaryOperator;
use crate::ast::{Block, DeclarationKind, Statement};
use crate::ownership::named_type_key;
use std::collections::BTreeSet;

/// A place in a body that may call a function: a call, or an operator,
/// which on a user type calls its trait's method.
#[derive(Clone, Copy)]
pub(crate) enum CallSite<'a> {
    Call(&'a Expression),
    /// `operand` is the operator's left or only operand; `method` the
    /// operator trait's method (`add`, `eq`, `indexMut`, …).
    Operator {
        operand: &'a Expression,
        method: &'static str,
        span: crate::source::Span,
    },
    /// `x |> f`: a stage that is not a call calls the function `callee`.
    Stage {
        callee: &'a Expression,
        span: crate::source::Span,
    },
}

impl CallSite<'_> {
    pub(crate) fn span(&self) -> crate::source::Span {
        match self {
            CallSite::Call(call) => call.span,
            CallSite::Operator { span, .. } | CallSite::Stage { span, .. } => *span,
        }
    }
}

/// The operator trait method behind a binary operator, if any.
fn binary_method(operator: BinaryOperator, assigning: bool) -> Option<&'static str> {
    Some(match (operator, assigning) {
        (BinaryOperator::Add, false) => "add",
        (BinaryOperator::Subtract, false) => "sub",
        (BinaryOperator::Multiply, false) => "mul",
        (BinaryOperator::Divide, false) => "div",
        (BinaryOperator::Remainder, false) => "rem",
        (BinaryOperator::Add, true) => "addAssign",
        (BinaryOperator::Subtract, true) => "subAssign",
        (BinaryOperator::Multiply, true) => "mulAssign",
        (BinaryOperator::Divide, true) => "divAssign",
        (BinaryOperator::Remainder, true) => "remAssign",
        (BinaryOperator::Equal | BinaryOperator::NotEqual, false) => "eq",
        (
            BinaryOperator::Less
            | BinaryOperator::LessEqual
            | BinaryOperator::Greater
            | BinaryOperator::GreaterEqual,
            false,
        ) => "cmp",
        _ => return None,
    })
}

/// Every call, operator and pipeline stage in `block`, nested functions and
/// lambdas included.
pub(crate) fn collect_block_calls<'a>(block: &'a Block, out: &mut Vec<CallSite<'a>>) {
    Calls(out, false).visit_block(block);
}

/// The same, but leaving out the bodies of lambdas: a lambda's calls happen
/// where the closure is called (03 §09.03).
pub(crate) fn collect_calls_outside_lambdas<'a>(block: &'a Block, out: &mut Vec<CallSite<'a>>) {
    Calls(out, true).visit_block(block);
}

/// The call collector; `.1` skips lambda bodies.
struct Calls<'a, 'out>(&'out mut Vec<CallSite<'a>>, bool);
impl<'a> Calls<'a, '_> {
    fn operator(
        &mut self,
        operand: &'a Expression,
        method: &'static str,
        span: crate::source::Span,
    ) {
        self.0.push(CallSite::Operator {
            operand,
            method,
            span,
        });
    }

    /// A written place: `g[i] = v` calls `indexMut`, not `index`.
    fn target(&mut self, target: &'a Expression) {
        match &target.kind {
            ExpressionKind::Index { value, index } => {
                self.operator(value, "indexMut", target.span);
                self.target(value);
                self.visit_expression(index);
            }
            ExpressionKind::Field { value, .. } => self.target(value),
            _ => self.visit_expression(target),
        }
    }
}
impl<'a> Visitor<'a> for Calls<'a, '_> {
    fn visit_statement(&mut self, statement: &'a Statement) {
        match statement {
            Statement::Assignment { target, value, .. } => {
                self.target(target);
                self.visit_expression(value);
            }
            Statement::CompoundAssignment {
                op,
                target,
                value,
                span,
            } => {
                if let Some(method) = binary_method(*op, true) {
                    self.operator(target, method, *span);
                }
                self.target(target);
                self.visit_expression(value);
            }
            _ => crate::ast::walk_statement(self, statement),
        }
    }

    fn visit_expression(&mut self, expression: &'a Expression) {
        match &expression.kind {
            ExpressionKind::Lambda { .. } if self.1 => return,
            ExpressionKind::Call { .. } => self.0.push(CallSite::Call(expression)),
            ExpressionKind::Binary {
                operator: BinaryOperator::Pipeline,
                right,
                ..
            } if !matches!(right.kind, ExpressionKind::Call { .. }) => {
                self.0.push(CallSite::Stage {
                    callee: right,
                    span: expression.span,
                });
            }
            ExpressionKind::Binary { operator, left, .. } => {
                if let Some(method) = binary_method(*operator, false) {
                    self.operator(left, method, expression.span);
                }
            }
            ExpressionKind::Unary { operator, operand } => match operator {
                UnaryOperator::Negative => self.operator(operand, "neg", expression.span),
                UnaryOperator::Not => self.operator(operand, "not", expression.span),
                _ => {}
            },
            ExpressionKind::Index { value, .. } => self.operator(value, "index", expression.span),
            _ => {}
        }
        walk_expression(self, expression);
    }
}

/// Whether `key` is the `drop` method of a type with a registered destructor.
pub(crate) fn is_destructor(context: &Context, key: &SymbolKey) -> bool {
    if key.kind != SymbolKind::Method {
        return false;
    }
    let Some(type_name) = key.name.strip_suffix(".drop") else {
        return false;
    };
    context.destructors.contains_key(&SymbolKey {
        module: key.module.clone(),
        name: type_name.to_owned(),
        kind: SymbolKind::Type,
    })
}

/// The declaring nodes of functions declared inside other function bodies.
pub(crate) fn nested_function_declarations(project: &ResolvedProject) -> BTreeSet<NodeKey> {
    let mut nested = BTreeSet::new();
    for module in &project.modules {
        for declaration in &module.ast.declarations {
            let bodies: Vec<&Block> = match &declaration.kind {
                DeclarationKind::Function(function) => function.body.iter().collect(),
                DeclarationKind::Impl(implementation) => implementation
                    .methods
                    .iter()
                    .filter_map(|method| method.body.as_ref())
                    .collect(),
                _ => Vec::new(),
            };
            for body in bodies {
                collect_nested_functions(module.id, body, &mut nested);
            }
        }
    }
    nested
}

pub(crate) fn classify_callee(
    context: &Context,
    module: ModuleId,
    site: &CallSite,
    nested_functions: &BTreeSet<NodeKey>,
) -> Callee {
    let callee = match *site {
        CallSite::Call(call) => {
            let ExpressionKind::Call { callee, .. } = &call.kind else {
                return Callee::Unknown;
            };
            &**callee
        }
        CallSite::Stage { callee, .. } => callee,
        // An operator on a user type calls its impl's method; on anything
        // else it is built in and calls nothing.
        CallSite::Operator {
            operand, method, ..
        } => {
            return match named_type_key(context.expression_type(module, operand)) {
                Some(target) if target.module != [crate::project::PRELUDE_MODULE] => {
                    Callee::Known(target.member(method, SymbolKind::Method))
                }
                _ => Callee::Builtin,
            };
        }
    };
    if let Some(key) = resolve_callee(context, module, callee) {
        return Callee::Known(key);
    }
    if let ExpressionKind::Name(_) = &callee.kind {
        if let Some(ReferenceTarget::Local { node, .. }) =
            context.references.get(&context.key(module, callee.id))
        {
            if nested_functions.contains(node) {
                return Callee::Nested;
            }
        }
    }
    Callee::Unknown
}

/// Resolves a called expression to its top-level function or method key.
fn resolve_callee(context: &Context, module: ModuleId, callee: &Expression) -> Option<SymbolKey> {
    let callee = without_turbofish(callee);
    match &callee.kind {
        ExpressionKind::Name(_) => match context.references.get(&context.key(module, callee.id)) {
            Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Function => {
                Some(key.clone())
            }
            _ => None,
        },
        ExpressionKind::Field { value, name } => {
            // `x.f()` through the receiver's type; `Type.f()` through the
            // type the name refers to.
            let target =
                named_type_key(context.expression_type(module, value)).or_else(|| match context
                    .references
                    .get(&context.key(module, value.id))
                {
                    Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Type => Some(key),
                    _ => None,
                })?;
            Some(target.member(name, SymbolKind::Method))
        }
        _ => None,
    }
}

/// How a call site's callee is known to the destructor effect analysis.
pub(super) enum Callee {
    /// A module-level function, method or foreign import.
    Known(SymbolKey),
    /// A function declared inside the calling function's body.
    Nested,
    /// A builtin operator: it calls nothing.
    Builtin,
    /// Anything else, such as a function value; its effects are unknown.
    Unknown,
}

/// Collects nested function declarations reachable through statement blocks.
/// A nested function inside an expression block is not collected; calls to it
/// are then treated as unknown, which is conservative.
fn collect_nested_functions(module: ModuleId, block: &Block, out: &mut BTreeSet<NodeKey>) {
    for statement in &block.statements {
        match statement {
            Statement::Function(function) => {
                out.insert(NodeKey {
                    module,
                    node: function.id,
                });
                if let Some(body) = &function.body {
                    collect_nested_functions(module, body, out);
                }
            }
            Statement::If {
                then_block,
                else_block,
                ..
            } => {
                collect_nested_functions(module, then_block, out);
                if let Some(else_block) = else_block {
                    collect_nested_functions(module, else_block, out);
                }
            }
            Statement::ForEach { body, .. } | Statement::While { body, .. } => {
                collect_nested_functions(module, body, out);
            }
            Statement::ForC(statement) => collect_nested_functions(module, &statement.body, out),
            Statement::Unsafe { block, .. } => collect_nested_functions(module, block, out),
            _ => {}
        }
    }
}
