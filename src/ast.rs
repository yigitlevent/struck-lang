use crate::effect::EffectSet;
use crate::source::Span;

/// Identifies one syntax node within its module. The parser numbers nodes
/// from zero; analyses key their facts by node id, never by span.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct NodeId(pub u32);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Module {
    pub declarations: Vec<Declaration>,
    /// One past the largest node id in this module.
    pub node_count: u32,
}

impl Module {
    /// A node id not yet used in this module, for nodes made after parsing.
    pub fn fresh_id(&mut self) -> NodeId {
        let id = NodeId(self.node_count);
        self.node_count += 1;
        id
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    pub attributes: Vec<Attribute>,
    pub exported: bool,
    pub kind: DeclarationKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DeclarationKind {
    Type(TypeDeclaration),
    Function(Function),
    Binding(Binding),
    Impl(ImplDeclaration),
    Trait(TraitDeclaration),
    Import(ImportDeclaration),
    Extern(ExternDeclaration),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attribute {
    pub name: String,
    pub arguments: Vec<AttributeArgument>,
    /// The span of each argument, in step with `arguments`.
    pub argument_spans: Vec<Span>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AttributeArgument {
    Identifier(String),
    Literal(Literal),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeDeclaration {
    pub name: String,
    /// `<T, U = i32>`; empty for a type that is not generic.
    pub type_parameters: Vec<TypeParameter>,
    pub definition: TypeDefinition,
    /// `Some` for a `table` declaration, whose definition is its row record
    /// (02 §07.01).
    pub table: Option<TableOptions>,
    pub span: Span,
}

/// The storage options a `table` declaration takes (02 §07.01).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TableOptions {
    /// `@handles`: rows have stable generational handles.
    pub handles: bool,
    /// `@sorted(column, …)`: the key columns, in order, each with the span
    /// of its name; empty for a table that is not sorted (02 §07.02.06).
    pub sorted: Vec<SortColumn>,
    /// The span of the `@sorted` attribute, when there is one.
    pub sorted_span: Option<Span>,
}

/// A key column of a sorted table (02 §07.02.06).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SortColumn {
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeDefinition {
    Record(Vec<FieldDeclaration>),
    Union(Vec<VariantDeclaration>),
    Schema(Vec<FieldDeclaration>),
    /// `type X = nominal T;`: `T`'s representation with its own identity
    /// (01 §05.07).
    Nominal(TypeExpression),
    /// `type X = T;`: another name for `T`, the same type everywhere (01
    /// §05.08).
    Alias(TypeExpression),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldDeclaration {
    pub name: String,
    pub ty: TypeExpression,
    pub span: Span,
    pub is_pub: bool,
    /// `@flatten`, only on a field of a `table` declaration: one column per
    /// subfield (02 §07.01).
    pub flatten: bool,
}

/// One `| ...` case of a union.
///
/// - Unit: `| Hexagon`, or `| Created = 201` with a numeric code in `constant`.
/// - Named record: `| Circle { radius: f32 }`, with `fields`.
/// - Adopted schema: `| Rectangle`, a unit-shaped declaration whose name is a
///   schema's.
/// - Anonymous record: `| { side: f32 }`, with `fields`; its `name` is its
///   field-name set, `{ side }`.
/// - Literal: `| 42`, with the literal in `constant`; its `name` is the
///   literal's source form.
#[derive(Clone, Debug, PartialEq)]
pub struct VariantDeclaration {
    pub name: String,
    pub form: VariantForm,
    pub fields: Option<Vec<FieldDeclaration>>,
    pub constant: Option<Literal>,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VariantForm {
    /// Unit, numeric-code, named record and adopted schema variants.
    Named,
    AnonymousRecord,
    Literal,
}

impl VariantDeclaration {
    /// Whether the variant has a name that can be written in a path
    /// (`Shape.Circle`); anonymous record and literal variants don't.
    pub fn is_named(&self) -> bool {
        self.form == VariantForm::Named
    }
}

impl Literal {
    /// The literal as it is written in source, for names and messages.
    pub fn source_text(&self) -> String {
        match self {
            Literal::Integer(text) | Literal::Float(text) => text.clone(),
            Literal::String(text) => format!("{text:?}"),
            Literal::Character(text) => format!("'{text}'"),
            Literal::Boolean(value) => value.to_string(),
            Literal::Unit => "()".to_owned(),
        }
    }
}

/// The name of an anonymous record variant: its field names, `{ a, b }`.
pub fn anonymous_variant_name(fields: &[FieldDeclaration]) -> String {
    let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
    format!("{{ {} }}", names.join(", "))
}

/// The thread capabilities a `dyn` type states, `+ Send + Sync`
/// (03 §10.01).
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Capabilities {
    pub send: bool,
    pub sync: bool,
}

impl Capabilities {
    /// ` + Send + Sync` as written after a `dyn` type, in that order;
    /// empty when it states none.
    pub fn written(self) -> String {
        let mut text = String::new();
        if self.send {
            text.push_str(" + Send");
        }
        if self.sync {
            text.push_str(" + Sync");
        }
        text
    }

    /// The names it states, in order.
    pub fn names(self) -> Vec<&'static str> {
        let mut names = Vec::new();
        if self.send {
            names.push("Send");
        }
        if self.sync {
            names.push("Sync");
        }
        names
    }

    /// Whether it states every capability `other` states.
    pub fn covers(self, other: Self) -> bool {
        (self.send || !other.send) && (self.sync || !other.sync)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeExpression {
    pub id: NodeId,
    /// Empty for a callable type.
    pub path: Vec<String>,
    /// The generic arguments, `Option<i32>`; empty when there are none.
    pub arguments: Vec<TypeExpression>,
    /// Associated-type arguments after the others, `Sequence<Item = f32>`:
    /// in a bound and a `dyn` trait.
    pub associated: Vec<AssociatedTypeArgument>,
    pub references: Vec<ReferenceKind>,
    /// `dyn Fn(A) -> R @effects(...)`; `path` is then empty.
    pub callable: Option<Box<CallableType>>,
    /// `dyn Trait<A, Item = T>` (01 §05.04): `path` names a trait declared
    /// `@dyn trait`.
    pub dynamic: bool,
    /// `dyn Show @effects(io)`: the effects dropping a `dyn Trait` may have
    /// (03 §09.03), as written; empty for every other type. A `dyn Fn`'s are
    /// in `callable`.
    pub effects: EffectSet,
    /// `+ Send + Sync` after a `dyn` type (03 §10.01); empty for every
    /// other type.
    pub capabilities: Capabilities,
    /// A constant argument, `4` in `Array<f32, 4>` (02 §07.03): `path` is
    /// then its digits and names nothing.
    pub constant: Option<u64>,
    /// `(A, B)` (06 §15.16 `tuple_type`): the elements are `arguments`, and
    /// `path` is empty.
    pub tuple: bool,
    pub path_span: Span,
    pub span: Span,
}

impl TypeExpression {
    /// The type as written:
    /// `&From<Pair<i32, bool>>`. Callable types are written `dyn Fn(...)`.
    pub fn written(&self) -> String {
        let references: String = self
            .references
            .iter()
            .map(|reference| match reference {
                ReferenceKind::Shared => "&",
                ReferenceKind::Mutable => "&mut ",
            })
            .collect();
        if let Some(callable) = &self.callable {
            let parameters: Vec<String> = callable
                .parameters
                .iter()
                .map(TypeExpression::written)
                .collect();
            let dynamic = if self.dynamic { "dyn " } else { "" };
            return format!(
                "{references}{dynamic}Fn({}) -> {}",
                parameters.join(", "),
                callable.result.written()
            ) + &self.capabilities.written();
        }
        if self.tuple {
            let elements: Vec<String> =
                self.arguments.iter().map(TypeExpression::written).collect();
            return format!("{references}({})", elements.join(", "));
        }
        let mut written = self.path.join(".");
        if self.dynamic {
            written = format!("dyn {written}");
        }
        if !self.arguments.is_empty() || !self.associated.is_empty() {
            let arguments: Vec<String> = self
                .arguments
                .iter()
                .map(TypeExpression::written)
                .chain(
                    self.associated
                        .iter()
                        .map(|argument| format!("{} = {}", argument.name, argument.ty.written())),
                )
                .collect();
            written = format!("{written}<{}>", arguments.join(", "));
        }
        written.push_str(&self.capabilities.written());
        if !self.effects.is_empty() {
            written = format!("{written} @effects({})", self.effects.listed());
        }
        format!("{references}{written}")
    }
}

/// `Item = f32` in `Sequence<Item = f32>`: the type an associated type is
/// pinned to.
#[derive(Clone, Debug, PartialEq)]
pub struct AssociatedTypeArgument {
    pub name: String,
    pub ty: TypeExpression,
    pub span: Span,
}

/// A dynamic callable type, `dyn Fn(A, B) -> R @effects(io)` (03 §09.01). It
/// has no size of its own: it is used behind `&`, `&mut` or, with generics,
/// `Box`.
#[derive(Clone, Debug, PartialEq)]
pub struct CallableType {
    /// The type each parameter has: `Fn(mut T)` is `&mut T` here (02
    /// §06.01.06 "Modes").
    pub parameters: Vec<TypeExpression>,
    /// Each parameter's mode as written, one per parameter.
    pub modes: Vec<ParameterMode>,
    pub result: TypeExpression,
    /// The effects in `@effects(...)`; the effects stage checks them.
    pub effects: EffectSet,
    /// Whether `@effects(...)` is written. An `Fn` bound without it takes
    /// any function; a `dyn Fn` or function type without it has none
    /// (03 §09.03.03).
    pub effects_stated: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReferenceKind {
    Shared,
    Mutable,
}

/// A type parameter, `T: Copy + Ord = i32` (06 §15.16 `type_param`). It is
/// identified by its node (01 §05.05).
#[derive(Clone, Debug, PartialEq)]
pub struct TypeParameter {
    pub id: NodeId,
    pub name: String,
    pub bounds: Vec<TypeExpression>,
    pub default: Option<TypeExpression>,
    pub span: Span,
}

/// One `where` predicate, `T: Copy + Ord`.
#[derive(Clone, Debug, PartialEq)]
pub struct WherePredicate {
    pub ty: TypeExpression,
    pub bounds: Vec<TypeExpression>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    /// The node that declares the function's name as a local, for nested and
    /// recursive functions.
    pub id: NodeId,
    pub recursive: bool,
    pub name: String,
    pub type_parameters: Vec<TypeParameter>,
    pub parameters: Vec<Parameter>,
    pub result: Option<TypeExpression>,
    pub where_clause: Vec<WherePredicate>,
    pub body: Option<Block>,
    /// `@effects(...)`. A method body takes its `.srd` signature's.
    pub effects: Option<Effects>,
    /// Where an `@effects(...)` would be inserted: before the declaration's
    /// attributes and `export`, or before a member's `let`.
    pub attribute_start: u32,
    /// The `.srd` signature this body was matched with. `effects` and
    /// `attribute_start` then point into that schema file.
    pub signature: Option<SignatureSite>,
    /// A `test "name" { … }` declaration (05 §13.08): the written name and
    /// its range. The function's own name is `test#N`, which no source can
    /// write, so a test can't be called.
    pub test: Option<(String, Span)>,
    pub span: Span,
}

/// Where a method body's `.srd` signature is written (02 §06.01: a method's
/// `from` clause belongs there).
#[derive(Clone, Debug, PartialEq)]
pub struct SignatureSite {
    /// The schema file.
    pub path: String,
    /// The signature's result type, which a `from` clause follows.
    pub result: Option<Span>,
    /// The span of each of the signature's parameters, in `path`.
    pub parameters: Vec<Span>,
    /// Each type node the body copied from the signature, with the span
    /// of the type it copies, in `path`.
    pub copied_types: Vec<(NodeId, Span)>,
    /// The signature comes from a `when` section's trait (01 §05.04.06):
    /// the `.srd` doesn't write it.
    pub derived: bool,
    /// The signature with its attributes, in `path`.
    pub span: Span,
    /// For a signature a `when` section writes as its one member, with no
    /// associated type beside it: the section's span and its trait as
    /// written, so removing the signature leaves `when Trait;`.
    pub alone_in: Option<(Span, String)>,
}

/// `@effects(io, unsafe)` on a function, method signature or extern item.
#[derive(Clone, Debug, PartialEq)]
pub struct Effects {
    /// The effects it names. A name that is no effect is P0012 and is not
    /// in the set.
    pub set: EffectSet,
    /// The whole attribute, `@` to `)`.
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Parameter {
    pub id: NodeId,
    pub name: String,
    /// The type the parameter has: `mut x: T` is `&mut T` here, and
    /// `mut this` is `&mut Self` (02 §06.01.06).
    pub ty: Option<TypeExpression>,
    /// The mode as written; `ty` already states what `Mut` means.
    pub mode: ParameterMode,
    /// `move mut v: T`: the body may change its owned value. The body's
    /// choice, as on a `let`, and no part of the function's type (02
    /// §06.01.06 "Modes").
    pub mutable: bool,
    pub span: Span,
}

/// How a parameter takes its argument (02 §06.01.06 "Modes").
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ParameterMode {
    /// No mode written: the function reads the argument.
    #[default]
    Read,
    /// `mut x: T`: the function writes the argument in place.
    Mut,
    /// `move x: T`: the function takes the argument.
    Move,
}

/// How a method receiver borrows or consumes the receiver value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReceiverMode {
    Shared,
    Mutable,
    Consume,
}

impl Function {
    /// Returns the declared receiver mode when the first parameter is
    /// `this`, `mut this` or `move this`, which the parser types `&Self`,
    /// `&mut Self` and `Self`. Returns `None` when there is no `this`-named first parameter.
    pub fn declared_receiver(&self) -> Option<ReceiverMode> {
        let first = self.parameters.first()?;
        if first.name != "this" {
            return None;
        }
        match &first.ty {
            None => Some(ReceiverMode::Shared), // bare this defaults to &Self
            Some(ty) => {
                if ty.path != ["Self"] {
                    return None;
                }
                match ty.references.as_slice() {
                    [] => Some(ReceiverMode::Consume),
                    [ReferenceKind::Shared] => Some(ReceiverMode::Shared),
                    [ReferenceKind::Mutable] => Some(ReceiverMode::Mutable),
                    _ => None,
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub id: NodeId,
    pub mutable: bool,
    pub mode: BindingMode,
    pub name: String,
    pub annotation: Option<TypeExpression>,
    pub value: Expression,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BindingMode {
    Value,
    SharedBorrow,
    MutableBorrow,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImplDeclaration {
    /// `impl<T: Show> Show for Pair<T>`: the impl's own type parameters.
    pub type_parameters: Vec<TypeParameter>,
    /// The trait in `impl Trait for Type`; `None` for inherent methods.
    pub trait_ref: Option<TypeExpression>,
    pub target: TypeExpression,
    /// `type Item = i32;`: the trait's associated types, in `.srd` only.
    pub associated_types: Vec<AssociatedTypeBinding>,
    pub methods: Vec<Function>,
    /// `unsafe when Send`: only for `Send` and `Sync`, whose
    /// impl the checker can't verify (03 §10.01). The span starts at
    /// `unsafe`.
    pub is_unsafe: bool,
    /// Written as a `when Trait` section of the type's own block (01
    /// §05.04): the parser gives each section its own impl, with a copy of
    /// the block's type parameters and target, and the section's span.
    pub section: bool,
    /// A block that holds `when` sections and nothing else: on a type the
    /// package doesn't own, it adds no methods of its own (01 §05.04).
    pub only_sections: bool,
    pub span: Span,
}

/// `type Item = i32;` in an `impl Trait for Type` block.
#[derive(Clone, Debug, PartialEq)]
pub struct AssociatedTypeBinding {
    pub id: NodeId,
    pub name: String,
    pub ty: TypeExpression,
    pub span: Span,
}

/// `trait Name<T> = { ... };` (01 §05.04), declared in `.srd` only. `Self` is
/// identified by the declaration's `id`, an associated type by its own.
#[derive(Clone, Debug, PartialEq)]
pub struct TraitDeclaration {
    pub id: NodeId,
    pub name: String,
    pub type_parameters: Vec<TypeParameter>,
    pub associated_types: Vec<AssociatedType>,
    /// A method with a body has a default: an impl that leaves it out
    /// inherits that body.
    pub methods: Vec<Function>,
    pub span: Span,
}

/// `type Item: Bound;` in a trait: an output fixed by each implementation.
#[derive(Clone, Debug, PartialEq)]
pub struct AssociatedType {
    pub id: NodeId,
    pub name: String,
    pub bounds: Vec<TypeExpression>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportDeclaration {
    pub module: Vec<String>,
    pub items: Vec<ImportItem>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportItem {
    pub name: String,
    pub alias: Option<String>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExternDeclaration {
    /// ABI string, for example `C`.
    pub abi: String,
    pub items: Vec<ExternItem>,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExternDirection {
    Import,
    Export,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExternItem {
    Function(ExternFunction),
    Data(ExternData),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExternFunction {
    pub direction: ExternDirection,
    pub name: String,
    pub parameters: Vec<Parameter>,
    pub result: TypeExpression,
    /// Override for the C symbol name, from `@link_name("...")`.
    pub link_name: Option<String>,
    /// The `@link_name` attribute's span.
    pub link_name_span: Option<Span>,
    /// `@effects(...)`; without one, the item has every effect.
    pub effects: Option<Effects>,
    /// From `import` or `export` on: a diagnostic about the item starts
    /// after its attributes (06 §15.14).
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExternData {
    pub direction: ExternDirection,
    pub mutable: bool,
    pub name: String,
    pub ty: TypeExpression,
    /// Override for the C symbol name, from `@link_name("...")`.
    pub link_name: Option<String>,
    /// The `@link_name` attribute's span.
    pub link_name_span: Option<Span>,
    /// From `import` or `export` on: a diagnostic about the item starts
    /// after its attributes (06 §15.14).
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub statements: Vec<Statement>,
    pub tail: Option<Box<Expression>>,
    pub span: Span,
}

impl Block {
    /// Whether the block holds only a value: a tail, or a lambda's
    /// `=> expression` body.
    pub fn holds_only_value(&self) -> bool {
        self.statements.is_empty() || self.expression_body().is_some()
    }

    /// The expression of a lambda written `=> expression`, with no braces:
    /// the parser makes it a `return` with the expression's span (06 §15.08
    /// "Lambdas"). A written `return` starts at its keyword.
    pub fn expression_body(&self) -> Option<&Expression> {
        match self.statements.as_slice() {
            [Statement::Return {
                value: Some(value),
                span,
            }] if *span == value.span && self.span == value.span => Some(value),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Statement {
    Binding(Box<Binding>),
    Function(Box<Function>),
    Return {
        value: Option<Box<Expression>>,
        span: Span,
    },
    Assignment {
        target: Box<Expression>,
        value: Box<Expression>,
        span: Span,
    },
    CompoundAssignment {
        op: BinaryOperator,
        target: Box<Expression>,
        value: Box<Expression>,
        span: Span,
    },
    Expression {
        expression: Box<Expression>,
        /// Written `let _ = expression;`: the value is discarded on purpose,
        /// so an unused `Result` is allowed (06 §15.03 "`_` ignores").
        discarded: bool,
        span: Span,
    },
    Unsafe {
        block: Box<Block>,
        span: Span,
    },
    If {
        condition: Box<Expression>,
        then_block: Box<Block>,
        else_block: Option<Box<Block>>,
        span: Span,
    },
    ForEach {
        binding_id: NodeId,
        binding: String,
        binding_span: Span,
        mutable: bool,
        iterable: Box<Expression>,
        body: Box<Block>,
        /// `parallel for` (03 §10.02): iterations may run at once.
        parallel: bool,
        span: Span,
    },
    ForC(Box<ForCStatement>),
    /// `let (a, (b, _)) = value;`: a tuple pattern of
    /// names, `_` and nested tuples, bound by value.
    Destructure {
        pattern: Pattern,
        value: Box<Expression>,
        span: Span,
    },
    While {
        condition: Box<Expression>,
        body: Box<Block>,
        span: Span,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ForCStatement {
    pub binding: Binding,
    pub condition: Expression,
    pub update_target: Expression,
    /// `Some(op)` for a compound step such as `i += 1`; `None` for `i = ...`.
    pub update_operator: Option<BinaryOperator>,
    pub update_value: Expression,
    pub body: Block,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Expression {
    pub id: NodeId,
    pub kind: ExpressionKind,
    pub span: Span,
}

impl Expression {
    /// Whether this condition tests a pattern with `is` where its bindings
    /// reach: alone, or through `&&` and `||` (01 §05.03 "`is`
    /// expressions").
    #[must_use]
    pub fn tests_pattern(&self) -> bool {
        match &self.kind {
            ExpressionKind::Is { .. } => true,
            ExpressionKind::Binary {
                operator: BinaryOperator::And | BinaryOperator::Or,
                left,
                right,
            } => left.tests_pattern() || right.tests_pattern(),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExpressionKind {
    Literal(Literal),
    /// `[a, b, c]`, an `Array<T, 3>` (02 §07.03.01).
    ArrayLiteral(Vec<Expression>),
    Name(String),
    Unary {
        operator: UnaryOperator,
        operand: Box<Expression>,
    },
    Binary {
        operator: BinaryOperator,
        left: Box<Expression>,
        right: Box<Expression>,
    },
    Conditional {
        condition: Box<Expression>,
        then_value: Box<Expression>,
        else_value: Box<Expression>,
    },
    Call {
        callee: Box<Expression>,
        arguments: Vec<Expression>,
    },
    Field {
        value: Box<Expression>,
        name: String,
    },
    Index {
        value: Box<Expression>,
        index: Box<Expression>,
    },
    /// `a..b`, half-open over `usize`: only an index (a sub-slice) or what
    /// a `for` loop iterates (06 §15.10).
    Range {
        start: Box<Expression>,
        end: Box<Expression>,
    },
    /// `(a, b, …)`: two or more elements (06 §15.16 `tuple_expression`).
    Tuple(Vec<Expression>),
    Record {
        type_path: Option<Vec<String>>,
        fields: Vec<RecordInitializer>,
    },
    Lambda {
        /// `move (...) => { ... }`: captures move into the closure.
        is_move: bool,
        parameters: Vec<Parameter>,
        body: Block,
        parameter_spans: Span,
    },
    If {
        condition: Box<Expression>,
        then_block: Block,
        else_block: Block,
    },
    Match {
        scrutinee: Box<Expression>,
        arms: Vec<MatchArm>,
    },
    /// `$` as a call argument: the call is a partial application, and each
    /// `$` is one parameter of the closure it makes (03 §09.01).
    Placeholder,
    /// Explicit generic arguments, `sizeOf::<Vec3>` (06 §15.08 "Function calls"):
    /// `value` is a name or a field.
    Turbofish {
        value: Box<Expression>,
        arguments: Vec<TypeExpression>,
    },
    /// `.None`, `.Some(n)`, `.Overflow { at: at }`: a variant of the union
    /// the context expects (01 §05.03 "Cheap variants"). The type checker
    /// finds the union, and elaboration writes the qualified form.
    Variant {
        name: String,
        payload: VariantArguments,
    },
    /// `value is pattern`: whether the value matches (01 §05.03 "`is`
    /// expressions"). The names the pattern binds are in scope after `&&`
    /// and in the then-block of the `if` it tests.
    Is {
        value: Box<Expression>,
        pattern: Pattern,
    },
}

/// What follows a variant's name where it is built.
#[derive(Clone, Debug, PartialEq)]
pub enum VariantArguments {
    /// `.None`.
    None,
    /// `.Some(n)`: the one field, by position.
    Positional(Vec<Expression>),
    /// `.Overflow { at: at }`.
    Record(Vec<RecordInitializer>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct MatchArm {
    /// One pattern, or a [`PatternKind::Or`] of several.
    pub pattern: Pattern,
    /// `if (condition)`: the arm is taken only when it holds (06 §15.05
    /// "Guards").
    pub guard: Option<Expression>,
    pub block: Block,
    pub span: Span,
    /// Written as `let <pattern> = <value> else <block>;` (06 §15.10
    /// "Let-else"): the first arm is the rest of the block, the second the
    /// `else` block, which must leave.
    pub from_let_else: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub id: NodeId,
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PatternKind {
    /// `Circle`, `Circle c`, `Circle { radius }`, `Shape.Circle`.
    Variant {
        path: Vec<String>,
        payload: VariantPayload,
    },
    /// An unqualified name that is not a variant (decided by the resolver).
    Binding {
        name: String,
    },
    /// `42`, `"GET"`.
    Literal(Literal),
    /// `(a, b)`.
    Tuple(Vec<Pattern>),
    /// An anonymous record variant: `{ side }`.
    Record(Vec<FieldPattern>),
    /// `_`, only inside a field or element.
    Ignore,
    Reference {
        mutable: bool,
        name: String,
    },
    Move(Box<Pattern>),
    Copy(Box<Pattern>),
    /// `A | B { x } | C`: an arm's or an `is` test's patterns, each tried
    /// in order. A name bound in one is bound in all, on one node.
    Or(Vec<Pattern>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum VariantPayload {
    None,
    /// `Circle c`: the binding's name, node and span.
    Binding(String, NodeId, Span),
    Record(Vec<FieldPattern>),
    /// `Some(n)`: the variant's one field, by position. Elaboration writes
    /// it as a record payload naming the field.
    Positional(Vec<Pattern>),
}

/// One field of a record pattern: `radius` (binds `radius`) or `radius: p`.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldPattern {
    /// The node that declares the shorthand binding when `pattern` is `None`.
    pub id: NodeId,
    pub name: String,
    pub pattern: Option<Pattern>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RecordInitializer {
    Field {
        name: String,
        /// The field's name as written; empty where the checker built it.
        name_span: Span,
        value: Expression,
    },
    Update(Expression),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    Integer(String),
    Float(String),
    String(String),
    Character(String),
    Boolean(bool),
    /// `()`, the one value of `unit` (06 §15.16).
    Unit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnaryOperator {
    Not,
    Positive,
    Negative,
    BorrowShared,
    BorrowMutable,
    Dereference,
    /// Prefix `try`: the `Ok`/`Some` value, or an early return of the
    /// `Err`/`None` (03 §09.05).
    Try,
    /// The `mut` mark on an argument (02 §06.01.06). The type checker
    /// replaces it with a borrow or with its operand, so no later stage
    /// sees it.
    Mut,
    /// The `move` mark on an argument (02 §06.01.06), replaced with its
    /// operand after type checking.
    Move,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BinaryOperator {
    Pipeline,
    Or,
    And,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    /// `&`, `|` and `^` on integers (06 §15.11).
    BitAnd,
    BitOr,
    BitXor,
    /// `<<` and `>>`: two `<` or `>` with nothing between (06 §15.11).
    ShiftLeft,
    ShiftRight,
}

impl BinaryOperator {
    /// How tightly the operator binds, loosest first (06 §15.11): two
    /// operators of one level chain left to right.
    pub fn precedence(self) -> u8 {
        match self {
            BinaryOperator::Pipeline => 0,
            BinaryOperator::Or => 1,
            BinaryOperator::And => 2,
            BinaryOperator::Equal | BinaryOperator::NotEqual => 3,
            BinaryOperator::Less
            | BinaryOperator::LessEqual
            | BinaryOperator::Greater
            | BinaryOperator::GreaterEqual => 4,
            BinaryOperator::BitOr => 5,
            BinaryOperator::BitXor => 6,
            BinaryOperator::BitAnd => 7,
            BinaryOperator::ShiftLeft | BinaryOperator::ShiftRight => 8,
            BinaryOperator::Add | BinaryOperator::Subtract => 9,
            BinaryOperator::Multiply | BinaryOperator::Divide | BinaryOperator::Remainder => 10,
        }
    }

    /// The operator trait method an arithmetic or bit operator calls on a
    /// user type, or its compound assignment's: `add`, `bitXorAssign`
    /// (01 §05.04.02).
    pub fn trait_method(self, assigning: bool) -> Option<&'static str> {
        Some(match (self, assigning) {
            (BinaryOperator::Add, false) => "add",
            (BinaryOperator::Subtract, false) => "sub",
            (BinaryOperator::Multiply, false) => "mul",
            (BinaryOperator::Divide, false) => "div",
            (BinaryOperator::Remainder, false) => "rem",
            (BinaryOperator::BitAnd, false) => "bitAnd",
            (BinaryOperator::BitOr, false) => "bitOr",
            (BinaryOperator::BitXor, false) => "bitXor",
            (BinaryOperator::ShiftLeft, false) => "shl",
            (BinaryOperator::ShiftRight, false) => "shr",
            (BinaryOperator::Add, true) => "addAssign",
            (BinaryOperator::Subtract, true) => "subAssign",
            (BinaryOperator::Multiply, true) => "mulAssign",
            (BinaryOperator::Divide, true) => "divAssign",
            (BinaryOperator::Remainder, true) => "remAssign",
            (BinaryOperator::BitAnd, true) => "bitAndAssign",
            (BinaryOperator::BitOr, true) => "bitOrAssign",
            (BinaryOperator::BitXor, true) => "bitXorAssign",
            (BinaryOperator::ShiftLeft, true) => "shlAssign",
            (BinaryOperator::ShiftRight, true) => "shrAssign",
            _ => return None,
        })
    }
}

/// Walks the syntax tree. Each `visit_*` method defaults to the matching
/// `walk_*` function, which visits every child in source order; override a
/// method to act on a node, and call its `walk_*` function to keep going.
/// A new node kind then needs one edit here, not one per pass.
pub trait Visitor<'ast> {
    fn visit_function(&mut self, function: &'ast Function) {
        walk_function(self, function);
    }

    fn visit_block(&mut self, block: &'ast Block) {
        walk_block(self, block);
    }

    fn visit_statement(&mut self, statement: &'ast Statement) {
        walk_statement(self, statement);
    }

    fn visit_expression(&mut self, expression: &'ast Expression) {
        walk_expression(self, expression);
    }
}

pub fn walk_function<'ast, V: Visitor<'ast> + ?Sized>(visitor: &mut V, function: &'ast Function) {
    if let Some(body) = &function.body {
        visitor.visit_block(body);
    }
}

pub fn walk_block<'ast, V: Visitor<'ast> + ?Sized>(visitor: &mut V, block: &'ast Block) {
    for statement in &block.statements {
        visitor.visit_statement(statement);
    }
    if let Some(tail) = &block.tail {
        visitor.visit_expression(tail);
    }
}

pub fn walk_statement<'ast, V: Visitor<'ast> + ?Sized>(
    visitor: &mut V,
    statement: &'ast Statement,
) {
    match statement {
        Statement::Binding(binding) => visitor.visit_expression(&binding.value),
        Statement::Destructure { value, .. } => visitor.visit_expression(value),
        Statement::Function(function) => visitor.visit_function(function),
        Statement::Return { value, .. } => {
            if let Some(value) = value {
                visitor.visit_expression(value);
            }
        }
        Statement::Assignment { target, value, .. }
        | Statement::CompoundAssignment { target, value, .. } => {
            visitor.visit_expression(target);
            visitor.visit_expression(value);
        }
        Statement::Expression { expression, .. } => visitor.visit_expression(expression),
        Statement::Unsafe { block, .. } => visitor.visit_block(block),
        Statement::If {
            condition,
            then_block,
            else_block,
            ..
        } => {
            visitor.visit_expression(condition);
            visitor.visit_block(then_block);
            if let Some(else_block) = else_block {
                visitor.visit_block(else_block);
            }
        }
        Statement::ForEach { iterable, body, .. } => {
            visitor.visit_expression(iterable);
            visitor.visit_block(body);
        }
        Statement::ForC(statement) => {
            visitor.visit_expression(&statement.binding.value);
            visitor.visit_expression(&statement.condition);
            visitor.visit_expression(&statement.update_target);
            visitor.visit_expression(&statement.update_value);
            visitor.visit_block(&statement.body);
        }
        Statement::While {
            condition, body, ..
        } => {
            visitor.visit_expression(condition);
            visitor.visit_block(body);
        }
    }
}

pub fn walk_expression<'ast, V: Visitor<'ast> + ?Sized>(
    visitor: &mut V,
    expression: &'ast Expression,
) {
    match &expression.kind {
        ExpressionKind::Name(_) | ExpressionKind::Literal(_) | ExpressionKind::Placeholder => {}
        ExpressionKind::Call { callee, arguments } => {
            visitor.visit_expression(callee);
            for argument in arguments {
                visitor.visit_expression(argument);
            }
        }
        ExpressionKind::Unary { operand, .. } => visitor.visit_expression(operand),
        ExpressionKind::Field { value, .. } | ExpressionKind::Turbofish { value, .. } => {
            visitor.visit_expression(value)
        }
        ExpressionKind::Index { value, index } => {
            visitor.visit_expression(value);
            visitor.visit_expression(index);
        }
        ExpressionKind::Range { start, end } => {
            visitor.visit_expression(start);
            visitor.visit_expression(end);
        }
        ExpressionKind::Binary { left, right, .. } => {
            visitor.visit_expression(left);
            visitor.visit_expression(right);
        }
        ExpressionKind::Conditional {
            condition,
            then_value,
            else_value,
        } => {
            visitor.visit_expression(condition);
            visitor.visit_expression(then_value);
            visitor.visit_expression(else_value);
        }
        ExpressionKind::Tuple(elements) | ExpressionKind::ArrayLiteral(elements) => {
            for element in elements {
                visitor.visit_expression(element);
            }
        }
        ExpressionKind::Record { fields, .. } => {
            for field in fields {
                match field {
                    RecordInitializer::Field { value, .. } | RecordInitializer::Update(value) => {
                        visitor.visit_expression(value);
                    }
                }
            }
        }
        ExpressionKind::If {
            condition,
            then_block,
            else_block,
        } => {
            visitor.visit_expression(condition);
            visitor.visit_block(then_block);
            visitor.visit_block(else_block);
        }
        ExpressionKind::Match { scrutinee, arms } => {
            visitor.visit_expression(scrutinee);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    visitor.visit_expression(guard);
                }
                visitor.visit_block(&arm.block);
            }
        }
        ExpressionKind::Variant { payload, .. } => match payload {
            VariantArguments::None => {}
            VariantArguments::Positional(arguments) => {
                for argument in arguments {
                    visitor.visit_expression(argument);
                }
            }
            VariantArguments::Record(fields) => {
                for field in fields {
                    match field {
                        RecordInitializer::Field { value, .. }
                        | RecordInitializer::Update(value) => {
                            visitor.visit_expression(value);
                        }
                    }
                }
            }
        },
        ExpressionKind::Is { value, .. } => visitor.visit_expression(value),
        ExpressionKind::Lambda { body, .. } => visitor.visit_block(body),
    }
}
