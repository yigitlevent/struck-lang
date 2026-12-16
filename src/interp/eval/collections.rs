//! `Vec`, `Array`, `Slice`, `String` and `Table` (02 §07.02, §07.03, §07.06): their
//! operations, indexing and `for` loops. A `Vec` or `String` buffer is
//! one allocation, made when the first element or byte is stored (or by
//! `withCapacity`, `reserve`), and counted against the budget like a box.

use super::*;
use crate::project::{BufferOp, HandlesOp, IndexCheck, Primitive, TableOp};

/// The longest `Array` the interpreter builds (02 §06.03).
const MAX_ARRAY_LENGTH: usize = 1 << 24;

/// Whether `ty` is a collection whose operations the interpreter runs, or
/// `Asset`, whose one operation gives a slice (02 §08.02.03).
pub(super) fn is_collection(ty: &SymbolKey) -> bool {
    [
        "Asset",
        "Vec",
        "Array",
        "Slice",
        "String",
        "Table",
        "Row",
        "Handle",
        "Sequence",
        "RawBuffer",
        "RawTable",
        "RawHandles",
        "RawShared",
        "RawCell",
        "RawThread",
        "RawProcess",
        "RawConsole",
        "RawFile",
        "RawNet",
        "RawClock",
        "Math",
        "Mem",
        "Pointer",
        "PointerMut",
    ]
    .iter()
    .any(|name| crate::typecheck::is_prelude_type(ty, name))
}

/// A `usize` argument.
pub(super) fn index_of<'a>(value: &Value<'a>) -> Eval<'a, usize> {
    match value {
        Value::Int(value, _) => usize::try_from(*value)
            .map_or_else(|_| fault(format!("index {value} is not a `usize`")), Ok),
        other => fault(format!("index `{other}`")),
    }
}

/// The slot and generation of a handle.
fn handle_of<'a>(value: Value<'a>) -> Eval<'a, (usize, u32)> {
    match value {
        Value::Handle { slot, generation } => Ok((slot, generation)),
        other => fault(format!("`{other}` is not a handle")),
    }
}

fn is_vec(ty: &SymbolKey) -> bool {
    crate::typecheck::is_prelude_type(ty, "Vec")
}

pub(in crate::interp) fn is_table(ty: &SymbolKey) -> bool {
    crate::typecheck::is_prelude_type(ty, "Table")
}

/// The variant names of a table of a union (02 §07.01): a `Table` record
/// holding one sub-table per variant, in declaration order, where a
/// table of a record holds its `columns`.
pub(in crate::interp) fn union_sub_tables(value: &Value<'_>) -> Option<Vec<String>> {
    match value {
        Value::Record { ty, fields }
            if is_table(ty) && !fields.iter().any(|(name, _)| name == "columns") =>
        {
            Some(fields.iter().map(|(name, _)| name.clone()).collect())
        }
        _ => None,
    }
}

/// The field of a `Vec` or `Table` record that holds its elements or rows.
fn slots_field(ty: &SymbolKey) -> Option<&'static str> {
    if is_vec(ty) {
        Some("items")
    } else if is_table(ty) {
        Some("columns")
    } else {
        None
    }
}

/// Drops the slots past the last one that holds a value.
fn trim(slots: &mut Vec<Value<'_>>) {
    while matches!(slots.last(), Some(Value::Moved)) {
        slots.pop();
    }
}

/// Moves `count` slots from `source` to `target`; the ranges may overlap,
/// and the slots left behind hold nothing.
fn shift<'a>(slots: &mut Vec<Value<'a>>, source: usize, target: usize, count: usize) {
    let end = source.max(target) + count;
    if end > slots.len() {
        slots.resize(end, Value::Moved);
    }
    let moved: Vec<Value<'a>> = slots[source..source + count]
        .iter_mut()
        .map(|slot| std::mem::replace(slot, Value::Moved))
        .collect();
    for (offset, value) in moved.into_iter().enumerate() {
        slots[target + offset] = value;
    }
}

/// Runs `f` on the elements and buffer `value` holds: an array's, a raw
/// buffer's slots, or those of a `Vec` record or the rows of a `Table`
/// record (02 §07.06), whose `count` and `capacity` then follow what `f`
/// left.
fn with_elements<'a, R>(
    value: &mut Value<'a>,
    f: impl FnOnce(&mut Vec<Value<'a>>, &mut Buffer) -> R,
) -> Option<R> {
    match value {
        Value::Seq { items, buffer } => Some(f(items, buffer)),
        Value::Record { ty, fields } if slots_field(ty).is_some() => {
            let held = slots_field(ty)?;
            let count = vec_count(fields)?;
            let (result, length) = match fields.iter_mut().find(|(name, _)| name == held) {
                Some((_, Value::Seq { items, buffer })) => {
                    // The slots past `count` hold nothing.
                    items.truncate(count);
                    let result = f(items, buffer);
                    (result, items.len())
                }
                _ => return None,
            };
            for (name, field) in fields.iter_mut() {
                if name == "count" || name == "capacity" {
                    *field = super::transform::usize_value(length);
                }
            }
            Some(result)
        }
        _ => None,
    }
}

/// The elements of a `Vec` record: the first `count` slots of its buffer.
pub(in crate::interp) fn vec_elements<'v, 'a>(value: &'v Value<'a>) -> Option<&'v [Value<'a>]> {
    match value {
        Value::Record { ty, .. } if is_vec(ty) => record_elements(value),
        _ => None,
    }
}

/// The rows of a `Table` record.
pub(in crate::interp) fn table_rows<'v, 'a>(value: &'v Value<'a>) -> Option<&'v [Value<'a>]> {
    match value {
        Value::Record { ty, .. } if is_table(ty) => record_elements(value),
        _ => None,
    }
}

/// The elements of a `Vec` record or the rows of a `Table` record: the
/// first `count` slots it holds.
pub(in crate::interp) fn record_elements<'v, 'a>(value: &'v Value<'a>) -> Option<&'v [Value<'a>]> {
    let Value::Record { ty, fields } = value else {
        return None;
    };
    let held = slots_field(ty)?;
    let count = vec_count(fields)?;
    fields.iter().find_map(|(name, field)| match field {
        Value::Seq { items, .. } if name == held => items.get(..count),
        _ => None,
    })
}

/// `record_elements`, to write an element.
pub(in crate::interp) fn record_elements_mut<'v, 'a>(
    value: &'v mut Value<'a>,
) -> Option<&'v mut [Value<'a>]> {
    let Value::Record { ty, fields } = value else {
        return None;
    };
    let held = slots_field(ty)?;
    let count = vec_count(fields)?;
    fields.iter_mut().find_map(|(name, field)| match field {
        Value::Seq { items, .. } if name == held => items.get_mut(..count),
        _ => None,
    })
}

/// The `count` of a `Vec` record's `fields`.
fn vec_count(fields: &[(String, Value<'_>)]) -> Option<usize> {
    fields.iter().find_map(|(name, value)| match value {
        Value::Int(count, _) if name == "count" => usize::try_from(*count).ok(),
        _ => None,
    })
}

/// The `Vec` of `items` in `buffer`: full, so its capacity is its length.
pub(super) fn vec_value<'a>(items: Vec<Value<'a>>, buffer: Buffer) -> Value<'a> {
    let length = super::transform::usize_value(items.len());
    Value::Record {
        ty: prelude_type("Vec"),
        fields: vec![
            ("items".to_owned(), Value::Seq { items, buffer }),
            ("count".to_owned(), length.clone()),
            ("capacity".to_owned(), length),
        ],
    }
}

