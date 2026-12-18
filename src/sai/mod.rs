use crate::diagnostic::{explain_diagnostic_code, Diagnostic};
use crate::driver::{CheckCache, CheckedProject};
use crate::layout;
use crate::project::{load_project, normalize_source_path, ModuleSource, ProjectError};
use crate::resolver::{SymbolKey, SymbolKind};
use crate::safety::SafetyFact;
use crate::semantic::{
    ExternItemInfo, LayoutFieldType, SemanticModel, Signature, SymbolRef, TypeExpr, TypeRef,
    SUPPORTED_SCHEMA_VERSIONS,
};
use crate::source::SourceFile;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub use at::{LocalBinding, SymbolAt, SymbolAtKind, SymbolAtParams, SymbolAtResult};
pub use changes::{ChangeAnalyzeParams, ChangeAnalyzeResult, ChangeBase, ChangeKind, SymbolChange};
pub use context::{ContextFormat, ContextItem, ContextRenderParams, ContextRenderResult};
pub use describe::{
    ModuleSummary, PackageDependency, PackageFacts, ProjectDescribeParams, ProjectDescribeResult,
};
pub use graph::{
    Direction, EdgeKind, GraphEdge, GraphNode, GraphSummary, SymbolGraphParams, SymbolGraphResult,
};
pub use hints::{Hint, HintKind, HintsListParams, HintsListResult};
pub use implementations::{
    Implementation, SymbolImplementationsParams, SymbolImplementationsResult,
};
pub use imports::{
    ImportedName, ModuleImport, ModuleImportsParams, ModuleImportsResult, ReachedModule,
};
pub use outline::{OutlineSymbol, SymbolOutlineParams, SymbolOutlineResult};
pub use performance::{OptimizationLevel, PerformanceInspectParams, PerformanceInspectResult};
pub use references::{SymbolReference, SymbolReferencesParams, SymbolReferencesResult};
pub(crate) use rename::invalid_name;
pub use scope::{ScopeContext, ScopeName, ScopeNamesParams, ScopeNamesResult};
pub use search::{FoundSymbol, SymbolSearchParams, SymbolSearchResult};
pub use signature::{CallSignature, SignatureHelpParams, SignatureHelpResult, SignatureParameter};
pub use signature_change::{
    ModeChange, ParameterChange, SignatureChangeParams, SignatureChangeResult,
};
pub use test_run::{
    ListedTest, TestListParams, TestListResult, TestRunParams, TestRunResult, TestSelection,
};
pub use tokens::{
    ClassifiedToken, NameKind, NameModifier, TokensClassifyParams, TokensClassifyResult,
};
pub use usage::{MistakeInfo, UsageInfo};

pub const METHODS: &[&str] = &[
    "sai.initialize",
    "symbol.resolve",
    "symbol.inspect",
    "type.inspect",
    "layout.inspect",
    "code.check",
    "code.explain",
    "code.fix",
    "code.format",
    "refactor.rename",
    "symbol.at",
    "symbol.references",
    "scope.names",
    "symbol.outline",
    "signature.help",
    "symbol.search",
    "symbol.implementations",
    "tokens.classify",
    "hints.list",
    "module.imports",
    "symbol.graph",
    "performance.inspect",
    "change.analyze",
    "test.run",
    "test.list",
    "project.describe",
    "context.render",
    "signature.change",
];

