//! Tables (02 §07.01, §07.02): row types, columns, flattened
//! fields, row views and handles.
//!
//! `t.f` on a `Table<T>` is the column of `f`, an unsized `Slice<F>` place:
//! it is indexed, borrowed or iterated, never used whole. A `@flatten` field
//! names no column; `t.f.x` is one, and `t.f[i]` is an element gathered
//! from its subfields, read whole only when `Copy` and never borrowed.

use super::*;
use crate::project::known::{sorted_role, SortedRole};
use crate::resolver::{ResolvedModule, SymbolKind};

/// How the expression being inferred is used by the one around it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PlaceUse {
    /// The base of a field access or an index: `x` in `x.f`, `x[i]`.
    Base,
    /// The receiver of a method call: `x` in `x.m()`.
    Receiver,
    /// The target of `=`.
    Assign,
    /// The target of `+=` and the like, which needs `&mut` of it.
    CompoundAssign,
    /// What a `for` loop iterates.
    Iterated,
}

/// A table or row type whose row type must be a record without `drop`,
/// checked once every type is known.
pub(crate) struct RowCheck {
    pub ty: Type,
    pub range: SourceRange,
    /// In the prelude, whose generic code may take any row type.
    pub prelude: bool,
    /// Inferred at a call, not written: reported only when no other check
    /// in the file reported the same row type.
    pub inferred: bool,
}

/// A call of a `Table` operation, checked once its types are known.
pub(crate) struct TableCall {
    /// The call, then its arguments: whichever has a table type names the
    /// table.
    pub nodes: Vec<NodeKey>,
    pub name: String,
    pub range: SourceRange,
    pub prelude: bool,
    /// The operation is named as a value, not called.
    pub value: bool,
    /// The text of the table argument, as written: `shapes` in
    /// `Table.row(&shapes, 0)`.
    pub table: Option<String>,
}

/// What a type is, seen as a table or a view of one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TableView {
    Table,
    Row,
    RowMut,
}

/// The operations a table without `@handles` lacks (02 §07.02).
const HANDLE_OPERATIONS: [&str; 7] = [
    "pushHandle",
    "tryPushHandle",
    "get",
    "getMut",
    "removeHandle",
    "addHandle",
    "tryAddHandle",
];

/// The prelude types whose first argument is a row type.
const ROW_TYPES: [&str; 4] = ["Table", "Row", "RowMut", "Handle"];

/// `ty` (references followed) as a table or row view, with its row type.
pub(crate) fn table_view(ty: &Type) -> Option<(TableView, Type)> {
    let Type::Named(key, arguments) = unwrap_reference_type(ty.clone()) else {
        return None;
    };
    let view = if is_prelude_type(&key, "Table") {
        TableView::Table
    } else if is_prelude_type(&key, "Row") {
        TableView::Row
    } else if is_prelude_type(&key, "RowMut") {
        TableView::RowMut
    } else {
        return None;
    };
    Some((view, arguments.first()?.clone()))
}

impl<'a> TypeChecker<'a> {
    /// Runs `f` with `node` marked as used as `using`.
    pub(crate) fn with_place_use<T>(
        &mut self,
        node: NodeKey,
        using: PlaceUse,
        f: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let previous = self.state.place_use.replace((node, using));
        let result = f(self);
        self.state.place_use = previous;
        result
    }

    fn used_as(&self, node: NodeKey, using: PlaceUse) -> bool {
        self.state.place_use == Some((node, using))
    }

    /// The declared field `name` of the row type `row`, with whether it is
    /// flattened.
    fn row_field(&mut self, row: &Type, name: &str) -> Option<(Type, bool)> {
        let fields = self.fields_for_type(row)?;
        let field = fields.iter().find(|field| field.name == name)?;
        let ty = self.type_from_expression_for_field(row, field);
        Some((ty, field.flatten))
    }

    /// The type of `receiver.name` when the receiver is a table (a column,
    /// `Slice<F>`) or a row view (the field's type), or `None` for any other
    /// receiver. `Some(Type::Error)` when the row has no such field.
    pub(crate) fn table_field_type(&mut self, receiver: &Type, name: &str) -> Option<Type> {
        let (view, row) = table_view(receiver)?;
        if view == TableView::Table {
            if let Some(sub_table) = self.sub_table_type(receiver, &row, name) {
                return Some(sub_table);
            }
        }
        let Some((ty, _)) = self.row_field(&row, name) else {
            return Some(Type::Error);
        };
        Some(match view {
            TableView::Table => prelude_type("Slice", vec![ty]),
            TableView::Row | TableView::RowMut => ty,
        })
    }

