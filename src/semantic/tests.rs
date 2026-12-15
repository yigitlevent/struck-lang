use crate::driver::analyze;
use crate::project::{ModuleSource, Project};
use crate::resolver::resolve_project;
use crate::semantic::build_semantic_model;
use crate::semantic::test_helpers::checked_model;
use crate::semantic::type_expr_text;
use crate::semantic::SemanticModel;
use crate::semantic::TypeExpr;
use crate::semantic::{
    EffectStatus, ExternDirectionKind, LiteralValue, PassingMode, PayloadKind, ResultMode,
    SemanticSymbolKind, TypeDefinitionKind,
};
use std::path::PathBuf;

#[test]
fn accepts_extern_item_metadata_in_the_semantic_model() {
    let model = checked_model(
        "",
        "let double: f32 = 2.0;\
         extern \"C\" {\
             import let add(x: i32): i32;\
             @link_name(\"counter\") import let mut count: i32;\
             export let double: f32;\
         }",
    );
    assert_eq!(model.schema_version, "1.11.0");
    let names = model
        .extern_items
        .iter()
        .map(|item| item.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["add", "count", "double"]);

    let add = &model.extern_items[0];
    assert_eq!(add.module, "main");
    assert_eq!(add.abi, "C");
    assert_eq!(add.kind, SemanticSymbolKind::Function);
    assert_eq!(add.direction, ExternDirectionKind::Import);
    assert_eq!(add.symbol, "add");
    assert!(!add.mutable);
    assert!(add.declaration.is_some());

    let count = &model.extern_items[1];
    assert_eq!(count.kind, SemanticSymbolKind::Value);
    assert_eq!(count.direction, ExternDirectionKind::Import);
    assert_eq!(count.symbol, "counter");
    assert!(count.mutable);

    let double = &model.extern_items[2];
    assert_eq!(double.kind, SemanticSymbolKind::Value);
    assert_eq!(double.direction, ExternDirectionKind::Export);
    assert_eq!(double.symbol, "double");
    assert!(!double.mutable);
}

