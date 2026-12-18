//! Lowering tests: IR goldens from source (`tests/fixtures/ir/source/`),
//! which must verify and round-trip, and the errors for constructs of
//! later slices.

use super::*;
use crate::driver::{check_project, on_large_stack};
use crate::project::load_project;
use crate::test_support::TempProject;

/// Checks a one-module project and lowers its `entry`.
fn lower_source(source: &str, entry: &str) -> Lowered<Program> {
    lower_project(&TempProject::with_source("lower", source), entry)
}

/// Checks a project and lowers its `entry`.
fn lower_project(project: &TempProject, entry: &str) -> Lowered<Program> {
    let loaded = load_project(project.path()).unwrap();
    let entry = entry.to_owned();
    on_large_stack(move || {
        let checked = check_project(loaded);
        let errors: Vec<_> = checked
            .analysis
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "the program must check: {errors:?}");
        lower(&checked, &entry)
    })
}

fn golden_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ir/source")
}

/// The goldens between them lower every construct listed here.
#[test]
fn accepts_goldens_that_cover_every_slice_3_1_construct() {
    let mut text = String::new();
    for entry in std::fs::read_dir(golden_dir()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "ir") {
            text.push_str(&std::fs::read_to_string(path).unwrap());
        }
    }
    for construct in [
        "checked add",
        "checked sub",
        "checked mul",
        " div ",
        " rem ",
        "abort overflow",
        "abort divide_by_zero",
        "abort panic",
        "branch ",
        "goto ",
        "call @",
        "cast int_to_int",
        "cast int_to_float",
        "cast float_to_int",
        "cast float_to_float",
        "global ",
        "$_S.",
        " lt ",
        " eq ",
        " not ",
        " neg ",
        "const str",
        "const char",
        "const f32",
        "const f64",
        "_S.main.main.",
    ] {
        assert!(text.contains(construct), "no golden lowers `{construct}`");
    }
}

/// The goldens between them lower every construct listed here: data,
/// references, patterns, methods, and drops kept, opened and guarded.
#[test]
fn accepts_goldens_that_cover_every_slice_3_2_construct() {
    let mut text = String::new();
    for entry in std::fs::read_dir(golden_dir()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "ir") {
            text.push_str(&std::fs::read_to_string(path).unwrap());
        }
    }
    for construct in [
        "record %",
        "variant %",
        "tuple(",
        "discriminant ",
        "switch ",
        "ref mut ",
        ".*",
        "move _",
        " drop @",
        "drop _",
        "_S.main.Point.sum",
    ] {
        assert!(text.contains(construct), "no golden lowers `{construct}`");
    }
    // A drop of a value moved on one branch only is guarded by a flag; a
    // drop of a value with a field moved out drops its other fields.
    assert!(
        text.contains("drop _5.0"),
        "drops.ir opens the partly moved pair"
    );
}

/// The goldens between them lower every construct listed here:
/// generic functions, types, methods and destructors once per list of
/// type arguments.
#[test]
fn accepts_goldens_that_cover_every_slice_3_3_construct() {
    let mut text = String::new();
    for entry in std::fs::read_dir(golden_dir()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "ir") {
            text.push_str(&std::fs::read_to_string(path).unwrap());
        }
    }
    for construct in [
        "instance \"main.id\" [i16]",
        "instance \"main.id\" [i32]",
        "instance \"main.Holder.swap\" [i32, bool]",
        "drop @\"_S.main.Holder.drop<bool>\"",
        "@\"_S.main.wrap<i32>.keep\"",
        "vtable 0 = !\"dyn Shape\" for %main.Square",
        "make_dyn",
        "call dyn 0(",
        "fn @_S.main.lambda.",
        "@\"_S.core.Option.unwrapOr<i32>\"",
    ] {
        assert!(text.contains(construct), "no golden lowers `{construct}`");
    }
}

/// The goldens between them lower every construct listed here: boxes
/// (allocate, move out, free, drop), `print` and text equality.
#[test]
fn accepts_goldens_that_cover_every_slice_4_1_construct() {
    let mut text = String::new();
    for entry in std::fs::read_dir(golden_dir()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "ir") {
            text.push_str(&std::fs::read_to_string(path).unwrap());
        }
    }
    for construct in [
        "box %main.Guard",
        "box i32",
        "box(",
        "free ",
        "@struck_print",
        "eq copy _22, const str \"PUT\"",
    ] {
        assert!(text.contains(construct), "no golden lowers `{construct}`");
    }
}

/// The `collections` golden lowers every construct listed here: `Vec`
/// and `String` over buffers (grown, filled, shifted), index bounds
/// checks, slice and text views, lengths, and text boundary checks.
#[test]
fn accepts_goldens_that_cover_every_slice_4_2_construct() {
    let text = std::fs::read_to_string(golden_dir().join("collections.ir")).unwrap();
    for construct in [
        "collection list",
        "collection text",
        "buffer i32",
        "empty i32",
        "resize ",
        "move_slots ",
        "= slice ",
        "= str ",
        "= length ",
        "abort bounds",
        "abort boundary",
    ] {
        assert!(
            text.contains(construct),
            "the golden doesn't lower `{construct}`"
        );
    }
}

/// The `arena` golden lowers arenas, boxes and
/// buffers in them, and the `try` forms' reserve and `try_resize`.
#[test]
fn accepts_goldens_that_cover_every_slice_4_3_construct() {
    let text = std::fs::read_to_string(golden_dir().join("arena.ir")).unwrap();
    for construct in [
        "collection arena",
        "arena_box i32",
        "arena_buffer i32",
        "empty i32 in ",
        "= reserve i32",
        "= reserve i32 in ",
        "try_resize ",
        "%\"core.AllocError<i32>\"",
    ] {
        assert!(
            text.contains(construct),
            "the golden doesn't lower `{construct}`"
        );
    }
}

/// A chain that ends in `tryFold` still fuses (03 §09.04.02): `pick`
/// calls no `Vec` operation, and its `Err` leaves the one loop.
#[test]
fn accepts_a_fused_chain_that_stops_at_an_err() {
    let program = lower_source(
        "let pick(v: Slice<i32>): Result<i32, i32> {\
           return v |> Slice.map((x: i32) => { return x * 2; }) |> Vec.filter((x: i32) => { return x > 2; }) |> Vec.tryFold(0, (move a: i32, move x: i32) => { if (x > 4) { return .Err(x); } return .Ok(a + x); });\
         }\
         let main(): i32 {\
           let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); Vec.push(mut v, 3);\
           return match (pick(v)) { Ok { value: x } => { x } Err { error: x } => { x } };\
         }",
        "main",
    )
    .unwrap();
    let text = crate::ir::print_module(&program.module);
    let start = text.find("fn @_S.main.pick(").expect("`pick` is lowered");
    let body = &text[start..start + text[start..].find("\n}\n").unwrap()];
    for call in ["Vec.", "Slice.", "resize", "struck_alloc"] {
        assert!(
            !body.contains(call),
            "the chain that stops calls `{call}`: {body}"
        );
    }
}

