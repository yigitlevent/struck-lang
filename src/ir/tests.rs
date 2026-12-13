use super::*;
use std::collections::BTreeSet;
use std::path::PathBuf;

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ir")
}

fn goldens() -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = std::fs::read_dir(golden_dir())
        .expect("tests/fixtures/ir exists")
        .map(|entry| entry.expect("readable entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ir"))
        .map(|path| {
            let text = std::fs::read_to_string(&path).expect("readable golden");
            (
                path.file_name().unwrap().to_string_lossy().into_owned(),
                text,
            )
        })
        .collect();
    files.sort();
    files
}

fn parse(text: &str) -> Module {
    parse_module(text).unwrap_or_else(|error| panic!("parses: {error}"))
}

/// The verifier's error kinds for a module.
fn errors(text: &str) -> Vec<VerifyErrorKind> {
    match verify(&parse(text)) {
        Ok(()) => Vec::new(),
        Err(errors) => errors.into_iter().map(|error| error.kind).collect(),
    }
}

fn assert_rejected(text: &str, kind: VerifyErrorKind) {
    let found = errors(text);
    assert!(
        found.contains(&kind),
        "expected {kind:?}, got {found:?} for\n{text}"
    );
}

#[test]
fn accepts_each_golden_parsing_verifying_and_printing_back_unchanged() {
    let goldens = goldens();
    assert!(
        goldens.len() >= 5,
        "goldens {:?}",
        goldens.iter().map(|g| &g.0).collect::<Vec<_>>()
    );
    for (name, text) in goldens {
        let module = parse_module(&text).unwrap_or_else(|error| panic!("{name}:{error}"));
        if let Err(errors) = verify(&module) {
            let errors: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
            panic!("{name} doesn't verify: {errors:#?}");
        }
        let printed = print_module(&module);
        assert!(
            printed == text,
            "{name} prints back differently:\n{printed}"
        );
    }
}

/// Every IR construct, by name; [`constructs`] gives the ones a module uses.
const CONSTRUCTS: &[&str] = &[
    "file",
    "record",
    "record_repr_c",
    "record_align",
    "record_flatten",
    "union",
    "union_codes",
    "type_drop",
    "dyn",
    "vtable",
    "vtable_drop",
    "global",
    "global_mut",
    "global_import",
    "global_export",
    "extern",
    "function_export_c",
    "instance",
    "loc",
    "local_name",
    "assign",
    "drop",
    "goto",
    "branch",
    "switch",
    "call_direct",
    "call_indirect",
    "call_dynamic",
    "call_never",
    "return",
    "abort_overflow",
    "abort_divide_by_zero",
    "abort_bounds",
    "abort_panic",
    "abort_boundary",
    "abort_unreachable",
    "copy",
    "move",
    "const_unit",
    "const_bool",
    "const_char",
    "const_int",
    "const_float",
    "const_str",
    "const_bytes",
    "const_fn",
    "binary",
    "checked",
    "neg",
    "not",
    "floor",
    "ceil",
    "round",
    "trunc",
    "compare",
    "cast_int_to_int",
    "cast_int_to_float",
    "cast_float_to_int",
    "cast_float_to_float",
    "cast_array_to_slice",
    "ref",
    "ref_mut",
    "aggregate_record",
    "aggregate_tuple",
    "aggregate_variant",
    "aggregate_array",
    "aggregate_box",
    "repeat",
    "free",
    "type_box",
    "type_buffer",
    "resize",
    "move_slots",
    "atomic_store",
    "empty_buffer",
    "make_slice",
    "make_slice_mut",
    "make_str",
    "collection_list",
    "collection_text",
    "collection_arena",
    "type_arena_box",
    "type_arena_buffer",
    "empty_buffer_in",
    "reserve",
    "try_resize",
    "collection_table",
    "collection_handles",
    "collection_handle",
    "collection_cell",
    "table_resize",
    "try_table_resize",
    "column",
    "discriminant",
    "atomic_load",
    "atomic_rmw",
    "cmpxchg",
    "make_dyn",
    "length",
    "field",
    "variant",
    "deref",
    "index",
    "type_ptr",
    "type_array",
    "type_slice",
    "type_str",
    "type_tuple",
    "type_fn",
    "type_dyn",
    "type_named",
    "type_float",
    "type_char",
    "type_never",
];

