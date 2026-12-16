use super::*;

// `Vec` is written in Struck over `RawBuffer`;
// it grows as it is pushed, and destroys its elements last index first,
// then frees its buffer. A vector in a destroyed value shows as a list.
#[test]
fn accepts_vectors_natively() {
    logs(
        "type Bag = { items: Vec<Guard>; } impl Bag = { let drop(mut this): unit; }",
        "impl Bag = { let drop(this) { } }\
         let main(): usize {\
           let mut v: Vec<i32> = Vec.new();\
           for (let mut k = 0; k < 10; k = k + 1) { Vec.push(mut v, k); }\
           let mut guards: Vec<Guard> = Vec.new();\
           Vec.push(mut guards, Guard { id: 1; });\
           Vec.push(mut guards, Guard { id: 2; });\
           let mut held: Vec<Guard> = Vec.new();\
           Vec.push(mut held, Guard { id: 3; });\
           let bag = Bag { items: held };\
           return Vec.len(v) * 10 + Vec.len(guards);\
         }",
        "102",
        &[
            "Bag { items: [Guard { id: 3 }] }",
            "Guard { id: 3 }",
            "Guard { id: 2 }",
            "Guard { id: 1 }",
        ],
    );
}

// Vectors order element by element, and a vector that is a prefix of
// another comes first, so a vector of `Ord` elements is a set's or a map's
// key (02 §07.06.03).
#[test]
fn accepts_vectors_in_order_natively() {
    returns(
        "let main(): i32 {\
           let a: Vec<i32> = Vec.from([1, 2]);\
           let b: Vec<i32> = Vec.from([1, 3]);\
           let c: Vec<i32> = Vec.from([1]);\
           let mut set: OrderedSet<Vec<i32>> = OrderedSet.new();\
           let _ = OrderedSet.insert(mut set, b.clone());\
           let _ = OrderedSet.insert(mut set, a.clone());\
           let _ = OrderedSet.insert(mut set, c.clone());\
           let mut out: usize = 0;\
           if (OrderedSet.first(set) is .Some(key)) { out = Vec.len(key) * 100; }\
           if (a < b) { out = out + 10; }\
           if (c < a && a.cmp(a) == Ordering.Equal) { out = out + 1; }\
           return i32.fromLossy(out);\
         }",
        "111",
    );
}

// `v[i]` reads and writes an element after a bounds check,
// `for` borrows each element in index order, `v[a..b]` is a view, and a
// `Vec` passes as a `Slice`.
#[test]
fn accepts_indexes_ranges_and_loops_over_vectors_natively() {
    returns(
        "let total(s: Slice<i32>): i32 {\
           let mut sum = 0;\
           for (let x in s) { sum = sum + x; }\
           return sum;\
         }\
         let main(): i32 {\
           let mut v: Vec<i32> = Vec.new();\
           for (let mut k = 1; k < 5; k = k + 1) { Vec.push(mut v, k); }\
           v[0] = 10;\
           for (let mut x in v) { x = x * 2; }\
           let middle = total(v[1..3]);\
           let empty = total(v[4..4]);\
           return total(v) + middle * 100 + v[3] * 10000 + empty;\
         }",
        "81038",
    );
}

#[test]
fn rejects_an_index_past_the_end_natively() {
    aborts(
        "@effects(alloc) let main(): i32 {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1);\
           return v[3];\
         }",
        "index out of bounds at src/main.sr:1:94: index 3, length 1",
    );
    aborts(
        "let total(s: Slice<i32>): i32 { return 0; }\
         @effects(alloc) let main(): i32 {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1);\
           return total(v[1..3]);\
         }",
        "index out of bounds at src/main.sr:1:143: index 3, length 1",
    );
}

