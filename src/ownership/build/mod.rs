//! Builds the control-flow graph in [`super::cfg`] from a type-checked
//! function.
//!
//! Building also reports the rules that don't depend on control flow: moves
//! out of module storage (`O0003`) or out of a reference (`O0010`),
//! unsupported reference flows (`O0004`), reference escapes (`O0005`),
//! `from` clauses (`O0011`, `O0012`) and private field access (`R0024`).
//!
//! A reference local's target is the place it borrows; a borrowed
//! parameter's target is the parameter itself. A borrow taken through a
//! reference (`&mut *r`, a field of `r`, or `r` lent to a call) is a
//! reborrow: its loan is on the target and goes `through` the reference,
//! whose own loans it doesn't conflict with.
//!
//! An expression is built for two sides. The ownership side tracks moves
//! of places named without a dereference; the borrow side checks accesses,
//! including those reached through a dereferenced reference local. Most
//! expressions build the same way for both, so `Sides` selects which side a
//! nested expression is built for.

mod boxes;
mod calls;
mod closures;
mod expressions;
mod functions;
mod loans;
mod places;
mod sources;
mod statements;

use super::cfg::{BasicBlock, BlockId, BodyId, Graph, LoanId, Op, Terminator};
use super::*;
use crate::ast::{BinaryOperator, FieldPattern, Pattern, PatternKind, VariantPayload};
use crate::resolver::{CaptureKind, ModuleId, ResolvedModule};
use crate::typecheck::is_copy_type;
use std::collections::BTreeSet;

pub(crate) struct Built<'a> {
    pub(crate) graph: Graph,
    pub(crate) diagnostics: Vec<Diagnostic>,
    /// Functions declared inside the body, checked on their own.
    pub(crate) nested: Vec<&'a Function>,
    /// The lambdas whose body moves a capture out, so a call consumes
    /// them (03 §09.02), and the calls of a partial that hold an owned
    /// argument.
    pub(crate) called_once: BTreeSet<NodeKey>,
    /// The parameters a returned view may view, by declaration: what the
    /// body's returns use (02 §06.01.01 rule 1).
    pub(crate) used_sources: BTreeSet<NodeKey>,
}

pub(crate) fn build_function<'a>(
    context: &Context<'a>,
    module: &'a ResolvedModule,
    function: &'a Function,
    has_receiver: bool,
) -> Built<'a> {
    let mut builder = CfgBuilder {
        context,
        module: module.id,
        path: &module.source_path,
        module_path: &module.module_path,
        graph: Graph::default(),
        body: 0,
        block: 0,
        exit: 0,
        scopes: Vec::new(),
        references: BTreeMap::new(),
        loans_of: BTreeMap::new(),
        declared_in: BTreeMap::new(),
        rebinding: None,
        viewed_temporary: None,
        aliases: Vec::new(),
        receiver: None,
        returnable: BTreeMap::new(),
        static_text: BTreeSet::new(),
        borrowed_parameters: BTreeMap::new(),
        callbacks: BTreeSet::new(),
        captured_parameters: BTreeMap::new(),
        returned_locals: Vec::new(),
        private_checked: BTreeSet::new(),
        diagnostics: Vec::new(),
        nested: Vec::new(),
        lambdas: Vec::new(),
        held_to_end: Vec::new(),
        consuming: BTreeSet::new(),
        used_sources: BTreeSet::new(),
        guarded: BTreeSet::new(),
    };
    builder.function(function, has_receiver);
    builder.close_aliases();
    builder.check_returned_locals();
    Built {
        graph: builder.graph,
        diagnostics: builder.diagnostics,
        nested: builder.nested,
        called_once: builder.consuming,
        used_sources: builder.used_sources,
    }
}

#[derive(Clone, Copy)]
struct Sides {
    ownership: bool,
    borrow: bool,
}

const BOTH: Sides = Sides {
    ownership: true,
    borrow: true,
};
const OWNERSHIP: Sides = Sides {
    ownership: true,
    borrow: false,
};
const BORROW: Sides = Sides {
    ownership: false,
    borrow: true,
};

/// A lexical scope: its owned locals, in initialization order, and the
/// loans its reference locals hold. Both end when the scope exits.
#[derive(Clone)]
struct Scope {
    range: SourceRange,
    locals: Vec<(Place, SourceRange, Option<Type>)>,
    loans: Vec<LoanId>,
}