fn constructs(module: &Module) -> BTreeSet<&'static str> {
    let mut found = BTreeSet::new();
    let mut add = |name: &'static str| {
        found.insert(name);
    };
    if !module.files.is_empty() {
        add("file");
    }
    let mut types = Vec::new();
    for def in &module.types {
        match def.collection {
            Some(crate::ir::Collection::List) => add("collection_list"),
            Some(crate::ir::Collection::Text) => add("collection_text"),
            Some(crate::ir::Collection::Arena) => add("collection_arena"),
            Some(crate::ir::Collection::Table(_)) => add("collection_table"),
            Some(crate::ir::Collection::Handles) => add("collection_handles"),
            Some(crate::ir::Collection::Handle) => add("collection_handle"),
            Some(crate::ir::Collection::Cell) => add("collection_cell"),
            None => {}
        }
        if def.drop.is_some() {
            add("type_drop");
        }
        match (&def.kind, def.repr) {
            (TypeDefKind::Record(fields), repr) => {
                if def.align.is_some() {
                    add("record_align");
                }
                if !def.flatten.is_empty() {
                    add("record_flatten");
                }
                add(if repr == Repr::C {
                    "record_repr_c"
                } else {
                    "record"
                });
                types.extend(fields.iter().map(|f| f.ty.clone()));
            }
            (TypeDefKind::Union(variants), repr) => {
                add(if matches!(repr, Repr::Int(_)) {
                    "union_codes"
                } else {
                    "union"
                });
                types.extend(
                    variants
                        .iter()
                        .flat_map(|v| v.fields.iter().map(|f| f.ty.clone())),
                );
            }
        }
    }
    if !module.dyns.is_empty() {
        add("dyn");
    }
    for vtable in &module.vtables {
        add("vtable");
        if vtable.drop.is_some() {
            add("vtable_drop");
        }
    }
    for global in &module.globals {
        types.push(global.ty.clone());
        add(match (global.linkage, global.mutable) {
            (Linkage::Import, _) => "global_import",
            (Linkage::Export, _) => "global_export",
            (_, true) => "global_mut",
            (_, false) => "global",
        });
        if let Some(Constant::Bytes(_)) = &global.init {
            add("const_bytes");
        }
    }
    for item in &module.externs {
        add("extern");
        types.extend(item.signature.params.iter().cloned());
    }
    for function in &module.functions {
        if function.linkage == Linkage::Export && function.abi == Abi::C {
            add("function_export_c");
        }
        if function.instance.is_some() {
            add("instance");
        }
        if function.loc.is_some() {
            add("loc");
        }
        types.push(function.result.clone());
        for local in &function.locals {
            types.push(local.ty.clone());
            if local.name.is_some() {
                add("local_name");
            }
        }
        for block in &function.blocks {
            for statement in &block.statements {
                if statement.loc.is_some() {
                    add("loc");
                }
                match &statement.kind {
                    StatementKind::Assign(place, rvalue) => {
                        add("assign");
                        place_constructs(place, &mut add);
                        rvalue_constructs(rvalue, &mut add);
                    }
                    StatementKind::Drop(place) => {
                        add("drop");
                        place_constructs(place, &mut add);
                    }
                    StatementKind::Free(place) => {
                        add("free");
                        place_constructs(place, &mut add);
                    }
                    StatementKind::Resize {
                        buffer,
                        old,
                        new,
                        ok,
                    } => {
                        add(if ok.is_some() { "try_resize" } else { "resize" });
                        if let Some(ok) = ok {
                            place_constructs(ok, &mut add);
                        }
                        place_constructs(buffer, &mut add);
                        operand_constructs(old, &mut add);
                        operand_constructs(new, &mut add);
                    }
                    StatementKind::AtomicStore(place, value) => {
                        add("atomic_store");
                        place_constructs(place, &mut add);
                        operand_constructs(value, &mut add);
                    }
                    StatementKind::MoveSlots { from, to, count } => {
                        add("move_slots");
                        place_constructs(from, &mut add);
                        place_constructs(to, &mut add);
                        operand_constructs(count, &mut add);
                    }
                    StatementKind::TableResize {
                        columns,
                        count,
                        old,
                        new,
                        ok,
                        ..
                    } => {
                        add(if ok.is_some() {
                            "try_table_resize"
                        } else {
                            "table_resize"
                        });
                        if let Some(ok) = ok {
                            place_constructs(ok, &mut add);
                        }
                        place_constructs(columns, &mut add);
                        for operand in [count, old, new] {
                            operand_constructs(operand, &mut add);
                        }
                    }
                }
            }
            match &block.terminator.kind {
                TerminatorKind::Goto(_) => add("goto"),
                TerminatorKind::Branch { condition, .. } => {
                    add("branch");
                    operand_constructs(condition, &mut add);
                }
                TerminatorKind::Switch { value, .. } => {
                    add("switch");
                    operand_constructs(value, &mut add);
                }
                TerminatorKind::Call {
                    callee, args, next, ..
                } => {
                    add(match callee {
                        Callee::Direct(_) => "call_direct",
                        Callee::Indirect(_) => "call_indirect",
                        Callee::Dynamic(_) => "call_dynamic",
                    });
                    if next.is_none() {
                        add("call_never");
                    }
                    for arg in args {
                        operand_constructs(arg, &mut add);
                    }
                }
                TerminatorKind::Return(operand) => {
                    add("return");
                    operand_constructs(operand, &mut add);
                }
                TerminatorKind::Abort(kind) => add(match kind {
                    AbortKind::Overflow => "abort_overflow",
                    AbortKind::DivideByZero => "abort_divide_by_zero",
                    AbortKind::Bounds { .. } => "abort_bounds",
                    AbortKind::Panic(_) => "abort_panic",
                    AbortKind::Boundary(_) => "abort_boundary",
                    AbortKind::Unreachable => "abort_unreachable",
                }),
            }
        }
    }
    while let Some(ty) = types.pop() {
        match ty {
            IrType::Ptr { target, .. } => {
                add("type_ptr");
                types.push(*target);
            }
            IrType::Box(target) => {
                add("type_box");
                types.push(*target);
            }
            IrType::Buffer(element) => {
                add("type_buffer");
                types.push(*element);
            }
            IrType::ArenaBox(target) => {
                add("type_arena_box");
                types.push(*target);
            }
            IrType::ArenaBuffer(element) => {
                add("type_arena_buffer");
                types.push(*element);
            }
            IrType::Array(element, _) => {
                add("type_array");
                types.push(*element);
            }
            IrType::Slice(element) => {
                add("type_slice");
                types.push(*element);
            }
            IrType::Str => add("type_str"),
            IrType::Tuple(elements) => {
                add("type_tuple");
                types.extend(elements);
            }
            IrType::Fn(signature) => {
                add("type_fn");
                types.extend(signature.params.iter().cloned());
                types.push(signature.result.clone());
            }
            IrType::Dyn(_) => add("type_dyn"),
            IrType::Named(_) => add("type_named"),
            IrType::Float(_) => add("type_float"),
            IrType::Char => add("type_char"),
            IrType::Never => add("type_never"),
            IrType::Unit | IrType::Bool | IrType::Int(_) => {}
        }
    }
    found
}

