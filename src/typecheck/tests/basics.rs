use super::*;

#[test]
fn accepts_function_calls_local_inference_and_record_methods() {
    let project = TempProject::new("typecheck");
    project.write(
        "types/main.srd",
        "type Rectangle = { width: f32; }\
         impl Rectangle = { let widthValue(this): f32; }",
    );
    project.write(
        "src/main.sr",
        "impl Rectangle = { let widthValue(this): f32 { return this.width; } }\
         let add(left: i32, right: i32): i32 { return left + right; }\
         let readWidth(shape) { return shape.widthValue(); }\
         let main(move rect: Rectangle): i32 {\
            let result = add(1, 2);\
            let width: f32 = rect.widthValue();\
            let inferredWidth: f32 = readWidth(move rect);\
            return result;\
         }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    assert!(checked.expressions.iter().any(|expression| {
        expression.ty
            == Type::Integer {
                signed: true,
                bits: 32,
            }
    }));
    assert_eq!(
        checked.symbol_types.get(&SymbolKey {
            module: vec!["builtin".to_owned()],
            name: "i32".to_owned(),
            kind: SymbolKind::Type,
        }),
        Some(&Type::Integer {
            signed: true,
            bits: 32,
        })
    );
}

#[test]
fn rejects_type_mismatches_and_immutable_assignment() {
    let project = TempProject::new("typecheck");
    project.write(
        "src/main.sr",
        "let main() { let value: i32 = true; value = 2; }",
    );
    let checked = project.check();
    let mismatch = checked
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "T0002")
        .unwrap();
    assert_eq!(
        mismatch.message,
        "expression context expected `i32`, found `bool`"
    );
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "T0013"));
}

#[test]
fn accepts_arithmetic_on_pointer_sized_integers() {
    let diagnostics = check_source(
        "",
        "let main(count: usize, offset: isize): isize { let next = count + 1usize; return -offset; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_negating_unsigned_values() {
    let diagnostics = check_source("", "let main(count: u32): u32 { return -count; }");
    assert_eq!(codes(&diagnostics), ["T0019"], "{diagnostics:?}");
}

#[test]
fn rejects_a_code_that_does_not_fit_the_repr_type() {
    for types in [
        "@repr(u8) type S = | A = 300;",
        "@repr(u8) type S = | A = 255 | B;",
        "@repr(u8) type S = | A = -1;",
        "@repr(i8) type S = | 128;",
        "type S = | A = 3000000000;",
    ] {
        let diagnostics = check_source(types, "let x = 1;");
        assert!(has_code(&diagnostics, "T0069"), "{types}: {diagnostics:?}");
    }
    let fits = check_source(
        "@repr(i8) type S = | A = -128 | B = 127; @repr(u64) type L = | A = 18446744073709551615;",
        "let x = 1;",
    );
    assert!(fits.is_empty(), "{fits:?}");
}

#[test]
fn rejects_an_integer_repr_or_a_code_where_there_are_no_codes() {
    for types in [
        "@repr(u8) type S = | A { x: i32; } | B;",
        "@repr(u8) type P = { x: i32; }",
        "@repr(u8) type S = | \"GET\" | \"PUT\";",
        "type S = | A = 1 | B { x: i32; }",
        "type S = | A = 1 | true;",
        "@repr(f32) type S = | A = 1;",
    ] {
        let diagnostics = check_source(types, "let x = 1;");
        assert!(has_code(&diagnostics, "T0070"), "{types}: {diagnostics:?}");
    }
}
