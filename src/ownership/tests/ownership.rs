use super::*;

#[test]
fn rejects_use_after_move_but_allows_copying_scalar_values() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let consume(move value: Bin) { }\
     let main(move value: Bin, scalar: i32): i32 {\
         consume(move value);\
         consume(move value);\
         let scalarCopy = scalar;\
         return scalar + scalarCopy;\
     }",
    );
    assert_eq!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "O0001")
            .count(),
        1,
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_reinitializing_a_moved_mutable_value() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let consume(move value: Bin) { }\
     let main(move value: Bin) {\
         let mut owned: Bin = value;\
         consume(move owned);\
         owned = Bin { value: 2; };\
         consume(move owned);\
     }",
    );
    assert!(
        !diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0001"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_tracking_partial_moves_of_record_fields() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }\
    type Pair = { left: Bin; right: Bin; }",
        "let consumeBox(move value: Bin) { }\
     let consumePair(move value: Pair) { }\
     let main(move value: Pair) {\
         consumeBox(move value.left);\
         consumeBox(move value.right);\
         consumePair(move value);\
     }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0001"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_conservatively_merges_moves_across_conditional_branches() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let consume(move value: Bin) { }\
     let main(flag: bool, move value: Bin) {\
         if (flag) { consume(move value); }\
         consume(move value);\
     }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0001"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_record_construction_consumes_field_values() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }\
     type Pair = { left: Bin; right: Bin; }",
        "let useRef(value: Bin) { }\
     let main(move left: Bin, move right: Bin) {\
         let pair = Pair { left: left; right: right };\
         useRef(left);\
     }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0001"),
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_moving_a_consuming_receiver_into_helpers() {
    let allowed = check_source(
        "type Bin = { value: i32; }\
     impl Bin = { let eat(move this: Self): unit; }",
        "let take(move value: Bin) { }\
     impl Bin = { let eat(move this: Self) { take(move this); } }\
     let main() { let b: Bin = Bin { value: 1 }; b.eat(); }",
    );
    assert!(allowed.is_empty(), "{:?}", allowed);
}

#[test]
fn rejects_consuming_method_calls_move_the_receiver_at_the_call_site() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }\
     impl Bin = { let eat(move this: Self): unit; let look(move this: Self): unit; }",
        "let peek(move value: Bin) { }\
     impl Bin = {\
         let eat(move this: Self) { }\
         let look(move this: Self) { peek(move this); }\
     }\
     let main() {\
         let mut b: Bin = Bin { value: 1 };\
         b.eat();\
         b.look();\
         b.eat();\
     }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0001"),
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_transferring_destruction_obligation_when_value_moves() {
    let project = temp_project(
        "type Bin = { value: i32; }\
     impl Bin = { let drop(mut this): unit; }",
        "impl Bin = { let drop(mut this) { } }\
     let consume(move value: Bin) { }\
     let main(move value: Bin) {\
         let b: Bin = value;\
         consume(move b);\
     }",
    );
    let output = project.output();
    assert!(
        !output.safety_facts.iter().any(|fact| fact.operation
            == crate::safety::SafetyOperation::Destroy
            && fact.place.as_ref().is_some_and(|place| matches!(
                &place.root,
                crate::safety::PlaceRoot::Local { name, .. } if name == "b"
            ))),
        "moved value `b` must not be destroyed again: {:?}",
        output
            .safety_facts
            .iter()
            .filter(|fact| fact.operation == crate::safety::SafetyOperation::Destroy)
            .collect::<Vec<_>>()
    );
}