    /// `shapes.Circle` on a `Table<Shape>` of a union: the sub-table of the
    /// variant, a `Table<Shape.Circle>` with the same allocator (02 §07.01).
    fn sub_table_type(&self, receiver: &Type, row: &Type, name: &str) -> Option<Type> {
        let Type::Named(union, row_arguments) = row else {
            return None;
        };
        if union.kind != SymbolKind::Type || !row_arguments.is_empty() {
            return None;
        }
        let (_, declaration) = self.declarations.type_definitions.get(union)?;
        let TypeDefinition::Union(variants) = &declaration.definition else {
            return None;
        };
        variants.iter().find(|variant| variant.name == name)?;
        let Type::Named(table, mut arguments) = unwrap_reference_type(receiver.clone()) else {
            return None;
        };
        let variant = Type::Named(union.member(name, SymbolKind::Variant), Vec::new());
        *arguments.first_mut()? = variant;
        Some(Type::Named(table, arguments))
    }

    /// Checks `expression`, a field access `value.name` already typed: a
    /// column is used only as a place, and a flattened field only in the
    /// ways a gathered element allows.
    pub(crate) fn check_table_field(
        &mut self,
        module_index: usize,
        expression: &Expression,
        receiver: &Type,
        name: &str,
    ) {
        let module = &self.project.modules[module_index];
        let node = module.key(expression.id);
        let Some((view, row)) = table_view(&self.resolve_type(receiver)) else {
            return;
        };
        let Some((ty, flatten)) = self.row_field(&row, name) else {
            return;
        };
        let range = module.source.range(expression.span);
        let text = module
            .source
            .slice(expression.span)
            .unwrap_or(name)
            .to_owned();
        match (view, flatten) {
            (TableView::Table, true) => {
                self.output.flattened_columns.insert(node);
                if !self.used_as(node, PlaceUse::Base) {
                    self.report_flattened(
                        range,
                        format!(
                            "`{text}` is a flattened field: it names no column of its own; use a subfield column such as `{text}.x`, or an element `{text}[i]`"
                        ),
                    );
                }
            }
            (TableView::Table, false) => self.check_column_use(node, range, &text),
            (_, true) => self.check_flattened_element(node, &ty, range, &text),
            (_, false) => {}
        }
    }

    /// `t.f.x`: a subfield column of the flattened field `t.f`.
    pub(crate) fn flattened_subcolumn(
        &mut self,
        module_index: usize,
        expression: &Expression,
        receiver: &Type,
        name: &str,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let node = module.key(expression.id);
        let range = module.source.range(expression.span);
        let text = module
            .source
            .slice(expression.span)
            .unwrap_or(name)
            .to_owned();
        let element = match self.resolve_type(receiver) {
            Type::Named(_, arguments) => arguments.first().cloned().unwrap_or(Type::Error),
            _ => Type::Error,
        };
        let Some((ty, _)) = self.row_field(&element, name) else {
            self.error(
                "T0006",
                format!("type `{}` has no field `{name}`", display_type(&element)),
                range,
            );
            return Type::Error;
        };
        self.check_column_use(node, range, &text);
        prelude_type("Slice", vec![ty])
    }

    /// T0061 for a column used whole: it is only indexed, borrowed, lent
    /// to a call (02 §06.01.06) or iterated (02 §07.02).
    fn check_column_use(&mut self, node: NodeKey, range: SourceRange, text: &str) {
        let place = self.state.borrowed_operand == Some(node)
            || self.state.argument == Some(node)
            || self.used_as(node, PlaceUse::Base)
            || self.used_as(node, PlaceUse::Iterated);
        if !place {
            self.error(
                "T0061",
                format!(
                    "the column `{text}` has no size of its own; index it as `{text}[i]`, give it to a call, or bind it as a view: `let column: View<Slice<T>> = {text};`"
                ),
                range,
            );
        }
    }

    /// `t.f[i]` or `row.f` of a flattened field `f`: no `F` is stored, so
    /// it is read whole only when `Copy`, written whole, or reached through
    /// a subfield, and never borrowed (02 §07.02).
    pub(crate) fn check_flattened_element(
        &mut self,
        node: NodeKey,
        element: &Type,
        range: SourceRange,
        text: &str,
    ) {
        let element = self.resolve_type(element);
        let name = display_type(&element);
        let problem = if self.state.borrowed_operand == Some(node) {
            format!("`{text}` is a flattened field: no `{name}` is stored to view; view a subfield such as `{text}.x`")
        } else if self.used_as(node, PlaceUse::Receiver) {
            format!("`{text}` is a flattened field: a method call needs a reference to a whole `{name}`, which is not stored; work on its subfields")
        } else if self.used_as(node, PlaceUse::CompoundAssign) {
            format!("`{text}` is a flattened field: a compound assignment writes a whole `{name}`, which is not stored; update its subfields")
        } else if self.used_as(node, PlaceUse::Iterated) {
            format!("`{text}` is a flattened field: it names no column to iterate; iterate a subfield column such as `{text}.x`")
        } else if self.used_as(node, PlaceUse::Base)
            || self.used_as(node, PlaceUse::Assign)
            || is_copy_type(&element, &self.declarations.copy_types)
        {
            return;
        } else {
            format!("`{text}` is a flattened field: reading it whole gathers a copy, but `{name}` is not `Copy`; read its subfields")
        };
        self.report_flattened(range, problem);
    }

