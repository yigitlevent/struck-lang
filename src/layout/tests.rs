use super::*;
use crate::resolver::SymbolKind;

fn attr(name: &str, arg: Option<AttributeArgument>) -> Attribute {
    Attribute {
        name: name.to_owned(),
        argument_spans: Vec::new(),
        arguments: arg.into_iter().collect(),
        span: crate::source::Span { start: 0, end: 1 },
    }
}
fn key(name: &str) -> SymbolKey {
    SymbolKey {
        module: vec!["a".to_owned()],
        name: name.to_owned(),
        kind: SymbolKind::Type,
    }
}
fn entry(fields: Vec<(&str, Type)>, attributes: Vec<Attribute>) -> RecordEntry {
    RecordEntry {
        fields: fields
            .into_iter()
            .map(|(name, ty)| (name.to_owned(), ty))
            .collect(),
        attributes,
        ..RecordEntry::default()
    }
}
fn i8() -> Type {
    Type::Integer {
        signed: true,
        bits: 8,
    }
}
struct Table(TypeTable);
impl Table {
    fn new() -> Self {
        Self(TypeTable::default())
    }
    fn with(mut self, name: &str, record: RecordEntry) -> Self {
        self.0.records.insert(key(name), record);
        self
    }
}
fn packed(ty: &Type, table: &Table) -> LayoutFacts {
    type_layout(ty, &table.0).expect("layout computes")
}
#[test]
fn accepts_fixed_primitive_sizes() {
    let table = Table::new();
    for (ty, size, alignment) in [
        (
            Type::Integer {
                signed: false,
                bits: 8,
            },
            1u64,
            1u64,
        ),
        (
            Type::Integer {
                signed: true,
                bits: 32,
            },
            4,
            4,
        ),
        (
            Type::Integer {
                signed: true,
                bits: 128,
            },
            16,
            16,
        ),
        (Type::Float { bits: 16 }, 2, 2),
        (Type::Float { bits: 32 }, 4, 4),
        (Type::Float { bits: 64 }, 8, 8),
        (Type::Bool, 1, 1),
        (Type::Char, 4, 4),
        (Type::Isize, 8, 8),
        (Type::Usize, 8, 8),
        (Type::Str, 16, 8),
    ] {
        let facts = packed(&ty, &table);
        assert_eq!((facts.size, facts.alignment), (size, alignment));
        assert!(facts.fields.is_empty());
    }
    assert_eq!(packed(&Type::Unit, &table).size, 0);
    assert_eq!(
        packed(
            &Type::Reference {
                mutable: false,
                target: Box::new(i8())
            },
            &table
        )
        .size,
        default_target().pointer_size
    );
}
#[test]
fn accepts_record_fields_packed_in_declaration_order() {
    let table = Table::new()
        .with("Inner", entry(vec![("a", i8())], vec![]))
        .with(
            "Outer",
            entry(
                vec![
                    ("a", i8()),
                    (
                        "b",
                        Type::Integer {
                            signed: true,
                            bits: 64,
                        },
                    ),
                    ("c", Type::Float { bits: 32 }),
                    ("d", Type::Named(key("Inner"), Vec::new())),
                ],
                vec![],
            ),
        );
    let facts = packed(&Type::Named(key("Outer"), Vec::new()), &table);
    assert_eq!(facts.representation, Representation::Struck);
    assert_eq!((facts.size, facts.alignment, facts.padding), (24, 8, 10));
    assert_eq!(
        facts
            .fields
            .iter()
            .map(|f| (f.name.as_str(), f.offset, f.size, f.padding))
            .collect::<Vec<_>>(),
        vec![
            ("a", 0u64, 1u64, 0u64),
            ("b", 8, 8, 7),
            ("c", 16, 4, 0),
            ("d", 20, 1, 0)
        ]
    );
}
// 06 §15.09.06: an `f16` is 2 bytes, aligned to 2, in a record as alone.
#[test]
fn accepts_f16_fields_at_two_bytes() {
    let table = Table::new().with(
        "Vertex",
        entry(
            vec![
                ("u", Type::Float { bits: 16 }),
                ("v", Type::Float { bits: 16 }),
                ("w", i8()),
            ],
            vec![],
        ),
    );
    let facts = packed(&Type::Named(key("Vertex"), Vec::new()), &table);
    assert_eq!((facts.size, facts.alignment), (6, 2), "{facts:?}");
    assert_eq!(
        facts.fields.iter().map(|f| f.offset).collect::<Vec<_>>(),
        vec![0, 2, 4]
    );
}
#[test]
fn accepts_repr_c_as_the_c_representation_guarantee() {
    let table = Table::new().with(
        "Vec3",
        entry(
            vec![
                ("x", Type::Float { bits: 32 }),
                ("y", Type::Float { bits: 32 }),
                ("z", Type::Float { bits: 32 }),
            ],
            vec![attr(
                "repr",
                Some(AttributeArgument::Identifier("C".to_owned())),
            )],
        ),
    );
    let facts = packed(&Type::Named(key("Vec3"), Vec::new()), &table);
    assert_eq!(facts.representation, Representation::C);
    assert_eq!((facts.size, facts.alignment), (12, 4));
}
#[test]
fn accepts_an_align_that_raises_the_effective_alignment_and_size() {
    let table = Table::new()
        .with(
            "Vec3",
            entry(
                vec![
                    ("x", Type::Float { bits: 32 }),
                    ("y", Type::Float { bits: 32 }),
                    ("z", Type::Float { bits: 32 }),
                ],
                vec![attr(
                    "align",
                    Some(AttributeArgument::Literal(Literal::Integer(
                        "16".to_owned(),
                    ))),
                )],
            ),
        )
        .with(
            "Embedded",
            entry(vec![("v", Type::Named(key("Vec3"), Vec::new()))], vec![]),
        );
    let facts = packed(&Type::Named(key("Vec3"), Vec::new()), &table);
    assert_eq!((facts.size, facts.alignment, facts.padding), (16, 16, 4));
    // The embedded field inherits the aligned record's alignment.
    let facts = packed(&Type::Named(key("Embedded"), Vec::new()), &table);
    assert_eq!((facts.size, facts.alignment), (16, 16));
}
#[test]
fn accepts_a_nested_align_on_embedded_record_fields() {
    let table = Table::new()
        .with(
            "Padded",
            entry(
                vec![
                    ("x", Type::Float { bits: 32 }),
                    ("y", Type::Float { bits: 32 }),
                    ("z", Type::Float { bits: 32 }),
                ],
                vec![attr(
                    "align",
                    Some(AttributeArgument::Literal(Literal::Integer(
                        "16".to_owned(),
                    ))),
                )],
            ),
        )
        .with(
            "Holder",
            entry(vec![("p", Type::Named(key("Padded"), Vec::new()))], vec![]),
        );
    let facts = packed(&Type::Named(key("Holder"), Vec::new()), &table);
    assert_eq!(facts.fields[0].alignment, 16);
    assert_eq!(facts.size, 16);
    // Embedding under @repr(C) on the *holder* does not change the
    // embedded field's own alignment.
    let table = table.with(
        "CHolder",
        entry(
            vec![("p", Type::Named(key("Padded"), Vec::new()))],
            vec![attr(
                "repr",
                Some(AttributeArgument::Identifier("C".to_owned())),
            )],
        ),
    );
    let facts = packed(&Type::Named(key("CHolder"), Vec::new()), &table);
    assert_eq!(facts.representation, Representation::C);
    assert_eq!(facts.fields[0].alignment, 16);
}
#[test]
fn rejects_invalid_alignment_requests() {
    let invalid = |text: &str| {
        Table::new().with(
            "Vec3",
            entry(
                vec![("x", Type::Float { bits: 32 })],
                vec![attr(
                    "align",
                    Some(AttributeArgument::Literal(Literal::Integer(
                        text.to_owned(),
                    ))),
                )],
            ),
        )
    };
    // Non-power-of-two, above maximum, zero, and below the natural
    // alignment of a field are all `layout.invalid_alignment` (B0002).
    for text in ["3", "32", "0", "1"] {
        let table = invalid(text);
        let err = type_layout(&Type::Named(key("Vec3"), Vec::new()), &table.0).unwrap_err();
        assert_eq!(err.code, "B0002", "text `{text}`: {err}");
    }
}
#[test]
fn rejects_unsupported_type_shapes() {
    let table = Table::new();
    // A mutable reference is a pointer, like a shared one.
    let pointer = type_layout(
        &Type::Reference {
            mutable: true,
            target: Box::new(i8()),
        },
        &table.0,
    )
    .expect("a reference is laid out");
    assert_eq!((pointer.size, pointer.alignment), (8, 8));
    // A function value is one code pointer.
    let function = type_layout(&Type::Function(vec![i8()], Box::new(Type::Unit)), &table.0)
        .expect("a function value is laid out");
    assert_eq!((function.size, function.alignment), (8, 8));
    // A `dyn Fn` has no size of its own.
    let err = type_layout(
        &Type::DynamicFunction {
            parameters: Vec::new(),
            result: Box::new(Type::Unit),
            effects: crate::effect::EffectSet::EMPTY,
            capabilities: Default::default(),
        },
        &table.0,
    )
    .unwrap_err();
    assert_eq!(err.code, "B0001");
    // Resolved name that is not a plain record (unknown to the record table).
    let err = type_layout(&Type::Named(key("NotARecord"), Vec::new()), &table.0).unwrap_err();
    assert_eq!(err.code, "B0001");
}
#[test]
fn rejects_invalid_repr_arguments() {
    let bad_repr = |args: Vec<AttributeArgument>| {
        Table::new().with(
            "Vec3",
            entry(
                vec![("x", Type::Float { bits: 32 })],
                vec![attr("repr", args.into_iter().next())],
            ),
        )
    };
    // Missing argument.
    let table = bad_repr(vec![]);
    let err = type_layout(&Type::Named(key("Vec3"), Vec::new()), &table.0).unwrap_err();
    assert_eq!(err.code, "B0001");
    // Non-C representation.
    let table = bad_repr(vec![AttributeArgument::Identifier("packed".to_owned())]);
    let err = type_layout(&Type::Named(key("Vec3"), Vec::new()), &table.0).unwrap_err();
    assert_eq!(err.code, "B0001");
}