struct CfgBuilder<'c, 'a> {
    context: &'c Context<'a>,
    module: ModuleId,
    /// The file, for a diagnostic's range.
    path: &'a str,
    module_path: &'a [String],
    graph: Graph,
    body: BodyId,
    block: BlockId,
    /// The current body's exit block, where `return` goes.
    exit: BlockId,
    scopes: Vec<Scope>,
    /// The place each reference local borrows, for `*r`.
    references: BTreeMap<NodeKey, Place>,
    /// The loans each reference local holds.
    loans_of: BTreeMap<NodeKey, Vec<LoanId>>,
    /// The body and scope depth that declare each local: a loan a
    /// reassigned reference takes lasts until that scope ends.
    declared_in: BTreeMap<NodeKey, (BodyId, usize)>,
    /// While `r = value` is lowered: `r`, and the loans it now holds.
    rebinding: Option<(NodeKey, Vec<LoanId>)>,
    /// A value made for a call whose result views it, found while the
    /// result's loans are bound: destroyed at the end of its statement
    /// (02 §06.05 rule 3), so a name can't keep the result.
    viewed_temporary: Option<(SourceRange, Option<Type>)>,
    /// Each `(alias, source)` copy of a reference's loans: closed over at
    /// the end, since a loop can reassign `source` after the copy.
    aliases: Vec<(NodeKey, NodeKey)>,
    /// The method receiver: `(place, method range, movable)`; only a
    /// consuming (`this: Self`) receiver is movable.
    receiver: Option<(Place, SourceRange, bool)>,
    /// The borrowed parameters a function may return a borrow of (its
    /// result's sources), each with its lifetime region index.
    returnable: BTreeMap<NodeKey, u32>,
    /// The `let s = "text";` locals: references to static text only, as
    /// they are never reassigned (02 §07.03).
    static_text: BTreeSet<NodeKey>,
    /// The function's borrowed parameters, by name: what a returned
    /// `Box<dyn Fn>` may capture when its result is declared `from` them.
    borrowed_parameters: BTreeMap<NodeKey, String>,
    /// Lambdas passed straight to a standard collection operation: the
    /// references they are given are valid only for that call (02 §07.03
    /// "Callbacks"), so they may not return them.
    callbacks: BTreeSet<NodeKey>,
    /// The borrowed parameters a closure or box local captures.
    captured_parameters: BTreeMap<NodeKey, BTreeSet<NodeKey>>,
    /// Locals returned by the body, checked once it is lowered.
    returned_locals: Vec<ReturnedLocal>,
    /// The field accesses already checked for visibility (R0004).
    private_checked: BTreeSet<NodeKey>,
    diagnostics: Vec<Diagnostic>,
    nested: Vec<&'a Function>,
    /// The lambdas whose bodies are being lowered, innermost last.
    lambdas: Vec<LambdaFrame>,
    /// The receivers of this body that keep what was stored into them
    /// (`s` of `s.spawn(f)`): their loans last to the body's end.
    held_to_end: Vec<NodeKey>,
    /// The `move` lambdas whose bodies move a capture: calling one moves
    /// the closure, so it can be called once.
    consuming: BTreeSet<NodeKey>,
    /// The parameters the returns use, as [`Built::used_sources`].
    used_sources: BTreeSet<NodeKey>,
    /// While a match arm's guard is lowered: the arm's value bindings,
    /// which the guard may only read (06 §15.05 "Guards").
    guarded: BTreeSet<NodeKey>,
}

/// A local a `return` gives back: what it may hold is
/// checked against `returnable`, the parameters the result may borrow
/// from where it is returned (a lambda's own, inside a lambda).
struct ReturnedLocal {
    local: NodeKey,
    range: SourceRange,
    returnable: BTreeSet<NodeKey>,
    /// A reference must hold a borrow of one; a container may hold none.
    reference: bool,
}

/// A lambda whose body is being lowered.
struct LambdaFrame {
    /// How it captures each variable, by declaration.
    captures: BTreeMap<NodeKey, CaptureKind>,
    /// Whether its body moves a capture.
    consumes: bool,
}

impl<'c, 'a> CfgBuilder<'c, 'a> {
    /// Reports the error `code` at `range`.
    fn error(&mut self, code: &str, message: impl Into<String>, range: SourceRange) {
        self.diagnostics
            .push(Diagnostic::error(code, message, range));
    }

    // ---- graph building ----

    fn new_block(&mut self) -> BlockId {
        let blocks = &mut self.graph.bodies[self.body].blocks;
        blocks.push(BasicBlock {
            ops: Vec::new(),
            next: Terminator::Return,
        });
        blocks.len() - 1
    }

