//! Guaranteed fusion (03 §09.04). A chain of `map`,
//! `filter`, `zip` and `enumerate` steps that ends in a consumer or a `for`
//! loop runs as one pass with no intermediate collection when its steps and
//! the destruction of what it drops have no effect but `alloc` and `panic`,
//! and no intermediate is bound to a name. A step's function has its
//! computed effects (03 §09.03.05); one passed for an unstated bound has
//! the caller's, so the chain is unfused. The decision reads only the
//! source: a fused step doesn't build an intermediate, and an unfused
//! chain gets the W0001 lint.

use super::*;
use crate::ast::UnaryOperator;
use crate::diagnostic::Severity;
use crate::typecheck::chains::{self, Stage};

/// One chain of transformation steps and what ends it, for SAI and the
/// interpreter.
#[derive(Clone, Debug)]
pub struct Pipeline {
    /// The whole chain, through its consumer; a bound intermediate's
    /// chain is its initializer.
    pub range: SourceRange,
    /// The expression that ends the chain: the consumer stage, or the
    /// `for` loop's iterable.
    pub root: NodeKey,
    /// The steps, first to last: `Slice.map`.
    pub steps: Vec<String>,
    /// `Vec.sum`, or `for`.
    pub consumer: String,
    pub fused: bool,
    /// Why the chain isn't fused.
    pub reason: Option<String>,
}

/// Every chain in the project's code, with the step calls that fuse.
pub(super) struct Fusion {
    pub(super) pipelines: Vec<Pipeline>,
    pub(super) fused_calls: BTreeSet<(ModuleId, u32, u32)>,
    pub(super) diagnostics: Vec<Diagnostic>,
}

/// What ends a chain in a body.
enum End<'a> {
    Consumer(Stage<'a>),
    For(&'a Expression),
}

/// Finds the ends of chains and every `let` binding in a body.
struct Ends<'a> {
    ends: Vec<End<'a>>,
    bindings: BTreeMap<NodeId, (&'a str, &'a Expression)>,
}

impl<'a> Visitor<'a> for Ends<'a> {
    fn visit_statement(&mut self, statement: &'a Statement) {
        match statement {
            Statement::Binding(binding) if binding.mode == BindingMode::Value => {
                self.bindings
                    .insert(binding.id, (binding.name.as_str(), &binding.value));
            }
            Statement::ForEach { iterable, .. }
                if chains::stage(iterable).is_some_and(|stage| stage.is_step()) =>
            {
                self.ends.push(End::For(iterable));
            }
            _ => {}
        }
        walk_statement(self, statement);
    }

    fn visit_expression(&mut self, expression: &'a Expression) {
        if let Some(stage) = chains::stage(expression).filter(Stage::is_consumer) {
            self.ends.push(End::Consumer(stage));
        }
        walk_expression(self, expression);
    }
}

impl Analysis<'_, '_> {
    /// Decides every chain in the project's code (03 §09.04).
    pub(super) fn fusion(&self) -> Fusion {
        let context = self.context;
        let mut fusion = Fusion {
            pipelines: Vec::new(),
            fused_calls: BTreeSet::new(),
            diagnostics: Vec::new(),
        };
        for module in &context.project.modules {
            if module.kind != ModuleKind::Code
                || module.module_path == [PRELUDE_MODULE]
                || context.types.broken.file(&module.source_path)
            {
                continue;
            }
            for member in members(context, module) {
                let Some(body) = &member.function.body else {
                    continue;
                };
                if context.skips(module.id, member.function.span.start) {
                    continue;
                }
                let mut found = Ends {
                    ends: Vec::new(),
                    bindings: BTreeMap::new(),
                };
                found.visit_block(body);
                for end in &found.ends {
                    self.decide(module, end, &found.bindings, &mut fusion);
                }
            }
        }
        fusion.pipelines.sort_by_key(|pipeline| {
            (
                pipeline.range.path.clone(),
                pipeline.range.start_byte,
                pipeline.range.end_byte,
            )
        });
        fusion.pipelines.dedup_by_key(|pipeline| pipeline.root);
        // A bound intermediate read by several consumers is one warning.
        fusion.diagnostics.sort_by_key(|diagnostic| {
            (
                diagnostic.primary.path.clone(),
                diagnostic.primary.start_byte,
                diagnostic.primary.end_byte,
            )
        });
        fusion
            .diagnostics
            .dedup_by(|a, b| a.primary == b.primary && a.message == b.message);
        fusion
    }

