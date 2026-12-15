//! Programs built for a target other than this machine's (04 §12.01): each
//! runs under the target's emulator and must do what the interpreter does.
//! Without the target's C library, `ld.lld` or emulator, the runs are
//! skipped and the missing tool named.

use super::*;

/// ARM64 Linux, when this machine can build for it and run it.
fn arm64_linux() -> Option<&'static crate::layout::Target> {
    let target = crate::layout::target("aarch64-unknown-linux-gnu").expect("in the table");
    if !clang_available() {
        eprintln!("skipping ARM64 Linux runs: clang is not on PATH");
        return None;
    }
    match foreign(target) {
        Ok(_) => Some(target),
        Err(error) => {
            eprintln!("skipping ARM64 Linux runs: {error}");
            None
        }
    }
}

#[test]
fn accepts_a_program_built_for_arm64_linux_under_its_emulator() {
    let Some(target) = arm64_linux() else {
        return;
    };
    let project = TempProject::with_source(
        "native-arm64",
        "let main(): i64 {\n\
         \x20 let mut v: Vec<i64> = Vec.new();\n\
         \x20 let mut sum = 0i64;\n\
         \x20 for (let mut i = 0i64; i < 10; i = i + 1) { Vec.push(mut v, i * i); sum = sum + i * i; }\n\
         \x20 print(\"sum {sum}\");\n\
         \x20 return i64.fromLossy(Vec.len(v));\n\
         }\n",
    );
    let loaded = load_project(project.path()).unwrap();
    let ran = on_large_stack(move || {
        compare_checked_on(
            &check_project(loaded),
            None,
            &RunInputs::default(),
            Some(target),
        )
    });
    let (did, _, printed) = ran.expect("clang is on PATH");
    assert_eq!(did, Did::Returned("10".to_owned()));
    assert_eq!(printed, ["sum 285"]);
}

#[test]
fn rejects_a_foreign_build_without_its_c_library_naming_it() {
    let target = crate::layout::Target {
        triple: "riscv64-unknown-linux-gnu",
        ..*crate::layout::default_target()
    };
    let target: &'static crate::layout::Target = Box::leak(Box::new(target));
    let error = foreign(target).err().map(|error| error.to_string());
    assert!(
        error
            .as_deref()
            .is_some_and(|error| error.contains("riscv64-unknown-linux-gnu")
                && error.contains("/usr/riscv64-linux-gnu")),
        "the error names the triple and the C library's folder {error:?}"
    );
}

mod sweep {
    use super::*;

    /// Every conformance fixture that pins a run returns, prints and
    /// destroys the same built for ARM64 Linux, under its emulator.
    #[test]
    fn accepts_every_pinned_run_on_arm64_linux() {
        let Some(target) = arm64_linux() else {
            return;
        };
        compare_pinned_runs(None, Some(target), 200);
    }
}