// `char` is a 4-byte Unicode scalar with 4-byte alignment.
#[test]
fn accepts_char_alignment_in_a_record() {
    let table = Table::new().with(
        "Glyph",
        entry(
            vec![
                (
                    "tag",
                    Type::Integer {
                        signed: false,
                        bits: 8,
                    },
                ),
                ("value", Type::Char),
            ],
            Vec::new(),
        ),
    );
    let facts = packed(&Type::Named(key("Glyph"), Vec::new()), &table);
    assert_eq!((facts.size, facts.alignment, facts.padding), (8, 4, 3));
    assert_eq!(facts.fields[1].offset, 4);
}

// Each record is packed once. Every level holds the next
// one twice, so repacking at each level would take 4^20 steps.
#[test]
fn accepts_deeply_nested_records_laid_out_once_per_record() {
    let depth = 20;
    let mut table = Table::new().with(&format!("R{depth}"), entry(vec![("v", i8())], Vec::new()));
    for level in (0..depth).rev() {
        let inner = Type::Named(key(&format!("R{}", level + 1)), Vec::new());
        table = table.with(
            &format!("R{level}"),
            entry(
                vec![("a", inner.clone()), ("b", inner)],
                vec![attr(
                    "align",
                    Some(AttributeArgument::Literal(Literal::Integer("1".to_owned()))),
                )],
            ),
        );
    }
    let facts = packed(&Type::Named(key("R0"), Vec::new()), &table);
    assert_eq!(facts.size, 1 << depth);
}

