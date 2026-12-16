//! Statements, expressions, patterns and calls.

use super::*;
use crate::ast::{
    BinaryOperator, BindingMode, Expression, ExpressionKind, FieldPattern, Literal, Pattern,
    PatternKind, ReceiverMode, RecordInitializer, Statement, TypeDefinition, UnaryOperator,
    VariantForm, VariantPayload,
};
use crate::integer::Arithmetic;
use crate::source::Span;

mod assets;
mod cell;
mod clock;
pub(super) mod collections;
mod console;
mod convert;
mod derived;
mod files;
mod fused;
mod math;
mod net;
mod pointer;
mod process;
pub(super) mod sequence;
mod shared;
mod threads;
mod transform;

/// A copy of the value at `place`. A sub-slice reads as a `Seq` of its
/// elements, and so does a whole table column.
pub(super) fn peek<'a>(place: &Place<'a>) -> Eval<'a, Value<'a>> {
    let cell = place.slot.borrow();
    peek_in(&cell, &place.path)
}

fn peek_in<'a>(root: &Value<'a>, steps: &[Step<'a>]) -> Eval<'a, Value<'a>> {
    let mut value = root;
    for (at, step) in steps.iter().enumerate() {
        // A table's columns are the slots of its rows.
        if let (Step::Column(_), Value::Seq { items: rows, .. }) = (step, value) {
            if let Some(row) = row_first(&steps[at..]) {
                return peek_in(value, &row);
            }
            let end = column_end(steps, at);
            let items = rows
                .iter()
                .map(|row| peek_in(row, &steps[at..end]))
                .collect::<Eval<'a, Vec<_>>>()?;
            let column = Value::Seq {
                items,
                buffer: Buffer::default(),
            };
            return peek_in(&column, &steps[end..]);
        }
        if let (Step::Slice(start, end), Value::Seq { items, .. }) = (step, value) {
            let items = items
                .get(*start..*end)
                .ok_or_else(|| Flow::Fault(format!("no elements {start}..{end}")))?;
            return Ok(Value::Seq {
                items: items.to_vec(),
                buffer: Buffer::default(),
            });
        }
        value = match (step, value) {
            (Step::Field(index), value) => value
                .fields()
                .and_then(|fields| fields.get(*index))
                .map(|(_, value)| value),
            (Step::Column(name), value) => value
                .fields()
                .and_then(|fields| fields.iter().find(|(field, _)| field == name))
                .map(|(_, value)| value),
            (Step::Index(index), Value::Seq { items, .. }) => items.get(*index),
            // A `Vec`'s element, or a `Table`'s row, is a slot it holds.
            (Step::Index(index), held @ Value::Record { .. }) => {
                collections::record_elements(held).and_then(|items| items.get(*index))
            }
            _ => None,
        }
        .ok_or_else(|| Flow::Fault(format!("no {step:?} in `{value}`")))?;
    }
    Ok(value.clone())
}

/// Runs `f` on the value at `place`, which is not a sub-slice. A whole
/// table column is gathered into a `Seq` for `f` and scattered back.
/// What a method call needs of the receiver at `place` to find its
/// method: a record or variant without its fields, which a call on a
/// record that holds a `Vec` would otherwise copy each time; any other
/// value whole.
fn receiver_head<'a>(place: &Place<'a>) -> Eval<'a, Value<'a>> {
    let head = with_place(place, |value| match value {
        Value::Record { ty, .. } => Some(Value::Record {
            ty: ty.clone(),
            fields: Vec::new(),
        }),
        Value::Variant { ty, variant, .. } => Some(Value::Variant {
            ty: ty.clone(),
            variant: variant.clone(),
            fields: Vec::new(),
        }),
        _ => None,
    });
    match head {
        Ok(Some(head)) => Ok(head),
        _ => peek(place),
    }
}

pub(super) fn with_place<'a, R>(
    place: &Place<'a>,
    f: impl FnOnce(&mut Value<'a>) -> R,
) -> Eval<'a, R> {
    let mut cell = place.slot.borrow_mut();
    let mut f = Some(f);
    let mut result = None;
    with_in(&mut cell, &place.path, &mut |value| {
        if let Some(f) = f.take() {
            result = Some(f(value));
        }
    })?;
    result.map_or_else(|| fault("a place not reached"), Ok)
}

fn with_in<'a>(
    root: &mut Value<'a>,
    steps: &[Step<'a>],
    f: &mut dyn FnMut(&mut Value<'a>),
) -> Eval<'a, ()> {
    let mut value = root;
    for (at, step) in steps.iter().enumerate() {
        if matches!(step, Step::Column(_)) && matches!(value, Value::Seq { .. }) {
            if let Some(row) = row_first(&steps[at..]) {
                return with_in(value, &row, f);
            }
            if column_end(steps, at) != steps.len() {
                return fault("a part of a whole column");
            }
            let Value::Seq { items: rows, .. } = value else {
                unreachable!()
            };
            let fields = &steps[at..];
            let mut items = Vec::with_capacity(rows.len());
            for row in rows.iter_mut() {
                with_in(row, fields, &mut |element| {
                    items.push(std::mem::replace(element, Value::Moved));
                })?;
            }
            let mut column = Value::Seq {
                items,
                buffer: Buffer::default(),
            };
            f(&mut column);
            let Value::Seq { items, .. } = column else {
                return fault("a column replaced by another value");
            };
            if items.len() != rows.len() {
                return fault("a column whose length changed");
            }
            for (row, item) in rows.iter_mut().zip(items) {
                let mut item = Some(item);
                with_in(row, fields, &mut |element| {
                    if let Some(item) = item.take() {
                        *element = item;
                    }
                })?;
            }
            return Ok(());
        }
        value = match (step, value) {
            (Step::Field(index), value) => value
                .fields_mut()
                .and_then(|fields| fields.get_mut(*index))
                .map(|(_, value)| value),
            (Step::Column(name), value) => value
                .fields_mut()
                .and_then(|fields| fields.iter_mut().find(|(field, _)| field == name))
                .map(|(_, value)| value),
            (Step::Index(index), Value::Seq { items, .. }) => items.get_mut(*index),
            (Step::Index(index), held @ Value::Record { .. }) => {
                collections::record_elements_mut(held).and_then(|items| items.get_mut(*index))
            }
            _ => None,
        }
        .ok_or_else(|| Flow::Fault(format!("no {step:?} in a place")))?;
    }
    f(value);
    Ok(())
}

/// The end of the column steps that start at `at`: a column's name, and a
/// flattened column's subfield.
fn column_end(steps: &[Step], at: usize) -> usize {
    steps[at..]
        .iter()
        .position(|step| !matches!(step, Step::Column(_)))
        .map_or(steps.len(), |offset| at + offset)
}

/// The steps from a table's rows with the column element `f.g[i]…`
/// rewritten to the row's field `[i].f.g…`; `None` for a whole column,
/// which has no index.
fn row_first<'a>(steps: &[Step<'a>]) -> Option<Vec<Step<'a>>> {
    let end = column_end(steps, 0);
    if !matches!(steps.get(end), Some(Step::Index(_))) {
        return None;
    }
    let mut row = steps.to_vec();
    row[..=end].rotate_right(1);
    Some(row)
}

/// What a reference points at, or the cell a box owns.
fn pointee<'a>(value: &Value<'a>) -> Option<Place<'a>> {
    match value {
        Value::Ref(target) => Some(target.clone()),
        Value::Box { cell, .. } => Some(Place {
            slot: cell.clone(),
            path: Vec::new(),
        }),
        _ => None,
    }
}

/// The value an `Rc` shares or a `RefCell` guard borrows, or `None` for
/// any other value (02 §06.04): what the record's first field reaches. A
/// field or method the record has itself comes first: callers check it.
fn shared_pointee<'a>(value: &Value<'a>) -> Option<Place<'a>> {
    let Value::Record { ty, fields } = value else {
        return None;
    };
    crate::typecheck::read_through(ty)?;
    match fields.first() {
        Some((_, Value::Shared(block))) => Some(Place {
            slot: block.value.clone(),
            path: Vec::new(),
        }),
        Some((_, Value::Ref(place))) => Some(place.clone()),
        _ => None,
    }
}

/// What a reference, a box or an `Rc` reaches; for indexing and
/// iterating, where an `Rc` has nothing of its own.
fn followed<'a>(value: &Value<'a>) -> Option<Place<'a>> {
    pointee(value).or_else(|| shared_pointee(value))
}

/// Whether `value` is a record or union value with a field `name`.
fn has_field(value: &Value<'_>, name: &str) -> bool {
    value
        .fields()
        .is_some_and(|fields| fields.iter().any(|(field, _)| field == name))
}

/// What `base.name` reaches, by the value at `base`.
enum Part<'a> {
    /// `base` is a reference or a box: the field is behind it.
    Behind(Place<'a>),
    Table,
    /// `base` is a table's rows: the field names a column.
    Column,
    Field(Option<usize>),
}

fn unsupported<'a, T>(what: impl Into<String>) -> Eval<'a, T> {
    Err(Flow::Unsupported(what.into()))
}

fn fault<'a, T>(what: impl Into<String>) -> Eval<'a, T> {
    Err(Flow::Fault(what.into()))
}

/// How a pattern binding takes its value.
#[derive(Clone, Copy, PartialEq)]
enum Take {
    /// By value: moves unless the type is `Copy`.
    Value,
    /// `copy p`.
    Copied,
}

/// What a `{ ... }` expression builds.
enum Shape {
    Record(SymbolKey),
    Variant(SymbolKey, String),
}

impl<'a> Interpreter<'a> {
    // ----- frames and locals -------------------------------------------