// The `Vec`, `Slice` and `String` operations written in Struck
// (or lowered at the call), with the interpreter's results and order.
#[test]
fn accepts_vector_slice_and_string_operations_natively() {
    returns(
        "let main(): usize {\
           let mut v: Vec<usize> = Vec.withCapacity(2);\
           for (let mut k: usize = 0; k < 6; k = k + 1) { Vec.push(mut v, k); }\
           Vec.insert(mut v, 0, 9);\
           Vec.insert(mut v, 7, 8);\
           let removed = Vec.remove(mut v, 1);\
           let swapped = Vec.swapRemove(mut v, 0);\
           let mut more: Vec<usize> = Vec.new();\
           Vec.push(mut more, 7);\
           Vec.extend(mut v, move more);\
           let (a, b) = Slice.splitAt(v, 2);\
           let got: usize = match (Vec.get(v, 1)) { Option.Some { value: x } => { x } Option.None => { 100 } };\
           let missing: usize = match (Slice.get(v, 40)) { Option.Some { value: x } => { 1 } Option.None => { 0 } };\
           let mut text = String.from(\"ab\");\
           String.push(mut text, \"cdefghij\");\
           let total = v[0] * 1000000 + Vec.len(v) * 100000 + Slice.len(a) * 10000 + Slice.len(b) * 1000;\
           Vec.clear(mut v);\
           return total + removed * 100 + swapped * 10 + got + missing + String.len(text) * 10000000 + Vec.len(v);\
         }",
        "108725091",
    );
}

#[test]
fn rejects_vector_and_split_indexes_past_the_end_natively() {
    aborts(
        "@effects(alloc) let main(): i32 {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.insert(mut v, 1, 5);\
           return 0;\
         }",
        "index out of bounds at src/main.sr:1:66: index 1, length 0",
    );
    aborts(
        "@effects(alloc) let main(): usize {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1);\
           let (a, b) = Slice.splitAt(v, 2);\
           return Slice.len(a);\
         }",
        "index out of bounds at src/main.sr:1:100: index 2, length 1",
    );
}

// `String` and `&s[a..b]` views of text, whose ends must be on
// character boundaries; `Vec.clear` and `Vec.remove` with destructors.
#[test]
fn accepts_strings_and_text_views_natively() {
    returns(
        "@effects(alloc) let main(): usize {\
           let mut text = String.from(\"héllo\");\
           String.push(mut text, \" world\");\
           let word: str = text[0..6];\
           let tail: str = word[3..6];\
           return String.len(word) * 100 + String.len(tail) * 10 + String.len(text[12..12]);\
         }",
        "630",
    );
    aborts(
        "@effects(alloc) let main(): usize {\
           let text = String.from(\"héllo\");\
           let cut: str = text[0..2];\
           return String.len(cut);\
         }",
        "panic at src/main.sr:1:88: byte 2 is not on a character boundary",
    );
}

#[test]
fn accepts_clearing_and_removing_guards_natively() {
    logs(
        "",
        "let main(): i32 {\
           let mut guards: Vec<Guard> = Vec.new();\
           for (let mut k = 1; k < 5; k = k + 1) { Vec.push(mut guards, Guard { id: k; }); }\
           let second = Vec.remove(mut guards, 1);\
           Vec.clear(mut guards);\
           Vec.push(mut guards, Guard { id: 9; });\
           return second.id;\
         }",
        "2",
        &[
            "Guard { id: 4 }",
            "Guard { id: 3 }",
            "Guard { id: 1 }",
            "Guard { id: 2 }",
            "Guard { id: 9 }",
        ],
    );
}

