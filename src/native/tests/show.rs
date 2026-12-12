//! The prelude's `Show` impls (02 §07.06), natively and interpreted.

use super::{prints, prints_project, returns_project};

// Each line shows one value through `Show.show` and prints it.
fn shown(values: &[(&str, &str)]) -> String {
    let mut body = String::new();
    for (i, (ty, value)) in values.iter().enumerate() {
        body.push_str(&format!(
            "let v{i}: {ty} = {value}; let mut out{i} = String.new(); v{i}.show(mut out{i}); print(out{i});\n"
        ));
    }
    format!("let main(): i32 {{\n{body}return 0;\n}}")
}

// The bounds of each type.
#[test]
fn accepts_show_for_every_integer_type() {
    let values = [
        ("i8", "-128i8", "-128"),
        ("i8", "127i8", "127"),
        ("i16", "-32768i16", "-32768"),
        ("i16", "32767i16", "32767"),
        ("i32", "-2147483648i32", "-2147483648"),
        ("i32", "2147483647i32", "2147483647"),
        ("i64", "-9223372036854775808i64", "-9223372036854775808"),
        ("i64", "9223372036854775807i64", "9223372036854775807"),
        (
            "i128",
            "-170141183460469231731687303715884105727i128 - 1",
            "-170141183460469231731687303715884105728",
        ),
        (
            "i128",
            "170141183460469231731687303715884105727i128",
            "170141183460469231731687303715884105727",
        ),
        ("isize", "-9223372036854775808isize", "-9223372036854775808"),
        ("isize", "9223372036854775807isize", "9223372036854775807"),
        ("u8", "0u8", "0"),
        ("u8", "255u8", "255"),
        ("u16", "65535u16", "65535"),
        ("u32", "4294967295u32", "4294967295"),
        ("u64", "18446744073709551615u64", "18446744073709551615"),
        ("u128", "0u128", "0"),
        (
            "u128",
            "170141183460469231731687303715884105728u128",
            "170141183460469231731687303715884105728",
        ),
        (
            "u128",
            "340282366920938463463374607431768211455u128",
            "340282366920938463463374607431768211455",
        ),
        ("usize", "18446744073709551615usize", "18446744073709551615"),
        ("i32", "-7", "-7"),
        ("u32", "1000", "1000"),
    ];
    let typed: Vec<(&str, &str)> = values.iter().map(|(ty, value, _)| (*ty, *value)).collect();
    let lines: Vec<&str> = values.iter().map(|(_, _, text)| *text).collect();
    prints(&shown(&typed), &lines);
}

#[test]
fn accepts_show_for_bool_char_and_text() {
    prints(
        "let main(): i32 {
            let mut out = String.new();
            true.show(mut out);
            false.show(mut out);
            'a'.show(mut out);
            'é'.show(mut out);
            '€'.show(mut out);
            '😀'.show(mut out);
            let word: str = \" word \";
            word.show(mut out);
            let owned = String.from(\"owned\");
            owned.show(mut out);
            print(out);
            return 0;
        }",
        &["truefalseaé€😀 word owned"],
    );
}

#[test]
fn accepts_show_through_a_reference_and_a_box() {
    prints(
        "let main(): i32 {
            let mut out = String.new();
            let n = 42;
            let r: View<i32> = n;
            r.show(mut out);
            let rr: View<i32> = r;
            rr.show(mut out);
            let b = Box.new(-5i64);
            b.show(mut out);
            let d: View<dyn Show> = n;
            d.show(mut out);
            print(out);
            return 0;
        }",
        &["4242-542"],
    );
}

// A project type implements `Show` and goes through the prelude's `View<T>` impl.
#[test]
fn accepts_show_for_a_project_type() {
    prints_project(
        "type Point = { x: i32; y: i32; } impl Point = { when Show; }",
        "impl Point = { when Show { let show(this, out) {
            this.x.show(out);
            String.push(out, \",\");
            this.y.show(out);
        } } }
        let main(): i32 {
            let p = Point { x: 3; y: -4; };
            let r: View<Point> = p;
            let mut out = String.new();
            r.show(mut out);
            print(out);
            return 0;
        }",
        &["3,-4"],
    );
}