    fn frame(&mut self) -> &mut Frame<'a> {
        self.frames
            .last_mut()
            .expect("a frame is open while evaluating")
    }

    fn module(&self) -> ModuleId {
        self.frames.last().map_or(ModuleId(0), |frame| frame.module)
    }

    /// Whether the code that runs is the prelude's.
    fn in_prelude(&self) -> bool {
        self.checked.resolved.modules[self.module().0 as usize]
            .module_path
            .first()
            .is_some_and(|name| name == crate::project::PRELUDE_MODULE)
    }

    fn key(&self, node: crate::ast::NodeId) -> NodeKey {
        NodeKey {
            module: self.module(),
            node,
        }
    }

    fn range(&self, span: Span) -> SourceRange {
        self.checked.resolved.modules[self.module().0 as usize]
            .source
            .range(span)
    }

    fn declare(&mut self, node: crate::ast::NodeId, value: Value<'a>) {
        let key = self.key(node);
        let new = slot(value);
        let frame = self.frame();
        frame.locals.insert(key, new.clone());
        frame
            .scopes
            .last_mut()
            .expect("a scope is open while declaring")
            .push(new);
    }

    fn local(&self, node: NodeKey) -> Eval<'a, Slot<'a>> {
        self.frames
            .last()
            .and_then(|frame| frame.locals.get(&node))
            .or_else(|| self.nested.get(&node))
            .cloned()
            .map_or_else(|| fault(format!("no local for {node:?}")), Ok)
    }

    /// Runs `f` in a new scope, then closes it. An abort closes nothing:
    /// there is no unwinding.
    fn scoped<T>(&mut self, f: impl FnOnce(&mut Self) -> Eval<'a, T>) -> Eval<'a, T> {
        self.frame().scopes.push(Vec::new());
        let result = f(self);
        let declared = self.frame().scopes.pop().unwrap_or_default();
        if !matches!(result, Err(Flow::Abort(_))) {
            self.close_scope(declared)?;
        }
        result
    }

    /// Ends the lifetimes of a scope's slots, last declared first.
    fn close_scope(&mut self, declared: Vec<Slot<'a>>) -> Eval<'a, ()> {
        for slot in declared.into_iter().rev() {
            let value = std::mem::replace(&mut *slot.borrow_mut(), Value::Moved);
            self.release(value)?;
        }
        Ok(())
    }

    /// Ends a value's lifetime (02 §06.05): a value whose type has a
    /// destructor is logged and its `drop` runs, then its fields are
    /// destroyed in reverse initialization order. A closure destroys what
    /// it moved in once its last copy goes, a partial application the
    /// arguments it holds. A `Moved` place has nothing left to destroy.
    fn release(&mut self, value: Value<'a>) -> Eval<'a, ()> {
        match value {
            // A table's rows go column by column (02 §07.02), then its
            // memory.
            // A table of a union: its sub-tables in reverse declaration
            // order (02 §07.01).
            Value::Record { ref ty, .. }
                if collections::is_table(ty) && collections::union_sub_tables(&value).is_some() =>
            {
                let Value::Record { fields, .. } = value else {
                    unreachable!()
                };
                for (_, sub_table) in fields.into_iter().rev() {
                    self.release(sub_table)?;
                }
            }
            Value::Record { ty, fields } if collections::is_table(&ty) => {
                for (name, field) in fields {
                    match field {
                        Value::Seq { items, buffer } if name == "columns" => {
                            self.release_rows(items)?;
                            self.free(&buffer);
                        }
                        _ => {}
                    }
                }
            }
            Value::Record { .. } | Value::Variant { .. } => {
                let ty = match &value {
                    Value::Record { ty, .. } | Value::Variant { ty, .. } => ty.clone(),
                    _ => unreachable!(),
                };
                // The prelude's own destructors (`Rc`'s) are not logged,
                // as a collection's destruction isn't.
                let logged = ty.module != [crate::project::PRELUDE_MODULE];
                let value = match self.index.methods.get(&(ty, "drop".to_owned())).copied() {
                    Some(method) => {
                        if logged {
                            self.destroyed.push(value.to_string());
                        }
                        let holder = slot(value);
                        let this = Value::Ref(Place {
                            slot: holder.clone(),
                            path: Vec::new(),
                        });
                        let result = self.call_function(method.module, method.body, vec![this])?;
                        self.release(result)?;
                        let value = std::mem::replace(&mut *holder.borrow_mut(), Value::Moved);
                        value
                    }
                    None => value,
                };
                if let Value::Record { fields, .. } | Value::Variant { fields, .. } = value {
                    for (_, field) in fields.into_iter().rev() {
                        self.release(field)?;
                    }
                }
            }
            Value::Sequence(lazy) => self.release_sequence(lazy)?,
            Value::Closure(closure) => {
                if let Ok(closure) = Rc::try_unwrap(closure) {
                    for owned in closure.owned.into_iter().rev() {
                        let value = std::mem::replace(&mut *owned.borrow_mut(), Value::Moved);
                        self.release(value)?;
                    }
                }
            }
            // A box destroys its value, then frees itself; one in an arena
            // frees nothing, the arena frees all of its own at once.
            Value::Box { cell, arena } => {
                let value = std::mem::replace(&mut *cell.borrow_mut(), Value::Moved);
                self.release(value)?;
                if arena.is_none() {
                    self.live -= 1;
                }
            }
            Value::Arena(own) => self.live -= own.get(),
            // Elements go last first.
            Value::Tuple(elements) => {
                for (_, element) in elements.into_iter().rev() {
                    self.release(element)?;
                }
            }
            // Elements go last first (02 §07.03), then the buffer.
            Value::Seq { items, buffer } => {
                for item in items.into_iter().rev() {
                    self.release(item)?;
                }
                self.free(&buffer);
            }
            Value::Text { buffer, .. } => self.free(&buffer),
            Value::Partial(callee, held) => {
                for value in held.into_iter().rev().flatten() {
                    self.release(value)?;
                }
                if let Ok(callee) = Rc::try_unwrap(callee) {
                    self.release(callee)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Ends `flow` after releasing the values evaluated so far that nothing
    /// owns yet, last first: a `try` that returns early in the middle of a
    /// call's arguments or a record's fields destroys what was built. An
    /// abort releases nothing.
    fn abandon<T>(&mut self, held: Vec<Value<'a>>, flow: Flow<'a>) -> Eval<'a, T> {
        if !matches!(flow, Flow::Abort(_)) {
            for value in held.into_iter().rev() {
                self.release(value)?;
            }
        }
        Err(flow)
    }

    /// Destroys the temporaries made since `mark`, last first, at the end
    /// of a statement, unless it aborted.
    fn finish<T>(&mut self, mark: usize, result: Eval<'a, T>) -> Eval<'a, T> {
        if !matches!(result, Err(Flow::Abort(_))) {
            let made = self.frame().temporaries.split_off(mark);
            for temporary in made.into_iter().rev() {
                let value = std::mem::replace(&mut *temporary.borrow_mut(), Value::Moved);
                self.release(value)?;
            }
        }
        result
    }

    fn is_copy(&self, node: NodeKey) -> bool {
        self.index.types.get(&node).is_some_and(|ty| {
            crate::typecheck::is_copy_type(ty, &self.checked.analysis.types.copy_types)
        })
    }

    /// Reads `place` as the value of `node`: a copy for a `Copy` type, a
    /// scalar or a reference, otherwise a move that leaves `Moved`.
    fn read(&self, place: &Place<'a>, node: NodeKey, take: Take) -> Eval<'a, Value<'a>> {
        let copy = take == Take::Copied || self.is_copy(node) || self.value_is_copy(&peek(place)?);
        let value = with_place(place, |value| {
            if copy {
                value.clone()
            } else {
                std::mem::replace(value, Value::Moved)
            }
        })?;
        if matches!(value, Value::Moved) {
            return fault(format!("read of a moved value at {node:?}"));
        }
        Ok(value)
    }

    /// Whether copying `value` can't duplicate an owner: a scalar, a
    /// reference, or a value of a `Copy` type all of whose fields are too.
    fn value_is_copy(&self, value: &Value<'a>) -> bool {
        let copy_types = &self.checked.analysis.types.copy_types;
        match value {
            Value::Record { ty, fields } | Value::Variant { ty, fields, .. } => {
                (copy_types.keys.contains(ty) || copy_types.generic.contains_key(ty))
                    && fields.iter().all(|(_, field)| self.value_is_copy(field))
            }
            Value::Tuple(elements) => elements
                .iter()
                .all(|(_, element)| self.value_is_copy(element)),
            other => other.is_plain(),
        }
    }

    /// Takes the value at `place`, or copies it when that duplicates no
    /// owner.
    fn take(&self, place: &Place<'a>) -> Eval<'a, Value<'a>> {
        let copy = self.value_is_copy(&peek(place)?);
        with_place(place, |value| {
            if copy {
                value.clone()
            } else {
                std::mem::replace(value, Value::Moved)
            }
        })
    }

    // ----- calls -------------------------------------------------------

    pub(super) fn call_function(
        &mut self,
        module: ModuleId,
        function: &'a Function,
        arguments: Vec<Value<'a>>,
    ) -> Eval<'a, Value<'a>> {
        let Some(body) = &function.body else {
            return unsupported(format!("`{}` has no body", function.name));
        };
        self.call_body(
            module,
            BTreeMap::new(),
            &function.parameters,
            body,
            arguments,
        )
    }

    fn call_body(
        &mut self,
        module: ModuleId,
        locals: BTreeMap<NodeKey, Slot<'a>>,
        parameters: &'a [Parameter],
        body: &'a Block,
        arguments: Vec<Value<'a>>,
    ) -> Eval<'a, Value<'a>> {
        if parameters.len() != arguments.len() {
            return fault("wrong number of arguments");
        }
        self.step()?;
        if self
            .depth
            .is_some_and(|depth| self.frames.len() >= depth as usize)
        {
            return Err(Flow::Limit(Limit::Depth));
        }
        // The caller's type arguments stay in scope (a nested function
        // or closure uses its parent's), with the call's own added.
        let mut subst = self
            .frames
            .last()
            .map(|frame| frame.subst.clone())
            .unwrap_or_default();
        if let Some(bindings) = self.bindings.take() {
            Rc::make_mut(&mut subst).extend(bindings);
        }
        self.frames.push(Frame {
            module,
            subst,
            locals,
            scopes: Vec::new(),
            temporaries: Vec::new(),
        });
        let result = self.scoped(|this| {
            let mut lent = Vec::new();
            for (parameter, argument) in parameters.iter().zip(arguments) {
                let argument = this.loaded_copy(module, parameter, argument)?;
                let argument = this.lent_value(module, parameter, argument, &mut lent);
                this.declare(parameter.id, argument);
            }
            let result = this.block(body);
            // A value lent for the call is the caller's, given away: it is
            // destroyed when the call ends.
            for held in lent {
                let value = std::mem::replace(&mut *held.borrow_mut(), Value::Moved);
                this.release(value)?;
            }
            result
        });
        self.frames.pop();
        match result {
            Err(Flow::Return(value)) => Ok(value),
            other => other,
        }
    }

    /// `argument` for a parameter that takes a `Copy` value: a function
    /// given where a bound reads the value through `&` is called with the
    /// reference, and the call loads it (02 §06.01.06 "Modes").
    fn loaded_copy(
        &self,
        module: ModuleId,
        parameter: &Parameter,
        argument: Value<'a>,
    ) -> Eval<'a, Value<'a>> {
        let Value::Ref(place) = &argument else {
            return Ok(argument);
        };
        if parameter.mode != crate::ast::ParameterMode::Read {
            return Ok(argument);
        }
        let key = NodeKey {
            module,
            node: parameter.id,
        };
        let types = &self.checked.analysis.types;
        match types.local_types.get(&key) {
            Some(
                Type::Reference { .. } | Type::Parameter { .. } | Type::Variable(_) | Type::Error,
            )
            | None => Ok(argument),
            // A row view is a reference to its row (02 §07.02).
            Some(Type::Named(key, _))
                if crate::typecheck::is_prelude_type(key, "Row")
                    || crate::typecheck::is_prelude_type(key, "RowMut") =>
            {
                Ok(argument)
            }
            Some(ty) if crate::typecheck::is_copy_type(ty, &types.copy_types) => peek(place),
            Some(_) => Ok(argument),
        }
    }

    /// `argument` for a parameter that reads its value through a view: a
    /// function given where a bound passes the value is called with the
    /// value, and the call lends it (03 §09.01 "Methods as values"). The
    /// value's slot goes on `lent`.
    fn lent_value(
        &self,
        module: ModuleId,
        parameter: &Parameter,
        argument: Value<'a>,
        lent: &mut Vec<Slot<'a>>,
    ) -> Value<'a> {
        // Only a value with parts is read through a place; a scalar or a
        // `str` is read as it is.
        let aggregate = matches!(
            argument,
            Value::Record { .. }
                | Value::Variant { .. }
                | Value::Seq { .. }
                | Value::Box { .. }
                | Value::Shared(_)
        );
        if !aggregate || parameter.mode != crate::ast::ParameterMode::Read {
            return argument;
        }
        let key = NodeKey {
            module,
            node: parameter.id,
        };
        match self.checked.analysis.types.local_types.get(&key) {
            Some(Type::Reference { mutable: false, .. }) => {
                let held = slot(argument);
                lent.push(held.clone());
                Value::Ref(Place {
                    slot: held,
                    path: Vec::new(),
                })
            }
            _ => argument,
        }
    }

    /// Calls `callee`, which the call owns: a closure is destroyed after
    /// it, with what it moved in once no copy of it is left.
    fn call_value(
        &mut self,
        callee: Value<'a>,
        arguments: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        self.call_callee(callee, arguments, range, true)
    }

    /// Calls `callee`; `owned` says whether the call destroys it, not when
    /// it is only borrowed.
    fn call_callee(
        &mut self,
        callee: Value<'a>,
        arguments: Vec<Value<'a>>,
        range: SourceRange,
        owned: bool,
    ) -> Eval<'a, Value<'a>> {
        // An abort inside the standard library reports the call in the
        // program that reached it; one in a destructor a drop ran reports
        // its own place (03 §09.05).
        let library = match &callee {
            Value::Function(module, _) => self.checked.resolved.modules[module.0 as usize]
                .module_path
                .first()
                .is_some_and(|name| name == crate::project::PRELUDE_MODULE),
            _ => false,
        };
        let at = (library && !is_prelude_path(&range.path)).then(|| range.clone());
        let result = self.call_callee_here(callee, arguments, range, owned);
        match (result, at) {
            (Err(Flow::Abort(mut abort)), Some(at)) if is_prelude_path(&abort.range().path) => {
                abort.set_range(at);
                Err(Flow::Abort(abort))
            }
            (result, _) => result,
        }
    }

    fn call_callee_here(
        &mut self,
        callee: Value<'a>,
        arguments: Vec<Value<'a>>,
        range: SourceRange,
        owned: bool,
    ) -> Eval<'a, Value<'a>> {
        match callee {
            Value::Function(module, function) => {
                let prelude = self.checked.resolved.modules[module.0 as usize]
                    .module_path
                    .first()
                    .is_some_and(|name| name == crate::project::PRELUDE_MODULE);
                if prelude && function.name == "panic" {
                    let message = match arguments.first() {
                        Some(Value::Str(text)) => text.to_string(),
                        _ => String::new(),
                    };
                    return Err(Flow::Abort(Abort::Panic { message, range }));
                }
                if prelude && function.name == "print" {
                    let message = match arguments.first() {
                        Some(message) => self.text_of(message)?,
                        None => return fault("`print` is missing its message"),
                    };
                    self.printed.push(message);
                    return Ok(Value::Unit);
                }
                self.call_function(module, function, arguments)
            }
            Value::Closure(closure) => {
                let locals = closure.captures.iter().cloned().collect();
                let result = self.call_body(
                    closure.module,
                    locals,
                    closure.parameters,
                    closure.body,
                    arguments,
                );
                if owned && !matches!(result, Err(Flow::Abort(_))) {
                    self.release(Value::Closure(closure))?;
                }
                result
            }
            Value::Builtin(name) => self.builtin_method(&name, arguments, range),
            Value::Operation(module, site) => self.operation_value(module, site, arguments, range),
            Value::Checked {
                module,
                function,
                ty,
                range,
            } => self.run_prelude_body((module, function), &ty, arguments, HashMap::new(), range),
            Value::Partial(inner, holes) => {
                let mut given = arguments.into_iter();
                let mut full = Vec::new();
                for hole in holes {
                    match hole {
                        Some(value) => full.push(value),
                        None => full.push(
                            given
                                .next()
                                .map_or_else(|| fault("too few arguments"), Ok)?,
                        ),
                    }
                }
                // A shared inner callee belongs to another copy of the
                // partial.
                match Rc::try_unwrap(inner) {
                    Ok(inner) => self.call_callee(inner, full, range, owned),
                    Err(shared) => self.call_callee((*shared).clone(), full, range, false),
                }
            }
            Value::Ref(place) => {
                let callee = peek(&place)?;
                self.call_callee(callee, arguments, range, false)
            }
            // A `Box<dyn Fn ...>` is called through its value and kept.
            Value::Box { cell, .. } => {
                let callee = cell.borrow().clone();
                self.call_callee(callee, arguments, range, false)
            }
            other => fault(format!("`{other}` is not callable")),
        }
    }

    /// Calls with each `None` a `$`: a partial application makes a closure.
    fn apply(
        &mut self,
        callee: Value<'a>,
        arguments: Vec<Option<Value<'a>>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        if arguments.iter().any(Option::is_none) {
            return Ok(Value::Partial(Rc::new(callee), arguments));
        }
        self.call_value(callee, arguments.into_iter().flatten().collect(), range)
    }

    /// A call's arguments after the `held` ones (a method's receiver), each
    /// `None` a `$` of a partial application. A `piped` value goes first,
    /// or into the stage's `$` if it has one: `x |> f(a, $)` is `f(a, x)`.
    fn arguments(
        &mut self,
        held: Vec<Value<'a>>,
        mut piped: Option<Value<'a>>,
        arguments: &'a [Expression],
    ) -> Eval<'a, Vec<Option<Value<'a>>>> {
        let fills_placeholder = arguments
            .iter()
            .any(|argument| matches!(argument.kind, ExpressionKind::Placeholder));
        let mut values: Vec<Option<Value<'a>>> = held.into_iter().map(Some).collect();
        if !fills_placeholder {
            values.extend(piped.take().map(Some));
        }
        for argument in arguments {
            values.push(match argument.kind {
                ExpressionKind::Placeholder => piped.take(),
                _ => match self.expression(argument) {
                    Ok(value) => Some(value),
                    Err(flow) => {
                        let mut built: Vec<Value<'a>> = values.into_iter().flatten().collect();
                        built.extend(piped);
                        return self.abandon(built, flow);
                    }
                },
            });
        }
        Ok(values)
    }

    /// The type a name expression names (`Option` in `Option.None`).
    fn named_type(&self, expression: &Expression) -> Option<SymbolKey> {
        let expression = match &expression.kind {
            ExpressionKind::Turbofish { value, .. } => value,
            _ => expression,
        };
        if !matches!(expression.kind, ExpressionKind::Name(_)) {
            return None;
        }
        match self.index.references.get(&self.key(expression.id)) {
            Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Type => Some(key.clone()),
            _ => None,
        }
    }

    /// The method `name` a value has: its type's (a builtin type's
    /// `impl Shape for i32` too), else a blanket impl's.
    fn method_for(&self, value: &Value<'a>, name: &str) -> Option<Method<'a>> {
        let owners: Vec<SymbolKey> = match value {
            Value::Record { ty, .. } | Value::Variant { ty, .. } => vec![ty.clone()],
            Value::Int(_, ty) => {
                let sign = if ty.signed { 'i' } else { 'u' };
                let size = if ty.signed { "isize" } else { "usize" };
                let mut names = vec![format!("{sign}{}", ty.bits)];
                if ty.bits == 64 {
                    names.push(size.to_owned());
                }
                names.into_iter().map(builtin_key).collect()
            }
            Value::Float(_, bits) => vec![builtin_key(format!("f{bits}"))],
            Value::Bool(_) => vec![builtin_key("bool".to_owned())],
            Value::Char(_) => vec![builtin_key("char".to_owned())],
            // `impl Text for &str`: the impl's target is `str` behind a
            // reference, and the value is the text.
            Value::Str(_) => vec![builtin_key("str".to_owned())],
            // A box's methods are the prelude's `impl … Box<T>` (02 §07.03).
            Value::Box { .. } => self.type_named("Box").into_iter().collect(),
            _ => Vec::new(),
        };
        owners
            .iter()
            .find_map(|owner| self.index.methods.get(&(owner.clone(), name.to_owned())))
            .or_else(|| {
                // A record, a union or a tuple without its own method has
                // the derived one, not a blanket impl's (01 §05.04.07).
                if derived::is_derived(value, name) {
                    return None;
                }
                let blanket = self.index.blankets.get(name)?;
                self.index.methods.get(&(blanket.clone(), name.to_owned()))
            })
            .copied()
    }

    /// The method `name` of the receiver's checked type, for a value
    /// that doesn't name its type (`impl Tally for &Slice<i32>`: a slice is
    /// a view of a collection).
    fn method_of_checked(&self, receiver: &Expression, name: &str) -> Option<Method<'a>> {
        let Some(Type::Named(key, _)) = self.receiver_type(receiver) else {
            return None;
        };
        self.index.methods.get(&(key, name.to_owned())).copied()
    }

    /// The receiver's checked type in this frame, without references.
    fn receiver_type(&self, receiver: &Expression) -> Option<Type> {
        let checked = self.index.types.get(&self.key(receiver.id))?;
        let subst = self
            .frames
            .last()
            .map(|frame| frame.subst.clone())
            .unwrap_or_default();
        let mut receiver_type = self.checked.analysis.types.instantiate(checked, &subst);
        while let Type::Reference { target, .. } = receiver_type {
            receiver_type = *target;
        }
        Some(receiver_type)
    }

    /// Of the impls of `value`'s type that have a method `name`, the one
    /// whose target the receiver's checked type matches and whose trait
    /// arguments the call's do; `method` when only one impl
    /// has it.
    fn overload(
        &self,
        method: Method<'a>,
        callee: &Expression,
        receiver: &Expression,
        value: &Value<'a>,
        name: &str,
    ) -> Method<'a> {
        let (Value::Record { ty, .. } | Value::Variant { ty, .. }) = value else {
            return method;
        };
        let wanted = self
            .checked
            .analysis
            .types
            .method_calls
            .get(&self.key(callee.id))
            .map(|call| call.trait_arguments.as_slice());
        self.pick_overload(method, ty, receiver, name, wanted)
    }

    /// The method `name` an operator on a value of the user type `ty`
    /// calls: of `ty`'s impls, the one the checker picked for the
    /// operator at `site` (01 §05.04.02 "How an operator is resolved").
    fn operator_overload(
        &self,
        ty: &SymbolKey,
        site: &Expression,
        receiver: &Expression,
        name: &str,
    ) -> Eval<'a, Method<'a>> {
        let method = self.method(ty, name)?;
        let wanted = self
            .checked
            .analysis
            .types
            .operator_impls
            .get(&self.key(site.id))
            .map(Vec::as_slice);
        Ok(self.pick_overload(method, ty, receiver, name, wanted))
    }

    /// Of the impls of `ty` that have a method `name`, the one whose
    /// target the receiver's checked type matches and whose trait
    /// arguments are `wanted`, in this frame's type parameters; `method`
    /// when only one impl has it.
    fn pick_overload(
        &self,
        method: Method<'a>,
        ty: &SymbolKey,
        receiver: &Expression,
        name: &str,
        wanted: Option<&[Type]>,
    ) -> Method<'a> {
        let Some(candidates) = self.index.overloads.get(&(ty.clone(), name.to_owned())) else {
            return method;
        };
        let subst = self
            .frames
            .last()
            .map(|frame| frame.subst.clone())
            .unwrap_or_default();
        let types = &self.checked.analysis.types;
        let receiver_type = self.receiver_type(receiver);
        let wanted: Option<Vec<Type>> =
            wanted
                .filter(|arguments| !arguments.is_empty())
                .map(|arguments| {
                    arguments
                        .iter()
                        .map(|argument| types.instantiate(argument, &subst))
                        .collect()
                });
        candidates
            .iter()
            .find(|candidate| {
                crate::typecheck::generic_impls::impl_fits(
                    types,
                    candidate.target,
                    receiver_type.as_ref(),
                    wanted.as_deref(),
                )
            })
            .copied()
            .unwrap_or(method)
    }

    fn method(&self, ty: &SymbolKey, name: &str) -> Eval<'a, Method<'a>> {
        self.index
            .methods
            .get(&(ty.clone(), name.to_owned()))
            .copied()
            .map_or_else(|| unsupported(format!("method `{}.{name}`", ty.name)), Ok)
    }

    fn call(
        &mut self,
        call: &'a Expression,
        callee: &'a Expression,
        arguments: &'a [Expression],
        first: Option<Value<'a>>,
    ) -> Eval<'a, Value<'a>> {
        let range = self.range(call.span);
        let callee = match &callee.kind {
            ExpressionKind::Turbofish { value, .. } => value,
            _ => callee,
        };
        if let ([condition], None) = (arguments, &first) {
            if self.is_prelude_function(callee, "assert") {
                return self.assert(condition, range);
            }
        }
        if let ExpressionKind::Field { value: base, name } = &callee.kind {
            if crate::typecheck::conversions::is_number_conversion(name)
                && matches!(&base.kind, ExpressionKind::Name(ty) if crate::typecheck::is_number_type_name(ty))
                && !matches!(
                    self.index.references.get(&self.key(base.id)),
                    Some(ReferenceTarget::Local { .. })
                )
                && arguments.len() + usize::from(first.is_some()) == 1
            {
                let value = match (first, arguments.first()) {
                    (Some(value), _) => value,
                    (None, Some(argument)) => self.expression(argument)?,
                    (None, None) => return fault(format!("`{name}` is missing its number")),
                };
                return self.conversion(call, name, value);
            }
            // `T.fromLossy(n)` in a body generic over `T: Integer`, where
            // `T` is a number type in this call (01 §05.04.09).
            if crate::typecheck::conversions::is_number_conversion(name)
                && arguments.len() + usize::from(first.is_some()) == 1
                && self
                    .parameter_type(base)
                    .is_some_and(|ty| crate::typecheck::is_numeric(&ty))
            {
                let value = match (first, arguments.first()) {
                    (Some(value), _) => value,
                    (None, Some(argument)) => self.expression(argument)?,
                    (None, None) => return fault(format!("`{name}` is missing its number")),
                };
                return self.instance_conversion(call, name, value);
            }
            // `M.unit()` in a body generic over `M`: the type `M` stands
            // for in this call, a named type or a builtin one with its own
            // impl (`impl Arith for i64`).
            let parameter = self.parameter_type(base).and_then(|ty| match ty {
                Type::Named(ty, arguments) => Some((ty, arguments)),
                other => crate::typecheck::method_owner(&other).map(|ty| (ty, Vec::new())),
            });
            if let Some((ty, type_arguments)) = parameter {
                let method = self.method(&ty, name)?;
                let mut bindings = self.impl_bindings(&method, &ty, &type_arguments);
                bindings.extend(self.inherited_bindings(&method, name, &ty, &type_arguments));
                bindings.extend(self.call_bindings(callee));
                let arguments = self.arguments(Vec::new(), first, arguments)?;
                self.bindings = Some(bindings);
                let result = self.apply(
                    Value::Function(method.module, method.body),
                    arguments,
                    range,
                );
                self.bindings = None;
                return result;
            }
            if let Some(ty) = self.named_type(base) {
                if crate::typecheck::is_box(&ty) {
                    return self.allocate(name, first, arguments, range);
                }
                if ty.name == "Arena"
                    && ty.module == [crate::project::PRELUDE_MODULE]
                    && name == "new"
                {
                    return Ok(Value::Arena(Rc::new(Cell::new(0))));
                }
                if crate::typecheck::codes::REPR_FUNCTIONS.contains(&name.as_str())
                    && !self.index.methods.contains_key(&(ty.clone(), name.clone()))
                {
                    return self.repr_call(&ty, name, first, arguments);
                }
                if crate::typecheck::texts::TEXT_FUNCTIONS.contains(&name.as_str())
                    && !self.index.methods.contains_key(&(ty.clone(), name.clone()))
                {
                    return self.text_call(&ty, name, first, arguments);
                }
                if name == "of"
                    && first.is_none()
                    && (crate::typecheck::is_prelude_type(&ty, "Pointer")
                        || crate::typecheck::is_prelude_type(&ty, "PointerMut"))
                {
                    if let [argument] = arguments {
                        return self.pointer_of(argument);
                    }
                }
                let method = self.method(&ty, name)?;
                // The impl the checker picked, where several give `name`
                // (01 §05.04.04 "Choosing the impl").
                let wanted = self
                    .checked
                    .analysis
                    .types
                    .method_calls
                    .get(&self.key(callee.id))
                    .map(|call| call.trait_arguments.clone());
                let method = self.pick_overload(method, &ty, base, name, wanted.as_deref());
                let arguments = self.arguments(Vec::new(), first, arguments)?;
                // A collection operation runs here; a partial application
                // calls the prelude body, which comes back here.
                // A `Sequence` consumer written in Struck runs its body.
                let written =
                    ty.name == "Sequence" && !crate::project::is_placeholder_body(method.body);
                if collections::is_collection(&ty)
                    && !written
                    && arguments.iter().all(Option::is_some)
                {
                    let values = arguments.into_iter().flatten().collect();
                    return self.collection(call, &ty.name, name, values, range);
                }
                // An inherited default body runs with its trait's
                // parameters bound to this type (01 §05.04.01).
                let mut bindings = self.inherited_bindings(&method, name, &ty, &[]);
                bindings.extend(self.call_bindings(callee));
                self.bindings = (!bindings.is_empty()).then_some(bindings);
                let result = self.apply(
                    Value::Function(method.module, method.body),
                    arguments,
                    range,
                );
                self.bindings = None;
                return result;
            }
            if self
                .checked
                .analysis
                .types
                .method_calls
                .contains_key(&self.key(callee.id))
            {
                return self.method_call(callee, base, name, first, arguments, range);
            }
        }
        // Calling a local borrows it: an `Fn` closure can be called again.
        let function = match self.callee(callee) {
            Ok(function) => function,
            Err(flow) => return self.abandon(first.into_iter().collect(), flow),
        };
        let arguments = match self.arguments(Vec::new(), first, arguments) {
            Ok(arguments) => arguments,
            Err(flow) => return self.abandon(vec![function], flow),
        };
        let bindings = self.call_bindings(callee);
        self.bindings = (!bindings.is_empty()).then_some(bindings);
        let result = self.apply(function, arguments, range);
        self.bindings = None;
        result
    }

    /// The type a type parameter's name stands for in this call (`M` in
    /// `M.unit()`).
    fn parameter_type(&self, expression: &Expression) -> Option<Type> {
        let expression = match &expression.kind {
            ExpressionKind::Turbofish { value, .. } => value,
            _ => expression,
        };
        if !matches!(expression.kind, ExpressionKind::Name(_)) {
            return None;
        }
        match self.index.references.get(&self.key(expression.id)) {
            Some(ReferenceTarget::Local { node, .. }) => {
                self.frames.last()?.subst.get(node).cloned()
            }
            _ => None,
        }
    }

    /// The type arguments a use of a generic function gives its type
    /// parameters, in terms of this call's.
    pub(super) fn call_bindings(&self, callee: &Expression) -> HashMap<NodeKey, Type> {
        let Some(arguments) = self
            .checked
            .analysis
            .types
            .type_arguments
            .get(&self.key(callee.id))
        else {
            return HashMap::new();
        };
        let subst = self
            .frames
            .last()
            .map(|frame| frame.subst.clone())
            .unwrap_or_default();
        arguments
            .iter()
            .map(|(parameter, ty)| {
                (
                    *parameter,
                    self.checked.analysis.types.instantiate(ty, &subst),
                )
            })
            .collect()
    }

    /// The bindings of an inherited default body (01 §05.04.01): its
    /// trait's parameters, `Self` among them, as the impl for `ty` with
    /// `arguments` gives them. None for a method the impl writes.
    fn inherited_bindings(
        &self,
        method: &Method<'a>,
        name: &str,
        ty: &SymbolKey,
        arguments: &[Type],
    ) -> HashMap<NodeKey, Type> {
        let Some(inherited) = self
            .checked
            .analysis
            .types
            .inherited
            .get(&(method.target, name.to_owned()))
        else {
            return HashMap::new();
        };
        let impl_bindings = self.impl_bindings(method, ty, arguments);
        inherited
            .iter()
            .map(|(node, ty)| {
                (
                    *node,
                    self.checked.analysis.types.instantiate(ty, &impl_bindings),
                )
            })
            .collect()
    }

    /// What `method`'s impl's type parameters are for a call on `ty`
    /// with `arguments`: its target type pattern (`Twice<T>`) matched
    /// against them, or, without one, its parameters in order.
    fn impl_bindings(
        &self,
        method: &Method<'a>,
        ty: &SymbolKey,
        arguments: &[Type],
    ) -> HashMap<NodeKey, Type> {
        let module = &self.checked.resolved.modules[method.module.0 as usize];
        let mut bindings = HashMap::new();
        match self
            .checked
            .analysis
            .types
            .impl_patterns
            .get(&method.target)
        {
            Some((pattern, parameters)) => {
                crate::typecheck::generic_impls::match_pattern(
                    pattern,
                    &Type::Named(ty.clone(), arguments.to_vec()),
                    parameters,
                    &mut bindings,
                );
            }
            None => bindings.extend(
                method
                    .impl_parameters
                    .iter()
                    .map(|parameter| module.key(parameter.id))
                    .zip(arguments.iter().cloned()),
            ),
        }
        bindings
    }

    /// `Union.toRepr(value)` or `Union.tryFromRepr(code)` (06 §15.05 "Numeric codes").
    /// `Union.toText(value)` or `Union.tryFromText(text)` (06 §15.05.01
    /// "Text"): a string literal variant's value is its text.
    fn text_call(
        &mut self,
        ty: &SymbolKey,
        name: &str,
        first: Option<Value<'a>>,
        arguments: &'a [Expression],
    ) -> Eval<'a, Value<'a>> {
        let values = self.arguments(Vec::new(), first, arguments)?;
        let [Some(value)] = values.as_slice() else {
            return unsupported(format!("a partial application of `{}.{name}`", ty.name));
        };
        let Value::Str(text) = value else {
            return fault(format!("`{}.{name}` of `{value:?}`", ty.name));
        };
        if name == "toText" {
            return Ok(Value::Str(text.clone()));
        }
        let known = self
            .index
            .type_declarations
            .get(ty)
            .is_some_and(|declaration| {
                matches!(&declaration.definition, crate::ast::TypeDefinition::Union(variants)
                if crate::typecheck::texts::union_texts(variants)
                    .is_some_and(|texts| texts.contains(&&**text)))
            });
        let option = self.type_named("Option")?;
        Ok(if known {
            Value::Variant {
                ty: option,
                variant: "Some".to_owned(),
                fields: vec![("value".to_owned(), Value::Str(text.clone()))],
            }
        } else {
            Value::Variant {
                ty: option,
                variant: "None".to_owned(),
                fields: Vec::new(),
            }
        })
    }

    fn repr_call(
        &mut self,
        ty: &SymbolKey,
        name: &str,
        first: Option<Value<'a>>,
        arguments: &'a [Expression],
    ) -> Eval<'a, Value<'a>> {
        let values = self.arguments(Vec::new(), first, arguments)?;
        let Some(codes) = self.checked.analysis.types.union_codes.get(ty) else {
            return fault(format!("`{}.{name}` on a union without codes", ty.name));
        };
        let [Some(value)] = values.as_slice() else {
            return unsupported(format!("a partial application of `{}.{name}`", ty.name));
        };
        let literal = |variant: &str| {
            self.index.type_declarations.get(ty).is_some_and(|declaration| {
                matches!(&declaration.definition, crate::ast::TypeDefinition::Union(variants)
                    if variants.iter().any(|v| v.name == variant && v.form == crate::ast::VariantForm::Literal))
            })
        };
        if name == "toRepr" {
            let code = match value {
                Value::Int(code, _) => Some(*code),
                Value::Variant { variant, .. } => codes
                    .codes
                    .iter()
                    .find(|(name, _)| name == variant)
                    .map(|(_, code)| *code),
                _ => None,
            };
            let (Some(code), Some(int)) = (code, IntType::of(&codes.repr)) else {
                return fault(format!("`{}.toRepr` of `{value:?}`", ty.name));
            };
            return Ok(Value::Int(code, int));
        }
        let Value::Int(code, _) = value else {
            return fault(format!("`{}.tryFromRepr` of `{value:?}`", ty.name));
        };
        let found = codes.codes.iter().find(|(_, known)| known == code);
        let option = self.type_named("Option")?;
        Ok(match found {
            Some((variant, code)) => Value::Variant {
                ty: option,
                variant: "Some".to_owned(),
                fields: vec![(
                    "value".to_owned(),
                    if literal(variant) {
                        Value::Int(*code, IntType::I32)
                    } else {
                        Value::Variant {
                            ty: ty.clone(),
                            variant: variant.clone(),
                            fields: Vec::new(),
                        }
                    },
                )],
            },
            None => Value::Variant {
                ty: option,
                variant: "None".to_owned(),
                fields: Vec::new(),
            },
        })
    }

    /// Whether one more allocation is past the budget; the first time,
    /// how far the run got is kept ([`super::Run::short_of_memory`]).
    pub(super) fn budget_full(&mut self) -> bool {
        let full = self.budget.is_some_and(|budget| self.live >= budget);
        if full && self.short_of_memory.is_none() {
            self.short_of_memory = Some((self.printed.len(), self.destroyed.len()));
        }
        full
    }

    /// A box constructor (02 §07.06): `Box.new(value)`, `Box.newIn(value,
    /// &arena)`, and their `try` forms, which give the value back in an
    /// `AllocError` past the budget where the others abort.
    fn allocate(
        &mut self,
        name: &str,
        first: Option<Value<'a>>,
        arguments: &'a [Expression],
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let values = self.arguments(Vec::new(), first, arguments)?;
        if values.iter().any(Option::is_none) {
            return unsupported("a partial application of a box constructor");
        }
        self.allocate_values(name, values.into_iter().flatten().collect(), range)
    }

    /// `Box.name` called with `values`: the value, then the allocator of
    /// an `In` form.
    fn allocate_values(
        &mut self,
        name: &str,
        values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let mut values = values.into_iter();
        let (Some(value), allocator) = (values.next(), values.next()) else {
            return fault(format!("`Box.{name}` without a value"));
        };
        let arena = match allocator.map(|allocator| match allocator {
            Value::Ref(place) => peek(&place),
            other => Ok(other),
        }) {
            Some(Ok(Value::Arena(own))) => Some(own),
            None => None,
            Some(other) => return fault(format!("`Box.{name}` in `{:?}`", other.ok())),
        };
        let fallible = name.starts_with("try");
        if self.budget_full() {
            if !fallible {
                return Err(Flow::Abort(Abort::OutOfMemory { range }));
            }
            let error = Value::Record {
                ty: self.type_named("AllocError")?,
                fields: vec![("value".to_owned(), value)],
            };
            return Ok(Value::Variant {
                ty: self.type_named("Result")?,
                variant: "Err".to_owned(),
                fields: vec![("error".to_owned(), error)],
            });
        }
        self.live += 1;
        if let Some(own) = &arena {
            own.set(own.get() + 1);
        }
        let boxed = Value::Box {
            cell: slot(value),
            arena,
        };
        if !fallible {
            return Ok(boxed);
        }
        Ok(Value::Variant {
            ty: self.type_named("Result")?,
            variant: "Ok".to_owned(),
            fields: vec![("value".to_owned(), boxed)],
        })
    }

    /// The value a call calls.
    fn callee(&mut self, callee: &'a Expression) -> Eval<'a, Value<'a>> {
        Ok(match self.place(callee)? {
            // A partial that holds an owned argument is called once: the
            // call takes it, so the argument has one owner.
            Some(place) => match peek(&place)? {
                Value::Partial(_, held)
                    if held
                        .iter()
                        .flatten()
                        .any(|value| !self.value_is_copy(value)) =>
                {
                    with_place(&place, |value| std::mem::replace(value, Value::Moved))?
                }
                value => value,
            },
            None => self.expression(callee)?,
        })
    }

    /// `receiver.name(arguments)`, dispatched on the receiver's value.
    fn method_call(
        &mut self,
        callee: &Expression,
        receiver: &'a Expression,
        name: &str,
        first: Option<Value<'a>>,
        arguments: &'a [Expression],
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let mut place = match self.place_or_temporary(receiver) {
            Ok(place) => place,
            Err(flow) => return self.abandon(first.into_iter().collect(), flow),
        };
        // A `String` read as its text for a `this` method of `str`
        // (02 §07.06.15).
        if self
            .checked
            .analysis
            .types
            .text_receivers
            .contains(&self.key(receiver.id))
        {
            let text = self.text_of(&Value::Ref(place))?;
            place = Place {
                slot: slot(Value::Str(text.into())),
                path: Vec::new(),
            };
        }
        // Auto-dereference to the value the method runs on.
        let mut value = receiver_head(&place)?;
        while let Some(target) = pointee(&value).or_else(|| {
            with_place(&place, |whole| shared_pointee(whole))
                .ok()
                .flatten()
                .filter(|_| self.method_for(&value, name).is_none())
        }) {
            value = receiver_head(&target)?;
            place = target;
        }
        // A `str` parameter given a `String` holds the `String`: a method
        // `String` lacks is `str`'s, on its text (02 §07.06.15).
        if matches!(&value, Value::Record { ty, .. } if crate::typecheck::is_prelude_type(ty, "String"))
            && self.method_for(&value, name).is_none()
            && self.method_for(&Value::Str("".into()), name).is_some()
        {
            let text = self.text_of(&Value::Ref(place))?;
            value = Value::Str(text.clone().into());
            place = Place {
                slot: slot(Value::Str(text.into())),
                path: Vec::new(),
            };
        }
        // The receiver type's impl (a builtin type's too), else a blanket
        // impl's, else a scalar's built-in method.
        let user = self
            .method_for(&value, name)
            .or_else(|| self.method_of_checked(receiver, name))
            .map(|method| self.overload(method, callee, receiver, &value, name));
        let named = matches!(value, Value::Record { .. } | Value::Variant { .. });
        // A scalar's `this` is the scalar itself, as the checker types it.
        let scalar = matches!(
            value,
            Value::Int(..) | Value::Float(..) | Value::Bool(_) | Value::Char(_)
        );
        if user.is_none() && !named {
            let given = self.arguments(Vec::new(), first, arguments)?;
            if given.iter().any(Option::is_none) {
                // `n.wrappingAdd($)`: a partial application of the method,
                // holding the scalar.
                let holes = std::iter::once(Some(value)).chain(given).collect();
                return Ok(Value::Partial(
                    Rc::new(Value::Builtin(name.to_owned())),
                    holes,
                ));
            }
            let mut values = vec![value];
            values.extend(given.into_iter().flatten());
            return self.builtin_method(name, values, range);
        }
        // The inspected copy must not outlive this: a closure inside it
        // would keep a share of what `release` destroys.
        drop(value);
        let Some(method) = user else {
            // A record's or a union's derived method (01 §05.04.07).
            let this = Value::Ref(place);
            let values = self.arguments(vec![this], first, arguments)?;
            let values = values.into_iter().flatten().collect();
            return match self.derived_call(name, values, range)? {
                Some(result) => Ok(result),
                None => unsupported(format!("method `{name}`")),
            };
        };
        let mode = method
            .signature
            .and_then(Function::declared_receiver)
            .or_else(|| method.body.declared_receiver())
            .unwrap_or(ReceiverMode::Shared);
        let this = match mode {
            ReceiverMode::Shared if scalar => peek(&place)?,
            ReceiverMode::Shared | ReceiverMode::Mutable => Value::Ref(place),
            ReceiverMode::Consume => self.take(&place)?,
        };
        let values = self.arguments(vec![this], first, arguments)?;
        // A generic method's frame binds the call's type arguments, and an
        // inherited body its trait's parameters as the impl gives them.
        let mut bindings = self.call_bindings(callee);
        if let Some(Type::Named(ty, type_arguments)) = self.receiver_type(receiver) {
            bindings.extend(self.inherited_bindings(&method, name, &ty, &type_arguments));
        }
        self.bindings = (!bindings.is_empty()).then_some(bindings);
        let result = self.apply(Value::Function(method.module, method.body), values, range);
        self.bindings = None;
        result
    }

    /// A method of a scalar: the integer arithmetic traits, `cmp`, `eq`.
    fn builtin_method(
        &mut self,
        name: &str,
        values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        // A tuple's derived method (01 §05.04.07).
        if matches!(values.first(), Some(Value::Tuple(_))) {
            if let Some(result) = self.derived_call(name, values.clone(), range)? {
                return Ok(result);
            }
        }
        let values: Vec<Value<'a>> = values
            .into_iter()
            .map(|value| match value {
                Value::Ref(place) => peek(&place),
                other => Ok(other),
            })
            .collect::<Eval<'a, _>>()?;
        match (name, values.as_slice()) {
            ("cmp", [left, right]) => {
                let Some(ordering) = total_compare(left, right)? else {
                    return fault("`cmp` of unordered values");
                };
                let name = match ordering {
                    std::cmp::Ordering::Less => "Less",
                    std::cmp::Ordering::Equal => "Equal",
                    std::cmp::Ordering::Greater => "Greater",
                };
                self.unit_variant("Ordering", name)
            }
            ("eq", [left, right]) => Ok(Value::Bool(
                compare(left, right)? == Some(std::cmp::Ordering::Equal),
            )),
            ("clone", [value]) => Ok(value.clone()),
            (_, [Value::Int(a, ty), rest @ ..]) => {
                let b = match rest {
                    [Value::Int(b, _)] => Some(*b),
                    [] => None,
                    _ => return unsupported(format!("`{name}` on an integer")),
                };
                let ty = *ty;
                if let ("rotateLeft" | "rotateRight", Some(n)) = (name, b) {
                    return Ok(Value::Int(ty.rotate(*a, n, name == "rotateLeft"), ty));
                }
                let (operation, b) = match (name, b) {
                    ("wrappingNeg", None) => ("neg", 0),
                    ("checkedNeg", None) => {
                        return match ty.negate(*a) {
                            Some(value) => self.some(Value::Int(value, ty)),
                            None => self.unit_variant("Option", "None"),
                        };
                    }
                    (_, Some(b)) => (name, b),
                    _ => return unsupported(format!("`{name}` on an integer")),
                };
                let a = *a;
                if operation == "neg" || name.starts_with("wrapping") {
                    let low = match operation {
                        "neg" => a.wrapping_neg(),
                        "wrappingAdd" => a.wrapping_add(b),
                        "wrappingSub" => a.wrapping_sub(b),
                        "wrappingMul" => a.wrapping_mul(b),
                        _ => return unsupported(format!("`{name}` on an integer")),
                    };
                    return Ok(Value::Int(ty.wrap(low), ty));
                }
                let op = match operation {
                    "saturatingAdd" | "checkedAdd" => Arithmetic::Add,
                    "saturatingSub" | "checkedSub" => Arithmetic::Subtract,
                    "saturatingMul" | "checkedMul" => Arithmetic::Multiply,
                    "checkedDiv" => Arithmetic::Divide,
                    "checkedRem" => Arithmetic::Remainder,
                    _ => return unsupported(format!("`{name}` on an integer")),
                };
                if name.starts_with("saturating") {
                    return Ok(Value::Int(ty.saturating(op, a, b), ty));
                }
                match ty.checked(op, a, b) {
                    Some(value) => self.some(Value::Int(value, ty)),
                    None => self.unit_variant("Option", "None"),
                }
            }
            _ => {
                let _ = range;
                unsupported(format!("builtin method `{name}`"))
            }
        }
    }

    // ----- unions ------------------------------------------------------

    /// The type declared with `name`, preferring the current module's.
    fn type_named(&self, name: &str) -> Eval<'a, SymbolKey> {
        let module = &self.checked.resolved.modules[self.module().0 as usize].module_path;
        let mut found = self
            .index
            .type_declarations
            .keys()
            .filter(|key| key.name == name)
            .collect::<Vec<_>>();
        found.sort_by_key(|key| key.module != *module);
        found
            .first()
            .map(|key| (*key).clone())
            .map_or_else(|| fault(format!("no type `{name}`")), Ok)
    }

    fn unit_variant(&self, ty: &str, variant: &str) -> Eval<'a, Value<'a>> {
        Ok(Value::Variant {
            ty: self.type_named(ty)?,
            variant: variant.to_owned(),
            fields: Vec::new(),
        })
    }

    fn some(&self, value: Value<'a>) -> Eval<'a, Value<'a>> {
        Ok(Value::Variant {
            ty: self.type_named("Option")?,
            variant: "Some".to_owned(),
            fields: vec![("value".to_owned(), value)],
        })
    }

    fn has_variant(&self, ty: &SymbolKey, name: &str) -> bool {
        self.index
            .type_declarations
            .get(ty)
            .is_some_and(|declaration| {
                matches!(&declaration.definition, TypeDefinition::Union(variants)
                if variants.iter().any(|variant| variant.is_named() && variant.name == name))
            })
    }

    /// The union and variant a variant key (`Holder.Full`) names.
    fn split_variant(&self, key: &SymbolKey) -> Eval<'a, (SymbolKey, String)> {
        let Some((ty, variant)) = key.split_member() else {
            return fault(format!("`{}` is not a variant", key.name));
        };
        Ok((
            SymbolKey {
                module: key.module.clone(),
                name: ty.to_owned(),
                kind: SymbolKind::Type,
            },
            variant.to_owned(),
        ))
    }

    /// What `{ ... }` at `node` builds: a record, a named variant or an
    /// anonymous record variant chosen by its field names.
    fn shape(&self, node: NodeKey, names: &[&str]) -> Eval<'a, Shape> {
        match self.index.references.get(&node) {
            Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Variant => {
                let (ty, variant) = self.split_variant(key)?;
                return Ok(Shape::Variant(ty, variant));
            }
            Some(ReferenceTarget::Global(key)) => return Ok(Shape::Record(key.clone())),
            Some(ReferenceTarget::GlobalVariant(ty, variant)) => {
                return Ok(Shape::Variant(self.type_named(ty)?, variant.clone()));
            }
            _ => {}
        }
        let Some(Type::Named(key, _)) = self.index.types.get(&node) else {
            return unsupported("a record whose type is unknown");
        };
        if key.kind == SymbolKind::Variant {
            let (ty, variant) = self.split_variant(key)?;
            return Ok(Shape::Variant(ty, variant));
        }
        let Some(TypeDefinition::Union(variants)) = self
            .index
            .type_declarations
            .get(key)
            .map(|declaration| &declaration.definition)
        else {
            return Ok(Shape::Record(key.clone()));
        };
        let mut wanted = names.to_vec();
        wanted.sort_unstable();
        variants
            .iter()
            .find(|variant| {
                variant.form == VariantForm::AnonymousRecord
                    && variant.fields.as_ref().is_some_and(|fields| {
                        let mut have: Vec<&str> =
                            fields.iter().map(|field| field.name.as_str()).collect();
                        have.sort_unstable();
                        have == wanted
                    })
            })
            .map(|variant| Shape::Variant(key.clone(), variant.name.clone()))
            .map_or_else(|| fault("no anonymous variant with these fields"), Ok)
    }

    // ----- blocks and statements ----------------------------------------

    /// Takes one step of the run's limit (04 §11.01).
    fn step(&mut self) -> Eval<'a, ()> {
        match &mut self.steps_left {
            Some(0) => Err(Flow::Limit(Limit::Steps)),
            Some(left) => {
                *left -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn block(&mut self, block: &'a Block) -> Eval<'a, Value<'a>> {
        self.step()?;
        self.scoped(|this| {
            for statement in &block.statements {
                let mark = this.frame().temporaries.len();
                let result = this.step().and_then(|()| this.statement(statement));
                this.finish(mark, result)?;
            }
            let mark = this.frame().temporaries.len();
            let result = match &block.tail {
                Some(tail) => this.expression(tail),
                None => Ok(Value::Unit),
            };
            this.finish(mark, result)
        })
    }

    fn statement(&mut self, statement: &'a Statement) -> Eval<'a, ()> {
        match statement {
            Statement::Binding(binding) => {
                let value = match binding.mode {
                    BindingMode::Value => self.expression(&binding.value)?,
                    // A borrowing binding takes its temporary: it lives until
                    // the scope ends.
                    BindingMode::SharedBorrow | BindingMode::MutableBorrow => {
                        match self.place(&binding.value)? {
                            Some(place) => Value::Ref(place),
                            None => {
                                let value = self.expression(&binding.value)?;
                                let temporary = slot(value);
                                self.frame()
                                    .scopes
                                    .last_mut()
                                    .expect("a scope is open")
                                    .push(temporary.clone());
                                Value::Ref(Place {
                                    slot: temporary,
                                    path: Vec::new(),
                                })
                            }
                        }
                    }
                };
                self.declare(binding.id, value);
            }
            // The value moves into the pattern; what `_` ignores is
            // destroyed at the end of the statement.
            Statement::Destructure { pattern, value, .. } => {
                let value = self.expression(value)?;
                let holder = slot(value);
                let place = Place {
                    slot: holder.clone(),
                    path: Vec::new(),
                };
                self.bind(pattern, &place, Take::Value)?;
                let rest = std::mem::replace(&mut *holder.borrow_mut(), Value::Moved);
                self.release(rest)?;
            }
            Statement::Function(function) => {
                let module = self.module();
                self.declare(function.id, Value::Function(module, function));
                let key = self.key(function.id);
                self.nested
                    .insert(key, slot(Value::Function(module, function)));
            }
            Statement::Return { value, .. } => {
                let value = match value {
                    Some(value) => self.expression(value)?,
                    None => Value::Unit,
                };
                return Err(Flow::Return(value));
            }
            Statement::Assignment { target, value, .. } => {
                let value = self.expression(value)?;
                let Some(mut place) = self.place_for(target, true)? else {
                    return fault("assignment to a temporary");
                };
                // A `mut` parameter is a writable view whose type is the
                // value's: assigning it writes through (02 §06.01.06).
                let view = matches!(
                    self.index.types.get(&self.key(target.id)),
                    Some(Type::Reference { .. })
                );
                if !view && matches!(target.kind, ExpressionKind::Name(_)) {
                    while let Value::Ref(behind) = peek(&place)? {
                        place = behind;
                    }
                }
                let old = with_place(&place, |slot| std::mem::replace(slot, value))?;
                self.release(old)?;
            }
            Statement::CompoundAssignment {
                op, target, value, ..
            } => self.compound_assignment(*op, target, value)?,
            Statement::Expression { expression, .. } => {
                let value = self.expression(expression)?;
                self.release(value)?;
            }
            Statement::Unsafe { block, .. } => {
                let value = self.block(block)?;
                self.release(value)?;
            }
            Statement::If {
                condition,
                then_block,
                else_block,
                ..
            } => {
                let value = if self.condition(condition)? {
                    self.block(then_block)?
                } else if let Some(else_block) = else_block {
                    self.block(else_block)?
                } else {
                    Value::Unit
                };
                self.release(value)?;
            }
            Statement::While {
                condition, body, ..
            } => {
                while self.loop_condition(condition)? {
                    let value = self.block(body)?;
                    self.release(value)?;
                }
            }
            Statement::ForC(each) => self.scoped(|this| {
                let value = this.expression(&each.binding.value)?;
                this.declare(each.binding.id, value);
                while this.loop_condition(&each.condition)? {
                    let value = this.block(&each.body)?;
                    this.release(value)?;
                    match each.update_operator {
                        Some(op) => {
                            this.compound_assignment(op, &each.update_target, &each.update_value)?;
                        }
                        None => {
                            let value = this.expression(&each.update_value)?;
                            let Some(place) = this.place(&each.update_target)? else {
                                return fault("assignment to a temporary");
                            };
                            let old = with_place(&place, |slot| std::mem::replace(slot, value))?;
                            this.release(old)?;
                        }
                    }
                }
                Ok(())
            })?,
            Statement::ForEach {
                binding_id,
                iterable,
                body,
                parallel,
                ..
            } => {
                if *parallel && self.reverse_parallel {
                    self.for_each_reversed(*binding_id, iterable, body)?
                } else {
                    self.for_each(*binding_id, iterable, body)?
                }
            }
        }
        Ok(())
    }

    /// A loop's condition: its temporaries are destroyed each time it is
    /// tested.
    fn loop_condition(&mut self, condition: &'a Expression) -> Eval<'a, bool> {
        let mark = self.frame().temporaries.len();
        let result = self.condition(condition);
        self.finish(mark, result)
    }

    fn condition(&mut self, condition: &'a Expression) -> Eval<'a, bool> {
        match self.expression(condition)? {
            Value::Bool(value) => Ok(value),
            other => fault(format!("condition is `{other}`")),
        }
    }

    fn compound_assignment(
        &mut self,
        op: BinaryOperator,
        target: &'a Expression,
        value: &'a Expression,
    ) -> Eval<'a, ()> {
        let right = self.expression(value)?;
        let Some(place) = self.place_for(target, true)? else {
            return fault("assignment to a temporary");
        };
        let mut place = place;
        let mut left = peek(&place)?;
        while let Value::Ref(target) = left {
            left = peek(&target)?;
            place = target;
        }
        if let Value::Record { ty, .. } | Value::Variant { ty, .. } = &left {
            let Some(name) = op.trait_method(true) else {
                return fault("compound assignment operator");
            };
            let method = self.operator_overload(ty, target, target, name)?;
            let range = self.range(target.span);
            let result = self.call_value(
                Value::Function(method.module, method.body),
                vec![Value::Ref(place), right],
                range,
            )?;
            self.release(result)?;
            return Ok(());
        }
        let range = self.range(value.span);
        let result = self.arithmetic(op, left, right, range)?;
        with_place(&place, |slot| *slot = result)?;
        Ok(())
    }

    // ----- places ------------------------------------------------------

    /// The place an expression names, without evaluating anything that
    /// isn't a place: `None` for a temporary.
    fn place(&mut self, expression: &'a Expression) -> Eval<'a, Option<Place<'a>>> {
        self.place_for(expression, false)
    }

    /// [`Self::place`] of an assignment's target when `write` is set: an
    /// index on its path calls a user type's `indexMut`, not `index`, as
    /// the ownership pass reads it.
    fn place_for(
        &mut self,
        expression: &'a Expression,
        write: bool,
    ) -> Eval<'a, Option<Place<'a>>> {
        match &expression.kind {
            ExpressionKind::Name(_) => self.name_place(expression),
            ExpressionKind::Field { value, name } => self.field_place(value, name, write),
            ExpressionKind::Index { value, index } => {
                self.index_place(expression, value, index, write)
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                operand,
            } => {
                let Some(place) = self.place(operand)? else {
                    return Ok(None);
                };
                let value = peek(&place)?;
                match followed(&value) {
                    Some(target) => Ok(Some(target)),
                    // A scalar given where a view is read is read as it is.
                    None if is_scalar(&value) => Ok(Some(place)),
                    None => fault(format!("dereference of `{value}`")),
                }
            }
            _ => Ok(None),
        }
    }

    /// The slot of a local or a global value.
    fn name_place(&mut self, expression: &'a Expression) -> Eval<'a, Option<Place<'a>>> {
        match self.index.references.get(&self.key(expression.id)) {
            Some(ReferenceTarget::Local { node, .. }) => Ok(Some(Place {
                slot: self.local(*node)?,
                path: Vec::new(),
            })),
            Some(ReferenceTarget::Global(symbol)) if symbol.kind == SymbolKind::Value => {
                let symbol = symbol.clone();
                Ok(Some(Place {
                    slot: self.global_slot(&symbol)?,
                    path: Vec::new(),
                }))
            }
            _ => Ok(None),
        }
    }

    /// The place of `value.name`: a field found by its position, or a
    /// table's column.
    fn field_place(
        &mut self,
        value: &'a Expression,
        name: &'a str,
        write: bool,
    ) -> Eval<'a, Option<Place<'a>>> {
        if self.named_type(value).is_some() {
            return Ok(None);
        }
        // A value that is no place, such as the view a call returns, is
        // held in a temporary, so its field is read where it is.
        let mut base = match self.place_for(value, write)? {
            Some(place) => place,
            None => self.temporary(value)?,
        };
        // A flattened column's subfield (02 §07.02).
        if matches!(base.path.last(), Some(Step::Column(_))) {
            return Ok(Some(base.step(Step::Column(name))));
        }
        // Looked at in place: a copy would clone a whole table.
        loop {
            let part = with_place(&base, |value| match value {
                Value::Record { ty, .. }
                    if collections::is_table(ty)
                        && collections::union_sub_tables(value).is_none() =>
                {
                    Part::Table
                }
                Value::Seq { .. } => Part::Column,
                value => match pointee(value)
                    .or_else(|| shared_pointee(value).filter(|_| !has_field(value, name)))
                {
                    Some(target) => Part::Behind(target),
                    None => Part::Field(
                        value
                            .fields()
                            .and_then(|fields| fields.iter().position(|(field, _)| field == name)),
                    ),
                },
            })?;
            return match part {
                Part::Behind(target) => {
                    base = target;
                    continue;
                }
                // Outside `core`, `t.f` is a column of the table
                // `t`; inside, a field of its header (02 §07.02).
                Part::Table if !self.in_prelude() => {
                    Ok(Some(base.field("columns")?.step(Step::Column(name))))
                }
                Part::Table => base.field(name).map(Some),
                Part::Column => Ok(Some(base.step(Step::Column(name)))),
                Part::Field(Some(index)) => Ok(Some(base.step(Step::Field(index)))),
                Part::Field(None) => fault(format!("no field `{name}` in a place")),
            };
        }
    }

    /// The place of `value[index]`: an element, or what a user type's
    /// `index` or `indexMut` returns.
    fn index_place(
        &mut self,
        expression: &'a Expression,
        value: &'a Expression,
        index: &'a Expression,
        write: bool,
    ) -> Eval<'a, Option<Place<'a>>> {
        let mut base = match self.place_for(value, write)? {
            Some(place) => place,
            None => self.temporary(value)?,
        };
        // A sub-slice is no single value: it is never a user type.
        while let Some(target) = with_place(&base, |value| followed(value)).ok().flatten() {
            base = target;
        }
        let user = with_place(&base, |value| match value {
            // A `Vec` indexes its buffer: its `Index` impl is this.
            held if collections::record_elements(held).is_some() => None,
            text if collections::string_text(text).is_some() => None,
            Value::Record { ty, .. } | Value::Variant { ty, .. } => Some(ty.clone()),
            _ => None,
        })
        .ok()
        .flatten();
        let Some(ty) = user else {
            return self.element_place(base, index).map(Some);
        };
        // `g[i]` on a user type: `*g.index(i)` (01 §05.04).
        let name = if write { "indexMut" } else { "index" };
        let method = self.operator_overload(&ty, expression, value, name)?;
        let at = self.expression(index)?;
        let range = self.range(expression.span);
        match self.apply(
            Value::Function(method.module, method.body),
            vec![Some(Value::Ref(base)), Some(at)],
            range,
        )? {
            Value::Ref(place) => Ok(Some(place)),
            other => fault(format!("an `Index` impl returned `{other}`")),
        }
    }

    /// The place to borrow: a place, or a new temporary that lives until
    /// the end of the statement.
    fn place_or_temporary(&mut self, expression: &'a Expression) -> Eval<'a, Place<'a>> {
        if let Some(place) = self.place(expression)? {
            return Ok(place);
        }
        self.temporary(expression)
    }

    /// A new temporary holding the value of `expression`, which lives until
    /// the end of the statement.
    fn temporary(&mut self, expression: &'a Expression) -> Eval<'a, Place<'a>> {
        let value = self.expression(expression)?;
        let temporary = slot(value);
        self.frame().temporaries.push(temporary.clone());
        Ok(Place {
            slot: temporary,
            path: Vec::new(),
        })
    }

    // ----- expressions -------------------------------------------------

    pub(super) fn expression(&mut self, expression: &'a Expression) -> Eval<'a, Value<'a>> {
        let key = self.key(expression.id);
        if self.index.fused.contains(&key) {
            return self.fused_chain(expression);
        }
        match &expression.kind {
            ExpressionKind::Literal(literal) => self.literal(literal, key),
            ExpressionKind::Name(_) => self.name_value(key),
            ExpressionKind::Field { value, name } => self.field_value(expression, value, name, key),
            ExpressionKind::Unary { operator, operand } => {
                self.unary(*operator, operand, expression, key)
            }
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => self.binary(*operator, left, right, expression),
            ExpressionKind::Call { callee, arguments } => {
                self.call(expression, callee, arguments, None)
            }
            ExpressionKind::Index { .. } => {
                let place = self
                    .place(expression)?
                    .map_or_else(|| fault("an index without a place"), Ok)?;
                self.read(&place, key, Take::Value)
            }
            ExpressionKind::Range { start, end } => self.range_sequence(start, end),
            ExpressionKind::Record { fields, .. } => self.record(key, fields),
            ExpressionKind::Tuple(elements) => self.tuple(elements),
            ExpressionKind::ArrayLiteral(elements) => self.array_literal(elements),
            ExpressionKind::Lambda {
                parameters, body, ..
            } => self.lambda(key, parameters, body),
            ExpressionKind::If {
                condition,
                then_block,
                else_block,
            } => {
                if self.condition(condition)? {
                    self.block(then_block)
                } else {
                    self.block(else_block)
                }
            }
            ExpressionKind::Match { scrutinee, arms } => self.match_expression(scrutinee, arms),
            ExpressionKind::Placeholder => fault("`$` outside a call"),
            ExpressionKind::Is { value, pattern } => self.is_expression(value, pattern),
            ExpressionKind::Variant { .. } => fault("a cheap variant the checker didn't write out"),
            ExpressionKind::Turbofish { value, .. } => self.expression(value),
        }
    }

    /// The value a name reads: a local, a global or a unit variant.
    fn name_value(&mut self, key: NodeKey) -> Eval<'a, Value<'a>> {
        match self.index.references.get(&key) {
            Some(ReferenceTarget::Local { node, .. }) => {
                let place = Place {
                    slot: self.local(*node)?,
                    path: Vec::new(),
                };
                self.read(&place, key, Take::Value)
            }
            Some(ReferenceTarget::Global(symbol)) => self.global(symbol),
            Some(ReferenceTarget::GlobalVariant(ty, variant)) => self.unit_variant(ty, variant),
            None => fault("an unresolved name"),
        }
    }

    /// `value.name`: a variant or a method of a named type, else a field,
    /// read in place when `value` has one.
    /// Whether `value.name` names a number conversion (`i64.from`) or a
    /// box constructor (`Box.new`), which the checker types at the call.
    fn names_operation(&self, value: &'a Expression, name: &str) -> bool {
        let conversion = crate::typecheck::conversions::is_number_conversion(name)
            && matches!(&value.kind, ExpressionKind::Name(ty) if crate::typecheck::is_number_type_name(ty))
            && !matches!(
                self.index.references.get(&self.key(value.id)),
                Some(ReferenceTarget::Local { .. })
            );
        let site_typed = |ty: &SymbolKey| {
            crate::typecheck::is_box(ty) && crate::typecheck::is_box_constructor_name(name)
                || crate::typecheck::is_prelude_type(ty, "Array") && name == "filled"
                || crate::typecheck::is_prelude_type(ty, "Arena") && name == "new"
        };
        conversion || self.named_type(value).is_some_and(|ty| site_typed(&ty))
    }

    /// A call of the operation named as a value at `site` (03 §09.01
    /// rule 7).
    fn operation_value(
        &mut self,
        module: ModuleId,
        site: &'a Expression,
        arguments: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let ExpressionKind::Field { name, .. } = &site.kind else {
            return fault("an operation value names no operation");
        };
        if crate::typecheck::conversions::is_number_conversion(name) {
            let mut arguments = arguments.into_iter();
            let (Some(value), None) = (arguments.next(), arguments.next()) else {
                return fault(format!("`{name}` takes one number"));
            };
            return self.conversion_value(module, site, name, value);
        }
        if name == "new" && arguments.is_empty() {
            return Ok(Value::Arena(Rc::new(Cell::new(0))));
        }
        if name == "filled" {
            let result = match self.index.types.get(&NodeKey {
                module,
                node: site.id,
            }) {
                Some(Type::Function(_, result)) => Some((**result).clone()),
                _ => None,
            };
            let Some(value) = arguments.into_iter().next() else {
                return fault("`Array.filled` takes one value");
            };
            return collections::filled(value, result.as_ref(), range);
        }
        self.allocate_values(name, arguments, range)
    }

    fn field_value(
        &mut self,
        expression: &'a Expression,
        value: &'a Expression,
        name: &'a str,
        key: NodeKey,
    ) -> Eval<'a, Value<'a>> {
        if self.names_operation(value, name) {
            return Ok(Value::Operation(self.module(), expression));
        }
        if let Some(ty) = self.named_type(value) {
            if self.has_variant(&ty, name) {
                return Ok(Value::Variant {
                    ty,
                    variant: name.to_owned(),
                    fields: Vec::new(),
                });
            }
            let method = self.method(&ty, name)?;
            let wanted = self
                .checked
                .analysis
                .types
                .method_calls
                .get(&self.key(expression.id))
                .map(|call| call.trait_arguments.clone());
            let method = self.pick_overload(method, &ty, value, name, wanted.as_deref());
            let checked =
                crate::project::index_check(&ty.name, name) != crate::project::IndexCheck::None;
            if checked && crate::typecheck::is_prelude_type(&ty, &ty.name) {
                return Ok(Value::Checked {
                    module: method.module,
                    function: method.body,
                    ty: ty.name.clone(),
                    range: self.range(expression.span),
                });
            }
            return Ok(Value::Function(method.module, method.body));
        }
        // `S.area` in a body generic over `S` (03 §09.01): the method of the
        // type `S` stands for in this call.
        let parameter = self.parameter_type(value).and_then(|ty| match ty {
            Type::Named(ty, _) => Some(ty),
            other => crate::typecheck::method_owner(&other),
        });
        if let Some(ty) = parameter {
            let method = self.method(&ty, name)?;
            return Ok(Value::Function(method.module, method.body));
        }
        if let Some(place) = self.place(expression)? {
            return self.read(&place, key, Take::Value);
        }
        match self.expression(value)? {
            Value::Ref(place) => self.read(&place.field(name)?, key, Take::Value),
            // A temporary box is followed, then freed at the end of
            // the statement (02 §06.02).
            boxed @ Value::Box { .. } => {
                let place = pointee(&boxed).expect("a box has a cell");
                self.frame().temporaries.push(slot(boxed));
                self.read(&place.field(name)?, key, Take::Value)
            }
            // A temporary `Rc` is followed, then dropped at the end of
            // the statement (02 §06.04).
            shared if !has_field(&shared, name) && shared_pointee(&shared).is_some() => {
                let place = shared_pointee(&shared).expect("an `Rc` has a block");
                self.frame().temporaries.push(slot(shared));
                self.read(&place.field(name)?, key, Take::Value)
            }
            mut owner => {
                // A `Copy` field is copied and stays for the
                // temporary's destructor; another is moved out.
                let copy = self.is_copy(key);
                let found = owner.fields_mut().and_then(|fields| {
                    let index = fields.iter().position(|(field, _)| field == name)?;
                    let field = &mut fields[index].1;
                    Some(if copy || self.value_is_copy(field) {
                        field.clone()
                    } else {
                        std::mem::replace(field, Value::Moved)
                    })
                });
                let Some(found) = found else {
                    return fault(format!("no field `{name}` in `{owner}`"));
                };
                // The rest of the temporary lives to the end of the
                // statement.
                self.frame().temporaries.push(slot(owner));
                Ok(found)
            }
        }
    }

    /// `(a, b)`: its elements, left to right.
    fn tuple(&mut self, elements: &'a [Expression]) -> Eval<'a, Value<'a>> {
        let mut values = Vec::new();
        for element in elements {
            match self.expression(element) {
                Ok(value) => values.push(value),
                Err(flow) => return self.abandon(values, flow),
            }
        }
        Ok(Value::Tuple(
            values
                .into_iter()
                .enumerate()
                .map(|(index, value)| (index.to_string(), value))
                .collect(),
        ))
    }

    /// `[a, b, c]` (02 §07.03.01): the elements, evaluated left to right.
    fn array_literal(&mut self, elements: &'a [Expression]) -> Eval<'a, Value<'a>> {
        let mut items = Vec::new();
        for element in elements {
            match self.expression(element) {
                Ok(value) => items.push(value),
                Err(flow) => return self.abandon(items, flow),
            }
        }
        Ok(Value::Seq {
            items,
            buffer: Buffer::default(),
        })
    }

    /// A lambda's closure: each capture shared, copied or moved in as the
    /// checker decided.
    fn lambda(
        &mut self,
        key: NodeKey,
        parameters: &'a [Parameter],
        body: &'a Block,
    ) -> Eval<'a, Value<'a>> {
        let mut captures = Vec::new();
        let mut owned = Vec::new();
        for capture in self
            .checked
            .analysis
            .types
            .captures
            .get(&key)
            .into_iter()
            .flatten()
        {
            let shared = self.local(capture.declaration)?;
            let captured = match capture.kind {
                crate::resolver::CaptureKind::Borrow
                | crate::resolver::CaptureKind::BorrowMutable => shared,
                crate::resolver::CaptureKind::Copy => slot(shared.borrow().clone()),
                crate::resolver::CaptureKind::Move => slot(self.take(&Place {
                    slot: shared,
                    path: Vec::new(),
                })?),
            };
            if capture.kind == crate::resolver::CaptureKind::Move {
                owned.push(captured.clone());
            }
            captures.push((capture.declaration, captured));
        }
        Ok(Value::Closure(Rc::new(Closure {
            module: self.module(),
            parameters,
            body,
            captures,
            owned,
        })))
    }

    fn global(&mut self, symbol: &SymbolKey) -> Eval<'a, Value<'a>> {
        match symbol.kind {
            SymbolKind::Function => self
                .index
                .functions
                .get(symbol)
                .map(|(module, function)| Value::Function(*module, function))
                .map_or_else(|| unsupported(format!("function `{}`", symbol.name)), Ok),
            // The checker lets only a `Copy` global be read by value.
            SymbolKind::Value => Ok(self.global_slot(symbol)?.borrow().clone()),
            _ => unsupported(format!("`{}` as a value", symbol.name)),
        }
    }

    /// A global value's storage, evaluated on first use. A global is never
    /// destroyed.
    fn global_slot(&mut self, symbol: &SymbolKey) -> Eval<'a, Slot<'a>> {
        if let Some(stored) = self.global_values.get(symbol) {
            return Ok(stored.clone());
        }
        let Some((module, binding)) = self.index.globals.get(symbol).copied() else {
            return fault(format!("no value `{}`", symbol.name));
        };
        self.frames.push(Frame {
            module,
            subst: Rc::default(),
            locals: BTreeMap::new(),
            scopes: vec![Vec::new()],
            temporaries: Vec::new(),
        });
        let value = self.expression(&binding.value);
        let value = self.finish(0, value);
        self.frames.pop();
        let stored = slot(value?);
        self.global_values.insert(symbol.clone(), stored.clone());
        Ok(stored)
    }

    fn literal(&self, literal: &Literal, key: NodeKey) -> Eval<'a, Value<'a>> {
        let ty = self.index.types.get(&key).copied();
        Ok(match literal {
            Literal::Integer(text) => {
                let int = ty.and_then(IntType::of).unwrap_or(IntType::I32);
                // A pattern's literal keeps its sign in its text (`-1 => …`).
                let (negative, digits) = match text.strip_prefix('-') {
                    Some(digits) => (true, digits),
                    None => (false, text.as_str()),
                };
                let Some(value) = crate::integer::literal_value(digits) else {
                    return fault(format!("integer literal `{text}`"));
                };
                if let Some(Type::Float { bits }) = ty {
                    let value = value as f64;
                    Value::Float(if negative { -value } else { value }, *bits)
                } else {
                    // A `u128` from 2^127 is held as its bits (04 §11.02.06).
                    let value = value as i128;
                    Value::Int(if negative { -value } else { value }, int)
                }
            }
            Literal::Float(text) => {
                let bits = match ty {
                    Some(Type::Float { bits }) => *bits,
                    _ => 64,
                };
                let digits: String = text.chars().filter(|c| *c != '_').collect();
                let digits = digits.trim_end_matches("f32").trim_end_matches("f64");
                let value: f64 = digits
                    .parse()
                    .map_or_else(|_| fault(format!("float literal `{text}`")), Ok)?;
                Value::Float(round(value, bits), bits)
            }
            Literal::String(text) => Value::Str(Rc::from(text.as_str())),
            // The lexer decoded the literal's one character (06 §15.16).
            Literal::Character(text) => Value::Char(
                text.chars()
                    .next()
                    .map_or_else(|| fault("character literal"), Ok)?,
            ),
            Literal::Boolean(value) => Value::Bool(*value),
            Literal::Unit => Value::Unit,
        })
    }

    fn record(&mut self, key: NodeKey, fields: &'a [RecordInitializer]) -> Eval<'a, Value<'a>> {
        let names: Vec<&str> = fields
            .iter()
            .filter_map(|field| match field {
                RecordInitializer::Field { name, .. } => Some(name.as_str()),
                RecordInitializer::Update(_) => None,
            })
            .collect();
        let shape = self.shape(key, &names)?;
        let mut values = Vec::new();
        for field in fields {
            if let RecordInitializer::Field { name, value, .. } = field {
                match self.expression(value) {
                    Ok(value) => values.push((name.clone(), value)),
                    Err(flow) => {
                        let held = values.into_iter().map(|(_, value)| value).collect();
                        return self.abandon(held, flow);
                    }
                }
            }
        }
        for field in fields {
            let RecordInitializer::Update(base) = field else {
                continue;
            };
            // `...base` takes the fields not written, then destroys the
            // ones that were replaced, unless `base` is copied.
            let place = match self.place_or_temporary(base) {
                Ok(place) => place,
                Err(flow) => {
                    let held = values.into_iter().map(|(_, value)| value).collect();
                    return self.abandon(held, flow);
                }
            };
            let copied = self.value_is_copy(&peek(&place)?);
            let base_fields: Vec<String> = peek(&place)?
                .fields()
                .unwrap_or_default()
                .iter()
                .map(|(name, _)| name.clone())
                .collect();
            for (index, name) in base_fields.iter().enumerate() {
                if values.iter().any(|(written, _)| written == name) {
                    continue;
                }
                let value = self.take(&place.step(Step::Field(index)))?;
                values.push((name.clone(), value));
            }
            // In reverse of the base's initialization order; the taken
            // fields are `Moved` there already.
            if !copied {
                for index in (0..base_fields.len()).rev() {
                    let old = with_place(&place.step(Step::Field(index)), |slot| {
                        std::mem::replace(slot, Value::Moved)
                    });
                    if let Ok(old) = old {
                        self.release(old)?;
                    }
                }
            }
        }
        // Initializers run as written; the value keeps its fields in
        // declaration order (02 §06.05), which is how it displays and
        // the reverse of how its fields are destroyed.
        let declared = self.declared_fields(&shape);
        values.sort_by_key(|(name, _)| {
            declared
                .iter()
                .position(|field| field == name)
                .unwrap_or(usize::MAX)
        });
        Ok(match shape {
            Shape::Record(ty) => Value::Record { ty, fields: values },
            Shape::Variant(ty, variant) => Value::Variant {
                ty,
                variant,
                fields: values,
            },
        })
    }

    /// The field names of a record or variant, in declaration order.
    fn declared_fields(&self, shape: &Shape) -> Vec<String> {
        use crate::typecheck::ShapeBody;
        let (ty, variant) = match shape {
            Shape::Record(ty) => (ty, None),
            Shape::Variant(ty, variant) => (ty, Some(variant)),
        };
        let shapes = &self.checked.analysis.types.declared_shapes;
        let fields = match (shapes.get(ty).map(|shape| &shape.body), variant) {
            (Some(ShapeBody::Record(fields)), None) => Some(fields),
            (Some(ShapeBody::Union(variants)), Some(variant)) => variants
                .iter()
                .find(|(name, _)| name == variant)
                .and_then(|(_, fields)| fields.as_ref()),
            _ => None,
        };
        fields
            .map(|fields| fields.iter().map(|field| field.name.clone()).collect())
            .unwrap_or_default()
    }

    fn unary(
        &mut self,
        operator: UnaryOperator,
        operand: &'a Expression,
        expression: &'a Expression,
        key: NodeKey,
    ) -> Eval<'a, Value<'a>> {
        let range = self.range(expression.span);
        match operator {
            // A shared view of text held by value is the text: it can't
            // change, and the view outlives the place it was read from
            // (02 §06.01).
            UnaryOperator::BorrowShared => {
                let place = self.place_or_temporary(operand)?;
                match peek(&place)? {
                    text @ Value::Str(_) => Ok(text),
                    _ => Ok(Value::Ref(place)),
                }
            }
            UnaryOperator::BorrowMutable => Ok(Value::Ref(self.place_or_temporary(operand)?)),
            UnaryOperator::Dereference => {
                if let Some(place) = self.place(expression)? {
                    return self.read(&place, key, Take::Value);
                }
                match self.expression(operand)? {
                    Value::Ref(place) => self.read(&place, key, Take::Value),
                    boxed @ Value::Box { .. } => {
                        let place = pointee(&boxed).expect("a box has a cell");
                        self.frame().temporaries.push(slot(boxed));
                        self.read(&place, key, Take::Value)
                    }
                    shared if shared_pointee(&shared).is_some() => {
                        let place = shared_pointee(&shared).expect("an `Rc` has a block");
                        self.frame().temporaries.push(slot(shared));
                        self.read(&place, key, Take::Value)
                    }
                    scalar if is_scalar(&scalar) => Ok(scalar),
                    other => fault(format!("dereference of `{other}`")),
                }
            }
            // Replaced after type checking (02 §06.01.06).
            UnaryOperator::Mut | UnaryOperator::Move => fault("an argument mark".to_owned()),
            UnaryOperator::Try => {
                let value = self.expression(operand)?;
                let Value::Variant {
                    ty,
                    variant,
                    mut fields,
                } = value
                else {
                    return fault("`try` on a value that is not a union");
                };
                let payload = fields
                    .iter()
                    .position(|(name, _)| name == "value" || name == "error")
                    .map(|index| fields.remove(index).1);
                match (variant.as_str(), payload) {
                    ("Some" | "Ok", Some(value)) => Ok(value),
                    ("None", _) => Err(Flow::Return(Value::Variant {
                        ty,
                        variant,
                        fields: Vec::new(),
                    })),
                    ("Err", Some(error)) => Err(Flow::Return(Value::Variant {
                        ty,
                        variant,
                        fields: vec![("error".to_owned(), error)],
                    })),
                    _ => fault("`try` on an unexpected variant"),
                }
            }
            UnaryOperator::Positive => self.expression(operand),
            UnaryOperator::Not | UnaryOperator::Negative => {
                let value = through_borrowed_this(self.expression(operand)?)?;
                match (operator, value) {
                    (UnaryOperator::Not, Value::Bool(value)) => Ok(Value::Bool(!value)),
                    (UnaryOperator::Not, Value::Int(value, ty)) => {
                        Ok(Value::Int(ty.not(value), ty))
                    }
                    (UnaryOperator::Negative, Value::Int(value, ty)) => match ty.negate(value) {
                        Some(negated) => Ok(Value::Int(negated, ty)),
                        None => Err(Flow::Abort(Abort::Overflow { range })),
                    },
                    (UnaryOperator::Negative, Value::Float(value, bits)) => {
                        Ok(Value::Float(-value, bits))
                    }
                    (_, value @ (Value::Record { .. } | Value::Variant { .. })) => {
                        let name = if operator == UnaryOperator::Not {
                            "not"
                        } else {
                            "neg"
                        };
                        self.operator_method((expression, operand), name, vec![value], range)
                    }
                    (_, other) => fault(format!("`{operator:?}` on `{other}`")),
                }
            }
        }
    }

    /// Calls an operator trait's method on its first argument's type.
    /// `site` is the operator and `receiver` its first operand, for the
    /// impl the checker picked.
    fn operator_method(
        &mut self,
        (site, receiver): (&Expression, &Expression),
        name: &str,
        arguments: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let mut method = None;
        if let Some(first) = arguments.first() {
            let mut first = first.clone();
            while let Value::Ref(place) = first {
                first = peek(&place)?;
            }
            method = match &first {
                Value::Record { ty, .. } | Value::Variant { ty, .. } => {
                    self.operator_overload(ty, site, receiver, name).ok()
                }
                _ => None,
            }
            .or_else(|| self.method_for(&first, name));
        }
        let Some(method) = method else {
            return self.builtin_method(name, arguments, range);
        };
        self.call_value(
            Value::Function(method.module, method.body),
            arguments,
            range,
        )
    }

    /// An operand that is only looked at: a place is not moved.
    fn operand(&mut self, expression: &'a Expression) -> Eval<'a, Value<'a>> {
        let place = self.place_or_temporary(expression)?;
        peek(&place)
    }

    fn binary(
        &mut self,
        operator: BinaryOperator,
        left: &'a Expression,
        right: &'a Expression,
        expression: &'a Expression,
    ) -> Eval<'a, Value<'a>> {
        let range = self.range(expression.span);
        match operator {
            BinaryOperator::Pipeline => {
                let value = self.expression(left)?;
                match &right.kind {
                    ExpressionKind::Call { callee, arguments } => {
                        // The checker types the stage, not its call: an
                        // operation that reads its result type (`sum`)
                        // finds it on the call.
                        if let Some(ty) = self.index.types.get(&self.key(expression.id)).copied() {
                            let call = self.key(right.id);
                            self.index.types.entry(call).or_insert(ty);
                        }
                        self.call(right, callee, arguments, Some(value))
                    }
                    _ => {
                        let callee = match self.expression(right) {
                            Ok(callee) => callee,
                            Err(flow) => return self.abandon(vec![value], flow),
                        };
                        self.call_value(callee, vec![value], range)
                    }
                }
            }
            BinaryOperator::And | BinaryOperator::Or => {
                let first = self.condition(left)?;
                if first == (operator == BinaryOperator::Or) {
                    return Ok(Value::Bool(first));
                }
                Ok(Value::Bool(self.condition(right)?))
            }
            operator if is_comparison(operator) => {
                let a = self.operand(left)?;
                let b = self.operand(right)?;
                Ok(Value::Bool(self.comparison(operator, a, b, range)?))
            }
            _ => {
                let a = self.expression(left)?;
                let b = match self.expression(right) {
                    Ok(b) => b,
                    Err(flow) => return self.abandon(vec![a], flow),
                };
                let (a, b) = (through_borrowed_this(a)?, through_borrowed_this(b)?);
                if let Value::Record { .. } | Value::Variant { .. } = a {
                    let Some(name) = operator.trait_method(false) else {
                        return fault(format!("`{operator:?}` on a record"));
                    };
                    return self.operator_method((expression, left), name, vec![a, b], range);
                }
                self.arithmetic(operator, a, b, range)
            }
        }
    }

    /// Whether `a operator b` holds, for a comparison operator.
    fn comparison(
        &mut self,
        operator: BinaryOperator,
        a: Value<'a>,
        b: Value<'a>,
        range: SourceRange,
    ) -> Eval<'a, bool> {
        // `None` is unordered (NaN, two different variants): only `!=`
        // holds.
        let ordering = self.ordering(operator, a, b, range)?;
        Ok(match operator {
            BinaryOperator::NotEqual => ordering.is_none_or(|order| order.is_ne()),
            BinaryOperator::Equal => ordering.is_some_and(|order| order.is_eq()),
            BinaryOperator::Less => ordering.is_some_and(|order| order.is_lt()),
            BinaryOperator::LessEqual => ordering.is_some_and(|order| order.is_le()),
            BinaryOperator::Greater => ordering.is_some_and(|order| order.is_gt()),
            _ => ordering.is_some_and(|order| order.is_ge()),
        })
    }

    /// `assert(condition)` (05 §13.08): a comparison's sides are evaluated
    /// once and rendered before they are compared, so a false assert
    /// shows them.
    fn assert(&mut self, condition: &'a Expression, range: SourceRange) -> Eval<'a, Value<'a>> {
        let (holds, left, right) = match &condition.kind {
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } if is_comparison(*operator) => {
                let a = self.operand(left)?;
                let b = self.operand(right)?;
                let sides = (Some(a.to_string()), Some(b.to_string()));
                let operand_range = self.range(condition.span);
                (
                    self.comparison(*operator, a, b, operand_range)?,
                    sides.0,
                    sides.1,
                )
            }
            _ => (self.condition(condition)?, None, None),
        };
        if holds {
            return Ok(Value::Unit);
        }
        Err(Flow::Abort(Abort::Assert { left, right, range }))
    }

    /// Whether `callee` names the prelude function `name`.
    fn is_prelude_function(&self, callee: &Expression, name: &str) -> bool {
        matches!(
            self.index.references.get(&self.key(callee.id)),
            Some(ReferenceTarget::Global(key))
                if key.name == name && key.module == [crate::project::PRELUDE_MODULE]
        )
    }

    /// How two compared values order; a user type uses its `eq` or `cmp`.
    fn ordering(
        &mut self,
        operator: BinaryOperator,
        a: Value<'a>,
        b: Value<'a>,
        range: SourceRange,
    ) -> Eval<'a, Option<std::cmp::Ordering>> {
        let equality = matches!(operator, BinaryOperator::Equal | BinaryOperator::NotEqual);
        let ty = match &a {
            Value::Record { ty, .. } | Value::Variant { ty, .. } => ty.clone(),
            Value::Tuple(_) => return self.derived_order(a, b, equality, &range),
            _ => return compare(&a, &b),
        };
        let name = if equality { "eq" } else { "cmp" };
        let Ok(method) = self.method(&ty, name) else {
            // The derived `eq` or `cmp` (01 §05.04.07).
            return self.derived_order(a, b, equality, &range);
        };
        let arguments = vec![Value::Ref(Place {
            slot: slot(a),
            path: Vec::new(),
        })];
        let other = Value::Ref(Place {
            slot: slot(b),
            path: Vec::new(),
        });
        let result = self.call_value(
            Value::Function(method.module, method.body),
            arguments.into_iter().chain([other]).collect(),
            range,
        )?;
        match result {
            Value::Bool(true) => Ok(Some(std::cmp::Ordering::Equal)),
            Value::Bool(false) => Ok(None),
            Value::Variant { variant, .. } => Ok(Some(match variant.as_str() {
                "Less" => std::cmp::Ordering::Less,
                "Equal" => std::cmp::Ordering::Equal,
                _ => std::cmp::Ordering::Greater,
            })),
            other => fault(format!("`{name}` returned `{other}`")),
        }
    }

    fn arithmetic(
        &mut self,
        operator: BinaryOperator,
        a: Value<'a>,
        b: Value<'a>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        match (a, b) {
            (Value::Int(a, ty), Value::Int(b, _)) if bit_operation(operator).is_some() => {
                let op = bit_operation(operator).expect("checked");
                match ty.bits(op, a, b) {
                    Some(value) => Ok(Value::Int(value, ty)),
                    None => Err(Flow::Abort(Abort::Overflow { range })),
                }
            }
            (Value::Int(a, ty), Value::Int(b, _)) => {
                let divides =
                    matches!(operator, BinaryOperator::Divide | BinaryOperator::Remainder);
                if divides && b == 0 {
                    return Err(Flow::Abort(Abort::DivisionByZero { range }));
                }
                let op = match operator {
                    BinaryOperator::Add => Arithmetic::Add,
                    BinaryOperator::Subtract => Arithmetic::Subtract,
                    BinaryOperator::Multiply => Arithmetic::Multiply,
                    BinaryOperator::Divide => Arithmetic::Divide,
                    _ => Arithmetic::Remainder,
                };
                match ty.checked(op, a, b) {
                    Some(value) => Ok(Value::Int(value, ty)),
                    None => Err(Flow::Abort(Abort::Overflow { range })),
                }
            }
            (Value::Float(a, bits), Value::Float(b, _)) => {
                let value = match operator {
                    BinaryOperator::Add => a + b,
                    BinaryOperator::Subtract => a - b,
                    BinaryOperator::Multiply => a * b,
                    BinaryOperator::Divide => a / b,
                    _ => a % b,
                };
                Ok(Value::Float(round(value, bits), bits))
            }
            (a, b) => fault(format!("`{operator:?}` on `{a}` and `{b}`")),
        }
    }

    // ----- match -------------------------------------------------------

    fn match_expression(
        &mut self,
        scrutinee: &'a Expression,
        arms: &'a [crate::ast::MatchArm],
    ) -> Eval<'a, Value<'a>> {
        // A place is only inspected; an arm's bindings move out of it.
        // A temporary scrutinee is destroyed, all but what the arm moved
        // out, at the end of the statement.
        let place = self.place_or_temporary(scrutinee)?;
        let value = peek(&place)?;
        let mut chosen = None;
        for arm in arms {
            if !self.matches(&arm.pattern, &value) {
                continue;
            }
            if let Some(guard) = &arm.guard {
                if !self.guard_holds(&arm.pattern, guard, &place)? {
                    continue;
                }
            }
            chosen = Some(arm);
            break;
        }
        let Some(arm) = chosen else {
            return fault(format!("no arm matches `{value}`"));
        };
        // The inspected copy must not outlive the arm's bindings: a closure
        // inside it would keep a share of what they destroy.
        drop(value);
        self.scoped(|this| {
            this.bind(&arm.pattern, &place, Take::Value)?;
            this.block(&arm.block)
        })
    }

    /// Whether an arm's guard holds (06 §15.05 "Guards"). The guard only
    /// reads, so it sees copies of the bindings, which are forgotten after
    /// it: nothing moves out of the scrutinee before the arm is chosen.
    fn guard_holds(
        &mut self,
        pattern: &'a Pattern,
        guard: &'a Expression,
        place: &Place<'a>,
    ) -> Eval<'a, bool> {
        self.frame().scopes.push(Vec::new());
        let result = match self.bind(pattern, place, Take::Copied) {
            Ok(()) => self.expression(guard),
            Err(flow) => Err(flow),
        };
        self.frame().scopes.pop();
        match result? {
            Value::Bool(holds) => Ok(holds),
            other => fault(format!("a guard gave `{other}`")),
        }
    }

    /// `value is pattern` (01 §05.03 "`is` expressions"): its bindings are
    /// views, declared where the condition stands.
    fn is_expression(
        &mut self,
        value: &'a Expression,
        pattern: &'a Pattern,
    ) -> Eval<'a, Value<'a>> {
        let place = self.place_or_temporary(value)?;
        let inspected = peek(&place)?;
        if !self.matches(pattern, &inspected) {
            return Ok(Value::Bool(false));
        }
        drop(inspected);
        self.bind(pattern, &place, Take::Value)?;
        Ok(Value::Bool(true))
    }

    fn matches(&self, pattern: &Pattern, value: &Value<'a>) -> bool {
        let field = |fields: &[(String, Value<'a>)], name: &str| {
            fields
                .iter()
                .find(|(field, _)| field == name)
                .map(|(_, value)| value.clone())
        };
        let fields_match = |fields: &[(String, Value<'a>)], patterns: &[FieldPattern]| {
            patterns.iter().all(|pattern| match &pattern.pattern {
                Some(inner) => {
                    field(fields, &pattern.name).is_some_and(|value| self.matches(inner, &value))
                }
                None => true,
            })
        };
        match (&pattern.kind, value) {
            (_, Value::Ref(place)) if !matches!(pattern.kind, PatternKind::Reference { .. }) => {
                peek(place).is_ok_and(|value| self.matches(pattern, &value))
            }
            (
                PatternKind::Variant { path, payload },
                Value::Variant {
                    variant, fields, ..
                },
            ) => {
                path.last() == Some(variant)
                    && match payload {
                        VariantPayload::Record(patterns) => fields_match(fields, patterns),
                        _ => true,
                    }
            }
            (PatternKind::Variant { path, payload }, Value::Record { ty, fields }) => {
                path.last() == Some(&ty.name)
                    && match payload {
                        VariantPayload::Record(patterns) => fields_match(fields, patterns),
                        _ => true,
                    }
            }
            (PatternKind::Record(patterns), Value::Variant { fields, .. }) => {
                let mut have: Vec<&str> = fields.iter().map(|(name, _)| name.as_str()).collect();
                let mut want: Vec<&str> = patterns
                    .iter()
                    .map(|pattern| pattern.name.as_str())
                    .collect();
                have.sort_unstable();
                want.sort_unstable();
                have == want && fields_match(fields, patterns)
            }
            (PatternKind::Record(patterns), Value::Record { fields, .. }) => {
                fields_match(fields, patterns)
            }
            (PatternKind::Literal(literal), value) => {
                let key = NodeKey {
                    module: self.module(),
                    node: pattern.id,
                };
                self.literal(literal, key).is_ok_and(|literal| {
                    compare(&literal, value)
                        .is_ok_and(|order| order == Some(std::cmp::Ordering::Equal))
                })
            }
            (
                PatternKind::Binding { .. } | PatternKind::Ignore | PatternKind::Reference { .. },
                _,
            ) => true,
            (PatternKind::Move(inner) | PatternKind::Copy(inner), value) => {
                self.matches(inner, value)
            }
            (PatternKind::Or(alternatives), value) => alternatives
                .iter()
                .any(|alternative| self.matches(alternative, value)),
            (PatternKind::Tuple(patterns), Value::Tuple(elements)) => {
                patterns.len() == elements.len()
                    && patterns
                        .iter()
                        .zip(elements)
                        .all(|(pattern, (_, element))| self.matches(pattern, element))
            }
            _ => false,
        }
    }

    /// Declares a matched pattern's bindings, taking from `place`.
    fn bind(&mut self, pattern: &'a Pattern, place: &Place<'a>, take: Take) -> Eval<'a, ()> {
        let mut place = place.clone();
        if matches!(
            pattern.kind,
            PatternKind::Variant { .. } | PatternKind::Record(_)
        ) {
            while let Value::Ref(target) = peek(&place)? {
                place = target;
            }
        }
        match &pattern.kind {
            PatternKind::Variant { payload, .. } => match payload {
                VariantPayload::None => {}
                VariantPayload::Binding(_, node, _) => {
                    let value = self.read(&place, self.key(*node), take)?;
                    self.declare(*node, value);
                }
                VariantPayload::Record(fields) => self.bind_fields(fields, &place, take)?,
                VariantPayload::Positional(_) => {
                    return fault("a positional payload the checker didn't write out");
                }
            },
            PatternKind::Or(alternatives) => {
                let value = peek(&place)?;
                let chosen = alternatives
                    .iter()
                    .find(|alternative| self.matches(alternative, &value));
                drop(value);
                if let Some(alternative) = chosen {
                    self.bind(alternative, &place, take)?;
                }
            }
            PatternKind::Record(fields) => self.bind_fields(fields, &place, take)?,
            PatternKind::Binding { .. } => {
                let value = self.read(&place, self.key(pattern.id), take)?;
                self.declare(pattern.id, value);
            }
            PatternKind::Reference { .. } => self.declare(pattern.id, Value::Ref(place)),
            // A guard's copies stay copies.
            PatternKind::Move(inner) => self.bind(inner, &place, take)?,
            PatternKind::Copy(inner) => self.bind(inner, &place, Take::Copied)?,
            PatternKind::Literal(_) | PatternKind::Ignore => {}
            PatternKind::Tuple(elements) => {
                while let Value::Ref(target) = peek(&place)? {
                    place = target;
                }
                for (index, element) in elements.iter().enumerate() {
                    self.bind(element, &place.step(Step::Field(index)), take)?;
                }
            }
        }
        Ok(())
    }

    fn bind_fields(
        &mut self,
        fields: &'a [FieldPattern],
        place: &Place<'a>,
        take: Take,
    ) -> Eval<'a, ()> {
        for field in fields {
            let inner = place.field(&field.name)?;
            match &field.pattern {
                Some(pattern) => self.bind(pattern, &inner, take)?,
                None => {
                    let value = self.read(&inner, self.key(field.id), take)?;
                    self.declare(field.id, value);
                }
            }
        }
        Ok(())
    }
}

