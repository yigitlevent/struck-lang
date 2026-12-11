//! Raw pointers (02 §06.06) in the semantic model.

use super::*;

const SOURCE: &str = "let sum(): i32 {\n\
      let mut cells: Array<i32, 3> = Array.filled(1);\n\
      let first = PointerMut.of(mut cells[0]);\n\
      let mut total = 0;\n\
      unsafe {\n\
        total = PointerMut.read(first);\n\
      }\n\
      return total;\n\
    }\n\
    let main(): i32 { return sum(); }\n";

fn at(sai: &Sai, needle: &str) -> Value {
    let offset = SOURCE.find(needle).expect("needle");
    call(
        sai,
        "symbol.at",
        json!({ "path": "src/main.sr", "offset": offset }),
    )
}

#[test]
fn accepts_hover_on_a_pointer_with_the_type_it_points_at() {
    let project = temp_project("", SOURCE);
    let sai = sai(&project);
    let ty = &at(&sai, "first =")["target"]["type"];
    assert!(
        ty["name"] == "PointerMut" && ty["arguments"][0]["name"] == "i32",
        "a `PointerMut<i32>` {ty}"
    );
}

#[test]
fn accepts_the_pointer_operations_as_unsafe() {
    let project = temp_project("", SOURCE);
    let sai = sai(&project);
    let read = &at(&sai, "read(first)")["target"];
    assert!(
        read["symbol"]["name"] == "PointerMut.read" && read["effects"] == json!(["unsafe"]),
        "`read` is unsafe {read}"
    );
    let of = &at(&sai, "of(mut")["target"];
    assert!(
        of["symbol"]["name"] == "PointerMut.of"
            && !of["effects"]
                .as_array()
                .is_some_and(|effects| effects.contains(&json!("unsafe"))),
        "`of` is safe {of}"
    );
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "sum", "kind": "function" } }),
    );
    assert!(
        inspected["effects"]["names"] == json!(["unsafe"]),
        "a function that reads through a pointer is unsafe {inspected}"
    );
}
