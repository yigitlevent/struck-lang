//! The effects pass: computed effects (03 §09.03) and guaranteed fusion
//! (03 §09.04, [`fusion`]). The driver runs it after the ownership pass,
//! with the shared [`Lookups`](crate::ownership::Lookups) and the values
//! each function drops ([`Drops`]), which the ownership pass finds: a drop
//! runs a destructor, and a destructor has effects.
//!
//! Every function with a body has the effects of that body, computed
//! bottom-up with a union fixpoint over the whole project, so recursion is
//! solved. `@effects` on a body is W0006; it is written where there is no
//! body to read: a trait method, an `Fn` bound, a function type, an
//! `extern` item and a compiler-implemented prelude operation (03 §09.03.01
//! "Where `@effects` is written"). A trait's default body is checked
//! against its stated set (O0014).
//!
//! The sources are a call's effects, `unsafe` for a foreign call or foreign
//! data, `alloc` for `Box.new`, and a function value's effects where it is
//! taken. A lambda's body counts where the closure is called, not where
//! it is written. A function passed for an `Fn` bound counts at the call
//! that passes it. A call through a `dyn Fn`, a trait bound or a
//! `dyn Trait` has the effects that the type or trait method states. The
//! places that limit effects check them: a destructor (O0008), a stated
//! `Fn` bound (O0016), a `dyn Fn` (O0017), a trait impl's method (O0018),
//! a `dyn`'s drop (O0019), and a sequence with effectful steps leaving its
//! function (O0023, [`sequences`]).

mod drops;
mod generics;
mod members;
mod sources;
mod values;

use members::{contents, foreign_items};
/// A generic call's module_id, span, function name and type arguments.
type Instantiation = (ModuleId, Span, String, Vec<(NodeKey, Type)>);

use crate::ast::{
    walk_expression, walk_statement, BinaryOperator, BindingMode, DeclarationKind, Effects,
    Expression, ExpressionKind, Function, NodeId, Statement, Visitor,
};
use crate::diagnostic::{Diagnostic, RelatedLocation, Repair, RepairCertainty, TextEdit};
use crate::effect::{Effect, EffectSet};
use crate::ownership::{without_turbofish, Dropped, Drops, Lookups as Context};
use crate::project::{ModuleKind, PRELUDE_MODULE};
use crate::resolver::{
    ModuleId, NodeKey, ReferenceTarget, ResolvedModule, ResolvedProject, SymbolKey, SymbolKind,
};
use crate::source::{SourceRange, Span};
use crate::typecheck::Type;
use calls::{is_destructor, nested_function_declarations};
use std::collections::{BTreeMap, BTreeSet};

mod calls;
mod chains;
mod fusion;
mod sequences;
mod threads;
pub use fusion::Pipeline;
pub use threads::ThreadSiteCall;

/// A function or method with its key, and whether it is generic.
struct Member<'a> {
    key: SymbolKey,
    function: &'a Function,
    generic: bool,
    /// The trait an `impl Trait for Type` method implements.
    trait_key: Option<SymbolKey>,
    /// A trait's default body, keyed as the trait's member.
    default: bool,
}

/// A closure whose effects happen where it is called: a lambda, or a
/// partial application `f($, 1)`.
struct Closure<'a> {
    module_id: ModuleId,
    expression: &'a Expression,
}

