use super::*;

#[test]
fn accepts_tuples_and_destructuring_natively() {
    returns(
        "let split(n: i32): (i32, bool) { return (n / 2, n % 2 == 0); }\
         let main(): (i64, (bool, char), f64) {\
           let (half, even) = split(9);\
           let (a, (b, _)) = (half, (even, 'q'));\
           let t = (i64.from(a) * 100, (!b, 'z'), 2.5f64);\
           return t;\
         }",
        "(400, (true, 'z'), 2.5)",
    );
}

#[test]
fn accepts_unions_and_match_natively() {
    if let Some((did, _)) = compare_project(&TempProject::with_files(
        "native",
        "type Shape = | Empty | Circle { radius: i32; } | Rect { w: i32; h: i32; }",
        "let area(move s: Shape): i32 {\
           return match (s) {\
             Empty => { 0 }\
             Circle { radius: r } => { 3 * r * r }\
             Rect { w, h: 1 } => { w }\
             Rect { w, h } => { w * h }\
           };\
         }\
         let pick(n: i32): Option<i32> { return if (n > 0) { Option.Some { value: n; } } else { Option.None }; }\
         let main(): i64 {\
           let total = area(Shape.Empty) + area(Shape.Circle { radius: 2; })\
             + area(Shape.Rect { w: 5; h: 1; }) * 100 + area(Shape.Rect { w: 2; h: 3; }) * 1000;\
           let found = match (pick(4)) { Some { value } => { value } None => { -1 } };\
           let missing = match (pick(-4)) { Some { value } => { value } None => { -1 } };\
           let pair = match ((pick(1), pick(-1))) { (Option.Some { value: a }, Option.None) => { a } (x, y) => { 99 } };\
           return i64.from(total) * 1000 + i64.from(found * 10 + missing * 100 + pair);\
         }",
    )) {
        assert_eq!(did, Did::Returned("6511941".into()), "{did:?}");
    }
}

#[test]
fn accepts_unions_with_codes_and_a_niche_natively() {
    if let Some((did, _)) = compare_project(&TempProject::with_files(
        "native",
        "@repr(u16) type Status = | Ok = 200 | Created | NotFound = 404 | 500;\
         type Code = | 1 | 2 | A;",
        "let code(n: u16): u16 { return match (Status.tryFromRepr(n)) { Some { value: s } => { Status.toRepr(s) } None => { 0 } }; }\
         let deref(r: Option<View<i32>>): i32 { return match (r) { Some { value } => { value } None => { -1 } }; }\
         let main(): i32 {\
           let x = 41;\
           let some: Option<View<i32>> = Option.Some { value: x; };\
           let none: Option<View<i32>> = Option.None;\
           let codes = i32.from(code(201) + code(500) + code(404) + code(7));\
           let literal = match (Code.tryFromRepr(2)) { Some { value: c } => { Code.toRepr(c) * 10 + Code.toRepr(Code.A) } None => { 0 } };\
           return codes * 1000 + literal * 10 + deref(some) - deref(none) * 1000000;\
         }",
    )) {
        assert_eq!(did, Did::Returned("2105271".into()), "{did:?}");
    }
}

#[test]
fn accepts_record_updates_match_bindings_and_destructuring_that_destroy_natively() {
    logs(
        "type Pair = { a: Guard; b: Guard; }",
        "let pick(keep: bool): Option<Guard> { return if (keep) { Option.Some { value: Guard { id: 7; }; } } else { Option.None }; }\
         let main(): i32 {\
           let p = Pair { a: Guard { id: 1; }; b: Guard { id: 2; }; };\
           let q = Pair { a: Guard { id: 3; }; ...p };\
           let n = match (pick(true)) { Some { value } => { value.id } None => { 0 } };\
           let (left, _) = (Guard { id: 5; }, Guard { id: 6; });\
           let kept = pick(true);\
           return n;\
         }",
        "7",
        &[
            "Guard { id: 1 }",
            "Guard { id: 7 }",
            "Guard { id: 6 }",
            "Guard { id: 7 }",
            "Guard { id: 5 }",
            "Guard { id: 2 }",
            "Guard { id: 3 }",
        ],
    );
}

