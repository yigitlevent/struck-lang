//! Deterministic C-compatible layout calculation.
//!
//! Layout facts are computed for a target of the target table
//! ([`crate::target::TARGETS`]); a [`TypeTable`] carries the one it lays out for.
//! Two explicit guarantees are distinguished: the default Struck layout and
//! the `@repr(C)` layout. Both use plain AoS field packing in declaration
//! order with natural alignment; `@repr(C)` freezes the computed
//! result as a C ABI guarantee, while the Struck default may be re-optimized
//! in later compiler versions. Layouts are never changed silently: every
//! computed fact is reported through `layout.inspect`.

use crate::ast::{Attribute, AttributeArgument, Literal, ReferenceKind};
use crate::resolver::{
    NodeKey, ReferenceTarget, ResolvedModule, ResolvedProject, SymbolKey, SymbolKind,
};
use crate::typecheck::{Type, TypeCheckOutput};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub use crate::target::{default_target, supported_triples, target, Target, TARGETS};

/// Which layout guarantee a type declaration carries.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Representation {
    /// The default Struck layout; inspectable and stable, not frozen for C.
    Struck,
    /// An explicit `@repr(C)` request: the computed layout is a C ABI
    /// guarantee on the supported target.
    C,
}

impl Representation {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Struck => "struck",
            Self::C => "c",
        }
    }
}

/// One record field's slot in the packed layout.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct LayoutField {
    pub name: String,
    /// Byte offset of the field from the start of the record.
    pub offset: u64,
    /// Size of the field value itself.
    pub size: u64,
    /// Padding inserted before this field to satisfy its alignment.
    pub padding: u64,
    pub alignment: u64,
    /// The declared field type as a simple name.
    pub r#type: String,
    /// The field's type, with a generic instantiation's arguments in
    /// place, for the SAI to write as a `TypeExpr`.
    #[serde(skip)]
    pub field_type: Option<Type>,
}

/// The full deterministic layout facts of a type under the supported target.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct LayoutFacts {
    pub target: String,
    pub representation: Representation,
    pub size: u64,
    pub alignment: u64,
    /// Per-field slots for records, in declaration order; empty otherwise.
    pub fields: Vec<LayoutField>,
    /// Internal plus trailing padding of the whole value.
    pub padding: u64,
    /// For a union: its tag and payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub union: Option<UnionFacts>,
    /// For `Table<T>`: its columns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<TableFacts>,
    /// Whether some bit pattern of the value's size is never a value of
    /// the type (a null pointer, a handle's generation 0), so a union
    /// around it can use that pattern instead of a tag. Not reported.
    #[serde(skip)]
    pub niche: bool,
}

/// A union's tag and payload (02 §07.05).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct UnionFacts {
    /// Bytes of the tag; 0 when a niche replaces it or there is one variant.
    pub tag_size: u64,
    /// Bytes of the largest variant payload.
    pub payload_size: u64,
    /// Where every payload starts.
    pub payload_offset: u64,
    /// Whether a niche of the payload stands for the payload-free variant.
    pub niche: bool,
}

/// A `Table<T>`'s storage (02 §07.01): one column per field, `@flatten`
/// fields split into one column per subfield. A table of a union keeps one
/// such table per variant.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct TableFacts {
    /// `"soa"`: each column is a contiguous array of its element type;
    /// `"soa-per-variant"`: one `"soa"` table per variant of a union.
    pub storage: String,
    pub handles: bool,
    /// The row record's columns; empty for a table of a union.
    pub columns: Vec<ColumnFacts>,
    /// A table of a union: each variant's sub-table, in declaration order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<VariantTableFacts>,
}

/// One variant's sub-table in a table of a union (02 §07.01).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct VariantTableFacts {
    pub name: String,
    /// Its payload's columns; none for a unit variant.
    pub columns: Vec<ColumnFacts>,
}

