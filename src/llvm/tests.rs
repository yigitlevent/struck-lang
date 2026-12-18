//! Emitter unit tests. The comparison harness in `crate::native` runs what
//! the emitter makes.

use super::*;
use crate::ir::IntKind;

#[test]
fn accepts_integer_constants_in_llvms_signed_reading() {
    assert_eq!(int_text(255, IntKind::U8), "-1");
    assert_eq!(int_text(127, IntKind::U8), "127");
    assert_eq!(int_text(-1, IntKind::I32), "-1");
    assert_eq!(int_text(u32::MAX as i128, IntKind::U32), "-1");
    assert_eq!(int_text(i128::MIN, IntKind::I128), i128::MIN.to_string());
}

#[test]
fn accepts_bytes_escaped_for_llvm_strings() {
    assert_eq!(bytes_text(b"a \"b\"\\\n\0"), "c\"a \\22b\\22\\5C\\0A\\00\"");
}

#[test]
fn accepts_scalar_and_string_types() {
    assert_eq!(llvm_type(&IrType::Bool).unwrap(), "i1");
    assert_eq!(llvm_type(&IrType::Int(IntKind::Usize)).unwrap(), "i64");
    assert_eq!(
        llvm_type(&IrType::ptr(false, IrType::Str)).unwrap(),
        "{ ptr, i64 }"
    );
    assert!(
        llvm_type(&IrType::Named(0)).is_err() && llvm_type(&IrType::Tuple(vec![])).is_err(),
        "records and tuples live in memory"
    );
    assert_eq!(param_type(&IrType::Named(0)).unwrap(), "ptr");
}

#[test]
fn accepts_a_module_with_its_intrinsics_and_abort_locations() {
    let module = crate::ir::parse_module(
        "fn @f(_0: i32) -> i32 {\n\
         \x20 let _1: (i32, bool)\n\
         bb0:\n\
         \x20 _1 = checked add copy _0, const i32 1 at 0:3..8\n\
         \x20 branch copy _1.1, bb1, bb2\n\
         bb1:\n\
         \x20 abort overflow at 0:3..8\n\
         bb2:\n\
         \x20 return copy _1.0\n\
         }\n",
    )
    .unwrap();
    let text = emit(&module, "f", &|loc| format!("src/main.sr:{}:1", loc.start)).unwrap_err();
    assert!(text.contains("takes parameters"), "{text}");
    let module = crate::ir::parse_module(
        "fn @g() -> i32 {\n\
         \x20 let _0: (i32, bool)\n\
         bb0:\n\
         \x20 _0 = checked mul const i32 2, const i32 3 at 0:3..8\n\
         \x20 branch copy _0.1, bb1, bb2\n\
         bb1:\n\
         \x20 abort overflow at 0:3..8\n\
         bb2:\n\
         \x20 return copy _0.0\n\
         }\n",
    )
    .unwrap();
    let text = emit(&module, "g", &|loc| format!("src/main.sr:{}:1", loc.start)).unwrap();
    for needed in [
        "declare { i32, i1 } @llvm.smul.with.overflow.i32(i32, i32)",
        "c\"src/main.sr:3:1\\00\"",
        "call void @struck_abort(i32 0,",
        "define i32 @struck_entry()",
        "ret i32 %",
        "call void @struck_w_begin(i32 82)",
        "call void @struck_w_int(i128 %v1, i32 1)",
    ] {
        assert!(text.contains(needed), "missing `{needed}` in:\n{text}");
    }
}

