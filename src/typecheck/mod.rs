use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::effect::EffectSet;
use crate::resolver::{NodeKey, ReferenceTarget, ResolvedProject, Symbol, SymbolKey};
use crate::source::{SourceRange, Span};
use std::collections::{BTreeMap, BTreeSet, HashMap};

mod aliases;
mod assets;
mod bits;
mod bounds;
mod broken;
mod state;
pub use broken::Broken;
pub(crate) mod chains;
mod closures;
pub(crate) mod codes;
pub(crate) use closures::{is_copy_type, NUMBER_BOUNDS};
pub use closures::{CopyRule, CopyTypes};
mod constants;
mod constraints;
mod copy;
mod defaults;
pub(crate) mod derived;
mod fn_bounds;
mod funcs;
pub(crate) mod generic_impls;
mod generics;
pub use generics::is_unsized_view_target;
mod globals;
pub(crate) use generics::{holds_borrow, substitute};
pub use generics::{Generic, Instantiation};
pub(crate) use infer::sequence_element;
pub(crate) mod conversions;
pub mod elaborate;
mod infer;
mod let_views;
mod literals;
mod match_arm;
mod modes;
mod names;
mod nominal;
pub use nominal::{crossing_base, nominal_layers, NominalCall};
mod operators;
mod parallel;
mod places;
mod projection;
mod stages;
pub(crate) use projection::normalize_projections;
mod leaving_closures;
mod propagation;
mod setup;
mod symbols;
pub(crate) mod tables;
pub(crate) mod texts;
pub(crate) mod threads;
mod traits;
mod variants;
pub use traits::Implementation;

/// Infers and checks types. Ownership and FFI checks run after this, in
/// the driver.
pub fn check_types(project: &ResolvedProject) -> TypeCheckOutput {
    TypeChecker::new(project).check()
}
/// The one field a nominal value has after the check (01 §05.07): the
/// stages after the checker see `type X = nominal T;` as a record of a `T`.
/// The checker gives it no field, so no source names it.
pub const NOMINAL_FIELD: &str = "base";

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Type {
    Unit,
    /// The result of a call that never returns, such as `panic(message)`
    /// (03 §09.05). It meets every type, so it can stand where any value is
    /// expected.
    Never,
    Bool,
    Char,
    Str,
    Integer {
        signed: bool,
        bits: u16,
    },
    Isize,
    Usize,
    Float {
        bits: u8,
    },
    /// A declared type with its generic arguments, empty when it has none
    /// (01 §05.05). A variant's arguments are its union's.
    Named(SymbolKey, Vec<Type>),
    /// A type parameter inside its generic declaration, identified by its
    /// declaring node (01 §05.05). It is rigid: it equals only itself.
    /// `bounds` are the prelude bounds it declares (`Copy`), sorted.
    Parameter {
        node: NodeKey,
        name: String,
        bounds: Vec<String>,
    },
    Reference {
        mutable: bool,
        target: Box<Type>,
    },
    Function(Vec<Type>, Box<Type>),
    /// `(A, B, …)`: two or more elements.
    Tuple(Vec<Type>),
    /// A lambda's own concrete type: two lambdas never share one, even
    /// with the same signature (03 §09.02). A partial application `f($, 1)`
    /// is a closure too (03 §09.01).
    Closure {
        /// The lambda, or the partially applied call, that makes it.
        lambda: NodeKey,
        parameters: Vec<Type>,
        result: Box<Type>,
        /// The type arguments of the generic bodies around the lambda,
        /// outermost first: the same lambda in `make::<i32>` and
        /// `make::<bool>` makes two types.
        generics: Vec<Type>,
    },
    /// `dyn Fn(A) -> R @effects(...)`: any callable with this signature,
    /// called by dynamic dispatch (03 §09.01). It has no size of its own, so
    /// it appears behind a reference. A closure or function value coerces
    /// to it. `effects` is sorted; the effects stage checks it.
    DynamicFunction {
        parameters: Vec<Type>,
        result: Box<Type>,
        effects: EffectSet,
        /// `+ Send`, `+ Sync`: the thread capabilities it states (03 §10.01).
        capabilities: Capabilities,
    },
    /// `dyn Trait<A, Item = T>` (01 §05.04): any type that implements an
    /// `@dyn` trait, its methods called by dynamic dispatch. Like `dyn Fn`
    /// it has no size of its own. `associated` names every associated type
    /// of the trait, sorted by name.
    DynamicTrait {
        trait_key: SymbolKey,
        arguments: Vec<Type>,
        associated: Vec<(String, Type)>,
        /// `@effects(io)`: what dropping it may do, sorted (03 §09.03). A
        /// value coerced to it has a destructor with no others (O0019).
        effects: EffectSet,
        /// `+ Send`, `+ Sync`: the thread capabilities it states (03 §10.01).
        capabilities: Capabilities,
    },
    /// `S.Item` (01 §05.06): the associated type `associated` that the
    /// impl of `trait_key<arguments>` for `base` binds. With a type
    /// parameter for `base` it is rigid: it equals only the same
    /// projection of the same parameter. Once `base` is known it is the
    /// type the matching impl binds; the checker replaces it then, so the
    /// stages after it never see one with a known base.
    Projection {
        base: Box<Type>,
        trait_key: SymbolKey,
        arguments: Vec<Type>,
        associated: String,
    },
    /// The constant length of `Array<T, N>` (02 §07.03), its only use: a
    /// constant argument stands nowhere else.
    Length(u64),
    Variable(u32),
    Error,
}