    fn decide(
        &self,
        module: &ResolvedModule,
        end: &End,
        bindings: &BTreeMap<NodeId, (&str, &Expression)>,
        fusion: &mut Fusion,
    ) {
        let module_id = module.id;
        let (expression, consumer, mut steps) = match end {
            End::Consumer(stage) => (
                stage.expression,
                stage.name(),
                chains::steps_of(stage.source),
            ),
            End::For(iterable) => (*iterable, "for".to_owned(), chains::steps_of(iterable)),
        };
        // The innermost source: a name bound to a step is a materialized
        // intermediate (condition 3).
        let source = match (steps.last(), end) {
            (Some(first), _) => first.source,
            (None, End::Consumer(stage)) => stage.source,
            (None, End::For(_)) => return,
        };
        self.bound_intermediate(module, source, &consumer, bindings, fusion);
        if steps.is_empty() {
            return;
        }
        steps.reverse();
        let mut dropping: Vec<(String, &Expression)> = Vec::new();
        let mut stages: Vec<&Stage> = steps.iter().collect();
        if let End::Consumer(stage) = end {
            stages.push(stage);
        }
        for stage in &stages {
            // A `Vec` stage that destroys elements it doesn't pass on.
            let drops = crate::project::known(stage.namespace, stage.operation)
                .is_some_and(|known| known.drops_elements);
            if stage.namespace == "Vec" && drops {
                dropping.push((stage.name(), stage.source));
                if stage.operation == "zip" {
                    dropping.extend(stage.arguments.iter().map(|other| (stage.name(), *other)));
                }
            }
        }
        // A consumer that stops early destroys the elements it never
        // reached: the source's, when the first step consumes it.
        let stops_early = match end {
            End::Consumer(stage) => crate::project::known(stage.namespace, stage.operation)
                .is_some_and(|known| known.stops_early),
            End::For(_) => true,
        };
        if stops_early && steps[0].namespace == "Vec" {
            dropping.push((consumer.clone(), steps[0].source));
        }
        // A `for` may also leave with elements its chain built and the
        // loop never reached: unfused, those are destroyed too.
        if let End::For(iterable) = end {
            dropping.push((consumer.clone(), iterable));
        }
        let summed = match end {
            End::Consumer(stage) => self.sum_reason(module_id, stage),
            End::For(_) => None,
        };
        let reason = summed
            .or_else(|| {
                stages
                    .iter()
                    .find_map(|stage| self.callback_reason(module_id, stage))
            })
            .or_else(|| {
                dropping
                    .iter()
                    .find_map(|(stage, source)| self.drop_reason(module_id, stage, source))
            });
        let fused = reason.is_none();
        if fused {
            for step in &steps {
                fusion
                    .fused_calls
                    .insert((module_id, step.call.span.start, step.call.span.end));
            }
        }
        let range = module.source.range(expression.span);
        if let Some(reason) = &reason {
            fusion.diagnostics.push(lint(range.clone(), reason));
        }
        fusion.pipelines.push(Pipeline {
            range,
            root: self.context.key(module_id, expression.id),
            steps: steps.iter().map(Stage::name).collect(),
            consumer,
            fused,
            reason,
        });
    }

    /// Records the chain behind `source` when it names a local bound to a
    /// step: that intermediate is built in full.
    fn bound_intermediate(
        &self,
        module: &ResolvedModule,
        source: &Expression,
        consumer: &str,
        bindings: &BTreeMap<NodeId, (&str, &Expression)>,
        fusion: &mut Fusion,
    ) {
        let module_id = module.id;
        let mut named = source;
        while let ExpressionKind::Unary {
            operator: UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable,
            operand,
        } = &named.kind
        {
            named = operand;
        }
        if !matches!(named.kind, ExpressionKind::Name(_)) {
            return;
        }
        let Some(ReferenceTarget::Local { node, .. }) = self
            .context
            .references
            .get(&self.context.key(module_id, named.id))
        else {
            return;
        };
        let Some((name, value)) = bindings
            .iter()
            .find(|(id, _)| self.context.key(module_id, **id) == *node)
            .map(|(_, binding)| *binding)
        else {
            return;
        };
        let Some(last) = chains::stage(value).filter(Stage::is_step) else {
            return;
        };
        let mut steps: Vec<String> = chains::steps_of(value).iter().map(Stage::name).collect();
        steps.reverse();
        let reason = format!(
            "`{name}` holds the result of `{}`, so it is built in full before `{consumer}` reads it",
            last.name()
        );
        let range = module.source.range(value.span);
        fusion.diagnostics.push(lint(range.clone(), &reason));
        fusion.pipelines.push(Pipeline {
            range,
            root: self.context.key(module_id, value.id),
            steps,
            consumer: consumer.to_owned(),
            fused: false,
            reason: Some(reason),
        });
    }

