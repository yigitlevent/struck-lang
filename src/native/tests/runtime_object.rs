//! The runtime object kept between builds (04 §11.02.03 "Emission and
//! output").

use super::*;

/// A runtime text no other test compiles, so the cache starts without it.
fn fresh_runtime(label: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{RUNTIME}\n// {label} {} {nanos}\n", std::process::id())
}

#[test]
fn accepts_one_runtime_compile_for_two_builds_and_another_for_a_changed_runtime() {
    if !clang_available() {
        eprintln!("skipping: clang is not on PATH");
        return;
    }
    let flags = vec!["-O0".to_owned(), "-w".to_owned(), "-pthread".to_owned()];
    let text = fresh_runtime("twice");
    let (first, compiled_first) = runtime_object(&text, &flags).unwrap();
    let (second, compiled_second) = runtime_object(&text, &flags).unwrap();
    assert!(
        compiled_first && !compiled_second && first == second && first.is_file(),
        "the second build reuses the first's object {first:?} {second:?}"
    );
    let (changed, compiled_changed) = runtime_object(&fresh_runtime("changed"), &flags).unwrap();
    assert!(
        compiled_changed && changed != first,
        "a changed runtime compiles again {changed:?}"
    );
    let (other, compiled_other) =
        runtime_object(&text, &["-O2".to_owned(), "-w".to_owned()]).unwrap();
    assert!(
        compiled_other && other != first,
        "other flags compile again {other:?}"
    );
    for object in [first, changed, other] {
        let _ = std::fs::remove_file(object);
    }
}