pub(in crate::interp) fn prelude_type(name: &str) -> SymbolKey {
    SymbolKey {
        module: vec![crate::project::PRELUDE_MODULE.to_owned()],
        name: name.to_owned(),
        kind: crate::resolver::SymbolKind::Type,
    }
}

/// The `String` of `text` in `buffer`: full, as `vec_value`'s `Vec` is.
pub(super) fn string_value<'a>(text: String, buffer: Buffer) -> Value<'a> {
    let length = super::transform::usize_value(text.len());
    Value::Record {
        ty: prelude_type("String"),
        fields: vec![
            (
                "bytes".to_owned(),
                Value::Text {
                    bytes: text.into_bytes(),
                    buffer,
                },
            ),
            ("count".to_owned(), length.clone()),
            ("capacity".to_owned(), length),
        ],
    }
}

/// The text of a `String` record: its buffer's bytes, none before the
/// first is written.
pub(in crate::interp) fn string_text<'v>(value: &'v Value<'_>) -> Option<&'v str> {
    let Value::Record { ty, fields } = value else {
        return None;
    };
    if !crate::typecheck::is_prelude_type(ty, "String") {
        return None;
    }
    fields.iter().find_map(|(name, field)| match field {
        Value::Text { bytes, .. } if name == "bytes" => std::str::from_utf8(bytes).ok(),
        Value::Seq { .. } if name == "bytes" => Some(""),
        _ => None,
    })
}