// A requested alignment pads the end, not the fields.
#[test]
fn accepts_a_requested_alignment_that_moves_no_field_offset() {
    let table = Table::new().with(
        "Pair",
        entry(
            vec![("a", i8()), ("b", i8())],
            vec![attr(
                "align",
                Some(AttributeArgument::Literal(Literal::Integer("8".to_owned()))),
            )],
        ),
    );
    let facts = packed(&Type::Named(key("Pair"), Vec::new()), &table);
    assert_eq!((facts.size, facts.alignment, facts.padding), (8, 8, 6));
    assert_eq!((facts.fields[0].offset, facts.fields[1].offset), (0, 1));
}

/// A second target, for tests only: 4-byte pointers, an 8-byte `i128`
/// alignment and an 8-byte largest alignment. Layout
/// reads every one of these from the entry it is given.
const NARROW: Target = Target {
    triple: "test-narrow",
    pointer_size: 4,
    max_alignment: 8,
    int128_alignment: 8,
    c_abis: &["C"],
    c_extends_narrow: true,
};

/// 05 §14.01.01: `struck init` writes the machine's own triple when the
/// table has it, and the first entry otherwise.
#[test]
fn accepts_the_host_target_for_a_machine_the_table_holds() {
    let host = |arch, os| crate::target::host_target_for(arch, os).triple;
    assert_eq!(host("aarch64", "linux"), "aarch64-unknown-linux-gnu");
    assert_eq!(host("x86_64", "linux"), "x86_64-unknown-linux-gnu");
    assert_eq!(
        host("riscv64", "linux"),
        "x86_64-unknown-linux-gnu",
        "not in the table"
    );
    assert_eq!(
        host("x86_64", "freebsd"),
        "x86_64-unknown-linux-gnu",
        "not in the table"
    );
}