    fn report_flattened(&mut self, range: SourceRange, message: String) {
        self.error("T0066", message, range);
    }

    /// T0067: `t[i]` on a table (02 §07.02).
    pub(crate) fn report_table_index(&mut self, range: SourceRange) {
        self.error(
            "T0067",
            "a table is not indexed: reach a row through `Table.row(t, i)` or an element through a column, `t.f[i]`",
            range,
        );
    }

    /// Records a written `Table<X>`, `Row<X>`, `RowMut<X>` or `Handle<X>`
    /// for the row-type check.
    pub(crate) fn note_row_type(
        &mut self,
        module: &ResolvedModule,
        key: &SymbolKey,
        ty: &Type,
        expression: &TypeExpression,
    ) {
        if !ROW_TYPES.iter().any(|name| is_prelude_type(key, name)) {
            return;
        }
        let Type::Named(_, arguments) = ty else {
            return;
        };
        let Some(row) = arguments.first() else {
            return;
        };
        let range = expression
            .arguments
            .first()
            .map_or(expression.span, |argument| argument.span);
        self.deferred.row_checks.push(RowCheck {
            ty: row.clone(),
            range: module.source.range(range),
            prelude: is_prelude_module(module),
            inferred: false,
        });
    }

    /// Records a call `Table.name(…)` for the checks once its types are
    /// known.
    pub(crate) fn note_table_call(
        &mut self,
        module_index: usize,
        call: &Expression,
        callee: &Expression,
        arguments: &[Expression],
    ) {
        let module = &self.project.modules[module_index];
        let ExpressionKind::Field { value, name } = &callee.kind else {
            return;
        };
        if self.names_table(module, value) {
            let nodes = std::iter::once(call)
                .chain(arguments)
                .map(|expression| module.key(expression.id))
                .collect();
            let table = arguments.first().and_then(|argument| {
                let text = module.source.slice(argument.span)?;
                let text = text.trim_start_matches('&').trim_start();
                Some(text.strip_prefix("mut ").unwrap_or(text).trim().to_owned())
            });
            self.deferred.table_calls.push(TableCall {
                nodes,
                name: name.clone(),
                range: module.source.range(callee.span),
                prelude: is_prelude_module(module),
                value: false,
                table,
            });
        }
    }

    /// T0090 when `target`, a place a write changes, is reached through a
    /// key column of a sorted table: the column itself or an element of it,
    /// or the field of a `RowMut` (02 §07.02.06). Whether it reported.
    pub(crate) fn report_key_column_write(
        &mut self,
        module_index: usize,
        target: &Expression,
    ) -> bool {
        let module = &self.project.modules[module_index];
        let mut place = target;
        loop {
            match &place.kind {
                ExpressionKind::Field { value, name } => {
                    let base = self
                        .output
                        .expression_types
                        .get(&module.key(value.id))
                        .cloned();
                    let view = base.and_then(|ty| table_view(&self.resolve_type(&ty)));
                    if let Some((TableView::Table | TableView::RowMut, row)) = view {
                        let row = self.resolve_type(&row);
                        let key = self.sort_key(&row).unwrap_or_default();
                        if key.iter().any(|(column, _)| column == name) {
                            self.error(
                                "T0090",
                                format!(
                                    "`{name}` is a key column of the sorted table of `{}`, so it can't be changed in place; `Table.remove` the row and `Table.add` it with the new key",
                                    display_type(&row)
                                ),
                                module.source.range(target.span),
                            );
                            return true;
                        }
                    }
                    place = value;
                }
                ExpressionKind::Index { value, .. } => place = value,
                ExpressionKind::Unary {
                    operator: UnaryOperator::Dereference,
                    operand,
                } => place = operand,
                _ => return false,
            }
        }
    }

    /// Whether `value` is the name `Table`, the prelude's table type.
    fn names_table(&self, module: &ResolvedModule, value: &Expression) -> bool {
        matches!(value.kind, ExpressionKind::Name(_))
            && self
                .references
                .get(&module.key(value.id))
                .is_some_and(|target| matches!(target, ReferenceTarget::Global(key) if is_prelude_type(key, "Table")))
    }

