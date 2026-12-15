use super::*;

#[test]
fn accepts_generic_functions_once_per_type_natively() {
    if let Some((did, _)) = compare_project(&TempProject::with_files(
        "native",
        "type Pair<T> = { first: T; second: T; }",
        "let id<T>(move x: T): T { return x; }\
         let twice<T: Copy>(x: T): Pair<T> { return Pair { first: id(x); second: x; }; }\
         let pick<T>(move p: Pair<T>, first: bool): T { if (first) { return p.first; } return p.second; }\
         let main(): i64 {\
           let a = id(40i64);\
           let b = if (id(true)) { 1i64 } else { 0i64 };\
           let p = twice(1i64);\
           let q = pick(Pair { first: 7i32; second: 9i32; }, false);\
           return a + b + p.first + p.second + i64.from(q);\
         }",
    )) {
        assert_eq!(did, Did::Returned("52".into()), "{did:?}");
    }
}

#[test]
fn accepts_turbofish_nested_and_static_generic_calls_natively() {
    returns_project(
        "type Box2<T> = { value: T; }\
         impl<T> Box2<T> = { let make(move value: T): Box2<T>; let with<U>(this, move other: U): U; }",
        "impl<T> Box2<T> = {\
           let make(value) { return Box2 { value: value; }; }\
           let with<U>(this, other) { return other; }\
         }\
         let size<T>(): i64 { return 1; }\
         let outer<T: Copy>(x: T): T {\
           let inner(y: T): T { return y; }\
           let both<U>(a: T, move b: U): U { return b; }\
           let k = both(inner(x), 5i64);\
           return inner(x);\
         }\
         let main(): i64 {\
           let b = Box2.make(30i64);\
           let c: Box2<bool> = Box2.make(true);\
           let t = if (c.value) { 1i64 } else { 0i64 };\
           return size::<bool>() + outer(b.value) + outer(2i64) + b.with::<i64>(7) + t;\
         }",
        "41",
    );
}

#[test]
fn accepts_function_values_natively() {
    returns(
        "let add(a: i32, b: i32): i32 { return a + b; }\
         let mul(a: i32, b: i32): i32 { return a * b; }\
         let id<T>(move x: T): T { return x; }\
         let apply<F: Fn(i32, i32) -> i32>(move f: F, x: i32): i32 { return f(x, x); }\
         let main(): i32 {\
           let pick = add;\
           let own = id::<i32>;\
           let local(n: i32): i32 { return n + 100; }\
           let l = local;\
           return apply(pick, 3) + apply(mul, 2) + own(5) + l(1) + pick(1, 1);\
         }",
        "118",
    );
}

#[test]
fn accepts_methods_and_destructors_of_generic_types_natively() {
    logs(
        " type Holder<T> = { item: T; tag: i32; }\
         impl<T> Holder<T> = { let get(this): View<T>; let put(mut this, move item: T): unit; let drop(mut this): unit; }",
        "impl<T> Holder<T> = {\
           let get(this) { return this.item; }\
           let put(this, item) { this.item = item; }\
           let drop(this) { }\
         }\
         let main(): i32 {\
           let mut h = Holder { item: Guard { id: 1; }; tag: 5; };\
           h.put(Guard { id: 2; });\
           let n = Holder { item: 3i32; tag: 6; };\
           return h.get().id + n.get() + h.tag;\
         }",
        "10",
        &[
            "Guard { id: 1 }",
            "Holder { item: 3, tag: 6 }",
            "Holder { item: Guard { id: 2 }, tag: 5 }",
            "Guard { id: 2 }",
        ],
    );
}

// Two impls of one generic trait on one type: each call runs
// the impl the checker picked, written or inherited, on a value, through a
// bound and through `&dyn`.
#[test]
fn accepts_two_impls_of_a_generic_trait_on_one_type_natively() {
    returns_project(
        "type Meters = { value: i32; }\
         @dyn trait Grow<T> = {\
            let grow(this, move by: T): i32;\
            let growTwice(this, move by: T): i32 { return this.grow(move by) * 2; }\
         }\
         impl Meters = { when Grow<i32> { let grow(this, by: i32): i32; } }\
         impl Meters = { when Grow<bool> { let grow(this, by: bool): i32; } }",
        "impl Meters = { when Grow<i32> { let grow(this, by) { return this.value + by; } } }
        impl Meters = { when Grow<bool> { let grow(this, by) { return this.value; } } }
        let viaBound<M: Grow<bool>>(item: M): i32 { return item.growTwice(true); }
        let viaDyn(item: dyn Grow<i32>): i32 { return item.grow(5); }
        let main(): i32 {
            let m: Meters = { value: 1; }; let n: Meters = { value: 1; };
            return m.grow(3) * 100 + n.grow(true) * 10 + m.growTwice(3) + n.growTwice(true)
                + viaBound(m) * 1000 + viaDyn(m) * 10000;
        }",
        "62420",
    );
}

