//! Transformation chains and sequences in lowering (03 §09.04, 02 §07.04–§07.06).
//! Every `Slice`, `Vec` and `Sequence`
//! transformation lowers to one loop at its call, as the interpreter runs
//! it:
//!
//! - A chain the effects pass marked fused runs one element at a time:
//!   each element goes through every step before the next starts, and a
//!   consumer that can stop early stops pulling.
//! - Any other stage is an ordinary call of its prelude body (04 §11.02).
//!   `Slice.zipMut` and `sum` have none: they run alone over their source
//!   here.
//! - A sequence is a chain waiting to be consumed: its source and its
//!   steps' arguments are evaluated where it is made, and its loop is
//!   built where a consumer or a `for` loop takes it, in the same function.
//!
//! Elements a chain never reaches are destroyed after it, in index order,
//! then its steps' functions, then the consumer's.

use super::{FnLowerer, Lowered, Value};
use crate::ast::{BinaryOperator, Block, Expression, ExpressionKind, NodeId};
use crate::ir::{
    self, AbortKind, BinOp, Callee, CmpOp, Constant, FloatKind, IntKind, IrType, Loc, Operand,
    Place, Projection, Rvalue, SliceKind, TerminatorKind,
};
use crate::project::{chain_role, Chain};
use crate::resolver::{NodeKey, ReferenceTarget};
use crate::source::Span;
use crate::typecheck::Type;

const USIZE: IrType = IrType::Int(IntKind::Usize);

/// One call of a chain operation, written `Ns.op(source, ...)` or piped as
/// `source |> Ns.op(...)`.
#[derive(Clone)]
pub(super) struct Link<'e> {
    /// The call, or the pipeline that pipes into it: its checked type is
    /// the stage's.
    expression: &'e Expression,
    namespace: &'static str,
    operation: &'e str,
    source: &'e Expression,
    arguments: Vec<&'e Expression>,
}

impl Link<'_> {
    fn is_step(&self) -> bool {
        chain_role(self.namespace, self.operation) == Chain::Step
    }

    fn is_consumer(&self) -> bool {
        chain_role(self.namespace, self.operation) == Chain::Consumer
    }

    /// A call that makes a sequence from a collection or text.
    fn is_source(&self) -> bool {
        chain_role(self.namespace, self.operation) == Chain::Source
    }
}

/// `expression` as a chain operation, if it is one. A call with a `$` is
/// an ordinary call.
pub(super) fn link(expression: &Expression) -> Option<Link<'_>> {
    let (call, piped) = match &expression.kind {
        ExpressionKind::Binary {
            operator: BinaryOperator::Pipeline,
            left,
            right,
        } => (&**right, Some(&**left)),
        _ => (expression, None),
    };
    let ExpressionKind::Call { callee, arguments } = &call.kind else {
        return None;
    };
    let callee = match &callee.kind {
        ExpressionKind::Turbofish { value, .. } => &**value,
        _ => &**callee,
    };
    let ExpressionKind::Field { value, name } = &callee.kind else {
        return None;
    };
    let namespace = match &value.kind {
        ExpressionKind::Name(name) => match name.as_str() {
            "Slice" => "Slice",
            "Vec" => "Vec",
            "Sequence" => "Sequence",
            "String" => "String",
            "Table" => "Table",
            _ => return None,
        },
        _ => return None,
    };
    if arguments
        .iter()
        .any(|argument| matches!(argument.kind, ExpressionKind::Placeholder))
    {
        return None;
    }
    let mut arguments = arguments.iter();
    let source = match piped {
        Some(left) => left,
        None => arguments.next()?,
    };
    let link = Link {
        expression,
        namespace,
        operation: name,
        source,
        arguments: arguments.collect(),
    };
    let chain =
        matches!(namespace, "Slice" | "Vec" | "Sequence") && (link.is_step() || link.is_consumer());
    (chain || link.is_source()).then_some(link)
}

/// A function value a step or consumer calls: the local holding it, and
/// its checked type.
#[derive(Clone)]
pub(super) struct Callable {
    pub(super) local: u32,
    pub(super) ty: Type,
}

/// `Slice.groupBy`'s key function, with its result's checked type, for
/// its `eq`, and IR type.
#[derive(Clone)]
struct GroupKey {
    function: Callable,
    ty: Type,
    ir: IrType,
}

/// Where a chain's elements come from.
#[derive(Clone)]
enum Source {
    /// References to the elements of a `&[T]`/`&mut [T]` local.
    Refs { view: u32, mutable: bool },
    /// The elements of a `Vec` moved into `vec`, which the chain consumes:
    /// those it never reaches are destroyed, then its buffer freed.
    Owned { vec: u32 },
    /// The elements a `Vec.drain` moved out of the `Vec` behind `vec`,
    /// whose count is now 0 and which keeps its buffer.
    Drained { vec: u32, count: u32 },
    /// Sub-slices of `size` elements of a slice, the last one shorter; or,
    /// for `windows`, one of `size` neighbours at each index (02 §07.06.04).
    Chunks {
        view: u32,
        size: u32,
        mutable: bool,
        windows: bool,
    },
    /// `Slice.groupBy`: each run of neighbours of the slice in `view`
    /// whose keys equal the run's first one, as a sub-slice (02 §07.06.04).
    Groups {
        view: u32,
        key: Box<GroupKey>,
        span: Span,
    },
    /// The bytes of a `&str`, or its characters, each decoded by the
    /// prelude function named in `decode` (04 §11.02.21).
    Text { text: u32, decode: Option<String> },
    /// The parts of a `&str` between each `separator`, or its lines with
    /// no separator, each a `&str` of it (02 §07.06.15). The runtime finds
    /// each part and moves the index past it; for `split` the length is
    /// one more than the text's, so the part after the last separator
    /// comes out, empty or not.
    Parts { text: u32, separator: Option<u32> },
    /// Row views of the table behind `table`; `view` is the view's record
    /// type, not a local.
    Rows { table: u32, view: u32 },
    /// A sequence made elsewhere: the `Box<dyn>` in `seq`, whose method
    /// gives the next element or `None`.
    Dynamic { seq: u32 },
    /// `(a..b)`: the `usize` values from `first` up to `last`, the cursor
    /// itself being each element.
    Count { first: u32, last: u32 },
    /// `Sequence.unfold`: `step` called with the source behind the
    /// pointer in `source` and the state in `state`, lent mutably, until
    /// it gives `None` (02 §07.06.04).
    Unfold {
        source: u32,
        state: u32,
        step: Box<Callable>,
        /// The step's `Option` result.
        option: Box<IrType>,
        /// Whether the step takes the source's value, not the pointer.
        by_value: bool,
    },
}

#[derive(Clone)]
enum Step {
    Map(Callable, IrType),
    /// The predicate, and whether it gets the element itself (a
    /// `Slice.filter`, whose elements are references) or a reference to it.
    Filter(Callable, bool),
    /// `Slice.zip`/`zipMut`: references to the other slice's elements.
    ZipRefs {
        view: u32,
    },
    /// `Vec.zip`: the other `Vec`'s elements, taken as they pair.
    ZipOwned {
        vec: u32,
        at: u32,
    },
    /// `Sequence.zip`: the other sequence, pulled as they pair.
    ZipChain(Box<Plan>),
    /// The count of elements that reached it.
    Enumerate,
    /// `Sequence.takeWhile`: the predicate, which gets a reference to the
    /// element; the first element it rejects ends the chain (03 §09.04.03).
    TakeWhile(Callable),
}

/// A chain with its source and step arguments evaluated: a sequence, or a
/// fused chain about to run.
#[derive(Clone)]
pub(super) struct Plan {
    source: Source,
    /// The source's element type.
    element: IrType,
    /// Each step, with how many elements have reached it (a `usize` local
    /// made when the loop is built).
    steps: Vec<(Step, Option<u32>)>,
    /// The source's next index and its length, made when the loop is built.
    cursor: Option<(u32, u32)>,
}

impl Plan {
    /// Every local an opened plan keeps its state in, in a fixed order:
    /// what a sequence that leaves its function carries with it.
    pub(super) fn locals(&self, out: &mut Vec<u32>) {
        match &self.source {
            Source::Refs { view, .. } | Source::Chunks { view, .. } => {
                out.push(*view);
                if let Source::Chunks { size, .. } = &self.source {
                    out.push(*size);
                }
            }
            Source::Groups { view, key, .. } => out.extend([*view, key.function.local]),
            Source::Owned { vec } => out.push(*vec),
            Source::Drained { vec, count } => out.extend([*vec, *count]),
            Source::Text { text, .. } => out.push(*text),
            Source::Parts { text, separator } => {
                out.push(*text);
                out.extend(*separator);
            }
            Source::Rows { table, .. } => out.push(*table),
            Source::Dynamic { seq } => out.push(*seq),
            Source::Count { first, last } => out.extend([*first, *last]),
            Source::Unfold {
                source,
                state,
                step,
                ..
            } => out.extend([*source, *state, step.local]),
        }
        for (step, count) in &self.steps {
            match step {
                Step::Map(f, _) | Step::Filter(f, _) | Step::TakeWhile(f) => out.push(f.local),
                Step::ZipRefs { view } => out.push(*view),
                Step::ZipOwned { vec, at } => out.extend([*vec, *at]),
                Step::ZipChain(other) => other.locals(out),
                Step::Enumerate => {}
            }
            out.extend(*count);
        }
        if let Some((index, length)) = self.cursor {
            out.extend([index, length]);
        }
    }

    /// How a `parallel for` reaches the source's elements by index: `Some(None)`
    /// one at each index, `Some(Some(size))` a chunk of the `size` local's
    /// count at every `size`th; `None` for a source it can't split.
    pub(super) fn parallel_stride(&self) -> Option<Option<u32>> {
        if !self.steps.is_empty() {
            return None;
        }
        match &self.source {
            Source::Refs { .. } | Source::Rows { .. } => Some(None),
            Source::Chunks {
                size,
                windows: false,
                ..
            } => Some(Some(*size)),
            _ => None,
        }
    }

    /// An opened plan's next index and its length.
    pub(super) fn cursor(&self) -> (u32, u32) {
        self.cursor.expect("an opened plan")
    }

    /// The same plan over other locals, `map` giving each one's new local.
    pub(super) fn remap(&mut self, map: &std::collections::HashMap<u32, u32>) {
        let at = |local: &mut u32| *local = map[local];
        match &mut self.source {
            Source::Refs { view, .. } => at(view),
            Source::Chunks { view, size, .. } => {
                at(view);
                at(size);
            }
            Source::Groups { view, key, .. } => {
                at(view);
                at(&mut key.function.local);
            }
            Source::Owned { vec } => at(vec),
            Source::Drained { vec, count } => {
                at(vec);
                at(count);
            }
            Source::Text { text, .. } => at(text),
            Source::Parts { text, separator } => {
                at(text);
                if let Some(separator) = separator {
                    at(separator);
                }
            }
            Source::Rows { table, .. } => at(table),
            Source::Dynamic { seq } => at(seq),
            Source::Count { first, last } => {
                at(first);
                at(last);
            }
            Source::Unfold {
                source,
                state,
                step,
                ..
            } => {
                at(source);
                at(state);
                at(&mut step.local);
            }
        }
        for (step, count) in &mut self.steps {
            match step {
                Step::Map(f, _) | Step::Filter(f, _) | Step::TakeWhile(f) => at(&mut f.local),
                Step::ZipRefs { view } => at(view),
                Step::ZipOwned { vec, at: index } => {
                    at(vec);
                    at(index);
                }
                Step::ZipChain(other) => other.remap(map),
                Step::Enumerate => {}
            }
            if let Some(count) = count {
                at(count);
            }
        }
        if let Some((index, length)) = &mut self.cursor {
            at(index);
            at(length);
        }
    }