#[test]
fn accepts_skipping_moved_fields_when_destroying_partially_moved_records() {
    let project = temp_project(
        "type Bin = { value: i32; }\
     type Pair = { left: Bin; right: Bin; }\
     impl Bin = { let drop(mut this): unit; }",
        "impl Bin = { let drop(mut this) { } }\
     let useBox(move value: Bin) { }\
     let main() {\
         let pair: Pair = Pair { left: Bin { value: 1 }; right: Bin { value: 2 }; };\
         useBox(move pair.left);\
     }",
    );
    let output = project.output();
    let is_field = |fact: &crate::safety::SafetyFact, name: &str| {
        fact.operation == crate::safety::SafetyOperation::Destroy
            && fact.place.as_ref().is_some_and(|place| {
                matches!(&place.root,
                crate::safety::PlaceRoot::Local { name: root, .. }
                if root == "pair")
                    && matches!(
                        &place.projections[..],
                        [crate::safety::PlaceProjection::Field {
                            name: field
                        }] if field == name
                    )
            })
    };
    assert!(
        output.safety_facts.iter().any(|fact| {
            fact.operation == crate::safety::SafetyOperation::Destroy
                && fact.place.as_ref().is_some_and(|place| {
                    matches!(&place.root,
                    crate::safety::PlaceRoot::Local { name, .. } if name == "pair")
                        && place.projections.is_empty()
                })
                && fact.state == crate::safety::OwnershipState::PartiallyMoved
        }),
        "root of `pair` must be recorded as partially moved: {:?}",
        output
            .safety_facts
            .iter()
            .filter(|fact| fact.operation == crate::safety::SafetyOperation::Destroy)
            .collect::<Vec<_>>()
    );
    assert!(
        output
            .safety_facts
            .iter()
            .any(|fact| is_field(fact, "right")),
        "unmoved field `pair.right` must still be destroyed: {:?}",
        output
            .safety_facts
            .iter()
            .filter(|fact| fact.operation == crate::safety::SafetyOperation::Destroy)
            .collect::<Vec<_>>()
    );
    assert!(
        !output
            .safety_facts
            .iter()
            .any(|fact| is_field(fact, "left")),
        "moved field `pair.left` must not be destroyed twice: {:?}",
        output
            .safety_facts
            .iter()
            .filter(|fact| fact.operation == crate::safety::SafetyOperation::Destroy)
            .collect::<Vec<_>>()
    );
}

#[test]
fn accepts_bare_this_defaulting_to_shared_receiver() {
    let project = check_source(
        "type Bin = { value: i32; }\
     impl Bin = { let read(this) : i32; }",
        "impl Bin = { let read(this): i32 { return this.value; } }\
     let main(move b: Bin): i32 { return b.read(); }",
    );
    assert!(project.is_empty(), "{:?}", project);
}

// A move in a loop body is a use-after-move on the next
// iteration.
#[test]
fn rejects_moves_repeated_by_while_loops() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let consume(move value: Bin) { }\
     let main(move value: Bin, count: i32) {\
         let mut index = 0;\
         while (index < count) { consume(move value); index = index + 1; }\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
    let diagnostic = diagnostics.iter().find(|d| d.code == "O0001").unwrap();
    assert_eq!(diagnostic.related.len(), 1, "{diagnostic:?}");
}

