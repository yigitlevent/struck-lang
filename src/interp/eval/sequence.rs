//! Sequences (03 §09.04, 02 §07.06). A sequence is a chain
//! waiting to be consumed: its source's elements (views into the source,
//! or the elements a `drain` moved out) and its steps, each with its
//! function. Nothing runs until a consumer or a `for` loop takes it; then
//! it runs as a fused chain does, one element at a time. A sequence
//! destroyed unconsumed runs no step and destroys the elements it owns in
//! index order.

use super::fused::{Chain, Pull};
use super::*;

/// A sequence's chain, taken once by whatever consumes it.
pub(crate) struct Lazy<'a>(RefCell<Option<Chain<'a>>>);

impl fmt::Debug for Lazy<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Sequence")
    }
}

/// Whether `ty.name` makes a sequence or takes one.
pub(super) fn is_sequence_operation(ty: &str, name: &str) -> bool {
    ty == "Sequence" || crate::project::chain_role(ty, name) == crate::project::Chain::Source
}

fn sequence<'a>(items: Vec<Value<'a>>, owned: bool) -> Value<'a> {
    let chain = Chain {
        items: items.into_iter(),
        owned,
        buffer: None,
        steps: Vec::new(),
        groups: None,
        unfold: None,
    };
    Value::Sequence(Rc::new(Lazy(RefCell::new(Some(chain)))))
}

/// A part of a text, held in a place of its own as `s[a..b]` is.
fn text_part<'a>(part: &str) -> Value<'a> {
    Value::Ref(Place {
        slot: slot(Value::Str(part.into())),
        path: Vec::new(),
    })
}

impl<'a> Interpreter<'a> {
    /// `(a..b)` as a value: the `usize` values from `a` up to `b`
    /// (02 §07.06.04 "Sequences").
    pub(super) fn range_sequence(
        &mut self,
        start: &'a Expression,
        end: &'a Expression,
    ) -> Eval<'a, Value<'a>> {
        let low = super::collections::index_of(&self.expression(start)?)?;
        let high = super::collections::index_of(&self.expression(end)?)?;
        let items = (low..high.max(low))
            .map(super::transform::usize_value)
            .collect();
        Ok(sequence(items, false))
    }