    /// A plan over a sequence made elsewhere, held in `seq`.
    pub(super) fn dynamic(seq: u32, element: IrType) -> Plan {
        Plan {
            source: Source::Dynamic { seq },
            element,
            steps: Vec::new(),
            cursor: None,
        }
    }

    /// Whether the chain owns elements it must destroy when it stops.
    fn owns(&self) -> bool {
        matches!(
            self.source,
            Source::Owned { .. }
                | Source::Drained { .. }
                | Source::Dynamic { .. }
                | Source::Unfold { .. }
        ) || self.steps.iter().any(|(step, _)| match step {
            Step::ZipOwned { .. } => true,
            Step::ZipChain(other) => other.owns(),
            _ => false,
        })
    }
}

/// What a consumer does with each element.
enum Sink {
    Fold {
        acc: u32,
        f: Callable,
    },
    /// `tryFold` (`folds`) or `tryForEach`: `out` always holds a whole
    /// `Result`, `Ok` with the accumulator until an `Err` stops the chain.
    Try {
        folds: bool,
        f: Callable,
        out: u32,
        ok: u32,
        value: (u32, IrType),
    },
    ForEach {
        f: Callable,
    },
    Sum {
        total: SumState,
    },
    Count {
        count: u32,
    },
    Test {
        test: Callable,
        any: bool,
        lend: bool,
        result: u32,
    },
    Find {
        test: Callable,
        lend: bool,
        found: u32,
        some: (u32, u32),
    },
    Collect {
        out: u32,
        push: String,
    },
}

/// A running sum: integers add left to right, aborting on overflow; floats
/// keep the partial sums of a binary counter, so the result is the
/// balanced-tree sum of 03 §10.02.
enum SumState {
    Int(u32),
    Float {
        stack: u32,
        depth: u32,
        count: u32,
        ty: IrType,
    },
}