/// A chain with `takeWhile` lowers to one loop (03 §09.04.03): `small`
/// calls no `Sequence` operation and boxes no sequence.
#[test]
fn accepts_a_take_while_chain_as_one_loop() {
    let program = lower_source(
        "let small(mut v: Vec<i32>): usize {\
           return Vec.drain(mut v) |> Sequence.takeWhile((x: i32) => { return x < 3; }) |> Sequence.count();\
         }\
         let main(): i32 {\
           let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); Vec.push(mut v, 5); Vec.push(mut v, 2);\
           if (small(mut v) == 1) { return 1; } return 0;\
         }",
        "main",
    )
    .unwrap();
    let text = crate::ir::print_module(&program.module);
    let start = text.find("fn @_S.main.small(").expect("`small` is lowered");
    let body = &text[start..start + text[start..].find("\n}\n").unwrap()];
    for call in ["Sequence.", "box dyn", "struck_alloc"] {
        assert!(
            !body.contains(call),
            "the takeWhile chain calls `{call}`: {body}"
        );
    }
}

/// A fused chain lowers to one loop with no intermediate allocation: its
/// function calls no `Vec` operation and resizes no buffer.
#[test]
fn accepts_a_fused_chain_that_allocates_nothing() {
    let program = lower_source(
        "let pick(v: Slice<i32>): Option<i32> {\
           return v |> Slice.map((x: i32) => { return x * 2; }) |> Vec.filter((x: i32) => { return x > 2; }) |> Vec.find((x: i32) => { return x > 4; });\
         }\
         let main(): i32 {\
           let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); Vec.push(mut v, 3);\
           return match (pick(v)) { Some { value: x } => { x } None => { 0 } };\
         }",
        "main",
    )
    .unwrap();
    let text = crate::ir::print_module(&program.module);
    let start = text.find("fn @_S.main.pick(").expect("`pick` is lowered");
    let body = &text[start..start + text[start..].find("\n}\n").unwrap()];
    for allocation in ["resize", "Vec.new", "Vec.push", "struck_alloc"] {
        assert!(
            !body.contains(allocation),
            "the fused chain allocates through `{allocation}`: {body}"
        );
    }
}

/// UTF-8 is decoded by prelude bodies, not by the C runtime (04 §11.02.15).
#[test]
fn accepts_utf8_decoding_lowered_to_prelude_bodies() {
    let program = lower_source(
        "let main(): usize {\
           let mut b: Vec<u8> = Vec.new(); Vec.push(mut b, 104u8);\
           let lossy = String.fromUtf8Lossy(b);\
           let count = String.chars(lossy) |> Sequence.count();\
           return match (String.fromUtf8(move b)) { Ok { value: s } => { count } Err { error: e } => { 0usize } };\
         }",
        "main",
    )
    .unwrap();
    let text = crate::ir::print_module(&program.module);
    for runtime in ["struck_char_next", "struck_utf8_"] {
        assert!(
            !text.contains(runtime),
            "lowering calls `{runtime}`: {text}"
        );
    }
    for body in [
        "@_S.core.utf8CharNext(",
        "@_S.core.utf8Valid(",
        "@_S.core.utf8LossyLength(",
        "@_S.core.utf8LossyWrite(",
    ] {
        assert!(
            text.contains(body),
            "lowering doesn't call `{body}`: {text}"
        );
    }
}

/// The goldens between them lower every construct listed here.
#[test]
fn accepts_goldens_that_cover_every_slice_4_5_construct() {
    let text = std::fs::read_to_string(golden_dir().join("chains.ir")).unwrap();
    for construct in [
        "@_S.core.utf8CharNext(",
        "@_S.core.utf8Valid(",
        "box dyn",
        "_S.core.drop",
    ] {
        assert!(
            text.contains(construct),
            "the golden doesn't lower `{construct}`"
        );
    }
}

/// A `@handles` table's bookkeeping is prelude bodies, not the C runtime
/// (04 §11.02.18).
#[test]
fn accepts_handle_bookkeeping_lowered_to_prelude_bodies() {
    let project = TempProject::with_files(
        "handles",
        "@handles table Point { x: i32; y: i64; }",
        "let main(): i64 {\
           let mut t: Table<Point> = Table.new();\
           let h = Table.pushHandle(mut t, Point { x: 1; y: 2; });\
           Table.insert(mut t, 0, Point { x: 3; y: 4; });\
           Table.swapRemove(mut t, 1);\
           Table.remove(mut t, 0);\
           Table.sortBy(mut t, (p: Row<Point>) => { return p.y; });\
           Table.clear(mut t);\
           return match (Table.get(t, h)) { Some { value: p } => { p.y } None => { 0i64 } };\
         }",
    );
    let program = lower_project(&project, "main").unwrap();
    let text = crate::ir::print_module(&program.module);
    assert!(
        !text.contains("struck_handles_"),
        "lowering calls the runtime's handle functions: {text}"
    );
    for body in [
        "@_S.core.handlesIssue(",
        "@_S.core.handlesFind(",
        "fn export c @struck_handle_row(",
    ] {
        assert!(
            text.contains(body),
            "lowering doesn't call `{body}`: {text}"
        );
    }
}

/// The goldens between them lower every construct listed here.
#[test]
fn accepts_goldens_that_cover_every_slice_4_4_construct() {
    let text = std::fs::read_to_string(golden_dir().join("tables.ir")).unwrap();
    for construct in [
        "collection table %main.Point",
        "collection handle",
        "table_resize %main.Point ",
        "= column %main.Point 1, ",
        "@_S.core.handlesIssue(",
        "@_S.core.handlesFind(",
        "%\"core.Row<Point>\"",
    ] {
        assert!(
            text.contains(construct),
            "the golden doesn't lower `{construct}`"
        );
    }
}

#[test]
fn rejects_an_entry_function_that_takes_parameters() {
    let error = lower_source("let main(x: i32): i32 { return x; }", "main").unwrap_err();
    assert!(error.message.contains("takes parameters"), "{error:?}");
}

#[test]
fn rejects_a_missing_entry_function() {
    let error = lower_source("let start(): i32 { return 1; }", "main").unwrap_err();
    assert!(error.message.contains("no function `main`"), "{error:?}");
}