    /// Why the function `stage` is given breaks fusion: it has an effect
    /// other than `alloc` or `panic` (03 §09.04.02 condition 2), or it is
    /// the function passed for an unstated bound, which the caller picks.
    fn callback_reason(&self, module_id: ModuleId, stage: &Stage) -> Option<String> {
        let name = stage.name();
        for argument in &stage.arguments {
            let ty = referent(self.context.expression_type(module_id, argument));
            if let Some(Type::Parameter {
                node,
                name: parameter,
                ..
            }) = ty
            {
                if let Some(None) = self.fn_bounds.get(node) {
                    return Some(format!(
                        "`{name}`'s function is the one passed for `{parameter}`, and its effects depend on the caller"
                    ));
                }
            }
            let Some(mut effects) = self.value_effects(module_id, argument) else {
                continue;
            };
            effects.remove(Effect::Panic);
            effects.remove(Effect::Alloc);
            if !effects.is_empty() {
                return Some(format!(
                    "`{name}`'s function has `{}`, which must run in the order written",
                    listed(&effects)
                ));
            }
        }
        None
    }

    /// Why the consumer `stage` takes its elements built: a `sum` of a type
    /// that isn't a number calls the type's `sum` on a slice
    /// (02 §07.06.07).
    fn sum_reason(&self, module_id: ModuleId, stage: &Stage) -> Option<String> {
        if stage.operation != "sum" || stage.namespace == "Sequence" {
            return None;
        }
        let ty = self.context.expression_type(module_id, stage.expression)?;
        let number = match ty {
            Type::Error | Type::Variable(_) => true,
            Type::Parameter { bounds, .. } => bounds
                .iter()
                .any(|bound| crate::typecheck::NUMBER_BOUNDS.contains(&bound.as_str())),
            _ => crate::typecheck::is_numeric(ty),
        };
        let shown = crate::typecheck::display_type(ty);
        (!number).then(|| {
            format!(
                "`{}` of `{shown}` calls `{shown}.sum` on a slice, so the elements are built first",
                stage.name()
            )
        })
    }

    /// Why `stage` dropping the elements of `source` breaks fusion: their
    /// destructor has an effect other than `panic`, or isn't known.
    fn drop_reason(&self, module_id: ModuleId, stage: &str, source: &Expression) -> Option<String> {
        let ty = match referent(self.context.expression_type(module_id, source)) {
            Some(Type::Named(key, arguments)) if key.name == "Vec" => arguments.first()?,
            _ => return None,
        };
        let mut set = DropSet::default();
        self.type_drops(ty, &mut set, &mut Vec::new());
        let shown = crate::typecheck::display_type(ty);
        if !set.parameters.is_empty() || !set.projections.is_empty() {
            return Some(format!(
                "`{stage}` drops `{shown}` elements, and what that runs depends on the type passed for a type parameter"
            ));
        }
        let mut effects = set.effects;
        for ty in &set.destructors {
            effects.extend(self.function_effects(&drop_method(ty)));
        }
        effects.remove(Effect::Panic);
        effects.remove(Effect::Alloc);
        (!effects.is_empty()).then(|| {
            format!(
                "`{stage}` drops `{shown}` elements, and dropping one has `{}`",
                listed(&effects)
            )
        })
    }
}

fn lint(range: SourceRange, reason: &str) -> Diagnostic {
    let mut diagnostic = Diagnostic::error(
        "W0001",
        format!("this pipeline builds an intermediate collection: {reason}"),
        range,
    );
    diagnostic.severity = Severity::Warning;
    diagnostic
}
