use super::*;

#[test]
fn accepts_parsing_records_unions_impl_methods_and_functions() {
    let output = parse_files(
        "type Rectangle = { width: f32; height: f32; }\
         type Shape = | Circle { radius: f32 } | Rectangle | Triangle = 66 | Hexagon;",
        "impl Rectangle = {\
             let area(): f32 { return this.width * this.height; }\
         }\
         let getArea(rect: Rectangle): f32 { return rect.area(); }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    assert_eq!(output.module.declarations.len(), 4);
    let DeclarationKind::Type(shape) = &output.module.declarations[1].kind else {
        panic!("expected a type declaration");
    };
    let TypeDefinition::Union(variants) = &shape.definition else {
        panic!("expected a union");
    };
    assert_eq!(variants.len(), 4);
    assert_eq!(
        variants[2].constant,
        Some(Literal::Integer("66".to_owned()))
    );
    assert!(matches!(
        output.module.declarations[2].kind,
        DeclarationKind::Impl(_)
    ));
}
// `Fn(A) -> R` is a bound, in type parameters and
// `where` clauses; without `dyn` it is never a type.
#[test]
fn accepts_fn_bounds_in_type_parameters_and_where_clauses() {
    let output = parse_code(
        "let apply<F: Fn(i32, bool) -> i32 + Copy>(f: F): i32 { return f(1, true); }\
         let twice<G>(g: G): i32 where G: Fn(i32) -> i32 { return g(1); }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let bounds: Vec<String> = output
        .module
        .declarations
        .iter()
        .filter_map(|declaration| match &declaration.kind {
            DeclarationKind::Function(function) => Some(function),
            _ => None,
        })
        .flat_map(|function| {
            function
                .type_parameters
                .iter()
                .flat_map(|parameter| parameter.bounds.iter())
                .chain(function.where_clause.iter().flat_map(|p| p.bounds.iter()))
        })
        .map(|bound| bound.written())
        .collect();
    assert_eq!(
        bounds,
        ["Fn(i32, bool) -> i32", "Copy", "Fn(i32) -> i32"],
        "{bounds:?}"
    );
}

#[test]
fn rejects_fn_without_dyn_as_a_type() {
    let output = parse_code("let call(f: Fn(i32) -> i32) { }");
    let codes: Vec<&str> = output
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(codes, ["P0001"], "{:?}", output.diagnostics);
}
#[test]
fn rejects_each_removed_reference_form_as_a_syntax_error() {
    let output = parse_code(
        "let borrow(value: &i32, nested: &&i32) {\
             let ref shared = value;\
             let mut local: i32 = 1;\
             let ref mut exclusive = local;\
             let copied = &local;\
             let changed = &mut local;\
             let result = *value;\
         }",
    );
    // No removed reference form is in the grammar (02 §06.01.06
    // "Modes"): each is P0001, and parsing goes on after it.
    let found: Vec<(&str, &str)> = output
        .diagnostics
        .iter()
        .map(|diagnostic| {
            let found = diagnostic
                .message
                .rsplit("found ")
                .next()
                .unwrap_or_default();
            (diagnostic.code.as_str(), found)
        })
        .collect();
    assert_eq!(
        found,
        [
            ("P0001", "`&`"),
            ("P0001", "`&`"),
            ("P0001", "`ref`"),
            ("P0001", "`ref`"),
            ("P0001", "`&`"),
            ("P0001", "`&`"),
            ("P0001", "`*`"),
        ],
        "{:?}",
        output.diagnostics
    );
}
// 06 §15.16: `export` on a `.srd` declaration is P0007, with the proven
// repair that deletes the word; the declaration stays.
#[test]
fn rejects_export_on_a_schema_declaration() {
    for (text, kind) in [
        ("export type P = { x: i32; }", "type"),
        ("export table T { x: i32; }", "table"),
        ("export trait Area = { let area(this): f32; }", "trait"),
    ] {
        let source = SourceFile::new("main.srd", text).unwrap();
        let output = parse(&source);
        let found: Vec<_> = output
            .diagnostics
            .iter()
            .map(|d| (d.code.as_str(), d.message.as_str()))
            .collect();
        assert_eq!(
            found,
            [(
                "P0007",
                format!("`export` is not allowed on {kind} declarations").as_str()
            )],
            "{text}"
        );
        let repair = &output.diagnostics[0].repairs[0];
        assert_eq!(
            (
                repair.edits[0].range.start_byte,
                repair.edits[0].range.end_byte
            ),
            (0, 7),
            "the repair deletes `export ` {repair:?}"
        );
        assert_eq!(
            output.module.declarations.len(),
            1,
            "{text} keeps its declaration"
        );
    }
}
// Forbid export on import/extern/impl declarations
#[test]
fn rejects_export_on_import_declaration() {
    let source = SourceFile::new("test.sr", "export import foo(x);").unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.iter().any(|d| d.code == "P0007"),
        "should reject export on import; got {:?}",
        output.diagnostics
    );
    // The declaration should be dropped, so no import in AST
    let imports: Vec<_> = output
        .module
        .declarations
        .iter()
        .filter(|d| matches!(d.kind, DeclarationKind::Import(_)))
        .collect();
    assert!(imports.is_empty(), "import should be dropped from AST");
}
#[test]
fn rejects_export_on_extern_declaration() {
    let source = SourceFile::new("test.sr", "export extern \"C\" { import foo(): i32; }").unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.iter().any(|d| d.code == "P0007"),
        "should reject export on extern; got {:?}",
        output.diagnostics
    );
    let externs: Vec<_> = output
        .module
        .declarations
        .iter()
        .filter(|d| matches!(d.kind, DeclarationKind::Extern(_)))
        .collect();
    assert!(externs.is_empty(), "extern should be dropped from AST");
}
#[test]
fn rejects_export_on_impl_declaration() {
    let source = SourceFile::new(
        "test.sr",
        "export impl Vec = { let push(value: i32) { let _ = value; } }",
    )
    .unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.iter().any(|d| d.code == "P0007"),
        "should reject export on impl; got {:?}",
        output.diagnostics
    );
    let impls: Vec<_> = output
        .module
        .declarations
        .iter()
        .filter(|d| matches!(d.kind, DeclarationKind::Impl(_)))
        .collect();
    assert!(impls.is_empty(), "impl should be dropped from AST");
}
#[test]
fn rejects_self_as_type_definition_name() {
    let source = SourceFile::new("test.srd", "type Self = { x: i32; };").unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.iter().any(|d| d.code == "P0013"),
        "should reject Self as type name; got {:?}",
        output.diagnostics
    );
}
#[test]
fn rejects_pub_as_parameter_name() {
    let source = SourceFile::new("test.sr", "let foo(pub: i32): i32 { return pub; };").unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.iter().any(|d| d.code == "P0013"),
        "should reject pub as param name; got {:?}",
        output.diagnostics
    );
}
#[test]
fn rejects_this_as_field_name() {
    let source = SourceFile::new("test.srd", "type Foo = { this: i32; }").unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.iter().any(|d| d.code == "P0013"),
        "should reject this as field name; got {:?}",
        output.diagnostics
    );
}
#[test]
fn accepts_parsing_schema_types_in_srd_files() {
    let source = SourceFile::new(
        "test.srd",
        "type schema Color = { r: f32; g: f32; b: f32; }",
    )
    .unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.is_empty(),
        "should accept schema; got {:?}",
        output.diagnostics
    );
}
#[test]
fn accepts_parsing_this_as_param_name() {
    let source = SourceFile::new("test.sr", "let foo(this: i32): i32 { return this; }").unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.is_empty(),
        "should accept this as param; got {:?}",
        output.diagnostics
    );
}
#[test]
fn rejects_self_as_type_name() {
    let source = SourceFile::new("test.sr", "struct Self {}").unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.iter().any(|d| d.code == "P0001"),
        "should reject Self as type name; got {:?}",
        output.diagnostics
    );
}
#[test]
fn accepts_parsing_compound_assignments() {
    // Test +=
    let source = SourceFile::new(
        "test.sr",
        "let inc(): i32 { let x: i32 = 1; x += 2; return x; }",
    )
    .unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.is_empty(),
        "should accept +=; got {:?}",
        output.diagnostics
    );
    // Test -=
    let source = SourceFile::new(
        "test.sr",
        "let dec(): i32 { let x: i32 = 1; x -= 2; return x; }",
    )
    .unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.is_empty(),
        "should accept -=; got {:?}",
        output.diagnostics
    );
    // Test *=
    let source = SourceFile::new(
        "test.sr",
        "let mul(): i32 { let x: i32 = 1; x *= 2; return x; }",
    )
    .unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.is_empty(),
        "should accept *=; got {:?}",
        output.diagnostics
    );
    // Test /=
    let source = SourceFile::new(
        "test.sr",
        "let div(): i32 { let x: i32 = 4; x /= 2; return x; }",
    )
    .unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.is_empty(),
        "should accept /=; got {:?}",
        output.diagnostics
    );
    // Test %=
    let source = SourceFile::new(
        "test.sr",
        "let rem(): i32 { let x: i32 = 5; x %= 2; return x; }",
    )
    .unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.is_empty(),
        "should accept %=; got {:?}",
        output.diagnostics
    );
}
#[test]
fn accepts_parsing_field_compound_assignment() {
    // Field compound assignment (parsing only, type checking is done separately)
    let source = SourceFile::new(
        "test.sr",
        "let inc(foo: i32): i32 { foo += 1; return foo; }",
    )
    .unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.is_empty(),
        "should accept field compound assignment; got {:?}",
        output.diagnostics
    );
}
#[test]
fn accepts_record_update_must_be_trailing() {
    let output = parse_files(
        "type P = { x: i32; y: i32; }",
        "let set(value: i32, base: P): P {\
            return P { x: value; ...base; };\
         }",
    );
    assert!(
        output.diagnostics.is_empty(),
        "trailing spread should be accepted; got {:?}",
        output.diagnostics
    );
}
#[test]
fn rejects_record_update_must_be_last_entry() {
    let output = parse_files(
        "type P = { x: i32; y: i32; }",
        "let base = P { x: 1; y: 2; };\
         let update = P { ...base; x: 3; };",
    );
    let errors: Vec<_> = output
        .diagnostics
        .iter()
        .filter(|d| d.code == "P0020" && d.message.contains("last entry"))
        .collect();
    assert_eq!(
        errors.len(),
        1,
        "should reject spread not at end; got {:?}",
        output.diagnostics
    );
}
#[test]
fn rejects_record_duplicate_spread() {
    let output = parse_files(
        "type P = { x: i32; y: i32; }",
        "let base = P { x: 1; y: 2; };\
         let update = P { ...base ...base; };",
    );
    let errors: Vec<_> = output
        .diagnostics
        .iter()
        .filter(|d| d.code == "P0019" && d.message.contains("duplicate"))
        .collect();
    assert_eq!(
        errors.len(),
        1,
        "should reject duplicate spread; got {:?}",
        output.diagnostics
    );
}
#[test]
fn accepts_record_expression_with_only_explicit_fields() {
    let output = parse_code("let main() { let point = P { x: 1; y: 2; }; }");
    assert!(
        output.diagnostics.is_empty(),
        "record without spread should be accepted; got {:?}",
        output.diagnostics
    );
}