// An `Array` is `N` elements in place: filled, indexed with a
// bounds check, looped over, and passed as a `Slice`.
#[test]
fn accepts_arrays_natively() {
    returns(
        "let total(s: Slice<i64>): i64 {\
           let mut sum: i64 = 0;\
           for (let x in s) { sum = sum + x; }\
           return sum;\
         }\
         let main(): i64 {\
           let mut a: Array<i64, 5> = Array.filled(3);\
           a[1] = 10;\
           for (let mut x in a) { x = x + 1; }\
           let mut bonus: i64 = 0;\
           if (Array.len(a) == 5) { bonus = 1000000; }\
           return total(a) * 100 + total(a[1..3]) + bonus;\
         }",
        "1002715",
    );
    aborts(
        "let main(): i64 {\
           let a: Array<i64, 2> = Array.filled(3);\
           let mut i: usize = 0;\
           for (let k in 0..5) { i = k; }\
           return a[i];\
         }",
        "index out of bounds at src/main.sr:1:117: index 4, length 2",
    );
}

// A `Vec` transformation alone keeps the
// interpreter's order: `filter` tests every element before it destroys
// the ones it drops; `find`, `any` and `all` destroy the others in index
// order once one decides.
#[test]
fn accepts_vec_transformations_alone_in_the_interpreters_order_natively() {
    logs(
        "",
        "let make(n: i32): Vec<Guard> { let mut v: Vec<Guard> = Vec.new(); for (let mut k = 0; k < n; k = k + 1) { Vec.push(mut v, Guard { id: k; }); } return v; }\
         let main(): i32 {\
           let kept = Vec.filter(make(5), (g: Guard) => { return g.id % 2 == 0; });\
           let f = Vec.find(make(4), (g: Guard) => { return g.id == 2; });\
           let a = Vec.any(make(4), (g: Guard) => { return g.id == 1; });\
           let b = Vec.all(make(3), (g: Guard) => { return g.id < 1; });\
           let c = Vec.count(make(3));\
           let n = Vec.len(kept);\
           let fid = match (f) { Some { value: g } => { g.id } None => { 9 } };\
           return i32.fromLossy(n) * 1000 + fid * 100 + (if (a) { 10 } else { 0 }) + (if (b) { 1 } else { 0 }) + i32.fromLossy(c) * 10000;\
         }",
        "33210",
        &[
            "Guard { id: 1 }", "Guard { id: 3 }", "Guard { id: 0 }", "Guard { id: 1 }",
            "Guard { id: 3 }", "Guard { id: 0 }", "Guard { id: 1 }", "Guard { id: 2 }",
            "Guard { id: 3 }", "Guard { id: 0 }", "Guard { id: 1 }", "Guard { id: 2 }",
            "Guard { id: 0 }", "Guard { id: 1 }", "Guard { id: 2 }", "Guard { id: 2 }",
            "Guard { id: 4 }", "Guard { id: 2 }", "Guard { id: 0 }",
        ],
    );
}

// `sortBy` computes each key once in index order and destroys
// the keys last first; `retain` destroys what it rejects at once.
#[test]
fn accepts_vec_sort_by_and_retain_natively() {
    logs(
        "impl Guard = { when Ord; }",
        "impl Guard = { when Ord { let cmp(this, other) { return if (this.id < other.id) { Ordering.Less } else if (this.id == other.id) { Ordering.Equal } else { Ordering.Greater }; } } }\
         let main(): i32 {\
           let mut v: Vec<Guard> = Vec.new();\
           Vec.push(mut v, Guard { id: 3; }); Vec.push(mut v, Guard { id: 1; });\
           Vec.push(mut v, Guard { id: 4; }); Vec.push(mut v, Guard { id: 1; });\
           Vec.push(mut v, Guard { id: 5; });\
           Vec.sortBy(mut v, (g: Guard) => { return Guard { id: 10 - g.id; }; });\
           let mut n: Vec<i32> = Vec.new();\
           for (let mut k = 0; k < 6; k = k + 1) { Vec.push(mut n, (k * 7) % 5); }\
           Vec.sortBy(mut n, (x: i32) => { return x; });\
           Vec.retain(mut v, (g: Guard) => { return g.id != 1; });\
           return v[0].id * 100 + v[1].id * 10 + v[2].id + n[0] * 1000 + n[5] * 10000;\
         }",
        "40543",
        &[
            "Guard { id: 5 }", "Guard { id: 9 }", "Guard { id: 6 }", "Guard { id: 9 }",
            "Guard { id: 7 }", "Guard { id: 1 }", "Guard { id: 1 }", "Guard { id: 3 }",
            "Guard { id: 4 }", "Guard { id: 5 }",
        ],
    );
}

