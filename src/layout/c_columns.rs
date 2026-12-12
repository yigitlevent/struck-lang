//! What C sees of a table (04 §12.06): its columns record, the columns
//! that cross and their C types, and the C text of the record. One answer
//! for the FFI check, lowering and `layout.inspect`.

use super::*;

/// One column of a table's row: `position.x` for a flattened part.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CColumn {
    /// The column's name as lowering knows it: `position.x`.
    pub name: String,
    /// Its name in C: `position_x`.
    pub c_name: String,
    /// Its element's C type, or `None` when it doesn't cross and is left
    /// out of the record.
    pub c_type: Option<String>,
}

/// The columns record of one table (or one variant's sub-table).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CColumns {
    /// The C name of the read record, `BodyColumns`; the writable one
    /// adds `Mut`.
    pub name: String,
    pub columns: Vec<CColumn>,
    /// Whether the record ends with the table's handles.
    pub handles: bool,
}

impl CColumns {
    /// The columns that cross, in order.
    pub fn crossing(&self) -> impl Iterator<Item = &CColumn> {
        self.columns.iter().filter(|column| column.c_type.is_some())
    }
}

/// What C sees of a `Table<T>`: one columns record, or for a table of a
/// union one per variant inside a record of them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CTable {
    Rows(CColumns),
    Variants {
        /// `ShapeColumns`.
        name: String,
        variants: Vec<(String, CColumns)>,
    },
}

impl CTable {
    /// Every column of every record, crossing or not.
    pub fn columns(&self) -> Vec<&CColumn> {
        match self {
            CTable::Rows(record) => record.columns.iter().collect(),
            CTable::Variants { variants, .. } => variants
                .iter()
                .flat_map(|(_, record)| record.columns.iter())
                .collect(),
        }
    }

    /// The C name of the record a parameter points at.
    pub fn name(&self) -> &str {
        match self {
            CTable::Rows(record) => &record.name,
            CTable::Variants { name, .. } => name,
        }
    }

    /// The C declarations of the read and writable records, the
    /// variants' first for a table of a union.
    pub fn declaration(&self) -> String {
        let mut text = String::new();
        for mutable in [false, true] {
            match self {
                CTable::Rows(record) => text.push_str(&record_text(record, mutable)),
                CTable::Variants { name, variants } => {
                    let suffix = if mutable { "Mut" } else { "" };
                    let mut fields = String::new();
                    for (variant, record) in variants {
                        text.push_str(&record_text(record, mutable));
                        fields.push_str(&format!("  {}{suffix} {variant};\n", record.name));
                    }
                    text.push_str(&format!("typedef struct {{\n{fields}}} {name}{suffix};\n"));
                }
            }
        }
        text
    }
}

/// `typedef struct { … } BodyColumns;`, or `BodyColumnsMut` with
/// writable pointers.
fn record_text(record: &CColumns, mutable: bool) -> String {
    let qualifier = if mutable { "" } else { "const " };
    let mut text = String::from("typedef struct {\n");
    for column in record.crossing() {
        let c_type = column.c_type.as_deref().unwrap_or_default();
        text.push_str(&format!("  {qualifier}{c_type} *{};\n", column.c_name));
    }
    text.push_str("  size_t count;\n");
    if record.handles {
        text.push_str("  const struck_handles *handles;\n");
    }
    let suffix = if mutable { "Mut" } else { "" };
    text.push_str(&format!("}} {}{suffix};\n", record.name));
    text
}