#[test]
fn accepts_a_loop_update_that_replaces_a_value_natively() {
    logs(
        "",
        "let main(): i32 {\
           let mut n = 0;\
           for (let mut g = Guard { id: 0; }; g.id < 2; g = Guard { id: g.id + 1; }) { n += 1; }\
           return n;\
         }",
        "2",
        &["Guard { id: 0 }", "Guard { id: 1 }", "Guard { id: 2 }"],
    );
}

#[test]
fn accepts_equality_and_ordering_of_records_and_unions_natively() {
    returns_project(
        "type P = { x: i32; y: f32; } type S = | Dot | Line { length: i32; }\
         impl P = { when Eq { let eq(this, other: P): bool; } } impl P = { when Ord { let cmp(this, other: P): Ordering; } }\
         impl S = { when Eq { let eq(this, other: S): bool; } }",
        "impl P = { when Eq { let eq(this, other) { return this.x == other.x; } } }
        impl P = { when Ord { let cmp(this, other) { if (this.x < other.x) { return Ordering.Less; } if (this.x > other.x) { return Ordering.Greater; } return Ordering.Equal; } } }
        impl S = { when Eq { let eq(this, other) { return match (this) { Dot => { match (other) { Dot => { true } Line { length } => { false } } } Line { length: a } => { match (other) { Dot => { false } Line { length: b } => { a == b } } } }; } } }
        let bit(b: bool, n: i32): i32 { return if (b) { n } else { 0 }; }
        let main(): i32 {
            let p = P { x: 1; y: 2.0; }; let q = P { x: 1; y: 3.0; }; let r = P { x: 2; y: 0.0; };
            let d: S = S.Dot; let e: S = S.Dot; let l: S = S.Line { length: 2; }; let k: S = S.Line { length: 2; };
            let o: Option<P> = Option.Some { value: P { x: 1; y: 0.0 / 0.0; }; }; let none: Option<P> = Option.None; let sp: Option<P> = Option.Some { value: P { x: 1; y: 2.0; }; }; let sq: Option<P> = Option.Some { value: P { x: 1; y: 3.0; }; };
            return bit(p == q, 1) + bit(p != r, 2) + bit(p < r, 4) + bit(r >= q, 8) + bit(p > q, 16)
              + bit(d == e, 32) + bit(d != l, 64) + bit(l == k, 128)
              + bit(o == o, 256)
              + bit(o != none, 512) + bit(sp == sq, 1024)
              + bit((1, 2.0) == (1, 2.0), 2048) + bit((1, 2.0) != (1, 3.0), 4096);
        }",
        // `Option<P>`'s derived `eq` compares through `P`'s own, which
        // reads `x` alone: `o == o` and `sp == sq` (01 §05.04.07).
        "8175",
    );
}

#[test]
fn accepts_a_record_update_that_builds_a_union_variant_natively() {
    logs(
        "type Shape = | Dot | Circle { radius: i32; mark: Guard; tag: Guard; }",
        "let main(): i32 {
            let c = Shape.Circle { radius: 1; mark: Guard { id: 1; }; tag: Guard { id: 2; }; };
            let d = Shape.Circle { mark: Guard { id: 3; }; ...c };
            return match (d) { Dot => { 0 } Circle { radius, mark, tag } => { radius * 100 + mark.id * 10 + tag.id } };
        }",
        "132",
        &["Guard { id: 1 }", "Guard { id: 2 }", "Guard { id: 3 }"],
    );
}

