use crate::ast::{DeclarationKind, ExternDirection, ExternItem, Function, Literal, TypeDefinition};
use crate::diagnostic::{Diagnostic, Severity};
use crate::resolver::{ReferenceTarget, ResolvedProject, Symbol, SymbolKey, SymbolKind};
use crate::safety::SafetyFact;
use crate::source::SourceRange;
use crate::typecheck::{Type, TypeCheckOutput};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA_VERSION: &str = "1.11.0";
pub const SUPPORTED_SCHEMA_VERSIONS: &[&str] = &[
    "1.48.0", "1.47.0", "1.46.0", "1.45.0", "1.44.0", "1.43.0", "1.42.0", "1.41.0", "1.40.0",
    "1.39.0", "1.38.0", "1.37.0", "1.36.0", "1.35.0", "1.34.0", "1.33.0", "1.32.0", "1.31.0",
    "1.30.0", "1.29.0", "1.28.0", "1.27.0", "1.26.0", "1.25.0", "1.24.0", "1.23.0", "1.22.0",
    "1.21.0", "1.20.0", "1.19.0", "1.18.0", "1.17.0", "1.16.0", "1.15.0", "1.14.0", "1.13.0",
    "1.12.0", "1.11.0", "1.10.0", "1.9.0", "1.8.0", "1.7.0", "1.6.0", "1.5.0", "1.4.0", "1.3.0",
    "1.2.0", "1.1.0", "1.0.0",
];

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticModel {
    pub schema_version: String,
    pub modules: Vec<ModuleInfo>,
    pub symbols: Vec<SymbolInfo>,
    #[serde(default)]
    pub extern_items: Vec<ExternItemInfo>,
    pub types: Vec<TypeInfo>,
    pub expressions: Vec<ExpressionInfo>,
    pub safety_facts: Vec<SafetyFact>,
    pub diagnostics: Vec<Diagnostic>,
}

