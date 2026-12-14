//! The type checker's fields, grouped by what they are for.

use super::*;

/// One impl that gives a type a method: the trait as written, the method,
/// its receiver and the trait's arguments.
pub(super) type MethodOverload = (String, NodeKey, Option<ReceiverMode>, Vec<Type>);

/// What the project declares: its symbols, types, traits, impls and their
/// bounds. The passes that run before any function body fill it; checking
/// a body only reads it.
#[derive(Default)]
pub(super) struct Declarations {
    pub(super) symbols: BTreeMap<SymbolKey, Symbol>,
    pub(super) type_definitions: BTreeMap<SymbolKey, (usize, TypeDeclaration)>,
    /// Each `type X = T;`, kept apart from the types it names (01 §05.08).
    pub(super) aliases: BTreeMap<SymbolKey, (usize, TypeDeclaration)>,
    pub(super) global_types: BTreeMap<SymbolKey, Type>,
    pub(super) global_mutability: BTreeMap<SymbolKey, bool>,
    /// Shared so a pass can walk it while the checker changes.
    pub(super) functions: std::rc::Rc<Vec<FunctionEntry>>,
    pub(super) destructor_targets: BTreeSet<SymbolKey>,
    /// Each generic function's type parameters and declaring module.
    pub(super) generic_functions: BTreeMap<Generic, (usize, Vec<TypeParameter>)>,
    /// Field types and parameter defaults, converted once where they are
    /// declared; a use substitutes its own arguments into them.
    pub(super) declared_types: HashMap<NodeKey, Type>,
    /// Each trait and the module that declares it.
    pub(super) trait_definitions: BTreeMap<SymbolKey, (usize, TraitDeclaration)>,
    /// The traits declared `@dyn trait`, usable as `dyn Trait`.
    pub(super) dyn_traits: BTreeSet<SymbolKey>,
    /// Each impl's `type Item = …;`, keyed by its type expression, with
    /// the impl's type parameters in order.
    pub(super) associated_bindings: HashMap<NodeKey, (usize, TypeExpression, Vec<NodeKey>)>,
    /// Each trait method's type, converted once.
    pub(super) trait_method_types: HashMap<NodeKey, Type>,
    pub(super) implementations: BTreeSet<Implementation>,
    /// `unsafe when Send`: the capabilities written for each type,
    /// in place of those its parts give (03 §10.01).
    pub(super) manual_capabilities: BTreeMap<SymbolKey, BTreeSet<threads::Capability>>,
    /// Each type parameter's trait bounds, converted.
    pub(super) parameter_bounds: HashMap<NodeKey, Vec<bounds::Bound>>,
    /// The bounds a parameter has through another it declares, never
    /// checked at a call: `T: Integer` gives `T: Add<T, Output = T>`
    /// (01 §05.04.09).
    pub(super) implied_bounds: HashMap<NodeKey, Vec<bounds::Bound>>,
    /// Each method's type, keyed by its declaration: the impls of one
    /// generic trait give a type several methods of one name.
    pub(super) method_node_types: HashMap<NodeKey, Type>,
    /// The trait-impl methods of each method name: the trait as written,
    /// the method's node and how it takes `this`.
    /// The impls of one generic trait that each give a type a method:
    /// the trait as written, the method, its receiver and the trait's
    /// arguments.
    pub(super) method_overloads: BTreeMap<SymbolKey, Vec<MethodOverload>>,
    /// How each method takes `this`, under the name `global_types` uses.
    pub(super) method_receivers: BTreeMap<SymbolKey, ReceiverMode>,
    pub(super) impl_patterns: BTreeMap<NodeKey, (Type, Vec<NodeKey>)>,
    pub(super) impl_trait_arguments: BTreeMap<NodeKey, Vec<Type>>,
    pub(super) copy_types: CopyTypes,
    pub(super) union_codes: BTreeMap<SymbolKey, codes::UnionCodes>,
    pub(super) declared_shapes: BTreeMap<SymbolKey, DeclaredShape>,
    /// Each type parameter's `Fn(A) -> R` bound, converted.
    pub(super) fn_bounds: HashMap<NodeKey, (Vec<Type>, Type)>,
    /// Every impl method, by method name.
    pub(super) impl_methods: BTreeMap<String, Vec<generic_impls::ImplMethod>>,
    /// Each generic impl's target, keyed by its type expression, for the
    /// `Self` written inside the impl.
    pub(super) impl_targets: HashMap<NodeKey, (usize, TypeExpression)>,
    /// Impls that break T0054 or T0055, by module and start, left out of
    /// the trait checks.
    pub(super) invalid_impls: BTreeSet<(usize, u32)>,
    /// Each generic function's `where` predicates on other types
    /// (`Pair<T>: Show`), converted, keyed by the function's node.
    pub(super) where_bounds: HashMap<NodeKey, Vec<(Type, bounds::PredicateBound)>>,
    /// The function node of each generic, for its `where` predicates.
    pub(super) generic_nodes: BTreeMap<Generic, NodeKey>,
    pub(super) inherited: BTreeMap<(NodeKey, String), Vec<(NodeKey, Type)>>,
    /// Each type's parts that a derived impl reaches (01 §05.04.07).
    pub(super) derived_parts: BTreeMap<SymbolKey, Vec<derived::DerivedPart>>,
    /// Each nominal type's parameters and base type, in those parameters
    /// (01 §05.07).
    pub(super) nominal_bases: BTreeMap<SymbolKey, (Vec<NodeKey>, Type)>,
    /// The types and traits being answered, each assumed to hold while its
    /// parts are checked, so a recursive type qualifies.
    pub(super) derived_assumed: std::cell::RefCell<Vec<(Type, String)>>,
}

