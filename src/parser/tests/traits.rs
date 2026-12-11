use super::*;

#[test]
fn rejects_parsing_bodyless_impl_in_srd() {
    // Empty bodyless impl
    let source = SourceFile::new("test.srd", "impl Bin = { }").unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        output.diagnostics
    );
    // Bodyless method uses `let name(): Result;` syntax (no body)
    let source = SourceFile::new("test.srd", "impl Bin = { let new(): Bin; }").unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        output.diagnostics
    );
    let DeclarationKind::Impl(impl_decl) = &output.module.declarations[0].kind else {
        panic!("expected impl declaration");
    };
    assert_eq!(impl_decl.target.path, vec!["Bin".to_owned()]);
    assert_eq!(impl_decl.methods.len(), 1);
    assert!(
        impl_decl.methods[0].body.is_none(),
        "bodyless method should have no body"
    );
    // Mixed: bodyless + full impl methods
    let source = SourceFile::new(
        "test.srd",
        "impl Vec = {\n    let size(): usize;\n    let extend(mut this);\n    let push(mut this, value: i32) { let x = value; }\n}",
    ).unwrap();
    let output = parse(&source);
    // A method body in `.srd` is reported but still parsed.
    let codes: Vec<_> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["P0008"], "{:?}", output.diagnostics);
    let DeclarationKind::Impl(impl_decl) = &output.module.declarations[0].kind else {
        panic!("expected impl declaration");
    };
    assert_eq!(impl_decl.methods.len(), 3);
    assert!(impl_decl.methods[0].body.is_none()); // size()
    assert!(impl_decl.methods[1].body.is_none()); // extend()
    assert!(impl_decl.methods[2].body.is_some()); // push() with body
}
#[test]
fn rejects_bodyless_impl_in_sr() {
    let source = SourceFile::new("test.sr", "impl Bin = { let new(): Bin; }").unwrap();
    let output = parse(&source);
    let codes: Vec<_> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["P0009"], "{:?}", output.diagnostics);
}

// A trait method may have a default body, the one body a
// `.srd` file holds.
#[test]
fn accepts_a_trait_method_with_a_body() {
    let output = parse_schema(
        "trait Shape2d = { let area(this): f32; let describe(this): f32 { return this.area(); } }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Trait(trait_decl) = &output.module.declarations[0].kind else {
        panic!("expected a trait");
    };
    assert!(trait_decl.methods[0].body.is_none(), "{trait_decl:?}");
    assert!(trait_decl.methods[1].body.is_some(), "{trait_decl:?}");
}

// An impl method's body still belongs in the mirrored `.sr` file.
#[test]
fn rejects_an_impl_method_body_in_srd() {
    let output =
        parse_schema("type Bin = { v: i32; } impl Bin = { let get(this): i32 { return this.v; } }");
    let codes: Vec<_> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["P0008"], "{:?}", output.diagnostics);
    assert!(
        output.diagnostics[0].message.contains(".sr"),
        "{:?}",
        output.diagnostics
    );
}

// A `dyn Trait` states its drop effects.
#[test]
fn accepts_drop_effects_on_a_dyn_trait() {
    let output = parse_code("let take(s: Box<dyn Show @effects(io)>, r: dyn Show): unit { }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function: {:?}", output.module.declarations);
    };
    let boxed = function.parameters[0].ty.as_ref().expect("annotated");
    let dynamic = &boxed.arguments[0];
    assert!(
        dynamic.dynamic && dynamic.effects.names() == ["io"],
        "{dynamic:?}"
    );
    assert_eq!(dynamic.written(), "dyn Show @effects(io)");
    let borrowed = function.parameters[1].ty.as_ref().expect("annotated");
    assert!(borrowed.effects.is_empty(), "{borrowed:?}");
    let other = parse_code("let take(s: Box<dyn Show @inline>): unit { }");
    let codes: Vec<&str> = other.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["P0001"], "{:?}", other.diagnostics);
}

// `a..b` is a range, written bare only as an index (a sub-slice) or as
// what a `for` loop iterates (06 §15.10), and otherwise in parentheses
// (02 §07.06.04 "Sequences").
#[test]
fn accepts_ranges_in_indexes_and_for_loops() {
    let output = parse_code(
        "let run() {\
            for (let i in 0..n + 1) { use(v[i]); }\
            let s = v[1..Vec.len(v)];\
         }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function");
    };
    let body = function.body.as_ref().unwrap();
    let Statement::ForEach { iterable, .. } = &body.statements[0] else {
        panic!("expected a for loop");
    };
    assert!(
        matches!(&iterable.kind, ExpressionKind::Range { end, .. }
            if matches!(end.kind, ExpressionKind::Binary { .. })),
        "{iterable:?}"
    );
    for source in [
        "let run() { let r = 0..5; }",
        "let run() { f(0..5); }",
        "let run() { let t = (0..5, 1); }",
    ] {
        let output = parse_code(source);
        let codes: Vec<&str> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert!(codes.contains(&"P0001"), "{source}: {codes:?}");
    }
    let output = parse_code("let run() { let r = (0..5); f((1..n + 1)); }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
}

// A range's ends are additive expressions on both sides (06).
#[test]
fn rejects_a_comparison_as_a_range_start() {
    let output = parse_code("let f(v: Vec<bool>, a: usize) { let s = &v[a < 1..2]; }");
    assert!(
        output.diagnostics.iter().any(|d| d.code == "P0001"),
        "{:?}",
        output.diagnostics
    );
}
