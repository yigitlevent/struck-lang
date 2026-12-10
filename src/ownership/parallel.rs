//! The iteration rule of `parallel for` (03 §10.02): a place declared
//! outside the body is only read by its iterations, or written only at
//! the element its loop index names, `c[i]`, and then reached in no
//! other way.

use super::{named_type_key, Context};
use crate::ast::{
    walk_expression, walk_statement, BindingMode, Expression, ExpressionKind, Function,
    ReceiverMode, Statement, UnaryOperator, Visitor,
};
use crate::diagnostic::{Diagnostic, RelatedLocation, Repair, RepairCertainty, TextEdit};
use crate::resolver::{NodeKey, ReferenceTarget, ResolvedModule};
use crate::source::{SourceRange, Span};

/// A `parallel for` the rule accepted, for the semantic model: each place
/// it reaches and the rule that allows it.
#[derive(Clone, Debug)]
pub struct ParallelLoop {
    pub range: SourceRange,
    /// `(place, rule)` in the order first reached: the element the source
    /// binds first (`element_of_iteration`), then each place outside the
    /// body (`written_at_index` or `read_by_every_iteration`).
    pub places: Vec<(String, &'static str)>,
}

/// O0020 and O0021 for each `parallel for` in `function`, outside the
/// functions declared in it (they're checked on their own), and the loops
/// the rule accepts.
pub(super) fn check_parallel_loops(
    context: &Context,
    module: &ResolvedModule,
    function: &Function,
) -> (Vec<Diagnostic>, Vec<ParallelLoop>) {
    let mut loops = Loops {
        context,
        module,
        diagnostics: Vec::new(),
        accepted: Vec::new(),
    };
    crate::ast::walk_function(&mut loops, function);
    (loops.diagnostics, loops.accepted)
}

struct Loops<'c, 'a> {
    context: &'c Context<'a>,
    module: &'c ResolvedModule,
    diagnostics: Vec<Diagnostic>,
    accepted: Vec<ParallelLoop>,
}

impl<'ast> Visitor<'ast> for Loops<'_, '_> {
    fn visit_function(&mut self, _function: &'ast Function) {}

    fn visit_statement(&mut self, statement: &'ast Statement) {
        if let Statement::ForEach {
            parallel: true,
            iterable,
            body,
            binding_span,
            span,
            ..
        } = statement
        {
            let mut accesses = Accesses {
                context: self.context,
                module: self.module,
                body: *span,
                iterable: iterable.span,
                binding: *binding_span,
                found: Vec::new(),
            };
            accesses.visit_block(body);
            let found = accesses.found;
            let rejected = conflicts(self.module, *span, &found);
            if rejected.is_empty() {
                let mut places = Vec::new();
                if !matches!(iterable.kind, ExpressionKind::Range { .. }) {
                    let name = self.module.source.slice(*binding_span).unwrap_or_default();
                    places.push((name.to_owned(), "element_of_iteration"));
                }
                let mut seen: Vec<(NodeKey, &[String])> = Vec::new();
                for access in found.iter().filter(|access| !access.own) {
                    let key = (access.local, access.fields.as_slice());
                    if seen.contains(&key) {
                        continue;
                    }
                    seen.push(key);
                    let written = found.iter().any(|other| {
                        other.local == access.local && other.fields == access.fields && other.write
                    });
                    let mut place = access.name.clone();
                    for field in &access.fields {
                        place.push('.');
                        place.push_str(field);
                    }
                    let rule = if written {
                        "written_at_index"
                    } else {
                        "read_by_every_iteration"
                    };
                    places.push((place, rule));
                }
                self.accepted.push(ParallelLoop {
                    range: self.module.source.range(*span),
                    places,
                });
            }
            self.diagnostics.extend(rejected);
        }
        walk_statement(self, statement);
    }
}

/// One use of a local's place in a loop body.
struct Access {
    local: NodeKey,
    name: String,
    /// Declared in the loop: the binding, a pattern's names or the body's
    /// locals. Only the loop binding's own writes matter.
    own: bool,
    /// The loop binding itself.
    binding: bool,
    /// The fields between the local and its first index: `t.position` in
    /// `t.position[i]`.
    fields: Vec<String>,
    /// The first index is the loop binding: `c[i]`.
    indexed: bool,
    write: bool,
    range: SourceRange,
    text: String,
}

struct Accesses<'c, 'a> {
    context: &'c Context<'a>,
    module: &'c ResolvedModule,
    body: Span,
    iterable: Span,
    binding: Span,
    found: Vec<Access>,
}

impl Accesses<'_, '_> {
    fn local(&self, expression: &Expression) -> Option<(NodeKey, String, SourceRange)> {
        if !matches!(expression.kind, ExpressionKind::Name(_)) {
            return None;
        }
        match self.context.references.get(&self.module.key(expression.id)) {
            Some(ReferenceTarget::Local {
                name,
                declaration,
                node,
            }) => Some((*node, name.clone(), declaration.clone())),
            _ => None,
        }
    }

