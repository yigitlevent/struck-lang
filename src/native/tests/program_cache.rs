//! The programs tests build, kept by what was built.

use super::super::program_cache::Key;
use super::*;

/// LLVM text no other test builds, so the cache starts without it.
fn fresh_ir(label: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("; {label} {} {nanos}\n", std::process::id())
}

#[test]
fn accepts_a_kept_program_for_the_same_build_and_none_for_another() {
    let scratch = Scratch::new().unwrap();
    let built = scratch.path().join("built");
    std::fs::write(&built, "program bytes").unwrap();
    let runtime = scratch.path().join("runtime.o");
    let options = BuildOptions::default();
    let ir = fresh_ir("kept");
    let key = Key::new(&ir, &options, &runtime).unwrap();
    let out = scratch.path().join("out");
    assert!(!key.take(&out), "a program never built isn't kept");
    key.keep(&built).unwrap();
    assert!(key.take(&out), "the same build takes the kept program");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "program bytes");
    let changed = Key::new(&fresh_ir("changed"), &options, &runtime).unwrap();
    assert!(!changed.take(&out), "other LLVM text builds again");
    let optimized = BuildOptions {
        optimize: "-O2".to_owned(),
        ..BuildOptions::default()
    };
    let other = Key::new(&ir, &optimized, &runtime).unwrap();
    assert!(!other.take(&out), "other options build again");
    let relinked = Key::new(&ir, &options, &scratch.path().join("other.o")).unwrap();
    assert!(!relinked.take(&out), "another runtime object builds again");
}

#[test]
fn accepts_the_same_run_from_a_kept_program() {
    if !clang_available() {
        eprintln!("skipping: clang is not on PATH");
        return;
    }
    let source = "let main(): i32 {\n    print(\"kept\");\n    return 7;\n}\n";
    let project = TempProject::with_source("kept", source);
    let loaded = crate::project::load_project(project.path()).unwrap();
    let (first, second, ir) = crate::driver::on_large_stack(move || {
        let checked = crate::driver::check_project(loaded);
        let first = build_and_run(&checked, "main", "-O0", None).unwrap();
        let second = build_and_run(&checked, "main", "-O0", None).unwrap();
        let (ir, _) = program_ir(&checked, "main", Passes::for_level("-O0")).unwrap();
        (first, second, ir)
    });
    assert_eq!(first, second, "the kept program runs as the built one");
    let (runtime, _) = runtime_object(RUNTIME, &runtime_flags(&BuildOptions::default())).unwrap();
    let key = Key::new(&ir, &BuildOptions::default(), &runtime).unwrap();
    let scratch = Scratch::new().unwrap();
    assert!(
        key.take(&scratch.path().join("program")),
        "the build is kept"
    );
}