impl SemanticModel {
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleInfo {
    pub module: String,
    pub source_path: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolRef {
    pub module: String,
    pub name: String,
    pub kind: SemanticSymbolKind,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticSymbolKind {
    Type,
    Function,
    Value,
    Method,
    Variant,
    /// A `trait` (schema 1.4.0).
    Trait,
}

/// The direction of an `extern` item, as recorded for code generation.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternDirectionKind {
    Import,
    Export,
}

/// A single item inside an `extern` block, capturing the ABI metadata code
/// generation needs to link || export the symbol without re-parsing source.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExternItemInfo {
    pub module: String,
    /// The ABI declared by the enclosing `extern` block (e.g. `C`).
    pub abi: String,
    pub kind: SemanticSymbolKind,
    pub direction: ExternDirectionKind,
    pub name: String,
    /// The native symbol name: the `@link_name` override when present,
    /// otherwise the Struck name.
    pub symbol: String,
    /// Whether the item is declared `mut` (imported data only; `false`
    /// otherwise).
    pub mutable: bool,
    pub declaration: Option<SourceRange>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolInfo {
    pub symbol: SymbolRef,
    pub exported: bool,
    pub type_expr: Option<TypeExpr>,
    pub signature: Option<Signature>,
    pub ownership: OwnershipInfo,
    pub effects: EffectInfo,
    /// The effects were computed from a body, not stated by an `@effects`;
    /// `symbol.inspect` gives it as `effects_declared` (1.21.0).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub effects_computed: bool,
    pub constraints: Vec<String>,
    pub declaration: Option<SourceRange>,
    /// The trait whose default body an impl inherits for this method
    /// (1.9.0, left out otherwise).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited_from: Option<SymbolRef>,
    /// The trait a `when` section's method signature comes from, when the
    /// `.srd` doesn't write it (1.22.0, left out otherwise).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_from: Option<SymbolRef>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    pub parameters: Vec<SignatureParameter>,
    pub result: TypeExpr,
    /// The parameters a returned view views, receiver included, as
    /// ownership inferred them (02 §06.01.01 rule 1; 1.20.0). Empty when
    /// the result isn't a view.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignatureParameter {
    pub name: String,
    pub r#type: TypeExpr,
    pub passing: PassingMode,
    /// The mode written before the name (02 §06.01.06; 1.20.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ParameterModeName>,
}

/// A parameter's mode: `x: T`, `mut x: T` or `move x: T`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ParameterModeName {
    Read,
    Mut,
    Move,
}

impl From<crate::ast::ParameterMode> for ParameterModeName {
    fn from(mode: crate::ast::ParameterMode) -> Self {
        match mode {
            crate::ast::ParameterMode::Read => Self::Read,
            crate::ast::ParameterMode::Mut => Self::Mut,
            crate::ast::ParameterMode::Move => Self::Move,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PassingMode {
    Value,
    SharedBorrow,
    MutableBorrow,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OwnershipInfo {
    pub parameters: Vec<OwnershipParameter>,
    pub result_mode: ResultMode,
    /// From 1.45.0, on a method with a `this` or `mut this` receiver of
    /// the package: the fields of `this` a call lends (02 §06.01.08).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver_fields: Option<ReceiverFields>,
}

/// The fields of `this` a method's body reads and writes, or why a call
/// lends the whole receiver (02 §06.01.08).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiverFields {
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OwnershipParameter {
    pub name: String,
    pub mode: PassingMode,
    /// From 1.44.0: the function gives the argument to another thread (03
    /// §09.02 "Closures that leave their scope"). Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_a_thread: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultMode {
    Owned,
    Borrowed,
    Unit,
    Unknown,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EffectInfo {
    pub status: EffectStatus,
    pub names: Vec<String>,
    /// From 1.46.0, on a set computed from a body: where the body gets
    /// each effect (03 §09.03.02). Left out when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<EffectCauseInfo>,
}

/// The first call, drop or use in a body that brings one effect.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EffectCauseInfo {
    pub effect: String,
    /// `calls \`print\``.
    pub what: String,
    pub range: SourceRange,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectStatus {
    Known,
    Unknown,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TypeExpr {
    Primitive {
        name: String,
    },
    Named {
        module: String,
        name: String,
        arguments: Vec<TypeArgument>,
    },
    Reference {
        mutable: bool,
        target: Box<TypeExpr>,
    },
    Function {
        parameters: Vec<TypeExpr>,
        result: Box<TypeExpr>,
    },
    /// A lambda's own type (schema 1.4.0): `lambda` is where the lambda
    /// (or the partial call that made it) is, so two closures with one
    /// signature stay apart, as diagnostics print them.
    Closure {
        lambda: SourceRange,
        parameters: Vec<TypeExpr>,
        result: Box<TypeExpr>,
    },
    DynamicFunction {
        parameters: Vec<TypeExpr>,
        result: Box<TypeExpr>,
        /// The `@effects(...)` names, sorted; absent when there are none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        effects: Vec<String>,
        /// `+ Send + Sync` (schema 1.12.0, 03 §10.01): the capabilities it
        /// states, `Send` first; absent when there are none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        capabilities: Vec<String>,
    },
    /// `dyn Trait<A, Item = T>`: the trait, its arguments and its
    /// associated types by name (absent when there are none).
    DynamicTrait {
        module: String,
        name: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        arguments: Vec<TypeArgument>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        associated: BTreeMap<String, TypeExpr>,
        /// The drop `@effects(...)` names, sorted; absent when there are none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        effects: Vec<String>,
        /// `+ Send + Sync` (schema 1.12.0, 03 §10.01), as on `dynamic_function`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        capabilities: Vec<String>,
    },
    /// A type parameter inside its generic declaration, `T`.
    Parameter {
        name: String,
    },
    /// `(A, B, …)` (schema 1.6.0).
    Tuple {
        elements: Vec<TypeExpr>,
    },
    /// `S.Item` (schema 1.10.0, 01 §05.06): the associated type `associated`
    /// of the trait `module`/`name`, with its `arguments`, that the impl
    /// for `base` binds.
    Projection {
        base: Box<TypeExpr>,
        module: String,
        name: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        arguments: Vec<TypeArgument>,
        associated: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum TypeArgument {
    Type(TypeExpr),
    IntegerConstant { integer_constant: String },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TypeInfo {
    pub r#type: TypeRef,
    /// The type's parameters in order (`Pair<T, U>`); absent when it has
    /// none (schema 1.4.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub type_parameters: Vec<String>,
    pub kind: TypeDefinitionKind,
    pub fields: Vec<FieldInfo>,
    pub variants: Vec<VariantInfo>,
    /// A trait's associated types, in order; absent for a type and when
    /// there are none (schema 1.4.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub associated_types: Vec<String>,
    /// The traits a type implements, with their arguments, sorted; absent
    /// when it implements none (schema 1.4.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traits: Vec<TypeExpr>,
    /// A `table` declaration's storage options; absent for any other type
    /// (schema 1.6.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<TableInfo>,
    /// A declared type's `Send` and `Sync` (schema 1.12.0, 03 §10.01);
    /// absent for a primitive and a trait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_safety: Option<ThreadSafetyInfo>,
    /// A record's or union's derived traits, those no impl writes, in the
    /// order `Clone`, `Eq`, `Ord`, `Show` (SAI 1.24.0, 01 §05.04.07);
    /// absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_traits: Vec<DerivedTraitInfo>,
    /// A nominal type's base type (schema 1.28.0, 01 §05.07); absent for
    /// every other type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<TypeExpr>,
}

/// One trait a type has, or lacks, from its parts (01 §05.04.07).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DerivedTraitInfo {
    pub r#trait: String,
    /// Whether every part has it: for a generic type, where its arguments
    /// do.
    pub derived: bool,
    /// The part that lacks it, when the type lacks it: "its field `owner`
    /// (`String`) has none".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_by: Option<String>,
}

/// Whether values may move to (`send`) or be shared between (`sync`)
/// threads (03 §10.01).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadSafetyInfo {
    pub send: bool,
    pub sync: bool,
    /// For each capability it lacks, the chain of parts behind it;
    /// absent when it has both.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
}

impl From<&crate::typecheck::threads::ThreadSafety> for ThreadSafetyInfo {
    fn from(safety: &crate::typecheck::threads::ThreadSafety) -> Self {
        Self {
            send: safety.send,
            sync: safety.sync,
            reasons: safety.reasons.clone(),
        }
    }
}

/// How a `table` declaration stores its rows (02 §07.01).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TableInfo {
    /// `@handles`: rows have stable generational handles.
    pub handles: bool,
    /// `soa-per-variant` for a table of a union, one sub-table per
    /// variant; absent for a table of a record (schema 1.11.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<String>,
    /// `@sorted`: the key columns, in the order it names them; absent
    /// for a table that is not sorted (schema 1.25.0, 02 §07.02.06).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sorted: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TypeRef {
    pub module: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TypeDefinitionKind {
    Primitive,
    Record,
    Union,
    Schema,
    /// A `trait` (schema 1.4.0).
    Trait,
    /// `type X = nominal T;` (schema 1.28.0, 01 §05.07).
    Nominal,
    /// `type X = T;` (schema 1.42.0, 01 §05.08).
    Alias,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FieldInfo {
    pub name: String,
    pub r#type: Option<TypeExpr>,
    /// `@flatten` on a table's field: one column per subfield; absent
    /// otherwise (schema 1.6.0).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flatten: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VariantInfo {
    pub name: String,
    pub payload_kind: PayloadKind,
    pub fields: Vec<FieldInfo>,
    pub literal_value: Option<LiteralValue>,
    /// The variant's numeric code in decimal, written or implied, when
    /// its union has codes (1.6.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PayloadKind {
    Unit,
    Record,
    Struct,
    Literal,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LiteralValue {
    Integer {
        value: String,
        suffix: Option<String>,
    },
    Float {
        value: String,
        suffix: Option<String>,
    },
    String {
        value: String,
    },
    Character {
        value: String,
    },
    Boolean {
        value: bool,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExpressionInfo {
    pub range: SourceRange,
    pub r#type: Option<TypeExpr>,
}

/// What the passes found, as the model needs it. The driver fills it
/// from its `Analysis`; this module doesn't depend on the driver.
#[derive(Clone, Copy)]
pub struct Checked<'a> {
    pub types: &'a TypeCheckOutput,
    /// Each function's effects, where they are known.
    pub effects: &'a BTreeMap<SymbolKey, crate::effect::EffectSet>,
    /// The functions whose set was computed from a body (03 §09.03.01).
    pub computed_effects: &'a std::collections::BTreeSet<SymbolKey>,
    /// The cause of each computed effect, by function (03 §09.03.02).
    pub effect_causes: &'a BTreeMap<SymbolKey, Vec<crate::effects::EffectCause>>,
    /// The parameters each returned view views, by index.
    pub result_sources: &'a BTreeMap<SymbolKey, Vec<usize>>,
    /// The fields of `this` each method of the package uses.
    pub method_fields: &'a BTreeMap<SymbolKey, crate::ownership::FieldUse>,
    pub safety_facts: &'a [SafetyFact],
    pub diagnostics: &'a [Diagnostic],
}

pub fn build_semantic_model(resolved: &ResolvedProject, analysis: Checked<'_>) -> SemanticModel {
    let checked = analysis.types;
    let mut modules = resolved
        .modules
        .iter()
        .map(|module| ModuleInfo {
            module: module.module_path.join(":"),
            source_path: module.source_path.clone(),
        })
        .collect::<Vec<_>>();
    modules.sort_by(|left, right| {
        (&left.module, &left.source_path).cmp(&(&right.module, &right.source_path))
    });

    let functions = info::FunctionIndex::new(resolved);
    let mut symbols = resolved
        .symbols
        .iter()
        .map(|symbol| symbol_info(&functions, analysis, symbol))
        .collect::<Vec<_>>();
    symbols.sort_by(|left, right| {
        (&left.symbol.module, &left.symbol.name, left.symbol.kind).cmp(&(
            &right.symbol.module,
            &right.symbol.name,
            right.symbol.kind,
        ))
    });

    let mut types = resolved
        .symbols
        .iter()
        .filter(|symbol| symbol.key.module == ["builtin"] && symbol.key.kind == SymbolKind::Type)
        .map(|symbol| TypeInfo {
            r#type: TypeRef {
                module: "builtin".to_owned(),
                name: symbol.key.name.clone(),
            },
            type_parameters: Vec::new(),
            kind: TypeDefinitionKind::Primitive,
            fields: Vec::new(),
            variants: Vec::new(),
            associated_types: Vec::new(),
            traits: Vec::new(),
            table: None,
            thread_safety: None,
            derived_traits: Vec::new(),
            base: None,
        })
        .collect::<Vec<_>>();
    types.extend(
        resolved
            .modules
            .iter()
            .flat_map(|module| type_infos_for_module(resolved, module)),
    );
    // Each variant's numeric code.
    for info in &mut types {
        let key = SymbolKey {
            module: info.r#type.module.split(':').map(str::to_owned).collect(),
            name: info.r#type.name.clone(),
            kind: crate::resolver::SymbolKind::Type,
        };
        if let Some(codes) = checked.union_codes.get(&key) {
            for variant in &mut info.variants {
                variant.code = codes
                    .codes
                    .iter()
                    .find(|(name, _)| *name == variant.name)
                    .map(|(_, code)| code.to_string());
            }
        }
    }
    for info in &mut types {
        if matches!(
            info.kind,
            TypeDefinitionKind::Record | TypeDefinitionKind::Union | TypeDefinitionKind::Nominal
        ) {
            let key = SymbolKey {
                module: info.r#type.module.split(':').map(str::to_owned).collect(),
                name: info.r#type.name.clone(),
                kind: SymbolKind::Type,
            };
            info.thread_safety = checked.thread_safety.get(&key).map(ThreadSafetyInfo::from);
            info.derived_traits = checked
                .derived_traits
                .get(&key)
                .into_iter()
                .flatten()
                .map(|derived| DerivedTraitInfo {
                    r#trait: derived.name.to_owned(),
                    derived: derived.blocked_by.is_none(),
                    blocked_by: derived.blocked_by.clone(),
                })
                .collect();
        }
    }
    // Each implementation, listed on its type in trait order; `Copy` only
    // when the impl is valid (T0052 otherwise).
    for implementation in &checked.implementations {
        let copy = implementation.trait_key.module == [crate::project::PRELUDE_MODULE]
            && implementation.trait_key.name == "Copy";
        let valid = match &implementation.target {
            Type::Named(key, _) => checked.copy_types.contains(key),
            _ => false,
        };
        if copy && !valid {
            continue;
        }
        let target = match type_expr_from_type(checked, &implementation.target) {
            Some(TypeExpr::Named { module, name, .. }) => TypeRef { module, name },
            Some(TypeExpr::Primitive { name }) => TypeRef {
                module: "builtin".to_owned(),
                name,
            },
            _ => continue,
        };
        let trait_type = Type::Named(
            implementation.trait_key.clone(),
            implementation.arguments.clone(),
        );
        if let (Some(info), Some(trait_type)) = (
            types.iter_mut().find(|info| info.r#type == target),
            type_expr_from_type(checked, &trait_type),
        ) {
            info.traits.push(trait_type);
        }
    }
    types.sort_by(|left, right| {
        (&left.r#type.module, &left.r#type.name).cmp(&(&right.r#type.module, &right.r#type.name))
    });

    let mut expressions = checked
        .written_expressions()
        .map(|expression| ExpressionInfo {
            range: expression.range.clone(),
            r#type: type_expr_from_type(checked, &expression.ty),
        })
        .collect::<Vec<_>>();
    expressions.sort_by(|left, right| {
        (&left.range.path, left.range.start_byte, left.range.end_byte).cmp(&(
            &right.range.path,
            right.range.start_byte,
            right.range.end_byte,
        ))
    });

    let diagnostics = analysis.diagnostics.to_vec();

    let mut extern_items = Vec::new();
    for module in &resolved.modules {
        for declaration in &module.ast.declarations {
            let DeclarationKind::Extern(extern_decl) = &declaration.kind else {
                continue;
            };
            for item in &extern_decl.items {
                let kind = match item {
                    ExternItem::Function(_) => SymbolKind::Function,
                    ExternItem::Data(_) => SymbolKind::Value,
                };
                let (direction, name, mutable, symbol, span) = match item {
                    ExternItem::Function(function) => (
                        function.direction,
                        function.name.clone(),
                        false,
                        function
                            .link_name
                            .clone()
                            .unwrap_or_else(|| function.name.clone()),
                        function.span,
                    ),
                    ExternItem::Data(data) => (
                        data.direction,
                        data.name.clone(),
                        data.mutable,
                        data.link_name.clone().unwrap_or_else(|| data.name.clone()),
                        data.span,
                    ),
                };
                extern_items.push(ExternItemInfo {
                    module: module.module_path.join(":"),
                    abi: extern_decl.abi.clone(),
                    kind: match kind {
                        SymbolKind::Function => SemanticSymbolKind::Function,
                        SymbolKind::Value => SemanticSymbolKind::Value,
                        _ => unreachable!("extern items are functions || data"),
                    },
                    direction: match direction {
                        ExternDirection::Import => ExternDirectionKind::Import,
                        ExternDirection::Export => ExternDirectionKind::Export,
                    },
                    name,
                    symbol,
                    mutable,
                    declaration: Some(module.source.range(span)),
                });
            }
        }
    }
    extern_items.sort_by(|left, right| {
        (&left.module, &left.name, &left.symbol).cmp(&(&right.module, &right.name, &right.symbol))
    });

    SemanticModel {
        schema_version: SCHEMA_VERSION.to_owned(),
        modules,
        symbols,
        extern_items,
        types,
        expressions,
        safety_facts: analysis.safety_facts.to_vec(),
        diagnostics,
    }
}

mod calls;
mod closures;
mod info;

#[cfg(test)]
mod test_helpers;

#[cfg(test)]
mod tests;

pub use calls::{
    allocation_facts, asset_facts, method_call_facts, parallel_loop_facts, pipeline_facts,
    thread_site_facts, AllocationInfo, AllocatorInfo, AssetInfo, MethodCallInfo, MethodViaInfo,
    ParallelLoopInfo, ParallelPlaceInfo, PipelineInfo, ThreadSiteInfo,
};

fn is_unsized_view(target: &TypeExpr) -> bool {
    match target {
        TypeExpr::Primitive { name } => name == "str",
        TypeExpr::Named { name, .. } => name == "Slice",
        _ => false,
    }
}

/// The text a diagnostic would print for a semantic type.
pub fn type_expr_text(ty: &TypeExpr) -> String {
    let list = |types: &[TypeExpr]| {
        types
            .iter()
            .map(type_expr_text)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let arguments = |arguments: &[TypeArgument]| {
        arguments
            .iter()
            .map(|argument| match argument {
                TypeArgument::Type(ty) => type_expr_text(ty),
                TypeArgument::IntegerConstant { integer_constant } => integer_constant.clone(),
            })
            .collect::<Vec<_>>()
    };
    match ty {
        TypeExpr::Primitive { name } | TypeExpr::Parameter { name } => name.clone(),
        TypeExpr::Named {
            module,
            name,
            arguments: named,
        } => {
            let base = if module.is_empty() {
                name.clone()
            } else {
                format!("{module}:{name}")
            };
            let named = arguments(named);
            if named.is_empty() {
                base
            } else {
                format!("{base}<{}>", named.join(", "))
            }
        }
        // A read view of `str` or a slice is written bare (02 §06.01.07).
        TypeExpr::Reference {
            mutable: false,
            target,
        } if is_unsized_view(target) => type_expr_text(target),
        // 02 §06.01.07: a writable slice is `SliceMut<T>`.
        TypeExpr::Reference {
            mutable: true,
            target,
        } if matches!(&**target, TypeExpr::Named { name, .. } if name == "Slice") => {
            type_expr_text(target).replacen("Slice<", "SliceMut<", 1)
        }
        TypeExpr::Reference { mutable, target } => format!(
            "{}<{}>",
            if *mutable { "ViewMut" } else { "View" },
            type_expr_text(target)
        ),
        TypeExpr::Function { parameters, result } => {
            format!("Fn({}) -> {}", list(parameters), type_expr_text(result))
        }
        TypeExpr::Tuple { elements } => format!("({})", list(elements)),
        TypeExpr::Projection {
            base, associated, ..
        } => format!("{}.{associated}", type_expr_text(base)),
        TypeExpr::Closure {
            parameters, result, ..
        } => format!(
            "closure({}) -> {}",
            list(parameters),
            type_expr_text(result)
        ),
        TypeExpr::DynamicFunction {
            parameters,
            result,
            effects,
            capabilities,
        } => {
            let effects = if effects.is_empty() {
                String::new()
            } else {
                format!(" @effects({})", effects.join(", "))
            };
            let capabilities: String = capabilities
                .iter()
                .map(|name| format!(" + {name}"))
                .collect();
            format!(
                "dyn Fn({}) -> {}{capabilities}{effects}",
                list(parameters),
                type_expr_text(result)
            )
        }
        TypeExpr::DynamicTrait {
            name,
            arguments: dynamic,
            associated,
            capabilities,
            ..
        } => {
            let mut parts = arguments(dynamic);
            parts.extend(
                associated
                    .iter()
                    .map(|(name, ty)| format!("{name} = {}", type_expr_text(ty))),
            );
            let capabilities: String = capabilities
                .iter()
                .map(|name| format!(" + {name}"))
                .collect();
            if parts.is_empty() {
                format!("dyn {name}{capabilities}")
            } else {
                format!("dyn {name}<{}>{capabilities}", parts.join(", "))
            }
        }
    }
}

/// `ty` as the semantic model writes it; `None` for an unknown or an error.
pub fn type_expr(
    checked: &crate::typecheck::TypeCheckOutput,
    ty: &crate::typecheck::Type,
) -> Option<TypeExpr> {
    info::type_expr_from_type(checked, ty)
}
pub use closures::{
    capture_copy_warnings, closure_facts, CaptureInfo, CaptureKindInfo, ClosureInfo,
    EnvironmentField, EnvironmentLayout, LayoutFieldType, CAPTURE_COPY_THRESHOLD,
};
pub(crate) use info::{function_for_symbol, signature_from, symbol_kind};
use info::{symbol_info, type_expr_from_type, type_infos_for_module};