// Every expression, type, parameter, binding and pattern has
// its own node id, unique within the module.
#[test]
fn accepts_assigning_a_unique_node_id_to_every_node() {
    let source = SourceFile::new(
        "test.sr",
        "let area(s: Shape, n: i32): i32 {\
             let doubled = n + n;\
             return match (s) { Circle { radius } => { radius * doubled } Square => { doubled } };\
         }",
    )
    .unwrap();
    let output = parse(&source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let ids = node_ids(&output.module);
    let unique: std::collections::BTreeSet<_> = ids.iter().copied().collect();
    assert!(ids.len() > 10, "expected many nodes, got {ids:?}");
    assert_eq!(ids.len(), unique.len(), "duplicate node ids: {ids:?}");
    assert!(
        ids.iter().all(|id| id.0 < output.module.node_count),
        "node_count {} must bound every id {ids:?}",
        output.module.node_count
    );
}

// `Variant { ... }` is a variant pattern with a record
// payload, and every pattern carries its span.
#[test]
fn accepts_parsing_a_variant_record_pattern_as_one_variant_node() {
    let text = "let f(s: Shape): i32 { return match (s) { Circle { radius } => { radius } }; }";
    let source = SourceFile::new("test.sr", text).unwrap();
    let output = parse(&source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let arm = &first_match(&output.module).1[0];
    let PatternKind::Variant {
        path,
        payload: VariantPayload::Record(fields),
    } = &arm.pattern.kind
    else {
        panic!("expected a variant pattern, got {:?}", arm.pattern);
    };
    assert_eq!(path, &["Circle"]);
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].name, "radius");
    assert_eq!(
        source.slice(arm.pattern.span),
        Some("Circle { radius }"),
        "pattern span"
    );
    assert_eq!(source.slice(fields[0].span), Some("radius"));
}