/// An operator's operand: a borrowed `this` (`let f(this)`), which the
/// checker types as the value, is the value it borrows, a copy (only a
/// `Copy` type's operator can take it).
fn through_borrowed_this<'a>(value: Value<'a>) -> Eval<'a, Value<'a>> {
    match &value {
        Value::Ref(place) => match peek(place)? {
            inner @ (Value::Record { .. } | Value::Variant { .. }) => Ok(inner),
            _ => Ok(value),
        },
        _ => Ok(value),
    }
}

/// How two scalars, or two values of a type without `eq`/`cmp`, order;
/// `None` when they are unordered (NaN, or two different variants).
fn is_comparison(operator: BinaryOperator) -> bool {
    matches!(
        operator,
        BinaryOperator::Equal
            | BinaryOperator::NotEqual
            | BinaryOperator::Less
            | BinaryOperator::LessEqual
            | BinaryOperator::Greater
            | BinaryOperator::GreaterEqual
    )
}

/// How `cmp` orders two values: as [`compare`] does, but a float by IEEE
/// 754 `totalOrder` with every NaN taken as one positive NaN (04 §11.02.13).
pub(super) fn total_compare<'a>(
    a: &Value<'a>,
    b: &Value<'a>,
) -> Eval<'a, Option<std::cmp::Ordering>> {
    match (a, b) {
        (Value::Float(x, 32), Value::Float(y, _)) => {
            let one = |value: f64| match value as f32 {
                value if value.is_nan() => f32::NAN,
                value => value,
            };
            Ok(Some(one(*x).total_cmp(&one(*y))))
        }
        (Value::Float(x, _), Value::Float(y, _)) => {
            let one = |value: f64| if value.is_nan() { f64::NAN } else { value };
            Ok(Some(one(*x).total_cmp(&one(*y))))
        }
        (Value::Ref(a), b) => total_compare(&peek(a)?, b),
        (a, Value::Ref(b)) => total_compare(a, &peek(b)?),
        _ => compare(a, b),
    }
}