#[test]
fn accepts_x86_64_and_arm64_linux_as_the_entries_of_the_target_table() {
    let triples: Vec<&str> = TARGETS.iter().map(|target| target.triple).collect();
    assert_eq!(
        triples,
        ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]
    );
    let host = target("x86_64-unknown-linux-gnu").expect("in the table");
    assert_eq!(
        (host.pointer_size, host.max_alignment, host.int128_alignment),
        (8, 16, 16)
    );
    assert!(
        std::ptr::eq(default_target(), host),
        "the default is the first entry"
    );
    let arm = target("aarch64-unknown-linux-gnu").expect("in the table");
    assert_eq!(
        (
            arm.pointer_size,
            arm.max_alignment,
            arm.int128_alignment,
            arm.c_abis
        ),
        (8, 16, 16, &["C"][..])
    );
    assert!(target("aarch64-apple-darwin").is_none());
}

#[test]
fn accepts_layout_facts_from_the_target_it_is_given() {
    let reference = Type::Reference {
        mutable: false,
        target: Box::new(i8()),
    };
    let wide = Type::Integer {
        signed: true,
        bits: 128,
    };
    let mut table = Table::new()
        .with("Pair", entry(vec![("a", i8()), ("r", reference)], vec![]))
        .with("Wide", entry(vec![("a", i8()), ("w", wide)], vec![]))
        .with(
            "Aligned",
            entry(
                vec![("a", i8())],
                vec![attr(
                    "align",
                    Some(AttributeArgument::Literal(Literal::Integer(
                        "16".to_owned(),
                    ))),
                )],
            ),
        );
    let named = |name: &str| Type::Named(key(name), Vec::new());
    // The same declarations on the table's own target.
    let host = packed(&named("Pair"), &table);
    assert_eq!(
        (host.size, host.target.as_str()),
        (16, "x86_64-unknown-linux-gnu")
    );
    assert_eq!(packed(&named("Wide"), &table).size, 32);
    assert!(type_layout(&named("Aligned"), &table.0).is_ok());
    // And on the narrow one.
    table.0.target = &NARROW;
    let pair = packed(&named("Pair"), &table);
    assert_eq!(
        (pair.size, pair.alignment, pair.target.as_str()),
        (8, 4, "test-narrow"),
        "{pair:?}"
    );
    let str_ref = Type::Reference {
        mutable: false,
        target: Box::new(Type::Str),
    };
    assert_eq!(packed(&str_ref, &table).size, 8);
    assert_eq!(packed(&named("Wide"), &table).size, 24);
    let error = type_layout(&named("Aligned"), &table.0).unwrap_err();
    assert_eq!(error.code, "B0002", "{error:?}");
}

#[test]
fn accepts_the_type_checkers_primitives() {
    for name in [
        "unit", "never", "bool", "char", "str", "i8", "u128", "isize", "f64",
    ] {
        let ty = primitive_type(name);
        assert!(ty.is_some(), "no primitive {name}");
        assert_eq!(type_name(&ty.unwrap()), name);
    }
    assert!(primitive_type("Point").is_none());
}

#[test]
fn accepts_type_names_without_modules_or_callables() {
    let point = Type::Named(key("Point"), vec![i8()]);
    assert_eq!(type_name(&point), "Point<i8>");
    assert_eq!(crate::typecheck::display_type(&point), "a:Point<i8>");
    let function = Type::Function(vec![i8()], Box::new(Type::Unit));
    assert_eq!(type_name(&function), "?");
    assert_eq!(type_name(&Type::Error), "?");
    let nested = Type::Tuple(vec![
        Type::Reference {
            mutable: true,
            target: Box::new(point),
        },
        function,
    ]);
    assert_eq!(type_name(&nested), "(&mut Point<i8>, ?)");
}
