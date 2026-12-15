use super::*;

#[test]
fn accepts_conditional_pipeline_and_loop_expression_constraints() {
    let project = TempProject::new("typecheck");
    project.write(
        "src/main.sr",
        "let add(left: i32, right: i32): i32 { return left + right; }\
         let increment(value: i32): i32 { return value + 1; }\
         let main(flag: bool): i32 {\
            let selected = if (flag) { 1 } else { 2 };\
            let piped = selected |> add(3);\
            let branch = if (flag) { piped } else { increment(0) };\
            let mut counter: i32 = +0;\
            while (counter < 1) { counter = counter + 1; }\
            for (let mut index = 0; index < 1; index = index + 1) {\
                counter = counter + index;\
            }\
            let arithmetic = ((counter * 2) / 1) % 3 - 1;\
            let comparison = 1 == 1 && 2 != 3;\
            if ((flag || !flag) && comparison) { counter = counter + 1; }\
            return -branch + counter + arithmetic;\
         }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
}

#[test]
fn accepts_partial_application_in_first_middle_and_repeated_positions() {
    let project = TempProject::with_source(
        "typecheck",
        "let combine(a: i32, b: bool, c: f32): i32 { return a; }\
         let main(): i32 {\
            let first = combine($, true, 1.0);\
            let middle = combine(1, $, 2.0);\
            let both = combine($, false, $);\
            return first(1) + middle(true) + both(2, 3.0);\
         }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    // The program's own closures, not the prelude's.
    let mut closures: Vec<Vec<Type>> = checked
        .expressions
        .iter()
        .filter(|expression| expression.range.path == "src/main.sr")
        .filter_map(|expression| match &expression.ty {
            Type::Closure {
                lambda, parameters, ..
            } if *lambda == expression.node => Some(parameters.clone()),
            _ => None,
        })
        .collect();
    closures.sort_by_key(Vec::len);
    let i32_type = Type::Integer {
        signed: true,
        bits: 32,
    };
    let f32_type = Type::Float { bits: 32 };
    assert_eq!(closures.len(), 3, "{closures:?}");
    assert!(closures.contains(&vec![i32_type.clone()]), "{closures:?}");
    assert!(closures.contains(&vec![Type::Bool]), "{closures:?}");
    assert!(closures.contains(&vec![i32_type, f32_type]), "{closures:?}");
}

#[test]
fn rejects_calling_a_partial_application_with_wrong_arguments() {
    let diagnostics = check_source(
        "",
        "let combine(a: i32, b: bool, c: f32): i32 { return a; }\
         let main(): i32 {\
            let both = combine($, false, $);\
            return both(2);\
         }",
    );
    let codes: Vec<&str> = diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(codes, ["T0005"], "{diagnostics:?}");
}

// The piped value fills the `$` slot and is not
// also inserted first (03 §09.04).
#[test]
fn accepts_a_pipeline_placeholder_in_a_middle_slot() {
    let diagnostics = check_source(
        "",
        "let combine(a: i32, b: bool, c: f32): i32 { return a; }\
         let main(): i32 {\
            let flag: bool = true;\
            let first: i32 = flag |> combine(1, $, 2.0);\
            return first |> combine($, false, 3.0);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_pipeline_value_that_does_not_fit_the_placeholder_slot() {
    let diagnostics = check_source(
        "",
        "let combine(a: i32, b: bool, c: f32): i32 { return a; }\
         let main(): i32 {\
            let count: i32 = 1;\
            return count |> combine(1, $, 2.0);\
         }",
    );
    let codes: Vec<&str> = diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(codes, ["T0002"], "{diagnostics:?}");
}
