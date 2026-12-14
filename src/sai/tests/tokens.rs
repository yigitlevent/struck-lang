use super::*;

const TYPES: &str = "type Point = { x: i64; }
type Shape = | Circle { r: i64 } | Dot;
trait Size = { let size(this): i64; }
impl Point = {
  let scaled(this, k: i64): Point;
  when Size;
}
";

const SOURCE: &str = "import geo(twice, ten as k10);

impl Point = {
  let scaled(this, k) { return Point { x: this.x * k }; }
  when Size { let size(this) { return this.x; } }
}

let pick<T>(move a: T, move b: T): T { return a; }

let main(): i64 {
  let p = Point { x: 2 };
  let mut total = p.scaled(3).x;
  let s: Shape = .Dot;
  let c = Shape.Circle { r: 1 };
  let d: Shape = .Circle { r: 2 };
  let mut xs: Vec<Point> = Vec.new();
  let n = xs |> len;
  let big = xs |> filter(.x > 1);
  total += pick(p.size(), twice(1)) + missing;
  for (let mut q in xs) { q.x = k10(); }
  let line = \"{total}\";
  print(line);
  return total;
}
";

/// Each token as `name kind modifier…`, in order.
fn classified(project: &TempProject) -> Vec<String> {
    let result = call(
        &sai(project),
        "tokens.classify",
        json!({ "path": "src/main.sr" }),
    );
    let text = std::fs::read_to_string(project.path().join("src/main.sr")).unwrap();
    result["tokens"]
        .as_array()
        .unwrap_or_else(|| panic!("no tokens {result:?}"))
        .iter()
        .map(|token| {
            let start = token["range"]["start_byte"].as_u64().unwrap() as usize;
            let end = token["range"]["end_byte"].as_u64().unwrap() as usize;
            let mut line = format!("{} {}", &text[start..end], token["kind"].as_str().unwrap());
            for modifier in token["modifiers"].as_array().into_iter().flatten() {
                line.push(' ');
                line.push_str(modifier.as_str().unwrap());
            }
            line
        })
        .collect()
}

#[test]
fn accepts_classifying_every_kind_of_name() {
    let project = TempProject::with_files("sai-tokens", TYPES, SOURCE);
    project.write("types/geo.srd", "");
    project.write(
        "src/geo.sr",
        "export let twice(n: i64): i64 { return n * 2; }\nexport let ten(): i64 { return 10; }\n",
    );
    let tokens = classified(&project);
    let expected = [
        "geo namespace",
        "twice function",
        "ten function",
        "k10 function",
        "Point type",
        "scaled method declaration",
        "k parameter declaration readonly",
        "Point type",
        "x property",
        "x property",
        "k parameter readonly",
        "Size interface",
        "size method declaration",
        "x property",
        "pick function declaration",
        "T type_parameter declaration",
        "a parameter declaration readonly",
        "T type_parameter",
        "b parameter declaration readonly",
        "T type_parameter",
        "T type_parameter",
        "a parameter readonly",
        "main function declaration",
        "i64 type default_library",
        "p variable declaration readonly",
        "Point type",
        "x property",
        "total variable declaration",
        "p variable readonly",
        "scaled method",
        "x property",
        "s variable declaration readonly",
        "Shape type",
        "Dot enum_member",
        "c variable declaration readonly",
        "Shape type",
        "Circle enum_member",
        "r property",
        "d variable declaration readonly",
        "Shape type",
        "Circle enum_member",
        "r property",
        "xs variable declaration",
        "Vec type default_library",
        "Point type",
        "Vec type default_library",
        "new method default_library",
        "n variable declaration readonly",
        "xs variable",
        "len method default_library",
        "big variable declaration readonly",
        "xs variable",
        "filter method default_library",
        "x property",
        "total variable",
        "pick function",
        "p variable readonly",
        "size method",
        "twice function",
        "q variable declaration",
        "xs variable",
        "q variable",
        "x property",
        "k10 namespace",
        "line variable declaration readonly",
        "total variable",
        "print function default_library",
        "line variable readonly",
        "total variable",
    ];
    // `missing` resolves to nothing and has no token; `total +=` is
    // desugared, and its `total` has one; in `Shape.Circle { r: 1 }`,
    // `Shape` is the type and `r` the variant's field.
    if tokens != expected {
        for t in &tokens {
            println!("{t}");
        }
    }
    assert!(tokens == expected, "tokens {tokens:#?}");
}

#[test]
fn accepts_a_file_that_does_not_parse_with_no_tokens() {
    let project = TempProject::with_files(
        "sai-tokens-broken",
        TYPES,
        "let main(): i64 { let p = ; return 0; }\n",
    );
    assert!(
        classified(&project).is_empty(),
        "a broken file has no tokens"
    );
}

// 06 "String literals": a part holds any expression, and tools see the
// names in it, not its keywords or numbers.
#[test]
fn accepts_the_names_inside_an_expression_part() {
    let source = "let progress(done: i32, total: i32): String {\n  \
                  return \"{done + 1} of {total} ({done * 100 / total}% {true})\";\n}\n\
                  let main(): i32 { let line = progress(1, 4); print(line); return 0; }\n";
    let project = TempProject::with_source("sai-tokens-parts", source);
    let tokens = classified(&project);
    let inside: Vec<&str> = tokens
        .iter()
        .map(String::as_str)
        .filter(|token| token.starts_with("done ") || token.starts_with("total "))
        .collect();
    assert_eq!(
        inside,
        [
            "done parameter declaration readonly",
            "total parameter declaration readonly",
            "done parameter readonly",
            "total parameter readonly",
            "done parameter readonly",
            "total parameter readonly",
        ],
        "{tokens:?}"
    );
    assert!(
        !tokens.iter().any(|token| token.starts_with("true ")),
        "{tokens:?}"
    );
    let offset = source.find("done * 100").expect("needle");
    let at = call(
        &sai(&project),
        "symbol.at",
        json!({ "path": "src/main.sr", "offset": offset }),
    );
    assert_eq!(at["target"]["kind"], json!("local"), "{at}");
    assert_eq!(at["target"]["name"], json!("done"), "{at}");
}

// 04 §11.03.16: a local that holds a function is called like one, so it is
// a `function`, at its `let` and at each use.
#[test]
fn accepts_classifying_a_local_that_holds_a_function_as_a_function() {
    let project = TempProject::with_source(
        "sai-tokens-lambda",
        "let main() {\n  let add = (x: i32, y: i32) => x + y;\n  let a = add(2, 3);\n  print(\"{a}\");\n}\n",
    );
    let tokens = classified(&project);
    for expected in ["add function declaration readonly", "add function readonly"] {
        assert!(
            tokens.iter().any(|token| token == expected),
            "{expected} in {tokens:?}"
        );
    }
    assert!(
        tokens
            .iter()
            .any(|token| token == "a variable declaration readonly"),
        "{tokens:?}"
    );
}
