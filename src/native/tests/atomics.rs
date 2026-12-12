//! The atomic types (02 §06.04), run in the interpreter and natively.

use super::*;

#[test]
fn accepts_atomic_load_and_store() {
    returns(
        "let main(): i32 {\
           let a = AtomicI32.new(5);\
           let before = a.load();\
           a.store(9);\
           return before * 10 + a.load();\
         }",
        "59",
    );
}

#[test]
fn accepts_atomic_swap_giving_the_old_value() {
    returns(
        "let main(): u64 {\
           let a = AtomicU64.new(3);\
           let old = a.swap(8);\
           return old * 10 + a.load();\
         }",
        "38",
    );
}

#[test]
fn accepts_atomic_compare_exchange_as_ok_or_the_value_it_found() {
    returns(
        "let main(): usize {\
           let a = AtomicUsize.new(4);\
           let first: usize = match (a.compareExchange(4, 6)) { Result.Ok ok => { ok.value } Result.Err err => { 100 } };\
           let second: usize = match (a.compareExchange(4, 7)) { Result.Ok ok => { 200 } Result.Err err => { err.error } };\
           return first * 100 + second * 10 + a.load();\
         }",
        "466",
    );
}

#[test]
fn accepts_atomic_fetch_add_wrapping_at_the_maximum() {
    returns(
        "let main(): i64 {\
           let a = AtomicI32.new(2147483647);\
           let old = a.fetchAdd(1);\
           let u = AtomicU32.new(4294967295);\
           let unsigned = u.fetchAdd(2);\
           return i64.from(old) + i64.from(a.load()) + i64.from(unsigned) + i64.from(u.load());\
         }",
        "4294967295",
    );
}

#[test]
fn accepts_atomic_fetch_sub_wrapping_at_the_minimum() {
    returns(
        "let main(): u64 {\
           let a = AtomicU64.new(1);\
           let first = a.fetchSub(1);\
           let second = a.fetchSub(1);\
           if (first == 1 && second == 0) { return a.load(); }\
           return 0;\
         }",
        "18446744073709551615",
    );
}

#[test]
fn accepts_atomic_fetch_and_and_fetch_or() {
    returns(
        "let main(): i64 {\
           let a = AtomicI64.new(12);\
           let anded = a.fetchAnd(10);\
           let ored = a.fetchOr(-16);\
           return anded * 1000 + ored * 10 + a.load();\
         }",
        "12072",
    );
}

#[test]
fn accepts_atomic_bool_operations() {
    returns(
        "let main(): i32 {\
           let flag = AtomicBool.new(false);\
           let mut total = 0;\
           if (!flag.swap(true)) { total = total + 1; }\
           if (flag.load()) { total = total + 10; }\
           match (flag.compareExchange(false, true)) { Result.Ok ok => { } Result.Err err => { if (err.error) { total = total + 100; } } };\
           flag.store(false);\
           match (flag.compareExchange(false, true)) { Result.Ok ok => { total = total + 1000; } Result.Err err => { } };\
           return total;\
         }",
        "1111",
    );
}

// 02 §06.04.03: two threads swap an atomic pointer between two places;
// the pointer left points at one of them.
#[test]
fn accepts_an_atomic_pointer_swapped_from_two_threads() {
    returns(
        "let main(): i32 {\
           let mut a = 1;\
           let mut b = 2;\
           let pa = PointerMut.of(mut a);\
           let pb = PointerMut.of(mut b);\
           let shared = AtomicPtr.new(pa);\
           let swaps = AtomicI32.new(0);\
           Thread.scope((s) => {\
             s.spawn(() => { let mut i = 0; while (i < 200) { let old = shared.swap(pb); let n = swaps.fetchAdd(1); i = i + 1; } });\
             s.spawn(() => { let mut i = 0; while (i < 200) { let old = shared.swap(pa); let n = swaps.fetchAdd(1); i = i + 1; } });\
           });\
           let left = shared.load();\
           let mut seen = 0;\
           unsafe { seen = PointerMut.read(left); }\
           if ((left == pa || left == pb) && (seen == 1 || seen == 2)) { return swaps.load() + 1; }\
           return 0;\
         }",
        "401",
    );
}

// 02 §06.04.03: store, swap, and a `compareExchange` that succeeds and one
// that fails, compared by address.
#[test]
fn accepts_atomic_pointer_operations_natively() {
    returns(
        include_str!("../../../tests/fixtures/conformance/atomics/valid/atomic-ptr/src/main.sr"),
        "1111",
    );
}