/// What the analysis knows about declarations and computed bodies.
struct Analysis<'c, 'a> {
    context: &'c Context<'a>,
    nested: BTreeSet<NodeKey>,
    declared: BTreeMap<SymbolKey, EffectSet>,
    foreign: BTreeSet<SymbolKey>,
    /// Generic functions and methods, from their bodies.
    computed: BTreeMap<SymbolKey, EffectSet>,
    /// Non-generic functions and methods whose body may panic. `panic` is
    /// never required, so no declaration states it; a call adds it from
    /// here, or a caller of a panicking function would be reported pure.
    panics: BTreeSet<SymbolKey>,
    /// Lambdas and partial applications, keyed by the expression.
    closures: BTreeMap<NodeKey, EffectSet>,
    /// The `@effects` of each type parameter's `Fn` bound, `None` where
    /// the bound states none and so takes any function.
    fn_bounds: BTreeMap<NodeKey, Option<EffectSet>>,
    /// The traits each type parameter is bounded by.
    trait_bounds: BTreeMap<NodeKey, Vec<SymbolKey>>,
    /// Each trait's methods with their declared effects.
    trait_methods: BTreeMap<SymbolKey, BTreeMap<String, EffectSet>>,
    /// Each member's body, to name the chain of calls in O0008.
    bodies: BTreeMap<SymbolKey, (ModuleId, &'a Function)>,
    /// The declaration of each member that writes its parameter types (a
    /// method's `.srd` signature), with its module and whether every
    /// parameter is typed. Filled once: [`Analysis::signature`] is asked at
    /// every call that passes a `dyn` value.
    signatures: BTreeMap<SymbolKey, (ModuleId, &'a Function, bool)>,
    /// Immutable `let` bindings with their initializers, so a function
    /// value stored in a local keeps its effects.
    bindings: BTreeMap<NodeKey, (ModuleId, &'a Expression)>,
    /// Each lambda and partial application, for chains and for the drops
    /// inside a lambda's body.
    lambdas: BTreeMap<NodeKey, (ModuleId, &'a Expression)>,
    /// The values each function drops, where.
    drops: &'c BTreeMap<NodeKey, Vec<(Dropped, SourceRange)>>,
    /// The drops inside each lambda's body, by the innermost lambda around
    /// each: a lambda's drops count where it is called. Found once
    /// ([`Analysis::index_drops`]), because the solver asks on every round.
    lambda_drops: BTreeMap<NodeKey, Vec<&'c (Dropped, SourceRange)>>,
    /// Each function's drops that are in no lambda.
    outside_drops: BTreeMap<NodeKey, Vec<&'c (Dropped, SourceRange)>>,
    /// Each record and union: its type parameters and the types of its
    /// fields, every variant's included, to find what dropping one runs.
    contents: BTreeMap<SymbolKey, members::Contents>,
    /// The type parameters each generic function or method may drop a
    /// value of: a call adds the drops of the types passed for them.
    parameter_drops: BTreeMap<SymbolKey, BTreeSet<NodeKey>>,
    /// The derived methods already gathered by the outermost
    /// [`Analysis::derived_effects`] call, so a part shared by many fields is
    /// gathered once (01 §05.04.07). Emptied when that call returns: a
    /// written method's effects may grow on the solver's next round.
    derived_gathered: std::cell::RefCell<BTreeMap<SymbolKey, EffectSet>>,
    /// The same for each lambda and partial application.
    closure_parameter_drops: BTreeMap<NodeKey, BTreeSet<NodeKey>>,
    /// The associated types of type parameters, as `S.Item`, each generic
    /// function or method may drop a value of (01 §05.06).
    projection_drops: BTreeMap<SymbolKey, BTreeSet<Type>>,
    /// The same for each lambda and partial application.
    closure_projection_drops: BTreeMap<NodeKey, BTreeSet<Type>>,
    /// The type parameters each generic function or method calls through
    /// an `Fn` or trait bound. A bound's stated set never holds `panic`, so
    /// a call adds `panic` when the type passed for one may panic.
    parameter_calls: BTreeMap<SymbolKey, BTreeSet<NodeKey>>,
    closure_parameter_calls: BTreeMap<NodeKey, BTreeSet<NodeKey>>,
    /// The drop effects a type parameter's type may have, because one of
    /// its values becomes an owned `dyn` stating them:
    /// a call checks the type passed for it.
    parameter_dyn_effects: BTreeMap<NodeKey, EffectSet>,
    /// The same for an associated type of a type parameter, `S.Item`
    /// (01 §05.06), checked where `S` is instantiated.
    projection_dyn_effects: BTreeMap<Type, EffectSet>,
    /// The step calls of fused chains, by module_id and span: they build no
    /// collection, so they don't allocate (03 §09.04).
    fused_calls: BTreeSet<(ModuleId, u32, u32)>,
}

/// What dropping a value runs: the types whose destructor runs, and the
/// type parameters whose drop depends on the type passed for them.
#[derive(Default)]
struct DropSet {
    destructors: BTreeSet<SymbolKey>,
    parameters: BTreeSet<NodeKey>,
    /// The associated types of type parameters it drops, as `S.Item`
    /// (01 §05.06): what that runs is the instantiated type's drop.
    projections: BTreeSet<Type>,
    /// The drop effects the `dyn` types it holds state (03 §09.03).
    effects: EffectSet,
    /// The named types already walked into this set: walking one again adds
    /// nothing, so a part shared by many fields is walked once.
    walked: BTreeSet<Type>,
}

/// The effects analysis's results: its diagnostics, and each function's
/// known effects for `symbol.inspect` (absent when they aren't known).
/// Where a function's body gets one of its effects: the first call, drop
/// or use in it that brings the effect (03 §09.03.02).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EffectCause {
    pub effect: Effect,
    /// `calls \`print\``, `drops a \`File\``.
    pub what: String,
    pub range: SourceRange,
}

pub(crate) struct EffectsResult {
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) known: BTreeMap<SymbolKey, EffectSet>,
    /// For each function in `known` whose set a body computed, the cause
    /// of each of its effects.
    pub(crate) causes: BTreeMap<SymbolKey, Vec<EffectCause>>,
    /// The functions in `known` whose set the pass computed from a body;
    /// the rest have the set an `@effects` states (03 §09.03.01).
    pub(crate) computed: BTreeSet<SymbolKey>,
    /// Each lambda's and partial application's effects, where known;
    /// `symbol.inspect` shows the lambdas'.
    pub(crate) closures: BTreeMap<NodeKey, EffectSet>,
    /// Every transformation chain and whether it fuses (03 §09.04).
    pub(crate) pipelines: Vec<Pipeline>,
    /// The calls that start a thread or take a lock (03 §10.01).
    pub(crate) thread_sites: Vec<ThreadSiteCall>,
}

/// The effects a destructor may not have (02 §06.05).
const DESTRUCTOR_FORBIDDEN: [Effect; 2] = [Effect::Alloc, Effect::Block];

pub(crate) fn check_effects<'c, 'a>(context: &'c Context<'a>, drops: &'c Drops) -> EffectsResult {
    let project = context.project;
    let mut analysis = Analysis {
        context,
        nested: nested_function_declarations(project),
        declared: BTreeMap::new(),
        foreign: BTreeSet::new(),
        computed: BTreeMap::new(),
        panics: BTreeSet::new(),
        closures: BTreeMap::new(),
        fn_bounds: BTreeMap::new(),
        trait_bounds: BTreeMap::new(),
        trait_methods: BTreeMap::new(),
        bodies: BTreeMap::new(),
        signatures: BTreeMap::new(),
        bindings: BTreeMap::new(),
        lambdas: BTreeMap::new(),
        drops,
        lambda_drops: BTreeMap::new(),
        outside_drops: BTreeMap::new(),
        contents: contents(context, project),
        parameter_drops: BTreeMap::new(),
        derived_gathered: std::cell::RefCell::default(),
        closure_parameter_drops: BTreeMap::new(),
        projection_drops: BTreeMap::new(),
        closure_projection_drops: BTreeMap::new(),
        parameter_calls: BTreeMap::new(),
        closure_parameter_calls: BTreeMap::new(),
        parameter_dyn_effects: BTreeMap::new(),
        projection_dyn_effects: BTreeMap::new(),
        fused_calls: BTreeSet::new(),
    };
    let mut generic_bodies: Vec<(SymbolKey, ModuleId, &Function)> = Vec::new();
    let mut plain_bodies: Vec<(SymbolKey, ModuleId, &Function)> = Vec::new();
    // Compiler-implemented operations: no computed set, but the element
    // drops of those that drop elements.
    let mut built_ins: Vec<(SymbolKey, ModuleId, &Function)> = Vec::new();
    let mut closures: Vec<Closure> = Vec::new();
    let mut bindings: Vec<(ModuleId, NodeId, &Expression)> = Vec::new();
    for module in &project.modules {
        for member in members(context, module) {
            // The first declaration with every parameter typed, else the
            // first one.
            let typed = member
                .function
                .parameters
                .iter()
                .all(|parameter| parameter.ty.is_some() || parameter.name == "this");
            match analysis.signatures.get(&member.key) {
                Some((_, _, true)) => {}
                Some(_) if !typed => {}
                _ => {
                    analysis
                        .signatures
                        .insert(member.key.clone(), (module.id, member.function, typed));
                }
            }
            if member.function.body.is_some() {
                analysis
                    .bodies
                    .entry(member.key.clone())
                    .or_insert((module.id, member.function));
            }
            // Every body's effects are computed (03 §09.03.01); a trait's
            // default body is checked against its signature instead. A
            // compiler-implemented operation's body is a placeholder: its
            // effects are the stated ones.
            let built_in = built_in(module, member.function);
            if built_in {
                built_ins.push((member.key.clone(), module.id, member.function));
            }
            if member.function.body.is_some() && !built_in {
                if member.default {
                    plain_bodies.push((member.key.clone(), module.id, member.function));
                } else {
                    generic_bodies.push((member.key.clone(), module.id, member.function));
                }
            }
            if !member.generic || built_in {
                analysis
                    .declared
                    .entry(member.key)
                    .or_default()
                    .extend(effect_set(member.function.effects.as_ref()));
            }
            if let Some(body) = &member.function.body {
                let mut found = Closures {
                    module_id: module.id,
                    found: &mut closures,
                    bindings: &mut bindings,
                };
                found.visit_block(body);
            }
        }
        for (key, effects) in foreign_items(module) {
            let set = match effects {
                Some(effects) => effect_set(Some(effects)),
                None => EffectSet::ALL,
            };
            analysis.declared.insert(key.clone(), set);
            analysis.foreign.insert(key);
        }
        analysis.collect_bounds(module);
    }
    let inherited = inherited_members(project);
    for (key, function) in &inherited {
        analysis
            .declared
            .entry(key.clone())
            .or_default()
            .extend(effect_set(function.effects.as_ref()));
    }
    for (module_id, id, value) in bindings {
        analysis
            .bindings
            .insert(context.key(module_id, id), (module_id, value));
    }
    for closure in &closures {
        analysis.lambdas.insert(
            context.key(closure.module_id, closure.expression.id),
            (closure.module_id, closure.expression),
        );
    }
    analysis.index_drops();
    analysis.solve(&generic_bodies, &plain_bodies, &built_ins, &closures);
    // Fusion reads destructor effects, which never hold `alloc` (O0008),
    // so solving again with fused steps exempt doesn't change it.
    let fusion = analysis.fusion();
    if !fusion.fused_calls.is_empty() {
        analysis.fused_calls = fusion.fused_calls;
        analysis.computed.clear();
        analysis.panics.clear();
        analysis.closures.clear();
        analysis.parameter_drops.clear();
        analysis.closure_parameter_drops.clear();
        analysis.projection_drops.clear();
        analysis.closure_projection_drops.clear();
        analysis.parameter_calls.clear();
        analysis.closure_parameter_calls.clear();
        analysis.solve(&generic_bodies, &plain_bodies, &built_ins, &closures);
    }
    analysis.solve_parameter_dyn_effects();
    let (uncertain, uncertain_closures) =
        analysis.reaches_skipped(&generic_bodies, &plain_bodies, &closures);

    let mut diagnostics = fusion.diagnostics;
    let mut known: BTreeMap<SymbolKey, EffectSet> = BTreeMap::new();
    let mut causes: BTreeMap<SymbolKey, Vec<EffectCause>> = BTreeMap::new();
    for module in &project.modules {
        if context.types.broken.file(&module.source_path) {
            continue;
        }
        for (key, _) in foreign_items(module) {
            let effects = analysis.function_effects(&key);
            known.insert(key, effects);
        }
        // A schema module's only bodies are its traits' defaults.
        let schema = module.kind != ModuleKind::Code;
        let module_id = module.id;
        for member in members(context, module) {
            if schema && !member.default {
                continue;
            }
            let Some(body) = &member.function.body else {
                continue;
            };
            if context.skips(module_id, member.function.span.start) {
                continue;
            }
            analysis.check_fn_bound_arguments(module, body, &mut diagnostics);
            analysis.check_escaping_sequences(module, &member.key.name, body, &mut diagnostics);
            if let Some(diagnostic) = analysis.check_trait_method(module, &member) {
                diagnostics.push(diagnostic);
            }
            let destructor = is_destructor(context, &member.key);
            if destructor {
                analysis.check_destructor(module, &member, &mut diagnostics);
            }
            if !member.default {
                // Dropping a `T` runs what the type passed for it runs, so
                // the set isn't known here: never report a false "pure".
                if analysis
                    .parameter_drops
                    .get(&member.key)
                    .is_none_or(BTreeSet::is_empty)
                    && analysis
                        .projection_drops
                        .get(&member.key)
                        .is_none_or(BTreeSet::is_empty)
                {
                    // A call through a bound may panic, whatever the call
                    // of the generic passes (12.6.5): never a false "pure".
                    let mut effects = analysis.function_effects(&member.key);
                    if analysis
                        .parameter_calls
                        .get(&member.key)
                        .is_some_and(|called| !called.is_empty())
                    {
                        effects.insert(Effect::Panic);
                    }
                    if !uncertain.contains(&member.key) {
                        let sources = analysis.body_sources(module_id, member.function);
                        let found = effect_causes(context.path(module_id), effects, &sources);
                        if !found.is_empty() {
                            causes.insert(member.key.clone(), found);
                        }
                        known.insert(member.key, effects);
                    }
                }
                continue;
            }
            // A trait's default body: checked against its signature.
            let own = effect_set(member.function.effects.as_ref());
            let sources = analysis.body_sources(module_id, member.function);
            let mut effects = own;
            effects.extend(sources.iter().flat_map(|source| source.effects.iter()));
            if !uncertain.contains(&member.key) {
                known.insert(member.key.clone(), effects);
            }
            // A destructor's `alloc` and `block` are O0008's, not O0014's.
            let mut allowed = own;
            if destructor {
                allowed.extend(DESTRUCTOR_FORBIDDEN);
            }
            let missing: Vec<Source> = sources
                .into_iter()
                .filter_map(|source| {
                    let effects = without(&source.effects, &allowed);
                    (!effects.is_empty()).then_some(Source { effects, ..source })
                })
                .collect();
            if !missing.is_empty() {
                diagnostics.push(undeclared(project, module, &member, &own, &missing));
            }
        }
    }
    for (key, function) in inherited {
        known.insert(key, effect_set(function.effects.as_ref()));
    }
    let computed = known
        .keys()
        .filter(|key| analysis.computed.contains_key(*key))
        .cloned()
        .collect();
    redundant_declarations(context, &analysis, &mut diagnostics);
    analysis.check_dynamic_coercions(&mut diagnostics);
    analysis.check_drop_coercions(&mut diagnostics);
    analysis.check_dyn_instantiations(&mut diagnostics);
    // A closure's set, like a generic's, is unknown when it drops a value
    // of a type parameter.
    let mut known_closures = BTreeMap::new();
    for closure in &closures {
        let key = context.key(closure.module_id, closure.expression.id);
        if uncertain_closures.contains(&key)
            || analysis
                .closure_parameter_drops
                .get(&key)
                .is_some_and(|dropped| !dropped.is_empty())
            || analysis
                .closure_projection_drops
                .get(&key)
                .is_some_and(|dropped| !dropped.is_empty())
        {
            continue;
        }
        if let Some(effects) = analysis.closures.get(&key) {
            let mut effects = *effects;
            if analysis
                .closure_parameter_calls
                .get(&key)
                .is_some_and(|called| !called.is_empty())
            {
                effects.insert(Effect::Panic);
            }
            known_closures.insert(key, effects);
        }
    }
    EffectsResult {
        diagnostics,
        known,
        causes,
        computed,
        closures: known_closures,
        pipelines: fusion.pipelines,
        thread_sites: threads::thread_sites(context, &analysis.nested),
    }
}

/// The first source of each effect in `effects`, in source order. An
/// effect no source names (a call through a bound that may panic) has none.
fn effect_causes(path: &str, effects: EffectSet, sources: &[Source]) -> Vec<EffectCause> {
    let mut ordered: Vec<&Source> = sources.iter().collect();
    ordered.sort_by_key(|source| (source.span.start, source.span.end));
    effects
        .iter()
        .filter_map(|effect| {
            let source = ordered
                .iter()
                .find(|source| source.effects.contains(effect))?;
            Some(EffectCause {
                effect,
                what: source.what.clone(),
                range: crate::ownership::span_range(path, source.span),
            })
        })
        .collect()
}

/// The top-level functions and impl methods of `module`, keyed as the
/// resolver keys them.
fn members<'a>(context: &Context, module: &'a ResolvedModule) -> Vec<Member<'a>> {
    let mut members = Vec::new();
    for declaration in &module.ast.declarations {
        match &declaration.kind {
            DeclarationKind::Function(function) => members.push(Member {
                key: SymbolKey {
                    module: module.module_path.clone(),
                    name: function.name.clone(),
                    kind: SymbolKind::Function,
                },
                function,
                generic: !function.type_parameters.is_empty(),
                trait_key: None,
                default: false,
            }),
            DeclarationKind::Impl(implementation) => {
                let trait_key =
                    implementation.trait_ref.as_ref().and_then(|trait_ref| {
                        match context.references.get(&module.key(trait_ref.id)) {
                            Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Trait => {
                                Some(key.clone())
                            }
                            _ => None,
                        }
                    });
                // A trait impl for a builtin type or a type parameter
                // (`impl<T: Show> Loud for T`) names no declared type; its
                // methods are keyed by the written target.
                let (target_module, target_name) = match context
                    .references
                    .get(&module.key(implementation.target.id))
                {
                    Some(ReferenceTarget::Global(target)) => {
                        (target.module.clone(), target.name.clone())
                    }
                    _ if trait_key.is_some() => {
                        (module.module_path.clone(), implementation.target.written())
                    }
                    _ => continue,
                };
                for method in &implementation.methods {
                    members.push(Member {
                        key: SymbolKey {
                            module: target_module.clone(),
                            name: SymbolKey::member_name(&target_name, &method.name),
                            kind: SymbolKind::Method,
                        },
                        function: method,
                        generic: !implementation.type_parameters.is_empty()
                            || !method.type_parameters.is_empty(),
                        trait_key: trait_key.clone(),
                        default: false,
                    });
                }
            }
            // A default body is checked against its own `@effects`, as a
            // plain method's is; `Self` is bound by the trait.
            DeclarationKind::Trait(trait_decl) => {
                let trait_key = SymbolKey {
                    module: module.module_path.clone(),
                    name: trait_decl.name.clone(),
                    kind: SymbolKind::Trait,
                };
                for method in &trait_decl.methods {
                    if method.body.is_some() {
                        members.push(Member {
                            key: trait_key.member(&method.name, SymbolKind::Method),
                            function: method,
                            generic: false,
                            trait_key: None,
                            default: true,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    members
}

/// The methods impls inherit from their trait's default bodies:
/// each under the impl's key, with the trait's declaration. Such a method
/// has the effects its trait declares.
fn inherited_members(project: &ResolvedProject) -> Vec<(SymbolKey, &Function)> {
    project
        .inherited_methods()
        .into_iter()
        .map(|inherited| (inherited.key(project), inherited.method))
        .collect()
}

fn effect_set(effects: Option<&Effects>) -> EffectSet {
    effects.map_or(EffectSet::EMPTY, |effects| effects.set)
}

/// `effects` less `allowed` and `panic`, which is never required.
fn without(effects: &EffectSet, allowed: &EffectSet) -> EffectSet {
    let mut extra = effects.without(*allowed);
    extra.remove(Effect::Panic);
    extra
}

/// `ty` without the references and `Box`es around it: calling a
/// `Box<dyn Fn>` calls what it holds.
fn referent(ty: Option<&Type>) -> Option<&Type> {
    match ty? {
        Type::Reference { target, .. } => referent(Some(target)),
        Type::Named(key, arguments)
            if key.module == [PRELUDE_MODULE] && key.name == "Box" && !arguments.is_empty() =>
        {
            referent(arguments.first())
        }
        ty => Some(ty),
    }
}

/// Adds the type parameters `ty` names, at any depth, to `found`.
fn type_parameters_in(ty: &Type, found: &mut BTreeSet<NodeKey>) {
    match ty {
        Type::Parameter { node, .. } => {
            found.insert(*node);
        }
        Type::Named(_, arguments) => {
            for argument in arguments {
                type_parameters_in(argument, found);
            }
        }
        Type::Reference { target, .. } => type_parameters_in(target, found),
        _ => {}
    }
}

fn is_partial_application(arguments: &[Expression]) -> bool {
    arguments
        .iter()
        .any(|argument| matches!(argument.kind, ExpressionKind::Placeholder))
}

/// Every lambda and partial application in a body, nested ones included.
struct Closures<'a, 'out> {
    module_id: ModuleId,
    found: &'out mut Vec<Closure<'a>>,
    /// Immutable by-value `let` bindings: module_id, binding node, initializer.
    bindings: &'out mut Vec<(ModuleId, NodeId, &'a Expression)>,
}

impl<'a> Visitor<'a> for Closures<'a, '_> {
    fn visit_statement(&mut self, statement: &'a Statement) {
        if let Statement::Binding(binding) = statement {
            if !binding.mutable && binding.mode == BindingMode::Value {
                self.bindings
                    .push((self.module_id, binding.id, &binding.value));
            }
        }
        walk_statement(self, statement);
    }

    fn visit_expression(&mut self, expression: &'a Expression) {
        match &expression.kind {
            ExpressionKind::Lambda { .. } => self.found.push(Closure {
                module_id: self.module_id,
                expression,
            }),
            ExpressionKind::Call { arguments, .. } if is_partial_application(arguments) => {
                self.found.push(Closure {
                    module_id: self.module_id,
                    expression,
                })
            }
            _ => {}
        }
        walk_expression(self, expression);
    }
}

/// Where some of a body's effects come from.
struct Source {
    span: Span,
    /// `calls \`log\``, `uses foreign data \`errno\``.
    what: String,
    /// The source's link in a chain of calls: `log`, `Bin.drop`.
    name: String,
    /// The function it calls, if it names one.
    callee: Option<SymbolKey>,
    /// The closure it calls, if its type says which.
    closure: Option<NodeKey>,
    effects: EffectSet,
    /// The enclosing generic's type parameters whose drop it runs.
    parameters: BTreeSet<NodeKey>,
    /// The associated types of those parameters whose drop it runs.
    projections: BTreeSet<Type>,
    /// The enclosing generic's type parameters it calls through a bound,
    /// so whether it panics depends on the types passed for them.
    called: BTreeSet<NodeKey>,
    /// The closures a call passes for `Fn` bounds: a callback is a link
    /// of the chain an error names (03 §09.03.05).
    passed: Vec<NodeKey>,
}

impl<'a> Analysis<'_, 'a> {
    /// Computes the effects of generic bodies and closures, and which
    /// non-generic bodies may panic: each is the union of its sources,
    /// repeated until nothing grows, so mutually recursive groups get the
    /// union over the group.
    fn solve(
        &mut self,
        generic_bodies: &[(SymbolKey, ModuleId, &Function)],
        plain_bodies: &[(SymbolKey, ModuleId, &Function)],
        built_ins: &[(SymbolKey, ModuleId, &Function)],
        closures: &[Closure],
    ) {
        self.seed_element_drops(generic_bodies);
        self.seed_element_drops(built_ins);
        loop {
            let mut changed = false;
            for (key, module_id, function) in plain_bodies {
                if self.panics.contains(key) {
                    continue;
                }
                let sources = self.body_sources(*module_id, function);
                if sources
                    .iter()
                    .any(|source| source.effects.contains(Effect::Panic))
                {
                    self.panics.insert(key.clone());
                    changed = true;
                }
            }
            for (key, module_id, function) in generic_bodies {
                let sources = self.body_sources(*module_id, function);
                let set = self.computed.entry(key.clone()).or_default();
                let before = set.len();
                set.extend(sources.iter().flat_map(|source| source.effects.iter()));
                changed |= set.len() != before;
                let set = self.parameter_drops.entry(key.clone()).or_default();
                let before = set.len();
                set.extend(sources.iter().flat_map(|source| source.parameters.iter()));
                changed |= set.len() != before;
                let set = self.projection_drops.entry(key.clone()).or_default();
                let before = set.len();
                set.extend(
                    sources
                        .iter()
                        .flat_map(|source| source.projections.iter().cloned()),
                );
                changed |= set.len() != before;
                let set = self.parameter_calls.entry(key.clone()).or_default();
                let before = set.len();
                set.extend(sources.iter().flat_map(|source| source.called.iter()));
                changed |= set.len() != before;
            }
            for closure in closures {
                let sources = self.closure_sources(closure.module_id, closure.expression);
                let key = self.context.key(closure.module_id, closure.expression.id);
                let set = self.closures.entry(key).or_default();
                let before = set.len();
                set.extend(sources.iter().flat_map(|source| source.effects.iter()));
                changed |= set.len() != before;
                let set = self.closure_parameter_drops.entry(key).or_default();
                let before = set.len();
                set.extend(sources.iter().flat_map(|source| source.parameters.iter()));
                changed |= set.len() != before;
                let set = self.closure_projection_drops.entry(key).or_default();
                let before = set.len();
                set.extend(
                    sources
                        .iter()
                        .flat_map(|source| source.projections.iter().cloned()),
                );
                changed |= set.len() != before;
                let set = self.closure_parameter_calls.entry(key).or_default();
                let before = set.len();
                set.extend(sources.iter().flat_map(|source| source.called.iter()));
                changed |= set.len() != before;
            }
            if !changed {
                break;
            }
        }
    }

    /// A function's sources: its body's, and the destructors that run
    /// where it drops a value.
    /// The functions and closures whose effects aren't known because they
    /// are skipped or reach skipped code (04 §11.01 "What an error switches
    /// off"): a skipped body's effects are a guess, and so is the set of
    /// whatever calls it. When a skipped function implements a trait
    /// method, a call through a bound or a `dyn` may run it, so each such
    /// call reaches skipped code too. Empty, at no cost, in a project
    /// without errors.
    fn reaches_skipped(
        &self,
        generic_bodies: &[(SymbolKey, ModuleId, &Function)],
        plain_bodies: &[(SymbolKey, ModuleId, &Function)],
        closures: &[Closure],
    ) -> (BTreeSet<SymbolKey>, BTreeSet<NodeKey>) {
        let bodies = || generic_bodies.iter().chain(plain_bodies);
        let mut functions: BTreeSet<SymbolKey> = bodies()
            .filter(|(_, module_id, function)| self.context.skips(*module_id, function.span.start))
            .map(|(key, _, _)| key.clone())
            .collect();
        let mut lambdas: BTreeSet<NodeKey> = closures
            .iter()
            .filter(|closure| {
                self.context
                    .skips(closure.module_id, closure.expression.span.start)
            })
            .map(|closure| self.context.key(closure.module_id, closure.expression.id))
            .collect();
        if functions.is_empty() && lambdas.is_empty() {
            return (functions, lambdas);
        }
        let skipped_impl = self.context.project.modules.iter().any(|module| {
            members(self.context, module)
                .iter()
                .any(|member| member.trait_key.is_some() && functions.contains(&member.key))
        });
        let reaches =
            |sources: &[Source], functions: &BTreeSet<SymbolKey>, lambdas: &BTreeSet<NodeKey>| {
                sources
                    .iter()
                    .any(|source| match (&source.callee, source.closure) {
                        (Some(key), _) => functions.contains(key),
                        (None, Some(key)) => lambdas.contains(&key),
                        (None, None) => skipped_impl,
                    })
            };
        loop {
            let mut changed = false;
            for (key, module_id, function) in bodies() {
                if !functions.contains(key)
                    && reaches(
                        &self.body_sources(*module_id, function),
                        &functions,
                        &lambdas,
                    )
                {
                    functions.insert(key.clone());
                    changed = true;
                }
            }
            for closure in closures {
                let key = self.context.key(closure.module_id, closure.expression.id);
                if !lambdas.contains(&key)
                    && reaches(
                        &self.closure_sources(closure.module_id, closure.expression),
                        &functions,
                        &lambdas,
                    )
                {
                    lambdas.insert(key);
                    changed = true;
                }
            }
            if !changed {
                return (functions, lambdas);
            }
        }
    }
}

/// Function values taken and foreign data used in a body, outside its
/// lambdas. A function named as a callee is a call, not a value.
struct Values<'s, 'c, 'a> {
    analysis: &'s Analysis<'c, 'a>,
    module_id: ModuleId,
    found: Vec<Source>,
}

impl<'ast> Visitor<'ast> for Values<'_, '_, '_> {
    /// A `parallel for` joins its workers (`block`), and the first one of
    /// a run starts them (`alloc`) (03 §10.02).
    fn visit_statement(&mut self, statement: &'ast Statement) {
        if let Statement::ForEach {
            parallel: true,
            span,
            ..
        } = statement
        {
            let mut effects = EffectSet::from(Effect::Alloc);
            effects.insert(Effect::Block);
            self.found.push(Source {
                span: Span {
                    start: span.start,
                    end: span.start + "parallel".len() as u32,
                },
                what: "runs a `parallel for`".to_owned(),
                name: "parallel for".to_owned(),
                callee: None,
                closure: None,
                effects,
                parameters: BTreeSet::new(),
                projections: BTreeSet::new(),
                called: BTreeSet::new(),
                passed: Vec::new(),
            });
        }
        crate::ast::walk_statement(self, statement);
    }

    fn visit_expression(&mut self, expression: &'ast Expression) {
        match &expression.kind {
            ExpressionKind::Lambda { .. } => return,
            ExpressionKind::Call { callee, arguments } => {
                if !self.names_callee(without_turbofish(callee)) {
                    self.visit_expression(callee);
                }
                for argument in arguments {
                    self.visit_expression(argument);
                }
                return;
            }
            ExpressionKind::Binary {
                operator: BinaryOperator::Pipeline,
                left,
                right,
            } if self.names_callee(without_turbofish(right)) => {
                self.visit_expression(left);
                return;
            }
            // `Square.area` named as a value (03 §09.01): the method's
            // effects count where it is named, as a function's do.
            ExpressionKind::Field { value, name } if self.names_type(value) => {
                if let Some(effects) = self.analysis.value_effects(self.module_id, expression) {
                    self.found.push(Source {
                        span: expression.span,
                        what: format!("takes method `{name}`"),
                        name: name.clone(),
                        callee: None,
                        closure: None,
                        effects,
                        parameters: BTreeSet::new(),
                        projections: BTreeSet::new(),
                        called: BTreeSet::new(),
                        passed: Vec::new(),
                    });
                }
                return;
            }
            ExpressionKind::Name(name) => {
                let context = self.analysis.context;
                if let Some(ReferenceTarget::Global(target)) = context
                    .references
                    .get(&context.key(self.module_id, expression.id))
                {
                    if target.kind == SymbolKind::Value && self.analysis.foreign.contains(target) {
                        self.found.push(Source {
                            span: expression.span,
                            what: format!("uses foreign data `{name}`"),
                            name: name.clone(),
                            callee: None,
                            closure: None,
                            effects: Effect::Unsafe.into(),
                            parameters: BTreeSet::new(),
                            projections: BTreeSet::new(),
                            called: BTreeSet::new(),
                            passed: Vec::new(),
                        });
                    } else if target.kind == SymbolKind::Function {
                        let arguments = self.analysis.written_arguments(self.module_id, expression);
                        let (dropped, parameters, projections) =
                            self.analysis.instantiation_drops(target, &arguments);
                        let (passed, called) =
                            self.analysis.instantiation_calls(target, &arguments);
                        let mut effects = self.analysis.function_effects(target);
                        effects.extend(dropped);
                        effects.extend(passed);
                        self.found.push(Source {
                            span: expression.span,
                            what: format!("takes function `{name}`"),
                            name: name.clone(),
                            callee: Some(target.clone()),
                            closure: None,
                            effects,
                            parameters,
                            projections,
                            called,
                            passed: Vec::new(),
                        });
                    }
                }
            }
            _ => {}
        }
        walk_expression(self, expression);
    }
}

impl Values<'_, '_, '_> {
    /// Whether `value` names a type or a type parameter, as in `Square.area`.
    fn names_type(&self, value: &Expression) -> bool {
        let context = self.analysis.context;
        match context
            .references
            .get(&context.key(self.module_id, value.id))
        {
            Some(ReferenceTarget::Global(key)) => key.kind == SymbolKind::Type,
            Some(ReferenceTarget::Local { node, .. }) => {
                self.analysis.trait_bounds.contains_key(node)
            }
            _ => false,
        }
    }

    /// Whether a callee is a name or `Type.method`, whose call is counted
    /// as a call and not as a value taken.
    fn names_callee(&self, callee: &Expression) -> bool {
        match &callee.kind {
            ExpressionKind::Name(_) => true,
            ExpressionKind::Field { value, .. } => self.names_type(value),
            _ => false,
        }
    }
}

/// The name a type's methods are keyed under (`Calm` in `Calm.check`,
/// `i32` in `i32.double`), if it has methods of its own.
fn method_owner_name(ty: &Type) -> Option<String> {
    Some(match ty {
        Type::Named(key, _) => key.name.clone(),
        Type::Bool => "bool".to_owned(),
        Type::Char => "char".to_owned(),
        Type::Str => "str".to_owned(),
        Type::Integer { signed, bits } => format!("{}{bits}", if *signed { 'i' } else { 'u' }),
        Type::Isize => "isize".to_owned(),
        Type::Usize => "usize".to_owned(),
        Type::Float { bits } => format!("f{bits}"),
        _ => return None,
    })
}

/// The destructor of the type `ty`.
fn drop_method(ty: &SymbolKey) -> SymbolKey {
    SymbolKey {
        module: ty.module.clone(),
        name: format!("{}.drop", ty.name),
        kind: SymbolKind::Method,
    }
}

/// The file a member's `@effects` is written in, with its source.
fn effects_file<'a>(
    project: &'a ResolvedProject,
    module: &'a ResolvedModule,
    function: &Function,
) -> &'a ResolvedModule {
    if function.signature.is_none() {
        return module;
    }
    project
        .modules
        .iter()
        .find(|schema| {
            schema.kind == ModuleKind::Schema && schema.module_path == module.module_path
        })
        .unwrap_or(module)
}