const DEFAULT_MAX_BYTES: u32 = 262_144;
const DEFAULT_MAX_ITEMS: u32 = 200;
const MAXIMUM_MAX_BYTES: u32 = 4_194_304;
const MAXIMUM_MAX_ITEMS: u32 = 2_000;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SaiError {
    pub sai_code: String,
    pub details: Value,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SaiCallError {
    MethodNotFound,
    InvalidParams(String),
    Operation(SaiError),
    Internal(String),
}

/// How an SAI error reads to a person: on the command line and in the
/// language server's messages.
pub(crate) fn sai_error(error: &SaiCallError) -> String {
    match error {
        SaiCallError::MethodNotFound => "the SAI method doesn't exist".to_owned(),
        SaiCallError::InvalidParams(message) | SaiCallError::Internal(message) => message.clone(),
        SaiCallError::Operation(error) => format!("{} {}", error.sai_code, error.details),
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResultMeta {
    pub truncated: bool,
    pub continuation: Option<String>,
    /// The project state the result was computed from (1.5.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OutputBudget {
    pub max_bytes: u32,
    pub max_items: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OutputBudgetRequest {
    pub max_bytes: Option<u32>,
    pub max_items: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InitializeParams {
    pub supported_schema_versions: Vec<String>,
    #[serde(default)]
    pub client: Option<ClientInfo>,
    /// The project every later request works on. Defaults to the root the
    /// server was started with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<String>,
    /// Fails with `snapshot.mismatch` unless the project is in this state (1.5.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClientInfo {
    pub name: String,
    pub version: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QueryOptions {
    #[serde(default)]
    output_budget: Option<OutputBudgetRequest>,
    #[serde(default)]
    continuation: Option<String>,
    /// The snapshot the result is computed from, which its continuations
    /// carry; `None` when the project couldn't be loaded.
    #[serde(skip)]
    snapshot: Option<String>,
    /// Whether the result's `meta` shows `snapshot` (schema 1.5.0).
    #[serde(skip)]
    show_snapshot: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolResolveParams {
    pub module: String,
    pub name: String,
    #[serde(default)]
    pub output_budget: Option<OutputBudgetRequest>,
    #[serde(default)]
    pub continuation: Option<String>,
    /// Fails with `snapshot.mismatch` unless the project is in this state (1.5.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolInspectParams {
    pub symbol: SymbolRef,
    /// Adds `usage`: a checked example, mistakes and related symbols
    /// (1.40.0; 05 §13.04).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub examples: bool,
    #[serde(default)]
    pub output_budget: Option<OutputBudgetRequest>,
    #[serde(default)]
    pub continuation: Option<String>,
    /// Fails with `snapshot.mismatch` unless the project is in this state (1.5.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TypeInspectParams {
    pub r#type: TypeRef,
    #[serde(default)]
    pub output_budget: Option<OutputBudgetRequest>,
    #[serde(default)]
    pub continuation: Option<String>,
    /// Fails with `snapshot.mismatch` unless the project is in this state (1.5.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutInspectParams {
    pub r#type: TypeRef,
    /// The target whose ABI the layout is guaranteed under.
    pub target: String,
    #[serde(default)]
    pub output_budget: Option<OutputBudgetRequest>,
    #[serde(default)]
    pub continuation: Option<String>,
    /// Fails with `snapshot.mismatch` unless the project is in this state (1.5.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CodeCheckParams {
    /// Must equal the session root when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<String>,
    #[serde(default)]
    pub sources: Option<Vec<SourceOverlay>>,
    /// Report only the diagnostics that are new since this snapshot, and
    /// those that went away as `fixed` (1.5.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_snapshot: Option<String>,
    #[serde(default)]
    pub output_budget: Option<OutputBudgetRequest>,
    #[serde(default)]
    pub continuation: Option<String>,
    /// Fails with `snapshot.mismatch` unless the project is in this state (1.5.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CodeFixParams {
    /// Must equal the session root when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<String>,
    /// Fails with `snapshot.mismatch` unless the project is in this state (1.5.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CodeFormatParams {
    /// One file to format; every `.sr` and `.srd` file of the project when
    /// left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Return the edits without writing them, as an editor applies them
    /// itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
    /// Text that replaces files on disk, as in `code.check`; only with
    /// `dry_run`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<SourceOverlay>>,
    /// Must equal the session root when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<String>,
    /// Fails with `snapshot.mismatch` unless the project is in this state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RenameParams {
    /// A type, trait, function or value declared in the project.
    pub symbol: SymbolRef,
    pub new_name: String,
    /// Return the edits without writing them, as an editor applies them
    /// itself (1.8.0).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
    /// Text that replaces files on disk, as in `code.check`; only with
    /// `dry_run` (1.8.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<SourceOverlay>>,
    /// Must equal the session root when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<String>,
    /// Fails with `snapshot.mismatch` unless the project is in this state (1.5.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceOverlay {
    pub path: String,
    pub source: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExplainParams {
    pub diagnostic_code: String,
    #[serde(default)]
    pub context: Option<ExplainContext>,
    #[serde(default)]
    pub output_budget: Option<OutputBudgetRequest>,
    #[serde(default)]
    pub continuation: Option<String>,
    /// Fails with `snapshot.mismatch` unless the project is in this state (1.5.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExplainContext {
    pub source: String,
    pub range: crate::source::SourceRange,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InitializeLimits {
    pub default_output_budget: OutputBudget,
    pub maximum_output_budget: OutputBudget,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InitializeResult {
    pub schema_version: String,
    pub compiler_version: String,
    pub methods: Vec<String>,
    pub limits: InitializeLimits,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolResolveResult {
    pub symbol: SymbolRef,
    pub declaration: Option<crate::source::SourceRange>,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolInspectResult {
    pub symbol: SymbolRef,
    pub r#type: Option<TypeExpr>,
    pub signature: Option<Signature>,
    pub ownership: crate::semantic::OwnershipInfo,
    pub effects: crate::semantic::EffectInfo,
    /// Whether an `@effects` states the known effects, or the compiler
    /// computed them from a body (1.21.0; 03 §09.03.01).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects_declared: Option<bool>,
    pub constraints: Vec<String>,
    pub declaration: Option<crate::source::SourceRange>,
    /// The trait whose default body an impl inherits for this method
    /// (1.9.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited_from: Option<SymbolRef>,
    /// The trait a `when` section's method signature comes from, when the
    /// `.srd` doesn't write it (1.22.0; 01 §05.04.06).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_from: Option<SymbolRef>,
    /// The lambdas in the symbol's declaration and their captures.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub closures: Vec<crate::semantic::ClosureInfo>,
    /// The method calls in the symbol's declaration and what each resolved
    /// to (1.5.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub method_calls: Vec<crate::semantic::MethodCallInfo>,
    /// The allocation sites in the symbol's declaration (1.6.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allocations: Vec<crate::semantic::AllocationInfo>,
    /// The assets the symbol's declaration reads (1.41.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<crate::semantic::AssetInfo>,
    /// The transformation chains in the symbol's declaration and whether
    /// each fuses (1.6.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pipelines: Vec<crate::semantic::PipelineInfo>,
    /// The disjointness proof of each O0004 between two index projections
    /// in the declaration (1.7.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub index_disjointness: Vec<crate::disjoint::DisjointnessFact>,
    /// The calls in the declaration that start a thread (1.13.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spawns: Vec<crate::semantic::ThreadSiteInfo>,
    /// The calls in the declaration that take a lock (1.13.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locks: Vec<crate::semantic::ThreadSiteInfo>,
    /// The `parallel for` loops in the declaration the iteration rule
    /// accepted (1.14.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parallel_loops: Vec<crate::semantic::ParallelLoopInfo>,
    /// With `examples` (1.40.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<usage::UsageInfo>,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TypeInspectResult {
    pub r#type: TypeRef,
    /// The type's parameters in order; absent when it has none (1.4.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub type_parameters: Vec<String>,
    pub kind: crate::semantic::TypeDefinitionKind,
    pub fields: Vec<crate::semantic::FieldInfo>,
    pub variants: Vec<crate::semantic::VariantInfo>,
    /// A trait's associated types; absent when there are none (1.4.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub associated_types: Vec<String>,
    /// The traits a type implements; absent when there are none (1.4.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traits: Vec<crate::semantic::TypeExpr>,
    /// A `table` declaration's options; absent for other types (1.6.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<crate::semantic::TableInfo>,
    /// A declared type's `Send` and `Sync` (1.12.0); absent for a
    /// primitive and a trait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_safety: Option<crate::semantic::ThreadSafetyInfo>,
    /// A record's or union's derived traits, and the part that blocks a
    /// missing one (1.24.0; 01 §05.04.07).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_traits: Vec<crate::semantic::DerivedTraitInfo>,
    /// A nominal type's base type (1.28.0; 01 §05.07), or the type an alias
    /// names (1.42.0; 01 §05.08).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<crate::semantic::TypeExpr>,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutInspectResult {
    pub r#type: TypeRef,
    /// The target whose ABI the layout is guaranteed under.
    pub target: String,
    pub representation: crate::layout::Representation,
    pub size: u64,
    pub alignment: u64,
    pub fields: Vec<LayoutFieldInfo>,
    pub padding: u64,
    /// A union's tag and payload; absent for other types (1.6.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub union: Option<crate::layout::UnionFacts>,
    /// A `Table<T>`'s columns (1.6.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<crate::layout::TableFacts>,
    /// The C text of a `Table<T>`'s columns records (1.23.0; 04 §12.06).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub c_declaration: Option<String>,
    pub meta: ResultMeta,
}

/// One field of `layout.inspect`'s result: `crate::layout::LayoutField`,
/// with its type as the negotiated schema writes it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutFieldInfo {
    pub name: String,
    pub offset: u64,
    pub size: u64,
    pub padding: u64,
    pub alignment: u64,
    pub r#type: LayoutFieldType,
}

// Takes `&usize`: serde's `skip_serializing_if` passes the field by reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(count: &usize) -> bool {
    *count == 0
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CodeCheckResult {
    pub diagnostics: Vec<crate::diagnostic::Diagnostic>,
    /// Compiler-established ownership, borrow, lifetime, and destruction facts
    /// for the checked project. Sourced from the same semantic model as
    /// `diagnostics`, so the two never disagree; empty when nothing was
    /// established. Facts the checker could not verify are not fabricated.
    #[serde(default)]
    pub safety_facts: Vec<SafetyFact>,
    /// The `extern` import/export ABI metadata the checker validated, ready for
    /// code generation to consume without re-parsing source; empty when the
    /// project declares no `extern` items.
    #[serde(default)]
    pub extern_items: Vec<ExternItemInfo>,
    pub checked_files: Vec<String>,
    /// The pure tests the check left to `struck test`, past its limits
    /// (05 §13.08); left out when there are none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tests_left: usize,
    /// With `since_snapshot`, the diagnostics that snapshot had and the
    /// project no longer has (1.5.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed: Option<Vec<crate::diagnostic::Diagnostic>>,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CodeFixResult {
    /// The edits written to disk, by path and position in the files as they
    /// were before the fix.
    pub edits: Vec<crate::diagnostic::TextEdit>,
    /// The diagnostics whose proven repair was applied.
    pub fixed: Vec<crate::diagnostic::Diagnostic>,
    /// The diagnostics of the project after the fix.
    pub diagnostics: Vec<crate::diagnostic::Diagnostic>,
    /// The state of the project after the fix.
    pub snapshot: String,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CodeFormatResult {
    /// One edit for each file whose layout changes, replacing its whole
    /// text.
    pub edits: Vec<crate::diagnostic::TextEdit>,
    /// The files left alone because they could not be formatted.
    pub skipped: Vec<FormatSkipped>,
    /// The state of the project after the edits are written; with
    /// `dry_run`, the state they apply to.
    pub snapshot: String,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FormatSkipped {
    pub path: String,
    /// `syntax_error` (the file has a lexical or parse error) or `mismatch`
    /// (the layout would not parse back to the same tree).
    pub reason: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RenameResult {
    /// The edits written to disk, by path and position in the files as they
    /// were before the rename.
    pub edits: Vec<crate::diagnostic::TextEdit>,
    /// The state of the project after the rename.
    pub snapshot: String,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CodeExplainResult {
    pub code: String,
    pub summary: String,
    pub rule: String,
    pub cause: String,
    pub repairs: Vec<crate::diagnostic::Repair>,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum SaiRequest {
    #[serde(rename = "sai.initialize")]
    Initialize(InitializeParams),
    #[serde(rename = "symbol.resolve")]
    SymbolResolve(SymbolResolveParams),
    #[serde(rename = "symbol.inspect")]
    SymbolInspect(SymbolInspectParams),
    #[serde(rename = "type.inspect")]
    TypeInspect(TypeInspectParams),
    #[serde(rename = "layout.inspect")]
    LayoutInspect(LayoutInspectParams),
    #[serde(rename = "code.check")]
    CodeCheck(CodeCheckParams),
    #[serde(rename = "code.explain")]
    CodeExplain(ExplainParams),
    #[serde(rename = "code.fix")]
    CodeFix(CodeFixParams),
    #[serde(rename = "code.format")]
    CodeFormat(CodeFormatParams),
    #[serde(rename = "refactor.rename")]
    Rename(RenameParams),
    #[serde(rename = "symbol.at")]
    SymbolAt(SymbolAtParams),
    #[serde(rename = "symbol.references")]
    SymbolReferences(SymbolReferencesParams),
    #[serde(rename = "scope.names")]
    ScopeNames(ScopeNamesParams),
    #[serde(rename = "symbol.outline")]
    SymbolOutline(SymbolOutlineParams),
    #[serde(rename = "signature.help")]
    SignatureHelp(SignatureHelpParams),
    #[serde(rename = "symbol.search")]
    SymbolSearch(SymbolSearchParams),
    #[serde(rename = "symbol.implementations")]
    SymbolImplementations(SymbolImplementationsParams),
    #[serde(rename = "tokens.classify")]
    TokensClassify(TokensClassifyParams),
    #[serde(rename = "hints.list")]
    HintsList(HintsListParams),
    #[serde(rename = "module.imports")]
    ModuleImports(ModuleImportsParams),
    #[serde(rename = "symbol.graph")]
    SymbolGraph(SymbolGraphParams),
    #[serde(rename = "performance.inspect")]
    PerformanceInspect(PerformanceInspectParams),
    #[serde(rename = "change.analyze")]
    ChangeAnalyze(ChangeAnalyzeParams),
    #[serde(rename = "test.run")]
    TestRun(TestRunParams),
    #[serde(rename = "test.list")]
    TestList(TestListParams),
    #[serde(rename = "project.describe")]
    ProjectDescribe(ProjectDescribeParams),
    #[serde(rename = "context.render")]
    ContextRender(ContextRenderParams),
    #[serde(rename = "signature.change")]
    SignatureChange(SignatureChangeParams),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "method", content = "result", rename_all = "snake_case")]
pub enum SaiResponse {
    #[serde(rename = "sai.initialize")]
    Initialize(InitializeResult),
    #[serde(rename = "symbol.resolve")]
    SymbolResolve(SymbolResolveResult),
    #[serde(rename = "symbol.inspect")]
    SymbolInspect(Box<SymbolInspectResult>),
    #[serde(rename = "type.inspect")]
    TypeInspect(TypeInspectResult),
    #[serde(rename = "layout.inspect")]
    LayoutInspect(LayoutInspectResult),
    #[serde(rename = "code.check")]
    CodeCheck(CodeCheckResult),
    #[serde(rename = "code.explain")]
    CodeExplain(CodeExplainResult),
    #[serde(rename = "code.fix")]
    CodeFix(CodeFixResult),
    #[serde(rename = "code.format")]
    CodeFormat(CodeFormatResult),
    #[serde(rename = "refactor.rename")]
    Rename(RenameResult),
    #[serde(rename = "symbol.at")]
    SymbolAt(SymbolAtResult),
    #[serde(rename = "symbol.references")]
    SymbolReferences(SymbolReferencesResult),
    #[serde(rename = "scope.names")]
    ScopeNames(ScopeNamesResult),
    #[serde(rename = "symbol.outline")]
    SymbolOutline(SymbolOutlineResult),
    #[serde(rename = "signature.help")]
    SignatureHelp(SignatureHelpResult),
    #[serde(rename = "symbol.search")]
    SymbolSearch(SymbolSearchResult),
    #[serde(rename = "symbol.implementations")]
    SymbolImplementations(SymbolImplementationsResult),
    #[serde(rename = "tokens.classify")]
    TokensClassify(TokensClassifyResult),
    #[serde(rename = "hints.list")]
    HintsList(HintsListResult),
    #[serde(rename = "module.imports")]
    ModuleImports(ModuleImportsResult),
    #[serde(rename = "symbol.graph")]
    SymbolGraph(SymbolGraphResult),
    #[serde(rename = "performance.inspect")]
    PerformanceInspect(PerformanceInspectResult),
    #[serde(rename = "change.analyze")]
    ChangeAnalyze(ChangeAnalyzeResult),
    #[serde(rename = "test.run")]
    TestRun(TestRunResult),
    #[serde(rename = "test.list")]
    TestList(TestListResult),
    #[serde(rename = "project.describe")]
    ProjectDescribe(ProjectDescribeResult),
    #[serde(rename = "context.render")]
    ContextRender(ContextRenderResult),
    #[serde(rename = "signature.change")]
    SignatureChange(SignatureChangeResult),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ContinuationState {
    method: String,
    fingerprint: String,
    offsets: BTreeMap<String, usize>,
    /// The snapshot the paged result was computed from (1.5.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    snapshot: Option<String>,
}

#[derive(Clone, Copy, Debug)]
struct EffectiveBudget {
    max_bytes: usize,
    max_items: usize,
}

impl OutputBudget {
    pub const DEFAULT: Self = Self {
        max_bytes: DEFAULT_MAX_BYTES,
        max_items: DEFAULT_MAX_ITEMS,
    };

    pub const MAXIMUM: Self = Self {
        max_bytes: MAXIMUM_MAX_BYTES,
        max_items: MAXIMUM_MAX_ITEMS,
    };
}

impl SaiError {
    fn new(code: &str, details: Value) -> Self {
        Self {
            sai_code: code.to_owned(),
            details,
        }
    }

    fn not_found(code: &str, key: &str, value: impl Into<Value>) -> Self {
        let mut details = serde_json::Map::new();
        details.insert(key.to_owned(), value.into());
        Self::new(code, Value::Object(details))
    }
}

/// The SAI server state: the root of the project every request works on.
/// It is set when the server starts and may be replaced by `sai.initialize`.
#[derive(Debug)]
pub struct Sai {
    project_root: std::sync::RwLock<PathBuf>,
    /// The schema version `sai.initialize` negotiated; the newest before it.
    schema_version: std::sync::RwLock<&'static str>,
    cache: CheckCache,
    history: History,
    pages: Pages,
}

/// The diagnostics of the last few snapshots the server saw, newest last,
/// for `code.check`'s `since_snapshot`.
type History = std::sync::Mutex<std::collections::VecDeque<(String, Vec<Diagnostic>)>>;

/// The last `code.check` result as JSON, keyed by its snapshot and its
/// request without the paging options, so the pages of one result encode
/// it once.
type Pages = std::sync::Mutex<Option<(String, std::sync::Arc<Value>)>>;

/// How many snapshots `History` keeps.
const HISTORY_LENGTH: usize = 16;

/// What one request works with: the session's root, version and caches.
pub(crate) struct Session<'a> {
    root: PathBuf,
    pub(crate) version: &'static str,
    cache: &'a CheckCache,
    history: &'a History,
    pages: &'a Pages,
}

mod at;
mod changes;
mod context;
mod describe;
mod format;
#[cfg(test)]
pub(crate) mod fuzz_tests;
mod graph;
mod handlers;
mod helpers;
mod hints;
mod implementations;
mod imports;
mod outline;
mod performance;
mod references;
mod rename;
mod sai_methods;
mod scope;
mod search;
mod signature;
mod signature_change;
#[cfg(test)]
mod test_helpers;
mod test_run;
#[cfg(test)]
mod tests;
mod tokens;
pub(crate) mod transcript;
mod usage;