/// A global whose initializer isn't a constant starts zeroed; a function
/// guarded by a flag stores its value on first use.
#[test]
fn accepts_a_global_whose_initializer_runs_on_first_use() {
    let program = lower_source(
        "let f(): i32 { return 2; }\nlet G: i32 = f();\nlet main(): i32 { return G; }",
        "main",
    )
    .unwrap();
    let module = &program.module;
    let global = module.globals.iter().find(|g| g.symbol == "_S.main.G");
    assert!(
        global.is_some_and(|g| g.mutable && g.init.is_none()),
        "{global:?}"
    );
    let flag = module
        .globals
        .iter()
        .find(|g| g.symbol == "_S.main.G.ready");
    assert!(
        flag.is_some_and(|g| g.init == Some(Constant::Bool(false))),
        "{flag:?}"
    );
    let symbols: Vec<_> = module.functions.iter().map(|f| f.symbol.as_str()).collect();
    assert!(symbols.contains(&"_S.main.G.init"), "{symbols:?}");
    assert!(
        crate::ir::verify(module).is_ok(),
        "{:?}",
        crate::ir::verify(module)
    );
}

#[test]
fn accepts_only_the_functions_the_entry_reaches() {
    let program = lower_source(
        "let used(): i32 { return 1; }\nlet unused(): i32 { return 2; }\nlet main(): i32 { return used(); }",
        "main",
    )
    .unwrap();
    let symbols: Vec<_> = program
        .module
        .functions
        .iter()
        .map(|function| function.symbol.as_str())
        .collect();
    assert_eq!(symbols, ["_S.main.main", "_S.main.used"], "{symbols:?}");
    assert_eq!(program.entry.as_deref(), Some("_S.main.main"));
}

#[test]
fn accepts_two_nested_functions_of_one_name_under_distinct_symbols() {
    let program = lower_source(
        "let main(): i32 {\
           let a = if (true) { let f(): i32 { return 1; } f() } else { 0 };\
           let b = if (true) { let f(): i32 { return 2; } f() } else { 0 };\
           return a + b;\
         }",
        "main",
    )
    .unwrap();
    let symbols: Vec<_> = program
        .module
        .functions
        .iter()
        .map(|function| function.symbol.as_str())
        .collect();
    assert_eq!(
        symbols,
        ["_S.main.main", "_S.main.main.f", "_S.main.main.f.1"],
        "{symbols:?}"
    );
}