/// One column: its element's size, alignment and padding. Elements are
/// stored `size` apart, so `padding` is paid once per row.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ColumnFacts {
    /// The field name, `position.x` for a flattened subfield.
    pub name: String,
    pub size: u64,
    pub alignment: u64,
    /// Internal plus trailing padding of one element.
    pub padding: u64,
    /// Whether the column is a subfield of a `@flatten` field.
    pub flattened: bool,
    pub r#type: String,
}

/// The resolved field types and declaration attributes of one record.
#[derive(Clone, Debug, Default)]
pub struct RecordEntry {
    pub fields: Vec<(String, Type)>,
    pub attributes: Vec<Attribute>,
    /// The type parameters' nodes, in order; empty when not generic.
    pub parameters: Vec<NodeKey>,
    /// The fields marked `@flatten`.
    pub flattened: Vec<String>,
    /// Whether it is declared `@handles table`.
    pub handles: bool,
}

/// One union's variants and declaration attributes.
#[derive(Clone, Debug, Default)]
pub struct UnionEntry {
    /// Each variant's name and payload fields; `None` without a payload.
    pub variants: Vec<(String, Option<Fields>)>,
    pub attributes: Vec<Attribute>,
    pub parameters: Vec<NodeKey>,
    /// Its numeric codes, when its variants carry no data.
    pub codes: Option<crate::typecheck::codes::UnionCodes>,
    /// Each variant's fields marked `@flatten`, in a `table` union.
    pub flattened: BTreeMap<String, Vec<String>>,
}

/// A record's or variant's fields, by name, in declaration order.
pub type Fields = Vec<(String, Type)>;

/// Every declared type that has a layout, and the target it is laid out
/// for.
#[derive(Clone, Debug)]
pub struct TypeTable {
    pub records: BTreeMap<SymbolKey, RecordEntry>,
    pub unions: BTreeMap<SymbolKey, UnionEntry>,
    pub target: &'static Target,
    /// The project's trait impls: a field typed `S.Item` (01 §05.06) is the
    /// type the impl for the argument binds.
    pub implementations: std::collections::BTreeSet<crate::typecheck::Implementation>,
}

impl TypeTable {
    /// A field's type with the type's parameters replaced by `map`, and
    /// each projection that made known replaced too.
    pub(crate) fn instantiate(&self, ty: &Type, map: &HashMap<NodeKey, Type>) -> Type {
        crate::typecheck::normalize_projections(
            &crate::typecheck::substitute(ty, map),
            &self.implementations,
        )
    }
}

impl Default for TypeTable {
    fn default() -> Self {
        Self {
            records: BTreeMap::new(),
            unions: BTreeMap::new(),
            target: default_target(),
            implementations: std::collections::BTreeSet::new(),
        }
    }
}

/// A structured rejection: the type has no deterministic layout under the
/// requested representation. `code` carries the catalog diagnostic code
/// (`A0002`, `B0001`, or `B0002`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LayoutError {
    pub code: &'static str,
    pub reason: String,
}

impl LayoutError {
    fn unsupported(reason: impl Into<String>) -> Self {
        Self {
            code: "B0001",
            reason: reason.into(),
        }
    }

    fn invalid_alignment(reason: impl Into<String>) -> Self {
        Self {
            code: "B0002",
            reason: reason.into(),
        }
    }
}

impl std::fmt::Display for LayoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

use algorithms::{finish_record, leaf_layout, pack_record, resolve_field_type};
use helpers::{align_up, parse_alignment, parse_repr, primitive_layout};
pub use layouter::{fields_layout, type_layout};

/// A type as layout, FFI messages and lowered names write it: the type
/// checker's text without module paths, and `?` for a type that has no
/// name there (a function, a closure, a `dyn`, an unknown).
pub fn type_name(ty: &Type) -> String {
    crate::typecheck::layout_type_name(ty)
}

