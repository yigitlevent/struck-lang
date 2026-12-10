//! A sequence whose steps' functions have effects may not leave the
//! function that writes the steps (03 §09.04.04, rule 5): `Sequence<T>`
//! doesn't name its steps, so a consumer elsewhere couldn't see them.

use super::calls::{classify_callee, collect_block_calls, CallSite, Callee};
use super::{listed, Analysis};
use crate::ast::{
    walk_expression, walk_statement, BinaryOperator, Block, Expression, ExpressionKind,
    RecordInitializer, Statement, Visitor,
};
use crate::diagnostic::{Diagnostic, RelatedLocation};
use crate::effect::{Effect, EffectSet};
use crate::ownership::named_type_key;
use crate::project::PRELUDE_MODULE;
use crate::resolver::{ModuleId, ResolvedModule, SymbolKey};
use crate::source::Span;
use std::collections::BTreeSet;

/// A `Sequence` step written with a function whose effects go beyond
/// `panic`.
struct Step {
    span: Span,
    name: String,
    effects: EffectSet,
}

impl Analysis<'_, '_> {
    /// O0023 for each place in `body` where a sequence with an effectful
    /// step leaves `function_name`.
    pub(super) fn check_escaping_sequences(
        &self,
        module: &ResolvedModule,
        function_name: &str,
        body: &Block,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let steps = self.effectful_steps(module.id, body);
        if steps.is_empty() {
            return;
        }
        let mut escapes = Escapes {
            analysis: self,
            module,
            steps: &steps,
            scopes: Vec::new(),
            diagnostics,
        };
        escapes.function(function_name.to_owned(), body);
    }

    fn effectful_steps(&self, module: ModuleId, body: &Block) -> Vec<Step> {
        let mut calls = Vec::new();
        collect_block_calls(body, &mut calls);
        calls
            .iter()
            .filter_map(|call| {
                let Callee::Known(key) = classify_callee(self.context, module, call, &self.nested)
                else {
                    return None;
                };
                if !is_sequence_operation(&key) {
                    return None;
                }
                let arguments = self.call_arguments(module, &key, call);
                let (mut effects, _) = self.instantiation_calls(&key, &arguments);
                effects.remove(Effect::Panic);
                (!effects.is_empty()).then(|| Step {
                    span: call.span(),
                    name: key.name.clone(),
                    effects,
                })
            })
            .collect()
    }
}

/// Whether `key` is a prelude operation of `Sequence`: a step or a consumer.
fn is_sequence_operation(key: &SymbolKey) -> bool {
    key.module == [PRELUDE_MODULE]
        && key
            .split_member()
            .is_some_and(|(owner, _)| owner == "Sequence")
}

struct Escapes<'v, 'c, 'a> {
    analysis: &'v Analysis<'c, 'a>,
    module: &'v ResolvedModule,
    steps: &'v [Step],
    /// Each function being walked, innermost last, with the locals that
    /// hold an effectful sequence.
    scopes: Vec<(String, BTreeSet<String>)>,
    diagnostics: &'v mut Vec<Diagnostic>,
}

impl Escapes<'_, '_, '_> {
    /// The steps an effectful sequence `expression` holds, if it is one.
    fn steps_of(&self, expression: &Expression) -> Vec<&Step> {
        let is_sequence = named_type_key(
            self.analysis
                .context
                .expression_type(self.module.id, expression),
        )
        .is_some_and(|key| key.module == [PRELUDE_MODULE] && key.name == "Sequence");
        if !is_sequence {
            return Vec::new();
        }
        let span = expression.span;
        let mut found: Vec<&Step> = self
            .steps
            .iter()
            .filter(|step| span.start <= step.span.start && step.span.end <= span.end)
            .collect();
        if found.is_empty() {
            let mut names = Names(&self.scopes, false);
            names.visit_expression(expression);
            if names.1 {
                found.extend(self.steps.iter());
            }
        }
        found
    }

    /// O0023 when `expression` is an effectful sequence; `how` says where it
    /// goes.
    fn leaves(&mut self, expression: &Expression, how: &str) {
        let steps = self.steps_of(expression);
        if steps.is_empty() {
            return;
        }
        let effects: EffectSet = steps.iter().flat_map(|step| step.effects.iter()).collect();
        let function = &self.scopes.last().expect("a function").0;
        let mut diagnostic = Diagnostic::error(
            "O0023",
            format!(
                "this sequence {how}, but its steps have effects ({}) that count in `{function}`",
                listed(&effects)
            ),
            self.module.source.range(expression.span),
        );
        for step in steps {
            diagnostic.related.push(RelatedLocation {
                message: format!("`{}` has {}", step.name, listed(&step.effects)),
                range: self.module.source.range(step.span),
            });
        }
        self.diagnostics.push(diagnostic);
    }

    fn mark(&mut self, name: &str) {
        self.scopes
            .last_mut()
            .expect("a function")
            .1
            .insert(name.to_owned());
    }

    /// An argument passed to the callee of `call`: allowed only into a
    /// `Sequence` step or consumer.
    fn passed(&mut self, call: CallSite, argument: &Expression) {
        let callee = classify_callee(
            self.analysis.context,
            self.module.id,
            &call,
            &self.analysis.nested,
        );
        if matches!(&callee, Callee::Known(key) if is_sequence_operation(key)) {
            return;
        }
        self.leaves(
            argument,
            "is passed to a function other than a `Sequence` operation",
        );
    }
}