/// What C sees of a table whose row type is `row`.
pub fn c_table(row: &Type, table: &TypeTable) -> Result<CTable, LayoutError> {
    let Type::Named(key, arguments) = row else {
        return Err(LayoutError::unsupported("a table's row type is a record"));
    };
    let base = c_identifier(&type_name(row));
    if let Some(union) = table.unions.get(key) {
        let map = layouter::instantiate(&key.name, &union.parameters, arguments)?;
        let mut variants = Vec::new();
        for (name, fields) in &union.variants {
            let flattened = union.flattened.get(name).cloned().unwrap_or_default();
            let fields: Vec<(String, Type)> = fields
                .iter()
                .flatten()
                .map(|(field, ty)| (field.clone(), table.instantiate(ty, &map)))
                .collect();
            variants.push((
                name.clone(),
                CColumns {
                    name: format!("{base}{name}Columns"),
                    columns: columns(&fields, &flattened, table)?,
                    handles: false,
                },
            ));
        }
        return Ok(CTable::Variants {
            name: format!("{base}Columns"),
            variants,
        });
    }
    let Some(entry) = table.records.get(key) else {
        return Err(LayoutError::unsupported("a table's row type is a record"));
    };
    let map = layouter::instantiate(&key.name, &entry.parameters, arguments)?;
    let fields: Vec<(String, Type)> = entry
        .fields
        .iter()
        .map(|(field, ty)| (field.clone(), table.instantiate(ty, &map)))
        .collect();
    Ok(CTable::Rows(CColumns {
        name: format!("{base}Columns"),
        columns: columns(&fields, &entry.flattened, table)?,
        handles: entry.handles,
    }))
}

/// One column per field, a `@flatten` field one per part (02 §07.01).
fn columns(
    fields: &[(String, Type)],
    flattened: &[String],
    table: &TypeTable,
) -> Result<Vec<CColumn>, LayoutError> {
    let mut columns = Vec::new();
    for (name, ty) in fields {
        let parts = match ty {
            Type::Named(inner, arguments) if flattened.contains(name) => {
                let Some(entry) = table.records.get(inner) else {
                    return Err(LayoutError::unsupported("a flattened field is a record"));
                };
                let map = layouter::instantiate(&inner.name, &entry.parameters, arguments)?;
                entry
                    .fields
                    .iter()
                    .map(|(part, ty)| (format!("{name}.{part}"), table.instantiate(ty, &map)))
                    .collect()
            }
            _ => vec![(name.clone(), ty.clone())],
        };
        for (column, ty) in parts {
            columns.push(CColumn {
                c_name: column.replace('.', "_"),
                c_type: c_type(&ty, table),
                name: column,
            });
        }
    }
    Ok(columns)
}

/// The C type of a column's element: a scalar, a union with no payloads
/// as its code's integer, or a `@repr(C)` record. `None` for any other.
fn c_type(ty: &Type, table: &TypeTable) -> Option<String> {
    match ty {
        Type::Bool => Some("bool".to_owned()),
        Type::Char => Some("uint32_t".to_owned()),
        Type::Integer { signed, bits } => {
            Some(format!("{}int{bits}_t", if *signed { "" } else { "u" }))
        }
        Type::Isize => Some("intptr_t".to_owned()),
        Type::Usize => Some("size_t".to_owned()),
        Type::Float { bits: 16 } => Some("_Float16".to_owned()),
        Type::Float { bits: 32 } => Some("float".to_owned()),
        Type::Float { .. } => Some("double".to_owned()),
        Type::Named(key, arguments) if arguments.is_empty() => {
            if let Some(union) = table.unions.get(key) {
                let codes = union.codes.as_ref()?;
                return c_type(&codes.repr, table);
            }
            let entry = table.records.get(key)?;
            repr_c(entry, table).then(|| format!("struct {}", key.name))
        }
        _ => None,
    }
}

/// Whether a record has `@repr(C)` and only fields C can hold.
fn repr_c(entry: &RecordEntry, table: &TypeTable) -> bool {
    let marked = entry.attributes.iter().any(|attribute| {
        attribute.name == "repr"
            && attribute.arguments.iter().any(|argument| {
                matches!(argument, crate::ast::AttributeArgument::Identifier(name) if name.as_str() == "C")
            })
    });
    marked
        && entry
            .fields
            .iter()
            .all(|(_, ty)| c_type(ty, table).is_some())
}

/// `Pair<i32>` as a C identifier: `Pair_i32`.
fn c_identifier(text: &str) -> String {
    let mut identifier = String::new();
    for character in text.chars() {
        if character.is_ascii_alphanumeric() {
            identifier.push(character);
        } else if !identifier.ends_with('_') {
            identifier.push('_');
        }
    }
    identifier.trim_end_matches('_').to_owned()
}
