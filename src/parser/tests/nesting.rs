//! The nesting limit (06 §15.17): more than 3 levels of blocks in
//! a function is W0003, more than 5 is P0027.

use crate::diagnostic::{Diagnostic, Severity};
use crate::driver::test_helpers::check_source;

fn nesting(source: &str) -> Vec<Diagnostic> {
    check_source("", source)
        .into_iter()
        .filter(|diagnostic| matches!(diagnostic.code.as_str(), "W0003" | "P0027"))
        .collect()
}

/// `if (c) { … }` nested `levels` deep around `body`.
fn nested_ifs(levels: usize, body: &str) -> String {
    let mut text = body.to_owned();
    for _ in 0..levels {
        text = format!("if (c) {{ {text} }}");
    }
    format!("let main(c: bool): i32 {{ let mut n: i32 = 0; {text} return n; }}")
}

#[test]
fn accepts_three_levels_without_a_warning() {
    let found = nesting(&nested_ifs(3, "n = 1;"));
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn accepts_four_levels_with_a_nesting_warning() {
    let source = nested_ifs(4, "n = 1;");
    let found = nesting(&source);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].code, "W0003", "{found:?}");
    assert_eq!(found[0].severity, Severity::Warning, "{found:?}");
    // At the deepest block, the innermost `{ n = 1; }`.
    let start = source.find("{ n = 1; }").unwrap() as u32;
    assert_eq!(
        (found[0].primary.start_byte, found[0].primary.end_byte),
        (start, start + "{ n = 1; }".len() as u32),
        "{found:?}"
    );
}

#[test]
fn rejects_six_levels() {
    let found = nesting(&nested_ifs(6, "n = 1;"));
    assert_eq!(found.len(), 1, "one diagnostic per function: {found:?}");
    assert_eq!(found[0].code, "P0027", "{found:?}");
    assert_eq!(found[0].severity, Severity::Error, "{found:?}");
}

#[test]
fn accepts_five_levels_with_a_warning_only() {
    let found = nesting(&nested_ifs(5, "n = 1;"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].code, "W0003", "{found:?}");
}

#[test]
fn accepts_a_match_arm_block_as_one_level() {
    // `if` › `if` › arm block › `if`: four levels.
    let found = nesting(
        "let main(c: bool, o: Option<i32>): i32 { let mut n: i32 = 0;\
           if (c) { if (c) { match (o) { Some { value: x } => { if (c) { n = x; } } None => { n = 1; } }; } }\
           return n;\
         }",
    );
    let codes: Vec<&str> = found.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["W0003"], "{found:?}");
}

#[test]
fn accepts_a_lambda_body_as_one_level() {
    // `if` › `if` › lambda body › `if`: four levels.
    let found = nesting(
        "let main(c: bool): i32 {\
           if (c) { if (c) { let f = (x: i32) => { if (c) { return 1; } return x; }; } }\
           return 0;\
         }",
    );
    let codes: Vec<&str> = found.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["W0003"], "{found:?}");
}

#[test]
fn accepts_an_else_block_as_one_level() {
    // `if` › `else` › `if` › `if`: four levels.
    let found = nesting(
        "let main(c: bool): i32 { let mut n: i32 = 0;\
           if (c) { n = 1; } else { n = 3; if (c) { if (c) { if (c) { n = 2; } } } }\
           return n;\
         }",
    );
    let codes: Vec<&str> = found.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["W0003"], "{found:?}");
}

#[test]
fn accepts_each_loop_body_as_one_level() {
    let found = nesting(
        "let main(c: bool): i32 { let mut n: i32 = 0;\
           for (let i in 0..3) { while (c) { if (c) { if (c) { n = 1; } } } }\
           return n;\
         }",
    );
    let codes: Vec<&str> = found.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["W0003"], "{found:?}");
}

// The tree is whole, so the file's other diagnostics stay.
#[test]
fn rejects_six_levels_alongside_the_files_other_errors() {
    let source = nested_ifs(6, "n = true;");
    let codes: Vec<String> = check_source("", &source)
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect();
    assert!(codes.contains(&"P0027".to_owned()), "{codes:?}");
    assert!(codes.iter().any(|code| code.starts_with('T')), "{codes:?}");
}

// A block that holds only a value, as a `match` arm's usually does, adds
// no level.
#[test]
fn accepts_a_value_only_block_as_no_level() {
    let found = nesting(
        "let main(o: Option<i64>): i64 { let mut total: i64 = 0;\
           for (let s in 0..2) { for (let k in 0..2) { for (let j in 0..2) {\
             total = total + match (o) { Some { value: v } => { v * v } None => { 1 } };\
           } } }\
           return total;\
         }",
    );
    assert!(found.is_empty(), "{found:?}");
}

/// A chain of `else if`s adds no level per test (06 §15.17 rule 2).
#[test]
fn accepts_a_long_else_if_chain_in_a_loop() {
    let mut chain = "if (n == 0) { n = 1; }".to_owned();
    for k in 1..9 {
        chain.push_str(&format!(" else if (n == {k}) {{ n = {}; }}", k + 1));
    }
    let source = format!(
        "let main(c: bool): i32 {{ let mut n: i32 = 0; while (c) {{ {chain} }} return n; }}"
    );
    let found = nesting(&source);
    assert!(found.is_empty(), "{found:?}");
}