    fn declared_in(&self, declaration: &SourceRange, span: Span) -> bool {
        declaration.path == self.module.source_path
            && span.start <= declaration.start_byte
            && declaration.start_byte < span.end
    }

    fn is_binding(&self, expression: &Expression) -> bool {
        self.local(expression)
            .is_some_and(|(_, _, declaration)| self.declared_in(&declaration, self.binding))
    }

    /// Records the place `expression` names, reading or writing it, and
    /// visits its indexes as reads.
    fn place<'ast>(&mut self, expression: &'ast Expression, write: bool) {
        // Peeled from the outside in; reversed below to run from the root.
        let mut steps: Vec<Result<&String, &'ast Expression>> = Vec::new();
        let mut root = expression;
        loop {
            match &root.kind {
                ExpressionKind::Field { value, name } => {
                    steps.push(Ok(name));
                    root = value;
                }
                ExpressionKind::Index { value, index } => {
                    steps.push(Err(index));
                    root = value;
                }
                ExpressionKind::Unary {
                    operator: UnaryOperator::Dereference,
                    operand,
                } => root = operand,
                _ => break,
            }
        }
        steps.reverse();
        for step in &steps {
            if let Err(index) = step {
                self.visit_expression(index);
            }
        }
        let Some((local, name, declaration)) = self.local(root) else {
            // A global's name, or a value such as a call's result.
            if !matches!(root.kind, ExpressionKind::Name(_)) {
                self.visit_expression(root);
            }
            return;
        };
        let fields = steps.iter().map_while(|step| step.ok().cloned()).collect();
        let indexed = steps
            .iter()
            .find_map(|step| step.err())
            .is_some_and(|index| self.is_binding(index));
        let own = self.declared_in(&declaration, self.body)
            && !self.declared_in(&declaration, self.iterable);
        let binding = self.declared_in(&declaration, self.binding);
        self.found.push(Access {
            local,
            name,
            own,
            binding,
            fields,
            indexed,
            write,
            range: self.module.source.range(expression.span),
            text: self
                .module
                .source
                .slice(expression.span)
                .unwrap_or_default()
                .to_owned(),
        });
    }

