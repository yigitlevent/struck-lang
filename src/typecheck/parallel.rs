//! `parallel for` (03 §10.02): what it may iterate over, the control
//! flow its body may not have, and what its iterations share across
//! threads. Its source and binding are typed as a `for`'s are.

use super::threads::{Capability, PendingCapabilityCheck};
use super::*;
use crate::ast::{UnaryOperator, Visitor};
use crate::resolver::ResolvedModule;

impl<'a> TypeChecker<'a> {
    /// T0081 for a source whose length isn't known before the loop, and
    /// T0082 for each `return` or `try` that would leave the body.
    pub(super) fn check_parallel_for(
        &mut self,
        module_index: usize,
        statement: &Statement,
        iterable: &Expression,
        body: &Block,
    ) {
        self.check_parallel_captures(module_index, statement, iterable, body);
        let module = &self.project.modules[module_index];
        if !is_parallel_source(iterable) {
            self.error(
                "T0081",
                "a `parallel for` iterates over a range `a..b`, `Table.rows` or `Table.rowsMut`, or `Slice.sequence`, `sequenceMut`, `chunks` or `chunksMut`, whose length is known before the loop; split other work with `Slice.chunks`",
                module.source.range(iterable.span),
            );
        }
        let mut exits = Exits(Vec::new());
        exits.visit_block(body);
        for (span, what) in exits.0 {
            self.error(
                "T0082",
                format!("{what} can't leave a `parallel for`: its iterations run in no order, so none is the one to stop at"),
                module.source.range(span),
            );
        }
    }
}

impl<'a> TypeChecker<'a> {
    /// The body runs on many threads at once (03 §10.02): each outer local
    /// it only reads must be `Sync`, each element `c[i]` it writes and the
    /// element a non-range source hands out must be `Send`. Decided once
    /// captures are final, as a closure's bounds are (04 §11.01).
    fn check_parallel_captures(
        &mut self,
        module_index: usize,
        statement: &Statement,
        iterable: &Expression,
        body: &Block,
    ) {
        let Statement::ForEach {
            binding_id,
            binding,
            binding_span,
            span,
            ..
        } = statement
        else {
            return;
        };
        let module = &self.project.modules[module_index];
        let range = module.source.range(Span {
            start: span.start,
            end: span.start + "parallel".len() as u32,
        });
        let mut uses = Uses {
            references: self.references.written,
            module,
            outer: *span,
            binding: *binding_span,
            read: Vec::new(),
            written: Vec::new(),
            elements: Vec::new(),
        };
        uses.visit_block(body);
        let Uses {
            read,
            written,
            elements,
            ..
        } = uses;
        let mut checks = Vec::new();
        if !matches!(iterable.kind, ExpressionKind::Range { .. }) {
            if let Some(ty) = self.state.local_types.get(&module.key(*binding_id)) {
                checks.push((
                    ty.clone(),
                    Capability::Send,
                    format!("a `parallel for` handing out `{binding}`"),
                ));
            }
        }
        for (node, name) in read.iter().filter(|(node, _)| !written.contains(node)) {
            if let Some(ty) = self.state.local_types.get(node) {
                checks.push((
                    ty.clone(),
                    Capability::Sync,
                    format!("a `parallel for` reading `{name}`"),
                ));
            }
        }
        for (element, text) in elements {
            if let Some(ty) = self.output.expression_types.get(&element) {
                checks.push((
                    ty.clone(),
                    Capability::Send,
                    format!("a `parallel for` writing `{text}`"),
                ));
            }
        }
        for (ty, capability, needed_by) in checks {
            self.deferred
                .pending_capability_checks
                .push(PendingCapabilityCheck {
                    ty,
                    capability,
                    needed_by,
                    range: range.clone(),
                });
        }
    }
}

/// The outer locals a `parallel for` body names, outside its lambdas'
/// own locals and the functions declared in it: those it writes, and
/// each element `c[i]` it writes at the loop index.
struct Uses<'r> {
    references: &'r BTreeMap<NodeKey, ReferenceTarget>,
    module: &'r ResolvedModule,
    outer: Span,
    binding: Span,
    read: Vec<(NodeKey, String)>,
    written: Vec<NodeKey>,
    elements: Vec<(NodeKey, String)>,
}