// A read of a `Copy` type is its copy (02 §06.01.06 "Modes"): a caller
// that holds the trait's read of `U` passes the value the impl takes.
#[test]
fn accepts_an_impl_taking_by_value_a_copy_type_the_trait_reads_natively() {
    returns_project(
        "type Meters = { value: i32; }\
         trait Conv<T> = { let conv(value: T): Self; }\
         impl Meters = { when Conv<i32> { let conv(value: i32): Meters; } }",
        "impl Meters = { when Conv<i32> { let conv(value: i32): Meters { return Meters { value: value; }; } } }\
         let make<S: Conv<U>, U>(u: U): S { return S.conv(u); }\
         let main(): i32 { let m: Meters = make(20); return m.value + Meters.conv(1).value; }",
        "21",
    );
}

#[test]
fn accepts_a_function_reading_a_copy_value_where_a_bound_reads_it_through_a_reference_natively() {
    returns_project(
        "",
        "let isAlive(h: f32): bool { return h > 0.0; }\
         let double(n: i64): i64 { return n * 2; }\
         let main(): i64 { let mut v: Vec<f32> = Vec.new(); \
           Vec.push(mut v, 1.0); Vec.push(mut v, -1.0); Vec.push(mut v, 2.0); \
           let mut w: Vec<i64> = Vec.new(); Vec.push(mut w, 20); \
           let alive = Slice.filter(v, isAlive) |> Vec.count(); \
           return i64.fromLossy(alive) + Vec.sum(Slice.map(w, double)); }",
        "42",
    );
}

#[test]
fn accepts_a_lambda_reading_a_copy_value_through_two_references_natively() {
    returns_project(
        "",
        "let main(): i64 { let mut v: Vec<i64> = Vec.new(); \
           Vec.push(mut v, 20); Vec.push(mut v, 1); Vec.push(mut v, 30); \
           let big = Slice.sequence(v) |> Sequence.filter((x: i64) => { return x > 10 && x % 2 == 0; }) |> Sequence.count(); \
           return i64.fromLossy(big); }",
        "2",
    );
}

#[test]
fn accepts_comparing_generic_values_that_are_scalars_natively() {
    returns_project(
        "type Pair<K> = { key: K; n: i32; }",
        "let same<K: Eq>(a: K, b: K): bool { return a == b; }\
         let first<K: Eq>(v: Vec<Pair<K>>, b: K): bool { return v[0].key == b && b == v[0].key; }\
         let below<K: Ord>(a: K, b: K): bool { return a < b; }\
         let main(): i32 {\
           let mut v: Vec<Pair<u64>> = Vec.new();\
           Vec.push(mut v, Pair { key: 3; n: 1; });\
           let s = if (same(3u64, 3u64) && !same(4i32, 5i32)) { 1 } else { 0 };\
           let f = if (first(v, 3u64)) { 2 } else { 0 };\
           let b = if (below(1i8, 2i8) && !below(5u32, 2u32)) { 4 } else { 0 };\
           return s + f + b;\
         }",
        "7",
    );
}

// A field of type `unit` has no debug type, so the record's debug
// information leaves it out, and a reference to one points at no value
// (04 §11.02.04).
#[test]
fn accepts_a_generic_record_with_a_unit_field_natively() {
    returns_project(
        "type Pair<K, V> = { key: K; value: V; }",
        "let nothing<T>(v: Vec<T>): unit { let first = v[0]; return (); }\
         let main(): i32 {\
           let p: Pair<i32, unit> = Pair { key: 5; value: (); };\
           let mut v: Vec<Pair<i32, unit>> = Vec.new();\
           Vec.push(mut v, move p);\
           let mut units: Vec<unit> = Vec.new();\
           Vec.push(mut units, ());\
           nothing(units);\
           return v[0].key;\
         }",
        "5",
    );
}
