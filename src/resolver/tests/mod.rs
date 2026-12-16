use super::*;
use crate::project::load_project;
use crate::test_support::TempProject;
use std::fs;

#[test]
fn accepts_import_aliases_and_local_scopes_deterministically() {
    let project = TempProject::new("resolver");
    project.write(
        "src/utils/math.sr",
        "export let add(left: i32, right: i32): i32 { return left + right; }",
    );
    project.write(
        "src/main.sr",
        "import utils:math(add as sum);\
         let main(): i32 { let value = sum(1, 2); return value; }",
    );
    let loaded = load_project(&project.0).unwrap();
    let resolved = resolve_project(&loaded);
    assert!(
        resolved.diagnostics.is_empty(),
        "{:?}",
        resolved.diagnostics
    );
    assert!(resolved
        .symbols
        .iter()
        .any(|symbol| { symbol.key.module == ["utils", "math"] && symbol.key.name == "add" }));
    assert!(resolved.references.iter().any(|reference| {
        reference.name == "sum" && matches!(reference.target, ReferenceTarget::Global(_))
    }));
    assert!(resolved.references.iter().any(|reference| {
        reference.name == "value" && matches!(reference.target, ReferenceTarget::Local { .. })
    }));
}

#[test]
fn rejects_private_imports_with_declaration_context() {
    let project = TempProject::new("resolver");
    project.write("src/utils.sr", "let hidden(): i32 { return 1; }");
    project.write("src/main.sr", "import utils(hidden);");
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(resolved
        .diagnostics
        .iter()
        .any(|diagnostic| { diagnostic.code == "R0004" && diagnostic.related.len() == 1 }));
}

#[test]
fn rejects_missing_names_and_duplicate_declarations() {
    let project = TempProject::new("resolver");
    project.write(
        "src/main.sr",
        "let duplicate = 1; let duplicate = 2; let main() { missing(); }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(resolved
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "R0001"));
    assert!(resolved
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "R0005"));
}

#[test]
fn rejects_a_duplicate_method_and_local_with_distinct_codes() {
    let project = TempProject::new("resolver");
    project.write(
        "types/main.srd",
        "type Bin = { value: i32; }\
        impl Bin = { let read(): i32; }",
    );
    project.write(
        "src/main.sr",
        "impl Bin = {\
            let read(): i32 { return this.value; }\
            let read(): i32 { return this.value; }\
         }\
         let main() { let item = 1; let item = 2; }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(resolved
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "R0009"));
    assert!(resolved
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "R0010"));
}

#[test]
fn rejects_missing_modules_symbols_and_types() {
    let project = TempProject::new("resolver");
    project.write(
        "src/main.sr",
        "import absent(value);\
         import present(missing);\
         let value: Missing = 1;",
    );
    project.write("src/present.sr", "export let available = 1;");
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    for code in ["R0002", "R0003", "R0007"] {
        assert!(
            resolved
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == code),
            "expected {code}: {:?}",
            resolved.diagnostics
        );
    }
}

// No-shadowing tests

#[test]
fn rejects_inner_function_shadowing_outer_let() {
    let project = TempProject::new("resolver");
    project.write(
        "src/main.sr",
        "let outer() { let x = 1; let inner() { let x = 2; } }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(
        resolved.diagnostics.iter().any(|d| d.code == "R0010"),
        "should reject nested function shadowing: {:?}",
        resolved.diagnostics
    );
}

#[test]
fn rejects_local_shadowing_function_parameter() {
    let project = TempProject::new("resolver");
    project.write(
        "src/main.sr",
        "let add(x: i32, y: i32): i32 { let x = 0; return x + y; }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(
        resolved.diagnostics.iter().any(|d| d.code == "R0010"),
        "should reject local shadowing parameter: {:?}",
        resolved.diagnostics
    );
}

#[test]
fn rejects_local_shadowing_imported_symbol() {
    let project = TempProject::new("resolver");
    project.write("src/utils.sr", "export let counter = 1;");
    project.write(
        "src/main.sr",
        "import utils(counter);\
         let main() { let counter = 2; }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(
        resolved.diagnostics.iter().any(|d| d.code == "R0010"),
        "should reject local shadowing import: {:?}",
        resolved.diagnostics
    );
}

#[test]
fn rejects_loop_binding_shadowing_outer() {
    let project = TempProject::new("resolver");
    project.write(
        "src/main.sr",
        "let data = 1; let main() { let i = data; let while_body() { let i = 2; } }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(
        resolved.diagnostics.iter().any(|d| d.code == "R0010"),
        "should reject nested function shadowing: {:?}",
        resolved.diagnostics
    );
}

#[test]
fn accepts_impl_methods_and_builtin_types() {
    let project = TempProject::new("resolver");
    project.write(
        "types/main.srd",
        "type Rectangle = { width: f32; }\
        impl Rectangle = { let widthValue(this) : f32; }",
    );
    project.write(
        "src/main.sr",
        "impl Rectangle = { let widthValue(this): f32 { return this.width; } }\
         let main(move value: Rectangle): f32 { return value.widthValue(); }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(
        resolved.diagnostics.is_empty(),
        "{:?}",
        resolved.diagnostics
    );
    assert!(resolved.symbols.iter().any(|symbol| {
        symbol.key.kind == SymbolKind::Method && symbol.key.name == "Rectangle.widthValue"
    }));
    assert!(resolved
        .symbols
        .iter()
        .any(|symbol| { symbol.key.module == ["builtin"] && symbol.key.name == "f32" }));
    assert!(resolved.references.iter().any(|reference| {
        reference.name == "Rectangle"
            && matches!(
                reference.target,
                ReferenceTarget::Global(SymbolKey {
                    kind: SymbolKind::Type,
                    ..
                })
            )
    }));
}

#[test]
fn accepts_union_variants_through_type_names_and_rejects_ambiguous_bases() {
    let project = TempProject::new("resolver");
    project.write("types/main.srd", "type Shape = | Empty;");
    project.write("src/main.sr", "let main(): Shape { return Shape.Empty; }");
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(
        resolved.diagnostics.is_empty(),
        "{:?}",
        resolved.diagnostics
    );
    assert!(resolved.references.iter().any(|reference| {
        reference.name == "Shape"
            && matches!(
                &reference.target,
                ReferenceTarget::Global(SymbolKey {
                    kind: SymbolKind::Type,
                    ..
                })
            )
    }));

    project.write("types/main.srd", "type Shape = | Empty;");
    project.write(
        "src/main.sr",
        "let Shape = 1;\
         let main() { let value = Shape.Empty; }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(resolved
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.rule == "resolution.ambiguous_qualified_name"));
}

#[test]
fn rejects_ambiguous_imports_and_accepts_recursive_functions() {
    let project = TempProject::new("resolver");
    project.write("types/api.srd", "type Count = { value: i32; } ");
    project.write("src/api.sr", "export let Count(): i32 { return 1; }");
    project.write("src/client.sr", "import api(Count);");
    project.write(
        "src/recursive.sr",
        "let rec countdown(n: i32): i32 { if (n == 0) { return 0; } else { return countdown(n - 1); } }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(resolved
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "R0006"));
    assert!(resolved.references.iter().any(|reference| {
        reference.name == "countdown" && matches!(reference.target, ReferenceTarget::Global(_))
    }));
}

