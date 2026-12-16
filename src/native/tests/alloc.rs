use super::*;

// A box owns one heap value. `*b` reads and
// writes it, fields and methods are followed through it, `*b` moves the
// value out and frees the box, and dropping a box drops its value first.
#[test]
fn accepts_boxes_natively() {
    logs(
        "type Counter = { n: i32; } impl Counter = { let get(this): i32; }\
         type Holder = { inner: Box<Guard>; } impl Holder = { let drop(mut this): unit; }",
        "impl Counter = { let get(this) { return this.n; } }\
         impl Holder = { let drop(this) { } }\
         let unbox(move b: Box<Guard>): Guard { return b; }\
         let main(): i32 {\
           let mut count = Box.new(1);\
           count = count + 1;\
           let mut first = Box.new(Guard { id: 10; });\
           first.id = first.id + count;\
           let nested = Box.new(Box.new(Guard { id: 5; }));\
           let mut replaced = Box.new(Guard { id: 20; });\
           replaced = Box.new(Guard { id: 21; });\
           let taken: Guard = first;\
           let c = Box.new(Counter { n: 7; });\
           let held = Holder { inner: Box.new(Guard { id: 30; }) };\
           let out = unbox(Box.new(Guard { id: 40; }));\
           return taken.id + c.get() + nested.id * 100 + replaced.id * 1000 + held.inner.id * 100000 + out.id * 10000000;\
         }",
        "403021519",
        &[
            "Guard { id: 20 }",
            "Guard { id: 40 }",
            "Holder { inner: Box(Guard { id: 30 }) }",
            "Guard { id: 30 }",
            "Guard { id: 12 }",
            "Guard { id: 21 }",
            "Guard { id: 5 }",
        ],
    );
}

// A box makes a recursive type; assigning `*b`
// drops the value it replaces; a list drops each tail before its head,
// fields going last declared first.
#[test]
fn accepts_a_recursive_type_through_a_box_natively() {
    logs(
        "type List = | Nil | Cons { head: Guard; tail: Box<List>; } impl List = { let total(this): i32; }",
        "impl List = {\
           let total(this) {\
             let viewed: View<List> = this; return match (viewed) { Nil => { 0 } Cons { head: head, tail: tail } => { head.id + tail.total() } };\
           }\
         }\
         let main(): i32 {\
           let mut list: List = List.Nil;\
           let mut i = 1;\
           while (i < 4) { list = List.Cons { head: Guard { id: i; }; tail: Box.new(move list); }; i = i + 1; }\
           let mut swap = Box.new(Guard { id: 50; });\
           swap = Guard { id: 51; };\
           return list.total() * 100 + swap.id;\
         }",
        "651",
        &[
            "Guard { id: 50 }",
            "Guard { id: 51 }",
            "Guard { id: 1 }",
            "Guard { id: 2 }",
            "Guard { id: 3 }",
        ],
    );
}

// `**r` reaches the value of a box behind a
// reference, to read, write or borrow again.
#[test]
fn accepts_a_box_behind_a_reference_natively() {
    returns(
        "let get(t: Box<i32>): i32 { let r: View<i32> = t; return r; }\
         let set(mut t: Box<i32>, v: i32): unit { t = v; }\
         let main(): i32 { let mut b = Box.new(5); set(mut b, 7); return get(b) * 10 + b; }",
        "77",
    );
}

// A writable box given to a `mut T` parameter lends its value for writing,
// as a box given to a read of `T` lends it for reading (02 §07.06.02).
#[test]
fn accepts_a_writable_box_given_for_its_value_natively() {
    returns_project(
        "type Node = { value: i32; }",
        "let read(node: Node): i32 { return node.value; }\
         let bump(mut node: Node): unit { node.value = node.value + 1; }\
         let main(): i32 { let mut b = Box.new(Node { value: 1; }); bump(mut b); bump(mut b); return read(b); }",
        "3",
    );
}