impl<'a> FnLowerer<'_, 'a> {
    /// The chain operation `expression` lowered as a loop, or `None` when
    /// it isn't one. A sequence that isn't consumed here is an error: only
    /// a binding, a consumer or a `for` loop takes one.
    pub(super) fn chain_value(&mut self, expression: &'a Expression) -> Lowered<Option<Value>> {
        let Some(stage) = link(expression) else {
            return Ok(None);
        };
        if stage.namespace == "Sequence" && stage.is_consumer() {
            // A consumer written in Struck is an ordinary call: its
            // sequence is a value (04 §11.02).
            if self.has_prelude_body(&stage) {
                return Ok(None);
            }
            let Some(plan) = self.plan_of(stage.source, true)? else {
                return Ok(Some(None));
            };
            return self.consume(&stage, plan).map(Some);
        }
        if stage.is_source() || stage.namespace == "Sequence" {
            // A sequence that leaves where it is made: a value.
            let Some(ty) = self.checked_type(self.key(expression.id)) else {
                return Err(self.error(expression.span, "a sequence with no checked type"));
            };
            let Some(plan) = self.plan_of(expression, true)? else {
                return Ok(Some(None));
            };
            return self
                .box_sequence(plan, &ty, expression.span)
                .map(|value| Some(Some(value)));
        }
        let fused = self.cx.index.fused.contains(&self.key(expression.id));
        // A stage alone whose prelude body does the work is an ordinary
        // call (04 §11.02).
        if !fused && self.has_prelude_body(&stage) {
            return Ok(None);
        }
        if stage.is_consumer() {
            let source = if fused {
                self.plan_of(stage.source, true)?
            } else {
                self.plan_of_value(&stage)?
            };
            let Some(plan) = source else {
                return Ok(Some(None));
            };
            return self.consume(&stage, plan).map(Some);
        }
        // A step alone: its elements collected into a new `Vec`.
        let Some(mut plan) = self.plan_of_value(&stage)? else {
            return Ok(Some(None));
        };
        if !self.push_step(&mut plan, &stage)? {
            return Ok(Some(None));
        }
        self.consume(&stage, plan).map(Some)
    }

    /// Whether the prelude's body of the stage's operation is a real one.
    fn has_prelude_body(&self, stage: &Link<'a>) -> bool {
        let ty = crate::resolver::SymbolKey {
            module: vec![crate::project::PRELUDE_MODULE.to_owned()],
            kind: crate::resolver::SymbolKind::Type,
            name: stage.namespace.to_owned(),
        };
        self.cx
            .index
            .methods
            .get(&(ty, stage.operation.to_owned()))
            .is_some_and(|method| !crate::project::is_placeholder_body(method.body))
    }

    /// `let q = sequence`: the sequence's plan, kept until it is consumed.
    /// `None` when the binding isn't a sequence.
    pub(super) fn sequence_binding(
        &mut self,
        id: NodeId,
        value: &'a Expression,
    ) -> Lowered<Option<bool>> {
        let key = self.key(id);
        let is_sequence = matches!(
            self.checked_type(key),
            Some(Type::Named(ref name, _)) if crate::typecheck::is_prelude_type(name, "Sequence")
        );
        if !is_sequence {
            return Ok(None);
        }
        let Some(plan) = self.plan_of(value, true)? else {
            return Ok(Some(false));
        };
        if plan.owns() {
            self.sequences.push((self.stack.len(), key));
        }
        self.plans.insert(key, plan);
        Ok(Some(true))
    }

    /// Whether `for` over `iterable` runs a chain: a fused chain of steps,
    /// or a sequence.
    pub(super) fn is_chain_loop(&self, iterable: &'a Expression) -> bool {
        if let Some(stage) = link(iterable) {
            return stage.is_source() || stage.is_step();
        }
        self.sequence_local(iterable).is_some() || self.sequence_element(iterable).is_some()
    }

    /// `T` when `expression` is a `Sequence<T>`.
    pub(super) fn sequence_element(&self, expression: &Expression) -> Option<Type> {
        match self.checked_type(self.key(expression.id))? {
            Type::Named(name, arguments)
                if crate::typecheck::is_prelude_type(&name, "Sequence") =>
            {
                arguments.into_iter().next()
            }
            _ => None,
        }
    }

    /// The binding a name reads, when it holds a sequence's plan.
    pub(super) fn sequence_local(&self, expression: &Expression) -> Option<NodeKey> {
        let ExpressionKind::Name(_) = &expression.kind else {
            return None;
        };
        match self.cx.index.references.get(&self.key(expression.id)) {
            Some(ReferenceTarget::Local { node, .. }) if self.plans.contains_key(node) => {
                Some(*node)
            }
            _ => None,
        }
    }

    /// `for (let name in iterable)` over a chain: the body runs with each
    /// element, bound by value.
    pub(super) fn chain_loop(
        &mut self,
        binding_id: NodeId,
        name: &str,
        iterable: &'a Expression,
        body: &'a Block,
        span: Span,
    ) -> Lowered<bool> {
        let collected = link(iterable).is_some_and(|stage| {
            stage.is_step()
                && stage.namespace != "Sequence"
                && !self.cx.index.fused.contains(&self.key(iterable.id))
        });
        let plan = if collected {
            // A step alone runs first; the loop takes its new `Vec`'s
            // elements by value.
            self.collected_plan(iterable)?
        } else {
            self.plan_of(iterable, true)?
        };
        let Some(mut plan) = plan else {
            return Ok(false);
        };
        let loc = self.loc(span);
        self.open(&mut plan, loc);
        // A `return` from the body destroys what the chain hasn't reached.
        let owning = plan.owns();
        if owning {
            self.chains.push((self.stack.len(), plan.clone()));
        }
        let head = self.new_block();
        let exit = self.new_block();
        self.goto(head, loc);
        self.switch_to(head);
        let (value, ty) = self.next_of(&mut plan, exit, loc)?;
        let variable = self.local(ty.clone(), Some(name.to_owned()));
        let element = self.take(value, &ty);
        self.assign(Place::local(variable), Rvalue::Use(element), loc);
        let key = self.key(binding_id);
        self.vars.insert(key, variable);
        let mark = self.stack.len();
        self.own(variable, true);
        if self.block(body)?.is_some() {
            self.close_scope(mark, loc);
            self.goto(head, loc);
        } else {
            self.stack.truncate(mark);
        }
        if owning {
            self.chains.pop();
        }
        self.switch_to(exit);
        self.close(plan, loc);
        Ok(true)
    }

    // ----- plans --------------------------------------------------------

    /// The plan over the elements of the `Vec` the step `iterable` makes.
    fn collected_plan(&mut self, iterable: &'a Expression) -> Lowered<Option<Plan>> {
        let loc = self.loc(iterable.span);
        let value = match self.chain_value(iterable)? {
            Some(value) => value,
            None => self.expression(iterable)?,
        };
        let Some(value) = value else {
            return Ok(None);
        };
        let ty = self.type_of(iterable)?;
        let vec = self.local(ty, None);
        self.assign(Place::local(vec), Rvalue::Use(value), loc);
        let element = self.vec_element(vec);
        Ok(Some(Plan {
            source: Source::Owned { vec },
            element,
            steps: Vec::new(),
            cursor: None,
        }))
    }

    /// The plan of the chain `expression` makes: a sequence local's, or
    /// one built from its stages, evaluating the source and then each
    /// step's arguments in source order. `fused` follows `Slice`/`Vec`
    /// steps back to their source; otherwise a `Slice`/`Vec` value is the
    /// source.
    pub(super) fn plan_of(
        &mut self,
        expression: &'a Expression,
        fused: bool,
    ) -> Lowered<Option<Plan>> {
        if let Some(key) = self.sequence_local(expression) {
            return Ok(self.plans.remove(&key));
        }
        if let ExpressionKind::Range { start, end } = &expression.kind {
            return self.range_plan(start, end, expression.span);
        }
        let Some(stage) = link(expression) else {
            // A sequence made elsewhere: its value, pulled through its
            // method.
            let Some(element) = self.sequence_element(expression) else {
                return Err(self.unsupported(expression.span, "a chain over this value"));
            };
            let element = self.ir_type(&element, expression.span)?;
            let Some(value) = self.expression(expression)? else {
                return Ok(None);
            };
            let ty = self.type_of(expression)?;
            let seq = self.local(ty, None);
            let loc = self.loc(expression.span);
            self.assign(Place::local(seq), Rvalue::Use(value), loc);
            return Ok(Some(Plan::dynamic(seq, element)));
        };
        if stage.is_source() {
            return self.source_plan(&stage);
        }
        if !stage.is_step() {
            return Err(self.unsupported(expression.span, "a chain without a step"));
        }
        let inner = match link(stage.source) {
            Some(inner)
                if inner.is_source()
                    || inner.namespace == "Sequence"
                    || (fused && inner.is_step()) =>
            {
                self.plan_of(stage.source, fused)?
            }
            _ if self.sequence_local(stage.source).is_some()
                || self.sequence_element(stage.source).is_some() =>
            {
                self.plan_of(stage.source, fused)?
            }
            _ => self.plan_of_value(&stage)?,
        };
        let Some(mut plan) = inner else {
            return Ok(None);
        };
        if !self.push_step(&mut plan, &stage)? {
            return Ok(None);
        }
        Ok(Some(plan))
    }

    /// A plan over the value `stage.source` evaluates to: references into
    /// a slice for a `Slice` stage, the elements of a consumed `Vec` for a
    /// `Vec` one.
    fn plan_of_value(&mut self, stage: &Link<'a>) -> Lowered<Option<Plan>> {
        let span = stage.source.span;
        let loc = self.loc(span);
        let Some(value) = self.expression(stage.source)? else {
            return Ok(None);
        };
        let ty = self.type_of(stage.source)?;
        if stage.namespace == "Slice" {
            let IrType::Ptr { mutable, target } = &ty else {
                return Err(self.error(span, "a slice stage over a value that isn't a view"));
            };
            let IrType::Slice(element) = &**target else {
                return Err(self.error(span, "a slice stage over a value that isn't a slice"));
            };
            let mutable = *mutable && stage.operation == "zipMut";
            let view = self.local(ty.clone(), None);
            self.assign(Place::local(view), Rvalue::Use(value), loc);
            return Ok(Some(Plan {
                source: Source::Refs { view, mutable },
                element: IrType::ptr(mutable, (**element).clone()),
                steps: Vec::new(),
                cursor: None,
            }));
        }
        let element = match self.cx.field_at(&ty, None, 0) {
            Some(IrType::Buffer(element)) => *element,
            Some(IrType::ArenaBuffer(_)) => {
                return Err(self.unsupported(span, "a transformation of a `Vec` in an arena"))
            }
            _ => return Err(self.error(span, "a `Vec` stage over a value that isn't a `Vec`")),
        };
        let vec = self.local(ty, None);
        self.assign(Place::local(vec), Rvalue::Use(value), loc);
        Ok(Some(Plan {
            source: Source::Owned { vec },
            element,
            steps: Vec::new(),
            cursor: None,
        }))
    }

    /// The plan of `(a..b)`: both ends evaluated, in order, and counted
    /// from `a` (02 §07.06.04 "Sequences").
    fn range_plan(
        &mut self,
        start: &'a Expression,
        end: &'a Expression,
        span: Span,
    ) -> Lowered<Option<Plan>> {
        let Some(first) = self.expression(start)? else {
            return Ok(None);
        };
        let first = self.usize_local(first, span);
        let Some(last) = self.expression(end)? else {
            return Ok(None);
        };
        let last = self.usize_local(last, span);
        Ok(Some(Plan {
            source: Source::Count { first, last },
            element: USIZE,
            steps: Vec::new(),
            cursor: None,
        }))
    }

    /// `(a..b)` as a value that leaves where it is made: a boxed sequence.
    pub(super) fn range_value(&mut self, expression: &'a Expression) -> Lowered<Value> {
        let Some(ty) = self.checked_type(self.key(expression.id)) else {
            return Err(self.unsupported(expression.span, "a range outside a `for` loop"));
        };
        let Some(plan) = self.plan_of(expression, true)? else {
            return Ok(None);
        };
        self.box_sequence(plan, &ty, expression.span).map(Some)
    }

    /// The plan of a call that makes a sequence: its arguments evaluated.
    fn source_plan(&mut self, stage: &Link<'a>) -> Lowered<Option<Plan>> {
        let span = stage.expression.span;
        let loc = self.loc(span);
        if (stage.namespace, stage.operation) == ("Sequence", "unfold") {
            return self.unfold_plan(stage);
        }
        let Some(value) = self.expression(stage.source)? else {
            return Ok(None);
        };
        let ty = self.type_of(stage.source)?;
        let holder = self.local(ty.clone(), None);
        self.assign(Place::local(holder), Rvalue::Use(value), loc);
        let target = match &ty {
            IrType::Ptr { target, .. } => (**target).clone(),
            _ => return Err(self.error(span, "a sequence over a value that isn't a reference")),
        };
        let mutable = stage.operation.ends_with("Mut");
        let (source, element) = match (stage.namespace, stage.operation) {
            ("Slice", "sequence" | "sequenceMut") => {
                let IrType::Slice(element) = target else {
                    return Err(self.error(span, "a sequence over a value that isn't a slice"));
                };
                (
                    Source::Refs {
                        view: holder,
                        mutable,
                    },
                    IrType::ptr(mutable, *element),
                )
            }
            ("Slice", "chunks" | "chunksMut" | "windows") => {
                let windows = stage.operation == "windows";
                let IrType::Slice(element) = target else {
                    return Err(self.error(span, "chunks of a value that isn't a slice"));
                };
                let Some(argument) = stage.arguments.first() else {
                    return Err(self.error(span, "chunks without a size"));
                };
                let Some(size) = self.expression(argument)? else {
                    return Ok(None);
                };
                let size = self.usize_local(size, span);
                // A size of 0 aborts where the chunks are made (02 §07.06).
                let zero = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(
                        CmpOp::Eq,
                        Operand::Copy(Place::local(size)),
                        Operand::Const(Constant::Int(0, IntKind::Usize)),
                    ),
                    loc,
                );
                let message = if windows {
                    "a window size of 0"
                } else {
                    "a chunk size of 0"
                };
                self.abort_if(
                    zero,
                    AbortKind::Panic(Operand::Const(Constant::Str(message.to_owned()))),
                    loc,
                );
                (
                    Source::Chunks {
                        view: holder,
                        size,
                        mutable,
                        windows,
                    },
                    IrType::ptr(mutable, IrType::Slice(element)),
                )
            }
            ("Slice", "groupBy") => {
                let IrType::Slice(element) = target else {
                    return Err(self.error(span, "runs of a value that isn't a slice"));
                };
                let Some(key) = self.callable(stage.arguments.first().copied(), span)? else {
                    return Ok(None);
                };
                let Some(key_type) = callable_result(&key.ty) else {
                    return Err(self.error(span, "a key function with no result type"));
                };
                let key_ir = self.ir_type(&key_type, span)?;
                (
                    Source::Groups {
                        view: holder,
                        key: Box::new(GroupKey {
                            function: key,
                            ty: key_type,
                            ir: key_ir,
                        }),
                        span,
                    },
                    IrType::ptr(false, IrType::Slice(element)),
                )
            }
            ("String", "bytes" | "chars") => {
                let (decode, element) = if stage.operation == "chars" {
                    let key = crate::resolver::SymbolKey {
                        module: vec![crate::project::PRELUDE_MODULE.to_owned()],
                        name: "utf8CharNext".to_owned(),
                        kind: crate::resolver::SymbolKind::Function,
                    };
                    let symbol = self
                        .cx
                        .function_symbol(&key, &[])
                        .map_err(|error| self.at(span, error))?;
                    (Some(symbol), IrType::Char)
                } else {
                    (None, IrType::Int(IntKind::U8))
                };
                (
                    Source::Text {
                        text: holder,
                        decode,
                    },
                    element,
                )
            }
            ("String", "split") => {
                let Some(argument) = stage.arguments.first() else {
                    return Err(self.error(span, "a split without a separator"));
                };
                let Some(separator) = self.expression(argument)? else {
                    return Ok(None);
                };
                let text_type = IrType::ptr(false, IrType::Str);
                let local = self.local(text_type.clone(), None);
                self.assign(Place::local(local), Rvalue::Use(separator), loc);
                // An empty separator aborts where the parts are made
                // (02 §07.06.15).
                let length = self.temp(
                    USIZE,
                    Rvalue::Length(Operand::Copy(Place::local(local))),
                    loc,
                );
                let empty = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(
                        CmpOp::Eq,
                        length,
                        Operand::Const(Constant::Int(0, IntKind::Usize)),
                    ),
                    loc,
                );
                self.abort_if(
                    empty,
                    AbortKind::Panic(Operand::Const(Constant::Str(
                        "an empty separator".to_owned(),
                    ))),
                    loc,
                );
                (
                    Source::Parts {
                        text: holder,
                        separator: Some(local),
                    },
                    text_type,
                )
            }
            ("String", "lines") => (
                Source::Parts {
                    text: holder,
                    separator: None,
                },
                IrType::ptr(false, IrType::Str),
            ),
            ("Table", "rows" | "rowsMut") => {
                let view = match self.checked_type(self.key(stage.expression.id)) {
                    Some(Type::Named(_, arguments)) => match arguments.first() {
                        Some(view) => self.ir_type(view, span)?,
                        None => return Err(self.error(span, "rows without their view type")),
                    },
                    _ => return Err(self.error(span, "rows without a sequence type")),
                };
                let IrType::Named(index) = view else {
                    return Err(self.error(span, "a row view that isn't a record"));
                };
                (
                    Source::Rows {
                        table: holder,
                        view: index,
                    },
                    IrType::Named(index),
                )
            }
            ("Vec", "drain") => {
                // The elements move out now; the `Vec` keeps its buffer,
                // empty (02 §07.04).
                let element = match self.cx.field_at(&target, None, 0) {
                    Some(IrType::Buffer(element) | IrType::ArenaBuffer(element)) => *element,
                    _ => return Err(self.error(span, "a drain of a value that isn't a `Vec`")),
                };
                let count_place = deref_field(holder, 1);
                let count = self.usize_local(Operand::Copy(count_place.clone()), span);
                self.assign(
                    count_place,
                    Rvalue::Use(Operand::Const(Constant::Int(0, IntKind::Usize))),
                    loc,
                );
                (Source::Drained { vec: holder, count }, element)
            }
            _ => return Err(self.error(span, "an unknown sequence source")),
        };
        Ok(Some(Plan {
            source,
            element,
            steps: Vec::new(),
            cursor: None,
        }))
    }

    /// `Sequence.unfold(source, state, step)`: a pointer to the source,
    /// the state moved in, and the step (02 §07.06.04).
    fn unfold_plan(&mut self, stage: &Link<'a>) -> Lowered<Option<Plan>> {
        let span = stage.expression.span;
        let loc = self.loc(span);
        let element = self.element_of(stage.expression)?;
        let Some((place, ty)) = self.place_or_temporary(stage.source, loc)? else {
            return Ok(None);
        };
        let pointer = if let IrType::Ptr { .. } = ty {
            Rvalue::Use(Operand::Copy(place))
        } else {
            Rvalue::Ref {
                mutable: false,
                place,
            }
        };
        let pointer_type = match &ty {
            IrType::Ptr { .. } => ty.clone(),
            _ => IrType::ptr(false, ty.clone()),
        };
        let source = self.local(pointer_type, None);
        self.assign(Place::local(source), pointer, loc);
        let Some(argument) = stage.arguments.first() else {
            return Err(self.error(span, "an unfold without its state"));
        };
        let Some(value) = self.expression(argument)? else {
            return Ok(None);
        };
        let state_type = self.type_of(argument)?;
        let state = self.local(state_type, None);
        self.assign(Place::local(state), Rvalue::Use(value), loc);
        let Some(step) = self.callable(stage.arguments.get(1).copied(), span)? else {
            return Ok(None);
        };
        let Some(result) = callable_result(&step.ty) else {
            return Err(self.error(span, "a step with no result type"));
        };
        let option = self.ir_type(&result, span)?;
        // The source goes as the step's parameter takes it: the pointer,
        // or the value it points at.
        let wanted = match callable_parameters(&step.ty).and_then(|ps| ps.first().cloned()) {
            Some(ty) => Some(self.ir_type(&ty, span)?),
            None => None,
        };
        let pointer = self.locals[source as usize].ty.clone();
        let by_value = matches!(
            (&wanted, &pointer),
            (Some(wanted), IrType::Ptr { target, .. }) if wanted == &**target && wanted != &pointer
        );
        Ok(Some(Plan {
            source: Source::Unfold {
                source,
                state,
                step: Box::new(step),
                option: Box::new(option),
                by_value,
            },
            element,
            steps: Vec::new(),
            cursor: None,
        }))
    }

    /// The step's next element, or a jump to `end` when it gives `None`.
    fn unfold_next(
        &mut self,
        source: &Source,
        element: &IrType,
        end: u32,
        loc: Loc,
    ) -> Lowered<u32> {
        let Source::Unfold {
            source,
            state,
            step,
            option,
            by_value,
        } = source.clone()
        else {
            unreachable!("a plan over an unfold");
        };
        let (step, option) = (*step, *option);
        let mut at = Place::local(source);
        if by_value {
            at.projections.push(Projection::Deref);
        }
        let first = Operand::Copy(at);
        let state_type = self.locals[state as usize].ty.clone();
        let lent = self.temp(
            IrType::ptr(true, state_type),
            Rvalue::Ref {
                mutable: true,
                place: Place::local(state),
            },
            loc,
        );
        let got = self.call_value(&step, vec![first, lent], option.clone(), loc);
        let got = self.operand_place(got, option.clone(), loc);
        let some = self.cx.variant(&option, "Some").unwrap_or(1);
        let tag = self.temp(
            IrType::Int(IntKind::U32),
            Rvalue::Discriminant(got.clone()),
            loc,
        );
        let is_some = self.temp(
            IrType::Bool,
            Rvalue::Compare(
                CmpOp::Eq,
                tag,
                Operand::Const(Constant::Int(i128::from(some), IntKind::U32)),
            ),
            loc,
        );
        let inside = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition: is_some,
                then: inside,
                otherwise: end,
            },
            loc,
        );
        self.switch_to(inside);
        let value = self.local(element.clone(), None);
        let mut payload = got;
        payload.projections.push(Projection::Variant(some));
        payload.projections.push(Projection::Field(0));
        let read = if self.cx.is_copy(element) {
            Operand::Copy(payload)
        } else {
            Operand::Move(payload)
        };
        self.assign(Place::local(value), Rvalue::Use(read), loc);
        Ok(value)
    }

    /// Evaluates `stage`'s arguments and adds it to `plan`. `false` when
    /// the code diverged.
    fn push_step(&mut self, plan: &mut Plan, stage: &Link<'a>) -> Lowered<bool> {
        let span = stage.expression.span;
        let loc = self.loc(span);
        let step = match stage.operation {
            "map" | "filter" | "takeWhile" => {
                let Some(callable) = self.callable(stage.arguments.first().copied(), span)? else {
                    return Ok(false);
                };
                match stage.operation {
                    "map" => {
                        let out = self.element_of(stage.expression)?;
                        Step::Map(callable, out)
                    }
                    "filter" => Step::Filter(callable, stage.namespace == "Slice"),
                    _ => Step::TakeWhile(callable),
                }
            }
            "zip" | "zipMut" => {
                let Some(other) = stage.arguments.first().copied() else {
                    return Err(self.error(span, "`zip` without its other source"));
                };
                match stage.namespace {
                    "Sequence" => {
                        let Some(other) = self.plan_of(other, true)? else {
                            return Ok(false);
                        };
                        Step::ZipChain(Box::new(other))
                    }
                    "Slice" => {
                        let Some(value) = self.expression(other)? else {
                            return Ok(false);
                        };
                        let ty = self.type_of(other)?;
                        let view = self.local(ty, None);
                        self.assign(Place::local(view), Rvalue::Use(value), loc);
                        Step::ZipRefs { view }
                    }
                    _ => {
                        let Some(value) = self.expression(other)? else {
                            return Ok(false);
                        };
                        let ty = self.type_of(other)?;
                        if !matches!(self.cx.field_at(&ty, None, 0), Some(IrType::Buffer(_))) {
                            return Err(self.unsupported(span, "a `zip` with a `Vec` in an arena"));
                        }
                        let vec = self.local(ty, None);
                        self.assign(Place::local(vec), Rvalue::Use(value), loc);
                        let at = self
                            .usize_local(Operand::Const(Constant::Int(0, IntKind::Usize)), span);
                        Step::ZipOwned { vec, at }
                    }
                }
            }
            _ => Step::Enumerate,
        };
        plan.steps.push((step, None));
        Ok(true)
    }

    /// The function value `argument` evaluates to, in a local.
    fn callable(
        &mut self,
        argument: Option<&'a Expression>,
        span: Span,
    ) -> Lowered<Option<Callable>> {
        let Some(argument) = argument else {
            return Err(self.error(span, "a step without its function"));
        };
        let Some(ty) = self.checked_type(self.key(argument.id)) else {
            return Err(self.error(argument.span, "a function with no checked type"));
        };
        let loc = self.loc(argument.span);
        let Some(value) = self.expression(argument)? else {
            return Ok(None);
        };
        let ir = self.type_of(argument)?;
        let local = self.local(ir, None);
        self.assign(Place::local(local), Rvalue::Use(value), loc);
        Ok(Some(Callable { local, ty }))
    }

    /// The element type of the `Vec<T>` or `Sequence<T>` a stage gives.
    fn element_of(&mut self, expression: &'a Expression) -> Lowered<IrType> {
        match self.checked_type(self.key(expression.id)) {
            Some(Type::Named(_, arguments)) => match arguments.first() {
                Some(element) => self.ir_type(element, expression.span),
                None => Err(self.error(expression.span, "a stage without its element type")),
            },
            _ => Err(self.error(expression.span, "a stage that isn't a collection")),
        }
    }

    // ----- loops --------------------------------------------------------

    /// Makes the plan's counters: the source's next index and length, and
    /// each step's count.
    pub(super) fn open(&mut self, plan: &mut Plan, loc: Loc) {
        let zero = Operand::Const(Constant::Int(0, IntKind::Usize));
        let index = self.local(USIZE, None);
        let from = match &plan.source {
            Source::Count { first, .. } => Operand::Copy(Place::local(*first)),
            _ => zero.clone(),
        };
        self.assign(Place::local(index), Rvalue::Use(from), loc);
        let length = self.local(USIZE, None);
        let len = match &plan.source {
            Source::Refs { view, .. }
            | Source::Chunks { view, .. }
            | Source::Groups { view, .. } => Rvalue::Length(Operand::Copy(Place::local(*view))),
            Source::Text { text, .. }
            | Source::Parts {
                text,
                separator: None,
            } => Rvalue::Length(Operand::Copy(Place::local(*text))),
            Source::Parts {
                text,
                separator: Some(_),
            } => {
                let bytes = self.temp(
                    USIZE,
                    Rvalue::Length(Operand::Copy(Place::local(*text))),
                    loc,
                );
                Rvalue::Binary(
                    BinOp::Add,
                    bytes,
                    Operand::Const(Constant::Int(1, IntKind::Usize)),
                )
            }
            Source::Owned { vec } => Rvalue::Use(Operand::Copy(field(*vec, 1))),
            Source::Drained { count, .. } => Rvalue::Use(Operand::Copy(Place::local(*count))),
            Source::Rows { table, .. } => Rvalue::Use(Operand::Copy(deref_field(*table, 1))),
            Source::Dynamic { .. } | Source::Unfold { .. } => Rvalue::Use(zero.clone()),
            Source::Count { last, .. } => Rvalue::Use(Operand::Copy(Place::local(*last))),
        };
        self.assign(Place::local(length), len, loc);
        if let Source::Chunks {
            size,
            windows: true,
            ..
        } = plan.source
        {
            self.window_count(length, size, loc);
        }
        plan.cursor = Some((index, length));
        for (step, count) in &mut plan.steps {
            if let Step::ZipChain(other) = step {
                self.open(other, loc);
            }
            let local = self.local(USIZE, None);
            self.assign(Place::local(local), Rvalue::Use(zero.clone()), loc);
            *count = Some(local);
        }
    }

    /// `windows`' count of windows into `length`, which holds the slice's
    /// length: `length - size + 1`, or 0 when the slice is shorter.
    fn window_count(&mut self, length: u32, size: u32, loc: Loc) {
        let short = self.temp(
            IrType::Bool,
            Rvalue::Compare(
                CmpOp::Lt,
                Operand::Copy(Place::local(length)),
                Operand::Copy(Place::local(size)),
            ),
            loc,
        );
        let (none, some, join) = (self.new_block(), self.new_block(), self.new_block());
        self.terminate(
            TerminatorKind::Branch {
                condition: short,
                then: none,
                otherwise: some,
            },
            loc,
        );
        self.switch_to(none);
        self.assign(
            Place::local(length),
            Rvalue::Use(Operand::Const(Constant::Int(0, IntKind::Usize))),
            loc,
        );
        self.goto(join, loc);
        self.switch_to(some);
        let rest = self.temp(
            USIZE,
            Rvalue::Binary(
                BinOp::Sub,
                Operand::Copy(Place::local(length)),
                Operand::Copy(Place::local(size)),
            ),
            loc,
        );
        self.assign(
            Place::local(length),
            Rvalue::Binary(
                BinOp::Add,
                rest,
                Operand::Const(Constant::Int(1, IntKind::Usize)),
            ),
            loc,
        );
        self.goto(join, loc);
        self.switch_to(join);
    }

    /// Emits the code that takes the plan's next element through its
    /// steps: it goes on with the element's local and type, or jumps to
    /// `end` once the source or a `zip` runs out.
    pub(super) fn next_of(
        &mut self,
        plan: &mut Plan,
        end: u32,
        loc: Loc,
    ) -> Lowered<(u32, IrType)> {
        let (index, length) = plan.cursor.expect("an opened plan");
        let head = self.new_block();
        self.goto(head, loc);
        self.switch_to(head);
        let ty = plan.element.clone();
        let value = if let Source::Dynamic { seq } = plan.source {
            self.dynamic_next(seq, &ty, end, loc)?
        } else if let Source::Unfold { .. } = plan.source {
            self.unfold_next(&plan.source, &ty, end, loc)?
        } else if let Source::Groups { .. } = plan.source {
            self.group_next(&plan.source, index, length, end, loc)?
        } else {
            self.indexed_next(&plan.source, index, length, &ty, end, loc)
        };
        self.next_steps(plan, head, end, value, ty, loc)
    }

    /// The next element of an indexed source, or a jump to `end`.
    fn indexed_next(
        &mut self,
        source: &Source,
        index: u32,
        length: u32,
        ty: &IrType,
        end: u32,
        loc: Loc,
    ) -> u32 {
        let more = self.temp(
            IrType::Bool,
            Rvalue::Compare(
                CmpOp::Lt,
                Operand::Copy(Place::local(index)),
                Operand::Copy(Place::local(length)),
            ),
            loc,
        );
        let inside = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition: more,
                then: inside,
                otherwise: end,
            },
            loc,
        );
        self.switch_to(inside);
        let value = self.local(ty.clone(), None);
        let item = self.source_item(source, index, length, ty, loc);
        self.assign(Place::local(value), item, loc);
        // The decoder or the runtime moves the index past a character or a
        // part itself.
        if !matches!(
            source,
            Source::Text {
                decode: Some(_),
                ..
            } | Source::Parts { .. }
        ) {
            self.increment(index, loc);
        }
        value
    }

    /// Takes the element in `value` through the plan's steps.
    fn next_steps(
        &mut self,
        plan: &mut Plan,
        head: u32,
        end: u32,
        mut value: u32,
        mut ty: IrType,
        loc: Loc,
    ) -> Lowered<(u32, IrType)> {
        for (step, count) in &mut plan.steps {
            let count = count.expect("an opened step");
            match step {
                Step::Map(f, out) => {
                    let argument = self.take(value, &ty);
                    let result = self.call_value(f, vec![argument], out.clone(), loc);
                    ty = out.clone();
                    value = self.local(ty.clone(), None);
                    self.assign(Place::local(value), Rvalue::Use(result), loc);
                }
                Step::Filter(test, borrowed) => {
                    let holds = self.predicate(test, value, &ty, !*borrowed, loc);
                    let keep = self.new_block();
                    let skip = self.new_block();
                    self.terminate(
                        TerminatorKind::Branch {
                            condition: holds,
                            then: keep,
                            otherwise: skip,
                        },
                        loc,
                    );
                    self.switch_to(skip);
                    self.destroy(value, &ty, loc);
                    self.goto(head, loc);
                    self.switch_to(keep);
                }
                Step::TakeWhile(test) => {
                    let holds = self.predicate(test, value, &ty, true, loc);
                    let keep = self.new_block();
                    let stop = self.new_block();
                    self.terminate(
                        TerminatorKind::Branch {
                            condition: holds,
                            then: keep,
                            otherwise: stop,
                        },
                        loc,
                    );
                    self.switch_to(stop);
                    self.destroy(value, &ty, loc);
                    self.goto(end, loc);
                    self.switch_to(keep);
                }
                Step::ZipRefs { view } => {
                    let view = *view;
                    let other_length = self.temp(
                        USIZE,
                        Rvalue::Length(Operand::Copy(Place::local(view))),
                        loc,
                    );
                    self.until(count, other_length, value, &ty, end, loc);
                    let IrType::Ptr { mutable, target } = self.locals[view as usize].ty.clone()
                    else {
                        return Err(self.error_at(loc, "a zip over a value that isn't a view"));
                    };
                    let IrType::Slice(element) = *target else {
                        return Err(self.error_at(loc, "a zip over a value that isn't a slice"));
                    };
                    let mut at = Place::local(view);
                    at.projections.push(Projection::Deref);
                    at.projections.push(Projection::Index(count));
                    let paired = self.temp(
                        IrType::ptr(false, (*element).clone()),
                        Rvalue::Ref {
                            mutable: false,
                            place: at,
                        },
                        loc,
                    );
                    let _ = mutable;
                    let first = self.take(value, &ty);
                    ty = IrType::Tuple(vec![ty, IrType::ptr(false, *element)]);
                    value = self.local(ty.clone(), None);
                    self.assign(
                        Place::local(value),
                        Rvalue::Aggregate(ir::AggregateKind::Tuple, vec![first, paired]),
                        loc,
                    );
                }
                Step::ZipOwned { vec, at } => {
                    let (vec, at) = (*vec, *at);
                    let other_length = Operand::Copy(field(vec, 1));
                    self.until(at, other_length, value, &ty, end, loc);
                    let element = self.vec_element(vec);
                    let mut slot = field(vec, 0);
                    slot.projections.push(Projection::Index(at));
                    let paired = self.local(element.clone(), None);
                    self.assign(Place::local(paired), Rvalue::Use(Operand::Move(slot)), loc);
                    self.increment(at, loc);
                    let first = self.take(value, &ty);
                    let second = self.take(paired, &element);
                    ty = IrType::Tuple(vec![ty, element]);
                    value = self.local(ty.clone(), None);
                    self.assign(
                        Place::local(value),
                        Rvalue::Aggregate(ir::AggregateKind::Tuple, vec![first, second]),
                        loc,
                    );
                }
                Step::ZipChain(other) => {
                    let ran_out = self.new_block();
                    let (paired, paired_ty) = self.next_of(other, ran_out, loc)?;
                    let after = self.current;
                    self.switch_to(ran_out);
                    self.destroy(value, &ty, loc);
                    self.goto(end, loc);
                    self.switch_to(after);
                    let first = self.take(value, &ty);
                    let second = self.take(paired, &paired_ty);
                    ty = IrType::Tuple(vec![ty, paired_ty]);
                    value = self.local(ty.clone(), None);
                    self.assign(
                        Place::local(value),
                        Rvalue::Aggregate(ir::AggregateKind::Tuple, vec![first, second]),
                        loc,
                    );
                }
                Step::Enumerate => {
                    let first = self.take(value, &ty);
                    ty = IrType::Tuple(vec![USIZE, ty]);
                    value = self.local(ty.clone(), None);
                    self.assign(
                        Place::local(value),
                        Rvalue::Aggregate(
                            ir::AggregateKind::Tuple,
                            vec![Operand::Copy(Place::local(count)), first],
                        ),
                        loc,
                    );
                }
            }
            self.increment(count, loc);
        }
        Ok((value, ty))
    }

    /// The next run of a `Slice.groupBy`, or a jump to `end`: the cursor
    /// moves past each neighbour whose key equals the run's first one.
    fn group_next(
        &mut self,
        source: &Source,
        index: u32,
        length: u32,
        end: u32,
        loc: Loc,
    ) -> Lowered<u32> {
        let Source::Groups { view, key, span } = source.clone() else {
            unreachable!("a plan over runs");
        };
        let GroupKey {
            function: key,
            ty: key_type,
            ir: key_ir,
        } = *key;
        let more = self.below(index, length, loc);
        let inside = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition: more,
                then: inside,
                otherwise: end,
            },
            loc,
        );
        self.switch_to(inside);
        let low = self.usize_local(Operand::Copy(Place::local(index)), span);
        let first = self.local(key_ir.clone(), None);
        let computed = self.key_at(&key, view, index, &key_ir, loc);
        self.assign(Place::local(first), Rvalue::Use(computed), loc);
        self.increment(index, loc);
        let (scan, body, done) = (self.new_block(), self.new_block(), self.new_block());
        self.goto(scan, loc);
        self.switch_to(scan);
        let more = self.below(index, length, loc);
        self.terminate(
            TerminatorKind::Branch {
                condition: more,
                then: body,
                otherwise: done,
            },
            loc,
        );
        self.switch_to(body);
        let next = self.local(key_ir.clone(), None);
        let computed = self.key_at(&key, view, index, &key_ir, loc);
        self.assign(Place::local(next), Rvalue::Use(computed), loc);
        let same = if matches!(key_ir, IrType::Int(_) | IrType::Bool | IrType::Char) {
            self.temp(
                IrType::Bool,
                Rvalue::Compare(
                    CmpOp::Eq,
                    Operand::Copy(Place::local(first)),
                    Operand::Copy(Place::local(next)),
                ),
                loc,
            )
        } else {
            let (a, ty) = self.deref_all(Place::local(first), key_ir.clone());
            let (b, _) = self.deref_all(Place::local(next), key_ir.clone());
            let Some(same) =
                self.compare_places(BinaryOperator::Equal, (a, b, ty), Some(key_type), span, loc)?
            else {
                return Err(self.error_at(loc, "a key comparison that diverges"));
            };
            same
        };
        let (equal, differ) = (self.new_block(), self.new_block());
        self.terminate(
            TerminatorKind::Branch {
                condition: same,
                then: equal,
                otherwise: differ,
            },
            loc,
        );
        self.switch_to(differ);
        self.destroy(next, &key_ir, loc);
        self.goto(done, loc);
        self.switch_to(equal);
        self.destroy(next, &key_ir, loc);
        self.increment(index, loc);
        self.goto(scan, loc);
        self.switch_to(done);
        self.destroy(first, &key_ir, loc);
        let count = self.temp(
            USIZE,
            Rvalue::Binary(
                BinOp::Sub,
                Operand::Copy(Place::local(index)),
                Operand::Copy(Place::local(low)),
            ),
            loc,
        );
        let mut start = Place::local(view);
        start.projections.push(Projection::Deref);
        start.projections.push(Projection::Index(low));
        let element = self.locals[view as usize].ty.clone();
        let value = self.local(element, None);
        self.assign(
            Place::local(value),
            Rvalue::MakeSlice {
                kind: SliceKind::Shared,
                start,
                length: count,
            },
            loc,
        );
        Ok(value)
    }

    /// `index < length`, for two `usize` locals.
    fn below(&mut self, index: u32, length: u32, loc: Loc) -> Operand {
        self.temp(
            IrType::Bool,
            Rvalue::Compare(
                CmpOp::Lt,
                Operand::Copy(Place::local(index)),
                Operand::Copy(Place::local(length)),
            ),
            loc,
        )
    }

    /// The key function's result for a reference to the slice element at
    /// `index`.
    fn key_at(&mut self, key: &Callable, view: u32, index: u32, ty: &IrType, loc: Loc) -> Operand {
        let IrType::Ptr { target, .. } = self.locals[view as usize].ty.clone() else {
            unreachable!("runs of a slice view");
        };
        let IrType::Slice(element) = *target else {
            unreachable!("runs of a slice view");
        };
        let mut at = Place::local(view);
        at.projections.push(Projection::Deref);
        at.projections.push(Projection::Index(index));
        let argument = self.temp(
            IrType::ptr(false, *element),
            Rvalue::Ref {
                mutable: false,
                place: at,
            },
            loc,
        );
        self.call_value(key, vec![argument], ty.clone(), loc)
    }

    /// Ends the chain at `end` when `at` has reached `length`, destroying
    /// the element in hand.
    fn until(&mut self, at: u32, length: Operand, value: u32, ty: &IrType, end: u32, loc: Loc) {
        let more = self.temp(
            IrType::Bool,
            Rvalue::Compare(CmpOp::Lt, Operand::Copy(Place::local(at)), length),
            loc,
        );
        let go = self.new_block();
        let stop = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition: more,
                then: go,
                otherwise: stop,
            },
            loc,
        );
        self.switch_to(stop);
        self.destroy(value, ty, loc);
        self.goto(end, loc);
        self.switch_to(go);
    }

    /// The source's element at `index`.
    fn source_item(
        &mut self,
        source: &Source,
        index: u32,
        length: u32,
        ty: &IrType,
        loc: Loc,
    ) -> Rvalue {
        match source {
            Source::Dynamic { .. } => unreachable!("a sequence made elsewhere isn't indexed"),
            Source::Groups { .. } => unreachable!("runs are found as they are pulled"),
            Source::Unfold { .. } => unreachable!("an unfolded sequence isn't indexed"),
            Source::Count { .. } => Rvalue::Use(Operand::Copy(Place::local(index))),
            Source::Refs { view, mutable } => {
                let mut at = Place::local(*view);
                at.projections.push(Projection::Deref);
                at.projections.push(Projection::Index(index));
                Rvalue::Ref {
                    mutable: *mutable,
                    place: at,
                }
            }
            Source::Owned { vec } => {
                let mut at = field(*vec, 0);
                at.projections.push(Projection::Index(index));
                Rvalue::Use(Operand::Move(at))
            }
            Source::Drained { vec, .. } => {
                let mut at = deref_field(*vec, 0);
                at.projections.push(Projection::Index(index));
                Rvalue::Use(Operand::Move(at))
            }
            Source::Text { text, decode: None } => {
                let mut at = Place::local(*text);
                at.projections.push(Projection::Deref);
                at.projections.push(Projection::Index(index));
                Rvalue::Use(Operand::Copy(at))
            }
            Source::Text {
                text,
                decode: Some(decode),
            } => {
                // `utf8CharNext` decodes the character at the byte `index`
                // of the text's bytes and moves the index past it.
                let zero = self.local(USIZE, None);
                self.assign(
                    Place::local(zero),
                    Rvalue::Use(Operand::Const(Constant::Int(0, IntKind::Usize))),
                    loc,
                );
                let mut start = Place::local(*text);
                start.projections.push(Projection::Deref);
                start.projections.push(Projection::Index(zero));
                let count = self.temp(
                    USIZE,
                    Rvalue::Length(Operand::Copy(Place::local(*text))),
                    loc,
                );
                let bytes_type =
                    IrType::ptr(false, IrType::Slice(Box::new(IrType::Int(IntKind::U8))));
                let bytes = self.temp(
                    bytes_type,
                    Rvalue::MakeSlice {
                        kind: SliceKind::Shared,
                        start,
                        length: count,
                    },
                    loc,
                );
                let at = self.temp(
                    IrType::ptr(true, USIZE),
                    Rvalue::Ref {
                        mutable: true,
                        place: Place::local(index),
                    },
                    loc,
                );
                let code = self.local(IrType::Int(IntKind::U32), None);
                let next = self.new_block();
                self.terminate(
                    TerminatorKind::Call {
                        callee: Callee::Direct(decode.clone()),
                        args: vec![bytes, at],
                        destination: Some(Place::local(code)),
                        next: Some(next),
                    },
                    loc,
                );
                self.switch_to(next);
                Rvalue::Cast(
                    ir::CastKind::IntToInt,
                    Operand::Copy(Place::local(code)),
                    ty.clone(),
                )
            }
            Source::Parts { text, separator } => {
                // The runtime gives the part's length from the byte `index`
                // and moves the index past the part and its separator.
                let low = self.local(USIZE, None);
                self.assign(
                    Place::local(low),
                    Rvalue::Use(Operand::Copy(Place::local(index))),
                    loc,
                );
                let at = self.temp(
                    IrType::ptr(true, USIZE),
                    Rvalue::Ref {
                        mutable: true,
                        place: Place::local(index),
                    },
                    loc,
                );
                let text_type = IrType::ptr(false, IrType::Str);
                let mut args = vec![(Operand::Copy(Place::local(*text)), text_type.clone())];
                let symbol = match separator {
                    Some(separator) => {
                        args.push((Operand::Copy(Place::local(*separator)), text_type));
                        "struck_text_part"
                    }
                    None => "struck_text_line",
                };
                args.push((at, IrType::ptr(true, USIZE)));
                let length = self.runtime_call(symbol, args, USIZE, loc);
                let mut start = Place::local(*text);
                start.projections.push(Projection::Deref);
                start.projections.push(Projection::Index(low));
                Rvalue::MakeSlice {
                    kind: SliceKind::Text,
                    start,
                    length,
                }
            }
            Source::Chunks {
                view,
                size,
                mutable,
                windows: true,
            } => {
                let mut start = Place::local(*view);
                start.projections.push(Projection::Deref);
                start.projections.push(Projection::Index(index));
                Rvalue::MakeSlice {
                    kind: if *mutable {
                        SliceKind::Mutable
                    } else {
                        SliceKind::Shared
                    },
                    start,
                    length: Operand::Copy(Place::local(*size)),
                }
            }
            Source::Chunks {
                view,
                size,
                mutable,
                windows: false,
            } => {
                let rest = self.temp(
                    USIZE,
                    Rvalue::Binary(
                        BinOp::Sub,
                        Operand::Copy(Place::local(length)),
                        Operand::Copy(Place::local(index)),
                    ),
                    loc,
                );
                let short = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(CmpOp::Lt, rest.clone(), Operand::Copy(Place::local(*size))),
                    loc,
                );
                let taken = self.local(USIZE, None);
                let (one, other, join) = (self.new_block(), self.new_block(), self.new_block());
                self.terminate(
                    TerminatorKind::Branch {
                        condition: short,
                        then: one,
                        otherwise: other,
                    },
                    loc,
                );
                self.switch_to(one);
                self.assign(Place::local(taken), Rvalue::Use(rest), loc);
                self.goto(join, loc);
                self.switch_to(other);
                self.assign(
                    Place::local(taken),
                    Rvalue::Use(Operand::Copy(Place::local(*size))),
                    loc,
                );
                self.goto(join, loc);
                self.switch_to(join);
                let mut start = Place::local(*view);
                start.projections.push(Projection::Deref);
                start.projections.push(Projection::Index(index));
                // The index steps over the chunk, less the one the caller
                // adds.
                let skip = self.temp(
                    USIZE,
                    Rvalue::Binary(
                        BinOp::Sub,
                        Operand::Copy(Place::local(taken)),
                        Operand::Const(Constant::Int(1, IntKind::Usize)),
                    ),
                    loc,
                );
                let chunk = self.local(ty.clone(), None);
                self.assign(
                    Place::local(chunk),
                    Rvalue::MakeSlice {
                        kind: if *mutable {
                            SliceKind::Mutable
                        } else {
                            SliceKind::Shared
                        },
                        start,
                        length: Operand::Copy(Place::local(taken)),
                    },
                    loc,
                );
                self.assign(
                    Place::local(index),
                    Rvalue::Binary(BinOp::Add, Operand::Copy(Place::local(index)), skip),
                    loc,
                );
                Rvalue::Use(Operand::Copy(Place::local(chunk)))
            }
            Source::Rows { table, view } => {
                let mut place = Place::local(*table);
                place.projections.push(Projection::Deref);
                self.table_view(&place, *view, index, loc)
            }
        }
    }

    /// After the loop: the elements the chain still owns, in index order,
    /// then its steps' functions; a consumed `Vec`'s buffer is freed.
    /// A sequence binding's chain that nothing consumed: every element it
    /// owns is destroyed, in index order.
    pub(super) fn close_unconsumed(&mut self, mut plan: Plan, loc: Loc) {
        self.open(&mut plan, loc);
        self.close(plan, loc);
    }

    pub(super) fn close(&mut self, plan: Plan, loc: Loc) {
        let (index, length) = plan.cursor.expect("an opened plan");
        match plan.source {
            Source::Owned { vec } => {
                let mut at = field(vec, 0);
                at.projections.push(Projection::Index(index));
                self.destroy_rest(
                    at,
                    &plan.element,
                    index,
                    Operand::Copy(Place::local(length)),
                    loc,
                );
                self.assign(
                    field(vec, 1),
                    Rvalue::Use(Operand::Const(Constant::Int(0, IntKind::Usize))),
                    loc,
                );
                self.drop_local(vec, loc);
            }
            Source::Drained { vec, .. } => {
                let mut at = deref_field(vec, 0);
                at.projections.push(Projection::Index(index));
                self.destroy_rest(
                    at,
                    &plan.element,
                    index,
                    Operand::Copy(Place::local(length)),
                    loc,
                );
            }
            Source::Dynamic { seq } => self.drop_local(seq, loc),
            Source::Unfold { state, .. } => self.drop_local(state, loc),
            _ => {}
        }
        let mut functions = Vec::new();
        match &plan.source {
            Source::Groups { key, .. } => functions.push(key.function.local),
            Source::Unfold { step, .. } => functions.push(step.local),
            _ => {}
        }
        for (step, _) in plan.steps {
            match step {
                Step::ZipOwned { vec, at } => {
                    let element = self.vec_element(vec);
                    let mut slot = field(vec, 0);
                    slot.projections.push(Projection::Index(at));
                    self.destroy_rest(slot, &element, at, Operand::Copy(field(vec, 1)), loc);
                    self.assign(
                        field(vec, 1),
                        Rvalue::Use(Operand::Const(Constant::Int(0, IntKind::Usize))),
                        loc,
                    );
                    self.drop_local(vec, loc);
                }
                Step::ZipChain(other) => self.close(*other, loc),
                Step::Map(f, _) | Step::Filter(f, _) | Step::TakeWhile(f) => {
                    functions.push(f.local)
                }
                _ => {}
            }
        }
        for local in functions {
            self.drop_local(local, loc);
        }
    }

    /// Destroys the elements at `at` (an index projection by `index`) from
    /// `index` up to `length`, in index order.
    fn destroy_rest(&mut self, at: Place, element: &IrType, index: u32, length: Operand, loc: Loc) {
        if !self.cx.module.needs_drop(element) {
            return;
        }
        let head = self.new_block();
        let inside = self.new_block();
        let done = self.new_block();
        self.goto(head, loc);
        self.switch_to(head);
        let more = self.temp(
            IrType::Bool,
            Rvalue::Compare(CmpOp::Lt, Operand::Copy(Place::local(index)), length),
            loc,
        );
        self.terminate(
            TerminatorKind::Branch {
                condition: more,
                then: inside,
                otherwise: done,
            },
            loc,
        );
        self.switch_to(inside);
        let gone = self.local(element.clone(), None);
        self.assign(Place::local(gone), Rvalue::Use(Operand::Move(at)), loc);
        self.drop_local(gone, loc);
        self.increment(index, loc);
        self.goto(head, loc);
        self.switch_to(done);
    }

    // ----- consumers ----------------------------------------------------

    /// Runs `plan` into the consumer (or collecting step) `stage`.
    fn consume(&mut self, stage: &Link<'a>, mut plan: Plan) -> Lowered<Value> {
        let span = stage.expression.span;
        let loc = self.loc(span);
        // A `Slice` consumer alone gives its function the element (a
        // reference); any other a reference to the element.
        let lend = !(stage.namespace == "Slice" && plan.steps.is_empty());
        let result = self.type_of(stage.expression)?;
        let sink = match stage.operation {
            "fold" => {
                let Some(init) = stage.arguments.first() else {
                    return Err(self.error(span, "`fold` without its first value"));
                };
                let Some(init) = self.expression(init)? else {
                    return Ok(None);
                };
                let acc = self.local(result.clone(), None);
                self.assign(Place::local(acc), Rvalue::Use(init), loc);
                let Some(f) = self.callable(stage.arguments.get(1).copied(), span)? else {
                    return Ok(None);
                };
                Sink::Fold { acc, f }
            }
            "tryFold" | "tryForEach" => {
                let folds = stage.operation == "tryFold";
                let (IrType::Named(union), Some(ok)) = (&result, self.cx.variant(&result, "Ok"))
                else {
                    return Err(self.error(span, "a `tryFold` that isn't a `Result`"));
                };
                let union = *union;
                let Some(value) = self.cx.field(&result, Some(ok), "value") else {
                    return Err(self.error(span, "a `Result` without its `value`"));
                };
                let first = if folds {
                    let Some(init) = stage.arguments.first() else {
                        return Err(self.error(span, "`tryFold` without its first value"));
                    };
                    let Some(init) = self.expression(init)? else {
                        return Ok(None);
                    };
                    init
                } else {
                    Operand::Const(Constant::Unit)
                };
                let out = self.local(result.clone(), None);
                self.assign(
                    Place::local(out),
                    Rvalue::Aggregate(ir::AggregateKind::Variant(union, ok), vec![first]),
                    loc,
                );
                let Some(f) =
                    self.callable(stage.arguments.get(usize::from(folds)).copied(), span)?
                else {
                    return Ok(None);
                };
                Sink::Try {
                    folds,
                    f,
                    out,
                    ok,
                    value,
                }
            }
            "forEach" => {
                let Some(f) = self.callable(stage.arguments.first().copied(), span)? else {
                    return Ok(None);
                };
                Sink::ForEach { f }
            }
            "sum" => Sink::Sum {
                total: self.sum_state(&result, loc),
            },
            "count" => Sink::Count {
                count: self.usize_local(Operand::Const(Constant::Int(0, IntKind::Usize)), span),
            },
            "any" | "all" => {
                let Some(test) = self.callable(stage.arguments.first().copied(), span)? else {
                    return Ok(None);
                };
                let any = stage.operation == "any";
                let result = self.local(IrType::Bool, None);
                self.assign(
                    Place::local(result),
                    Rvalue::Use(Operand::Const(Constant::Bool(!any))),
                    loc,
                );
                Sink::Test {
                    test,
                    any,
                    lend,
                    result,
                }
            }
            "find" => {
                let Some(test) = self.callable(stage.arguments.first().copied(), span)? else {
                    return Ok(None);
                };
                let (Some(some), Some(none)) = (
                    self.cx.variant(&result, "Some"),
                    self.cx.variant(&result, "None"),
                ) else {
                    return Err(self.error(span, "`find` that isn't an `Option`"));
                };
                let IrType::Named(option) = result else {
                    return Err(self.error(span, "`find` that isn't an `Option`"));
                };
                let found = self.local(result.clone(), None);
                self.assign(
                    Place::local(found),
                    Rvalue::Aggregate(ir::AggregateKind::Variant(option, none), Vec::new()),
                    loc,
                );
                Sink::Find {
                    test,
                    lend,
                    found,
                    some: (option, some),
                }
            }
            // `collect`, or a step alone: a new `Vec` in `Global`.
            _ => {
                let Some(Type::Named(vec_key, arguments)) =
                    self.checked_type(self.key(stage.expression.id))
                else {
                    return Err(self.error(span, "a collection with no checked type"));
                };
                let Some(element) = arguments.first().cloned() else {
                    return Err(self.error(span, "a collection without its element type"));
                };
                if !matches!(self.cx.field_at(&result, None, 0), Some(IrType::Buffer(_))) {
                    return Err(self.unsupported(span, "a transformation into a `Vec` in an arena"));
                }
                let new = self
                    .cx
                    .method_symbol(&vec_key, "new", std::slice::from_ref(&element))
                    .map_err(|error| self.at(span, error))?;
                let push = self
                    .cx
                    .method_symbol(&vec_key, "push", &arguments)
                    .map_err(|error| self.at(span, error))?;
                let out = self.local(result.clone(), None);
                let next = self.new_block();
                self.terminate(
                    TerminatorKind::Call {
                        callee: Callee::Direct(new),
                        args: Vec::new(),
                        destination: Some(Place::local(out)),
                        next: Some(next),
                    },
                    loc,
                );
                self.switch_to(next);
                Sink::Collect { out, push }
            }
        };
        self.open(&mut plan, loc);
        let head = self.new_block();
        let exit = self.new_block();
        self.goto(head, loc);
        self.switch_to(head);
        let (value, ty) = self.next_of(&mut plan, exit, loc)?;
        self.sink(&sink, value, &ty, exit, loc);
        self.goto(head, loc);
        self.switch_to(exit);
        self.close(plan, loc);
        let value = match sink {
            Sink::Fold { acc, f } => {
                self.drop_local(f.local, loc);
                acc
            }
            Sink::Try { f, out, .. } => {
                self.drop_local(f.local, loc);
                out
            }
            Sink::ForEach { f } => {
                self.drop_local(f.local, loc);
                let unit = self.local(IrType::Unit, None);
                self.assign(
                    Place::local(unit),
                    Rvalue::Use(Operand::Const(Constant::Unit)),
                    loc,
                );
                unit
            }
            Sink::Sum { total } => self.sum_total(total, &result, loc),
            Sink::Count { count } => count,
            Sink::Test { test, result, .. } => {
                self.drop_local(test.local, loc);
                result
            }
            Sink::Find { test, found, .. } => {
                self.drop_local(test.local, loc);
                found
            }
            Sink::Collect { out, .. } => out,
        };
        Ok(Some(self.hold(value)))
    }

    /// One element into the consumer: it goes on to the next element, or
    /// jumps to `exit` when the consumer stops.
    fn sink(&mut self, sink: &Sink, value: u32, ty: &IrType, exit: u32, loc: Loc) {
        match sink {
            Sink::Fold { acc, f } => {
                let last = self.take(*acc, &self.locals[*acc as usize].ty.clone());
                let item = self.take(value, ty);
                let result = self.locals[*acc as usize].ty.clone();
                let next = self.call_value(f, vec![last, item], result, loc);
                self.assign(Place::local(*acc), Rvalue::Use(next), loc);
            }
            Sink::Try {
                folds,
                f,
                out,
                ok,
                value: (index, acc_ty),
            } => {
                let result = self.locals[*out as usize].ty.clone();
                let mut arguments = Vec::new();
                if *folds {
                    let mut acc = Place::local(*out);
                    acc.projections.push(Projection::Variant(*ok));
                    acc.projections.push(Projection::Field(*index));
                    arguments.push(self.read(acc, acc_ty.clone(), loc));
                }
                arguments.push(self.take(value, ty));
                let next = self.call_value(f, arguments, result, loc);
                self.assign(Place::local(*out), Rvalue::Use(next), loc);
                let stop = self.new_block();
                self.check_variant(Place::local(*out), *ok, stop, loc);
                let go = self.new_block();
                self.goto(go, loc);
                self.switch_to(stop);
                self.goto(exit, loc);
                self.switch_to(go);
            }
            Sink::ForEach { f } => {
                let item = self.take(value, ty);
                let done = self.call_value(f, vec![item], IrType::Unit, loc);
                let gone = self.temp(IrType::Unit, Rvalue::Use(done), loc);
                let _ = gone;
            }
            Sink::Sum { total } => {
                let item = self.number(value, ty, loc);
                self.sum_add(total, item, loc);
            }
            Sink::Count { count } => {
                self.destroy(value, ty, loc);
                self.increment(*count, loc);
            }
            Sink::Test {
                test,
                any,
                lend,
                result,
            } => {
                let holds = self.predicate(test, value, ty, *lend, loc);
                self.destroy(value, ty, loc);
                let hit = if *any {
                    holds
                } else {
                    self.temp(IrType::Bool, Rvalue::Unary(ir::UnOp::Not, holds), loc)
                };
                let stop = self.new_block();
                let go = self.new_block();
                self.terminate(
                    TerminatorKind::Branch {
                        condition: hit,
                        then: stop,
                        otherwise: go,
                    },
                    loc,
                );
                self.switch_to(stop);
                self.assign(
                    Place::local(*result),
                    Rvalue::Use(Operand::Const(Constant::Bool(*any))),
                    loc,
                );
                self.goto(exit, loc);
                self.switch_to(go);
            }
            Sink::Find {
                test,
                lend,
                found,
                some: (option, some),
            } => {
                let holds = self.predicate(test, value, ty, *lend, loc);
                let stop = self.new_block();
                let go = self.new_block();
                self.terminate(
                    TerminatorKind::Branch {
                        condition: holds,
                        then: stop,
                        otherwise: go,
                    },
                    loc,
                );
                self.switch_to(stop);
                let item = self.take(value, ty);
                self.assign(
                    Place::local(*found),
                    Rvalue::Aggregate(ir::AggregateKind::Variant(*option, *some), vec![item]),
                    loc,
                );
                self.goto(exit, loc);
                self.switch_to(go);
                self.destroy(value, ty, loc);
            }
            Sink::Collect { out, push } => {
                let target = self.temp(
                    IrType::ptr(true, self.locals[*out as usize].ty.clone()),
                    Rvalue::Ref {
                        mutable: true,
                        place: Place::local(*out),
                    },
                    loc,
                );
                let item = self.take(value, ty);
                self.call_symbol(push.clone(), vec![target, item], IrType::Unit, loc);
            }
        }
    }

    /// Switches the allocation budget's counting off or back on
    /// (`struck_uncounted`), around memory the interpreter doesn't count.
    pub(super) fn counting(&mut self, on: bool, loc: Loc) {
        self.runtime_call(
            "struck_uncounted",
            vec![(
                Operand::Const(Constant::Int(i128::from(!on), IntKind::I32)),
                IrType::Int(IntKind::I32),
            )],
            IrType::Unit,
            loc,
        );
    }

    // ----- sums ---------------------------------------------------------

    fn sum_state(&mut self, ty: &IrType, loc: Loc) -> SumState {
        match ty {
            IrType::Float(_) => {
                let zero = float_zero(ty);
                let stack = self.local(IrType::Array(Box::new(ty.clone()), 65), None);
                self.assign(
                    Place::local(stack),
                    Rvalue::Aggregate(ir::AggregateKind::Array(ty.clone()), vec![zero; 65]),
                    loc,
                );
                let depth = self.local(USIZE, None);
                self.assign(
                    Place::local(depth),
                    Rvalue::Use(Operand::Const(Constant::Int(0, IntKind::Usize))),
                    loc,
                );
                let count = self.local(USIZE, None);
                self.assign(
                    Place::local(count),
                    Rvalue::Use(Operand::Const(Constant::Int(0, IntKind::Usize))),
                    loc,
                );
                SumState::Float {
                    stack,
                    depth,
                    count,
                    ty: ty.clone(),
                }
            }
            _ => {
                let IrType::Int(kind) = ty else {
                    unreachable!("a sum of numbers")
                };
                let total = self.local(ty.clone(), None);
                self.assign(
                    Place::local(total),
                    Rvalue::Use(Operand::Const(Constant::Int(0, *kind))),
                    loc,
                );
                SumState::Int(total)
            }
        }
    }

    /// Adds `item` to the running sum. A float goes on the stack; then the
    /// top two partial sums merge once for each trailing zero of the new
    /// count, so each holds a power of two of the elements.
    fn sum_add(&mut self, total: &SumState, item: Operand, loc: Loc) {
        match total {
            SumState::Int(total) => {
                let ty = self.locals[*total as usize].ty.clone();
                let sum = self.checked(
                    BinOp::Add,
                    ty,
                    Operand::Copy(Place::local(*total)),
                    item,
                    loc,
                );
                self.assign(Place::local(*total), Rvalue::Use(sum), loc);
            }
            SumState::Float {
                stack,
                depth,
                count,
                ty,
            } => {
                let (stack, depth, count) = (*stack, *depth, *count);
                let mut top = Place::local(stack);
                top.projections.push(Projection::Index(depth));
                self.assign(top, Rvalue::Use(item), loc);
                self.increment(depth, loc);
                self.increment(count, loc);
                let bits = self.copy_of(count, loc);
                let head = self.new_block();
                let merge = self.new_block();
                let done = self.new_block();
                self.goto(head, loc);
                self.switch_to(head);
                let low = self.temp(
                    USIZE,
                    Rvalue::Binary(
                        BinOp::And,
                        Operand::Copy(Place::local(bits)),
                        Operand::Const(Constant::Int(1, IntKind::Usize)),
                    ),
                    loc,
                );
                let even = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(
                        CmpOp::Eq,
                        low,
                        Operand::Const(Constant::Int(0, IntKind::Usize)),
                    ),
                    loc,
                );
                self.terminate(
                    TerminatorKind::Branch {
                        condition: even,
                        then: merge,
                        otherwise: done,
                    },
                    loc,
                );
                self.switch_to(merge);
                self.merge_top(stack, depth, ty, loc);
                self.assign(
                    Place::local(bits),
                    Rvalue::Binary(
                        BinOp::Shr,
                        Operand::Copy(Place::local(bits)),
                        Operand::Const(Constant::Int(1, IntKind::Usize)),
                    ),
                    loc,
                );
                self.goto(head, loc);
                self.switch_to(done);
            }
        }
    }

    /// `stack[depth - 2] = stack[depth - 2] + stack[depth - 1]`, one fewer.
    fn merge_top(&mut self, stack: u32, depth: u32, ty: &IrType, loc: Loc) {
        self.assign(
            Place::local(depth),
            Rvalue::Binary(
                BinOp::Sub,
                Operand::Copy(Place::local(depth)),
                Operand::Const(Constant::Int(1, IntKind::Usize)),
            ),
            loc,
        );
        let below = self.local(USIZE, None);
        self.assign(
            Place::local(below),
            Rvalue::Binary(
                BinOp::Sub,
                Operand::Copy(Place::local(depth)),
                Operand::Const(Constant::Int(1, IntKind::Usize)),
            ),
            loc,
        );
        let mut upper = Place::local(stack);
        upper.projections.push(Projection::Index(depth));
        let mut lower = Place::local(stack);
        lower.projections.push(Projection::Index(below));
        let sum = self.temp(
            ty.clone(),
            Rvalue::Binary(
                BinOp::Add,
                Operand::Copy(lower.clone()),
                Operand::Copy(upper),
            ),
            loc,
        );
        self.assign(lower, Rvalue::Use(sum), loc);
    }

    /// The sum: an integer's total, or the float stack combined from the
    /// top down, each partial sum added to the one below it.
    fn sum_total(&mut self, total: SumState, ty: &IrType, loc: Loc) -> u32 {
        match total {
            SumState::Int(total) => total,
            SumState::Float { stack, depth, .. } => {
                let head = self.new_block();
                let merge = self.new_block();
                let done = self.new_block();
                self.goto(head, loc);
                self.switch_to(head);
                let more = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(
                        CmpOp::Gt,
                        Operand::Copy(Place::local(depth)),
                        Operand::Const(Constant::Int(1, IntKind::Usize)),
                    ),
                    loc,
                );
                self.terminate(
                    TerminatorKind::Branch {
                        condition: more,
                        then: merge,
                        otherwise: done,
                    },
                    loc,
                );
                self.switch_to(merge);
                self.merge_top(stack, depth, ty, loc);
                self.goto(head, loc);
                self.switch_to(done);
                // An empty sum is the stack's zero.
                let result = self.local(ty.clone(), None);
                let mut first = Place::local(stack);
                let zero = self.local(USIZE, None);
                self.assign(
                    Place::local(zero),
                    Rvalue::Use(Operand::Const(Constant::Int(0, IntKind::Usize))),
                    loc,
                );
                first.projections.push(Projection::Index(zero));
                self.assign(Place::local(result), Rvalue::Use(Operand::Copy(first)), loc);
                result
            }
        }
    }

    /// The number an element is: itself, or what it refers to.
    fn number(&mut self, value: u32, ty: &IrType, loc: Loc) -> Operand {
        let mut place = Place::local(value);
        let mut ty = ty.clone();
        while let IrType::Ptr { target, .. } = ty {
            place.projections.push(Projection::Deref);
            ty = *target;
        }
        self.temp(ty, Rvalue::Use(Operand::Copy(place)), loc)
    }

    // ----- helpers ------------------------------------------------------

    /// The value in `local`, moved unless it is `Copy`.
    pub(super) fn take(&mut self, local: u32, ty: &IrType) -> Operand {
        if self.cx.is_copy(ty) {
            Operand::Copy(Place::local(local))
        } else {
            Operand::Move(Place::local(local))
        }
    }

    /// Destroys the value in `local`.
    pub(super) fn destroy(&mut self, local: u32, ty: &IrType, loc: Loc) {
        if self.cx.module.needs_drop(ty) {
            self.drop_local(local, loc);
        }
    }

    /// A new `usize` local holding the value of `local`.
    fn copy_of(&mut self, local: u32, loc: Loc) -> u32 {
        let copy = self.local(USIZE, None);
        self.assign(
            Place::local(copy),
            Rvalue::Use(Operand::Copy(Place::local(local))),
            loc,
        );
        copy
    }

    pub(super) fn increment(&mut self, local: u32, loc: Loc) {
        self.assign(
            Place::local(local),
            Rvalue::Binary(
                BinOp::Add,
                Operand::Copy(Place::local(local)),
                Operand::Const(Constant::Int(1, IntKind::Usize)),
            ),
            loc,
        );
    }

    /// The element type of the `Vec` in `vec`.
    fn vec_element(&self, vec: u32) -> IrType {
        match self.cx.field_at(&self.locals[vec as usize].ty, None, 0) {
            Some(IrType::Buffer(element) | IrType::ArenaBuffer(element)) => *element,
            _ => IrType::Unit,
        }
    }

    /// Calls the predicate with the element, or a reference to it.
    fn predicate(
        &mut self,
        test: &Callable,
        value: u32,
        ty: &IrType,
        lend: bool,
        loc: Loc,
    ) -> Operand {
        // A view of a sub-slice or of text is the view itself (02
        // §06.01.07 rule 2).
        let unsized_view = matches!(
            ty,
            IrType::Ptr { mutable: false, target }
                if matches!(**target, IrType::Slice(_) | IrType::Str)
        );
        let argument = if lend && !unsized_view {
            self.temp(
                IrType::ptr(false, ty.clone()),
                Rvalue::Ref {
                    mutable: false,
                    place: Place::local(value),
                },
                loc,
            )
        } else {
            Operand::Copy(Place::local(value))
        };
        self.call_value(test, vec![argument], IrType::Bool, loc)
    }

    /// Calls the function value `f` with `args`: a closure's lambda with
    /// its environment, a function pointer, or a `dyn Fn` through its
    /// vtable, through any references or box.
    pub(super) fn call_value(
        &mut self,
        f: &Callable,
        args: Vec<Operand>,
        result: IrType,
        loc: Loc,
    ) -> Operand {
        let mut place = Place::local(f.local);
        let mut ty = f.ty.clone();
        loop {
            match ty {
                Type::Reference { target, .. }
                    if !matches!(*target, Type::DynamicFunction { .. }) =>
                {
                    place.projections.push(Projection::Deref);
                    ty = *target;
                }
                Type::Named(ref key, ref arguments)
                    if crate::typecheck::is_box(key)
                        && !matches!(arguments.first(), Some(Type::DynamicFunction { .. })) =>
                {
                    place.projections.push(Projection::Deref);
                    ty = arguments.first().cloned().unwrap_or(Type::Error);
                }
                _ => break,
            }
        }
        let (callee, mut all) = match &ty {
            Type::Closure { .. } => {
                let info = self.cx.closures.get(&ty).cloned();
                let Some(info) = info else {
                    return Operand::Const(Constant::Unit);
                };
                let env_ty = self.place_type(&place);
                let env = self.temp(
                    IrType::ptr(info.mutable, env_ty),
                    Rvalue::Ref {
                        mutable: info.mutable,
                        place,
                    },
                    loc,
                );
                (Callee::Direct(info.symbol), vec![env])
            }
            // `&dyn Fn`, or a box of one: the fat pointer.
            Type::Reference { .. } => (Callee::Dynamic(0), vec![Operand::Copy(place)]),
            Type::Named(..) => {
                place.projections.push(Projection::Deref);
                let target = self.place_type(&place);
                let pointer = self.temp(
                    IrType::ptr(false, target),
                    Rvalue::Ref {
                        mutable: false,
                        place,
                    },
                    loc,
                );
                (Callee::Dynamic(0), vec![pointer])
            }
            _ => (Callee::Indirect(Operand::Copy(place)), Vec::new()),
        };
        all.extend(args);
        self.call_direct_callee(callee, all, result, loc)
    }

    pub(super) fn call_symbol(
        &mut self,
        symbol: String,
        args: Vec<Operand>,
        result: IrType,
        loc: Loc,
    ) -> Operand {
        self.call_direct_callee(Callee::Direct(symbol), args, result, loc)
    }

    fn call_direct_callee(
        &mut self,
        callee: Callee,
        args: Vec<Operand>,
        result: IrType,
        loc: Loc,
    ) -> Operand {
        let (args, lent) = self.loaded_copy_reads(&callee, args, loc);
        let destination = match result {
            IrType::Unit => None,
            ty => Some(self.local(ty, None)),
        };
        let next = self.new_block();
        self.terminate(
            TerminatorKind::Call {
                callee,
                args,
                destination: destination.map(Place::local),
                next: Some(next),
            },
            loc,
        );
        self.switch_to(next);
        for place in lent {
            self.statement_kind(ir::StatementKind::Drop(place), loc);
        }
        match destination {
            Some(local) => {
                let ty = self.locals[local as usize].ty.clone();
                self.take(local, &ty)
            }
            None => Operand::Const(Constant::Unit),
        }
    }

    pub(super) fn error_at(&self, _loc: Loc, message: &str) -> super::LowerError {
        super::LowerError {
            range: None,
            message: message.to_owned(),
        }
    }
}

