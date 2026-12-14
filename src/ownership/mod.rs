//! Ownership, move and borrow checking.
//!
//! Each function body is lowered to a small control-flow graph
//! ([`cfg`], built by [`lower`]); one forward dataflow pass ([`flow`])
//! tracks moves and loans over it, with each loan live only while a
//! reference that holds it is still used.

use crate::ast::{Expression, ExpressionKind, Function, NodeId, ReceiverMode};
use crate::diagnostic::{Diagnostic, RelatedLocation};
use crate::resolver::{NodeKey, ReferenceTarget, SymbolKey, SymbolKind};
use crate::safety::{LifetimeRegion, OwnershipState, ReferenceKind, SafetyFact, SafetyOperation};
use crate::source::{SourceRange, Span};
use crate::typecheck::Type;
use std::collections::{BTreeMap, BTreeSet};

mod borrow_ops;
mod cfg;
mod flow;
mod indexes;
mod method_fields;
pub(crate) use flow::Dropped;
mod lookups;
mod parallel;
pub use indexes::{DisjointnessFact, Pattern, Proof};
pub(crate) use lookups::Lookups;
pub(crate) use method_fields::field_names;
pub use method_fields::FieldUse;
pub use parallel::ParallelLoop;
mod build;
pub(crate) use build::without_turbofish;
mod setup;

use crate::ownership::borrow_ops::*;
use crate::ownership::setup::*;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Projection {
    Field(String),
    Index,
    /// The value a `Box` owns: `*b`, and the `b.field` that reaches it.
    Deref,
}

/// A local, or a projection of one. Two places are the same place when they
/// have the same declaring node, name and projections; `declared_at` is only
/// reported.
#[derive(Clone, Debug)]
pub(crate) struct Place {
    /// The node that declares the local this place is rooted at.
    declaration: NodeKey,
    /// Where that declaration starts, for safety facts: `(path, start_byte)`.
    declared_at: (String, u32),
    name: String,
    projections: Vec<Projection>,
}

impl Place {
    fn identity(&self) -> (NodeKey, &str, &[Projection]) {
        (self.declaration, &self.name, &self.projections)
    }
}

impl PartialEq for Place {
    fn eq(&self, other: &Self) -> bool {
        self.identity() == other.identity()
    }
}

impl Eq for Place {}

impl PartialOrd for Place {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Place {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.identity().cmp(&other.identity())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BorrowAccess {
    Read,
    Write,
    Move,
    SharedBorrow,
    MutableBorrow,
}

impl BorrowAccess {
    /// The access in words, as a borrow-conflict message names it.
    fn verb(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "assign to",
            Self::Move => "move",
            Self::SharedBorrow => "borrow",
            Self::MutableBorrow => "mutably borrow",
        }
    }