    fn push(&mut self, op: Op) {
        if let Op::Use {
            place,
            range,
            moving: true,
        } = &op
        {
            if self.guarded.contains(&place.declaration) {
                let message = format!(
                    "a guard only reads: it can't move `{}`; move it in the arm's block, or `copy` it",
                    place.name
                );
                let range = range.clone();
                self.error("O0024", message, range);
            }
        }
        self.graph.bodies[self.body].blocks[self.block].ops.push(op);
    }

    fn terminate(&mut self, next: Terminator) {
        self.graph.bodies[self.body].blocks[self.block].next = next;
    }

    /// Lowers each arm from the current block and joins them after.
    fn branch<T: Copy>(&mut self, arms: &[T], mut lower_arm: impl FnMut(&mut Self, T)) {
        let join = self.new_block();
        let mut targets = Vec::new();
        let start = self.block;
        for arm in arms {
            let target = self.new_block();
            targets.push(target);
            self.block = target;
            lower_arm(self, *arm);
            self.terminate(Terminator::Goto(join));
        }
        self.block = start;
        self.terminate(Terminator::Branch(targets));
        self.block = join;
    }

    /// Lowers a loop: `head` runs before each iteration's test, `body` after.
    fn repeat(&mut self, head: impl FnOnce(&mut Self), body: impl FnOnce(&mut Self)) {
        let start = self.new_block();
        self.terminate(Terminator::Goto(start));
        self.block = start;
        head(self);
        let test = self.block;
        let iteration = self.new_block();
        let exit = self.new_block();
        self.block = test;
        self.terminate(Terminator::Branch(vec![iteration, exit]));
        self.block = iteration;
        body(self);
        self.terminate(Terminator::Goto(start));
        self.block = exit;
    }

    /// A fact in the `initialized` state.
    fn fact(
        &mut self,
        range: SourceRange,
        place: Option<&Place>,
        operation: SafetyOperation,
        lifetime: Option<LifetimeRegion>,
        related: Vec<SourceRange>,
    ) {
        let initialized = OwnershipState::Initialized;
        self.push(Op::Fact(fact(
            range,
            place,
            operation,
            initialized,
            lifetime,
            related,
        )));
    }

    fn report(&mut self, code: &str, message: &str, range: SourceRange) {
        self.diagnostics
            .push(borrow_diagnostic(code, message, range, None));
    }

    // ---- lookups ----

    fn key(&self, node: NodeId) -> NodeKey {
        self.context.key(self.module, node)
    }

    fn range(&self, expression: &Expression) -> SourceRange {
        span_range(self.path, expression.span)
    }

    fn ty(&self, expression: &Expression) -> Option<&'c Type> {
        self.context.expression_type(self.module, expression)
    }

    fn is_copy(&self, expression: &Expression) -> bool {
        self.ty(expression)
            .is_some_and(|ty| is_copy_type(ty, &self.context.types.copy_types))
    }

    /// Whether the spread `...value` copies every field it takes: those of
    /// its record type not in `written`, each `Copy` (06 §15.03 "Records,
    /// moves and borrows"). Then it reads `value` and moves nothing.
    fn spread_copies(&self, value: &Expression, written: &[&str]) -> bool {
        let mut ty = self.ty(value);
        while let Some(Type::Reference { target, .. }) = ty {
            ty = Some(target);
        }
        let Some(Type::Named(key, _)) = ty else {
            return false;
        };
        let Some(record) = self.context.record_fields.get(key) else {
            return false;
        };
        record.fields.iter().all(|(name, field, _)| {
            written.contains(&name.as_str())
                || field
                    .as_ref()
                    .is_some_and(|field| is_copy_type(field, &self.context.types.copy_types))
        })
    }

    /// Whether `expression` is a view, through any number of views, of a
    /// `Copy` value.
    fn views_copy(&self, expression: &Expression) -> bool {
        let mut ty = match self.ty(expression) {
            Some(Type::Reference { target, .. }) => &**target,
            _ => return false,
        };
        while let Type::Reference { target, .. } = ty {
            ty = target;
        }
        is_copy_type(ty, &self.context.types.copy_types)
    }

    fn is_reference(&self, expression: &Expression) -> bool {
        matches!(self.ty(expression), Some(Type::Reference { .. }))
    }

    fn is_mutable_reference(&self, expression: &Expression) -> bool {
        matches!(
            self.ty(expression),
            Some(Type::Reference { mutable: true, .. })
        )
    }

    /// An assignment to `target` drops its old value (03 §09.03); through
    /// `*r` it is always there, otherwise unless it was moved.
    fn old_value(&mut self, target: &Expression) {
        let ty = match self.ty(target) {
            Some(Type::Reference { .. }) | None => return,
            Some(_) if self.is_copy(target) => return,
            Some(ty) => ty.clone(),
        };
        let range = self.range(target);
        match self.place(target) {
            Some(place) => self.push(Op::DropOld { place, range, ty }),
            None => self.push(Op::DropTemporary { range, ty }),
        }
    }

    /// Drops `value` at the end of its statement if it is an owned
    /// temporary that nothing takes (03 §09.03: its destructor's effects).
    fn temporary(&mut self, value: &Expression) {
        // A name that is not a place names a type, variant or function
        // (`File.make()`), not a value.
        if matches!(value.kind, ExpressionKind::Name(_))
            || self.place(value).is_some()
            || self.is_copy(value)
        {
            return;
        }
        match self.ty(value) {
            None | Some(Type::Reference { .. }) => {}
            Some(ty) => {
                let ty = ty.clone();
                self.push(Op::DropTemporary {
                    range: self.range(value),
                    ty,
                });
            }
        }
    }

    fn type_key(&self, expression: &Expression) -> Option<SymbolKey> {
        named_type_key(self.ty(expression)).cloned()
    }
}