/// Field `index` of the local `local`.
fn field(local: u32, index: u32) -> Place {
    let mut place = Place::local(local);
    place.projections.push(Projection::Field(index));
    place
}

/// Field `index` of what the reference in `local` points at.
fn deref_field(local: u32, index: u32) -> Place {
    let mut place = Place::local(local);
    place.projections.push(Projection::Deref);
    place.projections.push(Projection::Field(index));
    place
}

fn float_zero(ty: &IrType) -> Operand {
    match ty {
        IrType::Float(kind) => Operand::Const(Constant::Float(0.0, *kind)),
        _ => Operand::Const(Constant::Float(0.0, FloatKind::F64)),
    }
}

/// The result type of a function value's checked type, through any
/// references or box.
fn callable_result(ty: &Type) -> Option<Type> {
    match ty {
        Type::Reference { target, .. } => callable_result(target),
        Type::Named(key, arguments) if crate::typecheck::is_box(key) => {
            callable_result(arguments.first()?)
        }
        Type::Function(_, result)
        | Type::Closure { result, .. }
        | Type::DynamicFunction { result, .. } => Some((**result).clone()),
        _ => None,
    }
}

/// The parameter types of a function value's checked type.
fn callable_parameters(ty: &Type) -> Option<Vec<Type>> {
    match ty {
        Type::Reference { target, .. } => callable_parameters(target),
        Type::Named(key, arguments) if crate::typecheck::is_box(key) => {
            callable_parameters(arguments.first()?)
        }
        Type::Function(parameters, _)
        | Type::Closure { parameters, .. }
        | Type::DynamicFunction { parameters, .. } => Some(parameters.clone()),
        _ => None,
    }
}