// A writable binding of a box, given with `mut` for the boxed value, lends
// the value (02 §07.06.02 rule 1).
#[test]
fn accepts_a_writable_box_binding_given_for_its_value_natively() {
    returns_project(
        "type Node = { value: i32; next: Option<Box<Node>>; }",
        "let bump(mut node: Node): unit {\
           node.value = node.value + 1;\
           match (node.next) { | Some { value: mut inner } => { bump(mut inner); } | None => {} };\
         }\
         let main(): i32 {\
           let mut n = Node { value: 1; next: Option.Some(Box.new(Node { value: 5; next: Option.None })) };\
           bump(mut n);\
           bump(mut n);\
           let mut total = n.value;\
           if (n.next is .Some { value: inner }) { total = total * 10 + inner.value; }\
           return total;\
         }",
        "37",
    );
}

// `Mem.replace` moves a value out of a writable place and leaves another in
// its stead (02 §06.01.03).
#[test]
fn accepts_a_value_replaced_in_a_writable_place_natively() {
    returns_project(
        "type Tree = | Leaf { n: i32 } | Neg { inner: Box<Tree> }",
        "let wrap(mut t: Tree) {\
           let old = Mem.replace(mut t, Tree.Leaf { n: 0 });\
           t = Tree.Neg { inner: Box.new(move old) };\
         }\
         let depth(t: Tree): i32 {\
           match (t) { | Leaf { n } => { return n; } | Neg { inner } => { return 10 + depth(inner); } };\
         }\
         let main(): i32 {\
           let mut t: Tree = Tree.Leaf { n: 5 };\
           wrap(mut t);\
           wrap(mut t);\
           let mut o: Option<String> = Option.Some(String.from(\"ab\"));\
           let taken = Mem.replace(mut o, Option.None);\
           let mut more = 0;\
           if (Option.isNone(o) && Option.isSome(taken)) { more = 100; }\
           return depth(t) + more;\
         }",
        "125",
    );
}

// A map's bare buffer may be null, so it gives no niche and `Option` of a
// map keeps a tag (04 §11.03 "Layout rules").
#[test]
fn accepts_an_optional_map_natively() {
    returns_project(
        "",
        "let main(): i32 {\
           let mut m: Option<UnorderedMap<u32, Vec<String>>> = Option.None;\
           let mut more = 0;\
           if (Option.isNone(m)) { more = 10; }\
           m = Option.Some(UnorderedMap.new());\
           if (m is .Some(x)) { return more + 2 + i32.fromLossy(UnorderedMap.len(x)); }\
           return more;\
         }",
        "12",
    );
}

// A field moved out of a boxed record leaves the
// box's other fields to its drop, which then frees it; on one branch only, a
// flag decides. Before the fix the moved field was dropped twice.
#[test]
fn accepts_a_field_moved_out_of_a_box_natively() {
    logs(
        "type Pair = { a: Guard; b: Guard; }",
        "let consume(move g: Guard) { }\
         let main(): i32 {\
           let p = Box.new(Pair { a: Guard { id: 1; }; b: Guard { id: 2; }; });\
           consume(move p.a);\
           let q = Box.new(Box.new(Pair { a: Guard { id: 3; }; b: Guard { id: 4; }; }));\
           consume(move q.b);\
           let r = Box.new(Pair { a: Guard { id: 5; }; b: Guard { id: 6; }; });\
           if (p.b.id > 1) { consume(move r.a); }\
           let s = Box.new(Pair { a: Guard { id: 7; }; b: Guard { id: 8; }; });\
           if (p.b.id > 9) { consume(move s.b); }\
           return 0;\
         }",
        "0",
        &[
            "Guard { id: 1 }",
            "Guard { id: 4 }",
            "Guard { id: 5 }",
            "Guard { id: 8 }",
            "Guard { id: 7 }",
            "Guard { id: 6 }",
            "Guard { id: 3 }",
            "Guard { id: 2 }",
        ],
    );
}