/// The state of the check in progress: the locals and type variables of
/// the bodies checked so far, and what the expression being checked sits
/// in.
#[derive(Default)]
pub(super) struct InferenceState {
    /// The type of a piped value checked before its stage, by node: the
    /// value is checked once, and its stage's call reads the type here
    /// (06 §15.08 "Pipeline-directed names").
    pub(super) pretyped: HashMap<NodeKey, Type>,
    /// The type of a call's argument inferred to decide whether a nominal
    /// type answers the call (01 §05.07), by node: the call that goes on
    /// reads it here, once.
    pub(super) inferred_ahead: HashMap<NodeKey, Type>,
    /// The next fresh node id of each module, for the qualifiers of short
    /// stages.
    pub(super) next_nodes: HashMap<crate::resolver::ModuleId, u32>,
    pub(super) local_types: BTreeMap<NodeKey, Type>,
    pub(super) local_mutability: BTreeMap<NodeKey, bool>,
    pub(super) substitutions: HashMap<u32, Type>,
    /// How many trials are open ([`Self::begin_trial`]).
    pub(super) trials: usize,
    /// Each binding made inside a trial, with what the variable held before.
    pub(super) trial_log: Vec<(u32, Option<Type>)>,
    pub(super) next_variable: u32,
    pub(super) return_state: Option<ReturnState>,
    /// Set while inferring the operand of `-literal`, whose range is checked
    /// once as a negative value by the enclosing unary expression.
    pub(super) negated_literal: bool,
    /// Where each closure type's lambda (or partial call) is, as
    /// `line:column`, for mismatches between closures that print alike.
    pub(super) closure_sites: HashMap<NodeKey, String>,
    /// `dyn Fn` types by value already reported (T0034): a field type is
    /// converted at every use.
    pub(super) unsized_callables: BTreeSet<NodeKey>,
    /// Variables an ambiguous generic call already reported (T0003), so an
    /// inference site that only waits on them is not reported again.
    pub(super) ambiguous_variables: BTreeSet<u32>,
    /// The generic bodies being checked, innermost last.
    pub(super) generic_scopes: Vec<generics::GenericScope>,
    /// The written result type being converted: the only place `never`
    /// may be written (T0060).
    pub(super) result_type: Option<NodeKey>,
    /// How many references `unify` is inside: a coercion there borrows.
    pub(super) unify_borrowed: u32,
    /// Set while `unify` compares the parts of two types: a borrowed view
    /// coerces only at the top (02 §07.03).
    pub(super) unify_nested: bool,
    /// The expression whose value `unify` meets with its expected type:
    /// a coercion is recorded only there, under its node.
    pub(super) coerced_expression: Option<NodeKey>,
    /// The call argument being checked: an unmarked place given to a `&T`
    /// parameter is borrowed (02 §06.01.06).
    pub(super) argument: Option<NodeKey>,
    /// The value and target of an assignment whose target is a `&mut T`:
    /// a `T` value writes through it (02 §06.01.06).
    pub(super) write_through: Option<(NodeKey, NodeKey)>,
    /// The patterns being checked match a value through a reference, so a
    /// binding of a part that isn't `Copy` views it (02 §06.01.06 "`for`
    /// bindings and patterns").
    pub(super) matched_through: bool,
    /// The value of a `match` arm or `if` branch that no type outside
    /// guides: a dot variant there is told to put a typed branch first
    /// (01 §05.03 "Cheap variants").
    pub(super) unguided_branch: Option<NodeKey>,
    /// The `if`s already counted in a chain of `is` tests (W0008), by
    /// where they start.
    pub(super) is_chain_members: std::collections::BTreeSet<(usize, u32)>,
    /// Each `let` that views its place (02 §06.01.03 "A `let` from a
    /// place"): the binding's range and the place's text, for the error
    /// when a use takes it.
    pub(super) view_lets: BTreeMap<NodeKey, (SourceRange, String)>,
    /// The locals that are views because of how they are bound: parameters
    /// and `for` bindings. A `let` with no type from one of a `Copy` type
    /// copies the value (02 §06.01.04 "A `let` from a place").
    pub(super) mode_views: BTreeSet<NodeKey>,
    /// The operand of the `&` or `&mut` being checked: a `*s` of an
    /// unsized type is a value only there (`&*s`, 02 §07.03).
    pub(super) borrowed_operand: Option<NodeKey>,
    /// The operand of the `move` mark being checked: it is marked, so it
    /// needs no `move` (02 §06.01.06 "Marks at a call").
    pub(super) moved_operand: Option<NodeKey>,
    /// The piped value of the stage being checked as a call, the byte
    /// where its mark is written and how (02 §06.01.06 "Marks at a call",
    /// rule 5).
    pub(super) piped_mark: Option<(NodeKey, u32, &'static str)>,
    /// The expression being inferred and how the one around it uses it:
    /// a column is a value only as a place.
    pub(super) place_use: Option<(NodeKey, tables::PlaceUse)>,
    /// Converting an impl's target or a read parameter's type: `impl<T>
    /// Slice<T>` and `s: Slice<T>` name an unsized type without making a
    /// value of it.
    pub(super) names_unsized: bool,
    /// The aliases whose types are being converted, innermost last: one
    /// that reaches itself (R0029) stops there.
    pub(super) expanding_aliases: Vec<SymbolKey>,
}

/// What can't be decided where it is seen: each list is checked once
/// every body is checked (04 §11.01).
#[derive(Default)]
pub(super) struct Deferred {
    pub(super) inference_sites: Vec<InferenceSite>,
    pub(super) numeric_constraints: Vec<NumericConstraint>,
    pub(super) field_constraints: Vec<FieldConstraint>,
    /// Literal variables of unannotated number bindings (`let i = 0;`),
    /// with whether each is a float; see `literals.rs`.
    pub(super) literal_variables: BTreeMap<u32, bool>,
    pub(super) pending_literal_checks: Vec<literals::PendingLiteralCheck>,
    pub(super) pending_instantiations: Vec<generics::PendingInstantiation>,
    /// A user type's type arguments that hold a closure and no reference:
    /// the type's name, the range, and the arguments, checked for views
    /// once the capture kinds are final (02 §06.01.01 rule 5).
    pub(super) closure_type_arguments: Vec<(String, SourceRange, Vec<Type>)>,
    /// Unifications with a projection whose base is not yet known
    /// (01 §05.06), applied with the bound equations.
    pub(super) projection_equations: Vec<projection::ProjectionEquation>,
    /// Bounds of trait parameters and associated types an impl must meet,
    /// checked once every impl is known.
    pub(super) impl_bound_checks: Vec<traits::ImplBoundCheck>,
    /// Each `impl Copy for T` with its trait's range, checked once every
    /// impl is known.
    pub(super) copy_impls: Vec<(Type, Vec<NodeKey>, SourceRange)>,
    /// Written row types, checked once every type is known.
    pub(super) row_checks: Vec<tables::RowCheck>,
    /// Calls of `Table` operations, checked once their types are known.
    pub(super) table_calls: Vec<tables::TableCall>,
    /// `Send` and `Sync` bounds on types that hold a closure, answered
    /// once captures are final (04 §11.01).
    pub(super) pending_capability_checks: Vec<threads::PendingCapabilityCheck>,
}

/// What the check records for the stages after it: each expression's type,
/// the facts of each call and coercion, and the diagnostics.
#[derive(Default)]
pub(super) struct Output {
    pub(super) expressions: Vec<TypedExpression>,
    /// The type each written alias names, keyed by its type expression,
    /// without the references the use writes (01 §05.08).
    pub(super) alias_expansions: BTreeMap<NodeKey, Type>,
    /// The range expressions (`a..b`). A range has no type of its own, so
    /// the error type recorded for one does not mean an error.
    pub(super) ranges: BTreeSet<NodeKey>,
    pub(super) captures: BTreeMap<NodeKey, Vec<crate::resolver::Capture>>,
    /// The inferred type of each expression, for place checks.
    pub(super) expression_types: HashMap<NodeKey, Type>,
    pub(super) diagnostics: Vec<Diagnostic>,
    /// `&` of a lambda written as a call argument, `apply(&(x) => { … })`:
    /// the only place a lambda may be borrowed without a name.
    pub(super) argument_lambdas: BTreeSet<NodeKey>,
    pub(super) instantiations: BTreeSet<Instantiation>,
    pub(super) type_arguments: BTreeMap<NodeKey, Vec<(NodeKey, Type)>>,
    pub(super) bound_receivers: BTreeMap<NodeKey, ReceiverMode>,
    pub(super) method_calls: BTreeMap<NodeKey, MethodCall>,
    pub(super) text_receivers: BTreeSet<NodeKey>,
    /// Each operator on a type that takes operator traits: the trait
    /// arguments of the impl or bound it calls.
    pub(super) operator_impls: BTreeMap<NodeKey, Vec<Type>>,
    pub(super) pipeline_names: BTreeMap<NodeKey, super::PipelineName>,
    pub(super) allocations: BTreeMap<NodeKey, Allocation>,
    pub(super) asset_reads: BTreeMap<NodeKey, (String, SourceRange)>,
    pub(super) fn_bound_arguments: BTreeSet<NodeKey>,
    /// The call arguments given to a parameter that runs on another thread
    /// (03 §09.02 "Closures that leave their scope").
    pub(super) thread_arguments: BTreeSet<NodeKey>,
    /// The `move` parameters that run on another thread: each function's
    /// key and the parameter's name.
    pub(super) thread_parameters: BTreeSet<(SymbolKey, String)>,
    pub(super) text_calls: BTreeSet<NodeKey>,
    /// Expression statements of type `never` (`panic("…");`): a body
    /// ends there as at a `return`.
    pub(super) diverging: BTreeSet<NodeKey>,
    pub(super) dynamic_coercions: Vec<DynamicCoercion>,
    pub(super) view_coercions: BTreeSet<NodeKey>,
    /// The type of a borrow the checker adds where it also coerces the
    /// value to a view (02 §07.03), by the borrowed node.
    pub(super) lent_types: BTreeMap<NodeKey, Type>,
    /// Each unmarked named place given as an argument, with the type of
    /// its parameter: those of a by-value type that isn't `Copy` become
    /// `TypeCheckOutput::moved_places`.
    pub(super) given_places: Vec<(NodeKey, Type)>,
    /// Each parameter written by value with no mode, with its type: those
    /// of a type that isn't `Copy` become
    /// `TypeCheckOutput::moved_parameters`.
    pub(super) by_value_parameters: Vec<(NodeKey, Type)>,
    /// What `elaborate` changes in the tree (02 §06.01.06).
    pub(super) elaborations: BTreeMap<NodeKey, Elaboration>,
    /// `TypeCheckOutput::written_variants`.
    pub(super) written_variants: BTreeMap<NodeKey, super::WrittenVariant>,
    /// `TypeCheckOutput::positional_patterns`.
    pub(super) positional_patterns: BTreeMap<NodeKey, String>,
    /// `TypeCheckOutput::pattern_references`.
    pub(super) pattern_references: BTreeMap<NodeKey, crate::resolver::ResolvedReference>,
    /// Each `let` from a place its function owns, with the local the place
    /// is rooted at: `elaborate` makes it a view when no use takes it.
    /// `TypeCheckOutput::parameter_modes`.
    pub(super) parameter_modes: BTreeMap<NodeKey, crate::ast::ParameterMode>,
    pub(super) owned_lets: BTreeMap<NodeKey, NodeKey>,
    /// `TypeCheckOutput::let_choices`.
    pub(super) let_choices: BTreeMap<NodeKey, super::LetChoice>,
    /// `TypeCheckOutput::stated_moves`.
    pub(super) stated_moves: BTreeMap<NodeKey, (NodeKey, Diagnostic)>,
    pub(super) nominal_calls: BTreeMap<NodeKey, super::NominalCall>,
    /// The field accesses that name a flattened field of a table.
    pub(super) flattened_columns: BTreeSet<NodeKey>,
}
