//! Lays out types against one `TypeTable`: records,
//! unions with niches and numeric codes, tuples, generic instantiations
//! with their arguments, and the prelude types whose layout is specified
//! (02 §07.05). Every fact is exact; a type without a specified layout is a
//! `B0001` error, never an estimate.

use super::*;
use crate::project::PRELUDE_MODULE;

pub fn type_layout(ty: &Type, table: &TypeTable) -> Result<LayoutFacts, LayoutError> {
    Layouter {
        table,
        visiting: Vec::new(),
        cache: BTreeMap::new(),
    }
    .layout_of(ty)
}

/// The layout of a record with `fields` in order and natural alignment:
/// a closure's environment.
pub fn fields_layout(
    fields: &[(String, Type)],
    table: &TypeTable,
) -> Result<LayoutFacts, LayoutError> {
    let mut layouter = Layouter {
        table,
        visiting: Vec::new(),
        cache: BTreeMap::new(),
    };
    let (natural, end) = pack_record(fields, &mut layouter)?;
    let alignment = natural.alignment;
    finish_record(natural, end, alignment)
}

/// Each type is laid out once and cached, so nested types cost time
/// linear in the number of distinct types.
pub(super) struct Layouter<'a> {
    table: &'a TypeTable,
    /// The types being laid out, so a type that contains itself is an
    /// error instead of unbounded recursion.
    visiting: Vec<Type>,
    cache: BTreeMap<Type, Result<LayoutFacts, LayoutError>>,
}

/// The prelude types that are declared `{}` and laid out here.
const PRELUDE_OPAQUE: [&str; 17] = [
    "Box",
    "Vec",
    "String",
    "Array",
    "Slice",
    "Global",
    "Arena",
    "Table",
    "Row",
    "RowMut",
    "Handle",
    "Sequence",
    "RawBuffer",
    "RawShared",
    "RawThread",
    "Pointer",
    "PointerMut",
];