/// The callee and arguments of a call, or of a pipeline stage read as the
/// call it is (03 §09.04): `x |> f(a)` is `f(x, a)`, `x |> f(a, $)` is
/// `f(a, x)` and `x |> f` is `f(x)`.
/// Whether a value of `ty` is a box, `Vec` or `String` in an `Arena`, or
/// the `Result` that `Box.tryNewIn` gives: it keeps the borrow of its arena.
/// Whether `ty` is or holds a view (`View<P>`, `Option<View<P>>`, `(View<P>, i32)`);
/// a closure's captures are not counted.
fn type_holds_reference(ty: &Type) -> bool {
    match ty {
        Type::Reference { .. } => true,
        Type::Named(key, _)
            if super::setup::VIEW_TYPES
                .iter()
                .any(|name| crate::typecheck::is_prelude_type(key, name)) =>
        {
            true
        }
        Type::Named(_, arguments) | Type::Tuple(arguments) => {
            arguments.iter().any(type_holds_reference)
        }
        _ => false,
    }
}

fn holds_arena(ty: &Type) -> bool {
    let allocator = match ty {
        Type::Named(key, arguments)
            if crate::typecheck::is_prelude_type(key, "Vec")
                || crate::typecheck::is_prelude_type(key, "Table") =>
        {
            arguments.get(1)
        }
        Type::Named(key, arguments) if crate::typecheck::is_prelude_type(key, "String") => {
            arguments.first()
        }
        ty => box_arguments(ty).and_then(|arguments| arguments.get(1)),
    };
    matches!(allocator, Some(Type::Named(allocator, _))
        if crate::typecheck::is_prelude_type(allocator, "Arena"))
}

/// The type arguments of a box, or of the box in the `Result` a `try`
/// constructor gives.
fn box_arguments(ty: &Type) -> Option<&[Type]> {
    let ty = match ty {
        Type::Named(key, arguments)
            if key.name == "Result" && key.module == [crate::project::PRELUDE_MODULE] =>
        {
            arguments.first()?
        }
        ty => ty,
    };
    match ty {
        Type::Named(key, arguments) if crate::typecheck::is_box(key) => Some(arguments),
        _ => None,
    }
}

/// The values a conditional, `if` or `match` may give: its branches' tails.
fn branch_values(value: &Expression) -> Option<Vec<&Expression>> {
    match &value.kind {
        ExpressionKind::Conditional {
            then_value,
            else_value,
            ..
        } => Some(vec![then_value, else_value]),
        ExpressionKind::If {
            then_block,
            else_block,
            ..
        } => Some(
            [&then_block.tail, &else_block.tail]
                .into_iter()
                .flatten()
                .map(|tail| &**tail)
                .collect(),
        ),
        ExpressionKind::Match { arms, .. } => Some(
            arms.iter()
                .filter_map(|arm| arm.block.tail.as_deref())
                .collect(),
        ),
        _ => None,
    }
}

fn call_parts(expression: &Expression) -> Option<(&Expression, Vec<&Expression>)> {
    match &expression.kind {
        ExpressionKind::Call { callee, arguments } => Some((callee, arguments.iter().collect())),
        ExpressionKind::Binary {
            operator: BinaryOperator::Pipeline,
            left,
            right,
        } => match &right.kind {
            ExpressionKind::Call { callee, arguments } => {
                let mut parts: Vec<&Expression> = arguments.iter().collect();
                match arguments
                    .iter()
                    .position(|argument| matches!(argument.kind, ExpressionKind::Placeholder))
                {
                    Some(slot) => parts[slot] = left,
                    None => parts.insert(0, left),
                }
                Some((callee, parts))
            }
            _ => Some((right, vec![left])),
        },
        _ => None,
    }
}

