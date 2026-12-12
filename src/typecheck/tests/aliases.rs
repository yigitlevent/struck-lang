//! Aliases (01 §05.08): `type X = T;` names `T`, and an `X` is a
//! `T` in every position.

use super::*;

const TYPES: &str = "type Point = { x: i32; }\
                     type Spot = Point;\
                     type Slot<T> = { v: T; }\
                     type Holder<T> = Slot<T>;\
                     type Pair<T> = (T, T);";

#[test]
fn accepts_an_alias_and_its_type_in_either_direction() {
    let source = "let swap(p: Pair<i32>): (i32, i32) {\
                    let (a, b) = p;\
                    return (b, a);\
                  }\
                  let main(): i32 {\
                    let p: Spot = Point { x: 1 };\
                    let q: Point = Spot { x: 2 };\
                    let h = Holder { v: 3 };\
                    let (a, _) = swap((4, 5));\
                    return p.x + q.x + h.v + a;\
                  }";
    let codes = check_codes(TYPES, source);
    assert!(codes.is_empty(), "an alias is its type {codes:?}");
}

#[test]
fn rejects_a_value_that_is_not_the_aliased_type_naming_the_aliased_type() {
    let source = "let main(): i32 {\
                    let p: Spot = 1;\
                    return 0;\
                  }";
    let diagnostics = check_source(TYPES, source);
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("Point"),
        "the message names the type: {:?}",
        diagnostics[0].message
    );
}

#[test]
fn rejects_an_alias_that_reaches_itself_once_and_checks_its_uses_as_errors() {
    let project = TempProject::with_files(
        "alias-cycle-uses",
        "type A = B;\ntype B = Option<A>;\n",
        "let f(a: A): i32 { return 0; }\nlet main(): i32 { return 0; }\n",
    );
    let mut resolved = resolve_project(&load_project(project.path()).unwrap());
    let diagnostics = crate::driver::analyze(&mut resolved).diagnostics;
    assert_eq!(
        codes(&diagnostics),
        ["R0029"],
        "one error, and the use stops at the cycle {diagnostics:?}"
    );
}
