use super::*;

const MODES_TYPES: &str = "type P = { x: i32; y: i32; } type E = { name: String; }";
const MODES_SOURCE: &str = "\
let read(n: i32, p: P): i32 { return n + p.x; }
let bump(mut p: P) { p.x = p.x + 1; }
let take(move p: P): i32 { return p.y; }
let pick(a: P, b: P): View<i32> { return a.y; }
let lengths(move e: E): usize {
    let name = e.name;
    let size = String.len(name);
    return size + String.len(e.name);
}

let main(): i32 {
    let mut p = P { x: 1; y: 2; };
    bump(mut p);
    let k = p.x;
    return read(k, p) + pick(p, p) + take(move p);
}
";

fn modes_sai(project: &TempProject) -> Sai {
    let sai = sai(project);
    initialize_at(&sai, "1.20.0");
    sai
}

fn inspect(sai: &Sai, name: &str) -> Value {
    call(
        sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": name, "kind": "function" } }),
    )
}

fn at(sai: &Sai, needle: &str) -> Value {
    let offset = MODES_SOURCE.find(needle).expect("needle");
    call(
        sai,
        "symbol.at",
        json!({ "path": "src/main.sr", "offset": offset }),
    )["target"]
        .clone()
}

fn parameters(inspected: &Value) -> Vec<(String, String, String)> {
    inspected["signature"]["parameters"]
        .as_array()
        .expect("parameters")
        .iter()
        .map(|parameter| {
            (
                parameter["name"].as_str().unwrap_or_default().to_owned(),
                parameter["mode"].as_str().unwrap_or_default().to_owned(),
                parameter["passing"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

// 04 §11.03.05 "Signature and OwnershipInfo": each parameter's mode and
// how it is passed.
#[test]
fn accepts_inspecting_each_parameter_mode() {
    let project = temp_project(MODES_TYPES, MODES_SOURCE);
    let sai = modes_sai(&project);
    let mode = |name: &str| parameters(&inspect(&sai, name));
    let owned = |name: &str, mode: &str, passing: &str| {
        (name.to_owned(), mode.to_owned(), passing.to_owned())
    };
    assert_eq!(
        mode("read"),
        vec![
            owned("n", "read", "shared_borrow"),
            owned("p", "read", "shared_borrow")
        ]
    );
    assert_eq!(mode("bump"), vec![owned("p", "mut", "mutable_borrow")]);
    assert_eq!(mode("take"), vec![owned("p", "move", "value")]);
    let ownership = &inspect(&sai, "bump")["ownership"]["parameters"][0];
    assert_eq!(ownership["mode"], "mutable_borrow", "{ownership}");
}

// The parameters a returned view views, as ownership inferred them
// (02 §06.01.01 rule 1).
#[test]
fn accepts_inspecting_the_parameters_a_result_views() {
    let project = temp_project(MODES_TYPES, MODES_SOURCE);
    let sai = modes_sai(&project);
    let pick = inspect(&sai, "pick");
    assert_eq!(pick["signature"]["views"], json!(["a"]), "{pick}");
    assert_eq!(pick["ownership"]["result_mode"], "borrowed", "{pick}");
    let read = inspect(&sai, "read");
    assert!(read["signature"].get("views").is_none(), "{read}");
    assert_eq!(read["ownership"]["result_mode"], "owned", "{read}");
}

// 02 §06.01.04 "A `let` from a place": whether a `let` views its place or
// holds its own value, and a parameter's mode at its uses.
#[test]
fn accepts_reporting_whether_a_let_is_a_view() {
    let project = temp_project(MODES_TYPES, MODES_SOURCE);
    let sai = modes_sai(&project);
    let name = at(&sai, "name);");
    assert!(
        name["name"] == "name" && name["binding"] == "view",
        "`name` views `e.name` {name}"
    );
    let size = at(&sai, "size +");
    assert_eq!(size["binding"], "value", "{size}");
    let parameter = at(&sai, "p.x = ");
    assert!(
        parameter["binding"] == "parameter" && parameter["mode"] == "mut",
        "`p` is a `mut` parameter {parameter}"
    );
}

#[test]
fn rejects_reporting_modes_to_a_client_before_1_20_0() {
    let project = temp_project(MODES_TYPES, MODES_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.19.0");
    let pick = inspect(&sai, "pick");
    assert!(pick["signature"].get("views").is_none(), "{pick}");
    assert!(
        pick["signature"]["parameters"][0].get("mode").is_none(),
        "{pick}"
    );
    let name = at(&sai, "name);");
    assert!(name.get("binding").is_none(), "{name}");
}

/// What running `main` of the project gives, as the interpreter reports it.
fn run_main(project: &TempProject) -> String {
    let loaded = crate::project::load_project(project.path()).unwrap();
    crate::driver::on_large_stack(move || {
        let checked = crate::driver::check_project(loaded);
        let run = crate::interp::run_with(&checked, "main", crate::interp::Limits::default());
        format!("{:?}", run.outcome)
    })
}

// 02 §06.01.04 "A `let` from a place", rule 5: `struck fix` removes a
// `move` the `let` doesn't need, and the program runs as before.
#[test]
fn accepts_fixing_a_redundant_move_on_a_let() {
    let project = TempProject::with_files(
        "sai",
        "type Entry = { name: String; size: usize; }",
        "let nameOf(move entry: Entry): String {\n  let name = move entry.name;\n  return name;\n}\n\n\
         let main(): usize {\n  let entry = Entry { name: String.from(\"star\"); size: 4 };\n  let name = nameOf(move entry);\n  return String.len(name);\n}\n",
    );
    let before = run_main(&project);
    assert!(before.contains('4'), "the run before the fix {before}");
    let sai = sai(&project);
    let fixed = call(&sai, "code.fix", json!({}));
    let text = std::fs::read_to_string(project.path().join("src/main.sr")).unwrap();
    assert!(
        text.contains("  let name = entry.name;\n"),
        "{fixed}\n{text}"
    );
    let again = call(&sai, "code.fix", json!({}));
    assert_eq!(again["diagnostics"], json!([]), "{again}");
    assert_eq!(run_main(&project), before, "{text}");
}
