use super::*;

#[test]
fn accepts_references_and_dereferences_natively() {
    if let Some((did, _)) = compare_project(&TempProject::with_files(
        "native",
        "type Bin = { value: i32; }",
        "let bump(mut slot: i64) { slot = slot + 1; }\
         let fill(mut bin: Bin, by: i32) { bin.value = bin.value + by; }\
         let read(bin: Bin): i32 { return bin.value; }\
         let main(): i64 {\
           let mut n = 10i64;\
           bump(mut n);\
           let r: View<i64> = n;\
           let mut bin = Bin { value: 3; };\
           fill(mut bin, 4);\
           let b: View<Bin> = bin;\
           let other = Bin { value: 100; };\
           let mut best: View<Bin> = bin;\
           if (other.value > best.value) { best = other; }\
           return r * 1000 + i64.from(read(b) + best.value);\
         }",
    )) {
        assert_eq!(did, Did::Returned("11107".into()), "{did:?}");
    }
}

#[test]
fn accepts_methods_and_static_calls_natively() {
    if let Some((did, _)) = compare_project(&TempProject::with_files(
        "native",
        "type Vec2 = { x: i32; y: i32; }\
         impl Vec2 = { let dot(this, other: Vec2): i32; let scale(mut this, by: i32): unit;\
           let sum(move this: Self): i32; let make(x: i32): Vec2; }",
        "impl Vec2 = {\
           let dot(this, other) { return this.x * other.x + this.y * other.y; }\
           let scale(this, by) { this.x = this.x * by; this.y *= by; }\
           let sum(this) { return this.x + this.y; }\
           let make(x) { return Vec2 { x: x; y: x + 1; }; }\
         }\
         let main(): i32 {\
           let mut a = Vec2.make(1);\
           a.scale(2);\
           let r: ViewMut<Vec2> = a;\
           r.scale(3);\
           let b = Vec2 { x: 1; y: 1; };\
           return a.dot(b) * 100 + Vec2.make(5).sum();\
         }",
    )) {
        assert_eq!(did, Did::Returned("1811".into()), "{did:?}");
    }
}

#[test]
fn accepts_locals_destroyed_in_reverse_declaration_order_natively() {
    logs(
        "",
        "let main(): i32 { let a = Guard { id: 1; }; let b = Guard { id: 2; }; return 0; }",
        "0",
        &["Guard { id: 2 }", "Guard { id: 1 }"],
    );
}

#[test]
fn accepts_nested_values_destroyed_after_their_owner_natively() {
    logs(
        "type Pair = { a: Guard; b: Guard; } impl Pair = { let drop(mut this): unit; }",
        "impl Pair = { let drop(this) { } }\
         let main(): i32 { let pair = Pair { b: Guard { id: 1; }; a: Guard { id: 2; }; }; return 0; }",
        "0",
        &[
            "Pair { a: Guard { id: 2 }, b: Guard { id: 1 } }",
            "Guard { id: 1 }",
            "Guard { id: 2 }",
        ],
    );
}

#[test]
fn accepts_moves_that_leave_nothing_to_destroy_natively() {
    logs(
        "type Pair = { a: Guard; b: Guard; }",
        "let consume(move guard: Guard) { }\
         let main(): i32 {\
           let a = Guard { id: 1; }; let b = Guard { id: 2; }; consume(move a);\
           let p = Pair { a: Guard { id: 3; }; b: Guard { id: 4; }; };\
           consume(move p.b);\
           let c = Guard { id: 5; };\
           let mut n = 0;\
           while (n < 2) { let inner = Guard { id: 10 + n; }; if (n == 1) { consume(move inner); } n += 1; }\
           if (n == 2) { consume(move c); }\
           return n;\
         }",
        "2",
        &[
            "Guard { id: 1 }",
            "Guard { id: 4 }",
            "Guard { id: 10 }",
            "Guard { id: 11 }",
            "Guard { id: 5 }",
            "Guard { id: 3 }",
            "Guard { id: 2 }",
        ],
    );
}