    /// After the arguments of `Table.find(t, key)` or `Table.range(t,
    /// prefix)`: the key takes its type from the table's key columns, so a
    /// literal in it gets a column's type (02 §07.02.06). A table whose row
    /// isn't known yet, or a key of the wrong shape, is left to
    /// `check_tables`.
    pub(crate) fn unify_lookup_key(
        &mut self,
        module_index: usize,
        callee: &Expression,
        arguments: &[Expression],
    ) {
        let module = &self.project.modules[module_index];
        let ExpressionKind::Field { value, name } = &callee.kind else {
            return;
        };
        if sorted_role(name) != SortedRole::Lookup
            || arguments.len() != 2
            || !self.names_table(module, value)
        {
            return;
        }
        let types = |this: &Self, argument: &Expression| {
            this.output
                .expression_types
                .get(&module.key(argument.id))
                .map(|ty| unwrap_reference_type(this.resolve_type(ty)))
        };
        let (Some(table), Some(given)) = (types(self, &arguments[0]), types(self, &arguments[1]))
        else {
            return;
        };
        let Some((TableView::Table, row)) = table_view(&table) else {
            return;
        };
        let row = self.resolve_type(&row);
        let Some(key) = self.sort_key(&row) else {
            return;
        };
        let Some(prefix) = self.lookup_prefix(&key, &given, name == "find") else {
            return;
        };
        let range = module.source.range(arguments[1].span);
        self.unify(given, prefix, range, "a sorted table's key");
    }

    /// Whether `callee` with `arguments` is `Table.find(t, key)` or
    /// `Table.range(t, prefix)`.
    pub(crate) fn is_table_lookup(
        &self,
        module_index: usize,
        callee: &Expression,
        arguments: &[Expression],
    ) -> bool {
        let module = &self.project.modules[module_index];
        matches!(&callee.kind, ExpressionKind::Field { value, name }
            if sorted_role(name) == SortedRole::Lookup
                && arguments.len() == 2
                && self.names_table(module, value))
    }

    /// The type a lookup's key is checked against before it is inferred,
    /// from the table's key and the key's written shape: a tuple of `n`
    /// elements is the first `n` columns, a literal the first column.
    /// `None` for any other key, which is matched once inferred.
    pub(crate) fn lookup_key_expected(
        &mut self,
        module_index: usize,
        table: &Expression,
        written: &Expression,
    ) -> Option<Type> {
        let module = &self.project.modules[module_index];
        let ty = self
            .output
            .expression_types
            .get(&module.key(table.id))?
            .clone();
        let ty = unwrap_reference_type(self.resolve_type(&ty));
        let Some((TableView::Table, row)) = table_view(&ty) else {
            return None;
        };
        let row = self.resolve_type(&row);
        let key = self.sort_key(&row)?;
        let columns = match &written.kind {
            ExpressionKind::Tuple(elements) => elements.len(),
            ExpressionKind::Literal(_)
            | ExpressionKind::Unary {
                operator: UnaryOperator::Negative,
                ..
            } => 1,
            _ => return None,
        };
        if columns == 0 || columns > key.len() {
            return None;
        }
        Some(if columns == 1 {
            key[0].1.clone()
        } else {
            Type::Tuple(key[..columns].iter().map(|(_, ty)| ty.clone()).collect())
        })
    }

    /// The key, or the prefix of it, that `given` is written as: a tuple
    /// of the first columns, or the first column's value alone; `whole`
    /// asks for every column. `None` when `given` has more columns than
    /// the key, or, for `whole`, fewer.
    fn lookup_prefix(&self, key: &[(String, Type)], given: &Type, whole: bool) -> Option<Type> {
        let first = key.first().map(|(_, ty)| ty)?;
        let columns = match given {
            Type::Tuple(elements)
                if !matches!(first, Type::Tuple(_))
                    || matches!(
                        elements.first().map(|ty| self.resolve_type(ty)),
                        Some(Type::Tuple(_))
                    ) =>
            {
                elements.len()
            }
            Type::Variable(_) if whole => key.len(),
            _ => 1,
        };
        if columns > key.len() || (whole && columns != key.len()) {
            return None;
        }
        Some(if columns == 1 {
            first.clone()
        } else {
            Type::Tuple(key[..columns].iter().map(|(_, ty)| ty.clone()).collect())
        })
    }