#[test]
fn accepts_a_union_moved_whole_on_one_path_and_in_part_on_another_natively() {
    logs(
        " type Slot = | Full { g: Guard; h: Guard; } | Empty;",
        "let eat(move s: Slot) { }\
         let take(move g: Guard) { }\
         let run(c: bool) {\
           let m = Slot.Full { g: Guard { id: 1; }; h: Guard { id: 2; }; };\
           if (c) { match (m) { Full { g, h: _ } => { take(move g); } Empty => { } }; } else { eat(move m); }\
         }\
         let main(): i32 { run(true); run(false); return 0; }",
        "0",
        &[
            "Guard { id: 1 }",
            "Guard { id: 2 }",
            "Guard { id: 2 }",
            "Guard { id: 1 }",
        ],
    );
}

// Text compares by its bytes,
// so `match` takes text patterns and `<` orders text as the interpreter does.
#[test]
fn accepts_text_comparison_and_match_on_text_natively() {
    returns(
        r#"let code(method: str): i32 {
            return match ((method, 0)) {
                ("GET", n) => { 1 } ("POST", n) => { 2 } ("", n) => { 3 } (other, n) => { 0 }
            };
        }
        let flag(b: bool, at: i32): i32 { return if (b) { at } else { 0 }; }
        let main(): i32 {
            let codes = code("GET") + code("POST") * 10 + code("") * 100 + code("PUT") * 1000 + code("GE") * 10000;
            let a = "ab";
            let same = flag(a == "ab", 1) + flag(a != "abc", 2) + flag(a == "ba", 4) + flag("" == "", 8)
                + flag("\u{e9}" != "e", 16) + flag((a, 1) == ("ab", 1), 32) + flag((a, 1) == ("b", 1), 64);
            return codes * 1000 + same;
        }"#,
        "321059",
    );
}

#[test]
fn accepts_building_and_matching_a_string_literal_variant_natively() {
    returns_project(
        "type Keyword = | \"star\" | \"ship\";",
        "let score(word: Keyword): i32 {\
           return match (word) { \"star\" => { 3 } \"ship\" => { 5 } };\
         }\
         let main(): i32 {\
           let word: Keyword = \"ship\";\
           return score(word) * 10 + score(\"star\");\
         }",
        "53",
    );
}

#[test]
fn accepts_each_kind_of_literal_variant_natively() {
    returns_project(
        "type Code = | -1 | 42;\
         type Flag = | true | false;\
         type Mark = | 'x' | 'o';",
        "let code(c: Code): i32 { return match (c) { -1 => { 1 } 42 => { 2 } }; }\
         let flag(f: Flag): i32 { return match (f) { true => { 10 } false => { 20 } }; }\
         let mark(m: Mark): i32 { return match (m) { 'x' => { 100 } 'o' => { 200 } }; }\
         let main(): i32 {\
           let c: Code = 42;\
           let f: Flag = false;\
           return code(c) + code(-1) + flag(f) + flag(true) + mark('o');\
         }",
        "233",
    );
}

#[test]
fn accepts_a_literal_variant_in_each_place_a_value_goes_natively() {
    returns_project(
        "type Keyword = | \"star\" | \"ship\";\
         type Entry = { word: Keyword; count: i32; }",
        "let score(word: Keyword): i32 {\
           return match (word) { \"star\" => { 3 } \"ship\" => { 5 } };\
         }\
         let pick(first: bool): Keyword { if (first) { return \"star\"; } return \"ship\"; }\
         let main(): i32 {\
           let entry = Entry { word: \"ship\"; count: 2; };\
           let maybe: Option<Keyword> = Option.Some { value: \"star\"; };\
           let found = match (maybe) {\
             Option.Some { value: \"star\" } => { 1000 }\
             Option.Some { value: other } => { score(other) * 1000 }\
             Option.None => { 0 }\
           };\
           return found + score(entry.word) * entry.count + score(pick(true)) + score(pick(false)) * 100;\
         }",
        "1513",
    );
}