/// Loads a project made of `files` and returns the resolver's and the type
/// checker's diagnostics. Loading itself must succeed: source problems are
/// diagnostics, never project errors.
fn project_diagnostics(files: &[(&str, &str)]) -> Vec<Diagnostic> {
    let project = TempProject::new("resolver");
    for (path, text) in files {
        let path = project.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let loaded = load_project(&project.0).expect("loading never fails on source content");
    crate::driver::analyze(&mut resolve_project(&loaded)).diagnostics
}

fn codes_of(diagnostics: &[Diagnostic]) -> Vec<&str> {
    diagnostics.iter().map(|d| d.code.as_str()).collect()
}

// A schema parse error is an ordinary diagnostic.
#[test]
fn rejects_schema_parse_errors_at_their_range() {
    let diagnostics = project_diagnostics(&[("types/main.srd", "type L = { v: i32 ")]);
    assert!(!diagnostics.is_empty());
    assert!(
        diagnostics
            .iter()
            .all(|d| d.code.starts_with('P') && d.primary.path == "types/main.srd"),
        "{diagnostics:?}"
    );
}

// Duplicate types are resolver diagnostics.
#[test]
fn rejects_duplicate_types_in_one_schema_file() {
    let diagnostics = project_diagnostics(&[(
        "types/main.srd",
        "type A = { x: i32; } type A = { y: i32; }",
    )]);
    assert_eq!(codes_of(&diagnostics), ["R0001"], "{diagnostics:?}");
    assert_eq!(diagnostics[0].related.len(), 1);
    assert_eq!(diagnostics[0].related[0].range.path, "types/main.srd");
}

#[test]
fn rejects_duplicate_types_across_schema_files() {
    let diagnostics = project_diagnostics(&[
        ("types/a.srd", "type User = { name: i32; }"),
        ("types/b.srd", "type User = { name: i32; }"),
    ]);
    assert_eq!(codes_of(&diagnostics), ["R0001"], "{diagnostics:?}");
    assert_eq!(diagnostics[0].primary.path, "types/b.srd");
    assert_eq!(diagnostics[0].related[0].range.path, "types/a.srd");
}

#[test]
fn accepts_schema_files_without_impl_signatures_that_have_no_mirror() {
    let diagnostics = project_diagnostics(&[("types/geo/shape.srd", "type Shape = { x: i32; }")]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_missing_mirror_module_once_on_the_schema() {
    let diagnostics = project_diagnostics(&[(
        "types/main.srd",
        "type Bin = { v: i32; } impl Bin = { let get(this): i32; let set(mut this, v: i32): unit; }",
    )]);
    assert_eq!(codes_of(&diagnostics), ["R0016"], "{diagnostics:?}");
    assert_eq!(diagnostics[0].primary.path, "types/main.srd");
    assert!(
        diagnostics[0].message.contains("src/main.sr"),
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_mirror_paths_that_match_exactly() {
    let signature = "type Bin = { v: i32; } impl Bin = { let get(this): i32; }";
    let body = "impl Bin = { let get(this) { return this.v; } }";
    for wrong in ["src/xmain.sr", "src/other/main.sr"] {
        let diagnostics = project_diagnostics(&[("types/main.srd", signature), (wrong, body)]);
        assert!(
            codes_of(&diagnostics).contains(&"R0016"),
            "{wrong}: {diagnostics:?}"
        );
    }
    let nested = project_diagnostics(&[
        ("types/geo/shape.srd", signature),
        ("src/geo/shape.sr", body),
    ]);
    assert!(nested.is_empty(), "{nested:?}");
}

// `.srd` holds method signatures, `.sr` holds bodies.
#[test]
fn accepts_the_syntax_doc_body_example() {
    let diagnostics = project_diagnostics(&[
        (
            "types/physics.srd",
            "type Body = { pub position: f32; velocity: f32; }\
             impl Body = {\
                 let integrate(mut this, dt: f32): unit;\
                 let speed(this): f32;\
             }",
        ),
        (
            "src/physics.sr",
            "impl Body = {\
                 let integrate(this, dt) {\
                     this.position = this.position + this.velocity * dt;\
                 }\
                 let speed(this) {\
                     return this.velocity;\
                 }\
             }",
        ),
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_body_typed_by_its_schema_signature() {
    // `this` is `&Self` in the signature, so the body cannot assign through it.
    let diagnostics = project_diagnostics(&[
        (
            "types/main.srd",
            "type Bin = { v: i32; } impl Bin = { let set(this, v: i32): unit; }",
        ),
        (
            "src/main.sr",
            "impl Bin = { let set(this, v) { this.v = v; } }",
        ),
    ]);
    assert!(
        !diagnostics.is_empty(),
        "assignment through `&Self` must fail"
    );
    assert!(
        !codes_of(&diagnostics).iter().any(|c| c.starts_with('R')),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_a_signature_without_a_body() {
    let diagnostics = project_diagnostics(&[
        (
            "types/main.srd",
            "type Bin = { v: i32; } impl Bin = { let get(this): i32; let put(this): unit; }",
        ),
        (
            "src/main.sr",
            "impl Bin = { let get(this) { return this.v; } }",
        ),
    ]);
    assert_eq!(codes_of(&diagnostics), ["R0013"], "{diagnostics:?}");
    assert_eq!(diagnostics[0].primary.path, "types/main.srd");
}

#[test]
fn rejects_a_body_without_a_signature() {
    let diagnostics = project_diagnostics(&[
        ("types/main.srd", "type Bin = { v: i32; }"),
        (
            "src/main.sr",
            "impl Bin = { let get(this): i32 { return this.v; } }",
        ),
    ]);
    assert_eq!(codes_of(&diagnostics), ["R0014"], "{diagnostics:?}");
    assert_eq!(diagnostics[0].primary.path, "src/main.sr");
}

#[test]
fn rejects_body_signature_mismatches_with_a_proven_repair() {
    let schema = "type Bin = { v: i32; } impl Bin = { let set(mut this, value: i32): unit; }";
    for body in [
        "impl Bin = { let set(this, v) { this.v = v; } }",
        "impl Bin = { let set(this) { this.v = 1; } }",
        "impl Bin = { let set(this, value: i64) { } }",
    ] {
        let diagnostics = project_diagnostics(&[("types/main.srd", schema), ("src/main.sr", body)]);
        let mismatches: Vec<_> = diagnostics.iter().filter(|d| d.code == "R0015").collect();
        assert_eq!(mismatches.len(), 1, "{body}: {diagnostics:?}");
        assert_eq!(mismatches[0].related[0].range.path, "types/main.srd");
    }
    let renamed = project_diagnostics(&[
        ("types/main.srd", schema),
        (
            "src/main.sr",
            "impl Bin = { let set(this, v) { this.v = v; } }",
        ),
    ]);
    let repair = &renamed.iter().find(|d| d.code == "R0015").unwrap().repairs[0];
    assert_eq!(repair.certainty, crate::diagnostic::RepairCertainty::Proven);
    assert_eq!(repair.edits[0].replacement, "this, value");
}

#[test]
fn rejects_method_bodies_in_schema_files() {
    let diagnostics = project_diagnostics(&[(
        "types/main.srd",
        "type Bin = { v: i32; } impl Bin = { let get(this): i32 { return this.v; } }",
    )]);
    assert!(codes_of(&diagnostics).contains(&"P0008"), "{diagnostics:?}");
}

// A trait's default body is resolved in the trait's scope,
// so a name it can't see is reported inside the body.
#[test]
fn rejects_an_unknown_name_in_a_default_body() {
    let text =
        "trait Shape2d = { let area(this): f32; let describe(this): f32 { return missing; } }";
    let diagnostics = project_diagnostics(&[("types/main.srd", text), ("src/main.sr", "")]);
    let unknown: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code.starts_with('R'))
        .collect();
    assert_eq!(unknown.len(), 1, "{diagnostics:?}");
    let start = text.find("missing").unwrap();
    assert_eq!(unknown[0].primary.start_byte as usize, start, "{unknown:?}");
}

#[test]
fn accepts_a_default_body_that_uses_this_and_self() {
    let text = "trait Shape2d = { let area(this): f32; let twice(this): Self { return this; } let describe(this): f32 { return this.area(); } }";
    let diagnostics = project_diagnostics(&[("types/main.srd", text), ("src/main.sr", "")]);
    let resolution: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code.starts_with('R') || d.code.starts_with('P'))
        .collect();
    assert!(resolution.is_empty(), "{diagnostics:?}");
}

// A type has one method namespace: an inherited default counts.
#[test]
fn rejects_an_inherited_method_that_clashes_with_an_inherent_one() {
    let text = "trait Shape2d = { let area(this): f32; let describe(this): f32 { return this.area(); } }\n\
        type Circle = { r: f32; }\n\
        impl Circle = { let describe(this): f32; }\n\
        impl Circle = { when Shape2d; }";
    let diagnostics = project_diagnostics(&[("types/main.srd", text)]);
    assert!(codes_of(&diagnostics).contains(&"R0009"), "{diagnostics:?}");
}

// Each pattern binding is a local declared at its own
// name, not at the arm's block.
#[test]
fn accepts_pattern_bindings_declared_at_their_own_names() {
    let project = TempProject::new("resolver");
    project.write(
        "types/main.srd",
        "type Shape = | Wedge { inner: i32; outer: i32; } | Dot;",
    );
    project.write(
        "src/main.sr",
        "let f(move s: Shape): i32 { return match (s) { Wedge { inner, outer } => { inner + outer } Dot => { 0 } }; }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    let text = fs::read_to_string(project.0.join("src/main.sr")).unwrap();
    let declaration_of = |name: &str| {
        resolved
            .references
            .iter()
            .find_map(|reference| match &reference.target {
                ReferenceTarget::Local {
                    name: local,
                    declaration,
                    node,
                } if local == name && declaration.path == "src/main.sr" => {
                    Some((declaration.clone(), *node))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no local reference to `{name}`"))
    };
    let (inner_range, inner_node) = declaration_of("inner");
    let (outer_range, outer_node) = declaration_of("outer");
    assert_ne!(inner_node, outer_node);
    assert_eq!(
        &text[inner_range.start_byte as usize..inner_range.end_byte as usize],
        "inner"
    );
    assert_eq!(
        &text[outer_range.start_byte as usize..outer_range.end_byte as usize],
        "outer"
    );
}

// Captures are a resolver side table keyed by the lambda.
#[test]
fn accepts_lambda_captures_recorded_by_lambda_node() {
    let project = TempProject::new("resolver");
    project.write(
        "src/main.sr",
        "let f(): i32 { let total = 1; let g = () => { total }; let h = move () => { total }; return 0; }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    let mut captures: Vec<_> = resolved.captures.values().collect();
    captures.sort_by_key(|captures| captures.len());
    assert_eq!(resolved.captures.len(), 2, "{:?}", resolved.captures);
    let kinds: Vec<CaptureKind> = resolved
        .captures
        .values()
        .map(|captures| {
            assert_eq!(captures.len(), 1);
            assert_eq!(captures[0].name, "total");
            captures[0].kind
        })
        .collect();
    assert_eq!(kinds, [CaptureKind::Borrow, CaptureKind::Move]);
}

// Writing a non-public field from outside its mirror module
// is reported. The check looked up the owner's type by span with an empty
// path, so it never ran.
#[test]
fn rejects_writing_a_private_field_from_another_module() {
    let diagnostics = project_diagnostics(&[
        ("types/geo.srd", "type Point = { x: i32; }"),
        (
            "src/geo.sr",
            "export let origin(): Point { return Point { x: 0 }; }",
        ),
        (
            "src/main.sr",
            "import geo(Point, origin); let main() { let mut p = origin(); p.x = 2; }",
        ),
    ]);
    let private: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "R0024")
        .collect();
    assert_eq!(private.len(), 1, "{diagnostics:?}");
    assert_eq!(private[0].primary.path, "src/main.sr");
}

// A recursive method's `this` and its own name were both
// keyed by the method's start byte, so the name's type replaced `this`'s.
#[test]
fn accepts_recursive_methods_that_keep_their_receiver_type() {
    let diagnostics = project_diagnostics(&[
        (
            "types/main.srd",
            "type Counter = { value: i32; } impl Counter = { let rec total(this, n: i32): i32; }",
        ),
        (
            "src/main.sr",
            "impl Counter = { let rec total(this, n) { return this.value + n; } }",
        ),
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

const SHAPES: &str = "type Shape = | Circle { radius: i32; } | Square { side: i32; }";

// Each arm has its own scope, so sibling arms may bind the
// same name.
#[test]
fn accepts_sibling_arms_that_bind_the_same_name() {
    let diagnostics = project_diagnostics(&[
        ("types/main.srd", SHAPES),
        (
            "src/main.sr",
            "let f(move s: Shape): i32 { return match (s) { Circle { radius: v } => { v } Square { side: v } => { v } }; }",
        ),
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// Arm bindings end with their arm.
#[test]
fn rejects_an_arm_binding_used_after_the_match() {
    let reuse = project_diagnostics(&[
        ("types/main.srd", SHAPES),
        (
            "src/main.sr",
            "let f(move s: Shape): i32 { let r = match (s) { Circle { radius } => { radius } Square { side } => { side } }; let radius = r; return radius; }",
        ),
    ]);
    assert!(reuse.is_empty(), "{reuse:?}");
    let leaked = project_diagnostics(&[
        ("types/main.srd", SHAPES),
        (
            "src/main.sr",
            "let f(move s: Shape): i32 { let r = match (s) { Circle { radius } => { radius } Square { side } => { side } }; return radius; }",
        ),
    ]);
    assert!(codes_of(&leaked).contains(&"R0005"), "{leaked:?}");
}

// An arm binding still may not shadow an enclosing name.
#[test]
fn rejects_arm_bindings_that_shadow_enclosing_names() {
    let diagnostics = project_diagnostics(&[
        ("types/main.srd", SHAPES),
        (
            "src/main.sr",
            "let f(move s: Shape, radius: i32): i32 { return match (s) { Circle { radius } => { radius } Square { side } => { side } }; }",
        ),
    ]);
    assert!(codes_of(&diagnostics).contains(&"R0010"), "{diagnostics:?}");
}

// `this` is only a method's first parameter.
#[test]
fn rejects_this_as_a_free_function_parameter() {
    let diagnostics =
        project_diagnostics(&[("src/main.sr", "let f(this: i32): i32 { return this; }")]);
    assert!(codes_of(&diagnostics).contains(&"R0011"), "{diagnostics:?}");
}

#[test]
fn rejects_this_as_a_lambda_parameter() {
    let diagnostics = project_diagnostics(&[(
        "src/main.sr",
        "let f(): i32 { let g = (this: i32) => { this }; return g(1); }",
    )]);
    assert!(codes_of(&diagnostics).contains(&"R0011"), "{diagnostics:?}");
}

// R0010 says what kind of name is shadowed.
#[test]
fn rejects_a_shadowing_name_with_the_kind_it_shadows() {
    for (code, kind) in [
        ("let f(x: i32): i32 { let x = 0; return x; }", "parameter"),
        (
            "let f(): i32 { let x = 1; let g(): i32 { let x = 2; return x; } return x; }",
            "local",
        ),
    ] {
        let diagnostics = project_diagnostics(&[("src/main.sr", code)]);
        let shadow = diagnostics.iter().find(|d| d.code == "R0010");
        assert!(
            shadow.is_some_and(|d| d.message.contains(&format!("the {kind} `x`"))),
            "{kind}: {diagnostics:?}"
        );
    }
}

#[test]
fn rejects_a_shadowed_match_binding_by_name() {
    let diagnostics = project_diagnostics(&[
        ("types/main.srd", SHAPES),
        (
            "src/main.sr",
            "let f(move s: Shape): i32 { return match (s) {\
                 Circle { radius } => { let radius = 1; radius }\
                 Square { side } => { side }\
             }; }",
        ),
    ]);
    let shadow = diagnostics.iter().find(|d| d.code == "R0010");
    assert!(
        shadow.is_some_and(|d| d.message.contains("the match binding `radius`")),
        "{diagnostics:?}"
    );
}

// The prelude's names are reserved for it.
#[test]
fn rejects_a_user_type_named_like_a_prelude_type() {
    let project = TempProject::new("resolver");
    project.write("types/main.srd", "type Option = { value: i32; }");
    project.write("src/main.sr", "let main() { }");
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    let diagnostic = resolved
        .diagnostics
        .iter()
        .find(|d| d.code == "R0017")
        .unwrap_or_else(|| panic!("{:?}", resolved.diagnostics));
    assert_eq!(diagnostic.primary.path, "types/main.srd");
    // R0017 is the one error: no R0001 in the prelude beside it.
    assert_eq!(
        resolver_codes(&resolved),
        ["R0017"],
        "{:?}",
        resolved.diagnostics
    );
}

// `RawBuffer` is the standard library's own; a project
// names it neither as a type nor as a value.
#[test]
fn rejects_raw_buffer_outside_the_standard_library() {
    let project = TempProject::new("resolver");
    project.write("types/main.srd", "type Holder = { slots: RawBuffer<i32>; }");
    project.write(
        "src/main.sr",
        "let make() { let b = RawBuffer.allocate(4); } let main() { }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    let found: Vec<_> = resolved
        .diagnostics
        .iter()
        .filter(|d| d.code == "R0023")
        .map(|d| d.primary.path.as_str())
        .collect();
    assert_eq!(
        found,
        ["src/main.sr", "types/main.srd"],
        "{:?}",
        resolved.diagnostics
    );
}

// `RawShared`, the block under `Rc` and `Arc`, is the standard library's
// own too (02 §06.04).
#[test]
fn rejects_raw_shared_in_project_code() {
    let project = TempProject::new("resolver");
    project.write("types/main.srd", "type Holder = { block: RawShared<i32>; }");
    project.write(
        "src/main.sr",
        "let make() { let b = RawShared.new(4); } let main() { }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    let found: Vec<_> = resolved
        .diagnostics
        .iter()
        .filter(|d| d.code == "R0023")
        .map(|d| d.primary.path.as_str())
        .collect();
    assert_eq!(
        found,
        ["src/main.sr", "types/main.srd"],
        "{:?}",
        resolved.diagnostics
    );
}

// A prelude function that isn't exported is the prelude's own: a project
// can't call it, and may use its name (04 §11.02).
#[test]
fn rejects_a_call_of_a_prelude_function_that_is_not_exported() {
    let project = TempProject::new("resolver");
    project.write("src/main.sr", "let main() { let n = growth(0, 1, 4); }");
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    let codes: Vec<_> = resolved
        .diagnostics
        .iter()
        .map(|d| (d.code.as_str(), d.primary.path.as_str()))
        .collect();
    assert_eq!(codes, [("R0005", "src/main.sr")]);
}

#[test]
fn accepts_a_function_named_as_a_prelude_function_that_is_not_exported() {
    let project = TempProject::new("resolver");
    project.write(
        "src/main.sr",
        "let growth(n: i32): i32 { return n; } let main() { let n = growth(1); }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(
        resolved.diagnostics.is_empty(),
        "{:?}",
        resolved.diagnostics
    );
}

// `Wrapping` and the arithmetic traits are reserved too.
#[test]
fn rejects_a_user_type_named_wrapping() {
    let project = TempProject::new("resolver");
    project.write("types/main.srd", "type Wrapping = { value: i32; }");
    project.write("src/main.sr", "let main() { }");
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(
        resolved.diagnostics.iter().any(|d| d.code == "R0017"),
        "{:?}",
        resolved.diagnostics
    );
}

// `ParseError` is the error of every number's `parse` (02 §07.06.15).
#[test]
fn rejects_a_user_type_named_parse_error() {
    let project = TempProject::new("resolver");
    project.write("types/main.srd", "type ParseError = | Bad;");
    project.write("src/main.sr", "let main() { }");
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(
        resolved.diagnostics.iter().any(|d| d.code == "R0017"),
        "{:?}",
        resolved.diagnostics
    );
}

// Every collection type name is reserved (02 §07.03), for
// both types and traits.
#[test]
fn rejects_a_user_type_named_like_a_collection() {
    for name in [
        "Array", "Slice", "Table", "Row", "RowMut", "Handle", "Sequence",
    ] {
        for declaration in [
            format!("type {name} = {{ value: i32; }}"),
            format!("trait {name} = {{ }}"),
        ] {
            let project = TempProject::new("resolver");
            project.write("types/main.srd", &declaration);
            project.write("src/main.sr", "let main() { }");
            let resolved = resolve_project(&load_project(&project.0).unwrap());
            assert!(
                resolved.diagnostics.iter().any(|d| d.code == "R0017"),
                "{declaration}: {:?}",
                resolved.diagnostics
            );
        }
    }
}

// Every project gets the prelude after its own modules.
#[test]
fn accepts_every_project_with_the_prelude_last() {
    let project = TempProject::new("resolver");
    project.write("src/main.sr", "let main() { }");
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(
        resolved.diagnostics.is_empty(),
        "{:?}",
        resolved.diagnostics
    );
    // The prelude's schema, then the code module with its method bodies.
    let paths: Vec<&str> = resolved
        .modules
        .iter()
        .map(|module| module.source_path.as_str())
        .collect();
    assert_eq!(
        paths,
        [
            "src/main.sr",
            crate::project::PRELUDE_PATH,
            crate::project::PRELUDE_CODE_PATH
        ]
    );
}

/// The ids of the prelude's modules: its schema and its code.
fn prelude_ids(resolved: &ResolvedProject) -> BTreeSet<crate::resolver::ModuleId> {
    resolved
        .modules
        .iter()
        .filter(|module| module.module_path == [crate::project::PRELUDE_MODULE])
        .map(|module| module.id)
        .collect()
}

// Type parameters resolve to their declaring node.
fn resolve_with(types: &str, code: &str) -> ResolvedProject {
    let project = TempProject::new("resolver");
    if !types.is_empty() {
        project.write("types/main.srd", types);
    }
    project.write("src/main.sr", code);
    resolve_project(&load_project(&project.0).unwrap())
}

fn resolver_codes(resolved: &ResolvedProject) -> Vec<&str> {
    resolved
        .diagnostics
        .iter()
        .map(|d| d.code.as_str())
        .collect()
}

#[test]
fn accepts_type_parameters_resolved_to_their_declarations_with_bounds() {
    let resolved = resolve_with(
        "type Pair<T, U = T> = { first: T; second: U; }",
        "let first<T: Ord>(move pair: Pair<T, T>): T where T: Copy { return pair.first; }\
         let other<T>(move value: T): T { return value; }",
    );
    assert!(
        resolved.diagnostics.is_empty(),
        "{:?}",
        resolved.diagnostics
    );
    // The prelude's own parameters (`Option<T>`, …) are not this test's.
    let prelude = prelude_ids(&resolved);
    let mut bounds: Vec<(&str, Vec<String>)> = resolved
        .type_parameters
        .iter()
        .filter(|(key, _)| !prelude.contains(&key.module))
        .map(|(_, info)| (info.name.as_str(), info.bounds.clone()))
        .collect();
    bounds.sort();
    let expected: Vec<(&str, Vec<String>)> = vec![
        ("T", vec![]),
        ("T", vec![]),
        ("T", vec!["Copy".to_owned(), "Ord".to_owned()]),
        ("U", vec![]),
    ];
    assert_eq!(bounds, expected, "{:?}", resolved.type_parameters);
    // Each `T` names its own declaration (01 §05.05).
    let declarations: BTreeSet<NodeKey> = resolved
        .references
        .iter()
        .filter(|reference| reference.name == "T")
        .filter_map(|reference| match &reference.target {
            ReferenceTarget::Local { node, .. } if !prelude.contains(&node.module) => Some(*node),
            _ => None,
        })
        .collect();
    assert_eq!(declarations.len(), 3, "{:?}", resolved.references);
}

#[test]
fn rejects_a_bound_that_is_not_a_trait() {
    let resolved = resolve_with(
        "type Plain = { value: i32; }",
        "let take<T: Plain>(move value: T) { }",
    );
    assert_eq!(
        resolver_codes(&resolved),
        ["R0018"],
        "{:?}",
        resolved.diagnostics
    );
}

#[test]
fn rejects_a_where_predicate_that_does_not_name_a_type_parameter() {
    let resolved = resolve_with("", "let take<T>(move value: T) where i32: Copy { }");
    assert_eq!(
        resolver_codes(&resolved),
        ["R0019"],
        "{:?}",
        resolved.diagnostics
    );
}

#[test]
fn rejects_type_parameters_that_reuse_a_name() {
    for (types, code) in [
        (
            "type Plain = { value: i32; }",
            "let take<Plain>(move value: Plain) { }",
        ),
        ("", "let take<T, T>(move value: T) { }"),
        ("", "let take<i32>(value: i32) { }"),
    ] {
        let resolved = resolve_with(types, code);
        // `i32` as a type parameter is also not PascalCase (R0031).
        let codes: Vec<_> = resolver_codes(&resolved)
            .into_iter()
            .filter(|code| *code != "R0031")
            .collect();
        assert_eq!(codes, ["R0010"], "{code}: {:?}", resolved.diagnostics);
    }
}

// 01 §05.06: a default sees only the parameters declared before it.
#[test]
fn rejects_a_default_naming_its_own_or_a_later_parameter() {
    for types in [
        "type Later<A = B, B = i32> = { first: A; second: B; }",
        "type Own<T = T> = { value: T; }",
    ] {
        let resolved = resolve_with(types, "");
        assert_eq!(
            resolver_codes(&resolved),
            ["R0007"],
            "{types}: {:?}",
            resolved.diagnostics
        );
    }
}

// Traits and `impl Trait for Type`.
const TRAITS: &str = "type Circle = { radius: f32; }\
     type Counter = { count: i32; }\
     trait Shape2d = { let area(this): f32; }\
     trait Stream = { type Item; let next(mut this): Option<Self.Item>; }\
     trait Convert<T> = { let from(value: T): Self; }";

#[test]
fn accepts_traits_self_and_associated_types() {
    let resolved = resolve_with(
        &format!(
            "{TRAITS}\
             impl Circle = {{ when Shape2d {{ }} }}\
             impl Counter = {{ when Stream {{ type Item = i32; }} }}"
        ),
        "impl Circle = { when Shape2d { let area(this) { return this.radius; } } }\
         impl Counter = { when Stream { let next(this) { let item: Self.Item = this.count; return Option.Some { value: item }; } } }",
    );
    assert!(
        resolved.diagnostics.is_empty(),
        "{:?}",
        resolved.diagnostics
    );
    assert!(resolved
        .symbols
        .iter()
        .any(|symbol| symbol.key.name == "Stream" && symbol.key.kind == SymbolKind::Trait));
    // A trait's methods are methods of each type that implements it.
    for name in ["Circle.area", "Counter.next"] {
        assert!(
            resolved
                .symbols
                .iter()
                .any(|symbol| symbol.key.name == name && symbol.key.kind == SymbolKind::Method),
            "{name}: {:?}",
            resolved.symbols
        );
    }
    // In the trait, `Self` and `Self.Item` are its own parameters.
    let trait_locals: Vec<&str> = resolved
        .references
        .iter()
        .filter(|reference| reference.range.path.ends_with(".srd"))
        .filter_map(|reference| match &reference.target {
            ReferenceTarget::Local { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert!(trait_locals.contains(&"Self"), "{:?}", resolved.references);
    assert!(
        trait_locals.contains(&"Self.Item"),
        "{:?}",
        resolved.references
    );
    // In an impl, `Self.Item` is the impl's own binding: two of them, in the
    // schema's signature and in the body. The prelude's are left out.
    let own = resolved
        .associated_types
        .keys()
        .filter(|key| {
            !resolved.modules[key.module.0 as usize]
                .source_path
                .starts_with("<core>")
        })
        .count();
    assert_eq!(own, 2, "{:?}", resolved.associated_types);
}

#[test]
fn rejects_an_impl_for_a_name_that_is_not_a_trait() {
    let resolved = resolve_with(
        "type Circle = { radius: f32; } type Square = { side: f32; }\
         impl Circle = { when Square; }",
        "",
    );
    assert_eq!(
        resolver_codes(&resolved),
        ["R0020"],
        "{:?}",
        resolved.diagnostics
    );
}

#[test]
fn rejects_an_associated_type_the_trait_does_not_declare() {
    let resolved = resolve_with(
        "trait Stream = { type Item; let next(mut this): Option<Self.Key>; }",
        "",
    );
    assert_eq!(
        resolver_codes(&resolved),
        ["R0007"],
        "{:?}",
        resolved.diagnostics
    );
}

// One method namespace per type: a trait's method may not reuse a name the
// type already has.
#[test]
fn rejects_a_trait_method_named_like_another_method_of_the_type() {
    let resolved = resolve_with(
        &format!(
            "{TRAITS} trait Measured = {{ let area(this): f32; }}\
             impl Circle = {{ let area(this): f32; }}\
             impl Circle = {{ when Shape2d {{ }} }}\
             impl Counter = {{ when Measured {{ }} }}\
             impl Counter = {{ when Shape2d {{ }} }}"
        ),
        "impl Circle = { let area(this) { return 1.0; } }\
         impl Circle = { when Shape2d { let area(this) { return 2.0; } } }\
         impl Counter = { when Measured { let area(this) { return 3.0; } } }\
         impl Counter = { when Shape2d { let area(this) { return 4.0; } } }",
    );
    assert_eq!(
        resolver_codes(&resolved),
        ["R0009", "R0009"],
        "{:?}",
        resolved.diagnostics
    );
}

// Several impls of one generic trait for one type
// share its method names, each with its own associated types.
#[test]
fn accepts_two_impls_of_a_generic_trait_for_one_type() {
    let resolved = resolve_with(
        &format!(
            "{TRAITS}\
             trait Into<T> = {{ type Unit; let into(this): T; }}\
             impl Circle = {{ when Convert<i32> {{ }} }}\
             impl Circle = {{ when Convert<f32> {{ }} }}\
             impl Circle = {{ when Into<i32> {{ type Unit = i32; }} }}\
             impl Circle = {{ when Into<f32> {{ type Unit = f32; }} }}"
        ),
        "impl Circle = { when Convert<i32> { let from(value) { return { radius: 1.0 }; } } }\
         impl Circle = { when Convert<f32> { let from(value) { return { radius: value }; } } }\
         impl Circle = { when Into<i32> { let into(this) { let unit: Self.Unit = 1; return unit; } } }\
         impl Circle = { when Into<f32> { let into(this) { let unit: Self.Unit = 1.0; return unit; } } }",
    );
    assert!(
        resolved.diagnostics.is_empty(),
        "{:?}",
        resolved.diagnostics
    );
    // Each impl's `Self.Unit` is its own binding. The prelude's are left out.
    let bindings: BTreeSet<_> = resolved
        .associated_types
        .values()
        .filter(|binding| {
            !resolved.modules[binding.module.0 as usize]
                .source_path
                .starts_with("<core>")
        })
        .collect();
    assert_eq!(bindings.len(), 2, "{:?}", resolved.associated_types);
}

// A bound names a trait, with its arguments, and
// `T.from(x)` names the type parameter.
#[test]
fn accepts_trait_bounds_and_calls_through_a_type_parameter() {
    let resolved = resolve_with(
        TRAITS,
        "let first<S: Stream<Item = E>, E>(mut s: S): Option<E> { return s.next(); }\
         let convert<T>(value: f32): T where T: Convert<f32> { return T.from(value); }",
    );
    assert!(
        resolved.diagnostics.is_empty(),
        "{:?}",
        resolved.diagnostics
    );
    let prelude = prelude_ids(&resolved);
    let traits: Vec<&str> = resolved
        .references
        .iter()
        .filter(|reference| !prelude.contains(&reference.node.module))
        .filter_map(|reference| match &reference.target {
            ReferenceTarget::Global(key) if key.kind == SymbolKind::Trait => {
                Some(key.name.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(traits, ["Stream", "Convert"], "{:?}", resolved.references);
    let mut bounds: Vec<String> = resolved
        .type_parameters
        .iter()
        .filter(|(key, _)| !prelude.contains(&key.module))
        .flat_map(|(_, info)| info.bounds.clone())
        .collect();
    bounds.sort();
    assert_eq!(bounds, ["Convert<f32>", "Stream<Item = E>"]);
    assert_eq!(
        resolved
            .trait_bounds
            .keys()
            .filter(|key| !prelude.contains(&key.module))
            .count(),
        2,
        "{:?}",
        resolved.trait_bounds
    );
    let qualifier = resolved
        .references
        .iter()
        .filter(|reference| reference.name == "T" && reference.range.path == "src/main.sr")
        .count();
    assert_eq!(qualifier, 3, "{:?}", resolved.references);
}

// A body is matched with the signature in the impl of the same trait; the
// unmatched two then clash as methods of one type.
#[test]
fn accepts_a_trait_method_body_matched_only_with_its_own_impl() {
    let resolved = resolve_with(
        &format!("{TRAITS} impl Circle = {{ let area(this): f32; }}"),
        "impl Circle = { when Shape2d { let area(this) { return 1.0; } } }",
    );
    let mut codes = resolver_codes(&resolved);
    codes.sort();
    assert_eq!(
        codes,
        ["R0009", "R0013", "R0027"],
        "{:?}",
        resolved.diagnostics
    );
}

#[test]
fn rejects_a_trait_named_like_a_type_or_a_repeated_trait_item() {
    let resolved = resolve_with(
        "type Circle = { radius: f32; } trait Circle = { let area(this): f32; }",
        "",
    );
    assert_eq!(
        resolver_codes(&resolved),
        ["R0001"],
        "{:?}",
        resolved.diagnostics
    );
    let resolved = resolve_with(
        "trait Stream = { type Item; type Item; let next(this): i32; let next(this): i32; }",
        "",
    );
    assert_eq!(
        resolver_codes(&resolved),
        ["R0001", "R0009"],
        "{:?}",
        resolved.diagnostics
    );
}

// A blanket impl covers the toolchain's types too,
// so the project must own its trait.
#[test]
fn rejects_a_blanket_impl_of_a_toolchain_trait() {
    let project = TempProject::new("resolver");
    crate::project::set_test_prelude(&project.0, "trait Echo = { let echo(this): i32; }");
    project.write(
        "types/main.srd",
        "trait Loud = { let loud(this): i32; }\
         impl<T> T = { when Echo; }\
         impl<T> T = { when Loud; }",
    );
    project.write(
        "src/main.sr",
        "impl<T> T = { when Echo { let echo(this) { return 0; } } }\
         impl<T> T = { when Loud { let loud(this) { return 1; } } }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert_eq!(
        resolver_codes(&resolved),
        ["R0021"],
        "{:?}",
        resolved.diagnostics
    );
    assert!(
        resolved.diagnostics[0]
            .message
            .contains("`when Echo` in a block on `T`"),
        "{:?}",
        resolved.diagnostics
    );
}

// The orphan rule. The project owns its own traits
// and types; the prelude and the builtin types belong to the toolchain.
#[test]
fn rejects_an_impl_of_a_toolchain_trait_for_a_toolchain_type() {
    let project = TempProject::new("resolver");
    crate::project::set_test_prelude(
        &project.0,
        "type Probe = { value: i32; }\
         trait Echo = { let echo(this): i32; }",
    );
    project.write(
        "types/main.srd",
        "type Meters = { value: f32; }\
         trait Double = { let double(this): Self; }\
         impl Meters = { when Echo; }\
         impl i32 = { when Double { let double(this): i32; } }\
         impl Probe = { when Double { let double(this): Probe; } }\
         impl i32 = { when Echo; }\
         impl Probe = { when Echo; }\
         impl i32 = { let triple(this): i32; }",
    );
    project.write(
        "src/main.sr",
        "impl Meters = { when Echo { let echo(this) { return 1; } } }\
         impl i32 = { when Double { let double(this) { return this + this; } } }\
         impl Probe = { when Double { let double(this) { return { value: this.value }; } } }\
         impl i32 = { when Echo { let echo(this) { return this; } } }\
         impl Probe = { when Echo { let echo(this) { return 0; } } }\
         impl i32 = { let triple(this) { return this; } }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert_eq!(
        resolver_codes(&resolved),
        ["R0021", "R0021", "R0021"],
        "{:?}",
        resolved.diagnostics
    );
    assert!(
        resolved.diagnostics[0]
            .message
            .contains("`when Echo` in `i32`'s block")
            && resolved.diagnostics[1]
                .message
                .contains("`when Echo` in `Probe`'s block")
            && resolved.diagnostics[2].message.contains("`impl i32`"),
        "{:?}",
        resolved.diagnostics
    );
}

// `Allocator` is sealed (02 §06.03); only the toolchain's
// `Global` and `Arena` implement it.
#[test]
fn rejects_implementing_the_sealed_allocator() {
    let project = TempProject::with_files(
        "resolver",
        "type Pool = { size: i32; } impl Pool = { when Allocator; }",
        "let main() { }",
    );
    let resolved = resolve_project(&load_project(project.path()).unwrap());
    assert_eq!(
        resolver_codes(&resolved),
        ["R0022"],
        "{:?}",
        resolved.diagnostics
    );
    assert!(
        resolved.diagnostics[0].message.contains("sealed"),
        "the message names the rule: {:?}",
        resolved.diagnostics
    );
}

// `Number` is sealed (03 §09.04): `sum` adds the numeric
// types only, so no user type implements it.
#[test]
fn rejects_implementing_the_sealed_number_trait() {
    let project = TempProject::with_files(
        "resolver",
        "type Money = { cents: i64; } impl Money = { when Number; }",
        "let main() { }",
    );
    let resolved = resolve_project(&load_project(project.path()).unwrap());
    assert_eq!(
        resolver_codes(&resolved),
        ["R0022"],
        "{:?}",
        resolved.diagnostics
    );
    assert!(
        resolved.diagnostics[0].message.contains("numeric types"),
        "the message names who implements it: {:?}",
        resolved.diagnostics
    );
}

/// 06 §15.12: every `.sr` file sees every type, trait and variant
/// declared in `types/` without importing it, not only its mirror's.
#[test]
fn accepts_types_from_another_schema_module_without_an_import() {
    let project = TempProject::new("resolver-global-types");
    project.write(
        "types/shapes.srd",
        "type Point = { pub x: i32; }\
         type Shape = | Dot | Line { len: i32 }\
         trait Area = { let area(this): i32; }",
    );
    project.write(
        "src/main.sr",
        "let width(move point: Point): i32 { return point.x; }\
         let measure(move shape: Shape): i32 {\
             return match (shape) { Dot => { 0 } Line { len } => { len } };\
         }\
         let total<T: Area>(item: T): i32 { return item.area(); }\
         let main(): i32 { return width(Point { x: 2 }) + measure(Shape.Line { len: 3 }); }",
    );
    let checked = crate::driver::check_project(load_project(&project.0).unwrap());
    assert!(
        checked.analysis.diagnostics.is_empty(),
        "{:?}",
        checked.analysis.diagnostics
    );
}

/// R0004's note on a private field points at the field's declaration in
/// its schema, not at the access.
#[test]
fn rejects_reading_a_private_field_with_a_note_at_its_declaration() {
    let schema = "type Point = { x: i32; }";
    let diagnostics = project_diagnostics(&[
        ("types/geo.srd", schema),
        (
            "src/main.sr",
            "let width(point: Point): i32 { return point.x; }",
        ),
    ]);
    let private: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "R0024")
        .collect();
    assert_eq!(private.len(), 1, "{diagnostics:?}");
    let note = &private[0].related[0].range;
    assert_eq!(
        (
            note.path.as_str(),
            &schema[note.start_byte as usize..note.end_byte as usize]
        ),
        ("types/geo.srd", "x: i32"),
        "the note is at the field {note:?}"
    );
}

#[test]
fn accepts_a_reference_index_with_every_reference() {
    let resolved = resolve_with(
        "type Point = { x: i32; }",
        "let origin(): Point = Point { x: 0 };\nlet main(): i32 = { let p = origin(); p.x };",
    );
    assert!(!resolved.references.is_empty());
    for reference in &resolved.references {
        assert!(
            resolved.reference_index.contains_key(&reference.node),
            "no entry for {reference:?}"
        );
    }
    // A node with several references keeps the last, as each stage's own
    // index did.
    let last: BTreeMap<_, _> = resolved
        .references
        .iter()
        .map(|reference| (reference.node, reference.target.clone()))
        .collect();
    assert_eq!(resolved.reference_index, last);
}

// A method's or variant's key is `Owner.member`; `SymbolKey` alone writes
// and reads that form.
#[test]
fn accepts_a_member_key_built_from_its_owner_and_split_again() {
    let owner = SymbolKey {
        module: vec!["main".to_owned()],
        name: "Shape".to_owned(),
        kind: SymbolKind::Type,
    };
    let variant = owner.member("Circle", SymbolKind::Variant);
    assert_eq!(variant.name, "Shape.Circle");
    assert_eq!(variant.module, owner.module);
    assert_eq!(variant.kind, SymbolKind::Variant);
    assert_eq!(variant.split_member(), Some(("Shape", "Circle")));
    assert_eq!(owner.split_member(), None);
    let method = owner.clone().into_member("area", SymbolKind::Method);
    assert_eq!(method, owner.member("area", SymbolKind::Method));
    assert_eq!(SymbolKey::member_name("Vec", "push"), "Vec.push");
}
mod testing;
mod when_sections;

// `Show` is a prelude trait (02 §07.06): a project type or trait can't take
// its name.
#[test]
fn rejects_a_project_type_named_show() {
    for declaration in ["type Show = { value: i32; }", "trait Show = { }"] {
        let project = TempProject::new("resolver");
        project.write("types/main.srd", declaration);
        project.write("src/main.sr", "let main() { }");
        let resolved = resolve_project(&load_project(&project.0).unwrap());
        assert!(
            resolved.diagnostics.iter().any(|d| d.code == "R0017"),
            "{declaration}: {:?}",
            resolved.diagnostics
        );
    }
}

// A project trait's method that takes a name the prelude gives the same
// type (`i32.show`) is R0009 at the project's method, not in the prelude.
#[test]
fn rejects_a_project_method_named_like_a_prelude_method() {
    let project = TempProject::new("resolver");
    project.write(
        "types/main.srd",
        "trait Echo = { let show(this): i32; } impl i32 = { when Echo; }",
    );
    project.write(
        "src/main.sr",
        "impl i32 = { when Echo { let show(this) { return this; } } } let main() { }",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    let found = resolved.diagnostics.iter().find(|d| d.code == "R0009");
    assert!(
        found.is_some_and(|d| !d.primary.path.starts_with("<core>")
            && d.related.iter().all(|r| r.range.path.starts_with("<core>"))),
        "{:?}",
        resolved.diagnostics
    );
}

// `rec` is needed where a function's own name isn't in scope already: a
// nested function (06 §15.03). Module-level functions and methods see
// every name of their module, so they recurse, and call each other,
// without it.
#[test]
fn accepts_module_level_recursion_without_rec() {
    let diagnostics = project_diagnostics(&[(
        "src/main.sr",
        "let isEven(n: i32): bool { return if (n == 0) { true } else { isOdd(n - 1) }; }\n\
         let isOdd(n: i32): bool { return if (n == 0) { false } else { isEven(n - 1) }; }\n\
         let count(n: i32): i32 { return if (n == 0) { 0 } else { count(n - 1) }; }\n\
         let main(): i32 { return if (isEven(4)) { count(3) } else { 0 }; }",
    )]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_nested_self_call_without_rec() {
    let diagnostics = project_diagnostics(&[(
        "src/main.sr",
        "let main(): i32 {\n\
           let count(n: i32): i32 { return if (n == 0) { 0 } else { count(n - 1) }; }\n\
           return count(3);\n\
         }",
    )]);
    assert_eq!(codes_of(&diagnostics), ["R0005"], "{diagnostics:?}");
}

#[test]
fn accepts_nested_recursion_with_rec() {
    let diagnostics = project_diagnostics(&[(
        "src/main.sr",
        "let main(): i32 {\n\
           let rec count(n: i32): i32 { return if (n == 0) { 0 } else { count(n - 1) }; }\n\
           return count(3);\n\
         }",
    )]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// 06 §15.08 "Pipeline-directed names": a stage's name found nowhere in
// scope is left open for the type checker, with no resolver diagnostic.
#[test]
fn accepts_an_open_pipeline_stage_without_a_resolver_diagnostic() {
    let project = TempProject::with_source(
        "resolver",
        "let main(): i32 {\n  let v: Vec<i32> = Vec.new();\n  let a = v |> sum();\n  let b = v |> len;\n  return a;\n}\n",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(
        resolved.diagnostics.is_empty(),
        "an open stage is the checker's: {:?}",
        resolved.diagnostics
    );
    assert_eq!(
        resolved.open_stages.len(),
        2,
        "both stages stay open: {:?}",
        resolved.open_stages
    );
}

#[test]
fn accepts_a_local_name_as_a_stage_in_the_resolver() {
    let project = TempProject::with_source(
        "resolver",
        "let sum(v: Vec<i32>): i32 { return 0; }\nlet main(): i32 {\n  let v: Vec<i32> = Vec.new();\n  return v |> sum;\n}\n",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(
        resolved.diagnostics.is_empty(),
        "{:?}",
        resolved.diagnostics
    );
    assert!(
        resolved.open_stages.is_empty(),
        "a name in scope is resolved where it is: {:?}",
        resolved.open_stages
    );
    assert!(
        resolved
            .references
            .iter()
            .any(|reference| reference.name == "sum"
                && matches!(&reference.target, ReferenceTarget::Global(key) if key.name == "sum")),
        "the stage names the local function"
    );
}

#[test]
fn rejects_an_unknown_name_outside_a_stage_in_the_resolver() {
    let project = TempProject::with_source(
        "resolver",
        "let main(): i32 {\n  let v: Vec<i32> = Vec.new();\n  return sum(v);\n}\n",
    );
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    assert!(
        codes_of(&resolved.diagnostics).contains(&"R0005"),
        "the short form is only a stage's: {:?}",
        resolved.diagnostics
    );
    assert!(resolved.open_stages.is_empty());
}

// `Float` is sealed (01 §05.04.09): only `f32` and `f64` satisfy it.
#[test]
fn rejects_implementing_the_sealed_float_trait() {
    let project = TempProject::with_files(
        "resolver",
        "type Meters = { value: f64; } impl Meters = { when Float; }",
        "let main() { }",
    );
    let resolved = resolve_project(&load_project(project.path()).unwrap());
    assert_eq!(
        resolver_codes(&resolved),
        ["R0022"],
        "{:?}",
        resolved.diagnostics
    );
    let message = &resolved.diagnostics[0].message;
    assert!(
        message.contains("`f32`") && message.contains("`f64`"),
        "the message names who satisfies it: {message:?}"
    );
}

// 01 §05.08: an alias that reaches itself names no type.
#[test]
fn rejects_an_alias_that_reaches_itself() {
    let project = TempProject::new("resolver-alias-cycle");
    project.write(
        "types/main.srd",
        "type A = B;\ntype B = Option<A>;\ntype L = Vec<L>;\ntype Fine = Option<i32>;\n",
    );
    project.write("src/main.sr", "let main(): i32 { return 0; }");
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    let cycles: Vec<&str> = resolved
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "R0029")
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    assert_eq!(cycles.len(), 2, "one per cycle {:?}", resolved.diagnostics);
    assert!(
        cycles
            .iter()
            .any(|message| message.contains("`A` → `B` → `A`"))
            && cycles.iter().any(|message| message.contains("`L` → `L`")),
        "each names its path {cycles:?}"
    );
}

#[test]
fn rejects_a_wrong_case_name_in_the_prelude() {
    let project = TempProject::new("resolver");
    crate::project::set_test_prelude(
        &project.0,
        "type Probe = { Value: i32; }\
         trait Echo = { let Echo(this): i32; }",
    );
    project.write("src/main.sr", "let main(): i32 { return 0; }");
    let resolved = resolve_project(&load_project(&project.0).unwrap());
    let named: Vec<_> = resolved
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "R0031")
        .map(|diagnostic| {
            (
                diagnostic.primary.path.as_str(),
                diagnostic.message.as_str(),
            )
        })
        .collect();
    assert_eq!(
        named,
        [
            (
                "<core>/prelude.srd",
                "field `Value` is not camelCase: write `value`"
            ),
            (
                "<core>/prelude.srd",
                "method `Echo` is not camelCase: write `echo`"
            ),
        ],
        "{:?}",
        resolved.diagnostics
    );
}

mod sweep {
    /// Every test of the resolver has a counterpart in `compiler/tests/`
    /// (04 §11.01.01).
    #[test]
    fn accepts_a_struck_counterpart_of_every_resolver_test() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
        let rust = [
            read("src/resolver/tests/mod.rs"),
            read("src/resolver/tests/testing.rs"),
            read("src/resolver/tests/when_sections.rs"),
        ];
        let struck = [
            read("compiler/tests/resolver.tests.sr"),
            read("compiler/tests/resolver/testing.tests.sr"),
            read("compiler/tests/resolver/when_sections.tests.sr"),
        ];
        let rust: Vec<&str> = rust.iter().map(String::as_str).collect();
        let struck: Vec<&str> = struck.iter().map(String::as_str).collect();
        let missing = crate::driver::stage_compare::missing_counterparts(&rust, &struck);
        assert!(
            missing.is_empty(),
            "tests with no Struck counterpart: {missing:?}"
        );
    }

    use crate::driver::stage::resolve_text;
    use crate::driver::stage_compare::{compare_projects, project_inputs, struck_compiler};

    /// The Struck resolver of `compiler/` (04 §11.01.01), built natively,
    /// gives the symbols, references and diagnostics of this one on every
    /// conformance fixture, package and example and on `compiler/`.
    #[test]
    fn accepts_the_struck_resolver_equal_to_this_one() {
        let Some(compiler) = struck_compiler("-O0") else {
            return;
        };
        let roots = project_inputs();
        let failures = compare_projects(&compiler.path, "resolve", &roots, |root| {
            crate::driver::on_large_stack(|| resolve_text(root))
        });
        assert!(
            failures.is_empty(),
            "the Struck resolver differs on {} of {} projects:\n{}",
            failures.len(),
            roots.len(),
            failures.join("\n")
        );
    }
}