    /// `ty.name` for a name [`is_sequence_operation`] accepts, on argument
    /// values already evaluated.
    pub(super) fn sequence_operation(
        &mut self,
        call: &'a Expression,
        ty: &str,
        name: &str,
        values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let mut values = values.into_iter();
        let Some(first) = values.next() else {
            return fault(format!("`{ty}.{name}` is missing an argument"));
        };
        let mut next = || {
            values.next().map_or_else(
                || fault(format!("`{ty}.{name}` is missing an argument")),
                Ok,
            )
        };
        match (ty, name) {
            ("Slice", "sequence" | "sequenceMut") => {
                Ok(sequence(self.element_references(&first)?, false))
            }
            // Each chunk is a sub-slice of `size` elements, the last one
            // shorter; a size of 0 aborts (02 §07.06).
            ("Slice", "chunks" | "chunksMut") => {
                let (container, start, end) = self.extent(&self.target(&first)?)?;
                let size = match next()? {
                    Value::Int(size, _) => usize::try_from(size).unwrap_or(0),
                    other => return fault(format!("a chunk size `{other}`")),
                };
                if size == 0 {
                    return Err(Flow::Abort(Abort::Panic {
                        message: "a chunk size of 0".to_owned(),
                        range,
                    }));
                }
                let chunks = (start..end)
                    .step_by(size)
                    .map(|low| Value::Ref(container.step(Step::Slice(low, (low + size).min(end)))))
                    .collect();
                Ok(sequence(chunks, false))
            }
            // Each window is a sub-slice of `size` neighbours, one at
            // each index; a size of 0 aborts (02 §07.06.04).
            ("Slice", "windows") => {
                let (container, start, end) = self.extent(&self.target(&first)?)?;
                let size = match next()? {
                    Value::Int(size, _) => usize::try_from(size).unwrap_or(0),
                    other => return fault(format!("a window size `{other}`")),
                };
                if size == 0 {
                    return Err(Flow::Abort(Abort::Panic {
                        message: "a window size of 0".to_owned(),
                        range,
                    }));
                }
                let windows = (start..end)
                    .take_while(|low| low + size <= end)
                    .map(|low| Value::Ref(container.step(Step::Slice(low, low + size))))
                    .collect();
                Ok(sequence(windows, false))
            }
            // Each run of neighbours whose keys are equal is a sub-slice,
            // found as the sequence is pulled (02 §07.06.04).
            ("Slice", "groupBy") => {
                let (container, start, end) = self.extent(&self.target(&first)?)?;
                let key = next()?;
                let chain = Chain {
                    items: Vec::new().into_iter(),
                    owned: false,
                    buffer: None,
                    steps: Vec::new(),
                    groups: Some(Box::new(super::fused::Groups {
                        container,
                        at: start,
                        end,
                        key,
                    })),
                    unfold: None,
                };
                Ok(Value::Sequence(Rc::new(Lazy(RefCell::new(Some(chain))))))
            }
            // Each element is `step(source, mut state)`, found as the
            // sequence is pulled (02 §07.06.04).
            ("Sequence", "unfold") => {
                let state = slot(next()?);
                let step = next()?;
                let chain = Chain {
                    items: Vec::new().into_iter(),
                    owned: false,
                    buffer: None,
                    steps: Vec::new(),
                    groups: None,
                    unfold: Some(Box::new(super::fused::Unfold {
                        source: first,
                        state,
                        step,
                        done: false,
                    })),
                };
                Ok(Value::Sequence(Rc::new(Lazy(RefCell::new(Some(chain))))))
            }
            ("String", "bytes") => {
                let byte = IntType::of(&Type::Integer {
                    signed: false,
                    bits: 8,
                })
                .expect("u8");
                let text = self.text_of(&first)?;
                Ok(sequence(
                    text.bytes()
                        .map(|b| Value::Int(i128::from(b), byte))
                        .collect(),
                    false,
                ))
            }
            ("String", "chars") => {
                let text = self.text_of(&first)?;
                Ok(sequence(text.chars().map(Value::Char).collect(), false))
            }
            // Each part is a `str` of its own, as `s[a..b]` is; empty parts
            // are kept, and an empty separator aborts (02 §07.06.15).
            ("String", "split") => {
                let text = self.text_of(&first)?;
                let separator = self.text_of(&next()?)?;
                if separator.is_empty() {
                    return Err(Flow::Abort(Abort::Panic {
                        message: "an empty separator".to_owned(),
                        range,
                    }));
                }
                Ok(sequence(
                    text.split(separator.as_str()).map(text_part).collect(),
                    false,
                ))
            }
            // Lines end at a line feed, a carriage return before it dropped;
            // a line feed at the end starts no line (02 §07.06.15).
            ("String", "lines") => {
                let text = self.text_of(&first)?;
                Ok(sequence(text.lines().map(text_part).collect(), false))
            }
            ("Table", "rows" | "rowsMut") => {
                let place = self.target(&first)?;
                let length = self.with_table(&place, |rows, _, _| rows.len())?;
                Ok(sequence(
                    (0..length)
                        .map(|at| Value::Ref(place.step(Step::Index(at))))
                        .collect(),
                    false,
                ))
            }
            // The elements move out now and the `Vec` keeps its buffer,
            // empty (02 §07.04).
            ("Vec", "drain") => {
                let place = self.target(&first)?;
                let items = self.with_items(&place, |items, _| std::mem::take(items))?;
                Ok(sequence(items, true))
            }
            ("Sequence", "map" | "filter" | "zip" | "enumerate" | "takeWhile") => {
                let mut chain = self.take_sequence(first)?;
                let pull = match name {
                    "map" => Pull::Map(next()?),
                    // A predicate gets `&T` (03 §09.04).
                    "filter" => Pull::Filter(next()?, false),
                    "zip" => Pull::ZipSequence(Box::new(self.take_sequence(next()?)?)),
                    "takeWhile" => Pull::TakeWhile(next()?, false),
                    _ => Pull::Enumerate,
                };
                chain.steps.push((pull, 0));
                Ok(Value::Sequence(Rc::new(Lazy(RefCell::new(Some(chain))))))
            }
            ("Sequence", consumer) => {
                let chain = self.take_sequence(first)?;
                let rest: Vec<Value<'a>> = values.collect();
                self.consume(chain, consumer, rest, call, range)
            }
            (ty, name) => fault(format!("`{ty}.{name}` is not a sequence operation")),
        }
    }

    /// The chain of the sequence `value`, which no one has consumed yet.
    pub(super) fn take_sequence(&mut self, value: Value<'a>) -> Eval<'a, Chain<'a>> {
        match value {
            Value::Sequence(lazy) => lazy
                .0
                .borrow_mut()
                .take()
                .map_or_else(|| fault("a sequence consumed twice"), Ok),
            other => fault(format!("`{other}` is not a sequence")),
        }
    }

    /// Runs `pass` on each element of the sequence `value`: `for` over a
    /// sequence (02 §07.04).
    pub(super) fn for_each_of_sequence(
        &mut self,
        value: Value<'a>,
        range: &SourceRange,
        pass: &dyn Fn(&mut Self, Value<'a>) -> Eval<'a, ()>,
    ) -> Eval<'a, ()> {
        let mut chain = self.take_sequence(value)?;
        self.pull(&mut chain, range, &mut |this, value, _| {
            pass(this, value)?;
            Ok(true)
        })
    }

    /// Destroys a sequence no one consumed: its owned elements in index
    /// order, then its steps' functions. No step runs.
    pub(super) fn release_sequence(&mut self, lazy: Rc<Lazy<'a>>) -> Eval<'a, ()> {
        let Ok(lazy) = Rc::try_unwrap(lazy) else {
            return Ok(());
        };
        match lazy.0.into_inner() {
            Some(chain) => {
                let rest = self.close_chain(chain);
                self.release_in_order(rest)
            }
            None => Ok(()),
        }
    }
}
