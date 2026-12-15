//! Fused chains (03 §09.04 "Guaranteed fusion"). A chain
//! the effects pass marked fused runs one element at a time: each
//! element goes through every step before the next one starts, a consumer
//! that can stop early stops pulling, and no intermediate collection is
//! built. Elements the chain never reaches are destroyed afterwards, in
//! index order. A `Slice.*` step is always first (its source is borrowed,
//! and an intermediate can't be), so every later step works on owned
//! values. The source and every step's and the consumer's other arguments
//! are evaluated first, in source order, then the elements run (03 §09.04).

use super::transform::{pair, usize_value};
use super::*;
use crate::typecheck::chains::{self, Stage};

/// One step of an open chain, with its arguments evaluated.
pub(super) enum Pull<'a> {
    Map(Value<'a>),
    /// The predicate, and whether the step is `Slice.filter`, whose
    /// elements are already references.
    Filter(Value<'a>, bool),
    /// `Slice.zip`: references to the other slice's elements.
    ZipBorrowed(Vec<Value<'a>>),
    /// `Vec.zip`: the other `Vec`'s elements, taken as they pair.
    ZipOwned(std::vec::IntoIter<Value<'a>>, Buffer),
    /// `Sequence.zip`: the other sequence, pulled as they pair.
    ZipSequence(Box<Chain<'a>>),
    Enumerate,
    /// `Sequence.takeWhile`: the predicate, and whether an element has
    /// failed it, after which the step passes nothing on (03 §09.04.03).
    TakeWhile(Value<'a>, bool),
}

impl<'a> Pull<'a> {
    /// The function the step holds, if any.
    fn function(self) -> Option<Value<'a>> {
        match self {
            Pull::Map(f) | Pull::Filter(f, _) | Pull::TakeWhile(f, _) => Some(f),
            _ => None,
        }
    }
}

/// A chain whose source and step arguments are evaluated: a fused chain
/// as it runs, or a sequence waiting to be consumed.
pub(crate) struct Chain<'a> {
    /// The source's elements: references for a `Slice.*` first step,
    /// values for a `Vec.*` one; a sequence's views or drained elements.
    pub(super) items: std::vec::IntoIter<Value<'a>>,
    /// Whether the elements are owned, so ones never reached are
    /// destroyed.
    pub(super) owned: bool,
    /// The consumed source's buffer, for a `Vec.*` first step.
    pub(super) buffer: Option<Buffer>,
    /// Each step, with how many elements have reached it.
    pub(super) steps: Vec<(Pull<'a>, usize)>,
    /// `Slice.groupBy`'s runs, found one at a time in place of `items`.
    pub(super) groups: Option<Box<Groups<'a>>>,
    /// `Sequence.unfold`'s step, called once per element in place of
    /// `items`.
    pub(super) unfold: Option<Box<Unfold<'a>>>,
}

/// `Sequence.unfold` as it runs: each element is `step(source, mut
/// state)`, until the first `None` (02 §07.06.04).
pub(super) struct Unfold<'a> {
    /// The source the sequence borrows, given to each call.
    pub(super) source: Value<'a>,
    /// The state the sequence owns, which each call writes in place.
    pub(super) state: Slot<'a>,
    pub(super) step: Value<'a>,
    /// Whether a call gave `None`: the step is not called again.
    pub(super) done: bool,
}

/// `Slice.groupBy` as it runs: each run is the neighbours from `at` on
/// whose key equals the first one's (02 §07.06.04).
pub(super) struct Groups<'a> {
    /// The slice's elements, from `at` up to `end`.
    pub(super) container: Place<'a>,
    pub(super) at: usize,
    pub(super) end: usize,
    pub(super) key: Value<'a>,
}

/// What a step did with an element.
enum Through<'a> {
    Value(Value<'a>),
    /// Filtered out, and destroyed if owned.
    Skip,
    /// A `zip` ran out: the chain ends.
    End,
}

impl<'a> Interpreter<'a> {
    /// Runs the fused chain that ends in the consumer `expression`.
    pub(super) fn fused_chain(&mut self, expression: &'a Expression) -> Eval<'a, Value<'a>> {
        let Some(consumer) = chains::stage(expression).filter(Stage::is_consumer) else {
            return fault("a fused chain without its consumer");
        };
        let range = self.range(consumer.call.span);
        let chain = self.open_chain(consumer.source)?;
        let mut arguments = Vec::new();
        for argument in &consumer.arguments {
            match self.expression(argument) {
                Ok(value) => arguments.push(value),
                Err(flow) => {
                    let rest = self.close_chain(chain);
                    arguments.extend(rest);
                    return self.abandon(arguments, flow);
                }
            }
        }
        self.consume(
            chain,
            consumer.operation,
            arguments,
            consumer.expression,
            range,
        )
    }

    /// Runs the consumer `operation` on `chain`, with its other arguments.
    pub(super) fn consume(
        &mut self,
        mut chain: Chain<'a>,
        operation: &str,
        arguments: Vec<Value<'a>>,
        expression: &'a Expression,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let mut arguments = arguments.into_iter();
        let mut next = || {
            arguments
                .next()
                .map_or_else(|| fault("a consumer is missing an argument"), Ok)
        };
        match operation {
            "fold" => {
                let mut acc = Some(next()?);
                let f = next()?;
                self.pull(&mut chain, &range, &mut |this, value, range| {
                    let last = acc.take().expect("an accumulator");
                    acc = Some(this.call_callee(
                        f.clone(),
                        vec![last, value],
                        range.clone(),
                        false,
                    )?);
                    Ok(true)
                })?;
                self.release(f)?;
                Ok(acc.expect("an accumulator"))
            }
            // The first `Err` stops the chain and is the result (02
            // §07.06.07).
            "tryFold" | "tryForEach" => {
                let folds = operation == "tryFold";
                let mut acc = if folds { Some(next()?) } else { None };
                let f = next()?;
                let mut failed = None;
                self.pull(&mut chain, &range, &mut |this, value, range| {
                    let arguments = match acc.take() {
                        Some(last) => vec![last, value],
                        None => vec![value],
                    };
                    match this.call_callee(f.clone(), arguments, range.clone(), false)? {
                        Value::Variant {
                            variant,
                            mut fields,
                            ..
                        } if variant == "Ok" => {
                            let kept = fields.pop().map(|(_, value)| value);
                            if folds {
                                acc = kept;
                            }
                            Ok(true)
                        }
                        other => {
                            failed = Some(other);
                            Ok(false)
                        }
                    }
                })?;
                self.release(f)?;
                if let Some(error) = failed {
                    return Ok(error);
                }
                let value = if folds {
                    acc.map_or_else(|| fault("a `tryFold` without its accumulator"), Ok)?
                } else {
                    Value::Unit
                };
                Ok(Value::Variant {
                    ty: self.type_named("Result")?,
                    variant: "Ok".to_owned(),
                    fields: vec![("value".to_owned(), value)],
                })
            }
            "forEach" => {
                let f = next()?;
                self.pull(&mut chain, &range, &mut |this, value, range| {
                    this.call_callee(f.clone(), vec![value], range.clone(), false)?;
                    Ok(true)
                })?;
                self.release(f)?;
                Ok(Value::Unit)
            }
            "sum" => {
                let mut values = Vec::new();
                self.pull(&mut chain, &range, &mut |_, value, _| {
                    values.push(value);
                    Ok(true)
                })?;
                self.sum(expression, values, range)
            }
            "count" => {
                let mut count = 0;
                self.pull(&mut chain, &range, &mut |this, value, _| {
                    count += 1;
                    this.release(value)?;
                    Ok(true)
                })?;
                Ok(Value::Int(
                    count as i128,
                    IntType::of(&Type::Usize).expect("usize"),
                ))
            }
            "any" | "all" => {
                let test = next()?;
                let wanted = operation == "any";
                let mut result = !wanted;
                self.pull(&mut chain, &range, &mut |this, value, range| {
                    let (holds, value) = this.lend_to(&test, value, range)?;
                    this.release(value)?;
                    if holds == wanted {
                        result = wanted;
                        return Ok(false);
                    }
                    Ok(true)
                })?;
                self.release(test)?;
                Ok(Value::Bool(result))
            }
            "find" => {
                let test = next()?;
                let mut found = None;
                self.pull(&mut chain, &range, &mut |this, value, range| {
                    let (holds, value) = this.lend_to(&test, value, range)?;
                    if holds {
                        found = Some(value);
                        return Ok(false);
                    }
                    this.release(value)?;
                    Ok(true)
                })?;
                self.release(test)?;
                match found {
                    Some(value) => self.some(value),
                    None => self.unit_variant("Option", "None"),
                }
            }
            "collect" => {
                // The one allocation: the consumed source's buffer, else
                // a new `Vec` in `Global`.
                let reused = chain.buffer.take();
                let mut items = Vec::new();
                let pulled = self.pull(&mut chain, &range, &mut |_, value, _| {
                    items.push(value);
                    Ok(true)
                });
                match (pulled, reused) {
                    (Err(flow), reused) => {
                        if let Some(buffer) = reused {
                            self.free(&buffer);
                        }
                        self.abandon(items, flow)
                    }
                    (Ok(()), Some(buffer)) => Ok(super::collections::vec_value(items, buffer)),
                    (Ok(()), None) => self.new_vec(items, &range),
                }
            }
            other => fault(format!("a fused chain ending in `{other}`")),
        }
    }

    /// Runs the body of `for` over the fused chain `iterable` with each
    /// element; `pass` gives back the body's flow.
    pub(super) fn fused_for(
        &mut self,
        iterable: &'a Expression,
        pass: &dyn Fn(&mut Self, Value<'a>) -> Eval<'a, ()>,
    ) -> Eval<'a, ()> {
        let range = self.range(iterable.span);
        let mut chain = self.open_chain(iterable)?;
        self.pull(&mut chain, &range, &mut |this, value, _| {
            pass(this, value)?;
            Ok(true)
        })
    }

    /// Evaluates the source of the chain ending in `last` and each step's
    /// arguments, in source order.
    fn open_chain(&mut self, last: &'a Expression) -> Eval<'a, Chain<'a>> {
        let mut stages = chains::steps_of(last);
        stages.reverse();
        let Some(first) = stages.first() else {
            return fault("a fused chain without steps");
        };
        let source = self.expression(first.source)?;
        let mut chain = if first.namespace == "Slice" {
            Chain {
                items: self.element_references(&source)?.into_iter(),
                owned: false,
                buffer: None,
                steps: Vec::new(),
                groups: None,
                unfold: None,
            }
        } else {
            match super::collections::into_elements(source) {
                Ok((items, buffer)) => Chain {
                    items: items.into_iter(),
                    owned: true,
                    buffer: Some(buffer),
                    steps: Vec::new(),
                    groups: None,
                    unfold: None,
                },
                Err(other) => return fault(format!("a chain over `{other}`")),
            }
        };
        for stage in &stages {
            let argument = match stage.arguments.first() {
                Some(argument) => match self.expression(argument) {
                    Ok(value) => Some(value),
                    Err(flow) => {
                        let rest = self.close_chain(chain);
                        return self.abandon(rest, flow);
                    }
                },
                None => None,
            };
            let pull = match (stage.operation, argument) {
                ("map", Some(f)) => Pull::Map(f),
                ("filter", Some(test)) => Pull::Filter(test, stage.namespace == "Slice"),
                ("zip" | "zipMut", Some(other)) if stage.namespace == "Slice" => {
                    Pull::ZipBorrowed(self.element_references(&other)?)
                }
                ("zip", Some(other)) => match super::collections::into_elements(other) {
                    Ok((items, buffer)) => Pull::ZipOwned(items.into_iter(), buffer),
                    Err(other) => return fault(format!("a fused `Vec.zip` with `{other}`")),
                },
                ("enumerate", None) => Pull::Enumerate,
                (other, _) => return fault(format!("a fused `{}.{other}`", stage.namespace)),
            };
            chain.steps.push((pull, 0));
        }
        Ok(chain)
    }

    /// Pulls each element through the chain's steps into `consume` until
    /// the source or a `zip` runs out or `consume` says stop. Then the
    /// elements never reached are destroyed in index order, and the
    /// buffers freed.
    pub(super) fn pull(
        &mut self,
        chain: &mut Chain<'a>,
        range: &SourceRange,
        consume: &mut dyn FnMut(&mut Self, Value<'a>, &SourceRange) -> Eval<'a, bool>,
    ) -> Eval<'a, ()> {
        let pulled = self.pull_each(chain, range, consume);
        let rest = self.close_chain(std::mem::replace(
            chain,
            Chain {
                items: Vec::new().into_iter(),
                owned: false,
                buffer: None,
                steps: Vec::new(),
                groups: None,
                unfold: None,
            },
        ));
        match pulled {
            Ok(()) => self.release_in_order(rest),
            Err(flow) if matches!(flow, Flow::Abort(_)) => Err(flow),
            Err(flow) => {
                self.release_in_order(rest)?;
                Err(flow)
            }
        }
    }

    fn pull_each(
        &mut self,
        chain: &mut Chain<'a>,
        range: &SourceRange,
        consume: &mut dyn FnMut(&mut Self, Value<'a>, &SourceRange) -> Eval<'a, bool>,
    ) -> Eval<'a, ()> {
        while let Some(value) = self.next_of(chain, range)? {
            if !consume(self, value, range)? {
                return Ok(());
            }
        }
        Ok(())
    }

    /// The next element out of the chain's last step: `None` once the
    /// source or a `zip` runs out.
    fn next_of(
        &mut self,
        chain: &mut Chain<'a>,
        range: &SourceRange,
    ) -> Eval<'a, Option<Value<'a>>> {
        'elements: loop {
            let next = match (&mut chain.groups, &mut chain.unfold) {
                (Some(groups), _) => self.next_group(groups, range)?,
                (None, Some(unfold)) => self.next_unfolded(unfold, range)?,
                (None, None) => chain.items.next(),
            };
            let Some(mut value) = next else {
                break;
            };
            for (step, reached) in &mut chain.steps {
                let index = *reached;
                *reached += 1;
                value = match self.through(step, index, value, range)? {
                    Through::Value(next) => next,
                    Through::Skip => continue 'elements,
                    Through::End => return Ok(None),
                };
            }
            return Ok(Some(value));
        }
        Ok(None)
    }

    /// The next run of `groups`, as a sub-slice.
    fn next_group(
        &mut self,
        groups: &mut Groups<'a>,
        range: &SourceRange,
    ) -> Eval<'a, Option<Value<'a>>> {
        if groups.at >= groups.end {
            return Ok(None);
        }
        let low = groups.at;
        let first = self.key_at(groups, low, range)?;
        let mut high = low + 1;
        while high < groups.end {
            let key = self.key_at(groups, high, range)?;
            let same = self.comparison(
                BinaryOperator::Equal,
                first.clone(),
                key.clone(),
                range.clone(),
            )?;
            self.release(key)?;
            if !same {
                break;
            }
            high += 1;
        }
        self.release(first)?;
        groups.at = high;
        Ok(Some(Value::Ref(
            groups.container.step(Step::Slice(low, high)),
        )))
    }

    /// The next element of `unfold`: what its step gives, or `None` once
    /// a call gave `None`.
    fn next_unfolded(
        &mut self,
        unfold: &mut Unfold<'a>,
        range: &SourceRange,
    ) -> Eval<'a, Option<Value<'a>>> {
        if unfold.done {
            return Ok(None);
        }
        let state = Value::Ref(Place {
            slot: unfold.state.clone(),
            path: Vec::new(),
        });
        let given = self.call_callee(
            unfold.step.clone(),
            vec![unfold.source.clone(), state],
            range.clone(),
            false,
        )?;
        match given {
            Value::Variant {
                variant,
                mut fields,
                ..
            } if variant == "Some" && fields.len() == 1 => Ok(fields.pop().map(|(_, value)| value)),
            Value::Variant { variant, .. } if variant == "None" => {
                unfold.done = true;
                Ok(None)
            }
            other => fault(format!("`Sequence.unfold`'s step gave `{other}`")),
        }
    }

    /// The key of the element at `index`.
    fn key_at(
        &mut self,
        groups: &Groups<'a>,
        index: usize,
        range: &SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let element = Value::Ref(groups.container.step(Step::Index(index)));
        self.call_callee(groups.key.clone(), vec![element], range.clone(), false)
    }

    /// Takes `value`, the `index`th element to reach `step`, through it.
    fn through(
        &mut self,
        step: &mut Pull<'a>,
        index: usize,
        value: Value<'a>,
        range: &SourceRange,
    ) -> Eval<'a, Through<'a>> {
        Ok(match step {
            Pull::Map(f) => {
                Through::Value(self.call_callee(f.clone(), vec![value], range.clone(), false)?)
            }
            Pull::Filter(test, borrowed) => {
                let (holds, value) = if *borrowed {
                    (self.holds(test, value.clone(), range)?, value)
                } else {
                    self.lend_to(test, value, range)?
                };
                if holds {
                    Through::Value(value)
                } else {
                    self.release(value)?;
                    Through::Skip
                }
            }
            Pull::ZipBorrowed(other) => match other.get(index) {
                Some(paired) => Through::Value(pair(value, paired.clone())),
                None => {
                    self.release(value)?;
                    Through::End
                }
            },
            Pull::ZipOwned(other, _) => match other.next() {
                Some(paired) => Through::Value(pair(value, paired)),
                None => {
                    self.release(value)?;
                    Through::End
                }
            },
            Pull::ZipSequence(other) => match self.next_of(other, range)? {
                Some(paired) => Through::Value(pair(value, paired)),
                None => {
                    self.release(value)?;
                    Through::End
                }
            },
            Pull::Enumerate => Through::Value(pair(usize_value(index), value)),
            Pull::TakeWhile(test, ended) => {
                if *ended {
                    self.release(value)?;
                    return Ok(Through::End);
                }
                let (holds, value) = self.lend_to(test, value, range)?;
                if holds {
                    Through::Value(value)
                } else {
                    *ended = true;
                    self.release(value)?;
                    Through::End
                }
            }
        })
    }

    /// Calls the predicate `test` with a reference to `value` and gives
    /// `value` back: a `Vec.*` predicate gets `&T` (03 §09.04).
    fn lend_to(
        &mut self,
        test: &Value<'a>,
        value: Value<'a>,
        range: &SourceRange,
    ) -> Eval<'a, (bool, Value<'a>)> {
        let held = slot(value);
        let holds = self.holds(
            test,
            Value::Ref(Place {
                slot: held.clone(),
                path: Vec::new(),
            }),
            range,
        );
        let value = std::mem::replace(&mut *held.borrow_mut(), Value::Moved);
        match holds {
            Ok(holds) => Ok((holds, value)),
            Err(flow) => self.abandon(vec![value], flow),
        }
    }

    /// The elements a chain still holds and never passed on, in index
    /// order, then its steps' functions, with its buffers freed.
    pub(super) fn close_chain(&mut self, chain: Chain<'a>) -> Vec<Value<'a>> {
        let mut rest = Vec::new();
        if chain.owned {
            rest.extend(chain.items);
        }
        if let Some(buffer) = chain.buffer {
            self.free(&buffer);
        }
        let mut functions = Vec::new();
        if let Some(groups) = chain.groups {
            functions.push(groups.key);
        }
        // The state, then the step, which the sequence owns.
        if let Some(unfold) = chain.unfold {
            rest.push(unfold.state.replace(Value::Unit));
            functions.push(unfold.step);
        }
        for (step, _) in chain.steps {
            match step {
                Pull::ZipOwned(other, buffer) => {
                    rest.extend(other);
                    self.free(&buffer);
                }
                Pull::ZipSequence(other) => rest.extend(self.close_chain(*other)),
                step => functions.extend(step.function()),
            }
        }
        rest.extend(functions);
        rest
    }
}