    /// T0089 for an operation that would unsort a sorted table, T0091 for
    /// a key operation on one that isn't sorted or a key of the wrong
    /// shape (02 §07.02.06).
    fn check_sorted_call(&mut self, call: &TableCall, row: &Type) {
        let role = sorted_role(&call.name);
        if role == SortedRole::Any {
            return;
        }
        let key = self.sort_key(row);
        let name = display_type(row);
        match (role, &key) {
            (SortedRole::Unsorts, Some(_)) => {
                let instead = match call.name.as_str() {
                    "swapRemove" => "use `Table.remove`, which keeps the order",
                    "sortBy" => "a sorted table is always in its key order",
                    _ => "use `Table.add`, which puts a row at its place",
                };
                self.error(
                    "T0089",
                    format!(
                        "`Table.{}` would put the rows of `{name}` out of their `@sorted` order; {instead}",
                        call.name
                    ),
                    call.range.clone(),
                );
            }
            (SortedRole::Keyed | SortedRole::Lookup, None) => self.error(
                "T0091",
                format!(
                    "`Table.{}` needs a sorted table, but `{name}` is not declared `@sorted(column, …)`",
                    call.name
                ),
                call.range.clone(),
            ),
            (SortedRole::Lookup, Some(key)) if !call.value => {
                let Some(given) = call.nodes.get(2).and_then(|node| {
                    let ty = self.output.expression_types.get(node)?;
                    Some(unwrap_reference_type(self.resolve_type(ty)))
                }) else {
                    return;
                };
                if given == Type::Error || self.lookup_prefix(key, &given, call.name == "find").is_some() {
                    return;
                }
                let columns: Vec<String> = key.iter().map(|(_, ty)| display_type(ty)).collect();
                let written = if call.name == "find" {
                    format!("its whole key, `({})`", columns.join(", "))
                } else {
                    format!(
                        "a prefix of its key, the first one or more of `({})`",
                        columns.join(", ")
                    )
                };
                self.error(
                    "T0091",
                    format!(
                        "`Table.{}` on a table of `{name}` takes {written}, but this is `{}`",
                        call.name,
                        display_type(&given)
                    ),
                    call.range.clone(),
                );
            }
            _ => {}
        }
    }

    /// `Table.removeHandle` named as a value (03 §09.01): its row is
    /// checked as a call's is, from the value's function type.
    pub(crate) fn note_table_value(&mut self, module_index: usize, expression: &Expression) {
        let module = &self.project.modules[module_index];
        let ExpressionKind::Field { name, .. } = &expression.kind else {
            return;
        };
        self.deferred.table_calls.push(TableCall {
            nodes: vec![module.key(expression.id)],
            name: name.clone(),
            range: module.source.range(expression.span),
            prelude: is_prelude_module(module),
            value: true,
            table: None,
        });
    }

    /// The union and its variant names when `row` is a union a table keeps
    /// one sub-table per variant of (02 §07.01).
    pub(crate) fn union_table_variants(&self, row: &Type) -> Option<(String, Vec<String>)> {
        let Type::Named(key, arguments) = row else {
            return None;
        };
        if key.kind != SymbolKind::Type || !arguments.is_empty() {
            return None;
        }
        let (_, declaration) = self.declarations.type_definitions.get(key)?;
        let TypeDefinition::Union(variants) = &declaration.definition else {
            return None;
        };
        Some((
            key.name.clone(),
            variants
                .iter()
                .map(|variant| variant.name.clone())
                .collect(),
        ))
    }

    /// T0078: `what` on `table`, a whole table of a union, which only a
    /// sub-table allows; `what` ends where the union's name follows.
    pub(crate) fn report_union_table_operation(
        &mut self,
        row: &Type,
        what: &str,
        table: Option<&str>,
        range: SourceRange,
    ) {
        let Some((union, variants)) = self.union_table_variants(row) else {
            return;
        };
        let table = table.unwrap_or("table");
        let sub_tables = variants
            .iter()
            .map(|variant| format!("`{table}.{variant}`"))
            .collect::<Vec<_>>()
            .join(", ");
        self.error(
            "T0078",
            format!(
                "{what} `{union}`, which keeps one sub-table per variant; use a sub-table: {sub_tables}"
            ),
            range,
        );
    }