fn place_constructs(place: &Place, add: &mut impl FnMut(&'static str)) {
    for projection in &place.projections {
        add(match projection {
            Projection::Field(_) => "field",
            Projection::Variant(_) => "variant",
            Projection::Deref => "deref",
            Projection::Index(_) => "index",
        });
    }
}

fn operand_constructs(operand: &Operand, add: &mut impl FnMut(&'static str)) {
    match operand {
        Operand::Copy(place) => {
            add("copy");
            place_constructs(place, add);
        }
        Operand::Move(place) => {
            add("move");
            place_constructs(place, add);
        }
        Operand::Const(constant) => add(match constant {
            Constant::Unit => "const_unit",
            Constant::Bool(_) => "const_bool",
            Constant::Char(_) => "const_char",
            Constant::Int(..) => "const_int",
            Constant::Float(..) => "const_float",
            Constant::Str(_) => "const_str",
            Constant::Bytes(_) => "const_bytes",
            Constant::Function(_) => "const_fn",
        }),
    }
}

fn rvalue_constructs(rvalue: &Rvalue, add: &mut impl FnMut(&'static str)) {
    let operands: Vec<&Operand> = match rvalue {
        Rvalue::Use(operand) => vec![operand],
        Rvalue::Binary(_, left, right) => {
            add("binary");
            vec![left, right]
        }
        Rvalue::Repeat(operand, _) => {
            add("repeat");
            vec![operand]
        }
        Rvalue::Checked(_, left, right) => {
            add("checked");
            vec![left, right]
        }
        Rvalue::Unary(op, operand) => {
            add(match op {
                UnOp::Neg => "neg",
                UnOp::Not => "not",
                UnOp::Floor => "floor",
                UnOp::Ceil => "ceil",
                UnOp::Round => "round",
                UnOp::Trunc => "trunc",
            });
            vec![operand]
        }
        Rvalue::Compare(_, left, right) => {
            add("compare");
            vec![left, right]
        }
        Rvalue::Cast(kind, operand, _) => {
            add(match kind {
                CastKind::IntToInt => "cast_int_to_int",
                CastKind::IntToFloat => "cast_int_to_float",
                CastKind::FloatToInt => "cast_float_to_int",
                CastKind::FloatToFloat => "cast_float_to_float",
                CastKind::Bits => "cast_bits",
                CastKind::ArrayToSlice => "cast_array_to_slice",
                CastKind::Address => "cast_address",
            });
            vec![operand]
        }
        Rvalue::Ref { mutable, place } => {
            add(if *mutable { "ref_mut" } else { "ref" });
            place_constructs(place, add);
            Vec::new()
        }
        Rvalue::Aggregate(kind, operands) => {
            add(match kind {
                AggregateKind::Record(_) => "aggregate_record",
                AggregateKind::Tuple => "aggregate_tuple",
                AggregateKind::Variant(..) => "aggregate_variant",
                AggregateKind::Array(_) => "aggregate_array",
                AggregateKind::Box => "aggregate_box",
            });
            operands.iter().collect()
        }
        Rvalue::AtomicLoad(place) => {
            add("atomic_load");
            place_constructs(place, add);
            Vec::new()
        }
        Rvalue::AtomicRmw(_, place, value) => {
            add("atomic_rmw");
            place_constructs(place, add);
            vec![value]
        }
        Rvalue::CompareExchange {
            place,
            expected,
            new,
        } => {
            add("cmpxchg");
            place_constructs(place, add);
            vec![expected, new]
        }
        Rvalue::Discriminant(place) => {
            add("discriminant");
            place_constructs(place, add);
            Vec::new()
        }
        Rvalue::MakeDyn { pointer, .. } => {
            add("make_dyn");
            vec![pointer]
        }
        Rvalue::Length(operand) => {
            add("length");
            vec![operand]
        }
        Rvalue::EmptyBuffer(_, arena) => {
            add(if arena.is_some() {
                "empty_buffer_in"
            } else {
                "empty_buffer"
            });
            arena.iter().collect()
        }
        Rvalue::Reserve(_, arena) => {
            add("reserve");
            arena.iter().collect()
        }
        Rvalue::MakeSlice {
            kind,
            start,
            length,
        } => {
            add(match kind {
                crate::ir::SliceKind::Shared => "make_slice",
                crate::ir::SliceKind::Mutable => "make_slice_mut",
                crate::ir::SliceKind::Text => "make_str",
            });
            place_constructs(start, add);
            vec![length]
        }
        Rvalue::Column {
            columns, capacity, ..
        } => {
            add("column");
            vec![columns, capacity]
        }
    };
    for operand in operands {
        operand_constructs(operand, add);
    }
}

#[test]
fn accepts_goldens_that_cover_every_ir_construct() {
    let mut covered = BTreeSet::new();
    for (_, text) in goldens() {
        covered.extend(constructs(&parse(&text)));
    }
    let missing: Vec<&&str> = CONSTRUCTS
        .iter()
        .filter(|name| !covered.contains(*name))
        .collect();
    assert!(missing.is_empty(), "no golden uses {missing:?}");
    let unknown: Vec<&&str> = covered
        .iter()
        .filter(|name| !CONSTRUCTS.contains(name))
        .collect();
    assert!(unknown.is_empty(), "CONSTRUCTS lacks {unknown:?}");
}

#[test]
fn rejects_a_local_used_before_it_is_defined() {
    // Defined on one path only.
    assert_rejected(
        "fn @f(_0: bool) -> i32 {\n  let _1: i32\nbb0:\n  branch copy _0, bb1, bb2\nbb1:\n  _1 = const i32 1\n  goto bb2\nbb2:\n  return copy _1\n}\n",
        VerifyErrorKind::UseBeforeDefinition,
    );
    // A field written before the local exists.
    assert_rejected(
        "fn @f() -> i32 {\n  let _0: (i32, i32)\nbb0:\n  _0.0 = const i32 1\n  return const i32 0\n}\n",
        VerifyErrorKind::UseBeforeDefinition,
    );
    // An index local, and a defined loop that reads a value from a later iteration.
    assert_rejected(
        "fn @f(_0: [i32; 2]) -> i32 {\n  let _1: usize\nbb0:\n  return copy _0[_1]\n}\n",
        VerifyErrorKind::UseBeforeDefinition,
    );
}

#[test]
fn accepts_a_local_defined_on_every_path_and_through_a_loop() {
    let text = "fn @f(_0: bool) -> i32 {\n  let _1: i32\nbb0:\n  branch copy _0, bb1, bb2\nbb1:\n  _1 = const i32 1\n  goto bb3\nbb2:\n  _1 = const i32 2\n  goto bb3\nbb3:\n  branch copy _0, bb3, bb4\nbb4:\n  return copy _1\n}\n";
    assert!(errors(text).is_empty(), "{:?}", errors(text));
}

#[test]
fn rejects_a_use_or_drop_after_a_move() {
    assert_rejected(
        "type %P = record { x: i32 }\nfn @f(_0: %P) -> %P {\n  let _1: %P\nbb0:\n  _1 = move _0\n  return move _0\n}\n",
        VerifyErrorKind::UseAfterMove,
    );
    assert_rejected(
        "type %P = record { x: i32 }\nfn @f(_0: %P) -> unit {\nbb0:\n  drop _0\n  drop _0\n  return const unit\n}\n",
        VerifyErrorKind::UseAfterMove,
    );
}

#[test]
fn rejects_type_mismatches() {
    let cases = [
        // An `i64` assigned to an `i32`.
        "fn @f(_0: i64) -> i32 {\n  let _1: i32\nbb0:\n  _1 = copy _0\n  return copy _1\n}\n",
        // Operands of two types.
        "fn @f(_0: i32, _1: i64) -> i32 {\nbb0:\n  _0 = add copy _0, copy _1\n  return copy _0\n}\n",
        // A branch on an integer.
        "fn @f(_0: i32) -> i32 {\nbb0:\n  branch copy _0, bb0, bb0\n}\n",
        // The wrong result type.
        "fn @f(_0: i32) -> bool {\nbb0:\n  return copy _0\n}\n",
        // An argument of the wrong type, and too few arguments.
        "fn @g(_0: bool) -> unit {\nbb0:\n  return const unit\n}\nfn @f() -> unit {\nbb0:\n  call @g(const i32 1) then bb1\nbb1:\n  call @g() then bb2\nbb2:\n  return const unit\n}\n",
        // A record built from the wrong fields.
        "type %P = record { x: i32 }\nfn @f() -> %P {\n  let _0: %P\nbb0:\n  _0 = record %P(const true)\n  return move _0\n}\n",
        // A constant that doesn't fit its type.
        "fn @f() -> u8 {\nbb0:\n  return const u8 300\n}\n",
        // Checked arithmetic on floats.
        "fn @f(_0: f64) -> unit {\n  let _1: (f64, bool)\nbb0:\n  _1 = checked add copy _0, copy _0\n  return const unit\n}\n",
        // A vtable method that doesn't take the vtable's type.
        "type %A = record { x: i32 }\ntype %B = record { y: i32 }\ndyn !D = { fn() -> unit }\nvtable 0 = !D for %A { @m }\nfn @m(_0: &%B) -> unit {\nbb0:\n  return const unit\n}\n",
    ];
    for text in cases {
        assert_rejected(text, VerifyErrorKind::TypeMismatch);
    }
}

/// A drop flag guards a drop of a value moved on some paths: the drop
/// needs the value on some path, a read on every path.
#[test]
fn accepts_a_flag_guarded_drop_and_rejects_a_drop_of_nothing() {
    let guarded = "type %T = record { a: i64 }\n\
        fn @take(_0: %T) -> unit {\nbb0:\n  return const unit\n}\n\
        fn @f(_0: bool) -> unit {\n  let _1: %T\n  let _2: bool\n\
        bb0:\n  _1 = record %T(const i64 1)\n  _2 = const true\n  branch copy _0, bb1, bb2\n\
        bb1:\n  _2 = const false\n  call @take(move _1) then bb2\n\
        bb2:\n  branch copy _2, bb3, bb4\n\
        bb3:\n  drop _1\n  goto bb4\n\
        bb4:\n  return const unit\n}\n";
    assert!(errors(guarded).is_empty(), "{:?}", errors(guarded));
    // An open drop reads the discriminant under the same flag.
    let open = "type %U = union { A { a: i64 }, B }\n\
        fn @take(_0: %U) -> unit {\nbb0:\n  return const unit\n}\n\
        fn @f(_0: bool) -> unit {\n  let _1: %U\n  let _2: bool\n  let _3: u32\n\
        bb0:\n  _1 = variant %U B()\n  _2 = const true\n  branch copy _0, bb1, bb2\n\
        bb1:\n  _2 = const false\n  call @take(move _1) then bb2\n\
        bb2:\n  branch copy _2, bb3, bb4\n\
        bb3:\n  _3 = discriminant _1\n  drop _1\n  goto bb4\n\
        bb4:\n  return const unit\n}\n";
    assert!(errors(open).is_empty(), "{:?}", errors(open));
    assert_rejected(
        "type %T = record { a: i64 }\nfn @f() -> unit {\n  let _0: %T\nbb0:\n  drop _0\n  return const unit\n}\n",
        VerifyErrorKind::UseBeforeDefinition,
    );
}

#[test]
fn rejects_a_type_destructor_that_is_missing_or_mistyped() {
    assert_rejected(
        "type %T = record { a: i64 } drop @gone\n",
        VerifyErrorKind::UnknownName,
    );
    for signature in ["_0: %T", "_0: &%T", "_0: &mut %T, _1: i64"] {
        assert_rejected(
            &format!(
                "type %T = record {{ a: i64 }} drop @d\nfn @d({signature}) -> unit {{\nbb0:\n  return const unit\n}}\n"
            ),
            VerifyErrorKind::TypeMismatch,
        );
    }
    assert_rejected(
        "type %T = record { a: i64 } drop @d\nfn @d(_0: &mut %T) -> i64 {\nbb0:\n  return const i64 0\n}\n",
        VerifyErrorKind::TypeMismatch,
    );
}

#[test]
fn rejects_unknown_names_and_bad_projections() {
    assert_rejected(
        "fn @f() -> unit {\nbb0:\n  goto bb7\n}\n",
        VerifyErrorKind::UnknownName,
    );
    assert_rejected(
        "fn @f() -> i32 {\nbb0:\n  return copy _4\n}\n",
        VerifyErrorKind::UnknownName,
    );
    assert_rejected(
        "fn @f() -> unit {\nbb0:\n  call @missing() then bb0\n}\n",
        VerifyErrorKind::UnknownName,
    );
    assert_rejected(
        "fn @f(_0: i32) -> i32 {\nbb0:\n  return copy _0.0\n}\n",
        VerifyErrorKind::BadProjection,
    );
    assert_rejected(
        "type %U = union { A { x: i32 }, B }\nfn @f(_0: %U) -> i32 {\nbb0:\n  return copy _0.0\n}\n",
        VerifyErrorKind::BadProjection,
    );
    assert_rejected(
        "fn @f() -> unit {\nbb0:\n  return const unit\n}\nextern c @f() -> unit\n",
        VerifyErrorKind::DuplicateName,
    );
}

#[test]
fn rejects_writes_through_a_shared_reference_or_into_an_immutable_global() {
    assert_rejected(
        "fn @f(_0: &i32) -> unit {\nbb0:\n  _0.* = const i32 1\n  return const unit\n}\n",
        VerifyErrorKind::InvalidWrite,
    );
    assert_rejected(
        "fn @f(_0: &i32) -> unit {\n  let _1: &mut i32\nbb0:\n  _1 = ref mut _0.*\n  return const unit\n}\n",
        VerifyErrorKind::InvalidWrite,
    );
    assert_rejected(
        "global $g: i32 = const i32 0\nfn @f() -> unit {\nbb0:\n  $g = const i32 1\n  return const unit\n}\n",
        VerifyErrorKind::InvalidWrite,
    );
}

#[test]
fn rejects_malformed_functions_calls_and_unions() {
    let cases = [
        // No blocks.
        "fn @f() -> unit {\n}\n",
        // A call with no `then` to a function that returns.
        "fn @g() -> unit {\nbb0:\n  return const unit\n}\nfn @f() -> unit {\nbb0:\n  call @g()\n}\n",
        // A result with no destination.
        "fn @g() -> i32 {\nbb0:\n  return const i32 1\n}\nfn @f() -> unit {\nbb0:\n  call @g() then bb1\nbb1:\n  return const unit\n}\n",
        // An unsized local.
        "fn @f() -> unit {\n  let _0: str\nbb0:\n  return const unit\n}\n",
        // A code on a union with no integer repr, and two equal codes.
        "type %U = union { A = 1, B }\n",
        "type %U = union repr(u8) { A = 1, B = 1 }\n",
        // An imported global with a value, and an immutable one without.
        "global import $g: i32 = const i32 0\n",
        "global $g: i32\n",
    ];
    for text in cases {
        assert_rejected(text, VerifyErrorKind::Malformed);
    }
}

/// A global `let` that isn't constant is a mutable global that starts
/// zeroed, written on first use.
#[test]
fn accepts_a_mutable_global_that_starts_zeroed() {
    let text = "global mut $g: i32\nglobal mut $ready: bool = const false\nfn @f() -> unit {\nbb0:\n  $g = const i32 1\n  $ready = const true\n  return const unit\n}\n";
    let found = errors(text);
    assert!(
        found.is_empty(),
        "a zeroed mutable global verifies: {found:?}"
    );
}

#[test]
fn rejects_malformed_text_with_its_position() {
    let error = parse_module("fn @f() -> unit {\nbb0:\n  return frob _0\n}\n").unwrap_err();
    assert!(
        error.line == 3 && error.message.contains("copy"),
        "{error:?}"
    );
    let error = parse_module("fn @f() -> %Missing {\nbb0:\n  abort unreachable\n}\n").unwrap_err();
    assert!(error.message.contains("%Missing"), "{error:?}");
    let error = parse_module("fn @f() -> unit {\nbb1:\n  abort unreachable\n}\n").unwrap_err();
    assert!(error.message.contains("bb0"), "{error:?}");
    let error = parse_module("type %P = record align(12) { x: i32 }\n").unwrap_err();
    assert!(error.message.contains("power of two"), "{error:?}");
    let error = parse_module("type %P = record flatten(y) { x: i32 }\n").unwrap_err();
    assert!(error.message.contains("`y`"), "{error:?}");
}

#[test]
fn rejects_an_ir_error_with_its_place() {
    let errors = verify(&parse(
        "fn @f(_0: i32) -> i32 {\nbb0:\n  goto bb1\nbb1:\n  _0 = const true\n  return copy _0\n}\n",
    ))
    .unwrap_err();
    assert!(errors.len() == 1, "{errors:?}");
    assert!(
        errors[0].to_string() == "@f bb1[0]: the assigned value is `bool`, but `i32` is needed",
        "{}",
        errors[0]
    );
}

#[test]
fn accepts_generic_instantiations_listed_with_their_code_size() {
    let module = parse(&std::fs::read_to_string(golden_dir().join("calls.ir")).unwrap());
    let instantiations = module.instantiations();
    assert!(
        instantiations
            == vec![InstantiationCost {
                symbol: "_S.main.id<i32>".into(),
                generic: "main.id".into(),
                arguments: vec![IrType::Int(IntKind::I32)],
                size: 1,
            }],
        "{instantiations:?}"
    );
}

#[test]
fn accepts_round_trips_of_escaped_text_and_special_floats() {
    let text = "global $s: &str = const str \"tab\\t quote\\\" \\u{1}\"\nglobal $n: f64 = const f64 NaN\nglobal $i: f32 = const f32 -inf\nglobal $e: f64 = const f64 1e-300\n";
    let module = parse(text);
    assert!(print_module(&module) == text, "{}", print_module(&module));
    assert!(verify(&module).is_ok(), "{:?}", verify(&module));
}

#[test]
fn rejects_an_atomic_operation_on_a_float_place() {
    assert_rejected(
        "fn @f(_0: &f64) -> f64 {\n  let _1: f64\nbb0:\n  _1 = atomic_load _0.*\n  return copy _1\n}\n",
        VerifyErrorKind::TypeMismatch,
    );
    assert_rejected(
        "fn @f(_0: &f64) -> unit {\nbb0:\n  atomic_store _0.*, const f64 1.0\n  return const unit\n}\n",
        VerifyErrorKind::TypeMismatch,
    );
    // `add` changes integers only; `xchg` also takes a pointer.
    assert_rejected(
        "fn @f(_0: &&i32, _1: &i32) -> unit {\n  let _2: &i32\nbb0:\n  _2 = atomic_rmw add _0.*, copy _1\n  return const unit\n}\n",
        VerifyErrorKind::TypeMismatch,
    );
}

#[test]
fn rejects_a_write_through_a_shared_reference_to_a_record_that_is_not_a_cell() {
    // The same write into a `collection cell` record verifies (cell.ir).
    assert_rejected(
        "type %R = record { value: i32 }\nfn @f(_0: &%R) -> unit {\nbb0:\n  _0.*.0 = const i32 1\n  return const unit\n}\n",
        VerifyErrorKind::InvalidWrite,
    );
}