// The shortest digits that read back as the same value of the type, plain
// for exponents from -5 to 16 and with `e` outside them (02 §07.06).
#[test]
fn accepts_show_for_floats() {
    let values = [
        ("f64", "0.0", "0.0"),
        ("f64", "-0.0", "-0.0"),
        ("f64", "1.0", "1.0"),
        ("f64", "0.1", "0.1"),
        ("f64", "-2.5", "-2.5"),
        ("f64", "123456.5", "123456.5"),
        ("f64", "0.00001", "0.00001"),
        ("f64", "0.000001", "1.0e-6"),
        ("f64", "1e-7", "1.0e-7"),
        ("f64", "1e16", "10000000000000000.0"),
        ("f64", "1e17", "1.0e17"),
        ("f64", "1.5e300", "1.5e300"),
        ("f64", "5e-324", "5.0e-324"),
        ("f64", "1.7976931348623157e308", "1.7976931348623157e308"),
        ("f64", "-1.7976931348623157e308", "-1.7976931348623157e308"),
        ("f64", "f64.from(0.1f32)", "0.10000000149011612"),
        // 2^-24: 16 digits read back only when the tie rounds up.
        ("f64", "0.000000059604644775390625", "5.960464477539063e-8"),
        ("f64", "zero64() / zero64()", "nan"),
        ("f64", "1.0 / zero64()", "inf"),
        ("f64", "-1.0 / zero64()", "-inf"),
        ("f32", "0.0f32", "0.0"),
        ("f32", "-0.0f32", "-0.0"),
        ("f32", "0.1f32", "0.1"),
        ("f32", "123456.5f32", "123456.5"),
        ("f32", "16777216.0f32", "16777216.0"),
        ("f32", "1e-7f32", "1.0e-7"),
        ("f32", "1e-45f32", "1.0e-45"),
        ("f32", "3.4028235e38f32", "3.4028235e38"),
        ("f32", "-3.4028235e38f32", "-3.4028235e38"),
        ("f32", "zero32() / zero32()", "nan"),
        ("f32", "1.0f32 / zero32()", "inf"),
        ("f32", "-1.0f32 / zero32()", "-inf"),
    ];
    let typed: Vec<(&str, &str)> = values.iter().map(|(ty, value, _)| (*ty, *value)).collect();
    let lines: Vec<&str> = values.iter().map(|(_, _, text)| *text).collect();
    let source = format!(
        "let zero64(): f64 {{ return 0.0; }}\nlet zero32(): f32 {{ return 0.0f32; }}\n{}",
        shown(&typed)
    );
    prints(&source, &lines);
}

// `String.of`, `with` and `withText` build a text from pieces (02 §07.06).
#[test]
fn accepts_string_of_and_with() {
    prints(
        "let main(): i32 {
            let n = 42;
            let word: str = \"ab\";
            let x = 2.5;
            let s = String.withText(String.with(String.withText(String.with(String.of(n), word), \" \"), x), \"!\");
            print(s);
            let yes = true;
            let shown = String.of(yes);
            print(shown);
            return 0;
        }",
        &["42ab 2.5!", "true"],
    );
}

// A literal with parts (06 §15.09) builds its text from a
// `str`, a `String`, an integer, a float, a `bool` and a field.
#[test]
fn accepts_an_interpolated_string() {
    prints_project(
        "type Disk = { name: String; size: i32; }",
        "let main(): i32 {
            let abc = \"Aaaa\";
            let s: String = \"{abc} is awesome!\";
            print(s);
            let row = Disk { name: String.from(\"disk\"); size: 3; };
            let ok = true;
            let x = 1.5;
            let line = \"{row.name}: {row.size} of {x}, {ok} \\{done}\";
            print(line);
            return 0;
        }",
        &["Aaaa is awesome!", "disk: 3 of 1.5, true {done}"],
    );
}

// Parts are read left to right, so a part sees what the code before the
// literal left; the literal itself has no side effect.
#[test]
fn accepts_parts_evaluated_left_to_right() {
    prints(
        "let main(): i32 {
            let mut n = 1;
            let first = \"{n}\";
            n = n + 1;
            let both = \"{first} then {n}, {n}{n}\";
            print(both);
            return 0;
        }",
        &["1 then 2, 22"],
    );
}

// `IoError` shows and compares from its parts natively as interpreted
// (02 §08.02, 01 §05.04.07).
#[test]
fn accepts_io_error_shown_and_compared_natively() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/conformance/run/valid/io-error-variants/src/main.sr"),
    )
    .unwrap();
    returns_project(
        "",
        &source,
        "\"NotFound PermissionDenied EndOfInput Interrupted Other { code: 28 } true false false\"",
    );
}
