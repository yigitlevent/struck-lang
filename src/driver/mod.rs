//! Runs the frontend passes in order and merges their results:
//! `load → parse → resolve → typecheck → ownership → effects → ffi → semantic model`.
//!
//! Each pass returns its own output; only the driver knows the order and
//! merges and sorts the diagnostics.

pub use crate::diagnostic::sort_diagnostics;

mod index;
pub mod stage;
pub(crate) mod tree_text;
use crate::diagnostic::Diagnostic;
use crate::project::Project;
use crate::resolver::{resolve_project, ResolvedProject};
use crate::safety::SafetyFact;
use crate::semantic::{build_semantic_model, SemanticModel};
use crate::typecheck::{check_types, TypeCheckOutput};
pub(crate) use index::{Method, ProgramIndex};
use std::sync::{Arc, Mutex};

/// The stack size [`on_large_stack`] gives a computation: enough that code
/// within the parser's nesting limit (`parser::MAX_NESTING`) checks with a
/// wide margin, even in a debug build.
pub const ANALYSIS_STACK_BYTES: usize = 64 * 1024 * 1024;

/// Runs `work` on a thread with an [`ANALYSIS_STACK_BYTES`] stack and returns
/// its result. Every pass recurses over the syntax tree, so entry points that
/// take source from outside (SAI requests) run here. A panic in `work`
/// propagates to the caller.
pub fn on_large_stack<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name("struck-analysis".to_owned())
            .stack_size(ANALYSIS_STACK_BYTES)
            .spawn_scoped(scope, || {
                let result = work();
                // Tests count parses per thread; credit them to the caller.
                #[cfg(test)]
                let result = (
                    result,
                    crate::parser::PARSE_COUNT.with(std::cell::Cell::get),
                );
                result
            })
            .expect("failed to start the analysis thread");
        match worker.join() {
            #[cfg(test)]
            Ok((result, parses)) => {
                crate::parser::PARSE_COUNT.with(|count| count.set(count.get() + parses));
                result
            }
            #[cfg(not(test))]
            Ok(result) => result,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    })
}

/// The results of every pass after resolution.
#[derive(Clone, Debug)]
pub struct Analysis {
    pub types: TypeCheckOutput,
    pub safety_facts: Vec<SafetyFact>,
    /// Each function's effects, where they are known; `symbol.inspect`
    /// reports the rest as unknown.
    pub effects: std::collections::BTreeMap<crate::resolver::SymbolKey, crate::effect::EffectSet>,
    /// The functions whose set was computed from a body, not stated.
    pub computed_effects: std::collections::BTreeSet<crate::resolver::SymbolKey>,
    /// The cause of each computed effect, by function (03 §09.03.02).
    pub effect_causes:
        std::collections::BTreeMap<crate::resolver::SymbolKey, Vec<crate::effects::EffectCause>>,
    /// Each lambda's effects, where they are known, keyed by the lambda.
    pub closure_effects:
        std::collections::BTreeMap<crate::resolver::NodeKey, crate::effect::EffectSet>,
    /// Every transformation chain and whether it fuses (03 §09.04).
    pub pipelines: Vec<crate::effects::Pipeline>,
    /// The calls that start a thread or take a lock (03 §10.01).
    pub thread_sites: Vec<crate::effects::ThreadSiteCall>,
    /// The lambdas a call consumes (03 §09.02).
    pub called_once: std::collections::BTreeSet<crate::resolver::NodeKey>,
    /// Each `parallel for` the iteration rule accepts (03 §10.02).
    pub parallel_loops: Vec<crate::ownership::ParallelLoop>,
    /// The parameters each returned view views, by index (02 §06.01.01).
    pub result_sources: std::collections::BTreeMap<crate::resolver::SymbolKey, Vec<usize>>,
    /// Each pair of index projections the borrow checker compared (07 §16.03).
    pub index_disjointness: Vec<crate::ownership::DisjointnessFact>,
    /// The fields of `this` each method of the package uses (02 §06.01.08).
    pub method_fields:
        std::collections::BTreeMap<crate::resolver::SymbolKey, crate::ownership::FieldUse>,
    /// Every diagnostic from resolution onward, in [`sort_diagnostics`] order.
    pub diagnostics: Vec<Diagnostic>,
}

impl Analysis {
    /// The parts the semantic model is built from.
    #[must_use]
    pub fn checked(&self) -> crate::semantic::Checked<'_> {
        crate::semantic::Checked {
            types: &self.types,
            effects: &self.effects,
            computed_effects: &self.computed_effects,
            effect_causes: &self.effect_causes,
            result_sources: &self.result_sources,
            method_fields: &self.method_fields,
            safety_facts: &self.safety_facts,
            diagnostics: &self.diagnostics,
        }
    }
}

/// A loaded project with every pass run over it.
#[derive(Clone, Debug)]
pub struct CheckedProject {
    pub project: Project,
    pub resolved: ResolvedProject,
    pub analysis: Analysis,
    pub model: SemanticModel,
    /// The pure tests a check left to `struck test`, past its limits
    /// (05 §13.08); `verify` counts them, and a check without it has none.
    pub tests_left: usize,
}

impl CheckedProject {
    /// The program's name, first of its arguments (02 §07.06.10): the
    /// manifest's `name`, else the root folder's, as `struck build` names
    /// the executable.
    #[must_use]
    pub fn program_name(&self) -> String {
        self.resolved
            .manifest
            .as_ref()
            .map(|manifest| manifest.name.clone())
            .unwrap_or_else(|| {
                self.project
                    .root
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "main".to_owned())
            })
    }
}