fn compare<'a>(a: &Value<'a>, b: &Value<'a>) -> Eval<'a, Option<std::cmp::Ordering>> {
    use std::cmp::Ordering;
    Ok(match (a, b) {
        (Value::Int(a, ty), Value::Int(b, _)) => Some(ty.compare(*a, *b)),
        (Value::Float(a, _), Value::Float(b, _)) => a.partial_cmp(b),
        (Value::Bool(a), Value::Bool(b)) => Some(a.cmp(b)),
        (Value::Char(a), Value::Char(b)) => Some(a.cmp(b)),
        (Value::Str(a), Value::Str(b)) => Some(a.cmp(b)),
        (Value::Text { bytes: a, .. }, Value::Text { bytes: b, .. }) => Some(a.cmp(b)),
        (Value::Unit, Value::Unit) => Some(Ordering::Equal),
        (
            Value::Handle {
                slot: a,
                generation: x,
            },
            Value::Handle {
                slot: b,
                generation: y,
            },
        ) => (a == b && x == y).then_some(Ordering::Equal),
        // Two pointers are equal when they hold the same place (02 §06.06).
        (Value::Pointer(a), Value::Pointer(b)) => {
            (Rc::ptr_eq(&a.slot, &b.slot) && a.path == b.path).then_some(Ordering::Equal)
        }
        (Value::Ref(a), b) => return compare(&peek(a)?, b),
        (a, Value::Ref(b)) => return compare(a, &peek(b)?),
        (
            Value::Variant {
                variant: a,
                fields: x,
                ..
            },
            Value::Variant {
                variant: b,
                fields: y,
                ..
            },
        ) if a == b => compare_fields(x, y)?,
        (Value::Variant { .. }, Value::Variant { .. }) => None,
        (a, b)
            if collections::string_text(a).is_some() && collections::string_text(b).is_some() =>
        {
            Some(collections::string_text(a).cmp(&collections::string_text(b)))
        }
        // A `String` and a `&str` compare by their text (02 §07.06.05).
        (a, Value::Str(b)) if collections::string_text(a).is_some() => {
            collections::string_text(a).map(|a| a.cmp(b))
        }
        (Value::Str(a), b) if collections::string_text(b).is_some() => {
            collections::string_text(b).map(|b| (**a).cmp(b))
        }
        (a, b)
            if collections::vec_elements(a).is_some() && collections::vec_elements(b).is_some() =>
        {
            let (x, y) = (
                collections::vec_elements(a).unwrap_or_default(),
                collections::vec_elements(b).unwrap_or_default(),
            );
            for (left, right) in x.iter().zip(y) {
                let order = compare(left, right)?;
                if order != Some(Ordering::Equal) {
                    return Ok(order);
                }
            }
            Some(x.len().cmp(&y.len()))
        }
        (Value::Record { fields: x, .. }, Value::Record { fields: y, .. }) => compare_fields(x, y)?,
        (Value::Tuple(x), Value::Tuple(y)) => compare_fields(x, y)?,
        // A box compares its value; a `Vec` its elements in index order,
        // then its length.
        (Value::Box { cell: x, .. }, Value::Box { cell: y, .. }) => {
            return compare(&x.borrow(), &y.borrow())
        }
        (Value::Seq { items: x, .. }, Value::Seq { items: y, .. }) => {
            for (left, right) in x.iter().zip(y) {
                let order = compare(left, right)?;
                if order != Some(Ordering::Equal) {
                    return Ok(order);
                }
            }
            Some(x.len().cmp(&y.len()))
        }
        (a, b) => return fault(format!("compare `{a}` with `{b}`")),
    })
}