/// One call of each operation the compiler implements itself, as statements
/// of a `main` that has `v` and `w` (`Vec<i64>`, two elements and one), `b`
/// (`Vec<u8>`) and `t` (`Table<Item>`, one row).
const PLACEHOLDER_SAMPLES: &[(&str, &str, &str)] = &[
    ("Vec", "drain", "let m = Vec.drain(mut v) |> Sequence.count();"),
    ("Array", "filled", "let a: Array<i64, 3> = Array.filled(2);"),
    ("Array", "len", "let a: Array<i64, 3> = Array.filled(2); let m = Array.len(a);"),
    ("Slice", "len", "let m = Slice.len(v);"),
    ("Asset", "bytes", "let a = Asset.bytes(\"logo\"); let m = Slice.len(a);"),
    ("Vec", "from", "let m = Vec.from([1i64, 2]);"),
    ("Slice", "splitAt", "let (lo, hi) = Slice.splitAt(v, 1);"),
    ("Slice", "splitAtMut", "let (lo, hi) = Slice.splitAtMut(mut v, 1);"),
    ("Slice", "swap", "Slice.swap(mut v, 0, 1);"),
    ("Slice", "zipMut", "for (let (x, y) in Slice.zipMut(mut v, w)) { x = x + y; }"),
    ("Slice", "sequence", "let m = Slice.sequence(v) |> Sequence.count();"),
    ("Slice", "sequenceMut", "for (let x in Slice.sequenceMut(mut v)) { x = x + 1; }"),
    ("Slice", "chunks", "for (let c in Slice.chunks(v, 2)) { let m = c[0]; }"),
    ("Slice", "windows", "for (let c in Slice.windows(v, 2)) { let m = c[0]; }"),
    ("Slice", "groupBy", "let m = Slice.groupBy(v, (x: i64) => { return x / 2; }) |> Sequence.count();"),
    ("Slice", "chunksMut", "for (let c in Slice.chunksMut(mut v, 2)) { c[0] = 0; }"),
    ("String", "len", "let m = String.len(\"abc\");"),
    ("String", "byteAt", "let m = String.byteAt(\"abc\", 1);"),
    ("String", "fromUtf8Lossy", "let m = String.fromUtf8Lossy(b);"),
    ("String", "bytes", "let m = String.bytes(\"ab\") |> Sequence.count();"),
    ("String", "chars", "let m = String.chars(\"ab\") |> Sequence.count();"),
    ("String", "split", "let m = String.split(\"a,b\", \",\") |> Sequence.count();"),
    ("String", "lines", "let m = String.lines(\"a\\nb\") |> Sequence.count();"),
    ("str", "split", "let m = \"a,b\".split(\",\") |> Sequence.count();"),
    ("str", "lines", "let m = \"a\\nb\".lines() |> Sequence.count();"),
    ("String", "fromUtf8", "let m = String.fromUtf8(move b);"),
    ("Table", "row", "let m = Table.row(t, 0).n;"),
    ("Table", "rowMut", "let m = Table.rowMut(mut t, 0);"),
    ("Table", "rows", "let m = Table.rows(t) |> Sequence.count();"),
    ("Table", "rowsMut", "let m = Table.rowsMut(mut t) |> Sequence.count();"),
    ("Row", "toOwned", "let m: Item = Row.toOwned(Table.row(t, 0));"),
    ("Sequence", "unfold", "let m = Sequence.unfold(v, 0usize, (s, at) => { if (at >= Vec.len(s)) { return Option.None; } let here: usize = at; at = at + 1; return Option.Some { value: s[here] }; }) |> Sequence.count();"),
    ("Sequence", "map", "let m = Vec.drain(mut v) |> Sequence.map((x: i64) => { return x + 1; }) |> Sequence.sum();"),
    ("Sequence", "filter", "let m = Vec.drain(mut v) |> Sequence.filter((x: i64) => { return x > 1; }) |> Sequence.count();"),
    ("Sequence", "zip", "let m = Vec.drain(mut v) |> Sequence.zip(Vec.drain(mut w)) |> Sequence.count();"),
    ("Sequence", "enumerate", "let m = Vec.drain(mut v) |> Sequence.enumerate() |> Sequence.count();"),
    ("Sequence", "takeWhile", "let m = Vec.drain(mut v) |> Sequence.takeWhile((x: i64) => { return x < 3; }) |> Sequence.count();"),
    ("Sequence", "fold", "let m = Vec.drain(mut v) |> Sequence.fold(0i64, (a: i64, x: i64) => { return a + x; });"),
    ("Slice", "tryForEach", "let m: Result<unit, i64> = Slice.tryForEach(v, (x: i64) => { if (x > 2) { return .Err(x); } return .Ok(print(\"x\")); });"),
    ("Sequence", "tryFold", "let m: Result<i64, i64> = Vec.drain(mut v) |> Sequence.tryFold(0i64, (a: i64, x: i64) => { if (x > 2) { return .Err(x); } return .Ok(a + x); });"),
    ("Sequence", "tryForEach", "let m: Result<unit, i64> = Vec.drain(mut v) |> Sequence.tryForEach((x: i64) => { if (x > 2) { return .Err(x); } return .Ok(print(\"x\")); });"),
    ("Sequence", "forEach", "let m = Vec.drain(mut v) |> Sequence.forEach((x: i64) => { print(\"x\"); });"),
    ("Sequence", "find", "let m = Vec.drain(mut v) |> Sequence.find((x: i64) => { return x > 1; });"),
    ("Sequence", "any", "let m = Vec.drain(mut v) |> Sequence.any((x: i64) => { return x > 1; });"),
    ("Sequence", "all", "let m = Vec.drain(mut v) |> Sequence.all((x: i64) => { return x > 1; });"),
    ("Sequence", "count", "let m = Vec.drain(mut v) |> Sequence.count();"),
    ("Sequence", "collect", "let m: Vec<i64> = Vec.drain(mut v) |> Sequence.collect();"),
    ("Sequence", "sum", "let m = Vec.drain(mut v) |> Sequence.sum();"),
    ("Pointer", "of", "let m = Pointer.of(w[0]);"),
    ("Pointer", "read", "let p = Pointer.of(w[0]); let mut m = 0i64; unsafe { m = Pointer.read(p); }"),
    ("Pointer", "offset", "let p = Pointer.of(v[0]); let mut m = 0i64; unsafe { m = Pointer.read(Pointer.offset(p, 1)); }"),
    ("Pointer", "cast", "let p = Pointer.of(w[0]); let mut m = 0u8; unsafe { m = Pointer.read(Pointer.cast::<u8>(p)); }"),
    ("PointerMut", "of", "let m = PointerMut.of(mut w[0]);"),
    ("PointerMut", "read", "let p = PointerMut.of(mut w[0]); let mut m = 0i64; unsafe { m = PointerMut.read(p); }"),
    ("PointerMut", "write", "let p = PointerMut.of(mut w[0]); unsafe { PointerMut.write(p, 5); }"),
    ("PointerMut", "offset", "let p = PointerMut.of(mut v[0]); unsafe { PointerMut.write(PointerMut.offset(p, 1), 5); }"),
    ("PointerMut", "cast", "let p = PointerMut.of(mut w[0]); unsafe { PointerMut.write(PointerMut.cast::<u8>(p), 5); }"),
    ("Mem", "replace", "let mut m = 1; let old = Mem.replace(mut m, 2);"),
    ("Math", "sqrt", "let m: f64 = Math.sqrt(0.5);"),
    ("Math", "floor", "let m: f64 = Math.floor(0.5);"),
    ("Math", "ceil", "let m: f64 = Math.ceil(0.5);"),
    ("Math", "round", "let m: f64 = Math.round(0.5);"),
    ("Math", "trunc", "let m: f64 = Math.trunc(0.5);"),
    ("Math", "exp", "let m: f64 = Math.exp(0.5);"),
    ("Math", "log", "let m: f64 = Math.log(0.5);"),
    ("Math", "log2", "let m: f64 = Math.log2(0.5);"),
    ("Math", "log10", "let m: f64 = Math.log10(0.5);"),
    ("Math", "sin", "let m: f64 = Math.sin(0.5);"),
    ("Math", "cos", "let m: f64 = Math.cos(0.5);"),
    ("Math", "tan", "let m: f64 = Math.tan(0.5);"),
    ("Math", "asin", "let m: f64 = Math.asin(0.5);"),
    ("Math", "acos", "let m: f64 = Math.acos(0.5);"),
    ("Math", "atan", "let m: f64 = Math.atan(0.5);"),
    ("Math", "pow", "let m: f32 = Math.pow(0.5, 2.0);"),
    ("Math", "atan2", "let m: f32 = Math.atan2(0.5, 2.0);"),
    ("Math", "hypot", "let m: f32 = Math.hypot(0.5, 2.0);"),
    ("Math", "pi", "let m: f64 = Math.pi();"),
    ("Math", "e", "let m: f64 = Math.e();"),
    ("Math", "tau", "let m: f64 = Math.tau();"),
    ("Math", "abs", "let m = Math.abs(-3i64); let n = Math.abs(-0.5f64);"),
];

/// The types whose placeholder bodies only the prelude's own bodies call:
/// the memory under the collections, the shared types and threads. The
/// samples reach them through `Vec`, `String`, `Table`, `Rc`, `Cell`,
/// `Thread`, `Process`, `Env`, `Console`, `File`, `Net`, `Instant` and
/// `Thread.sleep`.
const INTERNAL_TYPES: [&str; 11] = [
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
];

// A prelude body that only calls itself stands for an
// operation the compiler implements. Each one a program can call has a
// sample here, so a new placeholder can't be added without a native form.
#[test]
fn accepts_a_sample_for_every_placeholder_body_of_the_prelude() {
    let placeholders: Vec<(String, String)> =
        crate::project::prelude_methods(crate::project::PRELUDE_CODE_PATH)
            .into_iter()
            .filter(|(ty, method)| {
                !INTERNAL_TYPES.contains(&ty.as_str())
                    && crate::project::is_placeholder_body(method)
            })
            .map(|(ty, method)| (ty, method.name))
            .collect();
    assert!(placeholders.len() > 20, "found {placeholders:?}");
    let has = |ty: &str, name: &str| PLACEHOLDER_SAMPLES.iter().any(|s| s.0 == ty && s.1 == name);
    let missing: Vec<_> = placeholders
        .iter()
        .filter(|(ty, name)| !has(ty, name))
        .collect();
    assert!(
        missing.is_empty(),
        "a placeholder has no sample {missing:?}"
    );
    let stale: Vec<_> = PLACEHOLDER_SAMPLES
        .iter()
        .filter(|sample| {
            !placeholders
                .iter()
                .any(|(ty, name)| ty == sample.0 && name == sample.1)
        })
        .map(|sample| format!("{}.{}", sample.0, sample.1))
        .collect();
    assert!(
        stale.is_empty(),
        "a sample's body is no placeholder now {stale:?}"
    );
}