// `Vec.map` alone holds its source's buffer and the new one, both
// counted. `sortBy`'s scratch keys and indexes aren't counted, as in the
// interpreter, so it fits a budget of one live allocation.
#[test]
fn accepts_vec_map_and_sort_by_within_the_interpreters_budget_natively() {
    for (budget, source, value) in [
        (
            2,
            "let main(): i32 {\
               let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); Vec.push(mut v, 2);\
               let w: Vec<i32> = Vec.map(move v, (x: i32) => { return x * 2; });\
               return w[0] * 10 + w[1];\
             }",
            "24",
        ),
        (
            1,
            "let main(): i32 {\
               let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 3); Vec.push(mut v, 1); Vec.push(mut v, 2);\
               Vec.sortBy(mut v, (x: i32) => { return x; });\
               return v[0] * 100 + v[1] * 10 + v[2];\
             }",
            "123",
        ),
    ] {
        let project = TempProject::with_source("native", source);
        if let Some((did, _)) = compare_within(&project, Some(budget)) {
            assert_eq!(did, Did::Returned(value.to_owned()), "{source}: {did:?}");
        }
    }
}

/// `String`s compare by their
/// text, like `str`, also through views and inside a tuple.
#[test]
fn accepts_string_equality_natively() {
    returns(
        r#"let flag(b: bool, at: i32): i32 { return if (b) { at } else { 0 }; }
        let main(): i32 {
            let a = String.from("ab");
            let b = String.from("ab");
            let c = String.from("abc");
            let empty = String.new();
            let ra: View<String> = a;
            let rb: View<String> = b;
            return flag(a == b, 1) + flag(a != c, 2) + flag(a == c, 4) + flag(empty == String.new(), 8)
                + flag((ra, 1) == (rb, 1), 16) + flag(ra == rb, 32);
        }"#,
        "59",
    );
}

// A `try` form checks its index at the call too (04 §11.02).
#[test]
fn rejects_a_try_insert_past_the_end_natively() {
    aborts(
        "@effects(alloc) let main(): i32 {\
           let mut v: Vec<i32> = Vec.new();\
           let r = Vec.tryInsert(mut v, 1, 5);\
           return 0;\
         }",
        "index out of bounds at src/main.sr:1:74: index 1, length 0",
    );
    let project = TempProject::with_files(
        "native",
        "type P = { x: i32; }",
        "@effects(alloc) let main(): i32 {\
           let mut t: Table<P> = Table.new();\
           let r = Table.tryInsert(mut t, 2, P { x: 1; });\
           return 0;\
         }",
    );
    if let Some((did, _)) = compare_project(&project) {
        let report = "index out of bounds at src/main.sr:1:76: index 2, length 0";
        assert_eq!(did, Did::Aborted(report.to_owned()), "{did:?}");
    }
}

// An allocation inside a prelude body that fails names the call in the
// program that ran the body, as the interpreter does (04 §11.02): directly,
// through a body that calls another, and after a step's function has run.
#[test]
fn accepts_an_out_of_memory_abort_in_a_prelude_body_naming_the_call_natively() {
    for (budget, source, report) in [
        (
            0,
            "@effects(alloc) let main(): i32 { let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); return v[0]; }",
            "out of memory at src/main.sr:1:68",
        ),
        (
            1,
            "@effects(alloc) let main(): i32 { let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); let w: Vec<i32> = Vec.map(move v, (x: i32) => { return x * 2; }); return w[0]; }",
            "out of memory at src/main.sr:1:106",
        ),
        (
            1,
            "@effects(alloc) let main(): i32 { let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); let w = Slice.filter(v, (x: i32) => { return Vec.len(v) > 0; }); return w[0]; }",
            "out of memory at src/main.sr:1:96",
        ),
    ] {
        let project = TempProject::with_source("native", source);
        if let Some((did, _)) = compare_within(&project, Some(budget)) {
            assert_eq!(did, Did::Aborted(report.to_owned()), "{source}: {did:?}");
        }
    }
}

