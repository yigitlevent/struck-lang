use super::*;
use crate::driver::{check_project, on_large_stack};
use crate::lower::lower;
use crate::project::load_project;
use crate::test_support::TempProject;

/// `source`'s module, lowered from `main` and run through `passes`; the
/// remarks they made. The module must verify before and after.
fn optimized(source: &str, passes: Passes) -> (Module, Vec<Remark>) {
    optimized_with("", source, passes)
}

/// `optimized`, with `types` as `types/main.srd` when it isn't empty.
fn optimized_with(types: &str, source: &str, passes: Passes) -> (Module, Vec<Remark>) {
    let project = if types.is_empty() {
        TempProject::with_source("opt", source)
    } else {
        TempProject::with_files("opt", types, source)
    };
    let loaded = load_project(project.path()).unwrap();
    on_large_stack(move || {
        let checked = check_project(loaded);
        let mut module = lower(&checked, "main").unwrap().module;
        crate::ir::verify(&module).unwrap();
        let remarks = optimize(&mut module, &passes);
        assert!(
            crate::ir::verify(&module).is_ok(),
            "the passes must keep the IR valid: {:?}",
            crate::ir::verify(&module)
        );
        (module, remarks)
    })
}

fn function<'m>(module: &'m Module, name: &str) -> &'m Function {
    module
        .functions
        .iter()
        .find(|function| function.symbol.ends_with(&format!(".{name}")))
        .unwrap_or_else(|| panic!("no function `{name}`"))
}

fn aborts(function: &Function) -> usize {
    function
        .blocks
        .iter()
        .filter(|block| matches!(block.terminator.kind, TerminatorKind::Abort(_)))
        .count()
}

const ARITHMETIC: &str = "let main(): i32 { let a = 2; let b = a * 3 + 1; return b - 4; }";

