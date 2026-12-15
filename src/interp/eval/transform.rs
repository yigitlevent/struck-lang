//! The eager transformations of `Slice` and `Vec` (03 §09.04 "The
//! operations") that the prelude gives no body: `Slice.zipMut` and `sum`.
//! Every other one is a body in `prelude.sr` (04 §11.02).

use super::*;

pub(super) fn usize_value<'a>(value: usize) -> Value<'a> {
    Value::Int(value as i128, IntType::of(&Type::Usize).expect("usize"))
}

pub(super) fn pair<'a>(first: Value<'a>, second: Value<'a>) -> Value<'a> {
    Value::Tuple(vec![("0".to_owned(), first), ("1".to_owned(), second)])
}

impl<'a> Interpreter<'a> {
    /// `Slice.name` or `Vec.name` for a step or consumer the prelude gives
    /// no body: `Slice.zipMut`, `tryForEach` and `sum`.
    pub(super) fn transformation(
        &mut self,
        call: &'a Expression,
        ty: &str,
        name: &str,
        values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let mut values = values.into_iter();
        let mut next = || {
            values.next().map_or_else(
                || fault(format!("`{ty}.{name}` is missing an argument")),
                Ok,
            )
        };
        let source = next()?;
        match (ty, name) {
            ("Slice", "zipMut") => {
                let elements = self.element_references(&source)?;
                let other = self.element_references(&next()?)?;
                let items = elements
                    .into_iter()
                    .zip(other)
                    .map(|(a, b)| pair(a, b))
                    .collect();
                self.new_vec(items, &range)
            }
            // Stops at the first `Err` (02 §07.06.07).
            ("Slice", "tryForEach") => {
                let chain = super::fused::Chain {
                    items: self.element_references(&source)?.into_iter(),
                    owned: false,
                    buffer: None,
                    steps: Vec::new(),
                    groups: None,
                    unfold: None,
                };
                let rest = vec![next()?];
                self.consume(chain, name, rest, call, range)
            }
            ("Slice", "sum") => {
                let mut values = Vec::new();
                for element in &self.element_references(&source)? {
                    values.push(peek(&self.target(element)?)?);
                }
                self.sum(call, values, range)
            }
            // The consumed `Vec` sits in a slot of its own.
            ("Vec", "sum") => {
                let owned = Place {
                    slot: slot(source),
                    path: Vec::new(),
                };
                let (items, buffer) = self.with_items(&owned, |items, buffer| {
                    (std::mem::take(items), std::mem::take(buffer))
                })?;
                self.free(&buffer);
                self.sum(call, items, range)
            }
            _ => fault(format!("`{ty}.{name}`")),
        }
    }

    /// A reference to each element of the slice `source` refers to.
    pub(super) fn element_references(&self, source: &Value<'a>) -> Eval<'a, Vec<Value<'a>>> {
        let (container, start, end) = self.extent(&self.target(source)?)?;
        Ok((start..end)
            .map(|index| Value::Ref(container.step(Step::Index(index))))
            .collect())
    }

    /// A new `Vec` in `Global` holding `items`: one allocation unless it is
    /// empty.
    pub(super) fn new_vec(
        &mut self,
        items: Vec<Value<'a>>,
        range: &SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let mut buffer = Buffer::default();
        if !items.is_empty() {
            if let Err(flow) = self.allocate_buffer(&mut buffer, false, range) {
                return self.abandon(items, flow);
            }
        }
        Ok(super::collections::vec_value(items, buffer))
    }

    /// Calls the predicate `test` on `argument`.
    pub(super) fn holds(
        &mut self,
        test: &Value<'a>,
        argument: Value<'a>,
        range: &SourceRange,
    ) -> Eval<'a, bool> {
        match self.call_callee(test.clone(), vec![argument], range.clone(), false)? {
            Value::Bool(value) => Ok(value),
            other => fault(format!("a predicate gave `{other}`")),
        }
    }

    /// Destroys `items` first to last: a consuming step drops in index
    /// order (03 §09.04).
    pub(super) fn release_in_order(&mut self, items: Vec<Value<'a>>) -> Eval<'a, ()> {
        for item in items {
            self.release(item)?;
        }
        Ok(())
    }

    /// The sum of `values`: integers left to right, aborting on overflow;
    /// floats in the balanced-tree order of 03 §10.02, so the result
    /// depends only on the length. 0 when empty.
    pub(super) fn sum(
        &mut self,
        call: &'a Expression,
        values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let zero = match self.index.types.get(&self.key(call.id)) {
            Some(Type::Float { bits }) => Value::Float(0.0, *bits),
            Some(ty) => match IntType::of(ty) {
                Some(ty) => Value::Int(0, ty),
                None => return fault(format!("`sum` of `{ty:?}`")),
            },
            None => return fault("`sum` without its type"),
        };
        if matches!(zero, Value::Int(..)) {
            let mut total = zero;
            for value in values {
                total = self.arithmetic(BinaryOperator::Add, total, value, range.clone())?;
            }
            return Ok(total);
        }
        // Adjacent values combine in index order at each level; an
        // unpaired last value moves up a level as it is.
        let mut level = values;
        if level.is_empty() {
            return Ok(zero);
        }
        while level.len() > 1 {
            let mut upper = Vec::with_capacity(level.len().div_ceil(2));
            let mut values = level.into_iter();
            while let Some(first) = values.next() {
                match values.next() {
                    Some(second) => upper.push(self.arithmetic(
                        BinaryOperator::Add,
                        first,
                        second,
                        range.clone(),
                    )?),
                    None => upper.push(first),
                }
            }
            level = upper;
        }
        Ok(level.pop().expect("one value"))
    }
}