    /// The checks that wait for every type: each row type is a record
    /// without `drop` (T0063, T0064), each `@flatten` field a record
    /// (T0065), and each handle operation is on a `@handles` table (T0068).
    pub(crate) fn check_tables(&mut self) {
        let mut checks = std::mem::take(&mut self.deferred.row_checks);
        for call in std::mem::take(&mut self.deferred.table_calls) {
            let row = call.nodes.iter().find_map(|node| {
                let ty = self.output.expression_types.get(node)?;
                table_row_in(&self.resolve_type(ty))
            });
            let Some(row) = row else {
                continue;
            };
            let row = self.resolve_type(&row);
            if !call.prelude
                && (call.value || !crate::project::acts_on_whole_union_table(&call.name))
                && self.union_table_variants(&row).is_some()
            {
                let what = if call.value {
                    format!(
                        "`Table.{}` can't be a function value on a table of the union",
                        call.name
                    )
                } else {
                    format!(
                        "`Table.{}` acts on a table's rows, but this is a table of the union",
                        call.name
                    )
                };
                self.report_union_table_operation(
                    &row,
                    &what,
                    call.table.as_deref(),
                    call.range.clone(),
                );
                continue;
            }
            if !call.prelude {
                self.check_sorted_call(&call, &row);
            }
            if HANDLE_OPERATIONS.contains(&call.name.as_str()) && !call.prelude {
                if let Type::Named(key, _) = &row {
                    let handles = self
                        .declarations
                        .type_definitions
                        .get(key)
                        .and_then(|(_, declaration)| declaration.table.as_ref())
                        .is_some_and(|options| options.handles);
                    if self.valid_row(&row, false).is_none() && !handles {
                        self.error(
                            "T0068",
                            format!(
                                "`Table.{}` needs stable handles, but `{}` is not declared `@handles table`",
                                call.name, key.name
                            ),
                            call.range.clone(),
                        );
                    }
                }
            }
            checks.push(RowCheck {
                ty: row,
                range: call.range,
                prelude: call.prelude,
                inferred: true,
            });
        }
        let mut reported = BTreeSet::new();
        let mut rows = BTreeSet::new();
        for check in checks {
            let row = self.resolve_type(&check.ty);
            if let Some((code, message)) = self.valid_row(&row, check.prelude) {
                let name = display_type(&row);
                let first = rows.insert((check.range.path.clone(), name.clone()));
                let range = (
                    check.range.path.clone(),
                    check.range.start_byte,
                    check.range.end_byte,
                );
                if (first || !check.inferred) && reported.insert(range) {
                    self.error(code, message.replace("{row}", &name), check.range);
                }
            }
        }
        self.check_table_declarations();
    }

    /// Why `row` can't be a table's row type, or `None` if it can.
    fn valid_row(&self, row: &Type, prelude: bool) -> Option<(&'static str, String)> {
        let not_record = (
            "T0063",
            "a table's row type must be a record or a union, but `{row}` is neither".to_owned(),
        );
        match row {
            Type::Variable(_) | Type::Error => None,
            Type::Parameter { .. } if prelude => None,
            Type::Parameter { .. } => Some((
                "T0063",
                "a table's row type must be a record, but the type parameter `{row}` may be any type".to_owned(),
            )),
            // A sub-table's row: a variant of a union that can be a row.
            Type::Named(key, _) if key.kind == SymbolKind::Variant => {
                let (union, _) = key.split_member()?;
                let union = SymbolKey {
                    module: key.module.clone(),
                    name: union.to_owned(),
                    kind: SymbolKind::Type,
                };
                self.valid_row(&Type::Named(union, Vec::new()), prelude)
            }
            Type::Named(key, _) if key.kind == SymbolKind::Type => {
                let (_, declaration) = self.declarations.type_definitions.get(key)?;
                match &declaration.definition {
                    TypeDefinition::Record(_) => {}
                    TypeDefinition::Union(_) if !declaration.type_parameters.is_empty() => {
                        return Some((
                            "T0063",
                            "a table of a union keeps one sub-table per variant, but `{row}` is a generic union; use a union without type parameters".to_owned(),
                        ));
                    }
                    TypeDefinition::Union(variants) => {
                        if let Some(variant) = unnamed_variant(variants) {
                            return Some(unnamed_variant_problem(variant));
                        }
                    }
                    TypeDefinition::Schema(_)
                    | TypeDefinition::Nominal(_)
                    | TypeDefinition::Alias(_) => return Some(not_record),
                }
                self.declarations.destructor_targets.contains(key).then(|| (
                    "T0064",
                    "`{row}` has a destructor, so it can't be a table's row type: its fields live in separate columns, with no whole row for `drop` to borrow".to_owned(),
                ))
            }
            _ => Some(not_record),
        }
    }