/// Every node id in the module, in visit order.
fn node_ids(module: &Module) -> Vec<NodeId> {
    let mut ids = Vec::new();
    for declaration in &module.declarations {
        if let DeclarationKind::Function(function) = &declaration.kind {
            function_ids(function, &mut ids);
        }
    }
    ids
}

fn function_ids(function: &Function, ids: &mut Vec<NodeId>) {
    ids.push(function.id);
    for parameter in &function.parameters {
        ids.push(parameter.id);
        if let Some(ty) = &parameter.ty {
            ids.push(ty.id);
        }
    }
    if let Some(result) = &function.result {
        ids.push(result.id);
    }
    if let Some(body) = &function.body {
        block_ids(body, ids);
    }
}

fn block_ids(block: &Block, ids: &mut Vec<NodeId>) {
    for statement in &block.statements {
        match statement {
            Statement::Binding(binding) => {
                ids.push(binding.id);
                expression_ids(&binding.value, ids);
            }
            Statement::Return {
                value: Some(value), ..
            } => expression_ids(value, ids),
            Statement::Expression { expression, .. } => expression_ids(expression, ids),
            _ => {}
        }
    }
    if let Some(tail) = &block.tail {
        expression_ids(tail, ids);
    }
}

fn expression_ids(expression: &Expression, ids: &mut Vec<NodeId>) {
    ids.push(expression.id);
    match &expression.kind {
        ExpressionKind::Binary { left, right, .. } => {
            expression_ids(left, ids);
            expression_ids(right, ids);
        }
        ExpressionKind::Match { scrutinee, arms } => {
            expression_ids(scrutinee, ids);
            for arm in arms {
                pattern_ids(&arm.pattern, ids);
                block_ids(&arm.block, ids);
            }
        }
        _ => {}
    }
}

fn pattern_ids(pattern: &Pattern, ids: &mut Vec<NodeId>) {
    ids.push(pattern.id);
    match &pattern.kind {
        PatternKind::Variant {
            payload: VariantPayload::Record(fields),
            ..
        }
        | PatternKind::Record(fields) => {
            for field in fields {
                ids.push(field.id);
                if let Some(inner) = &field.pattern {
                    pattern_ids(inner, ids);
                }
            }
        }
        PatternKind::Variant {
            payload: VariantPayload::Binding(_, id, _),
            ..
        } => ids.push(*id),
        PatternKind::Tuple(elements) => {
            for element in elements {
                pattern_ids(element, ids);
            }
        }
        PatternKind::Move(inner) | PatternKind::Copy(inner) => pattern_ids(inner, ids),
        _ => {}
    }
}