#[test]
fn accepts_folding_of_constants_and_their_overflow_checks() {
    let (before, _) = optimized(ARITHMETIC, Passes::NONE);
    assert!(
        aborts(function(&before, "main")) > 0,
        "lowering checks overflow"
    );
    let (module, remarks) = optimized(ARITHMETIC, Passes::ALL);
    let main = function(&module, "main");
    assert_eq!(aborts(main), 0, "no overflow can happen: {main:?}");
    let returns: Vec<_> = main
        .blocks
        .iter()
        .filter_map(|block| match &block.terminator.kind {
            TerminatorKind::Return(value) => Some(value.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        returns,
        [Operand::Const(Constant::Int(3, IntKind::I32))],
        "{main:?}"
    );
    assert!(
        remarks
            .iter()
            .any(|remark| remark.pass == "fold" && remark.applied && remark.loc.is_some()),
        "{remarks:?}"
    );
    assert!(
        remarks
            .iter()
            .any(|remark| remark.pass == "dead_code" && remark.applied),
        "{remarks:?}"
    );
}

#[test]
fn accepts_an_overflow_that_folding_keeps() {
    let (module, _) = optimized(
        "let main(): i8 { let a: i8 = 100; return a + a; }",
        Passes::ALL,
    );
    let main = function(&module, "main");
    let overflows = main
        .blocks
        .iter()
        .filter(|block| {
            matches!(
                block.terminator.kind,
                TerminatorKind::Abort(AbortKind::Overflow)
            )
        })
        .count();
    assert_eq!(overflows, 1, "100 + 100 overflows an i8: {main:?}");
}

#[test]
fn accepts_inlining_of_small_functions_but_not_recursive_ones() {
    let source = "let add(a: i32, b: i32): i32 { return a + b; }\
        let count(n: i32): i32 { if (n == 0) { return 0; } return count(n - 1) + 1; }\
        let main(): i32 { let x: i32 = 4; return add(x, 5) + count(3); }";
    let (module, remarks) = optimized(
        source,
        Passes {
            inline: true,
            ..Passes::NONE
        },
    );
    let main = function(&module, "main");
    let called: Vec<_> = main
        .blocks
        .iter()
        .filter_map(|block| match &block.terminator.kind {
            TerminatorKind::Call {
                callee: Callee::Direct(symbol),
                ..
            } => Some(symbol.clone()),
            _ => None,
        })
        .collect();
    assert!(
        !called.iter().any(|symbol| symbol.ends_with(".add")),
        "`add` is inlined: {called:?}"
    );
    assert!(
        called.iter().any(|symbol| symbol.ends_with(".count")),
        "`count` calls itself: {called:?}"
    );
    assert!(
        remarks.iter().any(|remark| remark.pass == "inline"
            && remark.applied
            && remark.message.contains(".add")
            && remark.loc.is_some()),
        "{remarks:?}"
    );
    assert!(
        remarks
            .iter()
            .any(|remark| !remark.applied && remark.message.contains("calls itself")),
        "{remarks:?}"
    );
}

#[test]
fn accepts_every_pass_switched_off() {
    let (before, remarks) = optimized(ARITHMETIC, Passes::NONE);
    assert!(remarks.is_empty(), "{remarks:?}");
    let project = TempProject::with_source("opt", ARITHMETIC);
    let loaded = load_project(project.path()).unwrap();
    let lowered = on_large_stack(move || lower(&check_project(loaded), "main").unwrap().module);
    assert_eq!(before, lowered, "no pass may change the module");
}

#[test]
fn rejects_folding_what_the_program_must_compute() {
    let int = |value: i128, kind| Operand::Const(Constant::Int(value, kind));
    for rvalue in [
        Rvalue::Binary(BinOp::Div, int(1, IntKind::I32), int(0, IntKind::I32)),
        Rvalue::Binary(BinOp::Rem, int(1, IntKind::I32), int(0, IntKind::I32)),
        Rvalue::Binary(
            BinOp::Div,
            int(i128::from(i32::MIN), IntKind::I32),
            int(-1, IntKind::I32),
        ),
        Rvalue::Binary(BinOp::Shl, int(1, IntKind::I32), int(32, IntKind::I32)),
        Rvalue::Binary(BinOp::Add, int(1, IntKind::I128), int(1, IntKind::I128)),
        Rvalue::Binary(
            BinOp::Add,
            Operand::Const(Constant::Float(0.1, crate::ir::FloatKind::F64)),
            Operand::Const(Constant::Float(0.2, crate::ir::FloatKind::F64)),
        ),
    ] {
        assert_eq!(fold_rvalue(&rvalue), None, "{rvalue:?}");
    }
    let wrapped = fold_rvalue(&Rvalue::Binary(
        BinOp::Add,
        int(255, IntKind::U8),
        int(1, IntKind::U8),
    ));
    assert_eq!(wrapped, Some(Rvalue::Use(int(0, IntKind::U8))), "add wraps");
    let shifted = fold_rvalue(&Rvalue::Binary(
        BinOp::Shr,
        int(-8, IntKind::I8),
        int(1, IntKind::I8),
    ));
    assert_eq!(
        shifted,
        Some(Rvalue::Use(int(-4, IntKind::I8))),
        "signed shift"
    );
    let below = fold_rvalue(&Rvalue::Compare(
        CmpOp::Lt,
        int(200, IntKind::U8),
        int(3, IntKind::U8),
    ));
    assert_eq!(
        below,
        Some(Rvalue::Use(Operand::Const(Constant::Bool(false)))),
        "unsigned compare"
    );
}

// ----- elide: which boxes stay in their function (02 §06.03) ----------

/// Each `box` statement of `main` in the IR text: whether it is kept, and
/// why.
fn kept(text: &str) -> Vec<Option<String>> {
    let module = crate::ir::parse_module(text).unwrap_or_else(|error| panic!("{error:?}"));
    let recursive = super::elide::may_recurse(&module);
    let main = function(&module, "main");
    super::elide::box_fates(&module, main, recursive.contains(&main.symbol))
        .into_iter()
        .map(|fate| fate.kept)
        .collect()
}

/// `main` with `locals` and the body `body`, beside a function `sink` that
/// takes a box.
fn with_main(locals: &str, body: &str) -> String {
    format!(
        "file \"src/main.sr\"\n\
         fn @_S.main.sink(_0: box i32 \"b\") -> unit {{\n\
         bb0:\n  drop _0\n  return const unit\n}}\n\
         fn @_S.main.main() -> i32 {{\n{locals}\nbb0:\n{body}\n}}\n"
    )
}

fn leaves_because(locals: &str, body: &str, why: &str) {
    let fates = kept(&with_main(locals, body));
    assert!(
        matches!(fates.as_slice(), [Some(reason)] if reason.contains(why)),
        "kept because {why}: {fates:?}"
    );
}

#[test]
fn rejects_eliding_a_returned_box() {
    let text = "file \"src/main.sr\"\n\
        fn @_S.main.make() -> box i32 {\n  let _0: box i32\nbb0:\n  _0 = box(const i32 1)\n  return move _0\n}\n\
        fn @_S.main.main() -> i32 {\nbb0:\n  return const i32 0\n}\n";
    let module = crate::ir::parse_module(text).unwrap();
    let make = function(&module, "make");
    let fates = super::elide::box_fates(&module, make, false);
    assert!(
        matches!(fates.as_slice(), [fate] if fate.kept.as_deref() == Some("it is returned")),
        "{fates:?}"
    );
}

#[test]
fn rejects_eliding_a_box_passed_to_a_call() {
    leaves_because(
        "  let _0: box i32\n  let _1: unit",
        "  _0 = box(const i32 1)\n  call @_S.main.sink(move _0) -> _1 then bb1\nbb1:\n  return const i32 0",
        "passed to a call",
    );
}

#[test]
fn rejects_eliding_a_box_put_into_another_value() {
    leaves_because(
        "  let _0: box i32\n  let _1: (box i32, i32)",
        "  _0 = box(const i32 1)\n  _1 = tuple(move _0, const i32 2)\n  drop _1\n  return const i32 0",
        "another value",
    );
}

#[test]
fn rejects_eliding_a_box_stored_through_a_reference() {
    let fates = kept(&with_main(
        "  let _0: box i32\n  let _1: box i32\n  let _2: &mut box i32",
        "  _1 = box(const i32 1)\n  _0 = box(const i32 2)\n  _2 = ref mut _1\n  drop _1\n  _2.* = move _0\n  drop _1\n  return const i32 0",
    ));
    assert!(
        matches!(fates.as_slice(), [Some(borrowed), Some(stored)]
            if borrowed.contains("box itself is borrowed") && stored.contains("stored elsewhere")),
        "a borrowed box and one stored through it are kept {fates:?}"
    );
}

#[test]
fn rejects_eliding_a_box_from_a_parameter() {
    let text = with_main("", "  return const i32 0");
    let module = crate::ir::parse_module(&text).unwrap();
    let sink = function(&module, "sink");
    assert!(
        super::elide::box_fates(&module, sink, false).is_empty(),
        "a parameter is not made by a `box` statement"
    );
}

#[test]
fn accepts_eliding_a_box_read_written_borrowed_moved_and_dropped() {
    let fates = kept(&with_main(
        "  let _0: box i32\n  let _1: box i32\n  let _2: i32\n  let _3: &i32",
        "  _0 = box(const i32 1)\n  _0.* = const i32 2\n  _2 = copy _0.*\n  _1 = move _0\n  _3 = ref _1.*\n  _2 = copy _3.*\n  drop _1\n  return copy _2",
    ));
    assert_eq!(fates, [None], "the box stays in the function");
}

#[test]
fn accepts_eliding_a_box_moved_out_then_freed() {
    let fates = kept(&with_main(
        "  let _0: box i32\n  let _1: i32",
        "  _0 = box(const i32 1)\n  _1 = move _0.*\n  free _0\n  return copy _1",
    ));
    assert_eq!(fates, [None], "the box stays in the function");
}

#[test]
fn rejects_eliding_a_box_made_in_a_loop() {
    leaves_because(
        "  let _0: box i32\n  let _1: bool",
        "  goto bb1\nbb1:\n  _0 = box(const i32 1)\n  drop _0\n  _1 = const false\n  branch copy _1, bb1, bb2\nbb2:\n  return const i32 0",
        "in a loop",
    );
}

#[test]
fn rejects_eliding_boxes_past_the_frame_limit() {
    let fates = kept(&with_main(
        "  let _0: box [i64; 400]\n  let _1: box [i64; 400]\n  let _2: [i64; 400]",
        "  _0 = box(move _2)\n  _1 = box(move _2)\n  drop _0\n  drop _1\n  return const i32 0",
    ));
    assert!(
        matches!(fates.as_slice(), [None, Some(why)] if why.contains("4096 bytes")),
        "the first fits, the second passes the limit {fates:?}"
    );
}

#[test]
fn rejects_eliding_a_box_in_a_function_that_calls_itself() {
    let text = "file \"src/main.sr\"\n\
        fn @_S.main.main() -> i32 {\n  let _0: box i32\n  let _1: i32\nbb0:\n  _0 = box(const i32 1)\n  drop _0\n  call @_S.main.main() -> _1 then bb1\nbb1:\n  return copy _1\n}\n";
    let fates = kept(text);
    assert!(
        matches!(fates.as_slice(), [Some(why)] if why.contains("call itself")),
        "{fates:?}"
    );
}

/// The functions on a call cycle: directly, through each other, through
/// a function value whose address is taken, and through a destructor.
#[test]
fn accepts_the_functions_that_may_call_themselves() {
    let text = "file \"src/main.sr\"\n\
        type %main.T = record { x: i32 } drop @_S.main.dropT\n\
        fn @_S.main.own() -> unit {\nbb0:\n  call @_S.main.own() then bb1\nbb1:\n  return const unit\n}\n\
        fn @_S.main.ping() -> unit {\nbb0:\n  call @_S.main.pong() then bb1\nbb1:\n  return const unit\n}\n\
        fn @_S.main.pong() -> unit {\nbb0:\n  call @_S.main.ping() then bb1\nbb1:\n  return const unit\n}\n\
        fn @_S.main.value() -> unit {\n  let _0: fn() -> unit\nbb0:\n  _0 = const fn @_S.main.value\n  call indirect copy _0() then bb1\nbb1:\n  return const unit\n}\n\
        fn @_S.main.dropT(_0: %main.T \"t\") -> unit {\n  let _1: %main.T\nbb0:\n  drop _1\n  return const unit\n}\n\
        fn @_S.main.leaf() -> unit {\nbb0:\n  call @_S.main.own() then bb1\nbb1:\n  return const unit\n}\n";
    let module = crate::ir::parse_module(text).unwrap_or_else(|error| panic!("{error:?}"));
    let mut recursive: Vec<String> = super::elide::may_recurse(&module).into_iter().collect();
    recursive.sort();
    assert_eq!(
        recursive,
        [
            "_S.main.dropT",
            "_S.main.own",
            "_S.main.ping",
            "_S.main.pong",
            "_S.main.value"
        ],
        "every function but `leaf` is on a cycle"
    );
}

// ----- elide on lowered programs ---------------------------------------

fn elided(source: &str) -> (Module, Vec<Remark>) {
    optimized(
        source,
        Passes {
            elide: true,
            ..Passes::NONE
        },
    )
}

fn boxes_made(function: &Function) -> usize {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.statements)
        .filter(|statement| {
            matches!(
                &statement.kind,
                StatementKind::Assign(_, Rvalue::Aggregate(AggregateKind::Box, _))
            )
        })
        .count()
}

fn elide_remarks(remarks: &[Remark]) -> Vec<(bool, String)> {
    remarks
        .iter()
        .filter(|remark| remark.pass == "elide")
        .map(|remark| (remark.applied, remark.message.clone()))
        .collect()
}

#[test]
fn accepts_a_local_box_moved_to_the_frame() {
    let (module, remarks) = elided(
        "let main(): i32 {\
           let b = Box.new(4);\
           let mut n = Box.new(1);\
           n = n + b;\
           let r: View<i32> = n;\
           return r;\
         }",
    );
    let main = function(&module, "main");
    assert_eq!(boxes_made(main), 0, "both boxes became locals {main:?}");
    let remarks = elide_remarks(&remarks);
    assert!(
        remarks.len() == 2
            && remarks
                .iter()
                .all(|(applied, message)| *applied && message.contains("became a local")),
        "{remarks:?}"
    );
}

#[test]
fn accepts_a_kept_box_that_is_returned() {
    let (module, remarks) = elided(
        "let make(): Box<i32> { return Box.new(1); }\
         let main(): i32 { let b = make(); return b; }",
    );
    assert_eq!(boxes_made(function(&module, "make")), 1, "the box stays");
    assert!(
        elide_remarks(&remarks)
            .iter()
            .any(|(applied, message)| !applied && message.contains("it is returned")),
        "{remarks:?}"
    );
}

#[test]
fn accepts_a_kept_try_box() {
    let (module, remarks) = elided(
        "let main(): i32 {\
           let b = Box.tryNew(3);\
           return match (b) { Ok ok => { ok.value } Err err => { 0 } };\
         }",
    );
    assert_eq!(
        boxes_made(function(&module, "main")),
        1,
        "a `try` box stays"
    );
    assert!(
        elide_remarks(&remarks)
            .iter()
            .any(|(applied, message)| !applied && message.contains("another value")),
        "{remarks:?}"
    );
}

#[test]
fn accepts_a_kept_box_made_in_a_loop() {
    let (module, remarks) = elided(
        "let main(): i32 {\
           let mut sum = 0;\
           for (let i in 0..3) { let b = Box.new(2); sum = sum + b; }\
           return sum;\
         }",
    );
    assert_eq!(boxes_made(function(&module, "main")), 1, "the box stays");
    assert!(
        elide_remarks(&remarks)
            .iter()
            .any(|(applied, message)| !applied && message.contains("in a loop")),
        "{remarks:?}"
    );
}

// ----- ranges ----------------------------------------------------------

/// `ranges`, then `dead_code` to drop the abort blocks it cut off.
fn ranged(source: &str) -> (Module, Vec<Remark>) {
    optimized(
        source,
        Passes {
            ranges: true,
            dead_code: true,
            ..Passes::NONE
        },
    )
}

#[test]
fn accepts_a_dropped_overflow_check_of_widened_operands() {
    let (module, remarks) = ranged(
        "let product(a: i32, b: i32): i64 { return i64.from(a) * i64.from(b); }\
         let main(): i64 { return product(3, 4); }",
    );
    let product = function(&module, "product");
    assert_eq!(
        aborts(product),
        0,
        "an `i32` product fits an `i64`: {product:?}"
    );
    assert!(
        remarks
            .iter()
            .any(|remark| remark.pass == "ranges" && remark.applied && remark.loc.is_some()),
        "{remarks:?}"
    );
}

#[test]
fn accepts_a_kept_overflow_check_of_full_range_operands() {
    let (module, _) = ranged(
        "let product(a: i64, b: i64): i64 { return a * b; }\
         let wide(a: i32, b: i64): i64 { return i64.from(a) * b; }\
         let main(): i64 { return product(3, 4) + wide(1, 2); }",
    );
    for name in ["product", "wide"] {
        let found = function(&module, name);
        assert_eq!(aborts(found), 1, "`{name}` can overflow: {found:?}");
    }
}

// ----- loops -----------------------------------------------------------

/// `loops`, then `dead_code`, as a build runs them.
fn looped(source: &str) -> (Module, Vec<Remark>) {
    optimized(
        source,
        Passes {
            loops: true,
            dead_code: true,
            ..Passes::NONE
        },
    )
}

fn looped_with(types: &str, source: &str) -> (Module, Vec<Remark>) {
    optimized_with(
        types,
        source,
        Passes {
            loops: true,
            dead_code: true,
            ..Passes::NONE
        },
    )
}

/// The `loops` remarks about `main`.
fn loop_remarks(remarks: &[Remark]) -> Vec<&Remark> {
    remarks
        .iter()
        .filter(|remark| remark.pass == "loops" && remark.function.ends_with(".main"))
        .collect()
}

const TWO_VECTORS: &str = "let main(): i32 {\
       let mut x: Vec<i32> = Vec.new();\
       let mut y: Vec<i32> = Vec.new();\
       for (let k in 0..4) { Vec.push(mut x, 1); Vec.push(mut y, 2); }\
       for (let i in 0..Vec.len(y)) { y[i] = x[i] + y[i]; }\
       return y[0];\
     }";

#[test]
fn accepts_a_loop_copy_without_the_bounds_check() {
    let (module, remarks) = looped(TWO_VECTORS);
    let found = loop_remarks(&remarks);
    assert!(
        found.iter().any(|remark| remark.applied
            && remark.loc.is_some()
            && remark.message.contains("3 bounds checks")),
        "{found:?}"
    );
    // The original loop stays for when the test fails: its three checks,
    // and none more.
    let main = function(&module, "main");
    let bounds = main
        .blocks
        .iter()
        .filter(|block| {
            matches!(
                block.terminator.kind,
                TerminatorKind::Abort(AbortKind::Bounds { .. })
            )
        })
        .count();
    assert_eq!(bounds, 4, "three in the loop and `y[0]`: {main:?}");
}

#[test]
fn accepts_the_proven_check_locations_in_the_loops_remark() {
    let (module, remarks) = looped(TWO_VECTORS);
    let main = function(&module, "main");
    let copied = loop_remarks(&remarks)
        .into_iter()
        .find(|remark| remark.applied && remark.message.contains("3 bounds checks"))
        .expect("the copied loop's remark");
    assert_eq!(copied.proven_checks.len(), 3, "{copied:?}");
    for &block in &copied.proven_checks {
        assert!(
            matches!(
                main.blocks[block as usize].terminator.kind,
                TerminatorKind::Abort(AbortKind::Bounds { .. })
            ),
            "block {block} is a bounds check's abort: {main:?}"
        );
    }
    // `y[0]`, after the loop, is not among them.
    let bounds = main
        .blocks
        .iter()
        .enumerate()
        .filter(|(index, block)| {
            matches!(
                block.terminator.kind,
                TerminatorKind::Abort(AbortKind::Bounds { .. })
            ) && !copied.proven_checks.contains(&(*index as u32))
        })
        .count();
    assert_eq!(bounds, 1, "only `y[0]` is left: {copied:?}");
}

#[test]
fn accepts_a_loop_left_alone_with_a_call() {
    let (_, remarks) = looped(TWO_VECTORS);
    let found = loop_remarks(&remarks);
    assert!(
        found
            .iter()
            .any(|remark| !remark.applied && remark.message.contains("a call")),
        "the loop that pushes: {found:?}"
    );
}

#[test]
fn accepts_a_loop_left_alone_over_the_size_limit() {
    let body = "y[i] = y[i] + 1; ".repeat(16);
    let source = format!(
        "let main(): i32 {{\
           let mut y: Vec<i32> = Vec.new();\
           Vec.push(mut y, 0);\
           for (let i in 0..Vec.len(y)) {{ {body} }}\
           return y[0];\
         }}"
    );
    let (_, remarks) = looped(&source);
    let found = loop_remarks(&remarks);
    assert!(
        found
            .iter()
            .any(|remark| !remark.applied && remark.message.contains("size limit")),
        "{found:?}"
    );
}

#[test]
fn accepts_a_delayed_overflow_check_in_the_loop_copy() {
    let (module, remarks) = looped(TWO_VECTORS);
    let found = loop_remarks(&remarks);
    assert!(
        found
            .iter()
            .any(|remark| remark.applied && remark.message.contains("1 overflow check recorded")),
        "{found:?}"
    );
    // The copy records the check with `or`; the loop as written keeps it.
    let main = function(&module, "main");
    let ors = main
        .blocks
        .iter()
        .flat_map(|block| &block.statements)
        .filter(|statement| {
            matches!(
                statement.kind,
                StatementKind::Assign(_, Rvalue::Binary(BinOp::Or, ..))
            )
        })
        .count();
    assert_eq!(ors, 1, "{main:?}");
}

#[test]
fn accepts_kept_overflow_checks_when_a_result_is_a_divisor() {
    let (_, remarks) = looped(
        "let main(): i32 {\
           let mut x: Vec<i32> = Vec.new();\
           let mut y: Vec<i32> = Vec.new();\
           for (let k in 0..4) { Vec.push(mut x, 1); Vec.push(mut y, 2); }\
           for (let i in 0..Vec.len(y)) { y[i] = 100 / (x[i] + y[i]); }\
           return y[0];\
         }",
    );
    let found = loop_remarks(&remarks);
    assert!(
        found
            .iter()
            .any(|remark| remark.applied && remark.message.contains("overflow checks kept")),
        "{found:?}"
    );
}

#[test]
fn accepts_kept_overflow_checks_when_there_are_two() {
    let (_, remarks) = looped(
        "let main(): i32 {\
           let mut x: Vec<i32> = Vec.new();\
           let mut y: Vec<i32> = Vec.new();\
           for (let k in 0..4) { Vec.push(mut x, 1); Vec.push(mut y, 2); }\
           for (let i in 0..Vec.len(y)) { let scaled = x[i] * 3; y[i] = scaled + y[i]; }\
           return y[0];\
         }",
    );
    let found = loop_remarks(&remarks);
    assert!(
        found.iter().any(|remark| remark.applied
            && remark
                .message
                .contains("overflow checks kept: it has 2 of them")),
        "{found:?}"
    );
}

#[test]
fn accepts_kept_overflow_checks_of_a_running_sum() {
    let (_, remarks) = looped(
        "let main(): i32 {\
           let mut x: Vec<i32> = Vec.new();\
           for (let k in 0..4) { Vec.push(mut x, 1); }\
           let mut total: i32 = 0;\
           for (let i in 0..Vec.len(x)) { total = total + x[i]; }\
           return total;\
         }",
    );
    let found = loop_remarks(&remarks);
    assert!(
        found.iter().any(|remark| remark.applied
            && remark
                .message
                .contains("overflow checks kept: a result that may have wrapped is carried")),
        "{found:?}"
    );
}

const BODIES: &str = "type Vec2 = { x: f32; y: f32; }\n\
     impl Vec2 = { when Copy; }\n\
     table Body { position: Vec2; velocity: Vec2; mass: f32; }\n";

const ROWS_LOOP: &str = "let main(): i32 {\
       let mut bodies: Table<Body> = Table.new();\
       for (let k in 0..4) {\
         let v = Vec2 { x: 1.0; y: 2.0; };\
         Table.push(mut bodies, Body { position: v; velocity: v; mass: 1.0; });\
       }\
       for (let r in Table.rowsMut(mut bodies)) {\
         r.position = Vec2 { x: r.position.x + r.velocity.x; y: r.position.y + r.velocity.y; };\
       }\
       return 0;\
     }";

#[test]
fn accepts_a_threaded_empty_block() {
    let (module, _) = optimized_with(
        BODIES,
        ROWS_LOOP,
        Passes {
            dead_code: true,
            ..Passes::NONE
        },
    );
    let main = function(&module, "main");
    let empty = main
        .blocks
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, block)| {
            block.statements.is_empty() && matches!(block.terminator.kind, TerminatorKind::Goto(_))
        })
        .count();
    assert_eq!(empty, 0, "every jump goes straight on: {main:?}");
}