// An owned string compares with a `str` by its text, in either order
// (02 §07.06.05).
#[test]
fn accepts_string_equal_to_str() {
    returns(
        "let main(): i32 {\
           let s = String.from(\"red\");\
           let mut n = 0;\
           if (s == \"red\") { n = n + 1; }\
           if (s == \"blue\") { n = n + 10; }\
           if (s != \"blue\") { n = n + 100; }\
           if (s != \"red\") { n = n + 1000; }\
           let r: View<String> = s;\
           if (r == \"red\") { n = n + 10000; }\
           return n;\
         }",
        "10101",
    );
}

#[test]
fn accepts_str_equal_to_string() {
    returns(
        "let main(): i32 {\
           let s = String.from(\"red\");\
           let word: str = \"red\";\
           let mut n = 0;\
           if (word == s) { n = n + 1; }\
           if (\"blue\" == s) { n = n + 10; }\
           if (\"blue\" != s) { n = n + 100; }\
           if (word != s) { n = n + 1000; }\
           return if (s == \"red\") { n } else { 0 };\
         }",
        "101",
    );
}

// 02 §06.01.07 "`SliceMut<T>`": the halves of `splitAtMut`, the parts of
// `chunksMut` and a `SliceMut<T>` result write the list, natively as
// interpreted.
#[test]
fn accepts_slice_mut_writes_natively() {
    returns(
        "let front(mut items: Vec<i32>, n: usize): SliceMut<i32> { return items[0..n]; }\
         let main(): i32 {\
           let mut v: Vec<i32> = Vec.new();\
           for (let mut k: i32 = 1; k < 7; k = k + 1) { Vec.push(mut v, k); }\
           let (left, right) = Slice.splitAtMut(mut v, 3);\
           for (let mut x in left) { x = x * 10; }\
           right[0] = 0;\
           for (let c in Slice.chunksMut(mut v, 2)) { c[0] = c[0] + 1; }\
           let head = front(mut v, 1);\
           head[0] = head[0] + 100;\
           let mut total = 0;\
           for (let x in v) { total = total + x; }\
           return total;\
         }",
        "174",
    );
}

// An array literal builds its elements left to right (02 §07.03.01),
// nested and of owned elements too.
#[test]
fn accepts_array_literals_natively() {
    returns(
        r#"let main(): i32 {
            let grid = [[1, 2], [3, 4]];
            let names = [String.from("a"), String.from("bc")];
            let none: Array<i32, 0> = [];
            return grid[1][0] + grid[0][1] + i32.fromLossy(String.len(names[1])) + i32.fromLossy(Array.len(none));
        }"#,
        "7",
    );
}

// An element read before its literal's type is fixed builds: the
// `Index` impl's `Output` is the element's open type (01 §05.06).
#[test]
fn accepts_an_element_read_while_its_type_is_open_natively() {
    returns(
        "let main(): i32 { let mut v = Vec.new(); Vec.push(mut v, 2); \
         let x = v[0]; let a = [3, 4]; let y = a[1]; return x + y; }",
        "6",
    );
}

// `Vec.from(a)` moves each element of the array in, in index order, with
// one allocation (02 §07.06.03).
#[test]
fn accepts_a_vec_from_an_array_literal_natively() {
    returns(
        r#"let main(): i32 {
            let more = Vec.from([1, 5, 9]);
            let names = Vec.from([String.from("a"), String.from("bc")]);
            let none: Vec<i32> = Vec.from([]);
            return more[2] + i32.fromLossy(Vec.len(more) + String.len(names[1]) + Vec.len(none));
        }"#,
        "14",
    );
}