/// A record with `@align(N)` keeps its fields'
/// offsets and takes the requested alignment and trailing padding, in a
/// `Vec`, a tuple and another record.
#[test]
fn accepts_records_with_an_alignment_natively() {
    returns_project(
        "@align(16) type Wide = { a: i32; b: u8; } impl Wide = { when Copy; } \
         type Holder = { tag: u8; wide: Wide; last: i64; }",
        "let main(): i64 { \
             let mut v: Vec<Wide> = Vec.new(); \
             for (let mut k = 0; k < 5; k = k + 1) { Vec.push(mut v, Wide { a: k * 3; b: u8.fromLossy(k); }); } \
             let h = Holder { tag: 7; wide: v[3]; last: 40; }; \
             let pair = (v[4], h.tag); let (first, tag) = pair; \
             let mut sum: i64 = 0; \
             for (let w in v) { sum = sum + i64.from(w.a) + i64.from(w.b); } \
             return sum * 1000 + i64.from(h.wide.a) * 100 + h.last + i64.from(first.a) + i64.from(tag); \
         }",
        "40959",
    );
}

#[test]
fn rejects_a_link_without_an_imported_symbol_or_library() {
    let project = TempProject::with_source(
        "native",
        "extern \"C\" { @effects() import let cMissing(x: i32): i32; }
        let main(): i32 { unsafe { return cMissing(1); } }",
    );
    if let Some(ran) = linked(&project, |_| Link::default()) {
        let Err(NativeError::Link(error)) = ran else {
            panic!("the link must fail for `cMissing`: {ran:?}");
        };
        assert!(
            matches!(&error.missing[..], [(symbol, Some(range))]
                if symbol == "cMissing" && range.path == "src/main.sr"),
            "{error:?}"
        );
        assert!(error.to_string().contains("`cMissing`"), "{error}");
    }
    let project = TempProject::with_source("native", "let main(): i32 { return 1; }");
    let missing = Link {
        files: Vec::new(),
        libraries: vec!["struckmissinglibrary".to_owned()],
    };
    if let Some(ran) = linked(&project, move |_| missing.clone()) {
        let Err(NativeError::Link(error)) = ran else {
            panic!("the link must fail for the library: {ran:?}");
        };
        assert_eq!(error.libraries, ["struckmissinglibrary"], "{error:?}");
    }
}

// ----- Deterministic output -----------------------------------

/// The same program gives the same LLVM IR and, built in two places, the
/// same executable bytes.
#[test]
fn accepts_builds_that_give_the_same_bytes() {
    if !clang_available() {
        eprintln!("skipping native runs: clang is not on PATH");
        return;
    }
    let project = TempProject::with_source(
        "native",
        "let main(): i32 {\
           let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 4); Vec.push(mut v, 5);\
           print(\"built\");\
           let f = (x: i32) => { return x * 3; };\
           return f(v[0]) + v[1];\
         }",
    );
    let loaded = load_project(project.path()).unwrap();
    let dir = project.path().to_owned();
    on_large_stack(move || {
        let checked = check_project(loaded);
        let first = llvm_ir(&checked, "main").unwrap();
        assert_eq!(
            first,
            llvm_ir(&checked, "main").unwrap(),
            "the IR must not vary"
        );
        for level in ["-O0", "-O2"] {
            let mut built = Vec::new();
            for place in ["one", "two"] {
                let folder = dir.join(place).join(level);
                std::fs::create_dir_all(&folder).unwrap();
                let exe = folder.join("program");
                build(
                    &checked,
                    "main",
                    level,
                    Passes::for_level(level),
                    &Link::default(),
                    &exe,
                )
                .unwrap();
                built.push(std::fs::read(&exe).unwrap());
            }
            assert!(built[0] == built[1], "{level}: the executables differ");
        }
    });
}

/// The C declaration of a field of layout-facts type `ty`.
fn c_field_type(ty: &str) -> String {
    match ty {
        "i8" | "i16" | "i32" | "i64" => format!("int{}_t", &ty[1..]),
        "u8" | "u16" | "u32" | "u64" => format!("uint{}_t", &ty[1..]),
        "i128" => "__int128".to_owned(),
        "u128" => "unsigned __int128".to_owned(),
        "isize" => "ptrdiff_t".to_owned(),
        "usize" => "size_t".to_owned(),
        "f32" => "float".to_owned(),
        "f64" => "double".to_owned(),
        "bool" => "_Bool".to_owned(),
        "char" => "uint32_t".to_owned(),
        record => format!("struct {record}"),
    }
}