// Literal, tuple and anonymous record patterns.
#[test]
fn accepts_parsing_literal_tuple_and_anonymous_record_patterns() {
    let (patterns, diagnostics) = arm_patterns(
        "let f(s: Shape): i32 { return match (s) { 42 => { 1 } (a, b) => { 2 } { side } => { 3 } }; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert!(matches!(patterns[0].kind, PatternKind::Literal(Literal::Integer(ref v)) if v == "42"));
    let PatternKind::Tuple(elements) = &patterns[1].kind else {
        panic!("expected a tuple, got {:?}", patterns[1]);
    };
    assert!(elements
        .iter()
        .all(|element| matches!(element.kind, PatternKind::Binding { .. })));
    assert!(matches!(&patterns[2].kind, PatternKind::Record(fields) if fields[0].name == "side"));
}

// A keyword used as a name gets a clear error.
#[test]
fn rejects_a_keyword_as_a_function_name() {
    let output = parse_code("let table(): i32 { return 0; };");
    assert!(
        output.diagnostics.iter().any(|d| d.code == "P0013"
            && d.rule == "syntax.reserved_word"
            && d.message.contains("`table`")),
        "{:?}",
        output.diagnostics
    );
}

// A result has no `from` clause: what a view views is inferred from the
// body (02 §06.01.01 rule 1).
#[test]
fn rejects_a_from_clause_on_a_function_result() {
    let source = "let f(a: i32, b: i32): View<i32> from a, b { return a; }";
    let output = parse_code(source);
    let [diagnostic] = &output.diagnostics[..] else {
        panic!("{:?}", output.diagnostics);
    };
    assert!(
        diagnostic.code == "P0001" && diagnostic.message.ends_with("found `from`"),
        "{diagnostic:?}"
    );
    assert!(diagnostic.repairs.is_empty(), "{diagnostic:?}");
}

// Constructs introduced by the new keywords are not built
// yet, so they get P0002 instead of a generic parse error.
#[test]
fn rejects_unbuilt_keyword_constructs() {
    let source = "const LIMIT: i32 = 1;";
    let output = parse_code(source);
    assert!(
        output.diagnostics.iter().any(|d| d.code == "P0002"),
        "{source}: {:?}",
        output.diagnostics
    );
}

// `@effects(...)` on a function, an `.srd` method
// signature and an extern item (03 §09.03).
#[test]
fn accepts_effects_on_functions_methods_and_extern_items() {
    let mut declarations = Vec::new();
    for (path, text) in [
        (
            "test.srd",
            "type Logger = { level: i32; }\
             impl Logger = { @effects(io, unsafe) let write(this): unit; }",
        ),
        (
            "test.sr",
            "extern \"C\" { @effects(io) import let puts(n: i32): i32; }\
             @effects(alloc, io) export let log(n: i32) { }",
        ),
    ] {
        let output = parse(&SourceFile::new(path, text).unwrap());
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        declarations.extend(output.module.declarations);
    }
    let mut found = Vec::new();
    for declaration in &declarations {
        match &declaration.kind {
            DeclarationKind::Function(function) => found.push(function.effects.clone()),
            DeclarationKind::Impl(implementation) => found.extend(
                implementation
                    .methods
                    .iter()
                    .map(|method| method.effects.clone()),
            ),
            DeclarationKind::Extern(block) => {
                for item in &block.items {
                    if let ExternItem::Function(function) = item {
                        found.push(function.effects.clone());
                    }
                }
            }
            _ => {}
        }
    }
    let names: Vec<Option<Vec<String>>> = found
        .into_iter()
        .map(|effects| effects.map(|effects| effects.set.names()))
        .collect();
    assert_eq!(
        names,
        [
            Some(vec!["io".to_owned(), "unsafe".to_owned()]),
            Some(vec!["io".to_owned()]),
            Some(vec!["alloc".to_owned(), "io".to_owned()]),
        ],
        "{names:?}"
    );
}

// `&dyn Fn(A) -> R @effects(...)` is a type.
#[test]
fn accepts_dyn_fn_types_with_effects() {
    let output = parse_code(
        "let apply(f: dyn Fn(i32, bool) -> i32 @effects(io, alloc), mut g: dyn Fn() -> bool): i32 { return f(1, g()); }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function: {:?}", output.module.declarations);
    };
    let first = function.parameters[0].ty.as_ref().expect("annotated");
    assert!(first.references.is_empty(), "a read parameter {first:?}");
    let callable = first.callable.as_ref().expect("a callable type");
    assert_eq!(callable.parameters.len(), 2, "{callable:?}");
    assert_eq!(callable.result.path, ["i32"], "{callable:?}");
    assert_eq!(callable.effects.names(), ["alloc", "io"], "{callable:?}");
    let second = function.parameters[1].ty.as_ref().expect("annotated");
    assert_eq!(second.references, [ReferenceKind::Mutable], "{second:?}");
    let callable = second.callable.as_ref().expect("a callable type");
    assert!(
        callable.parameters.is_empty() && callable.effects.is_empty(),
        "{callable:?}"
    );
}