// 04 §11.02 "Two move analyses": the ownership pass and drop elaboration
// agree on every named local both drop.

fn drop_differences(schema: &str, source: &str) -> Vec<crosscheck::Disagreement> {
    let project = TempProject::with_files("crosscheck", schema, source);
    crosscheck::project_drop_disagreements(project.path()).expect("the program checks and lowers")
}

const GUARD: &str = "type Guard = { id: i32; } impl Guard = { let drop(mut this): unit; } type Pair = { a: Guard; b: Guard; }";
const GUARD_DROP: &str =
    "impl Guard = { let drop(this) { } } let take(move g: Guard): i32 { return g.id; }";

#[test]
fn accepts_move_analyses_that_agree_on_whole_moved_and_partly_moved_locals() {
    let differences = drop_differences(
        GUARD,
        &format!(
            "{GUARD_DROP} let main(): i32 {{ \
                 let kept = Guard {{ id: 1; }}; \
                 let given = Guard {{ id: 2; }}; \
                 let sometimes = Guard {{ id: 3; }}; \
                 let pair = Pair {{ a: Guard {{ id: 4; }}; b: Guard {{ id: 5; }}; }}; \
                 let mut total = take(move given) + take(move pair.a); \
                 if (total > 100) {{ total = total + take(move sometimes); }} \
                 return total + kept.id; \
             }}"
        ),
    );
    assert!(differences.is_empty(), "{differences:#?}");
}

// Two bindings of one name in one function are two locals: one with a
// destructor moved out of, one with none (04 §11.02 "Two move analyses").
#[test]
fn accepts_move_analyses_that_agree_on_two_bindings_of_one_name() {
    let differences = drop_differences(
        GUARD,
        &format!(
            "{GUARD_DROP} \
             let make(id: i32): Result<Guard, i32> {{ return Result.Ok {{ value: Guard {{ id: id; }} }}; }} \
             let count(n: i32): Result<i32, i32> {{ return Result.Ok {{ value: n }}; }} \
             let main(): i32 {{ \
                 let a = match (make(1)) {{ | Result.Ok ok => {{ ok.value }} | Result.Err err => {{ return 0; }} }}; \
                 match (count(2)) {{ | Result.Ok ok => {{}} | Result.Err err => {{}} }}; \
                 return a.id; \
             }}"
        ),
    );
    assert!(differences.is_empty(), "{differences:#?}");
}

// The comparison keys a local by its declaring node, so each named local
// drop elaboration finds carries one: a local without it would not be
// compared (04 §11.02 "Two move analyses").
#[test]
fn accepts_named_local_drops_that_each_name_their_declaration() {
    let project = TempProject::with_files(
        "crosscheck",
        GUARD,
        &format!(
            "{GUARD_DROP} let keep(move g: Guard, n: i32): i32 {{ return g.id + n; }} \
             let main(): i32 {{ \
                 let kept = Guard {{ id: 1; }}; \
                 let pair = Pair {{ a: Guard {{ id: 4; }}; b: Guard {{ id: 5; }}; }}; \
                 let held = keep(Guard {{ id: 3; }}, $); \
                 let total = take(move pair.a) + held(4); \
                 return match (Option.Some {{ value: kept }}) {{ \
                     | Option.Some some => {{ total + some.value.id }} \
                     | Option.None => {{ total }} \
                 }}; \
             }}"
        ),
    );
    let loaded = crate::project::load_project(project.path()).expect("the project loads");
    let drops = crate::driver::on_large_stack(move || {
        let checked = crate::driver::check_project(loaded);
        super::lower(&checked, "main")
            .expect("the program lowers")
            .local_drops
    });
    let names: Vec<&str> = drops.iter().map(|drop| drop.name.as_str()).collect();
    for expected in ["kept", "pair", "held", "some", "g"] {
        assert!(
            names.contains(&expected),
            "no drop of {expected}: {names:?}"
        );
    }
    let missing: Vec<_> = drops
        .iter()
        .filter(|drop| drop.declarations.is_empty())
        .collect();
    assert!(
        missing.is_empty(),
        "named drops with no declaration {missing:#?}"
    );
}

// A partial application that holds an owned value is called once: its
// call moves it for both passes (03 §09.01). The comparison found that the
// ownership pass didn't record this move.
#[test]
fn accepts_move_analyses_that_agree_on_a_closure_its_call_consumes() {
    let differences = drop_differences(
        GUARD,
        &format!(
            "{GUARD_DROP} let keep(move g: Guard, n: i32): i32 {{ return g.id + n; }} \
             let main(): i32 {{ let held = keep(Guard {{ id: 3; }}, $); return held(4); }}"
        ),
    );
    assert!(differences.is_empty(), "{differences:#?}");
}

// An operation named as a value is one function per type argument list,
// reused by every value of that list (04 §11.02).
#[test]
fn accepts_one_function_per_instance_of_an_operation_value() {
    let project = TempProject::with_files(
        "lower",
        "type Pair<T> = { first: T; } impl<T> Pair<T> = { let pick<U>(this, move u: U): U; }",
        "impl<T> Pair<T> = { let pick<U>(this, move u: U): U { return u; } }\
         let main(): i32 {\
           let p = Pair { first: 0; };\
           let f = Pair.pick::<i32>; let g = Pair.pick::<i32>; let h = Pair.pick::<bool>;\
           let flag = h(p, true);\
           return f(p, 1) + g(p, 2);\
         }",
    );
    let program = lower_project(&project, "main").unwrap();
    let picks: Vec<_> = program
        .module
        .functions
        .iter()
        .map(|function| function.symbol.as_str())
        .filter(|symbol| symbol.contains("pick"))
        .collect();
    assert_eq!(picks.len(), 2, "{picks:?}");
}

// A table of a union is one table header per variant, in declaration
// order: 24 bytes each on a 64-bit target, as `layout.inspect` reports
// (02 §07.01), and the module verifies.
#[test]
fn accepts_the_header_of_a_table_of_a_union() {
    let program = lower_project(
        &TempProject::with_files(
            "lower",
            "table Shape | Circle { radius: i32; } | Rect { width: i32; height: i32; } | Dot;",
            "let main(): usize { let t: Table<Shape> = Table.new(); return Table.len(t); }",
        ),
        "main",
    )
    .unwrap();
    crate::ir::verify(&program.module).unwrap();
    let (index, header) = program
        .module
        .types
        .iter()
        .enumerate()
        .find(|(_, ty)| ty.name == "core.Table<Shape, Global>")
        .expect("the table's header type");
    let crate::ir::TypeDefKind::Record(fields) = &header.kind else {
        panic!("a record of sub-tables {header:?}");
    };
    let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
    assert_eq!(names, ["Circle", "Rect", "Dot"], "{names:?}");
    let layout = crate::ir::layout::layout(&program.module, &IrType::Named(index as u32)).unwrap();
    assert_eq!((layout.size, layout.align), (72, 8), "{layout:?}");
}