/// `effects` in the order of 03 §09.03, comma-separated.
fn listed(effects: &EffectSet) -> String {
    effects.written()
}

fn undeclared(
    project: &ResolvedProject,
    module: &ResolvedModule,
    member: &Member,
    own: &EffectSet,
    missing: &[Source],
) -> Diagnostic {
    let missing_names: EffectSet = missing
        .iter()
        .flat_map(|source| source.effects.iter())
        .collect();
    let mut diagnostic = Diagnostic::error(
        "O0014",
        format!(
            "`{}` has effects its `@effects` does not declare: {}",
            member.key.name,
            listed(&missing_names)
        ),
        module.source.range(missing[0].span),
    );
    for source in missing {
        diagnostic.related.push(RelatedLocation {
            message: format!("{} ({})", source.what, listed(&source.effects)),
            range: module.source.range(source.span),
        });
    }
    let file = effects_file(project, module, member.function);
    let all = format!("@effects({})", listed(&own.union(missing_names)));
    let edit = match &member.function.effects {
        Some(effects) => TextEdit {
            range: file.source.range(effects.span),
            replacement: all,
        },
        None => {
            let at = member.function.attribute_start;
            TextEdit {
                range: file.source.range(Span { start: at, end: at }),
                replacement: format!("{all} "),
            }
        }
    };
    diagnostic.repairs.push(Repair {
        label: format!("declare {}", listed(&missing_names)),
        certainty: RepairCertainty::Proven,
        edits: vec![edit],
    });
    diagnostic
}