#[test]
fn rejects_moves_repeated_by_c_style_for_loops() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let consume(move value: Bin) { }\
     let main(move value: Bin) {\
         for (let mut index = 0; index < 3; index = index + 1) { consume(move value); }\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_loops_that_reinitialize_a_moved_value() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
 "let consume(move value: Bin) { }\
     let main(move value: Bin, count: i32) {\
         let mut owned: Bin = value;\
         let mut index = 0;\
         while (index < count) { consume(move owned); owned = Bin { value: index; }; index = index + 1; }\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_loop_moves_once_for_nested_loops() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let consume(move value: Bin) { }\
     let main(move value: Bin, count: i32) {\
         let mut outer = 0;\
         while (outer < count) {\
             let mut inner = 0;\
             while (inner < count) { consume(move value); inner = inner + 1; }\
             outer = outer + 1;\
         }\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

// A type parameter is `Copy` only through its bound.
#[test]
fn rejects_using_a_moved_value_of_a_type_parameter() {
    let diagnostics = check_source(
        "",
        "let keep<T>(move value: T): T { return value; }\
         let twice<T>(move value: T): T { let first = keep(move value); return keep(move value); }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["O0001"], "{diagnostics:?}");
}

#[test]
fn accepts_comparing_user_values_without_moving_them() {
    let codes = operator_codes(
        "let main(move v: Version, move w: Version, move rows: Rows): f32 {\
            let same = v == w;\
            let older = v < w;\
            let again = v != w && w >= v;\
            let first: View<Vec2> = rows[0];\
            let x = rows[0].x;\
            return first.x + x;\
         }",
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn rejects_moving_a_value_out_of_an_index() {
    assert_eq!(
        operator_codes("let main(move rows: Rows): Vec2 { let taken = rows[0]; return taken; }"),
        ["O0010"]
    );
}

// 03 §09.04: the stage input is evaluated before the call's other arguments,
// so `b |> f(b.value, $)` moves `b` before reading `b.value`.
#[test]
fn rejects_reading_a_stage_input_after_the_stage_moved_it() {
    let diagnostics = checked(
        "let f(n: i32, move b: Bin): i32 { return n; }\
         let main() { let b = Bin { value: 1; }; let n = b |> f(b.value, move $); }",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

// An index in an assignment target is evaluated: a move in it counts (02 §07.03).
#[test]
fn rejects_using_a_value_moved_in_an_assignment_index() {
    let diagnostics = check_source(
        "",
        "let take(move v: Vec<usize>): usize { return 0; } \
         let main(): usize { let mut v: Vec<usize> = Vec.new(); \
         Vec.push(mut v, 1); let w: Vec<usize> = Vec.new(); \
         v[take(move w)] = 2; return take(move w); }",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

// Every index in a place is evaluated, not only the outermost one.
#[test]
fn rejects_using_a_value_moved_in_a_nested_index() {
    let types = "type P = { x: i32; }";
    for text in [
        "let n = v[take(move w)].x;",
        "let r: View<i32> = v[take(move w)].x;",
        "v[take(move w)].x = 2;",
        "v[take(move w)].x += 2;",
    ] {
        let diagnostics = TempProject::with_files(
            "nested-index-move",
            types,
            &format!(
                "let take(move v: Vec<usize>): usize {{ return 0; }} \
                 let main(): usize {{ let mut v: Vec<P> = Vec.new(); \
                 Vec.push(mut v, P {{ x: 1; }}); let w: Vec<usize> = Vec.new(); \
                 {text} return take(move w); }}"
            ),
        )
        .diagnostics();
        assert_eq!(
            count_code(&diagnostics, "O0001"),
            1,
            "{text} {diagnostics:?}"
        );
    }
}

// A tuple moves what it is built from.
#[test]
fn rejects_using_a_value_moved_into_a_tuple() {
    let diagnostics = check_source(
        "type P = { x: i32; }",
        "let main(): i32 { let p = P { x: 1; }; let t = (p, 2); let q = p; return 0; }",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

// 04 §11.01 "What an error switches off": an error switches the later
// passes off for the function it is in, not for the file.

#[test]
fn rejects_a_move_error_in_a_function_beside_one_with_a_type_error() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let consume(move value: Bin) { }\
         let wrong(): i32 { return true; }\
         let main(move value: Bin): i32 { consume(move value); consume(move value); return 0; }",
    );
    assert_eq!(count_code(&diagnostics, "T0002"), 1, "{diagnostics:?}");
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_no_move_error_in_the_function_that_has_the_type_error() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let consume(move value: Bin) { }\
         let main(move value: Bin): i32 { consume(move value); consume(move value); return true; }",
    );
    assert_eq!(count_code(&diagnostics, "T0002"), 1, "{diagnostics:?}");
    assert_eq!(count_code(&diagnostics, "O0001"), 0, "{diagnostics:?}");
}

#[test]
fn accepts_no_move_error_in_a_caller_of_a_function_with_a_broken_signature() {
    let project = temp_project(
        "type Bin = { value: i32; }",
        "let consume(value: Missing): Bin { return Bin { value: 1 }; }\
         let main(move value: Bin): i32 { let made = consume(value); consume(value); return 0; }\
         let other(move value: Bin): i32 { let kept = value; let again = value; return 0; }",
    );
    // The resolver reports `Missing`, so this is the whole pipeline.
    let mut resolved = resolve_project(&load_project(project.path()).unwrap());
    let diagnostics = analyze(&mut resolved).diagnostics;
    assert_eq!(count_code(&diagnostics, "R0007"), 1, "{diagnostics:?}");
    // `main` calls what the checker couldn't type; `other` doesn't.
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_no_later_pass_in_a_file_with_an_error_outside_every_function() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let LIMIT: i32 = true;\
         let consume(move value: Bin) { }\
         let main(move value: Bin): i32 { consume(move value); consume(move value); return 0; }",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 0, "{diagnostics:?}");
}

// `Option<T>` and `Result<T, E>` are `Copy` when their payloads are
// (02 §06.01).
#[test]
fn accepts_an_option_of_a_copy_payload_used_twice() {
    let diagnostics = check_source(
        "",
        "let main(): i64 {\
           let o: Option<i64> = Option.Some { value: 4 };\
           let p = o;\
           let q = o;\
           return match (p) { Some { value: v } => { v } None => { 0 } };\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_result_of_copy_payloads_used_twice() {
    let diagnostics = check_source(
        "",
        "let main(): i64 {\
           let r: Result<i64, bool> = Result.Ok { value: 4 };\
           let p = r;\
           let q = r;\
           return match (q) { Ok { value: v } => { v } Err { error: e } => { 0 } };\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_use_after_move_of_an_option_of_string() {
    let diagnostics = check_source(
        "",
        "let main(): usize {\
           let o: Option<String> = Option.Some { value: String.from(\"a\") };\
           let p = o;\
           let q = o;\
           return 0;\
         }",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_array_filled_with_option_none() {
    let diagnostics = check_source(
        "",
        "let main(): usize {\
           let slots: Array<Option<i64>, 26> = Array.filled(Option.None);\
           return 26;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// 02 §06.01.04 "A `let` from a place": a `let` with no type from a
// parameter of a `Copy` type copies the value, whatever the mode.
#[test]
fn accepts_a_let_that_copies_a_mut_parameter() {
    let failing = [
        (
            "swap",
            "",
            "let swap(mut a: i32, mut b: i32): unit { let kept = a; a = b; b = kept; }",
        ),
        (
            "returned copy",
            "",
            "let f(mut a: i32, b: i32): i32 { let t = a; a = b; return t; }",
        ),
        (
            "read parameter",
            "",
            "let f(a: i32): i32 { let t = a; return t + a; }",
        ),
        (
            "field of a mut parameter",
            "type P = { x: i32; }",
            "let f(mut p: P): i32 { let x = p.x; p.x = 1; return x; }",
        ),
        (
            "mut this",
            "type C = { n: i32; }\nimpl C = { let bump(mut this): i32; }",
            "impl C = { let bump(mut this): i32 { let old = this.n; this.n = old + 1; return old; } }",
        ),
        (
            "Copy record",
            "type V = { x: i32; }\nimpl V = { when Copy; }",
            "let f(mut v: V): V { let old = v; v.x = 2; return old; }",
        ),
        (
            "mut for variable",
            "",
            "let f(mut xs: Vec<i32>): i32 { let mut s = 0; for (let mut x in xs) { let k = x; x = 0; s = s + k; } return s; }",
        ),
    ]
    .into_iter()
    .map(|(name, types, source)| (name, check_source(types, source).iter().map(|d| d.code.clone()).collect::<Vec<_>>()))
    .filter(|(_, codes)| !codes.is_empty())
    .collect::<Vec<_>>();
    assert!(failing.is_empty(), "{failing:?}");
}

// 06 §15.03 "Records, moves and borrows" rule 1: a spread takes the fields
// not written, and copies those that are `Copy`, so it moves nothing out of
// a view when every one of them is.
#[test]
fn accepts_a_spread_of_copy_fields_from_a_view() {
    let codes = crate::driver::test_helpers::check_codes(
        "type Q = { health: f32; armor: f32; }\ntype S = { name: String; health: f32; }",
        "let b(player: Q): Q { return { health: 1.0; ...player }; }\n\
         let c(player: S, move name: String): S { return { name: name; ...player }; }\n\
         let main() {}",
    );
    assert!(
        codes.is_empty(),
        "a spread of `Copy` fields moves nothing {codes:?}"
    );
}

#[test]
fn rejects_a_spread_of_an_owned_field_from_a_view() {
    let codes = crate::driver::test_helpers::check_codes(
        "type S = { name: String; health: f32; }",
        "let c(player: S): S { return { health: 1.0; ...player }; }\nlet main() {}",
    );
    assert_eq!(codes, ["O0010"], "the spread takes `name`");
}

#[test]
fn rejects_lending_a_partly_moved_value_with_one_diagnostic() {
    // `mut book` lends `book` after `book.title` moved: one use of a moved
    // value, reported once (02 §06.01.03 rule 9).
    let diagnostics = check_source(
        "type Book = { title: String; pages: i32; }",
        "let addPages(mut book: Book, more: i32) { book.pages += more; }
         let main() {
           let mut book = Book { title: String.from(\"Dune\"); pages: 412 };
           let t = book.title;
           addPages(mut book, 20);
           print(t);
         }",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
    assert_eq!(count_code(&diagnostics, "O0004"), 0, "{diagnostics:?}");
}

// 02 §06.01.04 "A `let` from a place" rule 2: reading the root through a
// borrow while the binding lives leaves the `let` a view.
#[test]
fn accepts_reading_the_root_while_a_let_views_its_field() {
    let failing = [
        (
            "read argument, binding read in a string part",
            "let pagesOf(book: Book): i32 { return book.pages; }\n\
             let main() { let book = Book { title: String.from(\"Dune\"); pages: 412 }; let p = book.title; let n = pagesOf(book); print(\"{n} {p}\"); }",
        ),
        (
            "a second view of the field",
            "let main() { let book = Book { title: String.from(\"Dune\"); pages: 412 }; let p = book.title; let q = book.title; print(\"{q} {p}\"); }",
        ),
    ]
    .into_iter()
    .map(|(name, source)| {
        let codes = crate::driver::test_helpers::check_codes(
            "type Book = { title: String; pages: i32; }",
            source,
        );
        (name, codes)
    })
    .filter(|(_, codes)| !codes.is_empty())
    .collect::<Vec<_>>();
    assert!(failing.is_empty(), "{failing:?}");
}

// 02 §06.01.04 "A `let` from a place" rule 1: a second `let` that takes
// the field still moves it, and the first `let`'s view conflicts with it.
#[test]
fn rejects_a_second_let_that_moves_the_field_a_first_one_views() {
    let codes = crate::driver::test_helpers::check_codes(
        "type Book = { title: String; pages: i32; }",
        "let keep(move title: String) { }\n\
         let main() { let book = Book { title: String.from(\"Dune\"); pages: 412 }; let p = book.title; let q = book.title; keep(move q); print(p); }",
    );
    assert!(
        !codes.is_empty(),
        "the second `let` takes the field {codes:?}"
    );
}

/// The messages of the related locations of the diagnostics with `code`.
fn related_messages(diagnostics: &[Diagnostic], code: &str) -> Vec<String> {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == code)
        .flat_map(|diagnostic| diagnostic.related.iter().map(|note| note.message.clone()))
        .collect()
}

// 02 §06.01.04 "A `let` from a place" rule 6: an error that follows from a
// `let`'s choice names it, with the binding as a related location.
#[test]
fn rejects_a_write_while_a_let_views_the_place_naming_the_view() {
    let diagnostics = check_source(
        "type Entry = { name: String; label: String; }",
        "let rename(mut entry: Entry): usize {
           let name = entry.name;
           entry.name = String.from(\"x\");
           return String.len(name);
         }",
    );
    let notes = related_messages(&diagnostics, "O0004");
    assert!(
        notes
            .iter()
            .any(|note| note == "`name` is a view of `entry.name` here, because no use takes it"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_a_use_after_a_let_moved_the_field_naming_why() {
    let types =
        "type Book = { title: String; pages: i32; }\ntype Shelf = { book: Book; label: String; }";
    let root_used = check_source(
        types,
        "let addPages(mut book: Book, more: i32) { book.pages += more; }
         let main() {
           let mut book = Book { title: String.from(\"Dune\"); pages: 412 };
           let t = book.title;
           addPages(mut book, 20);
           print(t);
         }",
    );
    let notes = related_messages(&root_used, "O0001");
    assert!(
        notes
            .iter()
            .any(|note| note == "`t` takes `book.title` here, because `book` is used while `t` is"),
        "{root_used:?}"
    );
    let declared = check_source(
        types,
        "let main() {
           let shelf = Shelf { book: Book { title: String.from(\"Dune\"); pages: 412 }; label: String.from(\"A\") };
           let inside = shelf.book;
           print(\"{inside.title} {shelf.book.pages}\");
         }",
    );
    let notes = related_messages(&declared, "O0001");
    assert!(
        notes.iter().any(|note| note
            == "`inside` takes `shelf.book` here, because its type holds `Book`, which the package declares"),
        "{declared:?}"
    );
}

// 02 §06.01.06: a view of a `Copy` value given to a method that takes
// `this` by value gives a copy, as an operator does, and moves nothing.
#[test]
fn accepts_a_by_value_method_on_a_view_of_a_copy_value() {
    let codes = crate::driver::test_helpers::check_codes(
        "",
        "let step(mut state: u64): u64 {\n\
           state = state.wrappingAdd(3);\n\
           let z = state;\n\
           return z;\n\
         }\n\
         let main() { let mut s: u64 = 1; let _ = step(mut s); }",
    );
    assert!(codes.is_empty(), "the receiver is copied {codes:?}");
}