#[test]
fn accepts_a_union_mixing_literal_and_named_variants_natively() {
    returns_project(
        "type Mode = | \"auto\" | Manual { level: i32 } | Off;",
        "let levelOf(mode: Mode): i32 {\
           return match (mode) {\
             \"auto\" => { 7 }\
             Mode.Manual { level } => { level }\
             Mode.Off => { 0 }\
           };\
         }\
         let main(): i32 {\
           let auto: Mode = \"auto\";\
           return levelOf(auto) * 100 + levelOf(Mode.Manual { level: 4; }) * 10 + levelOf(Mode.Off);\
         }",
        "740",
    );
}

// 06 §15.10 "Let-else": each binding holds for the rest of its block, and
// the `else` block leaves by `return` or `panic`.
#[test]
fn accepts_let_else_natively() {
    returns(
        "let pick(o: Option<i32>, p: (i32, i32)): i32 {\
           let (a, b) = p else { return 0; };\
           let .Some(x) = o else { panic(\"none\"); };\
           return a + b + x;\
         }\
         let inner(o: Option<i32>, flag: bool): i32 {\
           let v = match (flag) {\
             true => { let .Some(x) = o else { return -1; }; x + 1 }\
             false => { 0 }\
           };\
           return v;\
         }\
         let main(): i32 {\
           return pick(.Some(1), (2, 3)) + inner(.Some(10), true) + inner(.None, true) + inner(.None, false);\
         }",
        "16",
    );
}

#[test]
fn accepts_union_methods_called_on_a_value_typed_as_one_variant() {
    returns_project(
        "type Problem = | Missing { code: usize } | Empty;\
         impl Problem = { when Copy; }\
         impl Problem = {\
           let kind(this): usize;\
           let code(move this): usize;\
         }",
        "impl Problem = {\
           let kind(this) {\
             return match (this) { | Problem.Missing missing => { 1 } | Problem.Empty => { 2 } };\
           }\
           let code(move this) {\
             return match (this) { | Problem.Missing m => { m.code } | Problem.Empty => { 0 } };\
           }\
         }\
         let main(): usize {\
           let p = Problem.Missing { code: 7 };\
           let e = Problem.Empty;\
           let kinds = p.kind() * 10 + e.kind();\
           return kinds * 100 + p.code() + e.code();\
         }",
        "1207",
    );
}

#[test]
fn accepts_union_methods_called_on_a_variant_written_as_a_path() {
    returns_project(
        "type Problem = | Missing { code: usize } | Empty;\
         impl Problem = { let code(move this): usize; }\
         type Level = | Low = 1 | High = 2;\
         impl Level = { let weight(this): usize; }",
        "impl Problem = {\
           let code(move this) {\
             return match (this) {\
               | Problem.Missing m => { m.code }\
               | Problem.Empty => { 10 }\
             };\
           }\
         }\
         impl Level = {\
           let weight(this) {\
             return match (this) { | Level.Low => { 100 } | Level.High => { 200 } };\
           }\
         }\
         let main(): usize {\
           return Problem.Empty.code() + Level.High.weight() + Problem.Missing { code: 7 }.code();\
         }",
        "217",
    );
}

// A tuple pattern matches a view of a tuple through it, its bindings views
// of the parts, so a pair read from a map or a parameter splits without a
// copy (02 §06.01.06).
#[test]
fn accepts_a_tuple_pattern_through_a_view_natively() {
    returns_project(
        "",
        "let size(pair: (i32, String)): i32 {\
           if (pair is (n, text)) { return n + i32.fromLossy(String.len(text)); }\
           return 0;\
         }\
         let first(pairs: Vec<(i32, String)>): i32 {\
           let mut total = 0;\
           for (let pair in pairs) {\
             match (pair) { | (n, text) => { total = total + n * 10 + i32.fromLossy(String.len(text)); } };\
           }\
           return total;\
         }\
         let main(): i32 {\
           let pair = (3, String.from(\"abcd\"));\
           let pairs: Vec<(i32, String)> = Vec.from([(1, String.from(\"x\")), (2, String.from(\"yz\"))]);\
           return size(pair) * 100 + first(pairs);\
         }",
        "733",
    );
}
