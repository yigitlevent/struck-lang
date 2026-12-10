use super::*;

// A reborrow names the reference it goes through.
#[test]
fn accepts_reporting_the_reference_each_reborrow_goes_through() {
    let project = temp_project(
        "type Bin = { value: i32; }",
        "let touch(mut b: Bin) { b.value = 1; }\
         let main(mut p: Bin) { touch(mut p); let q: ViewMut<Bin> = p; touch(mut q); }",
    );
    let sai = sai(&project);
    let checked = call(&sai, "code.check", json!({}));
    let source = read(&project, "src/main.sr");
    let text = |range: &Value| {
        source[range["start_byte"].as_u64().unwrap() as usize
            ..range["end_byte"].as_u64().unwrap() as usize]
            .to_owned()
    };
    let through: Vec<String> = checked["safety_facts"]
        .as_array()
        .expect("facts")
        .iter()
        .filter(|fact| fact["operation"] == "reborrow")
        .map(|fact| {
            let related = fact["related"].as_array().expect("related");
            assert_eq!(related.len(), 1, "{fact}");
            text(&related[0])
        })
        .collect();
    assert_eq!(
        through,
        ["mut p: Bin", "let q: ViewMut<Bin> = p;"],
        "{checked}"
    );
}

#[test]
fn accepts_reporting_the_last_use_that_ends_each_borrow() {
    let ends = |body: &str| {
        let project = temp_project(
            "type Bin = { value: i32; }",
            &format!(
                "let touch(mut b: Bin) {{ b.value = 1; }}\
             {body}"
            ),
        );
        let sai = sai(&project);
        let checked = call(&sai, "code.check", json!({}));
        assert!(
            checked["diagnostics"].as_array().is_some_and(Vec::is_empty),
            "{checked}"
        );
        let source = read(&project, "src/main.sr");
        let text = |range: &Value| {
            source[range["start_byte"].as_u64().unwrap() as usize
                ..range["end_byte"].as_u64().unwrap() as usize]
                .to_owned()
        };
        checked["safety_facts"]
            .as_array()
            .expect("facts")
            .iter()
            .filter(|fact| fact["operation"] == "end_borrow")
            .map(|fact| {
                let lifetime = &fact["lifetime"];
                assert_eq!(fact["range"], lifetime["range"], "{fact}");
                (
                    lifetime["kind"].as_str().unwrap_or_default().to_owned(),
                    text(&lifetime["range"]),
                    text(&fact["related"][0]),
                )
            })
            .collect::<Vec<_>>()
    };
    let used =
        |kind: &str, at: &str, borrow: &str| (kind.to_owned(), at.to_owned(), borrow.to_owned());
    let straight = ends(
        "let main() { let mut b = Bin { value: 1; }; let r: ViewMut<Bin> = b; touch(mut r); b.value = 2; }",
    );
    assert!(
        straight.contains(&used("last_use", "touch(mut r)", "b")),
        "{straight:?}"
    );
    assert!(
        !straight.iter().any(|(kind, ..)| kind == "lexical_scope"),
        "{straight:?}"
    );
    let branch = ends(
        "let main(flag: bool) { let mut b = Bin { value: 1; }; let r: ViewMut<Bin> = b;\
             if (flag) { touch(mut r); } else { b.value = 2; } }",
    );
    assert!(
        branch.contains(&used("last_use", "touch(mut r)", "b")),
        "{branch:?}"
    );
    // A lambda's body doesn't end a borrow of the function around it.
    let captured = ends(
        "let main() { let mut b = Bin { value: 1; }; let r: ViewMut<Bin> = b;\
             let f = () => { touch(mut r); }; f(); }",
    );
    let never_called = ends(
        "let main() { let mut b = Bin { value: 1; }; let r: ViewMut<Bin> = b;\
             let f = () => { touch(mut r); }; }",
    );
    let of_b: Vec<_> = captured
        .iter()
        .filter(|(_, _, borrow)| borrow == "b")
        .collect();
    assert_eq!(of_b.len(), 1, "{captured:?}");
    let of_b: Vec<_> = never_called
        .iter()
        .filter(|(_, _, borrow)| borrow == "b")
        .collect();
    assert_eq!(of_b.len(), 1, "{never_called:?}");
    // A reference never used has no last use: its borrow ends with its scope.
    let unused = ends("let main() { let mut b = Bin { value: 1; }; let r: ViewMut<Bin> = b; }");
    assert_eq!(unused.len(), 1, "{unused:?}");
    assert_eq!(unused[0].0, "lexical_scope", "{unused:?}");
}