fn compare_fields<'a>(
    a: &[(String, Value<'a>)],
    b: &[(String, Value<'a>)],
) -> Eval<'a, Option<std::cmp::Ordering>> {
    for (name, left) in a {
        let Some((_, right)) = b.iter().find(|(other, _)| other == name) else {
            return Ok(None);
        };
        let order = compare(left, right)?;
        if order != Some(std::cmp::Ordering::Equal) {
            return Ok(order);
        }
    }
    Ok(Some(std::cmp::Ordering::Equal))
}

/// `value` as an `f32` when `bits` is 32.
fn round(value: f64, bits: u8) -> f64 {
    if bits == 32 {
        f64::from(value as f32)
    } else {
        value
    }
}

/// The key the checker gives a builtin type's impls (`impl Shape for
/// i32`).
fn builtin_key(name: String) -> SymbolKey {
    SymbolKey {
        module: vec!["builtin".to_owned()],
        name,
        kind: crate::resolver::SymbolKind::Type,
    }
}

/// The bit operation behind a bit operator (01 §05.04.08).
fn bit_operation(operator: BinaryOperator) -> Option<crate::integer::Bits> {
    use crate::integer::Bits;
    Some(match operator {
        BinaryOperator::BitAnd => Bits::And,
        BinaryOperator::BitOr => Bits::Or,
        BinaryOperator::BitXor => Bits::Xor,
        BinaryOperator::ShiftLeft => Bits::ShiftLeft,
        BinaryOperator::ShiftRight => Bits::ShiftRight,
        _ => return None,
    })
}

/// A number, `bool`, `char` or `str`: a function that reads one through a
/// view is called with the value as it is (03 §09.01 "Methods as values").
fn is_scalar(value: &Value<'_>) -> bool {
    matches!(
        value,
        Value::Bool(_) | Value::Int(..) | Value::Float(..) | Value::Char(_) | Value::Str(_)
    )
}

/// Whether `path` is one of the prelude's two files.
fn is_prelude_path(path: &str) -> bool {
    path == crate::project::PRELUDE_PATH || path == crate::project::PRELUDE_CODE_PATH
}