/// W0006: `@effects` on a function that has a body, wherever the attribute
/// is written: its own declaration or its `.srd` signature (03 §09.03.01).
/// Whether `function` is a prelude operation the compiler implements: its
/// body only calls itself (04 §11.02), so its `@effects` is where its effects
/// are written (03 §09.03.01 "Where `@effects` is written").
fn built_in(module: &ResolvedModule, function: &Function) -> bool {
    module
        .module_path
        .first()
        .is_some_and(|name| name == crate::project::PRELUDE_MODULE)
        && crate::project::is_placeholder_body(function)
}

fn redundant_declarations(
    context: &Context,
    analysis: &Analysis,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for module in &context.project.modules {
        if context.types.broken.file(&module.source_path) {
            continue;
        }
        for member in members(context, module) {
            let Some(effects) = &member.function.effects else {
                continue;
            };
            if member.default
                || built_in(module, member.function)
                || !analysis.bodies.contains_key(&member.key)
            {
                continue;
            }
            // A body's `@effects` may be copied from its `.srd` signature.
            let file = effects_file(context.project, module, member.function);
            diagnostics.push(redundant(file, &member.key, effects));
        }
    }
}

fn redundant(module: &ResolvedModule, key: &SymbolKey, effects: &Effects) -> Diagnostic {
    let mut diagnostic = Diagnostic::error(
        "W0006",
        format!(
            "`{}` has a body, so its effects are computed; `@effects` here is not needed",
            key.name
        ),
        module.source.range(effects.span),
    );
    diagnostic.severity = crate::diagnostic::Severity::Warning;
    // Remove the attribute and the space after it.
    let text = module.source.text().as_bytes();
    let mut end = effects.span.end as usize;
    while text.get(end).is_some_and(u8::is_ascii_whitespace) {
        end += 1;
    }
    diagnostic.repairs.push(Repair {
        label: "remove `@effects`".to_owned(),
        certainty: RepairCertainty::Proven,
        edits: vec![TextEdit {
            range: module.source.range(Span {
                start: effects.span.start,
                end: end as u32,
            }),
            replacement: String::new(),
        }],
    });
    diagnostic
}

/// The generic functions a body names as values rather than calls: each
/// name with type arguments that isn't a call's callee.
struct GenericValues<'v, 'b, 'a> {
    analysis: &'v Analysis<'b, 'a>,
    module_id: ModuleId,
    callees: &'v BTreeSet<crate::ast::NodeId>,
    found: &'v mut Vec<Instantiation>,
}

impl<'ast> Visitor<'ast> for GenericValues<'_, '_, '_> {
    fn visit_expression(&mut self, expression: &'ast Expression) {
        let name = match &expression.kind {
            ExpressionKind::Name(name) | ExpressionKind::Field { name, .. } => Some(name),
            _ => None,
        };
        if let Some(name) = name.filter(|_| !self.callees.contains(&expression.id)) {
            let arguments = self.analysis.written_arguments(self.module_id, expression);
            if !arguments.is_empty() {
                self.found
                    .push((self.module_id, expression.span, name.to_string(), arguments));
            }
        }
        walk_expression(self, expression);
    }
}

#[cfg(test)]
mod tests;