    fn operation(self) -> SafetyOperation {
        match self {
            Self::Read => SafetyOperation::Read,
            Self::Write => SafetyOperation::Write,
            Self::Move => SafetyOperation::Move,
            Self::SharedBorrow => SafetyOperation::BorrowShared,
            Self::MutableBorrow => SafetyOperation::BorrowMutable,
        }
    }
}

/// The values each top-level function drops, where; a nested function's
/// count for its owner. The effects pass reads them: a drop runs a
/// destructor, which has effects (03 §09.03).
pub(crate) type Drops = BTreeMap<NodeKey, Vec<(Dropped, SourceRange)>>;

pub(crate) struct SafetyAnalysis {
    pub diagnostics: Vec<Diagnostic>,
    pub facts: Vec<SafetyFact>,
    pub drops: Drops,
    /// Each named local at each of its drops, for the comparison with
    /// drop elaboration (04 §11.02). Only tests compare.
    #[cfg_attr(not(test), allow(dead_code))]
    pub local_drops: Vec<flow::LocalDrop>,
    /// The lambdas a call consumes (03 §09.02), for lowering.
    pub called_once: BTreeSet<NodeKey>,
    /// Each `parallel for` the iteration rule accepts (03 §10.02).
    pub parallel_loops: Vec<parallel::ParallelLoop>,
    /// The parameters each function's or method's returned view views, by
    /// index, as inferred (02 §06.01.01 rule 1); only results that view.
    pub result_sources: BTreeMap<SymbolKey, Vec<usize>>,
    /// Each pair of index projections of one collection the checker
    /// compared, and what it proved (07 §16.03).
    pub index_disjointness: Vec<DisjointnessFact>,
    /// The fields of `this` each method of the package uses (02 §06.01.08).
    pub method_fields: BTreeMap<SymbolKey, FieldUse>,
}

/// Project-wide lookups shared by lowering and the dataflow pass: the
/// shared [`Lookups`] (reached through `Deref`) and what only this stage
/// reads.
pub(crate) struct Context<'a> {
    lookups: &'a Lookups<'a>,
    /// Where each referenced local is declared, by its declaring node.
    local_declarations: BTreeMap<NodeKey, SourceRange>,
    receiver_modes: BTreeMap<(SymbolKey, String), ReceiverMode>,
    /// Record types mapped to their type parameters and fields.
    record_fields: BTreeMap<SymbolKey, RecordFields>,
    /// The parameters each function's returned borrow comes from, keyed by
    /// `(module, name)` (see [`setup::result_sources`]).
    function_sources: BTreeMap<(Vec<String>, String), Vec<usize>>,
    /// The same for methods, keyed by type and name; index 0 is the
    /// receiver when the method declares one.
    method_sources: BTreeMap<(SymbolKey, String), Vec<usize>>,
    /// Which type parameters each generic function's result and parameters
    /// mention, for the generic-result rule (02 §06.01 rule 3).
    generic_signatures: BTreeMap<(Vec<String>, String), GenericSignature>,
    /// The fields of `this` each method of the package uses, by the
    /// method's member key (02 §06.01.08).
    method_fields: BTreeMap<SymbolKey, method_fields::FieldUse>,
}

impl<'a> std::ops::Deref for Context<'a> {
    type Target = Lookups<'a>;

    fn deref(&self) -> &Lookups<'a> {
        self.lookups
    }
}

impl<'a> Context<'a> {
    fn new(lookups: &'a Lookups<'a>) -> Self {
        let project = lookups.project;
        let references = lookups.references;
        let (function_sources, method_sources) = declared_result_sources(project);
        Self {
            lookups,
            record_fields: record_field_map(project, references, &lookups.types.alias_expansions),
            generic_signatures: generic_signatures(project, references),
            local_declarations: references
                .values()
                .filter_map(|target| match target {
                    ReferenceTarget::Local {
                        node, declaration, ..
                    } => Some((*node, declaration.clone())),
                    _ => None,
                })
                .collect(),
            receiver_modes: declared_receiver_modes(project),
            function_sources,
            method_sources,
            method_fields: BTreeMap::new(),
        }
    }
}

pub(crate) fn span_range(path: &str, span: Span) -> SourceRange {
    SourceRange {
        path: path.to_owned(),
        start_byte: span.start,
        end_byte: span.end,
    }
}

/// The node that declares a method's `this`: its first parameter when the
/// method declares a receiver, otherwise the function itself.
fn receiver_node(function: &Function) -> NodeId {
    match function.parameters.first() {
        Some(first) if function.declared_receiver().is_some() => first.id,
        _ => function.id,
    }
}

/// A name expression for each capture, made from the capture's first use
/// inside the lambda (same node and span), so checking it checks that use.
fn capture_uses(captures: &[crate::resolver::Capture]) -> Vec<Expression> {
    captures
        .iter()
        .map(|capture| Expression {
            id: capture.reference.node,
            kind: ExpressionKind::Name(capture.name.clone()),
            span: Span {
                start: capture.range.start_byte,
                end: capture.range.end_byte,
            },
        })
        .collect()
}