/// Runs the passes after resolution: types, ownership, then FFI.
#[must_use]
pub fn analyze(resolved: &mut ResolvedProject) -> Analysis {
    analyze_for(resolved, None)
}

/// [`analyze`] for `target`, or the manifest's target when `None`, or the
/// default; the manifest check has already rejected a triple that isn't in
/// the table.
pub fn analyze_for(
    resolved: &mut ResolvedProject,
    target: Option<&'static crate::layout::Target>,
) -> Analysis {
    let mut types = check_types(resolved);
    crate::typecheck::elaborate::elaborate(resolved, &mut types);
    let resolved = &*resolved;
    // Ownership, then effects: the effects pass reads the values each
    // function drops, which the ownership pass finds.
    let (safety, effects) = {
        let lookups = crate::ownership::Lookups::new(resolved, &types);
        let safety = crate::ownership::analyze_safety(&lookups);
        let effects = crate::effects::check_effects(&lookups, &safety.drops);
        (safety, effects)
    };
    let target = target
        .or_else(|| {
            resolved
                .manifest
                .as_ref()
                .and_then(|manifest| crate::layout::target(&manifest.target))
        })
        .unwrap_or_else(crate::layout::default_target);
    let ffi = crate::ffi::validate_ffi_for(resolved, &types, target);
    let table = crate::layout::TypeTable {
        target,
        ..crate::layout::type_table(resolved, &types)
    };
    let captures = crate::semantic::capture_copy_warnings(&types, &table);
    let nesting = resolved
        .modules
        .iter()
        .flat_map(|module| crate::parser::nesting_diagnostics(&module.ast, &module.source));
    let mut diagnostics = resolved.diagnostics.clone();
    diagnostics.extend(types.diagnostics.iter().cloned());
    diagnostics.extend(safety.diagnostics);
    diagnostics.extend(effects.diagnostics);
    diagnostics.extend(ffi);
    diagnostics.extend(captures);
    crate::diagnostic::drop_follow_on_errors(&mut diagnostics);
    // After: a nesting error leaves a whole tree, so it buries nothing.
    diagnostics.extend(nesting);
    // 05 §14.01.09: a dependency's warnings are not shown.
    diagnostics.retain(|diagnostic| {
        diagnostic.severity == crate::diagnostic::Severity::Error
            || !crate::project::packages::is_package_path(&diagnostic.primary.path)
    });
    sort_diagnostics(&mut diagnostics);
    Analysis {
        types,
        safety_facts: safety.facts,
        effects: effects.known,
        computed_effects: effects.computed,
        effect_causes: effects.causes,
        closure_effects: effects.closures,
        pipelines: effects.pipelines,
        thread_sites: effects.thread_sites,
        called_once: safety.called_once,
        parallel_loops: safety.parallel_loops,
        result_sources: safety.result_sources,
        index_disjointness: safety.index_disjointness,
        method_fields: safety.method_fields,
        diagnostics,
    }
}

/// Resolves and analyzes a loaded project and builds its semantic model.
#[must_use]
pub fn check_project(project: Project) -> CheckedProject {
    check_project_for(project, None)
}

/// [`check_project`] for `target` (`struck build --target`), or the
/// manifest's target when `None`.
#[must_use]
pub fn check_project_for(
    project: Project,
    target: Option<&'static crate::layout::Target>,
) -> CheckedProject {
    let mut resolved = resolve_project(&project);
    let analysis = analyze_for(&mut resolved, target);
    let model = build_semantic_model(&resolved, analysis.checked());
    CheckedProject {
        project,
        resolved,
        analysis,
        model,
        tests_left: 0,
    }
}

/// Keeps the last few checked projects and reuses one while every source
/// file's path and contents are unchanged: an editor alternates between the
/// text as written (hover, references) and the text with the word being
/// typed blanked (completion). A first step toward the query-based
/// architecture in 04 §11.
#[derive(Debug, Default)]
pub struct CheckCache {
    recent: Mutex<std::collections::VecDeque<Arc<CheckedProject>>>,
}

/// How many checked projects [`CheckCache`] keeps.
const CHECK_CACHE_SIZE: usize = 4;

impl CheckCache {
    /// Checks `project` with `check`, or returns a kept result if its
    /// sources match.
    pub fn check(
        &self,
        project: Project,
        check: impl FnOnce(Project) -> CheckedProject,
    ) -> Arc<CheckedProject> {
        let mut recent = self
            .recent
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(position) = recent
            .iter()
            .position(|checked| same_sources(&checked.project, &project))
        {
            let checked = recent.remove(position).expect("a kept check");
            recent.push_back(Arc::clone(&checked));
            return checked;
        }
        let checked = Arc::new(check(project));
        if recent.len() == CHECK_CACHE_SIZE {
            recent.pop_front();
        }
        recent.push_back(Arc::clone(&checked));
        checked
    }
}

/// Whether two loaded projects have the same root and the same files, with
/// the same contents. Contents are compared in full, so a hash collision
/// can never serve a stale result.
fn same_sources(left: &Project, right: &Project) -> bool {
    left.root == right.root
        && left.prelude == right.prelude
        && left.manifest.as_ref().map(crate::source::SourceFile::text)
            == right.manifest.as_ref().map(crate::source::SourceFile::text)
        && left.modules.len() == right.modules.len()
        && left
            .modules
            .iter()
            .zip(&right.modules)
            .all(|(left, right)| {
                left.source_path == right.source_path && left.source.text() == right.source.text()
            })
}

#[cfg(test)]
pub(crate) mod stage_compare;
#[cfg(test)]
pub(crate) mod test_helpers;
#[cfg(test)]
pub(crate) mod tests;