// A box in an arena is read, written and moved out of; dropping
// it destroys its value and frees nothing, and the arena frees all it
// holds, past its first chunk too, when it is destroyed.
#[test]
fn accepts_boxes_in_an_arena_natively() {
    logs(
        "",
        "let main(): i32 {\
           let arena = Arena.new();\
           let first = Box.newIn(Guard { id: 1; }, arena);\
           let mut second = Box.newIn(Guard { id: 2; }, arena);\
           second.id = second.id + 40;\
           let mut sum: i32 = 0;\
           for (let mut k: i32 = 0; k < 2000; k = k + 1) {\
             let b = Box.newIn(k, arena);\
             sum = sum + b;\
           }\
           let taken: Guard = first;\
           return taken.id + second.id + sum;\
         }",
        "1999043",
        &["Guard { id: 1 }", "Guard { id: 42 }"],
    );
}

// A `Vec` and a `String` in an arena grow there; dropping them
// destroys their elements and frees nothing.
#[test]
fn accepts_vectors_and_strings_in_an_arena_natively() {
    logs(
        "",
        "let main(): usize {\
           let arena = Arena.new();\
           let mut v: Vec<usize, Arena> = Vec.newIn(arena);\
           for (let mut k: usize = 0; k < 3000; k = k + 1) { Vec.push(mut v, k); }\
           let mut s: String<Arena> = String.newIn(arena);\
           String.push(mut s, \"arena\");\
           String.push(mut s, \" text\");\
           let mut guards: Vec<Guard, Arena> = Vec.newIn(arena);\
           Vec.push(mut guards, Guard { id: 1; });\
           Vec.push(mut guards, Guard { id: 2; });\
           return Vec.len(v) * 1000 + String.len(s) + v[2999];\
         }",
        "3003009",
        &["Guard { id: 2 }", "Guard { id: 1 }"],
    );
}

#[test]
fn accepts_equality_of_boxes_and_vectors_natively() {
    returns(
        "let main(): i32 { \
             let a = Box.new(3); let b = Box.new(3); let c = Box.new(4); \
             let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); Vec.push(mut v, 2); \
             let mut w: Vec<i32> = Vec.new(); Vec.push(mut w, 1); Vec.push(mut w, 2); \
             let mut x: Vec<i32> = Vec.new(); Vec.push(mut x, 1); \
             let mut n = 0; \
             if (a == b) { n = n + 1; } \
             if (a != c) { n = n + 10; } \
             if (v == w) { n = n + 100; } \
             if (v != x) { n = n + 1000; } \
             return n; \
         }",
        "1111",
    );
}

#[test]
fn accepts_partial_applications_of_number_methods_natively() {
    returns(
        "let main(): i32 { \
             let n: i32 = 2147483600; \
             let wrap = n.wrappingAdd($); \
             let small: u8 = 250; \
             let sat = small.saturatingAdd($); \
             let m: i32 = 7; \
             let under = m.checkedSub($); \
             let left = match (under(10)) { Some { value } => { value } None => { 0 } }; \
             return wrap(100) / 1000000 + i32.from(sat(10)) + left; \
         }",
        "-1895",
    );
}

// ----- Allocation elimination: what a build may do (02 §06.03) ----------

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

/// `same_within_memory` with an interpreter run that did `expected`,
/// printing `["a", "b"]` and destroying `["1"]`, short of memory (if
/// `short`) after printing `"a"` and destroying `"1"`; and a build that did
/// `got` with `printed` and `destroyed`.
fn within(
    expected: Did,
    short: bool,
    got: Did,
    printed: &[&str],
    destroyed: &[&str],
) -> Result<(), String> {
    let (expected_printed, expected_destroyed) = (strings(&["a", "b"]), strings(&["1"]));
    let (printed, destroyed) = (strings(printed), strings(destroyed));
    same_within_memory(
        &Seen {
            did: &expected,
            printed: &expected_printed,
            destroyed: &expected_destroyed,
        },
        &Seen {
            did: &got,
            printed: &printed,
            destroyed: &destroyed,
        },
        short.then_some((1, 1)),
    )
}

fn out_of_memory(at: &str) -> Did {
    Did::Aborted(format!("out of memory at src/main.sr:{at}"))
}

fn returned(value: &str) -> Did {
    Did::Returned(value.to_owned())
}