/// A safety fact; the reference kind follows from the operation.
fn fact(
    range: SourceRange,
    place: Option<&Place>,
    operation: SafetyOperation,
    state: OwnershipState,
    lifetime: Option<LifetimeRegion>,
    related: Vec<SourceRange>,
) -> SafetyFact {
    SafetyFact {
        range,
        place: place.map(place_info),
        operation,
        state,
        reference_kind: match operation {
            SafetyOperation::BorrowShared => Some(ReferenceKind::Shared),
            SafetyOperation::BorrowMutable => Some(ReferenceKind::Mutable),
            SafetyOperation::ReturnBorrow | SafetyOperation::Reborrow => match state {
                OwnershipState::BorrowedMutable => Some(ReferenceKind::Mutable),
                OwnershipState::BorrowedShared => Some(ReferenceKind::Shared),
                _ => None,
            },
            _ => None,
        },
        lifetime,
        related,
    }
}

/// A borrow-check diagnostic: `O0005` is a reference escape, every other
/// code a borrow conflict.
fn borrow_diagnostic(
    code: &str,
    message: impl Into<String>,
    range: SourceRange,
    related: Option<RelatedLocation>,
) -> Diagnostic {
    let mut diagnostic = Diagnostic::error(code, message, range);
    diagnostic.related.extend(related);
    diagnostic
}

/// The record type key of `ty`, through one reference.
pub(crate) fn named_type_key(ty: Option<&Type>) -> Option<&SymbolKey> {
    match ty? {
        Type::Named(key, _) => Some(key),
        Type::Reference { target, .. } => match &**target {
            Type::Named(key, _) => Some(key),
            _ => None,
        },
        _ => None,
    }
}

/// The type whose impl holds a method called on a value of `ty`, through
/// one reference: a record type, or a primitive such as `str`, whose
/// methods the prelude declares (02 §07.06.15).
pub(crate) fn method_type_key(ty: Option<&Type>) -> Option<SymbolKey> {
    let ty = match ty? {
        Type::Reference { target, .. } => &**target,
        ty => ty,
    };
    crate::typecheck::method_owner(ty)
}