pub fn record_table(
    project: &ResolvedProject,
    types: &TypeCheckOutput,
) -> std::collections::BTreeMap<SymbolKey, RecordEntry> {
    let mut records = std::collections::BTreeMap::new();
    let targets = &project.reference_index;
    for module in &project.modules {
        for declaration in &module.ast.declarations {
            let crate::ast::DeclarationKind::Type(type_decl) = &declaration.kind else {
                continue;
            };
            // A nominal type is laid out as a record of its base, the one
            // field its checked shape has (01 §05.07).
            let fields: &[crate::ast::FieldDeclaration] = match &type_decl.definition {
                crate::ast::TypeDefinition::Record(fields) => fields,
                crate::ast::TypeDefinition::Nominal(_) => &[],
                _ => continue,
            };
            let type_fields = fields;
            let key = SymbolKey {
                module: module.module_path.clone(),
                name: type_decl.name.clone(),
                kind: SymbolKind::Type,
            };
            let shape = types.declared_shapes.get(&key);
            let fields = match shape.map(|shape| &shape.body) {
                Some(crate::typecheck::ShapeBody::Record(checked)) => checked
                    .iter()
                    .map(|field| (field.name.clone(), field.ty.clone()))
                    .collect(),
                _ => fields
                    .iter()
                    .map(|field| {
                        (
                            field.name.clone(),
                            resolve_field_type(field, types, module, targets),
                        )
                    })
                    .collect(),
            };
            records.insert(
                key,
                RecordEntry {
                    fields,
                    attributes: declaration.attributes.clone(),
                    parameters: shape
                        .map(|shape| shape.parameters.clone())
                        .unwrap_or_default(),
                    flattened: type_fields
                        .iter()
                        .filter(|field| field.flatten)
                        .map(|field| field.name.clone())
                        .collect(),
                    handles: type_decl
                        .table
                        .as_ref()
                        .is_some_and(|options| options.handles),
                },
            );
        }
    }
    records
}

/// The records and unions of the project, for layout.
pub fn type_table(project: &ResolvedProject, types: &TypeCheckOutput) -> TypeTable {
    let mut unions = BTreeMap::new();
    for module in &project.modules {
        for declaration in &module.ast.declarations {
            let crate::ast::DeclarationKind::Type(type_decl) = &declaration.kind else {
                continue;
            };
            let key = SymbolKey {
                module: module.module_path.clone(),
                name: type_decl.name.clone(),
                kind: SymbolKind::Type,
            };
            let Some(shape) = types.declared_shapes.get(&key) else {
                continue;
            };
            let crate::typecheck::ShapeBody::Union(variants) = &shape.body else {
                continue;
            };
            let fields = |fields: &Vec<crate::typecheck::ShapeField>| {
                fields
                    .iter()
                    .map(|field| (field.name.clone(), field.ty.clone()))
                    .collect()
            };
            unions.insert(
                key.clone(),
                UnionEntry {
                    variants: variants
                        .iter()
                        .map(|(name, payload)| (name.clone(), payload.as_ref().map(fields)))
                        .collect(),
                    attributes: declaration.attributes.clone(),
                    parameters: shape.parameters.clone(),
                    codes: types.union_codes.get(&key).cloned(),
                    flattened: match &type_decl.definition {
                        crate::ast::TypeDefinition::Union(declared) => declared
                            .iter()
                            .filter_map(|variant| {
                                let fields = variant.fields.as_ref()?;
                                Some((
                                    variant.name.clone(),
                                    fields
                                        .iter()
                                        .filter(|field| field.flatten)
                                        .map(|field| field.name.clone())
                                        .collect(),
                                ))
                            })
                            .collect(),
                        _ => BTreeMap::new(),
                    },
                },
            );
        }
    }
    TypeTable {
        records: record_table(project, types),
        unions,
        target: default_target(),
        implementations: types.implementations.clone(),
    }
}

pub use crate::typecheck::primitive_type;
pub use c_columns::{c_table, CColumn, CColumns, CTable};

mod algorithms;
mod c_columns;
mod helpers;
mod layouter;

#[cfg(test)]
mod tests;