impl Type {
    /// A `dyn Trait`'s arguments, then its associated types; empty for
    /// every other type.
    pub(crate) fn dynamic_trait_types(&self) -> Vec<&Type> {
        match self {
            Type::DynamicTrait {
                arguments,
                associated,
                ..
            } => arguments
                .iter()
                .chain(associated.iter().map(|(_, ty)| ty))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// `self` with `f` applied to a `dyn Trait`'s arguments and associated
    /// types.
    pub(crate) fn map_dynamic_trait(&self, mut f: impl FnMut(&Type) -> Type) -> Type {
        match self {
            Type::DynamicTrait {
                trait_key,
                arguments,
                associated,
                effects,
                capabilities,
            } => Type::DynamicTrait {
                trait_key: trait_key.clone(),
                arguments: arguments.iter().map(&mut f).collect(),
                associated: associated
                    .iter()
                    .map(|(name, ty)| (name.clone(), f(ty)))
                    .collect(),
                effects: *effects,
                capabilities: *capabilities,
            },
            other => other.clone(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TypedExpression {
    pub node: NodeKey,
    pub range: SourceRange,
    pub ty: Type,
}

/// A change to the tree that a call's modes decide (02 §06.01.06).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Elaboration {
    /// The argument is borrowed: a `mut` mark becomes `&mut`, and an
    /// unmarked place given to a `&T` parameter is wrapped in `&`.
    Borrow { mutable: bool },
    /// A `Box<T>` given to a `&T` parameter: wrapped in `*`, then in `&`
    /// or `&mut`.
    BorrowThrough { mutable: bool },
    /// The value is read through its reference: wrapped in `*`.
    Read,
    /// The value is read through that many references (`&&T` as `T`):
    /// wrapped in `*` that many times.
    ReadThrough(u32),
    /// A `&mut T` place lent on (02 §06.01.06 "Lending at a call"):
    /// wrapped in `*`, then in `&` or `&mut`. `through` reads a `&Box<T>`
    /// as a `&T`: wrapped in `*` twice.
    Reborrow { mutable: bool, through: bool },
    /// The mark is dropped and its operand takes its place.
    Unmark,
    /// A `let` from a place behind a reference views it: the binding
    /// becomes `let ref`. A pattern binding that views its part becomes
    /// `ref name`.
    ViewBinding,
    /// A `mut name` pattern that meets a `&mut T` binds it as it is.
    BindAsIs,
}

/// A value coerced to `dyn Fn(...) @effects(...)` or to
/// `dyn Trait @effects(...)`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DynamicCoercion {
    /// The expression coerced.
    pub node: NodeKey,
    /// Its range, for the diagnostics.
    pub range: SourceRange,
    /// A `Type::Closure` or `Type::Function` for a `dyn Fn`; any type that
    /// implements the trait for a `dyn Trait`.
    pub source: Type,
    /// The `dyn Fn(...)` or `dyn Trait` it becomes.
    pub target: Type,
    pub effects: EffectSet,
    /// Whether the target is a `dyn Fn`, whose effects are also its
    /// calls' (O0017), rather than a `dyn Trait`.
    pub callable: bool,
    /// Whether the value is owned through the `dyn` (`Box<dyn Show>`),
    /// not borrowed (`&dyn Show`): only then does dropping the `dyn` run
    /// its destructor, whose effects must be stated (O0019).
    pub owned: bool,
}

/// The methods of a `@dyn` trait some value is coerced to, in declaration
/// order, which is the order of a vtable's slots (04 §11.02).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DynamicTraitMethods {
    /// The trait's type parameters, as the method types name them; a
    /// `dyn` type's arguments stand for them, in order.
    pub parameters: Vec<NodeKey>,
    /// The trait's associated types by name; a `dyn` type pins each.
    pub associated: Vec<(String, NodeKey)>,
    /// Each method's name and type, without `this`.
    pub methods: Vec<(String, Type)>,
}

/// Where a method call's method comes from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MethodVia {
    /// The type's own `impl Type`.
    Inherent,
    /// An `impl Trait for Type`, a prelude trait's builtin impl included.
    Impl,
    /// A type parameter's bound or a `where` predicate.
    Bound,
    /// A `dyn Trait`'s vtable.
    Dynamic,
}

/// A pipeline stage written with an unqualified name that the checker found
/// in the namespace of the piped value's type (06 §15.08
/// "Pipeline-directed names"): [`elaborate::elaborate`] writes the stage
/// as the call `Owner.name(...)` the stages after the checker read.
/// A variant written in a short form (01 §05.03 "Cheap variants").
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WrittenVariant {
    /// The variant's key, `Option.Some`.
    pub variant: SymbolKey,
    /// The field a positional payload gives.
    pub field: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PipelineName {
    /// The stage's name, as written.
    pub range: SourceRange,
    /// The type whose function the stage calls.
    pub owner: SymbolKey,
    /// The node of the qualifier the source doesn't write.
    pub qualifier: NodeId,
    /// For a stage written without parentheses (`v |> len`), the node of
    /// the call it becomes.
    pub call: Option<NodeId>,
}

/// One method call as the checker resolved it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MethodCall {
    /// The callee, `receiver.name`.
    pub range: SourceRange,
    pub name: String,
    pub via: MethodVia,
    /// The trait as written (`Show`, `Sequence<Item = i32>`); `None` for
    /// an inherent method.
    pub trait_name: Option<String>,
    /// The trait's arguments, in the caller's type parameters: the impl
    /// or bound the call goes through. Empty for an inherent
    /// method or a trait without parameters.
    pub trait_arguments: Vec<Type>,
}

/// One allocation site: a box constructor call.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Allocation {
    /// The callee, `Box.new`.
    pub range: SourceRange,
    /// The allocator type, `Global` or `Arena` (`Error` if unknown).
    pub allocator: Type,
    /// `Box.tryNew`/`tryNewIn`: gives the value back instead of aborting.
    pub fallible: bool,
}

/// A declared type's body as checked types: its parameters' nodes in
/// order, then its fields or variants.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeclaredShape {
    pub parameters: Vec<NodeKey>,
    pub body: ShapeBody,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ShapeBody {
    /// A record's or schema's fields, in declaration order.
    Record(Vec<ShapeField>),
    /// Each variant's name and payload fields; `None` for a unit, code or
    /// literal variant.
    Union(Vec<(String, Option<Vec<ShapeField>>)>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShapeField {
    pub name: String,
    pub ty: Type,
    pub flatten: bool,
}

/// The choice a `let` from a place made (02 §06.01.04 "A `let` from a
/// place" rule 6).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LetChoice {
    /// The binding's name.
    pub name: String,
    /// The place as written: `entry.name`.
    pub place: String,
    /// The `let` statement.
    pub binding: SourceRange,
    /// The place the `let` reads.
    pub value: SourceRange,
    /// Why the `let` moves the place; `None` when it views it.
    pub moves_because: Option<String>,
}

impl LetChoice {
    /// The related location an error that follows from the choice adds.
    pub fn note(&self) -> crate::diagnostic::RelatedLocation {
        let message = match &self.moves_because {
            None => format!(
                "`{}` is a view of `{}` here, because no use takes it",
                self.name, self.place
            ),
            Some(reason) => format!(
                "`{}` takes `{}` here, because {reason}",
                self.name, self.place
            ),
        };
        crate::diagnostic::RelatedLocation {
            message,
            range: self.binding.clone(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct TypeCheckOutput {
    /// The code the later passes skip (04 §11.01 "What an error switches
    /// off").
    pub broken: Broken,
    /// The type each written alias names, keyed by its type expression,
    /// without the references the use writes (01 §05.08): a
    /// pass that reads a written type reads an alias's here.
    pub alias_expansions: BTreeMap<NodeKey, Type>,
    pub symbol_types: BTreeMap<SymbolKey, Type>,
    /// The type of each local, keyed by the node that declares it.
    pub local_types: BTreeMap<NodeKey, Type>,
    /// Each method body's signature, keyed by its function node: its
    /// parameters after a declared receiver, whose type is in
    /// `local_types`, and its result (for lowering).
    pub method_types: BTreeMap<NodeKey, Type>,
    pub expressions: Vec<TypedExpression>,
    /// Each node's first record in `expressions`, by position, built on
    /// first use: the semantic model finds a closure's lambda by it
    /// (04 §11.01.03 "What the numbers say").
    pub expression_positions: std::sync::OnceLock<HashMap<NodeKey, usize>>,
    /// Each lambda's captures, with kinds from the captured types and uses.
    pub captures: BTreeMap<NodeKey, Vec<crate::resolver::Capture>>,
    /// Each generic declaration's uses with their type arguments.
    pub instantiations: BTreeSet<Instantiation>,
    /// The type arguments of each use of a generic function, keyed by the
    /// name expression, each paired with its type parameter's node.
    pub type_arguments: BTreeMap<NodeKey, Vec<(NodeKey, Type)>>,
    /// Each `impl Trait for Type` that names a trait, sorted.
    pub implementations: BTreeSet<Implementation>,
    /// How each method called through a trait bound takes `this`, keyed
    /// by the receiver expression (`s` in `s.next()`).
    pub bound_receivers: BTreeMap<NodeKey, ReceiverMode>,
    /// Each method call, keyed by its callee expression.
    pub method_calls: BTreeMap<NodeKey, MethodCall>,
    /// Each method call on a `String` receiver that runs a `this` method of
    /// `str`, the `String` read as its text, keyed by the receiver
    /// expression (02 §07.06.15).
    pub text_receivers: BTreeSet<NodeKey>,
    /// Each operator on a type that takes operator traits (01 §05.04.02),
    /// by the operator's node (a compound assignment's by its target):
    /// the trait arguments of the impl or bound it calls, in the caller's
    /// type parameters.
    pub operator_impls: BTreeMap<NodeKey, Vec<Type>>,
    /// Each short pipeline stage, keyed by its name expression (06 §15.08
    /// "Pipeline-directed names").
    pub pipeline_names: BTreeMap<NodeKey, PipelineName>,
    /// Each generic impl's target as a pattern over its type parameters
    /// (`Tagged<T, i32>`, `T` for a blanket impl), keyed by the target's
    /// type expression, with the parameters in order: a receiver's type binds them.
    pub impl_patterns: BTreeMap<NodeKey, (Type, Vec<NodeKey>)>,
    /// The arguments each impl of a generic trait gives the trait, keyed
    /// by the impl's target expression, in the impl's own
    /// parameters: a call's `trait_arguments` pick between a type's impls.
    pub impl_trait_arguments: BTreeMap<NodeKey, Vec<Type>>,
    /// Each allocation site, keyed by its callee expression.
    pub allocations: BTreeMap<NodeKey, Allocation>,
    /// Each call that reads an asset the manifest lists, keyed by the
    /// call: the asset's name and the call's range (02 §08.02.03).
    pub asset_reads: BTreeMap<NodeKey, (String, SourceRange)>,
    /// The user types with a valid `impl Copy`, and their variants: their values are copied instead of moved.
    pub copy_types: CopyTypes,
    /// The numeric codes of each union whose variants carry no data.
    pub union_codes: BTreeMap<SymbolKey, codes::UnionCodes>,
    /// Each declared type's fields or variants as checked types, for
    /// layout.
    pub declared_shapes: BTreeMap<SymbolKey, DeclaredShape>,
    /// The call arguments passed for an `Fn`-bounded type parameter: a generic body may call them more than once.
    pub fn_bound_arguments: BTreeSet<NodeKey>,
    /// The call arguments given to a parameter that runs on another thread
    /// (03 §09.02 "Closures that leave their scope").
    pub thread_arguments: BTreeSet<NodeKey>,
    /// The `move` parameters that run on another thread: each function's
    /// key and the parameter's name.
    pub thread_parameters: BTreeSet<(SymbolKey, String)>,
    /// Each `Union.toText(value)` call, by its call expression: its `str`
    /// is static text, borrowing nothing (06 §15.05.01 "Text").
    pub text_calls: BTreeSet<NodeKey>,
    /// Each place a closure or function value becomes a `dyn Fn`: the
    /// range checked, the coerced type and the `dyn Fn`'s effects (the effects
    /// stage checks them).
    pub dynamic_coercions: Vec<DynamicCoercion>,
    /// Each place a borrowed `Vec` or `Array` passes as a `&Slice<T>`, or a
    /// `&String` as a `&str` (02 §07.03): native code converts it there.
    pub view_coercions: BTreeSet<NodeKey>,
    /// The type of a borrow the checker adds where it also coerces the
    /// value to a view, as a `&Slice<T>` or a `&str` (02 §07.03), by the
    /// borrowed node: the type the added `&` node has.
    pub lent_types: BTreeMap<NodeKey, Type>,
    /// Each named place given with no mark to a by-value parameter of a
    /// type that isn't `Copy`: the argument a `move` mark states (02
    /// §06.01.06 "Marks at a call").
    pub moved_places: BTreeSet<NodeKey>,
    /// Each parameter written by value with no mode, of a type that isn't
    /// `Copy`: the parameter a `move` mode states (02 §06.01.06 "Modes").
    pub moved_parameters: BTreeSet<NodeKey>,
    /// Each parameter's mode as written, functions' and lambdas', by its
    /// node (02 §06.01.06 "Modes"), for the semantic model.
    pub parameter_modes: BTreeMap<NodeKey, crate::ast::ParameterMode>,
    /// The nodes [`elaborate::elaborate`] added: a borrow or a read the
    /// source doesn't write (02 §06.01.06).
    pub elaborated: BTreeSet<NodeKey>,
    /// The borrows, reads and marks the checker decided, by node: what
    /// [`elaborate::elaborate`] changes in the tree (02 §06.01.06).
    pub elaborations: BTreeMap<NodeKey, Elaboration>,
    /// Each variant written without its union, `.Some(n)`, or by position,
    /// `Option.Some(n)`, keyed by its expression: the variant, and the
    /// field a position names (01 §05.03 "Cheap variants").
    /// [`elaborate::elaborate`] writes the qualified record or name.
    pub written_variants: BTreeMap<NodeKey, WrittenVariant>,
    /// The field each positional pattern payload, `Some(n)`, names, keyed
    /// by its pattern.
    pub positional_patterns: BTreeMap<NodeKey, String>,
    /// The variant each pattern named without its union, `.Some(n)` or
    /// `Some(n)`, names, at the name's text: the resolver can't resolve
    /// it, since the union is the matched value's type (01 §05.03 "Cheap
    /// variants").
    pub pattern_references: BTreeMap<NodeKey, crate::resolver::ResolvedReference>,
    /// Each `let` from a place its function owns, with the local the place
    /// is rooted at (02 §06.01.04 "A `let` from a place").
    pub owned_lets: BTreeMap<NodeKey, NodeKey>,
    /// What each `let` from a place chose, view or move, so an error that
    /// follows from the choice names it (02 §06.01.04 "A `let` from a
    /// place" rule 6).
    pub let_choices: BTreeMap<NodeKey, LetChoice>,
    /// Each `let name = move place;` whose place, without `move`, could be
    /// viewed, with its root and the W0004 it gets when no use needs the
    /// `move` (02 §06.01.04 "A `let` from a place", rule 5).
    pub stated_moves: BTreeMap<NodeKey, (NodeKey, Diagnostic)>,
    /// The methods of each `@dyn` trait a value is coerced to.
    pub dynamic_traits: BTreeMap<SymbolKey, DynamicTraitMethods>,
    /// Each declared type's `Send` and `Sync` (03 §10.01), its type
    /// parameters with only their declared bounds.
    pub thread_safety: BTreeMap<SymbolKey, threads::ThreadSafety>,
    /// Each record's and union's derived traits (01 §05.04.07): those no
    /// impl writes.
    pub derived_traits: BTreeMap<SymbolKey, Vec<derived::DerivedTrait>>,
    /// Each `@sorted` table row type's key columns, in order
    /// (02 §07.02.06).
    pub sort_keys: BTreeMap<SymbolKey, Vec<String>>,
    /// Each lambda's `Send` and `Sync`, from its final captures.
    pub closure_thread_safety: BTreeMap<NodeKey, threads::ThreadSafety>,
    /// Each method an impl inherits from its trait's default,
    /// keyed by the impl's target type expression and the method's name:
    /// the impl's type for each parameter of the default body (`Self`, the
    /// trait's own, its associated types), in terms of the impl's own.
    pub inherited: BTreeMap<(NodeKey, String), Vec<(NodeKey, Type)>>,
    /// Each call a nominal type answers (01 §05.07), keyed by the call:
    /// `elaborate` turns it into a record form.
    pub nominal_calls: BTreeMap<NodeKey, NominalCall>,
    pub diagnostics: Vec<Diagnostic>,
}
#[derive(Clone)]
struct FunctionEntry {
    module_index: usize,
    function: Function,
    key: SymbolKey,
    receiver: Option<Type>,
    /// Whether the `this` receiver local is mutable (`&mut Self` and `Self`
    /// receivers allow field assignment; omitted and `&Self` receivers don't).
    receiver_mutable: bool,
    exported: bool,
    /// The type parameters of the impl a method is declared in.
    impl_parameters: Vec<TypeParameter>,
}

struct ReturnState {
    ty: Type,
    value_count: usize,
}

struct InferenceSite {
    ty: Type,
    range: SourceRange,
    name: String,
}

struct NumericConstraint {
    ty: Type,
    range: SourceRange,
    context: String,
    /// The operator needs an integer: a bit operator (01 §05.04.08).
    integer: bool,
}

struct FieldConstraint {
    module_index: usize,
    receiver: Type,
    result: Type,
    name: String,
    span: Span,
    type_qualifier: bool,
    /// Set when the access is a method call's callee: what a bound's
    /// method needs once the receiver turns out to be a type parameter.
    call: Option<DeferredCall>,
    /// Set for a short pipeline stage whose piped value's type was still
    /// unknown: the stage, checked once the type is known (06 §15.08
    /// "Pipeline-directed names").
    stage: Option<Box<stages::DeferredStage>>,
}

/// A method call on a receiver whose type was still unknown: the callee's
/// key and what [`places::ReceiverFacts`] says about the receiver.
struct DeferredCall {
    site: NodeKey,
    receiver: places::ReceiverFacts,
}

/// The resolver's references, and the type each short pipeline stage was
/// found in (06 §15.08 "Pipeline-directed names"): the stage is checked as
/// the call `Type.name(...)`, whose qualifier the source doesn't write.
struct References<'a> {
    written: &'a BTreeMap<NodeKey, ReferenceTarget>,
    qualifiers: BTreeMap<NodeKey, ReferenceTarget>,
}

impl References<'_> {
    fn get(&self, key: &NodeKey) -> Option<&ReferenceTarget> {
        self.written.get(key).or_else(|| self.qualifiers.get(key))
    }
}

struct TypeChecker<'a> {
    project: &'a ResolvedProject,
    references: References<'a>,
    declarations: state::Declarations,
    state: state::InferenceState,
    deferred: state::Deferred,
    output: state::Output,
    /// The trait defaults each schema impl inherits, keyed by the impl's
    /// address in the tree, computed once per check (01 §05.04).
    inherited_defaults: std::cell::OnceCell<HashMap<usize, Vec<&'a crate::ast::Function>>>,
    /// Each named type's thread capabilities, once decided (03 §10.01).
    capability_memo: std::cell::RefCell<threads::CapabilityMemo>,
    /// Each type's derived traits, once decided (01 §05.04.07).
    derived_memo: std::cell::RefCell<derived::DerivedMemo>,
}

impl<'a> TypeChecker<'a> {
    /// Reports the error `code` at `range`.
    pub(super) fn error(&mut self, code: &str, message: impl Into<String>, range: SourceRange) {
        self.output
            .diagnostics
            .push(Diagnostic::error(code, message, range));
    }

    fn new(project: &'a ResolvedProject) -> Self {
        let symbols = project
            .symbols
            .iter()
            .map(|symbol| (symbol.key.clone(), symbol.clone()))
            .collect();
        Self {
            project,
            references: References {
                written: &project.reference_index,
                qualifiers: BTreeMap::new(),
            },
            declarations: state::Declarations {
                symbols,
                ..Default::default()
            },
            state: state::InferenceState::default(),
            deferred: state::Deferred::default(),
            output: state::Output::default(),
            inherited_defaults: std::cell::OnceCell::new(),
            capability_memo: std::cell::RefCell::default(),
            derived_memo: std::cell::RefCell::default(),
        }
    }

    /// The nodes whose type, once resolved, is a value that isn't `Copy`:
    /// giving one moves it (02 §06.01.06 "Modes").
    fn taking_ownership(&mut self, nodes: Vec<(NodeKey, Type)>) -> BTreeSet<NodeKey> {
        nodes
            .into_iter()
            .filter(|(_, ty)| {
                let ty = self.resolve_type(ty);
                !matches!(
                    ty,
                    Type::Reference { .. } | Type::Error | Type::Never | Type::Variable(_)
                ) && !closures::is_copy_type(&ty, &self.declarations.copy_types)
            })
            .map(|(node, _)| node)
            .collect()
    }

    fn check(mut self) -> TypeCheckOutput {
        // Traits first: a field's `dyn Trait` needs to know it is `@dyn`.
        self.collect_traits();
        self.collect_type_definitions();
        self.declare_copy_facts();
        self.check_declared_signatures();
        self.declare_symbols();
        self.convert_bounds();
        self.check_dyn_traits();
        self.check_trait_impls();
        self.check_given_from_impls();
        self.collect_derived_parts();
        self.check_global_bindings();
        self.check_global_cycles();
        self.check_functions();
        self.default_literal_variables();
        self.check_field_constraints();
        self.check_numeric_constraints();
        self.apply_bound_equations(0);
        self.apply_projection_equations();
        self.check_instantiations();
        self.apply_projection_equations();
        // Bodies checked per instantiation may bind new literal variables.
        self.default_literal_variables();
        self.check_unresolved_inference_sites();
        self.check_tables();
        self.leaving_captures();
        self.finish_captures();
        self.check_closure_type_arguments();
        self.check_capabilities();
        let thread_safety = self.thread_safety_of_types();
        let closure_thread_safety = self.thread_safety_of_closures();
        let derived_traits = self.derived_traits_of_types();
        let sort_keys = self.sort_keys();

        self.output.expressions = std::mem::take(&mut self.output.expressions)
            .into_iter()
            .map(|mut expression| {
                expression.ty = self.resolve_type(&expression.ty);
                expression
            })
            .collect();
        self.output.expressions.sort_by(|left, right| {
            (&left.range.path, left.range.start_byte, left.range.end_byte).cmp(&(
                &right.range.path,
                right.range.start_byte,
                right.range.end_byte,
            ))
        });
        crate::diagnostic::sort_diagnostics(&mut self.output.diagnostics);
        let symbol_types = self
            .declarations
            .global_types
            .iter()
            .map(|(key, ty)| (key.clone(), self.resolve_type(ty)))
            .collect();
        let local_types = std::mem::take(&mut self.state.local_types)
            .into_iter()
            .map(|(key, ty)| (key, self.resolve_type(&ty)))
            .collect();
        let allocations = std::mem::take(&mut self.output.allocations)
            .into_iter()
            .map(|(key, site)| {
                let allocator = self.resolve_type(&site.allocator);
                (key, Allocation { allocator, ..site })
            })
            .collect();
        let dynamic_traits = self.dynamic_trait_methods();
        let dynamic_coercions = std::mem::take(&mut self.output.dynamic_coercions)
            .into_iter()
            .map(|coercion| DynamicCoercion {
                source: self.resolve_type(&coercion.source),
                target: self.resolve_type(&coercion.target),
                ..coercion
            })
            .collect();
        let method_types = self
            .declarations
            .method_node_types
            .iter()
            .map(|(key, ty)| (*key, self.resolve_type(ty)))
            .collect();
        let inherited = std::mem::take(&mut self.declarations.inherited)
            .into_iter()
            .map(|(key, map)| {
                let map = map
                    .into_iter()
                    .map(|(node, ty)| (node, self.resolve_type(&ty)))
                    .collect();
                (key, map)
            })
            .collect();
        let broken = Broken::find(
            self.project,
            &self.output.diagnostics,
            &self.output.expressions,
            &self.output.ranges,
        );
        let lent_types = std::mem::take(&mut self.output.lent_types)
            .into_iter()
            .map(|(node, ty)| (node, self.resolve_type(&ty)))
            .collect();
        let given_places = std::mem::take(&mut self.output.given_places)
            .into_iter()
            // A place the checker reads or borrows is not given whole.
            .filter(|(node, _)| !self.output.elaborations.contains_key(node))
            .collect();
        let moved_places = self.taking_ownership(given_places);
        let operator_impls = std::mem::take(&mut self.output.operator_impls)
            .into_iter()
            .map(|(node, arguments)| {
                let arguments = arguments.iter().map(|ty| self.resolve_type(ty)).collect();
                (node, arguments)
            })
            .collect();
        let by_value_parameters = std::mem::take(&mut self.output.by_value_parameters);
        let moved_parameters = self.taking_ownership(by_value_parameters);
        TypeCheckOutput {
            broken,
            alias_expansions: self.output.alias_expansions,
            symbol_types,
            local_types,
            method_types,
            expressions: self.output.expressions,
            expression_positions: std::sync::OnceLock::new(),
            captures: self.output.captures,
            instantiations: self.output.instantiations,
            type_arguments: self.output.type_arguments,
            implementations: self.declarations.implementations,
            bound_receivers: self.output.bound_receivers,
            method_calls: self.output.method_calls,
            text_receivers: self.output.text_receivers,
            operator_impls,
            pipeline_names: self.output.pipeline_names,
            impl_patterns: self.declarations.impl_patterns,
            impl_trait_arguments: self.declarations.impl_trait_arguments,
            allocations,
            asset_reads: std::mem::take(&mut self.output.asset_reads),
            copy_types: self.declarations.copy_types,
            union_codes: self.declarations.union_codes,
            declared_shapes: self.declarations.declared_shapes,
            fn_bound_arguments: self.output.fn_bound_arguments,
            thread_arguments: self.output.thread_arguments,
            thread_parameters: self.output.thread_parameters,
            text_calls: self.output.text_calls,
            dynamic_coercions,
            view_coercions: self.output.view_coercions,
            lent_types,
            moved_places,
            moved_parameters,
            elaborated: BTreeSet::new(),
            elaborations: self.output.elaborations,
            written_variants: self.output.written_variants,
            positional_patterns: self.output.positional_patterns,
            pattern_references: self.output.pattern_references,
            owned_lets: self.output.owned_lets,
            let_choices: self.output.let_choices,
            stated_moves: self.output.stated_moves,
            parameter_modes: self.output.parameter_modes,
            dynamic_traits,
            thread_safety,
            derived_traits,
            sort_keys,
            closure_thread_safety,
            inherited,
            nominal_calls: self.output.nominal_calls,
            diagnostics: self.output.diagnostics,
        }
    }
}

fn unwrap_reference_type(ty: Type) -> Type {
    let mut current = ty;
    while let Type::Reference { target, .. } = current {
        current = *target;
    }
    current
}

/// `ty` with its references and read-through types followed, for field
/// access and method calls: a box or an `Rc` is followed as a reference
/// is (02 §06.04, 02 §07.06), unless `keeps` says the type has the member
/// itself. A boxed `dyn` stays as it is: its calls go through the box.
fn unwrap_pointer_type(ty: Type, keeps: &dyn Fn(&SymbolKey) -> bool) -> Type {
    let mut current = unwrap_reference_type(ty);
    loop {
        match current {
            Type::Named(ref key, ref arguments)
                if read_through(key).is_some()
                    && !keeps(key)
                    && arguments.first().is_some_and(|inner| {
                        !matches!(
                            inner,
                            Type::DynamicFunction { .. }
                                | Type::DynamicTrait { .. }
                                | Type::Variable(_)
                        )
                    }) =>
            {
                current = unwrap_reference_type(arguments[0].clone());
            }
            other => return other,
        }
    }
}

/// Whether every path through `block` returns or reaches an expression
/// statement that `diverges` (one of type `never`).
fn block_always_returns(block: &Block, diverges: &dyn Fn(&Expression) -> bool) -> bool {
    block.statements.iter().any(|statement| match statement {
        Statement::Return { .. } => true,
        Statement::Expression { expression, .. } => {
            diverges(expression) || expression_always_returns(expression, diverges)
        }
        Statement::If {
            then_block,
            else_block: Some(else_block),
            ..
        } => {
            block_always_returns(then_block, diverges) && block_always_returns(else_block, diverges)
        }
        Statement::Unsafe { block, .. } => block_always_returns(block, diverges),
        _ => false,
    })
}

/// Whether evaluating `expression` as a statement always returns: a
/// `match` whose every arm returns.
fn expression_always_returns(
    expression: &Expression,
    diverges: &dyn Fn(&Expression) -> bool,
) -> bool {
    match &expression.kind {
        // A let-else's `else` block leaves, or T0096 says so: the rest of
        // the block decides (06 §15.10 "Let-else").
        ExpressionKind::Match { arms, .. } if arms.first().is_some_and(|arm| arm.from_let_else) => {
            block_always_returns(&arms[0].block, diverges)
        }
        ExpressionKind::Match { arms, .. } => {
            !arms.is_empty()
                && arms
                    .iter()
                    .all(|arm| block_always_returns(&arm.block, diverges))
        }
        _ => false,
    }
}

fn global_reference(target: &ReferenceTarget) -> Option<&SymbolKey> {
    match target {
        ReferenceTarget::Global(key) => Some(key),
        ReferenceTarget::Local { .. } => None,
        ReferenceTarget::GlobalVariant(_, _) => None,
    }
}

/// The type whose methods a value of `ty` has: a named type's key, or the
/// builtin key of a primitive (`impl Double for i32`).
pub(crate) fn method_owner(ty: &Type) -> Option<SymbolKey> {
    if let Type::Named(key, _) = ty {
        return Some(key.clone());
    }
    let name = display_type(ty);
    (primitive_type(&name).as_ref() == Some(ty)).then(|| SymbolKey {
        module: vec!["builtin".to_owned()],
        name,
        kind: crate::resolver::SymbolKind::Type,
    })
}

/// The type whose method `name` a value of `ty` calls: [`method_owner`],
/// except that a value typed as one variant calls its union's method when
/// the variant has none of that name (06 §15.06). `has_method` says
/// whether a type declares a method itself.
pub(crate) fn method_owner_for(
    ty: &Type,
    name: &str,
    has_method: &dyn Fn(&SymbolKey, &str) -> bool,
) -> Option<SymbolKey> {
    let owner = method_owner(ty)?;
    let crate::resolver::SymbolKind::Variant = owner.kind else {
        return Some(owner);
    };
    let Some((union, _)) = owner.split_member() else {
        return Some(owner);
    };
    let union = SymbolKey {
        module: owner.module.clone(),
        name: union.to_owned(),
        kind: crate::resolver::SymbolKind::Type,
    };
    Some(if !has_method(&owner, name) && has_method(&union, name) {
        union
    } else {
        owner
    })
}

/// Whether `name` is a number type's name (`i64`, `usize`, `f32`), for
/// the conversions the interpreter runs and lowering lowers.
pub(crate) fn is_number_type_name(name: &str) -> bool {
    primitive_type(name).is_some_and(|ty| {
        matches!(
            ty,
            Type::Integer { .. } | Type::Isize | Type::Usize | Type::Float { .. }
        )
    })
}

/// The built-in type `name` names. The one table of primitive names:
/// layout, FFI and SAI read it too.
pub fn primitive_type(name: &str) -> Option<Type> {
    Some(match name {
        "unit" => Type::Unit,
        "never" => Type::Never,
        "bool" => Type::Bool,
        "char" => Type::Char,
        "str" => Type::Str,
        "i8" => Type::Integer {
            signed: true,
            bits: 8,
        },
        "i16" => Type::Integer {
            signed: true,
            bits: 16,
        },
        "i32" => Type::Integer {
            signed: true,
            bits: 32,
        },
        "i64" => Type::Integer {
            signed: true,
            bits: 64,
        },
        "i128" => Type::Integer {
            signed: true,
            bits: 128,
        },
        "u8" => Type::Integer {
            signed: false,
            bits: 8,
        },
        "u16" => Type::Integer {
            signed: false,
            bits: 16,
        },
        "u32" => Type::Integer {
            signed: false,
            bits: 32,
        },
        "u64" => Type::Integer {
            signed: false,
            bits: 64,
        },
        "u128" => Type::Integer {
            signed: false,
            bits: 128,
        },
        "isize" => Type::Isize,
        "usize" => Type::Usize,
        "f16" => Type::Float { bits: 16 },
        "f32" => Type::Float { bits: 32 },
        "f64" => Type::Float { bits: 64 },
        _ => return None,
    })
}

fn integer_suffix(raw: &str) -> Option<&str> {
    [
        "isize", "usize", "i128", "u128", "i64", "u64", "i32", "u32", "i16", "u16", "i8", "u8",
    ]
    .into_iter()
    .find(|suffix| raw.ends_with(suffix))
}

fn float_suffix(raw: &str) -> Option<&str> {
    ["f32", "f64"]
        .into_iter()
        .find(|suffix| raw.ends_with(suffix))
}

/// A number type: arithmetic, comparison and literals. `f16` is stored
/// and converted only, so it is no number (06 §15.09.06).
pub(crate) fn is_numeric(ty: &Type) -> bool {
    matches!(ty, Type::Integer { .. } | Type::Isize | Type::Usize) || is_float(ty)
}

/// `f32` or `f64`: a float that computes. `f16` is stored only.
pub(crate) fn is_float(ty: &Type) -> bool {
    matches!(ty, Type::Float { bits: 32 | 64 })
}

/// `f16`, the 16-bit float for storage (06 §15.09.06).
pub(crate) const HALF: Type = Type::Float { bits: 16 };

/// Every variable left in `ty`.
fn unresolved_variables(ty: &Type, found: &mut BTreeSet<u32>) {
    match ty {
        Type::Variable(id) => {
            found.insert(*id);
        }
        Type::Function(parameters, result)
        | Type::Closure {
            parameters, result, ..
        }
        | Type::DynamicFunction {
            parameters, result, ..
        } => {
            for parameter in parameters {
                unresolved_variables(parameter, found);
            }
            unresolved_variables(result, found);
        }
        Type::Reference { target, .. } => unresolved_variables(target, found),
        Type::DynamicTrait { .. } => {
            for ty in ty.dynamic_trait_types() {
                unresolved_variables(ty, found);
            }
        }
        Type::Named(_, arguments) | Type::Tuple(arguments) => {
            for argument in arguments {
                unresolved_variables(argument, found);
            }
        }
        _ => {}
    }
}

fn contains_unresolved_variable(ty: &Type) -> bool {
    match ty {
        Type::Variable(_) => true,
        Type::Function(parameters, result)
        | Type::Closure {
            parameters, result, ..
        }
        | Type::DynamicFunction {
            parameters, result, ..
        } => {
            parameters.iter().any(contains_unresolved_variable)
                || contains_unresolved_variable(result)
        }
        Type::Reference { target, .. } => contains_unresolved_variable(target),
        Type::Named(_, arguments) | Type::Tuple(arguments) => {
            arguments.iter().any(contains_unresolved_variable)
        }
        Type::Projection {
            base, arguments, ..
        } => {
            contains_unresolved_variable(base) || arguments.iter().any(contains_unresolved_variable)
        }
        Type::DynamicTrait { .. } => ty
            .dynamic_trait_types()
            .into_iter()
            .any(contains_unresolved_variable),
        _ => false,
    }
}

pub(crate) fn display_type(ty: &Type) -> String {
    display_type_with(ty, &TypeText::DIAGNOSTIC)
}

/// `ty` as layout writes it (`layout::type_name`).
pub(crate) fn layout_type_name(ty: &Type) -> String {
    display_type_with(ty, &TypeText::LAYOUT)
}

/// `ty` as source writes it (`View<Point>`, `str`, `Slice<i32>`), or
/// `None` when source has no name for it (02 §06.01.07).
pub(crate) fn source_type(ty: &Type) -> Option<String> {
    let text = display_type_with(ty, &TypeText::SOURCE);
    (!text.contains('?')).then_some(text)
}

/// How [`display_type_with`] writes a type. The one place a type becomes
/// text; a new way to write one is a field here, not a second printer.
struct TypeText<'a> {
    /// Write a named type with its module path (`geometry:Point`).
    modules: bool,
    /// Write functions, closures, `dyn` types and unknowns out. Without
    /// it each is `?`: layout has no name for them.
    callables: bool,
    /// Where a closure's lambda is (`3:14`), to print
    /// `closure at 3:14 () -> i32`.
    closure_at: &'a dyn Fn(&NodeKey) -> Option<String>,
    /// Write a reference as a view type (`View<T>`, `ViewMut<T>`, `str`).
    views: bool,
}

impl TypeText<'_> {
    const DIAGNOSTIC: Self = TypeText {
        modules: true,
        callables: true,
        closure_at: &|_| None,
        views: true,
    };
    const LAYOUT: Self = TypeText {
        modules: false,
        callables: false,
        closure_at: &|_| None,
        views: false,
    };
    const SOURCE: Self = TypeText {
        modules: false,
        callables: false,
        closure_at: &|_| None,
        views: true,
    };
}

fn display_type_with(ty: &Type, text: &TypeText<'_>) -> String {
    let closure_at = text.closure_at;
    match ty {
        Type::Function(..)
        | Type::Closure { .. }
        | Type::DynamicFunction { .. }
        | Type::DynamicTrait { .. }
        | Type::Variable(_)
        | Type::Error
            if !text.callables =>
        {
            "?".to_owned()
        }
        Type::Unit => "unit".to_owned(),
        Type::Never => "never".to_owned(),
        Type::Bool => "bool".to_owned(),
        Type::Char => "char".to_owned(),
        Type::Str => "str".to_owned(),
        Type::Length(length) => length.to_string(),
        Type::Integer { signed, bits } => {
            format!("{}{bits}", if *signed { "i" } else { "u" })
        }
        Type::Isize => "isize".to_owned(),
        Type::Usize => "usize".to_owned(),
        Type::Float { bits } => format!("f{bits}"),
        Type::Named(key, arguments) => {
            let name = if key.module.is_empty() || !text.modules {
                key.name.clone()
            } else {
                format!("{}:{}", key.module.join(":"), key.name)
            };
            if arguments.is_empty() {
                name
            } else {
                format!(
                    "{name}<{}>",
                    arguments
                        .iter()
                        .map(|ty| display_type_with(ty, text))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        Type::Parameter { name, .. } => name.clone(),
        Type::Projection {
            base, associated, ..
        } => format!("{}.{associated}", display_type_with(base, text)),
        Type::Tuple(elements) => format!(
            "({})",
            elements
                .iter()
                .map(|ty| display_type_with(ty, text))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Type::Reference { mutable, target } if text.views => {
            let inner = display_type_with(target, text);
            let unsized_view = matches!(&**target, Type::Str)
                || matches!(&**target, Type::Named(key, _) if key.name == "Slice");
            if unsized_view && !*mutable {
                inner
            } else if unsized_view && matches!(&**target, Type::Named(..)) {
                // 02 §06.01.07: a writable slice is `SliceMut<T>`.
                inner.replacen("Slice<", "SliceMut<", 1)
            } else if *mutable {
                format!("ViewMut<{inner}>")
            } else {
                format!("View<{inner}>")
            }
        }
        Type::Reference { mutable, target } => format!(
            "&{}{}",
            if *mutable { "mut " } else { "" },
            display_type_with(target, text)
        ),
        Type::Function(parameters, result) => format!(
            "Fn({}) -> {}",
            parameters
                .iter()
                .map(|ty| display_type_with(ty, text))
                .collect::<Vec<_>>()
                .join(", "),
            display_type_with(result, text)
        ),
        Type::Closure {
            lambda,
            parameters,
            result,
            ..
        } => format!(
            "closure{}({}) -> {}",
            closure_at(lambda).map_or_else(String::new, |at| format!(" at {at} ")),
            parameters
                .iter()
                .map(|ty| display_type_with(ty, text))
                .collect::<Vec<_>>()
                .join(", "),
            display_type_with(result, text)
        ),
        Type::DynamicFunction {
            parameters,
            result,
            effects,
            capabilities,
        } => {
            let effects = if effects.is_empty() {
                String::new()
            } else {
                format!(" @effects({})", effects.listed())
            };
            format!(
                "dyn Fn({}) -> {}{}{effects}",
                parameters
                    .iter()
                    .map(|ty| display_type_with(ty, text))
                    .collect::<Vec<_>>()
                    .join(", "),
                display_type_with(result, text),
                capabilities.written()
            )
        }
        Type::DynamicTrait {
            trait_key,
            arguments,
            associated,
            effects,
            capabilities,
        } => {
            let parts: Vec<String> = arguments
                .iter()
                .map(|ty| display_type_with(ty, text))
                .chain(
                    associated
                        .iter()
                        .map(|(name, ty)| format!("{name} = {}", display_type_with(ty, text))),
                )
                .collect();
            let mut written = if parts.is_empty() {
                format!("dyn {}", trait_key.name)
            } else {
                format!("dyn {}<{}>", trait_key.name, parts.join(", "))
            };
            written.push_str(&capabilities.written());
            if !effects.is_empty() {
                written = format!("{written} @effects({})", effects.listed());
            }
            written
        }
        // An unknown prints as `_`, as the turbofish hint writes it.
        Type::Variable(_) => "_".to_owned(),
        Type::Error => "<error>".to_owned(),
    }
}

#[cfg(test)]
mod tests;

use crate::integer::literal_value as integer_literal_value;

/// The largest positive value and the largest negative magnitude of an
/// integer type, or `None` for a non-integer type.
fn integer_limits(ty: &Type) -> Option<(u128, u128)> {
    let (signed, bits) = match ty {
        Type::Integer { signed, bits } => (*signed, u32::from(*bits)),
        Type::Isize => (true, 64),
        Type::Usize => (false, 64),
        _ => return None,
    };
    Some(if signed {
        let magnitude = 1u128 << (bits - 1);
        (magnitude - 1, magnitude)
    } else if bits == 128 {
        (u128::MAX, 0)
    } else {
        ((1u128 << bits) - 1, 0)
    })
}

/// The parameters and result of a type that can be called: a function, a
/// closure, or a `dyn Fn` behind any number of references.
/// Whether `key` is the prelude's `Box`, which the checker knows: only
/// `Box.new` builds one, and its argument may be a `dyn Fn` by value.
/// Whether `key` is the prelude type `name`.
pub(crate) fn is_prelude_type(key: &SymbolKey, name: &str) -> bool {
    key.kind == crate::resolver::SymbolKind::Type
        && key.name == name
        && key.module == [crate::project::PRELUDE_MODULE]
}

/// `Some(writable)` when `key` is a prelude type that reads through to
/// its value (02 §06.04, 02 §07.06).
pub(crate) fn read_through(key: &SymbolKey) -> Option<bool> {
    read_through_entry(key).map(|entry| entry.writable)
}

/// `key`'s read-through entry, when it is a prelude type that has one.
pub(crate) fn read_through_entry(
    key: &SymbolKey,
) -> Option<&'static crate::project::known::ReadThrough> {
    if key.kind != crate::resolver::SymbolKind::Type
        || key.module != [crate::project::PRELUDE_MODULE]
    {
        return None;
    }
    crate::project::read_through(&key.name)
}

/// Whether an assignment to a place of type `key` writes the value it
/// reads through to: `Box`, `RefMut` and the write guards (02 §06.02).
pub(crate) fn writes_through(key: &SymbolKey) -> bool {
    read_through(key) == Some(true)
}

/// `Some((writable, target))` when `ty` is a raw pointer, `Pointer<T>`
/// or `PointerMut<T>` (02 §06.06).
pub(crate) fn raw_pointer(ty: &Type) -> Option<(bool, &Type)> {
    let Type::Named(key, arguments) = ty else {
        return None;
    };
    let writable = if is_prelude_type(key, "PointerMut") {
        true
    } else if is_prelude_type(key, "Pointer") {
        false
    } else {
        return None;
    };
    arguments.first().map(|target| (writable, target))
}

/// The raw pointer `ty` is or, for `Option` of one, holds: either crosses
/// to C as one address, null for `None` (02 §06.06).
pub(crate) fn crossing_raw_pointer(ty: &Type) -> Option<(bool, &Type)> {
    if let Type::Named(key, arguments) = ty {
        if is_prelude_type(key, "Option") {
            return arguments.first().and_then(raw_pointer);
        }
    }
    raw_pointer(ty)
}

/// Whether `ty` is a `Handle<T>` or `Option` of one: either crosses to C
/// by value as one `u64`, 0 for `None` (04 §12.06).
pub(crate) fn crossing_handle(ty: &Type) -> bool {
    let handle = |ty: &Type| matches!(ty, Type::Named(key, _) if is_prelude_type(key, "Handle"));
    match ty {
        Type::Named(key, arguments) if is_prelude_type(key, "Option") => {
            arguments.first().is_some_and(handle)
        }
        ty => handle(ty),
    }
}

/// What C sees of `ty` when it is a table or a row view (04 §12.06): its
/// row type, and for a row view whether it is `RowMut`.
pub(crate) fn crossing_table(ty: &Type) -> Option<(TableCrossing, &Type)> {
    let Type::Named(key, arguments) = ty else {
        return None;
    };
    let crossing = if is_prelude_type(key, "Table") {
        TableCrossing::Table
    } else if is_prelude_type(key, "Row") {
        TableCrossing::Row
    } else if is_prelude_type(key, "RowMut") {
        TableCrossing::RowMut
    } else {
        return None;
    };
    Some((crossing, arguments.first()?))
}

/// How a table-shaped value crosses to C (04 §12.06).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TableCrossing {
    Table,
    Row,
    RowMut,
}

pub(crate) fn is_box(key: &SymbolKey) -> bool {
    key.kind == crate::resolver::SymbolKind::Type
        && key.name == "Box"
        && key.module == [crate::project::PRELUDE_MODULE]
}

/// Whether `name` is one of the functions that build a box (02 §07.06):
/// `new`, `newIn`, `tryNew`, `tryNewIn`.
pub(crate) fn is_box_constructor_name(name: &str) -> bool {
    crate::project::known("Box", name).is_some()
}

/// Whether calling `key` allocates, the `alloc` effect: a box constructor
/// or a collection operation that grows or builds one (02 §07.06), `try`
/// forms included. The operations are listed in `project::KNOWN`.
pub(crate) fn allocates(key: &SymbolKey) -> bool {
    key.module == [crate::project::PRELUDE_MODULE]
        && crate::project::known_qualified(&key.name).is_some_and(|known| known.allocates)
}

/// Whether calling `key` may wait, the `block` effect (03 §09.03): joining a
/// thread. The operations are listed in `project::KNOWN`.
pub(crate) fn blocks(key: &SymbolKey) -> bool {
    key.module == [crate::project::PRELUDE_MODULE]
        && crate::project::known_qualified(&key.name).is_some_and(|known| known.blocks)
}

/// Whether calling `key` is unsafe, the `unsafe` effect: a raw pointer's
/// `read`, `write`, `offset` or `cast` (02 §06.06). The operations are
/// listed in `project::KNOWN`.
pub(crate) fn is_unsafe_operation(key: &SymbolKey) -> bool {
    key.module == [crate::project::PRELUDE_MODULE]
        && crate::project::known_qualified(&key.name).is_some_and(|known| known.is_unsafe)
}

fn callable_parts(ty: &Type) -> Option<(Vec<Type>, Type)> {
    match ty {
        // A boxed callable is called through its box.
        Type::Named(key, arguments) if is_box(key) && !arguments.is_empty() => {
            match &arguments[0] {
                Type::DynamicFunction {
                    parameters, result, ..
                } => Some((parameters.clone(), (**result).clone())),
                other => callable_parts(other),
            }
        }
        Type::Function(parameters, result)
        | Type::Closure {
            parameters, result, ..
        } => Some((parameters.clone(), (**result).clone())),
        Type::Reference { target, .. } => match target.as_ref() {
            Type::DynamicFunction {
                parameters, result, ..
            } => Some((parameters.clone(), (**result).clone())),
            Type::Reference { .. } => callable_parts(target),
            _ => None,
        },
        _ => None,
    }
}

impl TypeCheckOutput {
    /// The first record of `node` in `expressions`.
    pub fn expression_of(&self, node: NodeKey) -> Option<&TypedExpression> {
        let positions = self.expression_positions.get_or_init(|| {
            let mut positions = HashMap::new();
            for (position, expression) in self.expressions.iter().enumerate() {
                positions.entry(expression.node).or_insert(position);
            }
            positions
        });
        positions
            .get(&node)
            .and_then(|position| self.expressions.get(*position))
    }

    /// The type of each expression the source writes, once, as the checker
    /// found it: without the nodes [`elaborate::elaborate`] adds, and
    /// without the type a view `let` gives a use after (02 §06.01.04).
    pub fn written_expressions(&self) -> impl Iterator<Item = &TypedExpression> {
        let mut seen = BTreeSet::new();
        self.expressions.iter().filter(move |expression| {
            !self.elaborated.contains(&expression.node) && seen.insert(expression.node)
        })
    }
}