#[test]
fn accepts_a_build_that_emits_nothing_from_tests() {
    let project = TempProject::new("lower-tests-tree");
    project.write("src/main.sr", "let main(): i32 {\n    return 0;\n}\n");
    project.write(
        "tests/main.tests.sr",
        "let helper(): i32 {\n    return main() + 1;\n}\n\ntest \"main\" {\n    let x = helper();\n}\n",
    );
    let program = lower_project(&project, "main").unwrap();
    let text = crate::ir::print_module(&program.module);
    assert!(
        !text.contains("test") && !text.contains("helper"),
        "nothing from `tests/` reaches the IR {text}"
    );
}

// An operation the compiler expands where it is called, named as a value,
// is one function per parameter type list, however many values name it
// (04 §11.02.11 "Function values").
#[test]
fn accepts_one_function_per_compiler_expanded_operation_value() {
    let program = lower_source(
        "let count<F: Fn(str) -> usize>(move f: F, s: str): usize { return f(s); }\
         let main(): usize { return count(String.len, \"ab\") + count(String.len, \"cde\"); }",
        "main",
    )
    .unwrap();
    let lengths: Vec<_> = program
        .module
        .functions
        .iter()
        .map(|function| function.symbol.as_str())
        .filter(|symbol| symbol.starts_with("struck.String.len"))
        .collect();
    assert_eq!(
        lengths,
        ["struck.String.len<&str>"],
        "one function {lengths:?}"
    );
}

// 04 §11.02.15: a long `Array.filled` and `Vec.from` of an array lower to
// a loop over the indices, so the IR doesn't grow with the length.
#[test]
fn accepts_a_long_array_filled_and_vec_from_lowered_as_loops() {
    let program = lower_source(
        "let main(): usize {
  let b: Array<u8, 4096> = Array.filled(7u8);
  let v = Vec.from(b);
  return Vec.len(v);
}",
        "main",
    )
    .expect("lowers");
    let text = crate::ir::print_module(&program.module);
    let main: String = text
        .split("\nfn ")
        .filter(|function| function.contains("main"))
        .collect();
    assert!(main.len() < 20_000, "`main` lowers to {} bytes", main.len());
}

/// `module` as its golden prints it: a location in a prelude file is left
/// out, so an edit to the standard library moves no golden.
fn golden_text(module: &crate::ir::Module) -> String {
    let mut module = module.clone();
    let prelude: Vec<u32> = (0u32..)
        .zip(&module.files)
        .filter(|(_, path)| path.starts_with("<core>/"))
        .map(|(index, _)| index)
        .collect();
    let keep = |loc: &mut Option<crate::ir::Loc>| {
        if loc.is_some_and(|loc| prelude.contains(&loc.file)) {
            *loc = None;
        }
    };
    for function in &mut module.functions {
        keep(&mut function.loc);
        for block in &mut function.blocks {
            for statement in &mut block.statements {
                keep(&mut statement.loc);
            }
            keep(&mut block.terminator.loc);
        }
    }
    crate::ir::print_module(&module)
}

/// Lowers the golden `name` with every prelude file given one more line at
/// its start, and checks that the golden doesn't change.
#[test]
fn accepts_goldens_unchanged_when_the_prelude_moves() {
    let name = "abstraction";
    let text = std::fs::read_to_string(golden_dir().join(format!("{name}.sr"))).unwrap();
    let golden = std::fs::read_to_string(golden_dir().join(format!("{name}.ir"))).unwrap();
    assert!(
        golden.contains("file \"<core>/"),
        "the golden lowers prelude code: {golden}"
    );
    let schema = std::fs::read_to_string(golden_dir().join(format!("{name}.srd"))).unwrap();
    let project = TempProject::with_files("lower", &schema, &text);
    let mut loaded = load_project(project.path()).unwrap();
    let moved = |path: &str| format!("\n{}", crate::project::prelude_text(path).unwrap());
    loaded.prelude.schema = Some(moved(crate::project::PRELUDE_PATH));
    loaded.prelude.code = Some(moved(crate::project::PRELUDE_CODE_PATH));
    let program = on_large_stack(move || lower(&check_project(loaded), "main")).unwrap();
    assert_eq!(golden_text(&program.module), golden, "the golden moved");
}

// `String.len` of a `mut String` parameter reads the length of the view
// the parameter lends (02 §07.03).
#[test]
fn accepts_the_length_of_a_mut_string_parameter() {
    let program = lower_source(
        "let grow(mut text: String): usize { return String.len(text); }\n\
         let main(): usize { let mut text = String.from(\"ab\"); return grow(mut text); }",
        "main",
    )
    .unwrap();
    let verified = crate::ir::verify(&program.module);
    assert!(
        verified.is_ok(),
        "why {verified:?}\n{}",
        crate::ir::print_module(&program.module)
    );
}

// A call's `Vec<u8>` passed where a byte slice is asked for lends its view
// (02 §07.03), as a local's does.
#[test]
fn accepts_a_call_result_lent_as_a_byte_slice() {
    let program = lower_source(
        "let bytesOf(n: u8): Vec<u8> { let mut out: Vec<u8> = Vec.new(); Vec.push(mut out, n); return out; }\n\
         let main(): usize { let text = String.fromUtf8Lossy(bytesOf(65)); return String.len(text); }",
        "main",
    )
    .unwrap();
    let verified = crate::ir::verify(&program.module);
    assert!(
        verified.is_ok(),
        "why {verified:?}\n{}",
        crate::ir::print_module(&program.module)
    );
}

// A character literal reaches lowering decoded (06 §15.16): `'\\'` is one
// backslash, not the start of an escape.
#[test]
fn accepts_a_backslash_character_literal() {
    let program = lower_source(
        "let main(): bool { let c = 'a'; return c == '\\\\' || c == '\\'' || c == '\\n'; }",
        "main",
    );
    assert!(program.is_ok(), "why {:?}", program.err());
}