impl Layouter<'_> {
    pub(super) fn target(&self) -> &'static Target {
        self.table.target
    }

    pub(super) fn layout_of(&mut self, ty: &Type) -> Result<LayoutFacts, LayoutError> {
        match ty {
            Type::Unit
            | Type::Bool
            | Type::Char
            | Type::Str
            | Type::Integer { .. }
            | Type::Isize
            | Type::Usize
            | Type::Float { .. } => leaf_layout(ty, self.table.target),
            Type::Reference { target, .. } => Ok(pointer(
                self.table.target,
                if is_unsized(target) { 2 } else { 1 },
            )),
            Type::Named(..) | Type::Tuple(_) => self.composite(ty),
            Type::Parameter { .. } => Err(LayoutError::unsupported(
                "a type parameter has no layout of its own",
            )),
            Type::Projection { .. } => Err(LayoutError::unsupported(
                "an associated type of a type parameter has no layout of its own",
            )),
            Type::Never => Err(LayoutError::unsupported("`never` has no values to lay out")),
            Type::Length(_) => Err(LayoutError::unsupported("a length is not a type of values")),
            // A function value is the address of its code.
            Type::Function(..) => Ok(pointer(self.table.target, 1)),
            Type::Closure { .. } => Err(LayoutError::unsupported(
                "a closure is its environment: `symbol.inspect` lays out each lambda's",
            )),
            Type::DynamicFunction { .. } => Err(LayoutError::unsupported(
                "a `dyn Fn` has no size of its own; a reference to one is two pointers",
            )),
            Type::DynamicTrait { .. } => Err(LayoutError::unsupported(
                "a `dyn` trait type has no size of its own",
            )),
            Type::Variable(_) | Type::Error => Err(LayoutError::unsupported(
                "unresolved or inferred types cannot be inspected",
            )),
        }
    }

    /// A named type or a tuple, cached and guarded against containing
    /// itself.
    fn composite(&mut self, ty: &Type) -> Result<LayoutFacts, LayoutError> {
        if let Some(cached) = self.cache.get(ty) {
            return cached.clone();
        }
        if self.visiting.contains(ty) {
            return Err(LayoutError::unsupported(format!(
                "`{}` contains itself by value and has no finite size",
                type_name(ty)
            )));
        }
        self.visiting.push(ty.clone());
        let facts = match ty {
            Type::Tuple(elements) => self.tuple(elements),
            Type::Named(key, arguments) => self.named(key, arguments),
            _ => unreachable!("only named types and tuples are composite"),
        };
        self.visiting.pop();
        self.cache.insert(ty.clone(), facts.clone());
        facts
    }

    /// A tuple is a record whose fields are its elements in order, named
    /// `0`, `1`, ….
    fn tuple(&mut self, elements: &[Type]) -> Result<LayoutFacts, LayoutError> {
        let fields: Vec<(String, Type)> = elements
            .iter()
            .enumerate()
            .map(|(index, element)| (index.to_string(), element.clone()))
            .collect();
        let (natural, end) = pack_record(&fields, self)?;
        let alignment = natural.alignment;
        finish_record(natural, end, alignment)
    }

    fn named(&mut self, key: &SymbolKey, arguments: &[Type]) -> Result<LayoutFacts, LayoutError> {
        if key.module == [PRELUDE_MODULE] && PRELUDE_OPAQUE.contains(&key.name.as_str()) {
            return self.prelude(&key.name, arguments);
        }
        let table = self.table;
        if let Some(entry) = table.records.get(key) {
            let map = instantiate(&key.name, &entry.parameters, arguments)?;
            let fields: Vec<(String, Type)> = entry
                .fields
                .iter()
                .map(|(name, ty)| (name.clone(), table.instantiate(ty, &map)))
                .collect();
            return self.record_layout(&fields, &entry.attributes);
        }
        if let Some(entry) = table.unions.get(key) {
            let map = instantiate(&key.name, &entry.parameters, arguments)?;
            return self.union_layout(entry, &map);
        }
        Err(LayoutError::unsupported(
            "the requested type is not a plain record",
        ))
    }

    fn record_layout(
        &mut self,
        fields: &[(String, Type)],
        attributes: &[Attribute],
    ) -> Result<LayoutFacts, LayoutError> {
        let representation = parse_repr(attributes)?;
        let requested = parse_alignment(attributes, self.table.target)?;
        let (natural, end) = pack_record(fields, self)?;
        let alignment = requested_alignment(requested, natural.alignment)?;
        let mut facts = finish_record(natural, end, alignment)?;
        facts.representation = representation;
        Ok(facts)
    }

    /// A tag plus the largest payload (02 §07.05). A union of one payload
    /// variant holding a niche and one variant without a payload uses the
    /// niche instead of a tag; a union with numeric codes is exactly its
    /// `@repr` integer. `@repr(C)` uses a C `int` tag and no niche.
    fn union_layout(
        &mut self,
        entry: &UnionEntry,
        map: &HashMap<NodeKey, Type>,
    ) -> Result<LayoutFacts, LayoutError> {
        let representation = parse_repr(&entry.attributes)?;
        let requested = parse_alignment(&entry.attributes, self.table.target)?;
        let mut payloads = Vec::new();
        for (_, fields) in &entry.variants {
            let Some(fields) = fields else {
                continue;
            };
            let fields: Vec<(String, Type)> = fields
                .iter()
                .map(|(name, ty)| (name.clone(), self.table.instantiate(ty, map)))
                .collect();
            let (natural, end) = pack_record(&fields, self)?;
            let alignment = natural.alignment;
            payloads.push(finish_record(natural, end, alignment)?);
        }
        let payload_size = payloads
            .iter()
            .map(|payload| payload.size)
            .max()
            .unwrap_or(0);
        let payload_alignment = payloads
            .iter()
            .map(|payload| payload.alignment)
            .max()
            .unwrap_or(1);
        let uses_niche = representation == Representation::Struck
            && entry.codes.is_none()
            && entry.variants.len() == 2
            && payloads.len() == 1
            && payloads[0].niche;
        let (tag_size, tag_alignment) = if uses_niche {
            (0, 1)
        } else if let Some(codes) = &entry.codes {
            primitive_layout(&type_name(&codes.repr), self.table.target)
                .ok_or_else(|| LayoutError::unsupported("a numeric code type without a size"))?
        } else if representation == Representation::C {
            (4, 4)
        } else {
            match entry.variants.len() {
                0 | 1 => (0, 1),
                2..=256 => (1, 1),
                257..=65_536 => (2, 2),
                _ => (4, 4),
            }
        };
        let payload_offset = align_up(tag_size, payload_alignment).ok_or_else(overflow)?;
        let end = payload_offset
            .checked_add(payload_size)
            .ok_or_else(overflow)?;
        let natural = tag_alignment.max(payload_alignment);
        let alignment = requested_alignment(requested, natural)?;
        let size = align_up(end, alignment).ok_or_else(overflow)?;
        Ok(LayoutFacts {
            target: self.table.target.triple.to_owned(),
            representation,
            size,
            alignment,
            fields: Vec::new(),
            padding: size - tag_size - payload_size,
            union: Some(UnionFacts {
                tag_size,
                payload_size,
                payload_offset,
                niche: uses_niche,
            }),
            table: None,
            niche: false,
        })
    }

    /// The prelude types `{}` declares (02 §07.03, §07.05): a box is one
    /// pointer, a `Vec`, `String` or table header a pointer, a length and
    /// a capacity, a handle a `u32` slot and a `u32` generation, and an
    /// array its elements in a row. Only the global allocator is laid
    /// out; an arena's layout is not specified.
    fn prelude(&mut self, name: &str, arguments: &[Type]) -> Result<LayoutFacts, LayoutError> {
        let global = |index: usize| match arguments.get(index) {
            None => true,
            Some(Type::Named(key, _)) => key.module == [PRELUDE_MODULE] && key.name == "Global",
            Some(_) => false,
        };
        let in_arena = || {
            Err(LayoutError::unsupported(format!(
                "a `{name}` in an allocator other than `Global` has no specified layout"
            )))
        };
        match name {
            "Global" => leaf_layout(&Type::Unit, self.table.target),
            "Box" if global(1) => Ok(pointer(
                self.table.target,
                if arguments.first().is_some_and(is_unsized) {
                    2
                } else {
                    1
                },
            )),
            "Vec" | "String" if global(if name == "Vec" { 1 } else { 0 }) => {
                Ok(header(self.table.target, 0))
            }
            "Table" if global(1) => self.table_layout(arguments.first()),
            // A buffer's address may be null, so it gives no niche
            // (04 §11.03 "Layout rules").
            "RawBuffer" if global(1) => Ok(LayoutFacts {
                niche: false,
                ..pointer(self.table.target, 1)
            }),
            // An address that is never null, so `Option` of one is one word (02 §06.06).
            "Pointer" | "PointerMut" => Ok(pointer(self.table.target, 1)),
            "RawShared" | "RawThread" => Ok(LayoutFacts {
                // As a buffer: its address gives no niche (04 §11.03 "Layout rules").
                niche: false,
                ..pointer(self.table.target, 1)
            }),
            "Box" | "Vec" | "String" | "Table" | "RawBuffer" => in_arena(),
            "Handle" => Ok(handle(self.table.target)),
            "Array" => {
                let (Some(element), Some(Type::Length(length))) =
                    (arguments.first(), arguments.get(1))
                else {
                    return Err(LayoutError::unsupported("an array needs a constant length"));
                };
                let element = self.layout_of(element)?;
                let size = element.size.checked_mul(*length).ok_or_else(overflow)?;
                Ok(LayoutFacts {
                    size,
                    alignment: element.alignment,
                    padding: element.padding.saturating_mul(*length),
                    ..leaf_layout(&Type::Unit, self.table.target)?
                })
            }
            "Slice" => Err(LayoutError::unsupported(
                "a slice is unsized: only a reference to one is a value",
            )),
            _ => Err(LayoutError::unsupported(format!(
                "`{name}` has no specified layout"
            ))),
        }
    }

    /// `Table<T>`: a header (and, for `@handles`, the handle bookkeeping
    /// after it), and one column per field of `T`, each flattened field
    /// one per subfield (02 §07.01).
    fn table_layout(&mut self, row: Option<&Type>) -> Result<LayoutFacts, LayoutError> {
        let table = self.table;
        let Some(Type::Named(key, arguments)) = row else {
            return Err(LayoutError::unsupported("a table's row type is a record"));
        };
        if let Some(union) = table.unions.get(key) {
            return self.union_table_layout(union);
        }
        let Some(entry) = table.records.get(key) else {
            return Err(LayoutError::unsupported("a table's row type is a record"));
        };
        let map = instantiate(&key.name, &entry.parameters, arguments)?;
        let columns = self.columns(&entry.fields, &entry.flattened, &map)?;
        let mut facts = header(self.table.target, 0);
        if entry.handles {
            facts.size += handle_book_size(self.table.target);
        }
        facts.table = Some(TableFacts {
            storage: "soa".to_owned(),
            handles: entry.handles,
            columns,
            variants: Vec::new(),
        });
        Ok(facts)
    }

    /// `Table<Shape>` of a union: one table header per variant, each
    /// variant's payload split into its own columns (02 §07.01).
    fn union_table_layout(&mut self, union: &UnionEntry) -> Result<LayoutFacts, LayoutError> {
        let mut variants = Vec::new();
        for (name, fields) in &union.variants {
            let flattened = union.flattened.get(name).cloned().unwrap_or_default();
            let columns = match fields {
                Some(fields) => self.columns(fields, &flattened, &HashMap::new())?,
                None => Vec::new(),
            };
            variants.push(VariantTableFacts {
                name: name.clone(),
                columns,
            });
        }
        let words = 3 * variants.len() as u64;
        let mut facts = LayoutFacts {
            niche: false,
            ..pointer(self.table.target, words.max(1))
        };
        facts.table = Some(TableFacts {
            storage: "soa-per-variant".to_owned(),
            handles: false,
            columns: Vec::new(),
            variants,
        });
        Ok(facts)
    }

    /// The columns of a row's fields: one per field, a `@flatten` field
    /// one per subfield.
    fn columns(
        &mut self,
        fields: &[(String, Type)],
        flattened_fields: &[String],
        map: &HashMap<NodeKey, Type>,
    ) -> Result<Vec<ColumnFacts>, LayoutError> {
        let table = self.table;
        let mut columns = Vec::new();
        for (name, ty) in fields {
            let ty = table.instantiate(ty, map);
            let flattened = flattened_fields.contains(name);
            let subfields = match (&ty, flattened) {
                (Type::Named(inner, inner_arguments), true) => {
                    let Some(inner_entry) = table.records.get(inner) else {
                        return Err(LayoutError::unsupported("a flattened field is a record"));
                    };
                    let inner_map =
                        instantiate(&inner.name, &inner_entry.parameters, inner_arguments)?;
                    inner_entry
                        .fields
                        .iter()
                        .map(|(subfield, ty)| {
                            (
                                format!("{name}.{subfield}"),
                                table.instantiate(ty, &inner_map),
                            )
                        })
                        .collect()
                }
                _ => vec![(name.clone(), ty)],
            };
            for (column, ty) in subfields {
                let element = self.layout_of(&ty)?;
                columns.push(ColumnFacts {
                    name: column,
                    size: element.size,
                    alignment: element.alignment,
                    padding: element.padding,
                    flattened,
                    r#type: type_name(&ty),
                });
            }
        }
        Ok(columns)
    }
}