#[test]
fn accepts_a_native_run_that_finishes_where_the_interpreter_ran_out_of_memory() {
    let checked = within(
        out_of_memory("1:10"),
        true,
        returned("3"),
        &["a", "c"],
        &["1", "2"],
    );
    assert!(checked.is_ok(), "fewer allocations may finish {checked:?}");
}

#[test]
fn accepts_a_native_run_that_runs_out_of_memory_later() {
    let checked = within(
        out_of_memory("1:10"),
        true,
        out_of_memory("2:4"),
        &["a"],
        &["1"],
    );
    assert!(
        checked.is_ok(),
        "it may run out at a later allocation {checked:?}"
    );
}

#[test]
fn accepts_a_native_run_whose_try_form_succeeded_where_the_interpreter_ran_short() {
    let checked = within(returned("237"), true, returned("230"), &["a"], &["1"]);
    assert!(checked.is_ok(), "a `try` form may succeed {checked:?}");
}

#[test]
fn rejects_a_native_run_that_returns_another_value() {
    let checked = within(returned("3"), false, returned("4"), &["a", "b"], &["1"]);
    assert!(
        checked.is_err(),
        "a returned value never changes {checked:?}"
    );
}

#[test]
fn rejects_a_native_run_that_runs_out_of_memory_where_the_interpreter_returned() {
    let checked = within(
        returned("3"),
        false,
        out_of_memory("1:10"),
        &["a", "b"],
        &["1"],
    );
    assert!(
        checked.is_err(),
        "fewer allocations never run out sooner {checked:?}"
    );
}

#[test]
fn rejects_a_native_run_that_printed_differently_before_running_out() {
    let checked = within(out_of_memory("1:10"), true, returned("3"), &["b"], &["1"]);
    assert!(
        checked.is_err(),
        "what was printed before stays {checked:?}"
    );
}

// ----- Boxes that stay in their function become locals (02 §06.03) -----

/// Runs the project in the interpreter, at each level and with each pass
/// alone; gives the interpreter's result and destruction log.
fn elides(schema: &str, source: &str) -> Option<Ran> {
    let project = TempProject::with_files("native", schema, source);
    let ran = compare_within(&project, None)?;
    super::try_operator::each_pass_alone(&project, None);
    Some(ran)
}

#[test]
fn accepts_a_local_box_whose_destructor_still_runs() {
    let schema = format!("{GUARD_SCHEMA} type Pair = {{ a: Guard; b: Guard; }}");
    let source = format!(
        "{GUARD_SOURCE}\
         let main(): i32 {{\
           let first = Box.new(Guard {{ id: 1; }});\
           let pair = Box.new(Pair {{ a: Guard {{ id: 2; }}; b: Guard {{ id: 3; }}; }});\
           print(\"made\");\
           let moved = pair;\
           let out: Guard = first;\
           let mut n = Box.new(10);\
           n = n + out.id + moved.b.id;\
           print(\"used\");\
           return n;\
         }}"
    );
    if let Some((did, destroyed)) = elides(&schema, &source) {
        assert_eq!(did, Did::Returned("14".to_owned()), "{did:?}");
        assert_eq!(
            destroyed,
            ["Guard { id: 1 }", "Guard { id: 3 }", "Guard { id: 2 }"].map(str::to_owned),
            "destroyed in the interpreter's order"
        );
    }
}

#[test]
fn accepts_a_box_of_dyn_kept_when_it_leaves() {
    let schema = format!(
        "{GUARD_SCHEMA} @dyn trait Shape = {{ let area(this): i32; }}\
         impl Guard = {{ when Shape {{ }} }}"
    );
    let source = format!(
        "{GUARD_SOURCE}\
         impl Guard = {{ when Shape {{ let area(this) {{ return this.id; }} }} }}\
         let total(s: dyn Shape): i32 {{ return s.area(); }}\
         let main(): i32 {{\
           let shape: Box<dyn Shape> = Box.new(Guard {{ id: 5; }});\
           let plain = Box.new(Guard {{ id: 6; }});\
           return total(shape) * 10 + plain.id;\
         }}"
    );
    if let Some((did, _)) = elides(&schema, &source) {
        assert_eq!(did, Did::Returned("56".to_owned()), "{did:?}");
    }
}