#[test]
fn accepts_a_rows_loop_as_a_counted_loop() {
    let project_remarks = optimized_with(
        BODIES,
        ROWS_LOOP,
        Passes {
            loops: true,
            dead_code: true,
            ..Passes::NONE
        },
    )
    .1;
    let found = loop_remarks(&project_remarks);
    assert!(
        !found.is_empty()
            && found
                .iter()
                .all(|remark| !remark.message.contains("entered from elsewhere")
                    && !remark.message.contains("isn't stepped by one")),
        "{found:?}"
    );
}

#[test]
fn accepts_a_rows_loop_with_its_columns_moved_before_it() {
    let (module, remarks) = looped_with(BODIES, ROWS_LOOP);
    let found = loop_remarks(&remarks);
    assert!(
        found
            .iter()
            .any(|remark| remark.applied && remark.message.contains("statements moved before it")),
        "{found:?}"
    );
    // The body is the block that stores the row's new position.
    let main = function(&module, "main");
    let body = main
        .blocks
        .iter()
        .find(|block| {
            block.statements.iter().any(|statement| {
                matches!(&statement.kind, StatementKind::Assign(place, _)
                    if matches!(place.projections.last(), Some(Projection::Index(_))))
            })
        })
        .expect("the loop's body");
    let columns = body
        .statements
        .iter()
        .filter(|statement| {
            matches!(
                statement.kind,
                StatementKind::Assign(_, Rvalue::Column { .. })
            )
        })
        .count();
    assert_eq!(columns, 0, "the column addresses are read once: {body:?}");
}

#[test]
fn accepts_a_record_store_in_a_copied_loop() {
    let (_, remarks) = looped_with(
        "type Vec2 = { x: f32; y: f32; }\nimpl Vec2 = { when Copy; }\n",
        "let main(): i32 {\
           let mut v: Vec<Vec2> = Vec.new();\
           for (let k in 0..4) { Vec.push(mut v, Vec2 { x: 1.0; y: 2.0; }); }\
           for (let i in 0..Vec.len(v)) { v[i] = Vec2 { x: v[i].y; y: v[i].x; }; }\
           return 0;\
         }",
    );
    let found = loop_remarks(&remarks);
    assert!(
        found
            .iter()
            .any(|remark| remark.applied && remark.message.contains("bounds checks tested once")),
        "{found:?}"
    );
}