/// Maps each type parameter of `name` to its argument.
pub(super) fn instantiate(
    name: &str,
    parameters: &[NodeKey],
    arguments: &[Type],
) -> Result<HashMap<NodeKey, Type>, LayoutError> {
    if parameters.len() != arguments.len() {
        return Err(LayoutError::unsupported(if arguments.is_empty() {
            format!("`{name}` is generic: name it with its type arguments, as `{name}<…>`")
        } else {
            format!(
                "`{name}` takes {} type arguments, not {}",
                parameters.len(),
                arguments.len()
            )
        }));
    }
    Ok(parameters
        .iter()
        .copied()
        .zip(arguments.iter().cloned())
        .collect())
}

fn requested_alignment(requested: Option<u64>, natural: u64) -> Result<u64, LayoutError> {
    match requested {
        Some(requested) if requested < natural => Err(LayoutError::invalid_alignment(format!(
            "requested alignment {requested} is below the type's natural alignment ({natural})"
        ))),
        Some(requested) => Ok(requested),
        None => Ok(natural),
    }
}

/// Whether only a reference to `ty` is a value, making the reference a
/// pointer and a length or vtable.
fn is_unsized(ty: &Type) -> bool {
    match ty {
        Type::Str | Type::DynamicTrait { .. } | Type::DynamicFunction { .. } => true,
        Type::Named(key, _) => key.module == [PRELUDE_MODULE] && key.name == "Slice",
        _ => false,
    }
}