    /// Whether a call of `method` on `receiver` writes it: a `&mut Self`
    /// or `Self` receiver.
    fn writes_receiver(&self, receiver: &Expression, method: &str) -> bool {
        let key = self.module.key(receiver.id);
        let mode = self
            .context
            .types
            .bound_receivers
            .get(&key)
            .copied()
            .or_else(|| {
                let ty = named_type_key(self.context.expression_type(self.module.id, receiver))?;
                self.context
                    .receiver_modes
                    .get(&(ty.clone(), method.to_owned()))
                    .copied()
            });
        matches!(mode, Some(ReceiverMode::Mutable | ReceiverMode::Consume))
    }
}

impl<'ast> Visitor<'ast> for Accesses<'_, '_> {
    fn visit_function(&mut self, _function: &'ast Function) {}

    fn visit_statement(&mut self, statement: &'ast Statement) {
        match statement {
            Statement::Assignment { target, value, .. }
            | Statement::CompoundAssignment { target, value, .. } => {
                self.place(target, true);
                self.visit_expression(value);
            }
            Statement::Binding(binding) if binding.mode == BindingMode::MutableBorrow => {
                self.place(&binding.value, true);
            }
            Statement::ForC(statement) => {
                self.visit_expression(&statement.binding.value);
                self.visit_expression(&statement.condition);
                self.place(&statement.update_target, true);
                self.visit_expression(&statement.update_value);
                self.visit_block(&statement.body);
            }
            _ => walk_statement(self, statement),
        }
    }

    fn visit_expression(&mut self, expression: &'ast Expression) {
        match &expression.kind {
            ExpressionKind::Name(_)
            | ExpressionKind::Field { .. }
            | ExpressionKind::Index { .. }
            | ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                ..
            } => self.place(expression, false),
            ExpressionKind::Unary {
                operator: UnaryOperator::BorrowMutable,
                operand,
            } => self.place(operand, true),
            ExpressionKind::Unary {
                operator: UnaryOperator::BorrowShared,
                operand,
            } => self.place(operand, false),
            ExpressionKind::Call { callee, arguments } => {
                match &callee.kind {
                    // A method call `x.m(…)`: its receiver is a place.
                    ExpressionKind::Field { value, name }
                        if self.local(value).is_some()
                            || !matches!(value.kind, ExpressionKind::Name(_)) =>
                    {
                        let write = self.writes_receiver(value, name);
                        self.place(value, write);
                    }
                    _ => self.visit_expression(callee),
                }
                for argument in arguments {
                    self.visit_expression(argument);
                }
            }
            _ => walk_expression(self, expression),
        }
    }
}

/// The diagnostics of one loop's accesses: per outer local, O0021 for a
/// write every iteration makes, else O0020 for an access beside a write
/// at `c[i]` that may reach another iteration's element.
fn conflicts(module: &ResolvedModule, loop_span: Span, found: &[Access]) -> Vec<Diagnostic> {
    let binding_written = found.iter().find(|access| access.binding && access.write);
    let repair = keep_in_order(module, loop_span);
    let mut diagnostics = Vec::new();
    let mut seen: Vec<NodeKey> = Vec::new();
    for access in found.iter().filter(|access| !access.own) {
        if seen.contains(&access.local) {
            continue;
        }
        let uses: Vec<&Access> = found
            .iter()
            .filter(|other| other.local == access.local)
            .collect();
        let shared = uses
            .iter()
            .find(|other| other.write && !(other.indexed && binding_written.is_none()));
        if let Some(write) = shared {
            seen.push(access.local);
            let message = match binding_written {
                Some(index) if write.indexed => format!(
                    "`{}` writes the same element from many iterations of a `parallel for`: `{}` is assigned in the body, so iterations no longer each own one index; keep the loop index unchanged, or run the loop in order",
                    write.text, index.name
                ),
                _ => format!(
                    "`{}` is written by every iteration of a `parallel for`, and they run at once; write an outer collection only at the loop index (`c[i] = …`), split it with `Slice.chunksMut` (02 §07.04), or give each iteration its own element and combine them after the loop",
                    write.name
                ),
            };
            let mut diagnostic = Diagnostic::error("O0021", message, write.range.clone());
            diagnostic.repairs.push(repair.clone());
            diagnostics.push(diagnostic);
            continue;
        }
        let overlapping = uses.iter().filter(|write| write.write).find_map(|write| {
            uses.iter()
                .find(|other| {
                    !(other.indexed && other.fields == write.fields)
                        && (other.fields.starts_with(&write.fields)
                            || write.fields.starts_with(&other.fields))
                })
                .map(|other| (write, other))
        });
        if let Some((write, other)) = overlapping {
            seen.push(access.local);
            let mut diagnostic = Diagnostic::error(
                "O0020",
                format!(
                    "`{}` may reach an element another iteration of a `parallel for` writes at `{}`; beside that write, reach `{}` only at the loop index, or run the loop in order",
                    other.text, write.text, write.name
                ),
                other.range.clone(),
            );
            diagnostic.related.push(RelatedLocation {
                message: format!("each iteration writes `{}` here", write.text),
                range: write.range.clone(),
            });
            diagnostic.repairs.push(repair.clone());
            diagnostics.push(diagnostic);
        }
    }
    diagnostics
}

/// Deletes `parallel ` before `for`: the loop runs in order.
fn keep_in_order(module: &ResolvedModule, loop_span: Span) -> Repair {
    let text = module.source.slice(loop_span).unwrap_or_default();
    let keyword = text.find("for").unwrap_or(0) as u32;
    Repair {
        label: "run the loop in order".to_owned(),
        certainty: RepairCertainty::Suggested,
        edits: vec![TextEdit {
            range: module.source.range(Span {
                start: loop_span.start,
                end: loop_span.start + keyword,
            }),
            replacement: String::new(),
        }],
    }
}