impl Uses<'_> {
    fn local(&self, expression: &Expression) -> Option<(NodeKey, String, SourceRange)> {
        match self.references.get(&self.module.key(expression.id)) {
            Some(ReferenceTarget::Local {
                name,
                declaration,
                node,
            }) if matches!(expression.kind, ExpressionKind::Name(_)) => {
                Some((*node, name.clone(), declaration.clone()))
            }
            _ => None,
        }
    }

    fn inside(&self, declaration: &SourceRange, span: Span) -> bool {
        declaration.path == self.module.source_path
            && span.start <= declaration.start_byte
            && declaration.start_byte < span.end
    }

    /// Records a written place: its root local, and the element when its
    /// first index is the loop binding.
    fn write(&mut self, target: &Expression) {
        let mut root = target;
        let mut first_index = None;
        loop {
            match &root.kind {
                ExpressionKind::Field { value, .. } => root = value,
                ExpressionKind::Index { value, index } => {
                    first_index = Some((root, index));
                    root = value;
                }
                ExpressionKind::Unary {
                    operator: UnaryOperator::Dereference,
                    operand,
                } => root = operand,
                _ => break,
            }
        }
        if let Some((node, _, declaration)) = self.local(root) {
            if !self.inside(&declaration, self.outer) {
                self.written.push(node);
                if let Some((element, index)) = first_index {
                    let at_binding = self
                        .local(index)
                        .is_some_and(|(_, _, declaration)| self.inside(&declaration, self.binding));
                    if at_binding {
                        let text = self.module.source.slice(element.span).unwrap_or_default();
                        self.elements
                            .push((self.module.key(element.id), text.to_owned()));
                    }
                }
            }
        }
        self.visit_expression(target);
    }
}

impl<'ast> Visitor<'ast> for Uses<'_> {
    fn visit_function(&mut self, _function: &'ast Function) {}

    fn visit_statement(&mut self, statement: &'ast Statement) {
        match statement {
            Statement::Assignment { target, value, .. }
            | Statement::CompoundAssignment { target, value, .. } => {
                self.write(target);
                self.visit_expression(value);
            }
            _ => crate::ast::walk_statement(self, statement),
        }
    }

    fn visit_expression(&mut self, expression: &'ast Expression) {
        if let ExpressionKind::Unary {
            operator: UnaryOperator::BorrowMutable,
            operand,
        } = &expression.kind
        {
            return self.write(operand);
        }
        if let Some((node, name, declaration)) = self.local(expression) {
            if !self.inside(&declaration, self.outer)
                && !self.read.iter().any(|(seen, _)| *seen == node)
            {
                self.read.push((node, name));
            }
        }
        crate::ast::walk_expression(self, expression);
    }
}

/// A range, or a call of a prelude operation whose result a `parallel
/// for` may iterate over. A prelude name can't be redeclared (R0017), so
/// the written name is the prelude's.
fn is_parallel_source(iterable: &Expression) -> bool {
    match &iterable.kind {
        ExpressionKind::Range { .. } => true,
        ExpressionKind::Call { callee, .. } => match &callee.kind {
            ExpressionKind::Field { value, name } => match &value.kind {
                ExpressionKind::Name(owner) => {
                    crate::project::known(owner, name).is_some_and(|known| known.parallel_source)
                }
                _ => false,
            },
            _ => false,
        },
        _ => false,
    }
}

/// The `return` statements and `try` operators of a body, outside the
/// lambdas and functions declared in it.
struct Exits(Vec<(Span, &'static str)>);

impl<'ast> Visitor<'ast> for Exits {
    fn visit_function(&mut self, _function: &'ast Function) {}

    fn visit_statement(&mut self, statement: &'ast Statement) {
        if let Statement::Return { span, .. } = statement {
            self.0.push((*span, "`return`"));
        }
        crate::ast::walk_statement(self, statement);
    }

    fn visit_expression(&mut self, expression: &'ast Expression) {
        match &expression.kind {
            ExpressionKind::Lambda { .. } => return,
            ExpressionKind::Unary {
                operator: UnaryOperator::Try,
                ..
            } => self.0.push((expression.span, "`try`")),
            _ => {}
        }
        crate::ast::walk_expression(self, expression);
    }
}