#[test]
fn accepts_the_target_triple_from_the_target_table() {
    let module = crate::ir::parse_module(
        "fn @g() -> i32 {\n\
         bb0:\n\
         \x20 return const i32 7\n\
         }\n",
    )
    .unwrap();
    let locate = |loc: crate::ir::Loc| format!("src/main.sr:{}:1", loc.start);
    let text = emit(&module, "g", &locate).unwrap();
    let triple = crate::layout::default_target().triple;
    assert!(
        text.contains(&format!("target triple = \"{triple}\"")),
        "{text}"
    );
    // ARM64 Linux's text is x86-64 Linux's with its own triple.
    let arm = crate::layout::target("aarch64-unknown-linux-gnu").expect("in the table");
    let arm_text = emit_for(&module, Some("g"), &locate, arm).unwrap();
    assert_eq!(
        arm_text,
        text.replace(triple, "aarch64-unknown-linux-gnu"),
        "only the triple differs"
    );
    // Another 64-bit entry needs no backend change; a 32-bit one does.
    let other = crate::layout::Target {
        triple: "test-other",
        ..*crate::layout::default_target()
    };
    let text = emit_for(&module, Some("g"), &locate, &other).unwrap();
    assert!(text.contains("target triple = \"test-other\""), "{text}");
    let narrow = crate::layout::Target {
        triple: "test-narrow",
        pointer_size: 4,
        ..*crate::layout::default_target()
    };
    let error = emit_for(&module, Some("g"), &locate, &narrow).unwrap_err();
    assert!(error.contains("64-bit"), "{error}");
}

/// 04 §12.05: System V extends a narrow integer or `bool` crossing to C,
/// and the callee may rely on it; AAPCS64 on Linux extends nothing, so the
/// ARM64 text claims no extension.
#[test]
fn accepts_narrow_c_values_extended_only_where_the_abi_extends_them() {
    let module = crate::ir::parse_module(
        "extern c @narrow(i8, bool) -> u16\n\
         fn @g() -> u16 {\n\
         \x20 let _0: u16\n\
         bb0:\n\
         \x20 call @narrow(const i8 1, const true) -> _0 then bb1 at 0:1..2\n\
         bb1:\n\
         \x20 return copy _0\n\
         }\n",
    )
    .unwrap();
    let locate = |loc: crate::ir::Loc| format!("src/main.sr:{}:1", loc.start);
    let x86 = emit(&module, "g", &locate).unwrap();
    assert!(
        x86.contains("declare zeroext i16 @\"narrow\"(i8 signext, i1 zeroext)"),
        "System V extends: {x86}"
    );
    let arm = crate::layout::target("aarch64-unknown-linux-gnu").expect("in the table");
    let arm = emit_for(&module, Some("g"), &locate, arm).unwrap();
    assert!(
        arm.contains("declare i16 @\"narrow\"(i8, i1)"),
        "AAPCS64 doesn't: {arm}"
    );
    assert!(
        !arm.contains("signext") && !arm.contains("zeroext"),
        "no extension anywhere: {arm}"
    );
}

#[test]
fn accepts_atomic_forms_as_one_llvm_instruction_each() {
    let module = crate::ir::parse_module(
        "fn @g() -> u64 {\n\
         \x20 let _0: u64\n\
         \x20 let _1: &u64\n\
         \x20 let _2: u64\n\
         \x20 let _3: (u64, bool)\n\
         bb0:\n\
         \x20 _0 = const u64 1\n\
         \x20 _1 = ref _0\n\
         \x20 atomic_store _1.*, const u64 5\n\
         \x20 _2 = atomic_rmw add _1.*, const u64 2\n\
         \x20 _3 = cmpxchg _1.*, const u64 7, const u64 9\n\
         \x20 _2 = atomic_load _1.*\n\
         \x20 return copy _2\n\
         }\n",
    )
    .unwrap();
    let text = emit(&module, "g", &|loc| format!("src/main.sr:{}:1", loc.start)).unwrap();
    for needed in [
        "store atomic i64 5, ptr %",
        " seq_cst, align 8",
        "atomicrmw add ptr %",
        "cmpxchg ptr %",
        "i64 7, i64 9 seq_cst seq_cst",
        "load atomic i64, ptr %",
    ] {
        assert!(text.contains(needed), "missing `{needed}` in:\n{text}");
    }
}