#[test]
fn accepts_reporting_the_parameter_a_returned_view_views() {
    let project = temp_project(
        "",
        "let pick(a: i32, b: i32): View<i32> { return b; }\
         let one(a: i32): View<i32> { return a; }",
    );
    let sai = sai(&project);
    let checked = call(&sai, "code.check", json!({}));
    let lifetimes = checked["safety_facts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|fact| fact["operation"] == "return_borrow")
        .map(|fact| fact["lifetime"].clone())
        .collect::<Vec<_>>();
    assert_eq!(
        lifetimes,
        [
            json!({ "kind": "parameter", "index": 1 }),
            json!({ "kind": "parameter", "index": 0 })
        ],
        "{checked}"
    );
}

// 03 §09.03: `panic` is never required, so it is never in a declaration; a
// call must still carry it, or a caller of a panicking function would be
// reported pure.
#[test]
fn rejects_a_false_pure_on_a_caller_of_a_panicking_function() {
    let project = temp_project(
        "",
        "let positive(n: i32): i32 { if (n < 0) { panic(\"negative\"); } return n; }\
         let middle<T>(value: T, n: i32): i32 where T: Copy { return positive(n); }\
         let outer(n: i32): i32 { return middle(true, n); }\
         @effects() let main(): i32 { return positive(1) + outer(2); }",
    );
    let sai = sai(&project);
    for name in ["positive", "middle", "outer", "main"] {
        let inspected = call(
            &sai,
            "symbol.inspect",
            json!({ "symbol": { "module": "main", "name": name, "kind": "function" } }),
        );
        assert_eq!(
            inspected["effects"],
            json!({ "status": "known", "names": ["panic"] }),
            "`{name}` reaches `panic`, so it is not pure: {inspected}"
        );
    }
}

// `symbol.references`.

/// `symbol.references` at the `nth` occurrence of `needle` in `src/main.sr`,
/// as `(path, text, declaration)` triples.
fn references_at(sai: &Sai, needle: &str, nth: usize, skip: usize) -> Vec<(String, String, bool)> {
    let offset = AT_SOURCE.match_indices(needle).nth(nth).expect("needle").0 + skip;
    let result = call(
        sai,
        "symbol.references",
        json!({ "path": "src/main.sr", "offset": offset }),
    );
    result["references"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|reference| {
            let range = &reference["range"];
            (
                range["path"].as_str().unwrap().to_owned(),
                range_text(AT_TYPES, AT_SOURCE, range).to_owned(),
                reference["declaration"] == json!(true),
            )
        })
        .collect()
}

#[test]
fn accepts_references_across_sr_and_srd() {
    let project = temp_project(AT_TYPES, AT_SOURCE);
    let sai = sai(&project);

    let point = references_at(&sai, "Point {", 0, 0);
    let in_schema = point
        .iter()
        .filter(|(path, _, _)| path == "types/main.srd")
        .count();
    let in_code = point
        .iter()
        .filter(|(path, _, _)| path == "src/main.sr")
        .count();
    assert!(
        point.iter().all(|(_, text, _)| text == "Point") && in_schema == 2 && in_code == 2,
        "the type's declaration, its two impls and the literal {point:?}"
    );
    assert!(
        point
            .iter()
            .filter(|(_, _, declaration)| *declaration)
            .count()
            == 1,
        "one declaration {point:?}"
    );

    let sum = references_at(&sai, "p.sum", 0, 2);
    assert!(
        sum.len() == 3
            && sum.iter().all(|(_, text, _)| text == "sum")
            && sum
                .iter()
                .filter(|(_, _, declaration)| *declaration)
                .count()
                == 2,
        "the signature, the body and the call {sum:?}"
    );

    let local = references_at(&sai, "p.sum", 0, 0);
    assert!(
        local.len() == 3
            && local[0].2
            && local
                .iter()
                .all(|(path, text, _)| path == "src/main.sr" && text == "p"),
        "the `let`, then both reads {local:?}"
    );
}

#[test]
fn rejects_references_at_whitespace_with_none() {
    let project = temp_project(AT_TYPES, AT_SOURCE);
    let sai = sai(&project);
    let offset = AT_SOURCE.find("{ return n").unwrap() + 1;
    let result = call(
        &sai,
        "symbol.references",
        json!({ "path": "src/main.sr", "offset": offset }),
    );
    assert!(
        result["target"].is_null() && result["references"] == json!([]),
        "nothing to find {result:?}"
    );
}
