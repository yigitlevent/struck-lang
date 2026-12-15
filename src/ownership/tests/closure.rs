use super::*;

// A closure that captures a borrow holds it while the
// closure is used.
#[test]
fn rejects_mutating_a_captured_value_while_the_closure_is_used() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let main(): i32 {\
         let mut bin = Bin { value: 1 };\
         let read = () => { return bin.value; };\
         bin.value = 2;\
         return read();\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_mutating_a_captured_value_after_the_closure_is_last_used() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let main(): i32 {\
         let mut bin = Bin { value: 1 };\
         let read = () => { return bin.value; };\
         let first = read();\
         bin.value = 2;\
         return first + bin.value;\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_reading_a_value_a_live_closure_borrows_mutably() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let main(): i32 {\
         let mut bin = Bin { value: 1 };\
         let write = () => { bin.value = 5; };\
         let seen = bin.value;\
         write();\
         return seen;\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_copy_captures_do_not_hold_borrows() {
    let diagnostics = check_source(
        "",
        "let main(): i32 {\
         let mut count = 1;\
         let read = () => { return count; };\
         count = 2;\
         return read();\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_using_a_value_after_a_move_closure_took_it() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let main(): i32 {\
         let bin = Bin { value: 1 };\
         let take = move () => { return bin.value; };\
         let after = bin.value;\
         return take();\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_a_closure_can_be_called_more_than_once() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let main(): i32 {\
         let bin = Bin { value: 1 };\
         let read = () => { return bin.value; };\
         return read() + read();\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_moved_closure_keeps_its_borrows() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let main(): i32 {\
         let mut bin = Bin { value: 1 };\
         let read = () => { return bin.value; };\
         let again = read;\
         bin.value = 2;\
         return again();\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_a_closure_capturing_a_reference_holds_its_loans() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let main(): i32 {\
         let mut bin = Bin { value: 1 };\
         let view: View<Bin> = bin;\
         let read = () => { return view.value; };\
         bin.value = 2;\
         return read();\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_a_move_closure_copying_a_copy_value() {
    let diagnostics = check_source(
        "",
        "let main(): i32 {\
         let count = 5;\
         let read = move () => { return count; };\
         return count + read();\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_closure_that_moves_a_capture_without_move() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let main(): i32 {\
         let bin = Bin { value: 1 };\
         let take = () => { let taken = bin; return taken.value; };\
         return take();\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0010"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_calling_a_consuming_move_closure_once() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let main(): i32 {\
         let bin = Bin { value: 1 };\
         let take = move () => { let taken = bin; return taken.value; };\
         return take();\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_calling_a_consuming_move_closure_twice() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let main(): i32 {\
         let bin = Bin { value: 1 };\
         let take = move () => { let taken = bin; return taken.value; };\
         return take() + take();\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_a_lambda_returning_its_borrowed_parameter() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let main(): i32 {\
         let get = (bin: Bin) => { return bin; };\
         let bin = Bin { value: 1 };\
         let view = get(bin);\
         return view.value;\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_returning_a_closure_that_moves_a_local() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let main(): i32 {\
         let make = () => {\
             let bin = Bin { value: 1 };\
             return () => { return bin.value; };\
         };\
         let read = make();\
         return read();\
     }",
    );
    // A returned closure moves the locals it captures (02 §06.01.06 "Modes").
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_returning_a_move_closure() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let main(): i32 {\
         let make = () => {\
             let bin = Bin { value: 1 };\
             return move () => { return bin.value; };\
         };\
         let read = make();\
         return read();\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A closure passed as `&dyn Fn` is borrowed for the call.
#[test]
fn rejects_mutating_a_value_a_borrowed_lambda_argument_captures_in_the_same_call() {
    let diagnostics = checked(
        "let run(f: dyn Fn() -> i32, mut b: Bin): i32 { return f(); }\
         let main(): i32 {\
            let mut b = Bin { value: 1; };\
            return run(() => { return b.value; }, mut b);\
         }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["O0004"], "{diagnostics:?}");
    assert!(
        !diagnostics[0].message.contains("not a supported"),
        "a conflict, not an unsupported borrow: {diagnostics:?}"
    );
}

// A returned call whose result can't hold the lambda keeps it borrowing
// (03 §09.02 "Closures that leave their scope").
#[test]
fn accepts_a_returned_call_that_reads_what_its_lambda_argument_captures() {
    let diagnostics = checked(
        "let run(f: dyn Fn() -> i32, n: i32): i32 { return f() + n; }\
         let main(): i32 {\
            let b = Bin { value: 1; };\
            return run(() => { return b.value; }, b.value);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_mutating_a_value_a_borrowed_closure_argument_captures_in_the_same_call() {
    let diagnostics = checked(
        "let run(f: dyn Fn() -> i32, mut b: Bin): i32 { return f(); }\
         let main(): i32 {\
            let mut b = Bin { value: 1; };\
            let read = () => { return b.value; };\
            return run(read, mut b);\
         }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["O0004"], "{diagnostics:?}");
}

#[test]
fn accepts_sharing_a_value_with_a_borrowed_lambda_argument_in_the_same_call() {
    let diagnostics = checked(
        "let peek(f: dyn Fn() -> i32, b: Bin): i32 { return f(); }\
         let main(): i32 {\
            let mut b = Bin { value: 1; };\
            let total = peek(() => { return b.value; }, b);\
            b.value = 2;\
            return total;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_borrowed_lambda_argument_writing_through_a_reference_the_call_also_takes() {
    let diagnostics = checked(
        "let run(f: dyn Fn(i32) -> unit, mut b: Bin) { f(1); }\
         let poke(mut r: Bin) {\
            run((x: i32) => { r.value = x; }, r);\
         }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["O0004"], "{diagnostics:?}");
}

#[test]
fn rejects_a_borrowed_closure_argument_writing_through_a_reference_the_call_also_takes() {
    let diagnostics = checked(
        "let run(f: dyn Fn(i32) -> unit, mut b: Bin) { f(1); }\
         let poke(mut r: Bin) {\
            let write = (x: i32) => { r.value = x; };\
            run(write, r);\
         }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["O0004"], "{diagnostics:?}");
}

#[test]
fn accepts_using_a_reference_after_the_last_call_of_a_closure_writing_through_it() {
    let diagnostics = checked(
        "let poke(mut r: Bin) {\
            let write = (x: i32) => { r.value = x; };\
            write(1);\
            r.value = 2;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_using_a_reference_while_a_closure_writing_through_it_is_live() {
    let diagnostics = checked(
        "let poke(mut r: Bin) {\
            let write = (x: i32) => { r.value = x; };\
            r.value = 2;\
            write(1);\
         }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["O0004"], "{diagnostics:?}");
}

// A returned box keeps what its closure captured, through a local too, and
// the caller holds those arguments while it uses the box (02 §06.01 rule 5).
#[test]
fn rejects_writing_a_parameter_a_returned_box_captured() {
    for (reader, written, expected) in [
        (
            "let reader(a: Bin, b: Bin): Box<dyn Fn() -> i32> { let f = Box.new(() => { return b.value; }); return f; }",
            "y",
            1,
        ),
        (
            "let reader(a: Bin, b: Bin): Box<dyn Fn() -> i32> { let f = Box.new(() => { return b.value; }); return f; }",
            "x",
            0,
        ),
        (
            "let reader(a: Bin, b: Bin): Box<dyn Fn() -> i32> { return Box.new(() => { return a.value + b.value; }); }",
            "x",
            1,
        ),
    ] {
        let source = format!(
            "@effects(alloc) {reader} let main() {{ let mut x = Bin {{ value: 1; }}; \
             let mut y = Bin {{ value: 2; }}; let r = reader(x, y); {written}.value = 3; r(); }}"
        );
        let diagnostics = checked(&source);
        assert_eq!(
            count_code(&diagnostics, "O0004"),
            expected,
            "{source}: {diagnostics:?}"
        );
    }
}

// What a returned box keeps is found through calls that return a view of
// their arguments, both branches of a conditional, and the boxes a lambda
// captures.
#[test]
fn rejects_a_returned_box_keeping_a_borrow_through_a_call_branch_or_capture() {
    let mk = "let mk(b: Bin): Box<dyn Fn() -> i32> { return Box.new(() => { return b.value; }); }";
    for (body, code) in [
        ("let f(): Box<dyn Fn() -> i32> { let l = Bin { value: 1; }; return mk(l); }", "O0005"),
        (
            "let f(c: bool, a: Bin): Box<dyn Fn() -> i32> { let l = Bin { value: 1; };\
                 let x: Box<dyn Fn() -> i32> = Box.new(() => { return a.value; });\
                 let y: Box<dyn Fn() -> i32> = Box.new(() => { return l.value; }); return if (c) { x } else { y }; }",
            "O0005",
        ),
        (
            "let f(): Box<dyn Fn() -> i32> { let l = Bin { value: 1; };\
                 let x = Box.new(() => { return l.value; }); return Box.new(move () => { return x(); }); }",
            "O0005",
        ),
    ] {
        let diagnostics = checked(&format!("{mk} {body}"));
        assert_eq!(count_code(&diagnostics, code), 1, "{body}: {diagnostics:?}");
    }
    let method = check_source(
        "type Bin = { value: i32; } impl Bin = { let reader(this): Box<dyn Fn() -> i32>; }",
 "impl Bin = { let reader(this): Box<dyn Fn() -> i32> { return Box.new(() => { return this.value; }); } }\
         let f(): Box<dyn Fn() -> i32> { let l = Bin { value: 1; }; return l.reader(); }\
         let main() { let mut l = Bin { value: 1; }; let r = l.reader(); l.value = 2; r(); }",
    );
    assert_eq!(count_code(&method, "O0005"), 1, "{method:?}");
    assert_eq!(count_code(&method, "O0004"), 1, "{method:?}");
    let bound = check_source(
        "type Bin = { value: i32; } impl Bin = { let reader(this): Box<dyn Fn() -> i32>; }",
 "impl Bin = { let reader(this): Box<dyn Fn() -> i32> { let f = Box.new(() => { return this.value; }); return f; } }",
    );
    assert!(bound.is_empty(), "{bound:?}");
    for through in [
        "let f(a: Bin): Box<dyn Fn() -> i32> { return mk(a); }",
        "let f(c: bool, a: Bin, b: Bin): Box<dyn Fn() -> i32> {\
             let x: Box<dyn Fn() -> i32> = Box.new(() => { return a.value; });\
             let y: Box<dyn Fn() -> i32> = Box.new(() => { return b.value; }); return if (c) { x } else { y }; }",
        "let f(a: Bin): Box<dyn Fn() -> i32> {\
             let x = Box.new(() => { return a.value; }); return Box.new(move () => { return x(); }); }",
    ] {
        let diagnostics = checked(&format!("{mk} {through}"));
        assert!(diagnostics.is_empty(), "{through}: {diagnostics:?}");
    }
}

// A generic body calls an `Fn`-bound value as often
// as it likes, so a closure that can be called once can't stand in for it.
#[test]
fn accepts_closures_passed_for_an_fn_bound() {
    let codes: Vec<String> = check_source(
        "type Bin = { value: i32; }",
        "let twice<F: Fn() -> i32>(move f: F): i32 { return f() + f(); }\
         let main(): i32 {\
            let mut b = Bin { value: 1; };\
            let total = twice(() => { return b.value; });\
            b.value = 2;\
            let owned = Bin { value: 3; };\
            return total + twice(move () => { return owned.value; });\
         }",
    )
    .into_iter()
    .map(|diagnostic| diagnostic.code)
    .collect();
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn rejects_a_closure_called_once_for_an_fn_bound() {
    let codes: Vec<String> = check_source(
        "type Bin = { value: i32; }",
        "let twice<F: Fn() -> i32>(move f: F): i32 { return f() + f(); }\
         let main(): i32 {\
            let b = Bin { value: 1; };\
            let take = move () => { let inner = b; return inner.value; };\
            return twice(move take);\
         }",
    )
    .into_iter()
    .map(|diagnostic| diagnostic.code)
    .collect();
    assert_eq!(codes, ["O0013"], "{codes:?}");
}

#[test]
fn rejects_a_closure_copying_256_bytes_of_captures_with_a_warning() {
    // 07 §16.04: at 256 bytes a copy costs more
    // than an allocation (the recorded calibration run).
    let diagnostics = check_source(
        "",
        "let main(): i64 {\
         let big: Array<i64, 32> = Array.filled(1);\
         let read = (i: usize) => { return big[i]; };\
         return read(3);\
     }",
    );
    assert!(
        matches!(&diagnostics[..], [d] if d.code == "W0002"
            && d.severity == crate::diagnostic::Severity::Warning
            && d.message.contains("256 bytes")
            && d.message.contains("`big`")),
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_closures_under_the_capture_copy_threshold_or_borrowing() {
    let diagnostics = check_source(
        "type Big = { a: Array<i64, 32>; }",
        "let main(): i64 {\
         let small: Array<i64, 31> = Array.filled(1);\
         let big = Big { a: Array.filled(2); };\
         let near = (i: usize) => { return small[i]; };\
         let far = (i: usize) => { return big.a[i]; };\
         return near(1) + far(1);\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_move_closure_moving_256_bytes_with_a_warning() {
    let diagnostics = check_source(
        "type Big = { a: Array<i64, 30>; name: String; }",
        "let main(): i64 {\
         let big = Big { a: Array.filled(2); name: String.new(); };\
         let read = move (i: usize) => { return big.a[i]; };\
         return read(1);\
     }",
    );
    assert!(
        matches!(&diagnostics[..], [d] if d.code == "W0002" && d.message.contains("264 bytes")),
        "{diagnostics:?}"
    );
}

// A call through a method named as a value lends its reference arguments
// as a direct call does (03 §09.01, 02 §06.01).
#[test]
fn rejects_a_borrow_conflict_through_a_method_value() {
    let diagnostics = check_source(
        "type Bin = { value: i32; } impl Bin = { let slot(mut this): ViewMut<i32>; }",
        "impl Bin = { let slot(mut this): ViewMut<i32> { return this.value; } }\
         let main(): i32 {\
         let mut bin = Bin { value: 1 };\
         let slot = Bin.slot;\
         let r = slot(mut bin);\
         bin.value = 2;\
         r = 3;\
         return bin.value;\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

// A spawned thread may outlive the function that starts it, so its closure
// holds no borrow (03 §10.01): a named closure decided its captures where
// it was written (03 §09.02 "Closures that leave their scope").
#[test]
fn rejects_a_spawned_closure_that_borrows_a_local() {
    for body in [
        "let v: Vec<i64> = Vec.new(); let job = () => { return Vec.len(v); }; let h = Thread.spawn(move job);",
        "let v: Vec<i64> = Vec.new(); let r: View<Vec<i64>> = v; let h = Thread.spawn(move () => { return Vec.len(r); });",
    ] {
        let diagnostics = check_source(
            "",
            &format!(
                "let main(): usize {{ {body} return JoinHandle.join(move h); }}"
            ),
        );
        assert_eq!(
            count_code(&diagnostics, "O0005"),
            1,
            "{body}: {diagnostics:?}"
        );
        let message = &diagnostics
            .iter()
            .find(|d| d.code == "O0005")
            .unwrap()
            .message;
        assert!(message.contains("thread"), "{body}: {message:?}");
    }
}

#[test]
fn rejects_two_scoped_threads_that_write_one_local() {
    let diagnostics = check_source(
        "",
        "let main(): i64 {\
           let mut n: i64 = 0;\
           Thread.scope((s) => {\
             s.spawn(() => { n = 1; });\
             s.spawn(() => { n = 2; });\
           });\
           return n;\
         }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
    let message = &diagnostics
        .iter()
        .find(|d| d.code == "O0004")
        .expect("O0004")
        .message;
    assert!(
        message.contains("cannot mutably borrow `n`"),
        "the second closure writes `n` {message:?}"
    );
}

#[test]
fn rejects_a_move_of_a_borrowed_local_inside_the_scope() {
    let diagnostics = check_source(
        "",
        "let main(): usize {\
           let a = AtomicUsize.new(0);\
           Thread.scope((s) => {\
             let v: Vec<i64> = Vec.new();\
             s.spawn(() => { let old = a.fetchAdd(Vec.len(v)); });\
             let w = v;\
           });\
           return a.load();\
         }",
    );
    // `v` ends with the scope's function, before the join.
    assert_eq!(count_code(&diagnostics, "O0005"), 1, "{diagnostics:?}");
    assert!(
        diagnostics.iter().any(|d| d.message.contains("`v`")),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_a_write_after_a_scoped_spawn_that_borrows_the_local() {
    let diagnostics = check_source(
        "",
        "let main(): i64 {\
           let mut v: Vec<i64> = Vec.new();\
           let a = AtomicUsize.new(0);\
           Thread.scope((s) => {\
             s.spawn(() => { let old = a.fetchAdd(Vec.len(v)); });\
             Vec.push(mut v, 5);\
           });\
           return 0;\
         }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_a_scoped_thread_that_borrows_what_the_scope_moved_in() {
    let diagnostics = check_source(
        "",
        "let main(): usize {\
           let v: Vec<i64> = Vec.new();\
           let a = AtomicUsize.new(0);\
           Thread.scope(move (s) => {\
             s.spawn(() => { let old = a.fetchAdd(Vec.len(v)); });\
           });\
           return 0;\
         }",
    );
    assert_eq!(count_code(&diagnostics, "O0005"), 1, "{diagnostics:?}");
}

// A `$` can't stand for a view parameter (06 §15.04): the lambda
// borrows its argument for each call.
const PAD: &str = "let padLeft(text: str, width: usize): usize { return width; }\n\
                   let cell(value: i64, width: usize): i64 { return value; }\n";

#[test]
fn rejects_a_view_parameter_behind_a_placeholder() {
    let source =
        format!("{PAD}let main(): usize {{ let pad = padLeft($, 9); return pad(\"a\"); }}");
    let diagnostics = check_source("", &source);
    let found: Vec<_> = diagnostics.iter().filter(|d| d.code == "O0022").collect();
    assert_eq!(found.len(), 1, "{diagnostics:?}");
    let at = source.find("($, 9)").unwrap() as u32 + 1;
    assert_eq!(
        (found[0].primary.start_byte, found[0].primary.end_byte),
        (at, at + 1),
        "at the `$`: {diagnostics:?}"
    );
    assert!(
        found[0].message.contains("(text: str) =>"),
        "suggests the lambda: {diagnostics:?}"
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 0, "{diagnostics:?}");
}

#[test]
fn accepts_a_by_value_parameter_behind_a_placeholder() {
    let source = format!("{PAD}let main(): i64 {{ let c = cell($, 9); return c(4); }}");
    let diagnostics = check_source("", &source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_piped_value_into_a_reference_parameter() {
    let source = format!("{PAD}let main(): usize {{ return \"a\" |> padLeft($, 9); }}");
    let diagnostics = check_source("", &source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A lambda parameter that takes `mut` from the bound it meets lends what
// it views to a call, as a written `mut` parameter does (02 §06.01.06
// "Modes").
#[test]
fn accepts_a_lambda_parameter_made_mut_by_its_bound() {
    let diagnostics = check_source(
        "",
        "let walk<S, F: Fn(mut S) -> usize>(move state: S, move step: F): usize {\
           let mut s = state;\
           return step(mut s);\
         }\
         let main(): usize {\
           let v: Vec<i32> = Vec.from([1, 2, 3]);\
           return walk(v, (held) => { Vec.push(mut held, 4); return Vec.len(held); });\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A lambda parameter that reads, by the bound it meets, is its borrowed
// parameter: a returned view of it is a view of the argument (02 §06.01,
// rule 1).
#[test]
fn accepts_a_lambda_returning_a_view_of_a_parameter_its_bound_reads() {
    let diagnostics = check_source(
        "",
        "let call<C, T, F: Fn(C) -> Option<T>>(source: C, move step: F): Option<T> {\
           return step(source);\
         }\
         let main(): i32 {\
           let mut names: Vec<String> = Vec.new();\
           Vec.push(mut names, String.from(\"ada\"));\
           let first: Option<View<String>> = call(names, (w) => { return Option.Some { value: w[0] }; });\
           return 0;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