#[test]
fn accepts_the_tag_as_the_discriminant_when_codes_count_from_zero() {
    let module = crate::ir::parse_module(
        "type %m.E = union repr(i32) { A = 0, B = 1, C = 2 }\n\
         fn @g() -> u32 {\n\
         \x20 let _0: %m.E\n\
         \x20 let _1: u32\n\
         bb0:\n\
         \x20 _0 = variant %m.E B()\n\
         \x20 _1 = discriminant _0\n\
         \x20 return copy _1\n\
         }\n",
    )
    .unwrap();
    let text = emit(&module, "g", &|loc| format!("src/main.sr:{}:1", loc.start)).unwrap();
    let body = text
        .split("define")
        .find(|part| part.contains("@\"g\"()"))
        .unwrap();
    assert!(!body.contains("select"), "no select chain in:\n{body}");
}

mod sweep {
    use crate::driver::on_large_stack;
    use crate::driver::stage_compare::{
        compare_projects, missing_counterparts, project_inputs, struck_compiler,
    };
    use crate::test_support::TempProject;

    /// Every project the harness reads, and the programs of the lowering
    /// goldens, kept alive while the comparison runs.
    fn roots() -> (Vec<std::path::PathBuf>, Vec<TempProject>) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ir/source");
        let mut projects = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "sr") {
                let text = std::fs::read_to_string(&path).unwrap();
                let schema = std::fs::read_to_string(path.with_extension("srd"));
                projects.push(match schema {
                    Ok(schema) => TempProject::with_files("llvm", &schema, &text),
                    Err(_) => TempProject::with_source("llvm", &text),
                });
            }
        }
        let mut roots = project_inputs();
        roots.extend(projects.iter().map(|project| project.path().to_owned()));
        (roots, projects)
    }

    /// Every test of the LLVM text and the native build has a counterpart
    /// or a named replacement in `compiler/tests/llvm.tests.sr` (04
    /// §11.01.01).
    #[test]
    fn accepts_a_struck_counterpart_of_every_llvm_and_native_test() {
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let struck =
            std::fs::read_to_string(manifest.join("compiler/tests/llvm.tests.sr")).unwrap();
        let mut rust = vec![std::fs::read_to_string(manifest.join("src/llvm/tests.rs")).unwrap()];
        for entry in std::fs::read_dir(manifest.join("src/native/tests")).unwrap() {
            rust.push(std::fs::read_to_string(entry.unwrap().path()).unwrap());
        }
        let rust: Vec<&str> = rust.iter().map(String::as_str).collect();
        let missing = missing_counterparts(&rust, &[&struck]);
        assert!(
            missing.is_empty(),
            "tests with no Struck counterpart: {missing:?}"
        );
    }

    /// The Struck LLVM text of `compiler/` is this one's, before and after
    /// the IR passes and for the tests, on every project the harness reads
    /// and on the programs of the lowering goldens (04 §11.01.01).
    #[test]
    fn accepts_the_struck_llvm_text_equal_to_this_one() {
        let Some(compiler) = struck_compiler() else {
            return;
        };
        let (roots, _projects) = roots();
        let failures = compare_projects(&compiler.path, "llvm", &roots, |root| {
            on_large_stack(|| crate::stage::llvm_text(root))
        });
        assert!(
            failures.is_empty(),
            "the Struck LLVM text differs on {} of {} projects:\n{}",
            failures.len(),
            roots.len(),
            failures.join("\n")
        );
    }

    /// A program the Struck compiler builds runs as this one's does, `main`
    /// at `-O2`, on the same projects (04 §11.01.01).
    #[test]
    fn accepts_the_struck_native_runs_equal_to_these() {
        let Some(compiler) = struck_compiler() else {
            return;
        };
        if !crate::native::clang_available() {
            return;
        }
        let (roots, _projects) = roots();
        let failures = compare_projects(&compiler.path, "native", &roots, |root| {
            on_large_stack(|| crate::stage::native_text(root))
        });
        assert!(
            failures.is_empty(),
            "the Struck native runs differ on {} of {} projects:\n{}",
            failures.len(),
            roots.len(),
            failures.join("\n")
        );
    }
}