/// The arguments of `expression` if it is a partial application (a call
/// with a `$` argument).
fn partial_arguments(expression: &Expression) -> Option<&[Expression]> {
    match &expression.kind {
        ExpressionKind::Call { arguments, .. }
            if arguments
                .iter()
                .any(|argument| matches!(argument.kind, ExpressionKind::Placeholder)) =>
        {
            Some(arguments)
        }
        _ => None,
    }
}

/// How a pattern binding binds its value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BindingKind {
    /// Moves the value, or copies a `Copy` one.
    Value,
    /// Under `copy`: copies it.
    Copied,
    Ref {
        mutable: bool,
    },
}

/// A binding in a pattern: its declaring node, span and name, how it binds,
/// and the record or payload fields it is nested in, outermost first. A
/// binding inside a tuple has no path: it reaches the whole scrutinee.
struct PatternBinding {
    node: crate::ast::NodeId,
    span: crate::source::Span,
    name: String,
    mode: BindingKind,
    path: Option<Vec<String>>,
}

/// The bindings `pattern` declares. `copied` is true under `copy`.
fn collect_bindings(
    pattern: &Pattern,
    path: Option<Vec<String>>,
    copied: bool,
    out: &mut Vec<PatternBinding>,
) {
    let value = if copied {
        BindingKind::Copied
    } else {
        BindingKind::Value
    };
    let fields = |fields: &[FieldPattern], out: &mut Vec<PatternBinding>| {
        for field in fields {
            let path = path.clone().map(|mut path| {
                path.push(field.name.clone());
                path
            });
            match &field.pattern {
                Some(pattern) => collect_bindings(pattern, path, copied, out),
                // `{ radius }` binds `radius` on the field's own node.
                None => out.push(PatternBinding {
                    node: field.id,
                    span: field.span,
                    name: field.name.clone(),
                    mode: value,
                    path,
                }),
            }
        }
    };
    match &pattern.kind {
        PatternKind::Reference { mutable, name } => out.push(PatternBinding {
            node: pattern.id,
            span: pattern.span,
            name: name.clone(),
            mode: BindingKind::Ref { mutable: *mutable },
            path,
        }),
        PatternKind::Binding { name } => out.push(PatternBinding {
            node: pattern.id,
            span: pattern.span,
            name: name.clone(),
            mode: value,
            path,
        }),
        // `Circle c` binds the whole payload: the matched place itself.
        PatternKind::Variant {
            payload: VariantPayload::Binding(name, node, span),
            ..
        } => out.push(PatternBinding {
            node: *node,
            span: *span,
            name: name.clone(),
            mode: value,
            path,
        }),
        PatternKind::Variant {
            payload: VariantPayload::Record(record),
            ..
        } => fields(record, out),
        PatternKind::Record(record) => fields(record, out),
        PatternKind::Tuple(elements) => {
            for element in elements {
                collect_bindings(element, None, copied, out);
            }
        }
        PatternKind::Move(inner) => collect_bindings(inner, path, false, out),
        // Each pattern binds the same names on the same nodes (06 §15.05
        // "Or-patterns"): the first pattern's, reaching the whole
        // scrutinee where the patterns reach different parts.
        PatternKind::Or(alternatives) => {
            let mut first = Vec::new();
            let mut rest = Vec::new();
            for (index, alternative) in alternatives.iter().enumerate() {
                let into = if index == 0 { &mut first } else { &mut rest };
                collect_bindings(alternative, path.clone(), copied, into);
            }
            for mut binding in first {
                if rest
                    .iter()
                    .any(|other| other.node == binding.node && other.path != binding.path)
                {
                    binding.path = None;
                }
                out.push(binding);
            }
        }
        PatternKind::Copy(inner) => collect_bindings(inner, path, true, out),
        PatternKind::Variant {
            payload: VariantPayload::None | VariantPayload::Positional(_),
            ..
        }
        | PatternKind::Literal(_)
        | PatternKind::Ignore => {}
    }
}

/// The expression a turbofish (`f::<T>`) gives arguments to, or `expression`
/// itself.
pub(crate) fn without_turbofish(expression: &Expression) -> &Expression {
    match &expression.kind {
        ExpressionKind::Turbofish { value, .. } => value,
        _ => expression,
    }
}