#[test]
fn rejects_a_dyn_fn_type_with_another_attribute_or_no_result() {
    for source in [
        "let apply(f: &dyn Fn(i32) -> i32 @pure) { }",
        "let apply(f: &dyn Fn(i32)) { }",
        "let apply(f: &dyn Fn(i32 +, i32) -> i32, x: i32) { }",
        "let apply(f: &dyn Fn(i32) -> i32 @effects(io +, alloc), x: i32) { }",
    ] {
        let output = parse_code(source);
        let codes: Vec<&str> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["P0001"], "{source}: {:?}", output.diagnostics);
    }
}

// `+ Send + Sync` after a `dyn` type (03 §10.01): a `+` there always
// extends the `dyn` type, a `dyn Fn`'s after its result.
#[test]
fn accepts_dyn_types_stating_capabilities() {
    let output = parse_code(
        "let apply(f: dyn Fn(i32) -> i32 + Send @effects(io), s: dyn Show + Sync + Send): unit { }\
         let make(): Box<dyn Fn() -> i32 + Send> { }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function: {:?}", output.module.declarations);
    };
    let first = function.parameters[0].ty.as_ref().expect("annotated");
    let callable = first.callable.as_ref().expect("a callable type");
    assert_eq!(callable.result.path, ["i32"], "{callable:?}");
    assert_eq!(callable.effects.names(), ["io"], "{callable:?}");
    assert_eq!(first.capabilities.names(), ["Send"], "{first:?}");
    let second = function.parameters[1].ty.as_ref().expect("annotated");
    assert_eq!(second.capabilities.names(), ["Send", "Sync"], "{second:?}");
    assert_eq!(second.written(), "dyn Show + Send + Sync", "{second:?}");
    let DeclarationKind::Function(make) = &output.module.declarations[1].kind else {
        panic!("expected a function: {:?}", output.module.declarations);
    };
    let result = make.result.as_ref().expect("a result type");
    assert_eq!(
        result.arguments[0].capabilities.names(),
        ["Send"],
        "{result:?}"
    );
}

#[test]
fn rejects_a_name_after_plus_in_a_dyn_type_that_is_not_a_capability() {
    for source in [
        "let apply(f: dyn Fn() -> i32 + Copy): unit { }",
        "let apply(s: dyn Show + Ord<i32>): unit { }",
    ] {
        let output = parse_code(source);
        let codes: Vec<&str> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["P0022"], "{source}: {:?}", output.diagnostics);
    }
}

// Type parameters, generic arguments, `where` and the
// turbofish.
#[test]
fn accepts_type_parameters_with_bounds_and_defaults() {
    let output = parse_schema(
        "type Pair<T: Copy + Ord, U = i32> = { first: T; second: U; }\
         type Maybe<T> = | Some { value: T } | Nothing;",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Type(pair) = &output.module.declarations[0].kind else {
        panic!("expected a type: {:?}", output.module.declarations);
    };
    let names: Vec<&str> = pair
        .type_parameters
        .iter()
        .map(|parameter| parameter.name.as_str())
        .collect();
    assert_eq!(names, ["T", "U"], "{pair:?}");
    let bounds: Vec<&str> = pair.type_parameters[0]
        .bounds
        .iter()
        .map(|bound| bound.path[0].as_str())
        .collect();
    assert_eq!(bounds, ["Copy", "Ord"], "{pair:?}");
    let default = pair.type_parameters[1].default.as_ref().expect("a default");
    assert_eq!(default.path, ["i32"], "{default:?}");
    let DeclarationKind::Type(maybe) = &output.module.declarations[1].kind else {
        panic!("expected a type: {:?}", output.module.declarations);
    };
    assert_eq!(maybe.type_parameters.len(), 1, "{maybe:?}");
}

#[test]
fn accepts_generic_functions_with_where_clauses() {
    let output = parse_code(
        "let larger<T: Ord, U>(a: T, b: T, extra: U): T where T: Copy, U: Copy + Ord { return a; }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function: {:?}", output.module.declarations);
    };
    assert_eq!(function.type_parameters.len(), 2, "{function:?}");
    let predicates: Vec<(&str, usize)> = function
        .where_clause
        .iter()
        .map(|predicate| (predicate.ty.path[0].as_str(), predicate.bounds.len()))
        .collect();
    assert_eq!(predicates, [("T", 1), ("U", 2)], "{function:?}");
    assert!(function.body.is_some(), "{function:?}");
}

#[test]
fn accepts_generic_arguments_in_type_expressions() {
    let output = parse_code(
        "let take(x: Pair<Option<i32>, ViewMut<u8>>, y: Box<dyn Fn(i32) -> i32>, z: Unit<>) { }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function: {:?}", output.module.declarations);
    };
    let first = function.parameters[0].ty.as_ref().expect("annotated");
    assert_eq!(first.path, ["Pair"], "{first:?}");
    assert_eq!(first.arguments.len(), 2, "{first:?}");
    assert_eq!(first.arguments[0].path, ["Option"], "{first:?}");
    assert_eq!(first.arguments[0].arguments[0].path, ["i32"], "{first:?}");
    assert_eq!(
        first.arguments[1].references,
        [ReferenceKind::Mutable],
        "{first:?}"
    );
    let second = function.parameters[1].ty.as_ref().expect("annotated");
    assert!(second.arguments[0].callable.is_some(), "{second:?}");
    let third = function.parameters[2].ty.as_ref().expect("annotated");
    assert!(third.arguments.is_empty(), "{third:?}");
}