#[test]
fn accepts_a_versioned_deterministic_model_from_shared_facts() {
    let model = checked_model(
        "type Point = { y: bool; x: i32; }\
         type Shape = | Empty | Circle { radius: f32 }\
         type Status = | Code = 66u8;",
        "export let read(move point: Point): i32 { return point.x; }",
    );
    assert!(model.diagnostics.is_empty(), "{:?}", model.diagnostics);
    assert_eq!(model.schema_version, "1.11.0");
    let modules: Vec<&str> = model.modules.iter().map(|m| m.module.as_str()).collect();
    // The prelude's schema and code, then types/main.srd and src/main.sr.
    assert_eq!(modules, ["core", "core", "main", "main"]);
    assert_eq!(
        model
            .types
            .iter()
            .filter(|ty| ty.r#type.module == "main")
            .map(|ty| ty.r#type.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Point", "Shape", "Status"]
    );
    assert!(model.types.iter().any(|ty| {
        ty.r#type.module == "builtin"
            && ty.r#type.name == "i32"
            && ty.kind == TypeDefinitionKind::Primitive
    }));

    let point = model
        .types
        .iter()
        .find(|ty| ty.r#type.name == "Point")
        .unwrap();
    assert_eq!(
        point
            .fields
            .iter()
            .map(|field| field.name.as_str())
            .collect::<Vec<_>>(),
        vec!["x", "y"]
    );
    let shape = model
        .types
        .iter()
        .find(|ty| ty.r#type.name == "Shape")
        .unwrap();
    assert_eq!(
        shape
            .variants
            .iter()
            .map(|variant| variant.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Circle", "Empty"]
    );
    assert_eq!(shape.variants[0].payload_kind, PayloadKind::Struct);
    assert_eq!(shape.variants[1].payload_kind, PayloadKind::Unit);
    // A numeric code needs a union whose variants carry no data, so the code
    // variant is in its own union.
    let status = model
        .types
        .iter()
        .find(|ty| ty.r#type.name == "Status")
        .unwrap();
    assert_eq!(status.variants[0].payload_kind, PayloadKind::Literal);
    assert_eq!(
        status.variants[0].literal_value,
        Some(LiteralValue::Integer {
            value: "66".to_owned(),
            suffix: Some("u8".to_owned()),
        })
    );

    let read = model
        .symbols
        .iter()
        .find(|symbol| symbol.symbol.name == "read")
        .unwrap();
    let signature = read.signature.as_ref().unwrap();
    assert_eq!(signature.parameters[0].name, "point");
    assert_eq!(signature.parameters[0].passing, PassingMode::Value);
    assert_eq!(read.ownership.result_mode, ResultMode::Owned);
    assert_eq!(read.effects.status, EffectStatus::Known);
    assert!(read.effects.names.is_empty());

    let first = model.to_json().unwrap();
    let second = model.to_json().unwrap();
    assert_eq!(first, second);
    assert_eq!(
        serde_json::from_str::<SemanticModel>(&first).unwrap(),
        model
    );
}

#[test]
fn accepts_deterministic_safety_facts_with_related_ranges() {
    let model = checked_model(
        "type Bin = { value: i32; }",
        "let consume(move value: Bin) { }\
         let main(move value: Bin) {\
             consume(move value);\
             consume(move value);\
         }",
    );
    let move_fact = model
        .safety_facts
        .iter()
        .find(|fact| fact.operation == crate::safety::SafetyOperation::Move)
        .expect("expected a move fact");
    assert!(move_fact
        .place
        .as_ref()
        .is_some_and(|place| place.root.is_local()));
    let first = model.to_json().unwrap();
    let second = model.to_json().unwrap();
    assert_eq!(first, second);
    assert_eq!(
        serde_json::from_str::<SemanticModel>(&first).unwrap(),
        model
    );
}

#[test]
fn accepts_valid_reference_returns_with_parameter_lifetimes() {
    let model = checked_model("", "let first(value: i32): View<i32> { return value; }");
    assert!(model.diagnostics.is_empty(), "{:?}", model.diagnostics);
    let fact = model
        .safety_facts
        .iter()
        .find(|fact| fact.operation == crate::safety::SafetyOperation::ReturnBorrow)
        .expect("expected a return-borrow fact");
    assert_eq!(fact.state, crate::safety::OwnershipState::BorrowedShared);
    assert_eq!(
        fact.lifetime,
        Some(crate::safety::LifetimeRegion::Parameter { index: 0 })
    );
    assert!(!fact.related.is_empty());
}

#[test]
fn accepts_unresolved_expression_types_without_guessing() {
    let model = checked_model("", "let main() { true + 1; }");
    assert!(!model.diagnostics.is_empty());
    assert!(model
        .expressions
        .iter()
        .any(|expression| expression.r#type.is_none()));
}

#[test]
fn rejects_unknown_fields_in_a_semantic_model() {
    let model = checked_model("", "let main() {}");
    let value = serde_json::to_value(model).unwrap();
    let mut unknown_root = value.clone();
    unknown_root
        .as_object_mut()
        .unwrap()
        .insert("unexpected".to_owned(), serde_json::Value::Null);
    assert!(serde_json::from_value::<SemanticModel>(unknown_root).is_err());

    let mut unknown_symbol = value;
    unknown_symbol["symbols"][0]
        .as_object_mut()
        .unwrap()
        .insert("unexpected".to_owned(), serde_json::Value::Null);
    assert!(serde_json::from_value::<SemanticModel>(unknown_symbol).is_err());
}

#[test]
fn accepts_method_signatures_from_imported_type_impls() {
    let project = Project {
        packages: Default::default(),
        prelude: Default::default(),
        manifest: None,
        root: PathBuf::new(),
        modules: vec![
            ModuleSource::new(
                "src/main.sr",
                "import geometry(Point);\
                 let read(move point: Point): i32 { return point.width(); }"
                    .to_owned(),
            )
            .unwrap(),
            ModuleSource::new(
                "src/geometry.sr",
                "impl Point = { let width(this) { return this.value; } }".to_owned(),
            )
            .unwrap(),
            ModuleSource::new(
                "types/geometry.srd",
                "type Point = { value: i32; }\
                 impl Point = { let width(this): i32; }"
                    .to_owned(),
            )
            .unwrap(),
        ],
    };
    let mut resolved = resolve_project(&project);
    assert!(
        resolved.diagnostics.is_empty(),
        "{:?}",
        resolved.diagnostics
    );
    let analysis = analyze(&mut resolved);
    assert!(
        analysis.diagnostics.is_empty(),
        "{:?}",
        analysis.diagnostics
    );
    let model = build_semantic_model(&resolved, analysis.checked());
    let method = model
        .symbols
        .iter()
        .find(|symbol| symbol.symbol.name == "Point.width")
        .unwrap();
    assert_eq!(
        method.signature.as_ref().unwrap().result,
        TypeExpr::Primitive {
            name: "i32".to_owned()
        }
    );
}

// Diagnostics, the semantic model and SAI
// (which serves the model) echo the same canonical types.
#[test]
fn accepts_the_same_canonical_types_in_diagnostics_and_the_semantic_model() {
    let (types, code) = (
        "type Pair<T> = { left: T; right: T; }\
         type Maybe<T> = | Some { value: T } | None;\
         @dyn trait Echo = { let echo(this): str; }\
         impl i32 = { when Echo; }",
        "impl i32 = { when Echo { let echo(this) { return \"n\"; } } }\
         let id<T>(move x: T): T { return x; }\
         let apply(f: dyn Fn(i32) -> i32, x: i32): i32 { return f(x); }\
         let count(n: usize): bool { let i = 0; return i < n; }\
         let main(): i32 {\
             let p = Pair { left: 'a'; right: 'b'; };\
             let m = Maybe.Some { value: 1u8 };\
             let b = Box.new(() => { return 1; });\
             let three = 3;\
             let s: View<dyn Echo> = three;\
             let mut four = 4;\
             let r: ViewMut<i32> = four;\
             let q = id(2.5);\
             let f = (y: i32) => { return y; };\
             let t = \"x\";\
             return apply(f, 1);\
         }",
    );
    let modules = vec![
        ModuleSource::new("types/main.srd", types.to_owned()).unwrap(),
        ModuleSource::new("src/main.sr", code.to_owned()).unwrap(),
    ];
    let project = Project {
        packages: Default::default(),
        prelude: Default::default(),
        manifest: None,
        root: PathBuf::new(),
        modules,
    };
    let mut resolved = resolve_project(&project);
    let analysis = analyze(&mut resolved);
    let model = build_semantic_model(&resolved, analysis.checked());
    assert!(model.diagnostics.is_empty(), "{:?}", model.diagnostics);
    let mut lambdas = Vec::new();
    for expression in analysis.types.written_expressions() {
        // A range inside an index has no type of its own (02 §07.03.02),
        // and the model gives an untyped expression none.
        if expression.ty == crate::typecheck::Type::Error {
            continue;
        }
        let text = crate::typecheck::display_type(&expression.ty);
        // A text piece of a literal with parts has the literal's range, as
        // the `String` it builds does (06 §15.09), so the model holds both
        // at one range.
        let at_range: Vec<&TypeExpr> = model
            .expressions
            .iter()
            .filter(|info| info.range == expression.range)
            .filter_map(|info| info.r#type.as_ref())
            .collect();
        let semantic = at_range
            .iter()
            .copied()
            .find(|ty| type_expr_text(ty) == text)
            .or(at_range.first().copied());
        assert_eq!(
            Some(&text),
            semantic.map(type_expr_text).as_ref(),
            "{expression:?}"
        );
        // The prelude's own lambdas are in its text, not in `code`.
        if let Some(TypeExpr::Closure { lambda, .. }) =
            semantic.filter(|_| expression.range.path == "src/main.sr")
        {
            lambdas.push(&code[lambda.start_byte as usize..lambda.end_byte as usize]);
        }
    }
    // Each closure names its own lambda: the boxed one, then `f`'s, which
    // the later use of `f` names too.
    assert_eq!(
        lambdas,
        [
            "() => { return 1; }",
            "(y: i32) => { return y; }",
            "(y: i32) => { return y; }",
        ],
        "{lambdas:?}"
    );
}

#[test]
fn accepts_known_effects_in_symbol_inspect_and_never_a_false_pure() {
    let model = checked_model(
        "type Journal = { fd: i32; } impl Journal = { let drop(mut this): unit; }",
        "let log(n: i32): i32 { print(\"log\"); return n; }\
         impl Journal = { let drop(mut this) { let n = log(this.fd); } }\
         let pure(n: i32): i32 { return n; }\
         let twice<T>(n: i32): i32 { return log(n); }\
         let consume<T>(move x: T): unit { }",
    );
    let effects = |name: &str| {
        let symbol = model
            .symbols
            .iter()
            .find(|symbol| symbol.symbol.name == name)
            .unwrap_or_else(|| panic!("no symbol {name}"));
        (symbol.effects.status, symbol.effects.names.clone())
    };
    assert_eq!(effects("log"), (EffectStatus::Known, vec!["io".to_owned()]));
    assert_eq!(effects("pure"), (EffectStatus::Known, Vec::new()));
    assert_eq!(
        effects("Journal.drop"),
        (EffectStatus::Known, vec!["io".to_owned()])
    );
    // A generic's set is computed from its body.
    assert_eq!(
        effects("twice"),
        (EffectStatus::Known, vec!["io".to_owned()])
    );
    // Dropping a `T` depends on the type passed for it: not "pure".
    assert_eq!(effects("consume"), (EffectStatus::Unknown, Vec::new()));
}

// `unwrap` reports the `panic` effect.
#[test]
fn accepts_the_panic_effect_of_unwrap_in_symbol_inspect() {
    let model = checked_model(
        "",
        "let get(o: Option<i32>): i32 { return Option.unwrap(o); }\
         let stop(): i32 { return panic(\"stop\"); }\
         let pure(n: i32): i32 { return n; }",
    );
    let effects = |name: &str| {
        let symbol = model
            .symbols
            .iter()
            .find(|symbol| symbol.symbol.name == name)
            .unwrap_or_else(|| panic!("no symbol {name}"));
        (symbol.effects.status, symbol.effects.names.clone())
    };
    let panic = (EffectStatus::Known, vec!["panic".to_owned()]);
    // Computed even when not declared (03 §09.03).
    assert_eq!(effects("get"), panic);
    assert_eq!(effects("stop"), panic);
    assert_eq!(effects("pure"), (EffectStatus::Known, Vec::new()));
}

// Dropping a `dyn` has the effects it states, so a function dropping one
// is never reported pure.
#[test]
fn accepts_the_drop_effects_of_a_dyn_in_symbol_inspect() {
    let model = checked_model(
        "@dyn trait Echo = { let echo(this): i32; }",
        "let take(move s: Box<dyn Echo @effects(io)>): unit { }",
    );
    let symbol = model
        .symbols
        .iter()
        .find(|symbol| symbol.symbol.name == "take")
        .expect("take");
    assert_eq!(
        (symbol.effects.status, symbol.effects.names.clone()),
        (EffectStatus::Known, vec!["io".to_owned()])
    );
}

// A caller dropping a `dyn` a generic made has
// the `dyn`'s stated drop effects, never a false "pure".
#[test]
fn accepts_the_drop_effects_of_a_dyn_a_generic_made_in_symbol_inspect() {
    let model = checked_model(
        "@dyn trait Echo = { let echo(this): i32; }\
         type Plain = { n: i32; } impl Plain = { when Echo; }",
        "impl Plain = { when Echo { let echo(this) { return this.n; } } }\
         let loud<T: Echo>(move x: T): Box<dyn Echo @effects(io)> { return Box.new(move x); }\
         let main(): unit { let s = loud(Plain { n: 1; }); }",
    );
    let symbol = model
        .symbols
        .iter()
        .find(|symbol| symbol.symbol.name == "main")
        .expect("main");
    assert_eq!(
        (symbol.effects.status, symbol.effects.names.clone()),
        (
            EffectStatus::Known,
            vec!["alloc".to_owned(), "io".to_owned()]
        )
    );
}
