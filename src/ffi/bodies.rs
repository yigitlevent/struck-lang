use super::*;
use crate::ast::{walk_expression, walk_function, walk_statement, Visitor};

pub(super) fn check_bodies(
    module: &ResolvedModule,
    references: &BTreeMap<NodeKey, ReferenceTarget>,
    foreign: &ForeignImports,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for declaration in &module.ast.declarations {
        match &declaration.kind {
            DeclarationKind::Function(function) => {
                if let Some(ref body) = function.body {
                    check_unsafe_boundaries(module, references, foreign, body, 0, diagnostics);
                }
            }
            DeclarationKind::Impl(implementation) => {
                for method in &implementation.methods {
                    if is_destructor(method) {
                        if let Some(ref body) = method.body {
                            check_destructor_block(
                                module,
                                references,
                                foreign,
                                body,
                                0,
                                diagnostics,
                            );
                        }
                    } else {
                        if let Some(ref body) = method.body {
                            check_unsafe_boundaries(
                                module,
                                references,
                                foreign,
                                body,
                                0,
                                diagnostics,
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

pub(super) fn is_destructor(method: &Function) -> bool {
    method.name == "drop" && method.declared_receiver() == Some(ReceiverMode::Mutable)
}

/// U0001 walk: a foreign call or foreign data read at unsafe depth zero is a
/// hard error. `unsafe` blocks raise the depth; nested function declarations
/// start their own scope at depth zero.
pub(super) fn check_unsafe_boundaries(
    module: &ResolvedModule,
    references: &BTreeMap<NodeKey, ReferenceTarget>,
    foreign: &ForeignImports,
    block: &crate::ast::Block,
    depth: u32,
    diagnostics: &mut Vec<Diagnostic>,
) {
    UnsafeBoundaries {
        module,
        references,
        foreign,
        depth,
        destructor: false,
        diagnostics,
    }
    .visit_block(block);
}

struct UnsafeBoundaries<'a> {
    module: &'a ResolvedModule,
    references: &'a BTreeMap<NodeKey, ReferenceTarget>,
    foreign: &'a ForeignImports,
    depth: u32,
    /// In a destructor, foreign data access is O0008; elsewhere it is
    /// U0001. A foreign call outside `unsafe` is U0001 everywhere.
    destructor: bool,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl UnsafeBoundaries<'_> {
    /// Reports the error `code` at `range`.
    fn error(&mut self, code: &str, message: impl Into<String>, range: crate::source::SourceRange) {
        self.diagnostics
            .push(Diagnostic::error(code, message, range));
    }

    fn global(&self, expression: &Expression) -> Option<&SymbolKey> {
        match self.references.get(&self.module.key(expression.id)) {
            Some(ReferenceTarget::Global(key)) => Some(key),
            _ => None,
        }
    }

    /// Whether `callee` names a prelude operation that is `unsafe`
    /// (`Pointer.read`, 02 §06.06), with or without type arguments.
    fn unsafe_operation(&self, callee: &Expression) -> bool {
        let callee = match &callee.kind {
            ExpressionKind::Turbofish { value, .. } => value,
            _ => callee,
        };
        let ExpressionKind::Field { value, name } = &callee.kind else {
            return false;
        };
        // The prelude's own bodies of these operations call the
        // operation the compiler implements (04 §11.02.16).
        if self.module.module_path == [crate::project::PRELUDE_MODULE] {
            return false;
        }
        self.global(value).is_some_and(|key| {
            key.module == [crate::project::PRELUDE_MODULE]
                && crate::project::known(&key.name, name).is_some_and(|known| known.is_unsafe)
        })
    }

    fn unsafe_required(&mut self, message: &str, span: crate::source::Span) {
        self.error("U0001", message, self.module.source.range(span));
    }
}

impl<'ast> Visitor<'ast> for UnsafeBoundaries<'_> {
    fn visit_function(&mut self, function: &'ast Function) {
        let depth = std::mem::replace(&mut self.depth, 0);
        walk_function(self, function);
        self.depth = depth;
    }

    fn visit_statement(&mut self, statement: &'ast Statement) {
        if let Statement::Unsafe { block, .. } = statement {
            self.depth += 1;
            self.visit_block(block);
            self.depth -= 1;
        } else {
            walk_statement(self, statement);
        }
    }

    fn visit_expression(&mut self, expression: &'ast Expression) {
        if self.depth == 0 {
            match &expression.kind {
                ExpressionKind::Name(_)
                    if self
                        .global(expression)
                        .is_some_and(|key| self.foreign.data.contains(key)) =>
                {
                    if self.destructor {
                        self.error(
                            "O0008",
                            "destructors must be free of foreign data access outside `unsafe` blocks",
                            self.module.source.range(expression.span),
                        );
                    } else {
                        self.unsafe_required(
                            "reading or writing foreign data requires an `unsafe` block",
                            expression.span,
                        );
                    }
                }
                ExpressionKind::Call { callee, arguments } if self.unsafe_operation(callee) => {
                    self.unsafe_required(
                        "a raw pointer's `read`, `write`, `offset` and `cast` require an `unsafe` block",
                        callee.span,
                    );
                    for argument in arguments {
                        self.visit_expression(argument);
                    }
                    return;
                }
                // Named as a value, it can be called anywhere (03 §09.01).
                ExpressionKind::Field { .. } | ExpressionKind::Turbofish { .. }
                    if self.unsafe_operation(expression) =>
                {
                    self.unsafe_required(
                        "a raw pointer's `read`, `write`, `offset` and `cast` require an `unsafe` block, named as a value too",
                        expression.span,
                    );
                    return;
                }
                ExpressionKind::Call { callee, .. }
                    if matches!(callee.kind, ExpressionKind::Name(_))
                        && self
                            .global(callee)
                            .is_some_and(|key| self.foreign.functions.contains(key)) =>
                {
                    self.unsafe_required(
                        "calling a foreign function requires an `unsafe` block",
                        callee.span,
                    );
                }
                _ => {}
            }
        }
        walk_expression(self, expression);
    }
}

/// O0008 walk over a destructor body: foreign data access is rejected at
/// unsafe depth zero; `unsafe` blocks are allowed for raw teardown. A
/// foreign call outside `unsafe` is U0001, as in any body; its effects are
/// the effect analysis's (O0008, O0014).
pub(super) fn check_destructor_block(
    module: &ResolvedModule,
    references: &BTreeMap<NodeKey, ReferenceTarget>,
    foreign: &ForeignImports,
    block: &crate::ast::Block,
    depth: u32,
    diagnostics: &mut Vec<Diagnostic>,
) {
    UnsafeBoundaries {
        module,
        references,
        foreign,
        depth,
        destructor: true,
        diagnostics,
    }
    .visit_block(block);
}

pub(super) fn push_abi(
    module: &ResolvedModule,
    span: Span,
    message: impl Into<String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    diagnostics.push(Diagnostic::error(
        "A0001",
        message.into(),
        module.source.range(span),
    ));
}

pub(super) fn push_record(
    module: &ResolvedModule,
    span: Span,
    code: &str,
    message: impl Into<String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    diagnostics.push(Diagnostic::error(
        code,
        message.into(),
        module.source.range(span),
    ));
}