// `Array<i32, 4>` takes a constant argument (02 §07.03).
#[test]
fn accepts_a_constant_type_argument() {
    let output = parse_code("let take(x: Array<i32, 4>) { }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function");
    };
    let ty = function.parameters[0].ty.as_ref().expect("a written type");
    assert_eq!(ty.arguments[1].constant, Some(4), "{ty:?}");
    assert_eq!(ty.written(), "Array<i32, 4>");
}

// A bound pins an associated type.
#[test]
fn accepts_associated_type_arguments_in_a_bound() {
    let output =
        parse_code("let first<S: Sequence<Item = E>, E>(mut s: S): Option<E> { return s.next(); }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function");
    };
    let bound = &function.type_parameters[0].bounds[0];
    assert_eq!(bound.path, ["Sequence"]);
    assert!(bound.arguments.is_empty(), "{bound:?}");
    assert_eq!(bound.associated[0].name, "Item");
    assert_eq!(bound.associated[0].ty.path, ["E"]);
    assert_eq!(bound.written(), "Sequence<Item = E>");
}

// `>=` right after type arguments is `>` then `=`: `Option<i32>= …`.
#[test]
fn accepts_a_closing_angle_written_against_an_equals_sign() {
    for text in [
        "let main() { let x: Option<i32>= Option.None; }",
        "let main() { let x: Pair<i32, Option<i32>>= make(); }",
    ] {
        let output = parse_code(text);
        assert!(
            output.diagnostics.is_empty(),
            "{text}: {:?}",
            output.diagnostics
        );
    }
    let output = parse_schema("type Holder<T>= { item: T; }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
}

// `trait` declarations and `impl Trait for Type`.
#[test]
fn accepts_trait_declarations_with_methods_associated_types_and_parameters() {
    let output = parse_schema(
        "@dyn trait Shape2d = { let area(this): f32; }\
         trait Stream = { type Item; type Key: Copy + Ord; let next(mut this): Option<Self.Item>; }\
         trait From<T> = { let make(value: T): Self; }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let traits: Vec<&TraitDeclaration> = output
        .module
        .declarations
        .iter()
        .filter_map(|declaration| match &declaration.kind {
            DeclarationKind::Trait(declaration) => Some(declaration),
            _ => None,
        })
        .collect();
    assert_eq!(traits.len(), 3, "{:?}", output.module.declarations);
    assert_eq!(output.module.declarations[0].attributes[0].name, "dyn");
    assert_eq!(traits[0].name, "Shape2d");
    assert_eq!(traits[0].methods.len(), 1);
    let names: Vec<&str> = traits[1]
        .associated_types
        .iter()
        .map(|associated| associated.name.as_str())
        .collect();
    assert_eq!(names, ["Item", "Key"], "{:?}", traits[1]);
    assert_eq!(traits[1].associated_types[1].bounds.len(), 2);
    assert_eq!(traits[1].methods[0].name, "next");
    assert_eq!(traits[2].type_parameters[0].name, "T");
}

#[test]
fn accepts_impl_trait_for_type_with_associated_types() {
    let output = parse_schema(
        "impl Counter = { when Sequence { type Item = i32; let next(mut this): Option<Self.Item>; } }\
         impl Meters = { when From<i32> { let make(value: i32): Self; } }\
         impl Vec2 = { when Copy; }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let impls: Vec<&ImplDeclaration> = output
        .module
        .declarations
        .iter()
        .filter_map(|declaration| match &declaration.kind {
            DeclarationKind::Impl(implementation) if implementation.section => Some(implementation),
            _ => None,
        })
        .collect();
    let traits: Vec<Vec<String>> = impls
        .iter()
        .map(|implementation| implementation.trait_ref.as_ref().unwrap().path.clone())
        .collect();
    assert_eq!(traits, [["Sequence"], ["From"], ["Copy"]]);
    assert_eq!(impls[0].target.path, ["Counter"]);
    assert_eq!(impls[0].associated_types[0].name, "Item");
    assert_eq!(impls[0].associated_types[0].ty.path, ["i32"]);
    assert_eq!(impls[1].trait_ref.as_ref().unwrap().arguments.len(), 1);
    assert!(impls[2].methods.is_empty());

    let output = parse_code("impl Circle = { when Shape2d { let area(this) { return 1.0; } } }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
}

#[test]
fn rejects_a_trait_declaration_or_associated_type_in_a_code_module() {
    for text in [
        "trait Shape2d = { let area(this): f32; }",
        "impl Counter = { when Sequence { type Item = i32; } }",
    ] {
        let output = parse(&SourceFile::new("test.sr", text).unwrap());
        let codes: Vec<_> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["P0003"], "{text}: {:?}", output.diagnostics);
    }
}

// `dyn Trait<A, Item = T>` is a type.
#[test]
fn accepts_dyn_trait_types_with_arguments_and_associated_types() {
    let output = parse_code(
        "let f(a: dyn Shape2d, mut b: dyn Sequence<Item = f32>, c: Box<dyn From<i32>>) { }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("{:?}", output.module.declarations);
    };
    let written: Vec<String> = function
        .parameters
        .iter()
        .map(|parameter| parameter.ty.as_ref().expect("typed").written())
        .collect();
    assert_eq!(
        written,
        [
            "dyn Shape2d",
            "&mut dyn Sequence<Item = f32>",
            "Box<dyn From<i32>>"
        ],
        "{function:?}"
    );
    let first = function.parameters[0].ty.as_ref().expect("typed");
    assert!(first.dynamic && first.callable.is_none(), "{first:?}");
}

// Tuple types, tuple expressions and `let (a, b) = …`.
#[test]
fn accepts_parsing_tuple_types_expressions_and_destructuring() {
    let output = parse_code(
        "let f(p: (i32, View<bool>)): (i32, (u8, u8)) { let (a, (b, _)) = (1, (2, 3)); let t = (a, b); return (1, (2, 3)); }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected function declaration");
    };
    let parameter = function.parameters[0].ty.as_ref().unwrap();
    assert!(
        parameter.tuple && parameter.arguments.len() == 2,
        "{parameter:?}"
    );
    assert_eq!(
        parameter.written(),
        "(i32, &bool)",
        "`View<bool>` is `&bool`"
    );
    assert_eq!(
        function.result.as_ref().unwrap().written(),
        "(i32, (u8, u8))"
    );
    let statements = &function.body.as_ref().unwrap().statements;
    let Statement::Destructure { pattern, value, .. } = &statements[0] else {
        panic!("expected a destructuring let, got {:?}", statements[0]);
    };
    assert!(matches!(&pattern.kind, PatternKind::Tuple(elements) if elements.len() == 2));
    assert!(matches!(&value.kind, ExpressionKind::Tuple(elements) if elements.len() == 2));
    let Statement::Binding(t) = &statements[1] else {
        panic!("expected a binding");
    };
    assert!(matches!(&t.value.kind, ExpressionKind::Tuple(elements) if elements.len() == 2));
}

// A parenthesized expression is not a tuple; a tuple type has two or more
// elements, and a `let` pattern only names, ignores or nests tuples.
#[test]
fn rejects_a_one_element_tuple_type_and_a_refutable_let_pattern() {
    let output = parse_code("let f(): i32 { let x = (1); return x; }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    for (source, code) in [
        ("let f(p: (i32)) { }", "P0014"),
        ("let f(): (i32,) { }", "P0014"),
        ("let f() { let (a) = 1; }", "P0017"),
        ("let f() { let (a, Some b) = (1, 2); }", "P0015"),
    ] {
        let output = parse_code(source);
        assert!(
            output.diagnostics.iter().any(|d| d.code == code),
            "{source} {:?}",
            output.diagnostics
        );
    }
}

// `table Player { … };` declares the row record `Player`,
// `@sorted(column, …)` names the key columns, each with the span of its
// name, beside `@handles` (02 §07.02.06).
#[test]
fn accepts_a_sorted_table_declaration() {
    let text = "@handles @sorted(market, seller) table Offer { market: u32; seller: u32; }";
    let output = parse_schema(text);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Type(offer) = &output.module.declarations[0].kind else {
        panic!("expected a type declaration");
    };
    let options = offer.table.as_ref().expect("a table declaration");
    assert!(options.handles, "@handles kept {options:?}");
    let columns: Vec<(&str, &str)> = options
        .sorted
        .iter()
        .map(|column| {
            let span = column.span.start as usize..column.span.end as usize;
            (column.name.as_str(), &text[span])
        })
        .collect();
    assert_eq!(columns, [("market", "market"), ("seller", "seller")]);
    let span = options.sorted_span.expect("the attribute's span");
    assert_eq!(
        &text[span.start as usize..span.end as usize],
        "@sorted(market, seller)"
    );
}

// with `@handles` before it and `@flatten` on a field (02 §07.01).
#[test]
fn accepts_a_table_declaration_with_handles_and_flatten() {
    let output = parse_schema(
        "type Vec2 = { x: f32; y: f32; }\
         @handles table Player { id: u32; @flatten position: Vec2; pub health: f32; }\
         table Plain { a: i32; }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Type(player) = &output.module.declarations[1].kind else {
        panic!("expected a type declaration");
    };
    assert_eq!(player.name, "Player");
    assert_eq!(
        player.table,
        Some(TableOptions {
            handles: true,
            ..TableOptions::default()
        })
    );
    let TypeDefinition::Record(fields) = &player.definition else {
        panic!("expected a record, got {:?}", player.definition);
    };
    let flattened: Vec<(&str, bool, bool)> = fields
        .iter()
        .map(|field| (field.name.as_str(), field.flatten, field.is_pub))
        .collect();
    assert_eq!(
        flattened,
        [
            ("id", false, false),
            ("position", true, false),
            ("health", false, true)
        ]
    );
    let DeclarationKind::Type(plain) = &output.module.declarations[2].kind else {
        panic!("expected a type declaration");
    };
    assert_eq!(plain.table, Some(TableOptions::default()));
    let DeclarationKind::Type(vec2) = &output.module.declarations[0].kind else {
        panic!("expected a type declaration");
    };
    assert_eq!(vec2.table, None);
}

fn impls(output: &crate::parser::ParseOutput) -> Vec<&ImplDeclaration> {
    output
        .module
        .declarations
        .iter()
        .filter_map(|declaration| match &declaration.kind {
            DeclarationKind::Impl(implementation) => Some(implementation),
            _ => None,
        })
        .collect()
}

#[test]
fn accepts_when_sections_as_trait_impls_of_the_block_type() {
    // 01 §05.04: each section is the type's impl of its trait.
    let text = "impl Fraction = {\
         let whole(n: i64): Fraction;\
         when Ord;\
         when Add<i64> { type Output = Option<Fraction>; }\
         when Show { let show(this, mut out: String): unit; }\
       }";
    let output = parse_schema(text);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let impls = impls(&output);
    assert_eq!(impls.len(), 4, "the block and three sections {impls:?}");
    assert!(
        impls[0].trait_ref.is_none() && !impls[0].section,
        "the block"
    );
    assert_eq!(impls[0].methods.len(), 1, "its own method only");
    let traits: Vec<&str> = impls[1..]
        .iter()
        .map(|implementation| implementation.trait_ref.as_ref().unwrap().path[0].as_str())
        .collect();
    assert_eq!(traits, ["Ord", "Add", "Show"]);
    for section in &impls[1..] {
        assert!(section.section, "marked as a section {section:?}");
        assert_eq!(section.target.path, ["Fraction"]);
        assert_ne!(section.target.id, impls[0].target.id, "its own node");
        assert_eq!(
            section.target.span, impls[0].target.span,
            "the written target"
        );
    }
    assert_eq!(impls[2].trait_ref.as_ref().unwrap().arguments.len(), 1);
    assert_eq!(impls[2].associated_types[0].name, "Output");
    assert_eq!(impls[3].methods[0].name, "show");
    let when = text.find("when Ord").unwrap() as u32;
    assert_eq!(impls[1].span.start, when, "the section's own text");
}

#[test]
fn accepts_a_when_section_with_bodies_in_a_generic_block() {
    let output = parse_code("impl<T> Pair<T> = { when Show { let show(this, out) { } } }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let impls = impls(&output);
    assert_eq!(impls.len(), 2, "{impls:?}");
    assert_eq!(
        impls[1].type_parameters[0].name, "T",
        "the block's parameters"
    );
    assert_ne!(
        impls[1].type_parameters[0].id,
        impls[0].type_parameters[0].id
    );
    assert!(impls[1].methods[0].body.is_some(), "a body");
}

#[test]
fn rejects_a_when_section_in_a_trait_impl() {
    let output = parse_schema("impl Fraction = { when Show { when Ord; } }");
    assert!(
        output
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "P0001"),
        "{:?}",
        output.diagnostics
    );
}

#[test]
fn accepts_when_as_a_reserved_word() {
    assert!(crate::lexer::is_reserved_word("when"));
}

#[test]
fn accepts_a_nominal_type_over_a_plain_and_a_generic_base() {
    let output = parse_files(
        "type Length = nominal f32;\
         type Stack<T> = nominal Vec<T>;",
        "",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Type(length) = &output.module.declarations[0].kind else {
        panic!("expected a type declaration");
    };
    let TypeDefinition::Nominal(base) = &length.definition else {
        panic!("expected a nominal type {:?}", length.definition);
    };
    assert_eq!(base.path, ["f32"], "the base {base:?}");
    let DeclarationKind::Type(stack) = &output.module.declarations[1].kind else {
        panic!("expected a type declaration");
    };
    let TypeDefinition::Nominal(base) = &stack.definition else {
        panic!("expected a nominal type {:?}", stack.definition);
    };
    assert_eq!(stack.type_parameters.len(), 1, "{stack:?}");
    assert!(
        base.path == ["Vec"] && base.arguments.len() == 1,
        "the base {base:?}"
    );
}

#[test]
fn rejects_nominal_with_no_base_type() {
    let output = parse_files("type Length = nominal;", "");
    let codes: Vec<&str> = output
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(codes, ["P0001"], "{:?}", output.diagnostics);
}

// 01 §05.07 rule 5: `type X = T;` without `nominal` is an alias.
#[test]
fn accepts_a_type_alias_over_a_plain_and_a_generic_type() {
    let output = parse_files(
        "type Parsed = Result<(i64, usize), str>;\
         type Pair<T> = (T, T);",
        "",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Type(parsed) = &output.module.declarations[0].kind else {
        panic!("expected a type declaration");
    };
    let TypeDefinition::Alias(target) = &parsed.definition else {
        panic!("expected an alias {:?}", parsed.definition);
    };
    assert!(
        target.path == ["Result"] && target.arguments.len() == 2,
        "the target {target:?}"
    );
    let DeclarationKind::Type(pair) = &output.module.declarations[1].kind else {
        panic!("expected a type declaration");
    };
    let TypeDefinition::Alias(target) = &pair.definition else {
        panic!("expected an alias {:?}", pair.definition);
    };
    assert!(
        pair.type_parameters.len() == 1 && target.tuple && target.arguments.len() == 2,
        "the target {target:?}"
    );
}

#[test]
fn rejects_a_schema_alias() {
    let output = parse_files("type schema Row = i32;", "");
    let codes: Vec<&str> = output
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(codes, ["P0001"], "{:?}", output.diagnostics);
}