    /// Each `table` declaration: a row with `drop` (T0064), a `@flatten`
    /// field that is not a record (T0065) or whose record has `drop`
    /// (T0064).
    fn check_table_declarations(&mut self) {
        let tables: Vec<(SymbolKey, usize, TypeDeclaration)> = self
            .declarations
            .type_definitions
            .iter()
            .filter(|(_, (_, declaration))| declaration.table.is_some())
            .map(|(key, (module, declaration))| (key.clone(), *module, declaration.clone()))
            .collect();
        for (key, module_index, declaration) in tables {
            let module = &self.project.modules[module_index];
            if self.declarations.destructor_targets.contains(&key) {
                self.error(
                    "T0064",
                    format!(
                        "`{}` has a destructor, so it can't be a table's row type: its fields live in separate columns, with no whole row for `drop` to borrow",
                        key.name
                    ),
                    module.source.range(declaration.span),
                );
            }
            let rows: Vec<(Type, Vec<FieldDeclaration>)> = match &declaration.definition {
                TypeDefinition::Record(fields) => {
                    vec![(Type::Named(key.clone(), Vec::new()), fields.clone())]
                }
                TypeDefinition::Union(variants) => {
                    let range = module.source.range(declaration.span);
                    if declaration
                        .table
                        .as_ref()
                        .is_some_and(|options| options.handles)
                    {
                        self.error(
                            "T0077",
                            format!(
                                "a table of the union `{}` has one sub-table per variant, so a handle would need its variant; declare it without `@handles`, or make a `@handles table` per variant",
                                key.name
                            ),
                            range.clone(),
                        );
                    }
                    if let Some(variant) = unnamed_variant(variants) {
                        let (code, message) = unnamed_variant_problem(variant);
                        let range = module.source.range(variant.span);
                        self.error(code, message.replace("{row}", &key.name), range);
                    }
                    variants
                        .iter()
                        .filter_map(|variant| {
                            let fields = variant.fields.clone()?;
                            let variant_key = key.member(&variant.name, SymbolKind::Variant);
                            Some((Type::Named(variant_key, Vec::new()), fields))
                        })
                        .collect()
                }
                TypeDefinition::Schema(_)
                | TypeDefinition::Nominal(_)
                | TypeDefinition::Alias(_) => Vec::new(),
            };
            for (row, fields) in &rows {
                self.check_flattened_fields(module_index, row, fields);
            }
            self.check_sort_key(module_index, &key, &declaration);
        }
    }

    /// The key columns of each `@sorted` table of a record (02 §07.02.06).
    pub(crate) fn sort_keys(&self) -> BTreeMap<SymbolKey, Vec<String>> {
        self.declarations
            .type_definitions
            .iter()
            .filter(|(_, (_, declaration))| {
                matches!(declaration.definition, TypeDefinition::Record(_))
            })
            .filter_map(|(key, (_, declaration))| {
                let options = declaration.table.as_ref()?;
                let columns: Vec<String> = options
                    .sorted
                    .iter()
                    .map(|column| column.name.clone())
                    .collect();
                (!columns.is_empty()).then(|| (key.clone(), columns))
            })
            .collect()
    }

    /// The key columns of `row`, with their types, when it is a `@sorted`
    /// table's row type (02 §07.02.06).
    pub(crate) fn sort_key(&mut self, row: &Type) -> Option<Vec<(String, Type)>> {
        let Type::Named(key, _) = row else {
            return None;
        };
        let (_, declaration) = self.declarations.type_definitions.get(key)?;
        let TypeDefinition::Record(fields) = &declaration.definition else {
            return None;
        };
        let columns: Vec<FieldDeclaration> = declaration
            .table
            .as_ref()?
            .sorted
            .iter()
            .map(|column| {
                fields
                    .iter()
                    .find(|field| field.name == column.name)
                    .cloned()
            })
            .collect::<Option<_>>()?;
        if columns.is_empty() {
            return None;
        }
        Some(
            columns
                .iter()
                .map(|field| {
                    (
                        field.name.clone(),
                        self.type_from_expression_for_field(row, field),
                    )
                })
                .collect(),
        )
    }