/// The elements and buffer of a `Vec` or an array passed by value, or the
/// value back when it is neither.
pub(super) fn into_elements<'a>(
    mut value: Value<'a>,
) -> Result<(Vec<Value<'a>>, Buffer), Value<'a>> {
    let parts = with_elements(&mut value, |items, buffer| {
        (std::mem::take(items), std::mem::take(buffer))
    });
    parts.ok_or(value)
}

impl<'a> Interpreter<'a> {
    /// Frees a buffer that is not in an arena; an arena frees all of its
    /// own at once.
    pub(super) fn free(&mut self, buffer: &Buffer) {
        if buffer.allocated && buffer.arena.is_none() {
            self.live -= 1;
        }
    }

    /// Gives `buffer` its allocation if it has none: `false` past the
    /// budget for a `try` form, an abort otherwise.
    pub(super) fn allocate_buffer(
        &mut self,
        buffer: &mut Buffer,
        fallible: bool,
        range: &SourceRange,
    ) -> Eval<'a, bool> {
        if buffer.allocated {
            return Ok(true);
        }
        if self.budget_full() {
            if fallible {
                return Ok(false);
            }
            return Err(Flow::Abort(Abort::OutOfMemory {
                range: range.clone(),
            }));
        }
        self.live += 1;
        if let Some(own) = &buffer.arena {
            own.set(own.get() + 1);
        }
        buffer.allocated = true;
        Ok(true)
    }

    /// `Result.Ok { value }` or `Result.Err { error }`.
    fn result(&self, ok: bool, value: Value<'a>) -> Eval<'a, Value<'a>> {
        let (variant, field) = if ok {
            ("Ok", "value")
        } else {
            ("Err", "error")
        };
        Ok(Value::Variant {
            ty: self.type_named("Result")?,
            variant: variant.to_owned(),
            fields: vec![(field.to_owned(), value)],
        })
    }

    /// The place a reference argument points at.
    pub(super) fn target(&self, value: &Value<'a>) -> Eval<'a, Place<'a>> {
        match value {
            Value::Ref(place) => {
                let mut place = place.clone();
                // Looked at in place: a copy would clone a whole table. A
                // sub-slice holds elements, not a reference.
                while !matches!(place.path.last(), Some(Step::Slice(..))) {
                    let next = with_place(&place, |value| match value {
                        Value::Ref(next) => Some(next.clone()),
                        _ => None,
                    })?;
                    let Some(next) = next else { break };
                    place = next;
                }
                Ok(place)
            }
            other => fault(format!("`{other}` is not a reference")),
        }
    }

    /// The container a `Vec`, `Array` or slice place is in, and the
    /// elements `start..end` of it the place covers.
    pub(super) fn extent(&self, place: &Place<'a>) -> Eval<'a, (Place<'a>, usize, usize)> {
        if let Some(Step::Slice(start, end)) = place.path.last() {
            let mut container = place.clone();
            container.path.pop();
            return Ok((container, *start, *end));
        }
        let found = with_place(place, |value| match value {
            Value::Seq { items, .. } => Some((None, items.len())),
            Value::Record { ty, fields } => {
                slots_field(ty).and_then(|held| Some((Some(held), vec_count(fields)?)))
            }
            _ => None,
        })?;
        match found {
            // A `Vec`'s elements, or a `Table`'s rows, are the first
            // `count` slots it holds.
            Some((Some(held), count)) => Ok((place.field(held)?, 0, count)),
            Some((None, length)) => Ok((place.clone(), 0, length)),
            None => fault("a slice of a value that is not a sequence"),
        }
    }

    /// Runs `f` on the elements and buffer of the `Vec` at `place`.
    pub(super) fn with_items<R>(
        &self,
        place: &Place<'a>,
        f: impl FnOnce(&mut Vec<Value<'a>>, &mut Buffer) -> R,
    ) -> Eval<'a, R> {
        with_place(place, |value| with_elements(value, f))?
            .map_or_else(|| fault("a `Vec` operation on another value"), Ok)
    }

    /// Writes `byte` into slot `at` of a `String`'s buffer, which holds
    /// bytes from then on; `false` when `place` is no `String`'s buffer.
    fn write_text_byte(&self, place: &Place<'a>, at: usize, byte: i128) -> Eval<'a, bool> {
        let mut parent = place.clone();
        parent.path.pop();
        let in_string = !place.path.is_empty()
            && with_place(
                &parent,
                |value| matches!(value, Value::Record { ty, .. } if crate::typecheck::is_prelude_type(ty, "String")),
            )?;
        if !in_string {
            return Ok(false);
        }
        let Ok(byte) = u8::try_from(byte) else {
            return fault(format!("byte {byte} in a `String`"));
        };
        with_place(place, |value| {
            if let Value::Seq { buffer, .. } = value {
                *value = Value::Text {
                    bytes: Vec::new(),
                    buffer: std::mem::take(buffer),
                };
            }
            if let Value::Text { bytes, .. } = value {
                if at >= bytes.len() {
                    bytes.resize(at + 1, 0);
                }
                bytes[at] = byte;
            }
        })?;
        Ok(true)
    }

    /// The text a `&str` or `&String` argument holds.
    pub(super) fn text_of(&self, value: &Value<'a>) -> Eval<'a, String> {
        match value {
            Value::Str(text) => Ok(text.to_string()),
            Value::Ref(_) => {
                let text = with_place(&self.target(value)?, |value| match value {
                    Value::Str(text) => Some(text.to_string()),
                    Value::Text { bytes, .. } => String::from_utf8(bytes.clone()).ok(),
                    other => string_text(other).map(str::to_owned),
                })?;
                text.map_or_else(|| fault("a value that is not text"), Ok)
            }
            other => fault(format!("`{other}` is not text")),
        }
    }

    /// The bytes of a `Vec<u8>` or `&Slice<u8>`.
    fn bytes_of(items: &[Value<'a>]) -> Eval<'a, Vec<u8>> {
        items
            .iter()
            .map(|item| match item {
                Value::Int(byte, _) => u8::try_from(*byte).map_or_else(|_| fault("a byte"), Ok),
                other => fault(format!("`{other}` is not a byte")),
            })
            .collect()
    }

    /// The arena an `&Arena` argument names.
    fn arena_of(&self, value: &Value<'a>) -> Eval<'a, Rc<Cell<usize>>> {
        match peek(&self.target(value)?)? {
            Value::Arena(own) => Ok(own),
            other => fault(format!("`{other}` is not an arena")),
        }
    }

    /// Checks `index < length`, or aborts (02 §07.04).
    fn check_bounds(&self, index: usize, length: usize, range: &SourceRange) -> Eval<'a, ()> {
        if index < length {
            return Ok(());
        }
        Err(Flow::Abort(Abort::OutOfBounds {
            index,
            length,
            range: range.clone(),
        }))
    }

    /// `base[index]` or `base[a..b]` (02 §07.03): the element, or the
    /// sub-slice, after a bounds check that aborts.
    pub(super) fn element_place(
        &mut self,
        mut base: Place<'a>,
        index: &'a Expression,
    ) -> Eval<'a, Place<'a>> {
        while let Some(target) = with_place(&base, |value| followed(value)).ok().flatten() {
            base = target;
        }
        let range = self.range(index.span);
        // The index runs first: it may change the container's length
        // (`v[reset(mut v)]`).
        if let ExpressionKind::Range {
            start: low,
            end: high,
        } = &index.kind
        {
            let low = index_of(&self.expression(low)?)?;
            let high = index_of(&self.expression(high)?)?;
            // A sub-slice is never text, and a place can't reach into one.
            let text = if matches!(base.path.last(), Some(Step::Slice(..))) {
                None
            } else {
                with_place(&base, |value| match value {
                    Value::Str(text) => Some(text.to_string()),
                    Value::Text { bytes, .. } => String::from_utf8(bytes.clone()).ok(),
                    other => string_text(other).map(str::to_owned),
                })?
            };
            if let Some(text) = text {
                return self.text_slice(&text, low, high, &range);
            }
            let (container, start, end) = self.extent(&base)?;
            let length = end - start;
            if high > length {
                self.check_bounds(high, length, &range)?;
            }
            if low > high {
                self.check_bounds(low, high, &range)?;
            }
            return Ok(container.step(Step::Slice(start + low, start + high)));
        }
        let at = index_of(&self.expression(index)?)?;
        let (container, start, end) = self.extent(&base)?;
        let length = end - start;
        self.check_bounds(at, length, &range)?;
        Ok(container.step(Step::Index(start + at)))
    }

    /// `&s[low..high]` of a `String` or `str` (02 §07.03):
    /// the text of bytes `low` to `high`, held in a place of its own. Both
    /// ends must be in range and on character boundaries, or it aborts.
    fn text_slice(
        &mut self,
        text: &str,
        low: usize,
        high: usize,
        range: &SourceRange,
    ) -> Eval<'a, Place<'a>> {
        if high > text.len() {
            self.check_bounds(high, text.len(), range)?;
        }
        if low > high {
            self.check_bounds(low, high, range)?;
        }
        if let Some(off) = [low, high]
            .into_iter()
            .find(|at| !text.is_char_boundary(*at))
        {
            return Err(Flow::Abort(Abort::Panic {
                message: format!("byte {off} is not on a character boundary"),
                range: range.clone(),
            }));
        }
        Ok(Place {
            slot: slot(Value::Str(text[low..high].into())),
            path: Vec::new(),
        })
    }

    /// `for (let x in e)` (02 §07.04): `x` is each `usize` of `a..b`, or a
    /// reference to each element of the `Vec`, `Array` or slice `e` names,
    /// in index order. The borrow checker keeps the length fixed.
    pub(super) fn for_each(
        &mut self,
        binding: crate::ast::NodeId,
        iterable: &'a Expression,
        body: &'a Block,
    ) -> Eval<'a, ()> {
        let pass = |this: &mut Self, value: Value<'a>| {
            this.scoped(|this| {
                this.declare(binding, value);
                let value = this.block(body)?;
                this.release(value)
            })
        };
        // A step's result: each element by value, in index order; a
        // `return` from the body destroys the rest in index order (03 §09.04).
        if self.index.fused.contains(&self.key(iterable.id)) {
            return self.fused_for(iterable, &pass);
        }
        if crate::typecheck::chains::stage(iterable).is_some_and(|stage| stage.is_step()) {
            let (items, buffer) = match into_elements(self.expression(iterable)?) {
                Ok(parts) => parts,
                Err(other) => return fault(format!("a step gave `{other}`")),
            };
            let mut rest = items.into_iter();
            while let Some(item) = rest.next() {
                if let Err(flow) = pass(self, item) {
                    if !matches!(flow, Flow::Abort(_)) {
                        self.release_in_order(rest.collect())?;
                        self.free(&buffer);
                    }
                    return Err(flow);
                }
            }
            self.free(&buffer);
            return Ok(());
        }
        // A sequence is consumed.
        if self.index.types.get(&self.key(iterable.id)).is_some_and(|ty| {
            matches!(ty, Type::Named(key, _) if crate::typecheck::is_prelude_type(key, "Sequence"))
        }) {
            let range = self.range(iterable.span);
            let value = self.expression(iterable)?;
            return self.for_each_of_sequence(value, &range, &pass);
        }
        if let ExpressionKind::Range { start, end } = &iterable.kind {
            let low = index_of(&self.expression(start)?)?;
            let high = index_of(&self.expression(end)?)?;
            for index in low..high {
                pass(
                    self,
                    Value::Int(index as i128, IntType::of(&Type::Usize).expect("usize")),
                )?;
            }
            return Ok(());
        }
        let operand = match &iterable.kind {
            ExpressionKind::Unary {
                operator: UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable,
                operand,
            } => operand,
            _ => iterable,
        };
        let mut place = self.place_or_temporary(operand)?;
        while let Some(target) = with_place(&place, |value| followed(value)).ok().flatten() {
            place = target;
        }
        let (container, start, end) = self.extent(&place)?;
        for index in start..end {
            pass(self, Value::Ref(container.step(Step::Index(index))))?;
        }
        Ok(())
    }

    /// A `parallel for` run last to first (see [`Limits::reverse_parallel`]):
    /// its source's elements are taken first, then the body runs on each.
    ///
    /// [`Limits::reverse_parallel`]: crate::interp::Limits::reverse_parallel
    pub(super) fn for_each_reversed(
        &mut self,
        binding: crate::ast::NodeId,
        iterable: &'a Expression,
        body: &'a Block,
    ) -> Eval<'a, ()> {
        let elements = if let ExpressionKind::Range { start, end } = &iterable.kind {
            let low = index_of(&self.expression(start)?)?;
            let high = index_of(&self.expression(end)?)?;
            (low..high)
                .map(|index| Value::Int(index as i128, IntType::of(&Type::Usize).expect("usize")))
                .collect()
        } else {
            let range = self.range(iterable.span);
            let value = self.expression(iterable)?;
            let taken = std::cell::RefCell::new(Vec::new());
            self.for_each_of_sequence(value, &range, &|_, element| {
                taken.borrow_mut().push(element);
                Ok(())
            })?;
            taken.into_inner()
        };
        for element in elements.into_iter().rev() {
            self.scoped(|this| {
                this.declare(binding, element);
                let value = this.block(body)?;
                this.release(value)
            })?;
        }
        Ok(())
    }

    /// The prelude's body of the operation `ty.name`, when it has one that
    /// does the work: a compiler-known operation's body only calls itself.
    fn prelude_body(&self, ty: &str, name: &str) -> Option<Method<'a>> {
        self.index
            .methods
            .get(&(prelude_type(ty), name.to_owned()))
            .copied()
            .filter(|method| !crate::project::is_placeholder_body(method.body))
    }

    /// Runs the prelude body `function` of the operation `ty.name` on
    /// `values`. The call checks an index first, and an abort inside the body
    /// names the call (02 §07.04): its `range`, or for an operation named as
    /// a value the place that named it (04 §11.02.11 "Function values").
    pub(super) fn run_prelude_body(
        &mut self,
        (module, function): (ModuleId, &'a crate::ast::Function),
        ty: &str,
        values: Vec<Value<'a>>,
        bindings: HashMap<NodeKey, Type>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        // How far past the last element the index may be.
        let past = match crate::project::index_check(ty, &function.name) {
            IndexCheck::None => None,
            IndexCheck::AtMostLength => Some(1),
            IndexCheck::BelowLength => Some(0),
        };
        if let (Some(past), [receiver, at, ..]) = (past, values.as_slice()) {
            let (_, start, end) = self.extent(&self.target(receiver)?)?;
            let at = index_of(at)?;
            let length = end - start;
            if at >= length + past {
                self.check_bounds(at, length, &range)?;
            }
        }
        let outermost = self.caller.is_none();
        if outermost {
            self.caller = Some(range.clone());
        }
        // The impl's parameters, for a body that names one: `T.sum(s)`.
        self.bindings = (!bindings.is_empty()).then_some(bindings);
        let result = self.apply(
            Value::Function(module, function),
            values.into_iter().map(Some).collect(),
            range,
        );
        self.bindings = None;
        if outermost {
            self.caller = None;
        }
        result
    }

    /// The operation `name` of the collection `ty` (02 §07.06), on argument
    /// values already evaluated.
    pub(super) fn collection(
        &mut self,
        call: &'a Expression,
        ty: &str,
        name: &str,
        values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        if crate::project::reads_asset(ty, name) {
            return self.asset_bytes(values);
        }
        if let Some(primitive) = crate::project::primitive(ty, name) {
            return match primitive {
                Primitive::Buffer(op) => self.raw_buffer(op, values, range),
                Primitive::Table(op) => self.raw_table(op, values, range),
                Primitive::Handles(op) => self.raw_handles(op, values),
                Primitive::Shared(op) => self.raw_shared(op, values, range),
                Primitive::Cell(op) => self.raw_cell(op, values),
                Primitive::Thread(op) => self.raw_thread(op, values, range),
                Primitive::Pointer(op) => self.raw_pointer(op, values),
                Primitive::Process(op) => self.raw_process(op, values, range),
                Primitive::Net(op) => self.raw_net(op, values),
                Primitive::Console(op) => self.raw_console(op, values),
                Primitive::File(op) => self.raw_file(op, values),
                Primitive::Clock(op) => self.raw_clock(op, values),
                Primitive::Math(op) => self.math(call, op, values, range),
                Primitive::Mem(crate::project::MemOp::Replace) => self.mem_replace(values),
            };
        }
        if super::sequence::is_sequence_operation(ty, name) {
            return self.sequence_operation(call, ty, name, values, range);
        }
        if ty == "Table" && crate::project::acts_on_whole_union_table(name) {
            if let Some(variants) = self.union_table_variants(call, name, &values)? {
                return self.union_table(call, name, variants, values, range);
            }
        }
        if matches!(ty, "Vec" | "String" | "Table" | "Slice" | "Math") {
            if let Some(method) = self.prelude_body(ty, name) {
                let bindings = match &call.kind {
                    ExpressionKind::Call { callee, .. } => self.call_bindings(callee),
                    _ => HashMap::new(),
                };
                return self.run_prelude_body(
                    (method.module, method.body),
                    ty,
                    values,
                    bindings,
                    range,
                );
            }
        }
        if matches!(ty, "Table" | "Row" | "Handle") {
            return self.table(ty, name, values, range);
        }
        if matches!(ty, "Slice" | "Vec")
            && matches!(
                crate::project::chain_role(ty, name),
                crate::project::Chain::Step | crate::project::Chain::Consumer
            )
        {
            return self.transformation(call, ty, name, values, range);
        }
        let mut values = values.into_iter();
        let mut next = || {
            values.next().map_or_else(
                || fault(format!("`{ty}.{name}` is missing an argument")),
                Ok,
            )
        };
        match (ty, name) {
            ("Array" | "Slice", "len") => {
                let (_, start, end) = self.extent(&self.target(&next()?)?)?;
                Ok(Value::Int(
                    (end - start) as i128,
                    IntType::of(&Type::Usize).expect("usize"),
                ))
            }
            ("Slice", "get") => {
                let (container, start, end) = self.extent(&self.target(&next()?)?)?;
                let at = index_of(&next()?)?;
                if at >= end - start {
                    return self.unit_variant("Option", "None");
                }
                self.some(Value::Ref(container.step(Step::Index(start + at))))
            }
            // The halves `[0, mid)` and `[mid, len)` of the slice (02 §07.04
            // "Splitting"); `mid > len` aborts.
            ("Slice", "splitAt" | "splitAtMut") => {
                let (container, start, end) = self.extent(&self.target(&next()?)?)?;
                let mid = index_of(&next()?)?;
                if mid > end - start {
                    self.check_bounds(mid, end - start, &range)?;
                }
                let half = |low, high| Value::Ref(container.step(Step::Slice(low, high)));
                Ok(Value::Tuple(vec![
                    ("0".to_owned(), half(start, start + mid)),
                    ("1".to_owned(), half(start + mid, end)),
                ]))
            }
            // The elements at `i` and `j` trade places; either index at
            // or past the length aborts (02 §07.06.04 "Swapping").
            ("Slice", "swap") => {
                let (container, start, end) = self.extent(&self.target(&next()?)?)?;
                let first = index_of(&next()?)?;
                let second = index_of(&next()?)?;
                self.check_bounds(first, end - start, &range)?;
                self.check_bounds(second, end - start, &range)?;
                let swapped = with_place(&container, |value| match value {
                    Value::Seq { items, .. } => {
                        items.swap(start + first, start + second);
                        true
                    }
                    _ => false,
                })?;
                if !swapped {
                    return fault("`Slice.swap` of a value that is not a sequence");
                }
                Ok(Value::Unit)
            }
            // `Vec.from(a)`: the elements of the array `a`, moved into
            // one new buffer (02 §07.06.03).
            ("Vec", "from") => match next()? {
                Value::Seq { items, .. } => self.new_vec(items, &range),
                other => fault(format!("`Vec.from` of `{other}`")),
            },
            ("Array", "filled") => {
                let value = next()?;
                let result = self.index.types.get(&self.key(call.id)).cloned();
                filled(value, result, range)
            }
            ("String", "len") => {
                let text = self.text_of(&next()?)?;
                Ok(Value::Int(
                    text.len() as i128,
                    IntType::of(&Type::Usize).expect("usize"),
                ))
            }
            // `String.byteAt(s, at)`: the byte at `at`, or an abort past
            // the end, as an index (02 §07.06.05).
            ("String", "byteAt") => {
                let text = self.text_of(&next()?)?;
                let at = index_of(&next()?)?;
                self.check_bounds(at, text.len(), &range)?;
                Ok(Value::Int(
                    i128::from(text.as_bytes()[at]),
                    IntType::of(&Type::Integer {
                        signed: false,
                        bits: 8,
                    })
                    .expect("u8"),
                ))
            }
            ("String", "fromUtf8") => {
                let Ok((items, buffer)) = into_elements(next()?) else {
                    return fault("`String.fromUtf8` of another value");
                };
                match String::from_utf8(Self::bytes_of(&items)?) {
                    Ok(text) => self.result(true, string_value(text, buffer)),
                    Err(_) => self.result(false, vec_value(items, buffer)),
                }
            }
            ("String", "fromUtf8Lossy") => {
                let place = self.target(&next()?)?;
                let (container, start, end) = self.extent(&place)?;
                let Value::Seq { items, .. } = peek(&container.step(Step::Slice(start, end)))?
                else {
                    return fault("`String.fromUtf8Lossy` of another value");
                };
                let text = String::from_utf8_lossy(&Self::bytes_of(&items)?).into_owned();
                let mut buffer = Buffer::default();
                if !text.is_empty() {
                    self.allocate_buffer(&mut buffer, false, &range)?;
                }
                Ok(string_value(text, buffer))
            }
            _ => unsupported(format!("`{ty}.{name}`")),
        }
    }

    /// Whether the interpreter runs the collection operation `ty.name`: a
    /// call with no arguments faults on the missing one, or builds a new
    /// collection, instead of ending `Unsupported`.
    #[cfg(test)]
    pub(crate) fn runs_operation(&mut self, ty: &str, name: &str) -> bool {
        let call: &'a Expression = Box::leak(Box::new(Expression {
            id: crate::ast::NodeId(0),
            kind: ExpressionKind::Literal(Literal::Boolean(false)),
            span: Span { start: 0, end: 0 },
        }));
        let range = SourceRange {
            path: String::new(),
            start_byte: 0,
            end_byte: 0,
        };
        !matches!(
            self.collection(call, ty, name, Vec::new(), range),
            Err(Flow::Unsupported(_))
        )
    }

    /// Runs `f` on the rows, buffer and handles of the table at `place`,
    /// whose `count` and `capacity` then follow the rows `f` left.
    pub(super) fn with_table<R>(
        &self,
        place: &Place<'a>,
        f: impl FnOnce(&mut Vec<Value<'a>>, &mut Buffer, &mut Handles) -> R,
    ) -> Eval<'a, R> {
        with_place(place, |value| {
            let Value::Record { ty, fields } = &mut *value else {
                return None;
            };
            if !is_table(ty) {
                return None;
            }
            let handles = fields.iter_mut().find_map(|(name, field)| match field {
                Value::Handles(handles) if name == "handles" => Some(std::mem::take(handles)),
                _ => None,
            });
            let mut handles = handles?;
            let result = with_elements(value, |rows, buffer| {
                let result = f(rows, buffer, &mut handles);
                debug_assert_eq!(
                    rows.len(),
                    handles.rows.len(),
                    "a table's handle bookkeeping must have one entry per row"
                );
                result
            });
            if let Value::Record { fields, .. } = value {
                for (name, field) in fields.iter_mut() {
                    if name == "handles" {
                        *field = Value::Handles(std::mem::take(&mut handles));
                    }
                }
            }
            result
        })?
        .map_or_else(|| fault("a `Table` operation on another value"), Ok)
    }

    /// The variants of the table of a union an operation acts on, or `None`
    /// for any other table: `Table.new()` by the type of its call, any
    /// other operation by the table it is given.
    fn union_table_variants(
        &self,
        call: &'a Expression,
        name: &str,
        values: &[Value<'a>],
    ) -> Eval<'a, Option<Vec<String>>> {
        if name != "new" {
            let Some(table) = values.first() else {
                return Ok(None);
            };
            return with_place(&self.target(table)?, |value| union_sub_tables(value));
        }
        let Some(Type::Named(_, arguments)) = self.index.types.get(&self.key(call.id)) else {
            return Ok(None);
        };
        let Some(Type::Named(row, row_arguments)) = arguments.first() else {
            return Ok(None);
        };
        if row.kind != crate::resolver::SymbolKind::Type || !row_arguments.is_empty() {
            return Ok(None);
        }
        Ok(
            match self
                .index
                .type_declarations
                .get(row)
                .map(|declaration| &declaration.definition)
            {
                Some(crate::ast::TypeDefinition::Union(variants)) => Some(
                    variants
                        .iter()
                        .map(|variant| variant.name.clone())
                        .collect(),
                ),
                _ => None,
            },
        )
    }

    /// `Table.new`, `push`, `tryPush`, `len` and `clear` on a table of a
    /// union (02 §07.01): each sub-table is a table of its variant's rows.
    fn union_table(
        &mut self,
        call: &'a Expression,
        name: &str,
        variants: Vec<String>,
        values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        if name == "new" {
            let method = self
                .prelude_body("Table", "new")
                .map_or_else(|| fault("`Table.new` without its body"), Ok)?;
            let mut fields = Vec::new();
            for variant in variants {
                let table = self.run_prelude_body(
                    (method.module, method.body),
                    "Table",
                    Vec::new(),
                    HashMap::new(),
                    range.clone(),
                )?;
                fields.push((variant, table));
            }
            return Ok(Value::Record {
                ty: prelude_type("Table"),
                fields,
            });
        }
        let mut values = values.into_iter();
        let table = values.next().map_or_else(
            || fault(format!("`Table.{name}` is missing an argument")),
            Ok,
        )?;
        let place = self.target(&table)?;
        if let Some(row) = values.next() {
            let Value::Variant { variant, .. } = &row else {
                return fault(format!("`Table.{name}` of a row that is no variant"));
            };
            let sub_table = Value::Ref(place.field(variant)?);
            return self.collection(call, "Table", name, vec![sub_table, row], range);
        }
        let mut total = 0;
        for variant in variants {
            let sub_table = Value::Ref(place.field(&variant)?);
            if let Value::Int(count, _) =
                self.collection(call, "Table", name, vec![sub_table], range.clone())?
            {
                total += count;
            }
        }
        Ok(match name {
            "len" => Value::Int(total, IntType::of(&Type::Usize).expect("usize")),
            _ => Value::Unit,
        })
    }

    /// Runs `f` on the handle bookkeeping at `place`.
    fn with_handles<R>(&self, place: &Place<'a>, f: impl FnOnce(&mut Handles) -> R) -> Eval<'a, R> {
        with_place(place, |value| match value {
            Value::Handles(handles) => Some(f(handles)),
            _ => None,
        })?
        .map_or_else(|| fault("a `RawHandles` operation on another value"), Ok)
    }

    /// A `RawBuffer` operation: the slots of a `Vec` or the bytes of a
    /// `String`. None checks an index (04 §11.02).
    fn raw_buffer(
        &mut self,
        op: BufferOp,
        values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let mut values = values.into_iter();
        let mut next = || {
            values.next().map_or_else(
                || fault("a `RawBuffer` operation is missing an argument"),
                Ok,
            )
        };
        match op {
            BufferOp::Empty => Ok(Value::Seq {
                items: Vec::new(),
                buffer: Buffer::default(),
            }),
            BufferOp::EmptyIn => Ok(Value::Seq {
                items: Vec::new(),
                buffer: Buffer {
                    allocated: false,
                    arena: Some(self.arena_of(&next()?)?),
                },
            }),
            // Slots the budget doesn't count: the buffer is never marked
            // allocated.
            BufferOp::Scratch => {
                let slots = index_of(&next()?)?;
                Ok(Value::Seq {
                    items: vec![Value::Moved; slots],
                    buffer: Buffer::default(),
                })
            }
            BufferOp::FreeScratch => {
                let place = self.target(&next()?)?;
                self.with_items(&place, |items, _| items.clear())?;
                Ok(Value::Unit)
            }
            BufferOp::EmptyLike => {
                let place = self.target(&next()?)?;
                let arena = with_place(&place, |value| match value {
                    Value::Seq { buffer, .. } | Value::Text { buffer, .. } => {
                        Some(buffer.arena.clone())
                    }
                    _ => None,
                })?;
                let Some(arena) = arena else {
                    return fault("`RawBuffer.emptyLike` of another value");
                };
                Ok(Value::Seq {
                    items: Vec::new(),
                    buffer: Buffer {
                        allocated: false,
                        arena,
                    },
                })
            }
            // A buffer is one allocation however often it grows: its first
            // slots make it.
            BufferOp::Resize | BufferOp::TryResize => {
                let place = self.target(&next()?)?;
                let _old = index_of(&next()?)?;
                let new = index_of(&next()?)?;
                let fallible = op == BufferOp::TryResize;
                let range = self.caller.clone().unwrap_or(range);
                let held = with_place(&place, |value| match value {
                    Value::Seq { buffer, .. } | Value::Text { buffer, .. } => Some(buffer.clone()),
                    _ => None,
                })?;
                let Some(mut buffer) = held else {
                    return fault("`RawBuffer.resize` of another value");
                };
                if new > 0 && !self.allocate_buffer(&mut buffer, fallible, &range)? {
                    return Ok(Value::Bool(false));
                }
                with_place(&place, |value| match value {
                    Value::Seq {
                        items,
                        buffer: held,
                    } => {
                        *held = buffer;
                        items.resize(new, Value::Moved);
                    }
                    // Bytes of text: only the allocation is kept.
                    Value::Text { buffer: held, .. } => *held = buffer,
                    _ => {}
                })?;
                Ok(if fallible {
                    Value::Bool(true)
                } else {
                    Value::Unit
                })
            }
            BufferOp::Free => {
                let place = self.target(&next()?)?;
                let buffer = self.with_items(&place, |items, buffer| {
                    items.clear();
                    std::mem::take(buffer)
                })?;
                self.free(&buffer);
                Ok(Value::Unit)
            }
            // Moves the value out: the slot holds nothing after.
            BufferOp::Read => {
                let place = self.target(&next()?)?;
                let at = index_of(&next()?)?;
                self.with_items(&place, |items, _| {
                    items
                        .get_mut(at)
                        .map(|slot| std::mem::replace(slot, Value::Moved))
                })?
                .map_or_else(|| fault(format!("a read of slot {at} past the buffer")), Ok)
            }
            BufferOp::Write => {
                let place = self.target(&next()?)?;
                let at = index_of(&next()?)?;
                let value = next()?;
                if let Value::Int(byte, _) = value {
                    if self.write_text_byte(&place, at, byte)? {
                        return Ok(Value::Unit);
                    }
                }
                self.with_items(&place, |items, _| {
                    if at >= items.len() {
                        items.resize(at + 1, Value::Moved);
                    }
                    items[at] = value;
                })?;
                Ok(Value::Unit)
            }
            // The buffer holds text from its first written byte on.
            BufferOp::WriteText => {
                let place = self.target(&next()?)?;
                let at = index_of(&next()?)?;
                let added = self.text_of(&next()?)?;
                with_place(&place, |value| match value {
                    Value::Text { bytes, .. } => {
                        bytes.truncate(at);
                        bytes.extend_from_slice(added.as_bytes());
                    }
                    Value::Seq { buffer, .. } if !added.is_empty() => {
                        *value = Value::Text {
                            bytes: added.into_bytes(),
                            buffer: std::mem::take(buffer),
                        };
                    }
                    _ => {}
                })?;
                Ok(Value::Unit)
            }
            // The text goes into the bytes of a `String`'s buffer.
            BufferOp::WriteFloat => {
                let place = self.target(&next()?)?;
                let at = index_of(&next()?)?;
                let Value::Float(x, _) = next()? else {
                    return fault("`RawBuffer.writeFloat` of a value that is no float");
                };
                let Value::Int(bits, _) = next()? else {
                    return fault("`RawBuffer.writeFloat` without its width");
                };
                let text = super::convert::float_text(x, if bits == 32 { 32 } else { 64 });
                for (offset, byte) in text.bytes().enumerate() {
                    if !self.write_text_byte(&place, at + offset, i128::from(byte))? {
                        return fault("`RawBuffer.writeFloat` into a buffer that is no `String`'s");
                    }
                }
                Ok(super::transform::usize_value(text.len()))
            }
            BufferOp::WriteFixed => {
                let place = self.target(&next()?)?;
                let at = index_of(&next()?)?;
                let Value::Float(x, _) = next()? else {
                    return fault("`RawBuffer.writeFixed` of a value that is no float");
                };
                let decimals = index_of(&next()?)?;
                let text = super::convert::fixed_text(x, decimals);
                for (offset, byte) in text.bytes().enumerate() {
                    if !self.write_text_byte(&place, at + offset, i128::from(byte))? {
                        return fault("`RawBuffer.writeFixed` into a buffer that is no `String`'s");
                    }
                }
                Ok(super::transform::usize_value(text.len()))
            }
            BufferOp::Shift => {
                let place = self.target(&next()?)?;
                let source = index_of(&next()?)?;
                let target = index_of(&next()?)?;
                let count = index_of(&next()?)?;
                self.with_items(&place, |items, _| shift(items, source, target, count))?;
                Ok(Value::Unit)
            }
            BufferOp::At | BufferOp::AtMut => {
                let place = self.target(&next()?)?;
                let at = index_of(&next()?)?;
                Ok(Value::Ref(place.step(Step::Index(at))))
            }
            BufferOp::Slice | BufferOp::SliceMut => {
                let place = self.target(&next()?)?;
                let count = index_of(&next()?)?;
                Ok(Value::Ref(place.step(Step::Slice(0, count))))
            }
        }
    }

    /// A `RawTable` operation: whole rows of a table's `columns`.
    fn raw_table(
        &mut self,
        op: TableOp,
        values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let mut values = values.into_iter();
        let mut next = || {
            values.next().map_or_else(
                || fault("a `RawTable` operation is missing an argument"),
                Ok,
            )
        };
        match op {
            // A table's rows are the slots of its `columns`; a slot past
            // the last row that holds one is dropped, so the slots are the
            // rows whenever no operation is under way.
            TableOp::Read => {
                let columns = self.target(&next()?)?.field("columns")?;
                let at = index_of(&next()?)?;
                self.with_items(&columns, |rows, _| {
                    let row = rows
                        .get_mut(at)
                        .map(|slot| std::mem::replace(slot, Value::Moved));
                    trim(rows);
                    row
                })?
                .map_or_else(|| fault(format!("a read of row {at} past the table")), Ok)
            }
            TableOp::Write => {
                let columns = self.target(&next()?)?.field("columns")?;
                let at = index_of(&next()?)?;
                let row = self.in_declaration_order(next()?);
                self.with_items(&columns, |rows, _| {
                    if at >= rows.len() {
                        rows.resize(at + 1, Value::Moved);
                    }
                    rows[at] = row;
                })?;
                Ok(Value::Unit)
            }
            TableOp::Shift => {
                let columns = self.target(&next()?)?.field("columns")?;
                let source = index_of(&next()?)?;
                let target = index_of(&next()?)?;
                let count = index_of(&next()?)?;
                self.with_items(&columns, |rows, _| {
                    shift(rows, source, target, count);
                    trim(rows);
                })?;
                Ok(Value::Unit)
            }
            // The columns are one allocation however often they grow.
            TableOp::Resize | TableOp::TryResize => {
                let columns = self.target(&next()?)?.field("columns")?;
                let new = index_of(&next()?)?;
                let fallible = op == TableOp::TryResize;
                let range = self.caller.clone().unwrap_or(range);
                let mut buffer = self.with_items(&columns, |_, buffer| buffer.clone())?;
                if new > 0 && !self.allocate_buffer(&mut buffer, fallible, &range)? {
                    return Ok(Value::Bool(false));
                }
                self.with_items(&columns, |_, held| *held = buffer)?;
                Ok(if fallible {
                    Value::Bool(true)
                } else {
                    Value::Unit
                })
            }
            TableOp::Destroy => {
                let columns = self.target(&next()?)?.field("columns")?;
                let count = index_of(&next()?)?;
                let rows = self.with_items(&columns, |rows, _| {
                    let rest = rows.split_off(count.min(rows.len()));
                    std::mem::replace(rows, rest)
                })?;
                self.release_rows(rows)?;
                Ok(Value::Unit)
            }
            TableOp::CompareKey | TableOp::CompareRow => {
                let columns = self.target(&next()?)?.field("columns")?;
                let at = index_of(&next()?)?;
                let other = derived::settled(next()?)?;
                let row = self
                    .with_items(&columns, |rows, _| rows.get(at).cloned())?
                    .map_or_else(|| fault(format!("a key of row {at} past the table")), Ok)?;
                self.compare_key(row, other, op == TableOp::CompareRow, &range)
            }
            // A table with no row has no order to keep.
            TableOp::IsSorted => {
                let columns = self.target(&next()?)?.field("columns")?;
                let row = self.with_items(&columns, |rows, _| rows.first().cloned())?;
                let sorted = row.is_some_and(|row| !self.sort_key(&row).is_empty());
                Ok(Value::Bool(sorted))
            }
        }
    }

    /// The key columns of a row's type, in order (02 §07.02.06).
    fn sort_key(&self, row: &Value<'a>) -> Vec<String> {
        let Value::Record { ty, .. } = row else {
            return Vec::new();
        };
        self.index
            .type_declarations
            .get(ty)
            .and_then(|declaration| declaration.table.as_ref())
            .map(|options| {
                options
                    .sorted
                    .iter()
                    .map(|column| column.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `row`'s key columns against `other`: a whole row's (`whole`), or a
    /// key or a prefix of it, a tuple, or one column's value alone. Each
    /// column by its type's `cmp`; a NaN faults, as `f64.cmp`'s does.
    fn compare_key(
        &mut self,
        row: Value<'a>,
        other: Value<'a>,
        whole: bool,
        range: &SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let key = self.sort_key(&row);
        let Value::Record { fields, .. } = row else {
            return fault("a key of a row that is not a record");
        };
        let field = |fields: &[(String, Value<'a>)], name: &str| {
            fields
                .iter()
                .find(|(field, _)| field == name)
                .map(|(_, value)| value.clone())
        };
        let parts: Vec<(Value<'a>, Value<'a>)> = if whole {
            let Value::Record { fields: others, .. } = other else {
                return fault("a key of a row that is not a record");
            };
            key.iter()
                .filter_map(|name| Some((field(&fields, name)?, field(&others, name)?)))
                .collect()
        } else {
            let first = key.first().and_then(|name| field(&fields, name));
            let prefix = match other {
                Value::Tuple(parts) if !matches!(first, Some(Value::Tuple(_))) => {
                    parts.into_iter().map(|(_, part)| part).collect()
                }
                other => vec![other],
            };
            key.iter()
                .zip(prefix)
                .filter_map(|(name, part)| Some((field(&fields, name)?, part)))
                .collect()
        };
        for (mine, theirs) in parts {
            match self.derived_order(mine, theirs, false, range)? {
                Some(std::cmp::Ordering::Equal) => {}
                Some(order) => return self.unit_variant("Ordering", ordering_name(order)),
                None => return fault("a sorted table's key column holds NaN, which has no order"),
            }
        }
        self.unit_variant("Ordering", "Equal")
    }

    /// A `RawHandles` operation: a table's handle bookkeeping (02 §07.02).
    fn raw_handles(&mut self, op: HandlesOp, values: Vec<Value<'a>>) -> Eval<'a, Value<'a>> {
        let mut values = values.into_iter();
        let mut next = || {
            values.next().map_or_else(
                || fault("a `RawHandles` operation is missing an argument"),
                Ok,
            )
        };
        match op {
            HandlesOp::Empty => Ok(Value::Handles(Handles::default())),
            HandlesOp::Push => {
                let place = self.target(&next()?)?;
                self.with_handles(&place, Handles::push)?;
                Ok(Value::Unit)
            }
            HandlesOp::Issue => {
                let place = self.target(&next()?)?;
                let at = index_of(&next()?)?;
                let (slot, generation) = self.with_handles(&place, |handles| handles.insert(at))?;
                Ok(Value::Handle { slot, generation })
            }
            // A stale handle's row is past every row.
            HandlesOp::Find => {
                let place = self.target(&next()?)?;
                let (slot, generation) = handle_of(next()?)?;
                let row = self.with_handles(&place, |handles| handles.find(slot, generation))?;
                Ok(super::transform::usize_value(row.unwrap_or(usize::MAX)))
            }
            HandlesOp::InsertAt | HandlesOp::RemoveAt | HandlesOp::SwapRemoveAt => {
                let place = self.target(&next()?)?;
                let at = index_of(&next()?)?;
                self.with_handles(&place, |handles| match op {
                    HandlesOp::InsertAt => handles.insert_at(at),
                    HandlesOp::RemoveAt => handles.remove_at(at),
                    _ => handles.swap_remove_at(at),
                })?;
                Ok(Value::Unit)
            }
            HandlesOp::Permute => {
                let place = self.target(&next()?)?;
                let order = self.target(&next()?)?;
                let order = self.with_items(&order, |items, _| {
                    items.iter().map(index_of).collect::<Eval<'a, Vec<usize>>>()
                })??;
                self.with_handles(&place, |handles| handles.permute(&order))?;
                Ok(Value::Unit)
            }
            HandlesOp::Clear => {
                let place = self.target(&next()?)?;
                self.with_handles(&place, Handles::clear)?;
                Ok(Value::Unit)
            }
        }
    }

    /// A `Table`, `Row` or `Handle` operation (02 §07.02). A row view is a
    /// reference to the row: the table's place and the row's index.
    fn table(
        &mut self,
        ty: &str,
        operation: &str,
        values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let mut values = values.into_iter();
        let mut next = || {
            values.next().map_or_else(
                || fault(format!("`{ty}.{operation}` is missing an argument")),
                Ok,
            )
        };
        match (ty, operation) {
            ("Table", "row" | "rowMut") => {
                let place = self.target(&next()?)?;
                let at = index_of(&next()?)?;
                let length = self.with_table(&place, |rows, _, _| rows.len())?;
                self.check_bounds(at, length, &range)?;
                Ok(Value::Ref(place.step(Step::Index(at))))
            }
            ("Handle", "eq") => {
                let left = handle_of(peek(&self.target(&next()?)?)?)?;
                let right = handle_of(peek(&self.target(&next()?)?)?)?;
                Ok(Value::Bool(left == right))
            }
            // The row's `clone` runs on the row in place: a view never
            // copies a complete record (02 §07.02).
            ("Row", "toOwned") => {
                let row = next()?;
                let Value::Record { ty, .. } = peek(&self.target(&row)?)? else {
                    return fault("`Row.toOwned` of another value");
                };
                // A record with no `clone` of its own has the derived one
                // (01 §05.04.07).
                if !self
                    .index
                    .methods
                    .contains_key(&(ty.clone(), "clone".to_owned()))
                {
                    if let Some(owned) = self.derived_call("clone", vec![row.clone()], range)? {
                        return Ok(owned);
                    }
                }
                let method = self.method(&ty, "clone")?;
                self.call_function(method.module, method.body, vec![row])
            }
            _ => unsupported(format!("`{ty}.{operation}`")),
        }
    }

    /// A row with its fields, and a flattened field's subfields, in
    /// declaration order: a table stores one column per field, so a row
    /// taken out of one is assembled in that order (02 §07.04).
    fn in_declaration_order(&self, row: Value<'a>) -> Value<'a> {
        let declared = self.row_fields(&row);
        let (mut fields, rebuild): (_, Box<dyn FnOnce(_) -> Value<'a>>) = match row {
            Value::Record { ty, fields } => {
                (fields, Box::new(|fields| Value::Record { ty, fields }))
            }
            Value::Variant {
                ty,
                variant,
                fields,
            } => (
                fields,
                Box::new(|fields| Value::Variant {
                    ty,
                    variant,
                    fields,
                }),
            ),
            row => return row,
        };
        fields.sort_by_key(|(name, _)| {
            declared
                .iter()
                .position(|field| field.name == *name)
                .unwrap_or(usize::MAX)
        });
        let fields = fields
            .into_iter()
            .map(|(name, value)| {
                let flattened = declared
                    .iter()
                    .any(|field| field.name == name && field.flatten);
                match flattened {
                    true => (name, self.in_declaration_order(value)),
                    false => (name, value),
                }
            })
            .collect();
        rebuild(fields)
    }

    /// Destroys a table's rows (02 §07.04): columns in reverse declaration
    /// order, a flattened field's subfield columns in its place, and within
    /// a column the rows in reverse index order.
    pub(super) fn release_rows(&mut self, mut rows: Vec<Value<'a>>) -> Eval<'a, ()> {
        let mut columns: Vec<Vec<&str>> = Vec::new();
        if let Some(fields) = rows.first().and_then(|row| row.fields()) {
            let declared = self.row_fields(&rows[0]);
            for field in declared {
                let flattened = fields.iter().find(|(name, _)| *name == field.name);
                match flattened {
                    Some((_, Value::Record { ty: inner, .. })) if field.flatten => {
                        for sub in self.record_fields(inner) {
                            columns.push(vec![&field.name, &sub.name]);
                        }
                    }
                    _ => columns.push(vec![&field.name]),
                }
            }
        }
        for column in columns.iter().rev() {
            for row in rows.iter_mut().rev() {
                let mut value = &mut *row;
                for name in column {
                    value = value
                        .fields_mut()
                        .and_then(|fields| fields.iter_mut().find(|(field, _)| field == name))
                        .map(|(_, value)| value)
                        .ok_or_else(|| Flow::Fault(format!("no column `{name}` in a row")))?;
                }
                let value = std::mem::replace(value, Value::Moved);
                self.release(value)?;
            }
        }
        // What no declared column named: nothing, for a checked program.
        for row in rows.into_iter().rev() {
            if let Value::Record { fields, .. } | Value::Variant { fields, .. } = row {
                for (_, field) in fields.into_iter().rev() {
                    self.release(field)?;
                }
            }
        }
        Ok(())
    }

    /// The declared fields of a row, in declaration order: a record's, or
    /// a variant's in a sub-table of a table of a union, an adopted
    /// schema's fields for a variant that adopts one.
    fn row_fields(&self, row: &Value<'a>) -> &'a [crate::ast::FieldDeclaration] {
        match row {
            Value::Record { ty, .. } => self.record_fields(ty),
            Value::Variant { ty, variant, .. } => {
                let Some(crate::ast::TypeDefinition::Union(variants)) = self
                    .index
                    .type_declarations
                    .get(ty)
                    .map(|declaration| &declaration.definition)
                else {
                    return &[];
                };
                match variants.iter().find(|declared| declared.name == *variant) {
                    Some(declared) => match &declared.fields {
                        Some(fields) => fields,
                        None => self.schema_fields(&ty.module, variant),
                    },
                    None => &[],
                }
            }
            _ => &[],
        }
    }

    /// The fields of the schema `name` in `module`, which a variant adopts.
    fn schema_fields(&self, module: &[String], name: &str) -> &'a [crate::ast::FieldDeclaration] {
        let key = SymbolKey {
            module: module.to_vec(),
            name: name.to_owned(),
            kind: crate::resolver::SymbolKind::Type,
        };
        match self
            .index
            .type_declarations
            .get(&key)
            .map(|declaration| &declaration.definition)
        {
            Some(crate::ast::TypeDefinition::Schema(fields)) => fields,
            _ => &[],
        }
    }

    /// The declared fields of the record `ty`, in declaration order.
    fn record_fields(&self, ty: &SymbolKey) -> &'a [crate::ast::FieldDeclaration] {
        match self
            .index
            .type_declarations
            .get(ty)
            .map(|declaration| &declaration.definition)
        {
            Some(crate::ast::TypeDefinition::Record(fields)) => fields,
            _ => &[],
        }
    }
}

/// The variant of `Ordering` that names `order`.
fn ordering_name(order: std::cmp::Ordering) -> &'static str {
    match order {
        std::cmp::Ordering::Less => "Less",
        std::cmp::Ordering::Equal => "Equal",
        std::cmp::Ordering::Greater => "Greater",
    }
}

/// `Array.filled(value)`: `value` copied to each element of the array type
/// `result` (02 §07.06.03).
pub(super) fn filled<'a>(
    value: Value<'a>,
    result: Option<&Type>,
    range: SourceRange,
) -> Eval<'a, Value<'a>> {
    let length = match result {
        Some(Type::Named(_, arguments)) => match arguments.get(1) {
            Some(Type::Length(length)) => *length as usize,
            _ => return unsupported("an `Array` whose length is a parameter"),
        },
        _ => return fault("`Array.filled` without its type"),
    };
    // The interpreter holds every element: a longer array is out of memory,
    // not a failure of the host.
    if length > MAX_ARRAY_LENGTH {
        return Err(Flow::Abort(Abort::OutOfMemory { range }));
    }
    Ok(Value::Seq {
        items: vec![value; length],
        buffer: Buffer::default(),
    })
}