/// Assigning a whole `mut` parameter or `mut this` of a record stores
/// through its reference (02 §06.01.06): the IR verifies.
#[test]
fn accepts_assigning_a_whole_mut_parameter() {
    let project = TempProject::with_files(
        "lower",
        "type Pair = { pub a: u8; }\nimpl Pair = { let set(mut this, n: u8): unit; }",
        "impl Pair = { let set(mut this, n: u8): unit { this = Pair { a: n }; } }\n\
         let reset(mut p: Pair): unit { p = Pair { a: 7u8 }; }\n\
         let main(): u8 { let mut p = Pair { a: 1u8 }; p.set(2u8); reset(mut p); return p.a; }",
    );
    let program = lower_project(&project, "main").unwrap();
    let errors = crate::ir::verify(&program.module).err().unwrap_or_default();
    assert!(errors.is_empty(), "the IR must verify: {errors:?}");
}

#[test]
fn accepts_comparing_a_field_of_a_returned_view() {
    let project = TempProject::with_files(
        "lower",
        "type Kind =\n  | Eof\n  | Word { text: String }\n\
         type Token = { kind: Kind; }\n\
         type Holder = { tokens: Vec<Token>; }\n\
         impl Holder = { let current(this): View<Token>; let atEof(this): bool; }",
        "impl Holder = {\n\
           let current(this): View<Token> { return this.tokens[0]; }\n\
           let atEof(this): bool { return this.current().kind == Kind.Eof; }\n\
         }\n\
         let main(): i32 {\n\
           let mut tokens: Vec<Token> = Vec.new();\n\
           Vec.push(mut tokens, Token { kind: Kind.Eof });\n\
           let h = Holder { tokens: tokens };\n\
           if (h.atEof()) { return 1; }\n\
           return 0;\n\
         }",
    );
    let program = lower_project(&project, "main").unwrap();
    let errors = crate::ir::verify(&program.module).err().unwrap_or_default();
    assert!(errors.is_empty(), "the IR must verify: {errors:?}");
}

#[test]
fn accepts_passing_a_mut_receiver_to_a_read_parameter() {
    let project = TempProject::with_files(
        "lower",
        "type Holder = { pub count: u8; }\nimpl Holder = { let bump(mut this): u8; }",
        "impl Holder = { let bump(mut this): u8 { return peek(this); } }\n\
         let peek(h: Holder): u8 { return h.count; }\n\
         let main(): u8 { let mut h = Holder { count: 3u8 }; return h.bump(); }",
    );
    let program = lower_project(&project, "main").unwrap();
    let errors = crate::ir::verify(&program.module).err().unwrap_or_default();
    assert!(errors.is_empty(), "the IR must verify: {errors:?}");
}

// A generic body calls `eq` on a `String`, which has no `eq` method of its
// own: the call compares as `==` does (01 §05.04.07).
#[test]
fn accepts_calling_eq_on_a_string_in_a_generic_body() {
    let project = TempProject::with_source(
        "lower",
        "let main(): usize {\n\
           let mut names: Vec<String> = Vec.from([String.from(\"a\"), String.from(\"a\"), String.from(\"b\")]);\n\
           Vec.dedup(mut names);\n\
           return Vec.len(names);\n\
         }",
    );
    let program = lower_project(&project, "main");
    assert!(program.is_ok(), "it lowers: {:?}", program.err());
    let errors = crate::ir::verify(&program.unwrap().module)
        .err()
        .unwrap_or_default();
    assert!(errors.is_empty(), "the IR must verify: {errors:?}");
}

/// The tests that sweep every fixture, sample or case, on the parallel
/// runner: `scripts/quick.sh` skips them with `--skip sweep::`.
mod sweep {
    use super::*;
    use crate::driver::stage_compare::{
        compare_projects, compare_stage, missing_counterparts, project_inputs, struck_compiler,
        StageInput,
    };

    /// A project whose `main` runs `sample` over the values it names.
    fn sample_project(sample: &str) -> TempProject {
        let project = TempProject::with_files(
            "placeholder",
            "type Item = { n: i64; } impl Item = { when Clone; }",
            &format!(
                "impl Item = {{ when Clone {{ let clone(this) {{ return Item {{ n: this.n; }}; }} }} }}\
                 let main(): i64 {{\
                   let mut v: Vec<i64> = Vec.new(); Vec.push(mut v, 1); Vec.push(mut v, 2);\
                   let mut w: Vec<i64> = Vec.new(); Vec.push(mut w, 3);\
                   let mut b: Vec<u8> = Vec.new(); Vec.push(mut b, 65);\
                   let mut t: Table<Item> = Table.new(); Table.push(mut t, Item {{ n: 1; }});\
                   {sample}\
                   return 0;\
                 }}"
            ),
        );
        // An asset for `Asset.bytes` to read (02 §08.02.03).
        project.write(
            "struck.json",
            r#"{ "name": "placeholder", "version": "0.1.0", "assets": { "logo": "logo.bin" } }"#,
        );
        project.write_bytes("assets/logo.bin", &[1, 2, 3]);
        project
    }

    /// Every test of the IR, lowering and the IR passes has a counterpart in
    /// `compiler/tests/` (04 §11.01.01).
    #[test]
    fn accepts_a_struck_counterpart_of_every_ir_test() {
        let pairs = [
            (
                include_str!("../ir/tests.rs"),
                include_str!("../../compiler/tests/ir.tests.sr"),
            ),
            (
                include_str!("tests.rs"),
                include_str!("../../compiler/tests/lower.tests.sr"),
            ),
            (
                include_str!("../opt/tests.rs"),
                include_str!("../../compiler/tests/opt.tests.sr"),
            ),
        ];
        let missing: Vec<String> = pairs
            .iter()
            .flat_map(|(rust, struck)| missing_counterparts(&[rust], &[struck]))
            .collect();
        assert!(
            missing.is_empty(),
            "tests with no Struck counterpart: {missing:?}"
        );
    }

