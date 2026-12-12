//! 02 §07.06.03: `Vec.from(a)` is a compiler-known operation that
//! allocates, and tools see its effect.

use super::*;

#[test]
fn accepts_inspecting_vec_from_as_an_allocating_operation() {
    let project = temp_project(
        "",
        "let main(): usize { let v = Vec.from([1, 2]); return Vec.len(v); }",
    );
    let sai = sai(&project);
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "core", "name": "Vec.from", "kind": "method" } }),
    );
    assert_eq!(
        inspected["effects"]["names"],
        json!(["alloc"]),
        "{inspected}"
    );
    let main = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "main", "kind": "function" } }),
    );
    assert_eq!(main["effects"]["names"], json!(["alloc"]), "{main}");
}