/// `words` pointer-sized words, the first a non-null pointer.
fn pointer(target: &Target, words: u64) -> LayoutFacts {
    LayoutFacts {
        target: target.triple.to_owned(),
        representation: Representation::Struck,
        size: target.pointer_size * words,
        alignment: target.pointer_size,
        fields: Vec::new(),
        padding: 0,
        union: None,
        table: None,
        niche: true,
    }
}

/// A pointer, a length and a capacity, `extra` times more for further
/// arrays a value owns.
fn header(target: &Target, extra: u64) -> LayoutFacts {
    LayoutFacts {
        niche: false,
        ..pointer(target, 3 * (1 + extra))
    }
}

/// The prelude's `HandleBook`, a `@handles` table's bookkeeping
/// (04 §11.02.18): two arrays and their capacities, then two `u32` counts.
fn handle_book_size(target: &Target) -> u64 {
    let size = 4 * target.pointer_size + 8;
    size.div_ceil(target.pointer_size) * target.pointer_size
}

/// A `u32` slot and a `u32` generation that is never 0.
fn handle(target: &Target) -> LayoutFacts {
    let field = |name: &str, offset| LayoutField {
        name: name.to_owned(),
        offset,
        size: 4,
        padding: 0,
        alignment: 4,
        r#type: "u32".to_owned(),
        field_type: Some(Type::Integer {
            signed: false,
            bits: 32,
        }),
    };
    LayoutFacts {
        target: target.triple.to_owned(),
        representation: Representation::Struck,
        size: 8,
        alignment: 4,
        fields: vec![field("slot", 0), field("generation", 4)],
        padding: 0,
        union: None,
        table: None,
        niche: true,
    }
}

fn overflow() -> LayoutError {
    LayoutError::unsupported("the layout overflows the address space")
}
