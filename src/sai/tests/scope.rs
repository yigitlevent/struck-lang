use super::*;

// `scope.names`.

/// `scope.names` at `offset` in `src/main.sr`, given as its unsaved text.
fn scope_names(sai: &Sai, types: &str, source: &str, offset: usize) -> Value {
    call(
        sai,
        "scope.names",
        json!({
            "path": "src/main.sr",
            "offset": offset,
            "sources": [
                { "path": "types/main.srd", "source": types },
                { "path": "src/main.sr", "source": source }
            ]
        }),
    )
}

fn listed(result: &Value) -> Vec<(String, String)> {
    result["names"]
        .as_array()
        .expect("names")
        .iter()
        .map(|name| {
            (
                name["name"].as_str().unwrap_or_default().to_owned(),
                name["kind"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

#[test]
fn accepts_scope_names_inside_a_function() {
    let project = temp_project(AT_TYPES, AT_SOURCE);
    let sai = sai(&project);
    // Just before `let s`: `p` is declared, `s` isn't yet.
    let offset = AT_SOURCE.find("let s =").expect("let s =");
    let result = scope_names(&sai, AT_TYPES, AT_SOURCE, offset);
    let names = listed(&result);
    assert!(result["context"] == "scope", "a scope {result:?}");
    for (name, kind) in [
        ("p", "local"),
        ("helper", "function"),
        ("main", "function"),
        ("Point", "type"),
    ] {
        assert!(
            names.contains(&(name.to_owned(), kind.to_owned())),
            "lists {name} as a {kind} {names:?}"
        );
    }
    assert!(
        !names.iter().any(|(name, _)| name == "s" || name == "n"),
        "not `s` (declared later) nor `n` (another function's) {names:?}"
    );
    let p = result["names"]
        .as_array()
        .unwrap()
        .iter()
        .find(|name| name["name"] == "p")
        .unwrap();
    assert!(p["detail"] == "main:Point", "`p`'s type {p:?}");
}

#[test]
fn accepts_scope_names_after_a_dot_in_unparsed_source() {
    let project = temp_project(AT_TYPES, AT_SOURCE);
    let sai = sai(&project);
    // Mid-typing: `p.` and `p.s` don't parse as statements.
    for typed in ["p.", "p.s"] {
        let source = format!(
            "impl Point = {{ let sum(this): i32 {{ return this.x; }} }}\nlet main(): i32 {{\n    let p = Point {{ x: 1; y: 2; }};\n    {typed}\n    return 0;\n}}\n"
        );
        let offset = source.find(typed).unwrap() + typed.len();
        let result = scope_names(&sai, AT_TYPES, &source, offset);
        let names = listed(&result);
        assert!(result["context"] == "member", "after a dot {result:?}");
        for (name, kind) in [("x", "field"), ("y", "field"), ("sum", "method")] {
            assert!(
                names.contains(&(name.to_owned(), kind.to_owned())),
                "`{typed}` lists {name} as a {kind} {names:?}"
            );
        }
        assert!(
            !names.iter().any(|(name, _)| name == "main"),
            "only members {names:?}"
        );
    }
}

#[test]
fn accepts_scope_names_lists_missing_match_variants() {
    let types = "type Shape = | Circle { r: i32 } | Square { s: i32 } | Dot;";
    let source = "let area(move shape: Shape): i32 {\n    return match (shape) {\n        Shape.Dot => { 0 }\n        \n    };\n}\n";
    let project = temp_project(types, source);
    let sai = sai(&project);
    let offset = source.find("        \n").unwrap() + 8;
    let result = scope_names(&sai, types, source, offset);
    let names = listed(&result);
    assert!(result["context"] == "match_arm", "a match arm {result:?}");
    assert!(
        names.contains(&("Shape.Circle".to_owned(), "variant".to_owned()))
            && names.contains(&("Shape.Square".to_owned(), "variant".to_owned())),
        "the missing variants {names:?}"
    );
    assert!(
        !names.iter().any(|(name, _)| name == "Shape.Dot"),
        "not the listed one {names:?}"
    );
}

#[test]
fn accepts_scope_names_after_a_leading_dot_lists_missing_match_variants() {
    let types = "type Shape = | Circle { r: i32 } | Square { s: i32 } | Dot;";
    for typed in [".", ".Sq"] {
        let source = format!(
            "let area(move shape: Shape): i32 {{\n    return match (shape) {{\n        .Dot => {{ 0 }}\n        {typed}\n    }};\n}}\n"
        );
        let project = temp_project(types, &source);
        let sai = sai(&project);
        let offset = source.find(&format!("{typed}\n")).unwrap() + typed.len();
        let result = scope_names(&sai, types, &source, offset);
        let names = listed(&result);
        assert!(
            result["context"] == "match_arm",
            "`{typed}` in a match {result:?}"
        );
        assert!(
            names.contains(&("Circle".to_owned(), "variant".to_owned()))
                && names.contains(&("Square".to_owned(), "variant".to_owned())),
            "`{typed}` lists the missing variants by name {names:?}"
        );
        assert!(
            !names.iter().any(|(name, _)| name == "Dot"),
            "not the listed one {names:?}"
        );
    }
}

#[test]
fn accepts_scope_names_after_a_type_name_lists_its_functions() {
    let source =
        "let main(): i32 {\n    let v: Vec<i32> = Vec.new();\n    Vec.\n    return 0;\n}\n";
    let project = temp_project(AT_TYPES, source);
    let sai = sai(&project);
    let offset = source.find("Vec.\n").unwrap() + 4;
    let result = scope_names(&sai, AT_TYPES, source, offset);
    let names = listed(&result);
    assert!(result["context"] == "member", "after a dot {result:?}");
    for name in ["push", "len"] {
        assert!(
            names.iter().any(|(listed, _)| listed == name),
            "the prelude's `Vec.{name}` {names:?}"
        );
    }
}

#[test]
fn accepts_scope_names_while_typing_a_value() {
    let source = "let main(): i32 {\n    let count = 1;\n    let zz = Re\n    return count;\n}\n";
    let project = temp_project(AT_TYPES, source);
    let sai = sai(&project);
    let offset = source.find("= Re").unwrap() + 4;
    let result = scope_names(&sai, AT_TYPES, source, offset);
    let names = listed(&result);
    for (name, kind) in [("Result", "type"), ("Option", "type"), ("count", "local")] {
        assert!(
            names.contains(&(name.to_owned(), kind.to_owned())),
            "lists {name} as a {kind} {names:?}"
        );
    }
}

#[test]
fn accepts_scope_names_in_a_file_with_a_parse_error() {
    let types = "type Point = { x: i32; y: i32; }";
    let source = BROKEN_STATEMENT.replace("return p.x;", "p.\n    return 0;");
    let project = temp_project(types, &source);
    let sai = sai(&project);
    let offset = source.find("p.\n").unwrap() + 2;
    let names = listed(&scope_names(&sai, types, &source, offset));
    assert!(
        names.contains(&("x".to_owned(), "field".to_owned())),
        "`p.` lists the fields despite the broken statement {names:?}"
    );
}

#[test]
fn accepts_scope_names_at_an_offset_inside_a_character() {
    let source = "// é\nlet main(): i32 { return 0; }\n";
    let project = temp_project("", source);
    let sai = sai(&project);
    // Byte 4 is the second byte of `é`.
    let result = scope_names(&sai, "", source, 4);
    assert!(
        result["names"].is_array(),
        "an answer, not a panic {result:?}"
    );
}

#[test]
fn accepts_scope_names_listing_an_inherited_method() {
    let project = temp_project(INHERITED_TYPES, INHERITED_SOURCE);
    let sai = sai(&project);
    let source = INHERITED_SOURCE.replace("return s.doubled();", "s.\n return 0;");
    let offset = source.find("s.\n").unwrap() + 2;
    let result = scope_names(&sai, INHERITED_TYPES, &source, offset);
    let names = listed(&result);
    for name in ["area", "doubled"] {
        assert!(
            names.contains(&(name.to_owned(), "method".to_owned())),
            "lists {name} {names:?}"
        );
    }
}

#[test]
fn accepts_scope_names_after_a_type_parameter_lists_its_associated_types() {
    let types = "trait Stream = { type Item; let next(mut this): Option<Self.Item>; }\
                 trait Sized2 = { type Unit; type Scale; }\
                 trait Plain = { let go(this): unit; }";
    let source = "let first<S: Stream + Sized2 + Plain>(mut s: S): S. {\n    return 0;\n}\n";
    let project = temp_project(types, source);
    let sai = sai(&project);
    let offset = source.find("S. {").unwrap() + 2;
    let result = scope_names(&sai, types, source, offset);
    let names = listed(&result);
    assert!(result["context"] == "member", "after a dot {result:?}");
    assert_eq!(
        names,
        [
            ("Item".to_owned(), "type".to_owned()),
            ("Scale".to_owned(), "type".to_owned()),
            ("Unit".to_owned(), "type".to_owned()),
        ],
        "the associated types of `S`'s bounds {result:?}"
    );
}

// After `Square.` a method may be named as a value (03 §09.01), so its
// methods are listed.
#[test]
fn accepts_scope_names_after_a_type_listing_its_methods() {
    let types =
        "type Square = { side: i32; } impl Square = { let area(this): i32; let unit(): Square; }";
    let source = "let main(): i32 {\n    let f = Square.\n    return 0;\n}\n";
    let project = temp_project(types, source);
    let sai = sai(&project);
    let offset = source.find("Square.\n").unwrap() + 7;
    let result = scope_names(&sai, types, source, offset);
    let names = listed(&result);
    for name in ["area", "unit"] {
        assert!(
            names.contains(&(name.to_owned(), "method".to_owned())),
            "lists {name} {names:?}"
        );
    }
}