impl<'e> Visitor<'e> for Escapes<'_, '_, '_> {
    fn visit_statement(&mut self, statement: &'e Statement) {
        match statement {
            Statement::Binding(binding) => {
                if !self.steps_of(&binding.value).is_empty() {
                    self.mark(&binding.name);
                }
            }
            Statement::Assignment { target, value, .. } => match &target.kind {
                ExpressionKind::Name(name) if !self.steps_of(value).is_empty() => self.mark(name),
                ExpressionKind::Field { .. } => self.leaves(value, "is stored in a field"),
                _ => {}
            },
            Statement::Return {
                value: Some(value), ..
            } => self.leaves(value, "is returned"),
            // A nested function is a function of its own.
            Statement::Function(function) => {
                if let Some(body) = &function.body {
                    self.function(function.name.clone(), body);
                }
                return;
            }
            _ => {}
        }
        walk_statement(self, statement);
    }

    fn visit_expression(&mut self, expression: &'e Expression) {
        match &expression.kind {
            ExpressionKind::Call { arguments, .. } => {
                for argument in arguments {
                    self.passed(CallSite::Call(expression), argument);
                }
            }
            ExpressionKind::Binary {
                operator: BinaryOperator::Pipeline,
                left,
                right,
            } => {
                let call = match right.kind {
                    ExpressionKind::Call { .. } => CallSite::Call(right),
                    _ => CallSite::Stage {
                        callee: right,
                        span: expression.span,
                    },
                };
                self.passed(call, left);
            }
            ExpressionKind::Record { fields, .. } => {
                for field in fields {
                    if let RecordInitializer::Field { value, .. } = field {
                        self.leaves(value, "is stored in a field");
                    }
                }
            }
            ExpressionKind::Lambda { body, .. } => {
                if self.names_effectful_local_in_block(body) {
                    self.leaves_by_capture(expression);
                }
                let name = format!("{} (a closure)", self.scopes.last().expect("a function").0);
                self.function(name, body);
                return;
            }
            _ => {}
        }
        walk_expression(self, expression);
    }
}

/// Whether a walked expression names a local of `.0` that holds an
/// effectful sequence.
struct Names<'s>(&'s [(String, BTreeSet<String>)], bool);
impl Visitor<'_> for Names<'_> {
    fn visit_expression(&mut self, expression: &Expression) {
        if let ExpressionKind::Name(name) = &expression.kind {
            self.1 |= self.0.iter().any(|(_, locals)| locals.contains(name));
        }
        walk_expression(self, expression);
    }
}

impl Escapes<'_, '_, '_> {
    fn names_effectful_local_in_block(&self, body: &Block) -> bool {
        let mut names = Names(&self.scopes, false);
        names.visit_block(body);
        names.1
    }

    /// Walks `body` as the body of the function `name`: what it returns
    /// leaves it.
    fn function(&mut self, name: String, body: &Block) {
        self.scopes.push((name, BTreeSet::new()));
        self.visit_block(body);
        if let Some(tail) = &body.tail {
            self.leaves(tail, "is returned");
        }
        self.scopes.pop();
    }

    /// O0023 at a closure that captures a local holding an effectful
    /// sequence.
    fn leaves_by_capture(&mut self, lambda: &Expression) {
        let effects: EffectSet = self
            .steps
            .iter()
            .flat_map(|step| step.effects.iter())
            .collect();
        let function = &self.scopes.last().expect("a function").0;
        let mut diagnostic = Diagnostic::error(
            "O0023",
            format!(
                "this closure captures a sequence whose steps have effects ({}) that count in `{function}`",
                listed(&effects)
            ),
            self.module.source.range(lambda.span),
        );
        for step in self.steps {
            diagnostic.related.push(RelatedLocation {
                message: format!("`{}` has {}", step.name, listed(&step.effects)),
                range: self.module.source.range(step.span),
            });
        }
        self.diagnostics.push(diagnostic);
    }
}