/// Compiles C that declares each `@repr(C)` record of `project` (named in
/// its order in `names`) and asserts the offsets, size and alignment
/// `layout.inspect` reports, so the build fails where C disagrees.
fn assert_c_agrees(project: &std::path::Path, names: &[String]) {
    let loaded = load_project(project).unwrap();
    let names = names.to_vec();
    let source = on_large_stack(move || {
        let checked = check_project(loaded);
        let mut source = String::from("#include <stdint.h>\n#include <stddef.h>\n");
        for name in &names {
            let facts = record_facts(&checked, name);
            assert_eq!(
                facts.representation,
                crate::layout::Representation::C,
                "{name}"
            );
            source.push_str(&format!("struct {name} {{\n"));
            for field in &facts.fields {
                source.push_str(&format!(
                    "  {} {};\n",
                    c_field_type(&field.r#type),
                    field.name
                ));
            }
            source.push_str("};\n");
            for field in &facts.fields {
                source.push_str(&format!(
                    "_Static_assert(offsetof(struct {name}, {f}) == {o}, \"{name}.{f}\");\n",
                    f = field.name,
                    o = field.offset
                ));
            }
            source.push_str(&format!(
                "_Static_assert(sizeof(struct {name}) == {}, \"{name} size\");\n\
                 _Static_assert(_Alignof(struct {name}) == {}, \"{name} align\");\n",
                facts.size, facts.alignment
            ));
        }
        source
    });
    let dir = Scratch::new().unwrap();
    let file = dir.path().join("layout.c");
    std::fs::write(&file, &source).unwrap();
    for target in crate::target::TARGETS {
        let output = std::process::Command::new("clang")
            .arg(format!("--target={}", target.triple))
            .args(["-ffreestanding", "-fsyntax-only"])
            .arg(&file)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "C on {} disagrees with the layout facts:\n{source}\n{}",
            target.triple,
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// The records a schema marks `@repr(C)`, in order.
fn repr_c_records(schema: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut marked = false;
    for word in schema.split_whitespace() {
        if word.starts_with("@repr(C)") {
            marked = true;
        } else if marked && word != "type" && !word.starts_with('@') {
            names.push(word.trim_end_matches('=').to_owned());
            marked = false;
        }
    }
    names
}

/// Every `@repr(C)` record of the ABI fixtures, and one of each bridge
/// scalar, has the layout a C compiler gives it on every target.
#[test]
fn accepts_repr_c_layouts_that_a_c_compiler_agrees_with() {
    if !clang_available() {
        eprintln!("skipping native runs: clang is not on PATH");
        return;
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/conformance");
    let mut checked = 0;
    for fixture in ["layout/valid/records", "ffi/valid/full-module"] {
        let dir = root.join(fixture);
        let schema = std::fs::read_to_string(dir.join("types/main.srd")).unwrap();
        let names = repr_c_records(&schema);
        checked += names.len();
        assert_c_agrees(&dir, &names);
    }
    assert!(checked >= 1, "the fixtures must have `@repr(C)` records");
    let project = TempProject::with_files(
        "native",
        "@repr(C) type Small = { flag: bool; letter: char; half: u16; }\
         @repr(C) type Wide = { tiny: i8; small: Small; real: f32; count: usize; offset: isize; big: u64; tail: u8; }\
         @repr(C) type Bin = { header: i8; payload: f64; tail: u32; wide: i128; }",
        "let main(): i32 { return 0; }",
    );
    assert_c_agrees(
        project.path(),
        &["Small".to_owned(), "Wide".to_owned(), "Bin".to_owned()],
    );
}

#[test]
fn accepts_debug_information_that_maps_code_back_to_struck_lines() {
    if !clang_available() || !tool_available("llvm-dwarfdump") {
        eprintln!("skipping: clang or llvm-dwarfdump is not on PATH");
        return;
    }
    let project = TempProject::with_source(
        "native",
        "let double(x: i32): i32 {\n\
           let twice = x * 2;\n\
           return twice;\n\
         }\n\
         let main(): i32 {\n\
           return double(21);\n\
         }\n",
    );
    let loaded = load_project(project.path()).unwrap();
    let dir = project.path().to_owned();
    on_large_stack(move || {
        let checked = check_project(loaded);
        let ir = llvm_ir(&checked, "main").unwrap();
        assert!(
            ir.contains("!DISubprogram(name: \"main.double\""),
            "a subprogram per function {ir}"
        );
        assert!(
            ir.contains("#dbg_declare(ptr %l0")
                && ir.contains("!DILocalVariable(name: \"x\", arg: 1"),
            "the parameter is a variable {ir}"
        );
        let exe = dir.join("program");
        build(
            &checked,
            "main",
            "-O0",
            Passes::NONE,
            &Link::default(),
            &exe,
        )
        .unwrap();
        let dump = |what: &str| {
            let output = std::process::Command::new("llvm-dwarfdump")
                .arg(what)
                .arg(&exe)
                .output()
                .unwrap();
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        let lines = dump("--debug-line");
        assert!(
            lines.contains("src/main.sr"),
            "the line table names the source {lines}"
        );
        // Rows for lines 2 and 3 of `double`: address, line, column.
        for line in [2, 3, 6] {
            assert!(
                lines.lines().any(|row| {
                    let mut columns = row.split_whitespace();
                    columns
                        .next()
                        .is_some_and(|address| address.starts_with("0x"))
                        && columns.next() == Some(&line.to_string())
                }),
                "a row for line {line} {lines}"
            );
        }
        let info = dump("--debug-info");
        for wanted in ["\"main.double\"", "\"twice\"", "\"i32\""] {
            assert!(info.contains(wanted), "{wanted} in the debug info {info}");
        }
        if !tool_available("gdb") {
            eprintln!("skipping the debugger: gdb is not on PATH");
            return;
        }
        let output = std::process::Command::new("gdb")
            .args([
                "-batch",
                "-nx",
                "-ex",
                "break src/main.sr:3",
                "-ex",
                "run",
                "-ex",
                "bt",
            ])
            .arg(&exe)
            .output()
            .unwrap();
        let session = String::from_utf8_lossy(&output.stdout);
        assert!(
            session.contains("Breakpoint 1, main.double (x=21) at ./src/main.sr:3"),
            "the breakpoint stops on the Struck line {session}"
        );
        assert!(
            session.contains("main.main () at ./src/main.sr:6"),
            "the backtrace shows the caller's line {session}"
        );
    });
}

#[test]
fn accepts_abort_reports_with_the_calls_that_led_to_them() {
    if !clang_available() || !tool_available("llvm-symbolizer") {
        eprintln!("skipping: clang or llvm-symbolizer is not on PATH");
        return;
    }
    let project = TempProject::with_source(
        "native",
        "let inner(x: i32): i32 {\n\
           return x / (x - 7);\n\
         }\n\
         let outer(x: i32): i32 {\n\
           return inner(x) + 1;\n\
         }\n\
         let main(): i32 {\n\
           return outer(7);\n\
         }\n",
    );
    let loaded = load_project(project.path()).unwrap();
    let dir = project.path().to_owned();
    on_large_stack(move || {
        let checked = check_project(loaded);
        let exe = dir.join("program");
        build(
            &checked,
            "main",
            "-O0",
            Passes::NONE,
            &Link::default(),
            &exe,
        )
        .unwrap();
        let plain = std::process::Command::new(&exe).output().unwrap();
        let plain = String::from_utf8_lossy(&plain.stderr).into_owned();
        assert_eq!(
            plain.trim_end(),
            "division by zero at src/main.sr:2:8",
            "without STRUCK_BACKTRACE the report is the interpreter's"
        );
        let traced = std::process::Command::new(&exe)
            .env("STRUCK_BACKTRACE", "1")
            .output()
            .unwrap();
        let report = backtrace(&exe, &String::from_utf8_lossy(&traced.stderr));
        let lines: Vec<&str> = report.lines().collect();
        assert_eq!(
            lines.first(),
            Some(&plain.trim_end()),
            "the report comes first {report}"
        );
        for (frame, wanted) in [
            "main.inner at src/main.sr:2:",
            "main.outer at src/main.sr:5:",
            "main.main at src/main.sr:8:",
        ]
        .iter()
        .enumerate()
        {
            assert!(
                lines
                    .iter()
                    .any(|line| line.starts_with(&format!("  #{frame} {wanted}"))),
                "frame {frame} is {wanted} {report}"
            );
        }
    });
}

#[test]
fn accepts_a_nested_function_calling_a_sibling_natively() {
    returns(
        "let main(): i64 {\
           let twice(x: i64): i64 { return x * 2; }\
           let thrice(x: i64): i64 { return twice(x) + x; }\
           return thrice(7);\
         }",
        "21",
    );
}

// A native run is given its inputs (04 §11.01.06 "Run inputs"): the lines
// on standard input, the files in a folder of its own, the arguments, and
// only the given variables, with the clock and the seed for a harness
// build.
#[test]
fn accepts_a_native_run_given_its_inputs() {
    let given: RunInputs = serde_json::from_value(serde_json::json!({
        "lines": ["4", "quit"],
        "files": { "data/orbits.txt": "mercury 0.39\n" },
        "arguments": ["--fast"],
        "environment": { "HOME": "/home/test" },
        "clock": { "start": 5, "step": 10 },
        "entropy": 7
    }))
    .unwrap();
    let mut inputs = super::process_inputs(&given);
    // The shell reads what a program would: its script is the first
    // argument, the given ones follow.
    inputs.arguments.insert(0, "-c".to_owned());
    inputs.arguments.insert(
        1,
        "read a; read b; cat data/orbits.txt; echo \"$a $b $1 $HOME $STRUCK_CLOCK $STRUCK_ENTROPY ${USER:-none}\"".to_owned(),
    );
    inputs.arguments.insert(2, "sh".to_owned());
    let ran =
        crate::native::run_given(std::path::Path::new("/bin/sh"), None, None, &inputs).unwrap();
    assert_eq!(
        ran.stdout, "mercury 0.39\n4 quit --fast /home/test 5,10 7 none\n",
        "{ran:?}"
    );
}

// A program compared with given inputs runs the same in both: the
// interpreter and every native build get one set of inputs.
#[test]
fn accepts_a_program_compared_with_given_inputs() {
    let given = RunInputs {
        lines: vec!["1".to_owned()],
        arguments: vec!["--fast".to_owned()],
        ..RunInputs::default()
    };
    let project = TempProject::with_source("native", "let main(): i32 { return 9; }");
    if let Some((did, _, _)) = super::compare_given(&project, None, &given) {
        assert_eq!(did, Did::Returned("9".to_owned()), "{did:?}");
    }
}

// 02 §08.02.03: an asset's bytes are a constant of the build, read as the
// interpreter reads the file.
#[test]
fn accepts_reading_an_asset_natively() {
    let project = TempProject::with_source(
        "native",
        "let main(): i32 {\
           let b = Asset.bytes(\"logo\");\
           let e = Asset.bytes(\"empty\");\
           return i32.from(b[0]) + i32.from(b[2]) * 1000 + i32.fromLossy(Slice.len(b)) * 100\
             + i32.fromLossy(Slice.len(e));\
         }",
    );
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "assets": { "logo": "logo.bin", "empty": "empty.bin" } }"#,
    );
    project.write_bytes("assets/logo.bin", &[200, 0, 3]);
    project.write_bytes("assets/empty.bin", &[]);
    if let Some((did, _)) = compare_project(&project) {
        assert_eq!(did, Did::Returned("3500".to_owned()), "{did:?}");
    }
}

/// 01 §05.04.02 "Operands": a borrowed `this` of a `Copy` type read as a
/// value is a copy of the value, bound or returned, as in the interpreter.
#[test]
fn accepts_a_borrowed_copy_receiver_read_as_a_value() {
    let project = TempProject::with_files(
        "native",
        "type Point = { x: i32; }

impl Point = {
  when Copy;
  let bumped(this): i32;
  let same(this): Point;
}",
        "impl Point = {
  let bumped(this) {
    let mut held = this;
    held.x += 1;
    return held.x + this.x;
  }

  let same(this) {
    return this;
  }
}

let main(): i32 {
  let p = Point { x: 20 };
  return p.bumped() + p.same().x;
}",
    );
    if let Some((did, _, _)) = compare_printing(&project, None) {
        assert_eq!(did, Did::Returned("61".to_owned()), "{did:?}");
    }
}