    /// The Struck IR parser, printer and verifier of `compiler/` (04
    /// §11.01.01) give the text and the errors of these on every golden.
    #[test]
    fn accepts_the_struck_ir_equal_to_this_one() {
        let Some(compiler) = struck_compiler() else {
            return;
        };
        let mut inputs = Vec::new();
        for folder in [golden_dir(), golden_dir().join("..")] {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().is_some_and(|ext| ext == "ir") {
                    inputs.push(StageInput {
                        name: path.display().to_string(),
                        text: std::fs::read_to_string(&path).unwrap(),
                        schema: false,
                    });
                }
            }
        }
        assert!(inputs.len() > 20, "the goldens are missing");
        let failures = compare_stage(&compiler.path, "ir", &inputs, |source| {
            crate::driver::stage::stage_text("ir", source).unwrap()
        });
        assert!(
            failures.is_empty(),
            "the Struck IR text differs on {} of {} goldens:\n{}",
            failures.len(),
            inputs.len(),
            failures.join("\n")
        );
    }

    /// The Struck lowering of `compiler/` and its IR passes give the IR,
    /// before and after optimization, of these on every conformance
    /// fixture, package and example, on `compiler/`, and on the programs of
    /// the goldens and the placeholder samples (04 §11.01.01).
    #[test]
    fn accepts_the_struck_lowering_equal_to_this_one() {
        let Some(compiler) = struck_compiler() else {
            return;
        };
        let mut projects: Vec<TempProject> = PLACEHOLDER_SAMPLES
            .iter()
            .map(|(_, _, sample)| sample_project(sample))
            .collect();
        for entry in std::fs::read_dir(golden_dir()).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "sr") {
                let text = std::fs::read_to_string(&path).unwrap();
                let schema = std::fs::read_to_string(path.with_extension("srd"));
                projects.push(match schema {
                    Ok(schema) => TempProject::with_files("lower", &schema, &text),
                    Err(_) => TempProject::with_source("lower", &text),
                });
            }
        }
        let mut roots = project_inputs();
        roots.extend(projects.iter().map(|project| project.path().to_owned()));
        let failures = compare_projects(&compiler.path, "lower", &roots, |root| {
            on_large_stack(|| crate::stage::lower_text(root))
        });
        assert!(
            failures.is_empty(),
            "the Struck lowering differs on {} of {} projects:\n{}",
            failures.len(),
            roots.len(),
            failures.join("\n")
        );
    }

    /// Each `name.sr`, with the schema in `name.srd` if there is one, lowers
    /// to the IR in `name.ir`, which verifies and round-trips.
    /// `STRUCK_BLESS=1` rewrites the goldens.
    #[test]
    fn accepts_source_programs_that_lower_to_their_ir_goldens() {
        let bless = std::env::var("STRUCK_BLESS").ok().as_deref() == Some("1");
        let mut sources: Vec<_> = std::fs::read_dir(golden_dir())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "sr"))
            .collect();
        sources.sort();
        assert!(sources.len() >= 4, "the goldens are missing: {sources:?}");
        crate::test_support::for_each_fixture(
            &sources,
            |source| source.display().to_string(),
            |source| {
                let text = std::fs::read_to_string(source).unwrap();
                let program = match std::fs::read_to_string(source.with_extension("srd")) {
                    Ok(schema) => {
                        lower_project(&TempProject::with_files("lower", &schema, &text), "main")
                    }
                    Err(_) => lower_source(&text, "main"),
                }
                .unwrap_or_else(|error| panic!("{}: {error}", source.display()));
                if let Err(errors) = crate::ir::verify(&program.module) {
                    panic!(
                        "{}: the lowered IR doesn't verify: {errors:?}",
                        source.display()
                    );
                }
                let printed = crate::ir::print_module(&program.module);
                let reparsed = crate::ir::parse_module(&printed).unwrap();
                assert_eq!(
                    reparsed,
                    program.module,
                    "{}: the IR must round-trip",
                    source.display()
                );
                let printed = golden_text(&program.module);
                let golden = source.with_extension("ir");
                if bless {
                    std::fs::write(&golden, &printed).unwrap();
                    return;
                }
                let expected = std::fs::read_to_string(&golden)
                    .unwrap_or_else(|_| panic!("{} has no golden; bless it", source.display()));
                assert_eq!(printed, expected, "{}: the IR changed", source.display());
            },
        );
    }

    #[test]
    fn accepts_every_placeholder_sample_lowered() {
        let failed: Vec<String> = crate::test_support::for_each_fixture(
            PLACEHOLDER_SAMPLES,
            |(ty, name, _)| format!("{ty}.{name}"),
            |(ty, name, sample)| {
                let project = sample_project(sample);
                lower_project(&project, "main")
                    .err()
                    .map(|error| format!("{ty}.{name}: {error}"))
            },
        )
        .into_iter()
        .flatten()
        .collect();
        assert!(failed.is_empty(), "each sample lowers {failed:#?}");
    }

    #[test]
    fn accepts_move_analyses_that_agree_on_every_valid_fixture() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let mut sources = Vec::new();
        let mut folders = vec![root.join("conformance"), root.join("benchmarks")];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.ends_with("src/main.sr")
                    && !path.to_string_lossy().contains("/invalid/")
                {
                    sources.push(path);
                }
            }
        }
        sources.sort();
        let compared = crate::test_support::for_each_fixture(
            &sources,
            |source| source.display().to_string(),
            |source| {
                let project = source.parent().unwrap().parent().unwrap();
                let differences = crosscheck::project_drop_disagreements(project)?;
                assert!(differences.is_empty(), "{differences:#?}");
                Some(())
            },
        )
        .into_iter()
        .flatten()
        .count();
        assert!(compared > 20, "only {compared} fixtures were compared");
    }

    // Lowering refuses of each conformance fixture that checks without
    // errors, whose pure tests and `main` the interpreter runs, exactly what
    // `refusals.txt` lists (04 §11.01.06 "What it runs").
    #[test]
    fn accepts_the_listed_refusals_of_every_conformance_program() {
        use crate::lower::test_helpers::{listed_refusal, program_hash, refusal, refusal_line};
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/conformance");
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("manifest.json")).unwrap())
                .unwrap();
        let fixtures: Vec<&serde_json::Value> = manifest["projects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|fixture| {
                fixture["diagnostics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|diagnostic| {
                        diagnostic["code"]
                            .as_str()
                            .is_some_and(|code| code.starts_with('V') || code.starts_with('W'))
                    })
            })
            .collect();
        assert!(fixtures.len() > 300, "the fixtures: {}", fixtures.len());
        let wrong: Vec<String> = crate::test_support::for_each_fixture(
            &fixtures,
            |fixture| fixture["id"].as_str().unwrap_or("?").to_owned(),
            |fixture| {
                let dir = root.join(
                    fixture["source"]
                        .as_str()
                        .unwrap()
                        .trim_start_matches("tests/fixtures/conformance/")
                        .trim_end_matches("/src/main.sr"),
                );
                let name = fixture["id"].as_str().unwrap().to_owned();
                let hash = program_hash(&dir);
                let loaded = load_project(&dir).unwrap();
                let got = on_large_stack(move || refusal(&check_project(loaded)));
                let listed = listed_refusal(&name, &hash);
                (got.as_deref() != listed).then(|| {
                    got.map(|refusal| refusal_line(&name, &hash, &refusal))
                        .unwrap_or_else(|| format!("{name}: lowers whole, the list {listed:?}"))
                })
            },
        )
        .into_iter()
        .flatten()
        .collect();
        assert!(
            wrong.is_empty(),
            "lines of src/lower/refusals.txt that differ:\n{}",
            wrong.join("\n")
        );
    }
}
