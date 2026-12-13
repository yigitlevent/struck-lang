use super::*;

const TYPES: &str = "type Point = { x: i64; }
type Entry = { name: String; score: i32; }
type Pair<T> = { a: T; b: T; }
impl<T> Pair<T> = { let pick<U>(this, u: U): U; }
";

const SOURCE: &str = "impl<T> Pair<T> = { let pick<U>(this, move u: U): U { return u; } }

let keep(move s: String): String { return s; }

let deep(): Option<Option<Option<Option<Pair<i32>>>>> { return Option.None; }

let main(): i64 {
  let total = 1 + 2;
  let p = Point { x: 2 };
  let wide = 5i64;
  let some = Option.Some(3);
  let stated: i32 = 4;
  let xs: Vec<i64> = Vec.new();
  for (let x in xs) { let y = x; }
  let doubled = xs |> map(move $, (v) => v * 2) |> sum;
  let points: Vec<Point> = Vec.new();
  let big = points |> filter(move $, .x > 1);
  let entry = Entry { name: String.from(\"a\"); score: 1 };
  let name = entry.name;
  let n = String.len(name);
  let other = Entry { name: String.from(\"b\"); score: 2 };
  let owned = other.name;
  let kept = keep(move owned);
  let pair = Pair { a: 1; b: 2 };
  let first = Pair.pick::<i32>;
  let got = first(pair, 3);
  let nested = deep();
  return p.x + wide;
}
";

fn hints(sai: &Sai, params: Value) -> Vec<Value> {
    let result = call(sai, "hints.list", params);
    result["hints"].as_array().cloned().unwrap_or_default()
}

/// The text a hint follows, and its label.
fn placed(hints: &[Value], text: &str) -> Vec<(String, String)> {
    hints
        .iter()
        .map(|hint| {
            let start = hint["range"]["start_byte"].as_u64().unwrap_or(0) as usize;
            let end = hint["range"]["end_byte"].as_u64().unwrap_or(0) as usize;
            (
                text.get(start..end).unwrap_or("").to_owned(),
                hint["label"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect()
}

fn label_after(placed: &[(String, String)], name: &str) -> Option<String> {
    placed
        .iter()
        .find(|(text, _)| text == name)
        .map(|(_, label)| label.clone())
}

// 04 §11.03.17: a type hint follows each `let`, `for` binding and lambda
// parameter that has no written type, unless its value states the type.
#[test]
fn accepts_type_hints_where_no_type_is_written() {
    let project = TempProject::with_files("sai-hints-types", TYPES, SOURCE);
    let sai = sai(&project);
    let all = hints(&sai, json!({ "path": "src/main.sr" }));
    let placed = placed(&all, SOURCE);
    for (name, label) in [
        ("total", ": i32"),
        ("x", ": View<i64>"),
        ("y", ": i64"),
        ("v", ": i64"),
        ("doubled", ": i64"),
        ("n", ": usize"),
        ("kept", ": String"),
    ] {
        assert_eq!(
            label_after(&placed, name).as_deref(),
            Some(label),
            "`{name}` {placed:?}"
        );
    }
    for name in ["p", "wide", "some", "stated", "xs", "entry", "first"] {
        assert_eq!(
            label_after(&placed, name),
            None,
            "the value states `{name}`'s type {placed:?}"
        );
    }
    assert!(
        all.iter().all(|hint| hint.get("edits").is_none()),
        "a hint writes nothing {all:?}"
    );
}

// 04 §11.03.17: a desugared lambda's parameter has no text, so no hint.
#[test]
fn accepts_no_hint_for_a_parameter_no_one_wrote() {
    let project = TempProject::with_files("sai-hints-desugared", TYPES, SOURCE);
    let sai = sai(&project);
    let all = hints(&sai, json!({ "path": "src/main.sr" }));
    let filter = SOURCE.find("filter(").unwrap_or(0);
    let close = filter + SOURCE[filter..].find(')').unwrap_or(0);
    let inside: Vec<&Value> = all
        .iter()
        .filter(|hint| {
            let start = hint["range"]["start_byte"].as_u64().unwrap_or(0) as usize;
            hint["kind"] == "type" && filter < start && start < close
        })
        .collect();
    assert!(inside.is_empty(), "{inside:?}");
}

// 02 §06.01.04 "A `let` from a place": a `let` that views shows its view
// type, one that moves the value's type.
#[test]
fn accepts_a_view_type_for_a_let_that_views() {
    let project = TempProject::with_files("sai-hints-views", TYPES, SOURCE);
    let sai = sai(&project);
    let placed = placed(&hints(&sai, json!({ "path": "src/main.sr" })), SOURCE);
    assert_eq!(
        label_after(&placed, "name").as_deref(),
        Some(": View<String>"),
        "{placed:?}"
    );
    assert_eq!(
        label_after(&placed, "owned").as_deref(),
        Some(": String"),
        "{placed:?}"
    );
}

// 04 §11.03.17: a long type is cut at 40 characters, and the tooltip has
// it whole.
#[test]
fn accepts_a_long_type_cut_with_the_whole_in_the_tooltip() {
    let project = TempProject::with_files("sai-hints-long", TYPES, SOURCE);
    let sai = sai(&project);
    let all = hints(&sai, json!({ "path": "src/main.sr" }));
    let start = SOURCE.find("nested").unwrap_or(0);
    let hint = all
        .iter()
        .find(|hint| hint["range"]["start_byte"].as_u64() == Some(start as u64))
        .cloned()
        .unwrap_or(Value::Null);
    let label = hint["label"].as_str().unwrap_or("");
    assert!(
        label.chars().count() <= 42 && label.ends_with('…'),
        "{hint}"
    );
    assert_eq!(
        hint["tooltip"], ": Option<Option<Option<Option<Pair<i32>>>>>",
        "{hint}"
    );
}

// 03 §09.04: a chain's hint says whether it fuses, and why not.
#[test]
fn accepts_chain_hints_for_fused_and_allocating_chains() {
    let project = TempProject::with_files("sai-hints-chains", TYPES, SOURCE);
    let sai = sai(&project);
    let all = hints(&sai, json!({ "path": "src/main.sr" }));
    let chains: Vec<&Value> = all.iter().filter(|hint| hint["kind"] == "chain").collect();
    assert!(
        chains.iter().any(|hint| hint["label"] == "fused"),
        "{chains:?}"
    );
    let unfused = r#"
let main(): i64 {
  let xs: Vec<i64> = Vec.new();
  let ys = xs |> map(move $, (v) => v + 1);
  return ys |> sum(move $);
}
"#;
    let project = TempProject::with_files("sai-hints-unfused", TYPES, unfused);
    let sai = super::sai(&project);
    let all = hints(&sai, json!({ "path": "src/main.sr" }));
    let allocating: Vec<&Value> = all
        .iter()
        .filter(|hint| hint["kind"] == "chain" && hint["label"] == "allocates")
        .collect();
    assert!(
        !allocating.is_empty()
            && allocating.iter().all(|hint| hint["tooltip"]
                .as_str()
                .is_some_and(|text| !text.is_empty())),
        "{all:?}"
    );
}

// 04 §11.03.17: `range` keeps the hints whose text ends inside it.
#[test]
fn accepts_hints_only_inside_the_range() {
    let project = TempProject::with_files("sai-hints-range", TYPES, SOURCE);
    let sai = sai(&project);
    let start = SOURCE.find("let total").unwrap_or(0);
    let end = SOURCE.find("let p =").unwrap_or(0);
    let all = hints(
        &sai,
        json!({
            "path": "src/main.sr",
            "range": { "path": "src/main.sr", "start_byte": start, "end_byte": end }
        }),
    );
    let placed = placed(&all, SOURCE);
    assert_eq!(
        placed,
        vec![("total".to_owned(), ": i32".to_owned())],
        "{placed:?}"
    );
}

// 04 §11.03.17: a file with a type error still gets the hints of the
// bindings that have a type.
#[test]
fn accepts_hints_in_a_file_with_a_type_error() {
    let source = "let main(): i32 {\n  let a = 1;\n  let b: bool = a;\n  return a;\n}\n";
    let project = TempProject::with_files("sai-hints-errors", TYPES, source);
    let sai = sai(&project);
    let placed = placed(&hints(&sai, json!({ "path": "src/main.sr" })), source);
    assert_eq!(
        label_after(&placed, "a").as_deref(),
        Some(": i32"),
        "{placed:?}"
    );
}

// 02 §06.01.07 "`SliceMut<T>`": a writable slice shows as `SliceMut<T>`.
#[test]
fn accepts_a_slice_mut_hint() {
    let source = "let main(): i32 {
  let mut v: Vec<i32> = Vec.new();
  let (left, right) = Slice.splitAtMut(mut v, 0);
  return 0;
}
";
    let project = TempProject::with_source("sai-hints-slice-mut", source);
    let sai = sai(&project);
    let placed = placed(&hints(&sai, json!({ "path": "src/main.sr" })), source);
    assert_eq!(
        label_after(&placed, "left").as_deref(),
        Some(": SliceMut<i32>"),
        "{placed:?}"
    );
}