/// Narrows each candidate's result sources to the parameters its returns
/// use (02 §06.01.01 rule 1). A caller lends only those. Each round checks
/// every candidate against the last round's sources, so a callee's narrower
/// sources reach its callers; a round that changes nothing ends it.
fn infer_result_sources(context: &mut Context) {
    let project = context.project;
    let candidates: Vec<_> = inferred_source_candidates(project)
        .into_iter()
        .filter(|(module, function, _, _)| {
            !context.types.broken.file(&module.source_path)
                && !context.skips(module.id, function.span.start)
        })
        .collect();
    for _ in 0..4 {
        let mut changed = false;
        let mut found = Vec::new();
        for (module, function, has_receiver, key) in &candidates {
            let built = build::build_function(context, module, function, *has_receiver);
            let sources: Vec<usize> = function
                .parameters
                .iter()
                .enumerate()
                .filter(|(_, parameter)| built.used_sources.contains(&module.key(parameter.id)))
                .map(|(index, _)| index)
                .collect();
            found.push((key.clone(), sources));
        }
        for (key, sources) in found {
            let slot = match key {
                SourcesKey::Function(key) => context.function_sources.get_mut(&key),
                SourcesKey::Method(key) => context.method_sources.get_mut(&key),
            };
            if let Some(slot) = slot {
                if *slot != sources {
                    *slot = sources;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// The sources [`infer_result_sources`] settled, keyed by symbol.
fn inferred_sources(context: &Context) -> BTreeMap<SymbolKey, Vec<usize>> {
    let functions = context
        .function_sources
        .iter()
        .map(|((module, name), sources)| {
            let key = SymbolKey {
                module: module.clone(),
                name: name.clone(),
                kind: SymbolKind::Function,
            };
            (key, sources)
        });
    let methods = context
        .method_sources
        .iter()
        .map(|((owner, name), sources)| (owner.member(name, SymbolKind::Method), sources));
    functions
        .chain(methods)
        .filter(|(_, sources)| !sources.is_empty())
        .map(|(key, sources)| (key, sources.clone()))
        .collect()
}

/// Checks moves and borrows. `lookups` is built once for this pass and the
/// effects pass that follows it.
pub(crate) fn analyze_safety(lookups: &Lookups) -> SafetyAnalysis {
    let mut context = Context::new(lookups);
    infer_result_sources(&mut context);
    context.method_fields = method_fields::method_fields(&context);
    let project = lookups.project;
    let mut diagnostics = Vec::new();
    let mut facts = Vec::new();
    let mut local_drops = Vec::new();
    let mut drops = Drops::new();
    let mut called_once = BTreeSet::new();
    let mut parallel_loops = Vec::new();
    let mut index_disjointness = Vec::new();
    for module in &project.modules {
        if context.types.broken.file(&module.source_path) {
            continue;
        }
        let toolchain = module.module_path == [crate::project::PRELUDE_MODULE];
        let mut functions: Vec<(&Function, bool, NodeKey)> = Vec::new();
        for declaration in &module.ast.declarations {
            match &declaration.kind {
                crate::ast::DeclarationKind::Function(function) => {
                    functions.push((function, false, module.key(function.id)));
                }
                // Only a method declared with `this` has a receiver;
                // `Option.isSome(option)` is called qualified.
                crate::ast::DeclarationKind::Impl(implementation) => {
                    if implementation.is_unsafe {
                        facts.push(SafetyFact {
                            range: module.source.range(implementation.span),
                            place: None,
                            operation: SafetyOperation::UnsafeImpl,
                            state: crate::safety::OwnershipState::Unknown,
                            reference_kind: None,
                            lifetime: None,
                            related: Vec::new(),
                        });
                    }
                    functions.extend(implementation.methods.iter().map(|method| {
                        let receiver = method
                            .parameters
                            .first()
                            .is_some_and(|parameter| parameter.name == "this");
                        (method, receiver, module.key(method.id))
                    }));
                }
                // A trait's default bodies, checked once with `Self` as a
                // type parameter.
                crate::ast::DeclarationKind::Trait(trait_decl) => {
                    functions.extend(
                        trait_decl
                            .methods
                            .iter()
                            .filter(|method| method.body.is_some())
                            .map(|method| {
                                let receiver = method
                                    .parameters
                                    .first()
                                    .is_some_and(|parameter| parameter.name == "this");
                                (method, receiver, module.key(method.id))
                            }),
                    );
                }
                _ => {}
            }
        }
        // Nested functions found while lowering are checked on their own,
        // from a fresh state.
        functions.retain(|(function, _, _)| !context.skips(module.id, function.span.start));
        while let Some((function, has_receiver, owner)) = functions.pop() {
            let (rejected, accepted) = parallel::check_parallel_loops(&context, module, function);
            diagnostics.extend(rejected);
            if !toolchain {
                parallel_loops.extend(accepted);
            }
            let lowered = build::build_function(&context, module, function, has_receiver);
            diagnostics.extend(lowered.diagnostics);
            called_once.extend(lowered.called_once);
            let prover = indexes::IndexProver {
                lookups,
                module,
                function,
            };
            let mut analyzer = flow::Analyzer::new(&context, &lowered.graph, Some(prover));
            analyzer.run_function();
            if !toolchain {
                index_disjointness.append(&mut analyzer.index_facts);
            }
            diagnostics.extend(analyzer.diagnostics);
            local_drops.append(&mut analyzer.local_drops);
            let dropped = drops.entry(owner).or_default();
            for drop in std::mem::take(&mut analyzer.dropped) {
                if !dropped.contains(&drop) {
                    dropped.push(drop);
                }
            }
            // The prelude is checked like project code, but its facts are
            // the toolchain's, not the project's.
            if !toolchain {
                facts.extend(analyzer.facts);
            }
            functions.extend(
                lowered
                    .nested
                    .into_iter()
                    .map(|nested| (nested, false, owner)),
            );
        }
    }
    normalize_facts(&mut facts);
    SafetyAnalysis {
        diagnostics,
        facts,
        drops,
        local_drops,
        called_once,
        parallel_loops,
        result_sources: inferred_sources(&context),
        index_disjointness,
        method_fields: std::mem::take(&mut context.method_fields),
    }
}

#[cfg(test)]
pub(crate) mod test_helpers;
#[cfg(test)]
mod tests;