    /// T0088 for a `@sorted` key: at least one column, each a field of the
    /// row record named once, not `@flatten`, with `Ord`; never on a table
    /// of a union (02 §07.02.06).
    fn check_sort_key(
        &mut self,
        module_index: usize,
        key: &SymbolKey,
        declaration: &TypeDeclaration,
    ) {
        let Some(options) = &declaration.table else {
            return;
        };
        let Some(attribute) = options.sorted_span else {
            return;
        };
        let module = &self.project.modules[module_index];
        let attribute = module.source.range(attribute);
        let TypeDefinition::Record(fields) = &declaration.definition else {
            self.error(
                "T0088",
                format!(
                    "a table of the union `{}` keeps one sub-table per variant, so it can't be sorted; sort a table of each variant's record",
                    key.name
                ),
                attribute,
            );
            return;
        };
        if options.sorted.is_empty() {
            self.error(
                "T0088",
                format!(
                    "`@sorted` on `{}` names no column; name the key columns, as in `@sorted(id)`",
                    key.name
                ),
                attribute,
            );
            return;
        }
        let row = Type::Named(key.clone(), Vec::new());
        let mut seen = BTreeSet::new();
        for column in &options.sorted {
            let range = self.project.modules[module_index].source.range(column.span);
            if !seen.insert(column.name.as_str()) {
                self.error(
                    "T0088",
                    format!("`@sorted` names `{}` twice", column.name),
                    range,
                );
                continue;
            }
            let Some(field) = fields.iter().find(|field| field.name == column.name) else {
                self.error(
                    "T0088",
                    format!(
                        "`@sorted` names `{}`, but `{}` has no such field",
                        column.name, key.name
                    ),
                    range,
                );
                continue;
            };
            if field.flatten {
                self.error(
                    "T0088",
                    format!(
                        "`{}` is `@flatten`, so it has no column of its own to sort by; declare it without `@flatten` to sort by it",
                        column.name
                    ),
                    range,
                );
                continue;
            }
            let ty = self.type_from_expression_for_field(&row, field);
            if ty != Type::Error && !self.has_operator(&ty, "Ord") {
                let blocker = self
                    .derived_blocker(&ty, "Ord")
                    .map(|blocker| format!(": {blocker}"))
                    .unwrap_or_default();
                self.error(
                    "T0088",
                    format!(
                        "`@sorted` orders by `{}`, but its type `{}` has no `Ord`{blocker}",
                        column.name,
                        display_type(&ty)
                    ),
                    range,
                );
            }
        }
    }

    /// T0065 and T0064 for the `@flatten` fields of a table's row record
    /// or of a variant of its union (02 §07.01).
    fn check_flattened_fields(
        &mut self,
        module_index: usize,
        row: &Type,
        fields: &[FieldDeclaration],
    ) {
        for field in fields.iter().filter(|field| field.flatten) {
            let ty = self.type_from_expression_for_field(row, field);
            let record = matches!(&ty, Type::Named(key, _)
            if key.kind == SymbolKind::Type
                && self.declarations.type_definitions.get(key).is_some_and(|(_, declaration)| {
                    matches!(declaration.definition, TypeDefinition::Record(_))
                }));
            if let (true, Type::Named(inner, _)) = (record, &ty) {
                if self.declarations.destructor_targets.contains(inner) {
                    let module = &self.project.modules[module_index];
                    self.error(
                            "T0064",
                            format!(
                                "`{}` has a destructor, so `@flatten` can't split `{}` into columns: no whole `{}` is stored for `drop` to borrow",
                                inner.name, field.name, inner.name
                            ),
                            module.source.range(field.span),
                        );
                }
            }
            if !record && ty != Type::Error {
                let module = &self.project.modules[module_index];
                self.error(
                        "T0065",
                        format!(
                            "`@flatten` splits a record into one column per subfield, but `{}` has type `{}`",
                            field.name,
                            display_type(&ty)
                        ),
                        module.source.range(field.span),
                    );
            }
        }
    }
}

/// A variant with no name to select a sub-table with: an anonymous record
/// or a literal (02 §07.01).
fn unnamed_variant(variants: &[VariantDeclaration]) -> Option<&VariantDeclaration> {
    variants.iter().find(|variant| {
        matches!(
            variant.form,
            VariantForm::AnonymousRecord | VariantForm::Literal
        )
    })
}

fn unnamed_variant_problem(variant: &VariantDeclaration) -> (&'static str, String) {
    let what = match variant.form {
        VariantForm::AnonymousRecord => "an anonymous record variant",
        _ => "a literal variant",
    };
    (
        "T0063",
        format!(
            "a table of `{{row}}` keeps one sub-table per variant, selected by its name, but `{}` is {what} with no name; name it, as in `| Name {{ … }}`",
            variant.name
        ),
    )
}

/// The row type of the first table `ty` mentions: a table operation's
/// signature names its table as a parameter or result.
fn table_row_in(ty: &Type) -> Option<Type> {
    match ty {
        Type::Named(key, arguments) if is_prelude_type(key, "Table") => arguments.first().cloned(),
        Type::Named(_, arguments) | Type::Tuple(arguments) => {
            arguments.iter().find_map(table_row_in)
        }
        Type::Reference { target, .. } => table_row_in(target),
        Type::Function(parameters, result) => parameters
            .iter()
            .find_map(table_row_in)
            .or_else(|| table_row_in(result)),
        _ => None,
    }
}

fn is_prelude_module(module: &ResolvedModule) -> bool {
    module.module_path == [crate::project::PRELUDE_MODULE]
}

fn prelude_type(name: &str, arguments: Vec<Type>) -> Type {
    Type::Named(
        SymbolKey {
            module: vec![crate::project::PRELUDE_MODULE.to_owned()],
            name: name.to_owned(),
            kind: SymbolKind::Type,
        },
        arguments,
    )
}