// Past 16 elements `Array.filled` and `Vec.from` lower to a loop over the
// indices (04 §11.02.15): each element still moves in once, in order.
#[test]
fn accepts_a_long_array_filled_and_vec_from_natively() {
    returns(
        r#"let main(): usize {
            let a: Array<u8, 4096> = Array.filled(7u8);
            let v = Vec.from(a);
            let names = Vec.from([String.from("a"), String.from("b"), String.from("c"), String.from("d"),
              String.from("e"), String.from("f"), String.from("g"), String.from("h"),
              String.from("i"), String.from("j"), String.from("k"), String.from("l"),
              String.from("m"), String.from("n"), String.from("o"), String.from("p"),
              String.from("qr")]);
            return Vec.len(v) + usize.from(v[4095]) + String.len(names[16]) + Vec.len(names);
        }"#,
        "4122",
    );
    if let Some((did, destroyed)) = drops(
        "",
        "let main(): usize {
  let guards = Vec.from([Guard { id: 1; }, Guard { id: 2; }, Guard { id: 3; }, Guard { id: 4; },
    Guard { id: 5; }, Guard { id: 6; }, Guard { id: 7; }, Guard { id: 8; }, Guard { id: 9; },
    Guard { id: 10; }, Guard { id: 11; }, Guard { id: 12; }, Guard { id: 13; }, Guard { id: 14; },
    Guard { id: 15; }, Guard { id: 16; }, Guard { id: 17; }]);
  return Vec.len(guards);
}",
    ) {
        assert_eq!(did, Did::Returned("17".to_owned()), "{did:?}");
        assert_eq!(
            destroyed.len(),
            17,
            "each guard is destroyed once {destroyed:?}"
        );
    }
}

// 01 §05.04: `d[i]` on a type with its own `Index` and `IndexMut` impls
// calls them, read and written, as the interpreter does.
#[test]
fn accepts_indexing_a_user_type_natively() {
    returns_fixture("collections/valid/deque-index", "2390");
    returns_project(
        "type Grid = { a: i32; b: i32; c: i32; }\
         impl Grid = { when Index<usize> { type Output = i32; let index(this, at: usize): View<i32>; } }\
         impl Grid = { when IndexMut<usize> { type Output = i32; let indexMut(mut this, at: usize): ViewMut<i32>; } }",
        "impl Grid = { when Index<usize> { let index(this, at) {\
           return if (at == 0) { this.a } else if (at == 1) { this.b } else { this.c };\
         } } }\
         impl Grid = { when IndexMut<usize> { let indexMut(this, at) {\
           return if (at == 0) { this.a } else if (at == 1) { this.b } else { this.c };\
         } } }\
         let main(): i32 {\
           let mut g = Grid { a: 10; b: 20; c: 30; };\
           g[2] = 7;\
           g[0] += 5;\
           return g[0] * 100 + g[1] + g[2];\
         }",
        "1527",
    );
}

// A union that holds itself through a `Vec` of records has the layout
// its facts give (04 §11.03 "Layout rules"), though each type is lowered
// while the other is.
#[test]
fn accepts_a_union_that_holds_itself_through_a_vec_of_records() {
    returns_project(
        "type Node = | Leaf { value: i64 } | Many { items: Vec<Entry> }\
         type Entry = { name: String; node: Node; }",
        "let main(): i32 {\
           let mut items: Vec<Entry> = Vec.new();\
           Vec.push(mut items, Entry { name: String.from(\"a\"); node: Node.Leaf { value: 3 }; });\
           let tree = Node.Many { items: items };\
           return match (tree) {\
             | .Leaf { value } => { 1 }\
             | .Many { items: held } => { i32.fromLossy(Vec.len(held)) }\
           };\
         }",
        "1",
    );
}
