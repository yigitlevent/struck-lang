//! `Rc`, `Weak`, `Cell`, `RefCell`, `Arc` and `WeakArc` (02 §06.04), run in
//! the interpreter and natively.

use super::*;

#[test]
fn accepts_rc_clone_and_drop_in_any_order() {
    accepts_rc_clone_and_drop_in_any_order_with(&|source| source.to_owned());
}

fn accepts_rc_clone_and_drop_in_any_order_with(shared: &dyn Fn(&str) -> String) {
    logs(
        "",
        &shared(
            "let release(move r: Rc<Guard>) { }\
         @effects(alloc) let main(): usize {\
           let a = Rc.new(Guard { id: 1; });\
           let b = a.clone();\
           let c = b.clone();\
           let before = Rc.strongCount(a);\
           release(move b);\
           let after = Rc.strongCount(c);\
           return before * 10 + after;\
         }",
        ),
        "32",
        &["Guard { id: 1 }"],
    );
}

#[test]
fn accepts_weak_upgrade_before_and_after_the_last_owner_is_dropped() {
    accepts_weak_upgrade_before_and_after_the_last_owner_is_dropped_with(&|source| {
        source.to_owned()
    });
}

fn accepts_weak_upgrade_before_and_after_the_last_owner_is_dropped_with(
    shared: &dyn Fn(&str) -> String,
) {
    logs(
        "",
        &shared("let release(move r: Rc<Guard>) { }\
         let alive(w: Weak<Guard>): bool {\
           return match (Weak.upgrade(w)) { Option.Some some => { true } Option.None => { false } };\
         }\
         @effects(alloc) let main(): i32 {\
           let a = Rc.new(Guard { id: 7; });\
           let w = Rc.downgrade(a);\
           let before = alive(w);\
           release(move a);\
           let after = alive(w);\
           if (before && !after) { return 1; }\
           return 0;\
         }"),
        "1",
        &["Guard { id: 7 }"],
    );
}

#[test]
fn accepts_rc_get_mut_only_with_one_owner() {
    accepts_rc_get_mut_only_with_one_owner_with(&|source| source.to_owned());
}

fn accepts_rc_get_mut_only_with_one_owner_with(shared: &dyn Fn(&str) -> String) {
    returns(
        &shared("let set(mut r: Rc<i32>, n: i32): bool {\
           match (Rc.getMut(r)) { Option.Some some => { some.value = n; return true; } Option.None => { return false; } };\
         }\
         let read(move r: Rc<i32>): i32 {\
           return match (Rc.tryUnwrap(move r)) { Result.Ok ok => { ok.value } Result.Err err => { -1 } };\
         }\
         @effects(alloc) let main(): i32 {\
           let mut a = Rc.new(1);\
           let b = a.clone();\
           let shared = set(mut a, 5);\
           let shared_read = read(move b);\
           let alone = set(mut a, 9);\
           let w = Rc.downgrade(a);\
           let watched = set(mut a, 11);\
           let mut total = 0;\
           if (!shared) { total = total + 1; }\
           if (shared_read == -1) { total = total + 10; }\
           if (alone) { total = total + 100; }\
           if (!watched) { total = total + 1000; }\
           return total + read(move a);\
         }"),
        "1120",
    );
}

#[test]
fn accepts_rc_blocks_freed_when_their_owners_go() {
    accepts_rc_blocks_freed_when_their_owners_go_with(&|source| source.to_owned());
}

fn accepts_rc_blocks_freed_when_their_owners_go_with(shared: &dyn Fn(&str) -> String) {
    // One allocation live at a time: a block that isn't freed runs out.
    let project = TempProject::with_source(
        "native",
        &shared(
            "@effects(alloc) let make(n: i32): usize {\
           let a = Rc.new(n);\
           let w = Rc.downgrade(a);\
           let b = a.clone();\
           return Rc.strongCount(b);\
         }\
         @effects(alloc) let main(): usize {\
           let mut total: usize = 0;\
           for (let mut i = 0; i < 5; i = i + 1) { total = total + make(i); }\
           return total;\
         }",
        ),
    );
    if let Some((did, _)) = compare_within(&project, Some(1)) {
        assert_eq!(did, Did::Returned("10".to_owned()), "{did:?}");
    }
}

#[test]
fn accepts_reading_a_field_and_calling_a_method_through_rc() {
    accepts_reading_a_field_and_calling_a_method_through_rc_with(&|source| source.to_owned());
}

fn accepts_reading_a_field_and_calling_a_method_through_rc_with(shared: &dyn Fn(&str) -> String) {
    returns_project(
        &shared(
            "type Point = { x: i32; y: i32; }\
         impl Copy for Point = {}\
         impl Point = { let sum(this): i32; }",
        ),
        &shared(
            "impl Point = { let sum(this) { return this.x + this.y; } }\
         let through(r: Rc<Point>): i32 { return r.x + r.sum(); }\
         @effects(alloc) let main(): i32 {\
           let p = Rc.new(Point { x: 3; y: 4; });\
           let q = p.clone();\
           let whole: Point = q;\
           return p.x * 100 + q.sum() * 10 + through(p) - whole.y;\
         }",
        ),
        "376",
    );
}

#[test]
fn accepts_a_graph_whose_parent_links_are_weak() {
    accepts_a_graph_whose_parent_links_are_weak_with(&|source| source.to_owned());
}

fn accepts_a_graph_whose_parent_links_are_weak_with(shared: &dyn Fn(&str) -> String) {
    // Each round holds a root, three children and the list of them, five
    // allocations; a block a round leaves behind runs the next one out.
    let project = TempProject::with_files(
        "native",
        &shared(&format!("{GUARD_SCHEMA} type Child = {{ id: i32; parent: Weak<Guard>; }}")),
        &shared(&format!(
            "{GUARD_SOURCE}\
             let parentOf(c: Rc<Child>): i32 {{\
               return match (Weak.upgrade(c.parent)) {{\
                 Option.Some some => {{ some.value.id }}\
                 Option.None => {{ -1 }}\
               }};\
             }}\
             @effects(alloc) let round(n: i32): i32 {{\
               let root = Rc.new(Guard {{ id: n; }});\
               let mut kids: Vec<Rc<Child>> = Vec.new();\
               for (let mut i = 0; i < 3; i = i + 1) {{\
                 Vec.push(mut kids, Rc.new(Child {{ id: i; parent: Rc.downgrade(root); }}));\
               }}\
               let mut total = 0;\
               for (let mut i: usize = 0; i < 3; i = i + 1) {{\
                 total = total + parentOf(kids[i]) * 10 + kids[i].id;\
               }}\
               return total;\
             }}\
             @effects(alloc) let main(): i32 {{ return round(1) + round(2) * 100 + round(3) * 10000; }}"
        )),
    );
    if let Some((did, destroyed)) = compare_within(&project, Some(5)) {
        assert_eq!(did, Did::Returned("936333".to_owned()), "{did:?}");
        assert_eq!(
            destroyed,
            ["Guard { id: 1 }", "Guard { id: 2 }", "Guard { id: 3 }"],
            "each root is destroyed once, at its round's end"
        );
    }
}

#[test]
fn accepts_cell_get_and_set_through_a_shared_reference() {
    returns(
        "let bump(c: Cell<i32>) { Cell.set(c, Cell.get(c) + 1); }\
         let main(): i32 {\
           let c = Cell.new(1);\
           let r: View<Cell<i32>> = c;\
           bump(r);\
           bump(c);\
           return Cell.get(r);\
         }",
        "3",
    );
}

#[test]
fn accepts_two_shared_refcell_borrows() {
    returns_project(
        "type Point = { x: i32; y: i32; }\
         impl Point = { let sum(this): i32; }",
        "impl Point = { let sum(this) { return this.x + this.y; } }\
         let main(): i32 {\
           let r = RefCell.new(Point { x: 3; y: 4; });\
           let a = RefCell.borrow(r);\
           let b = RefCell.borrow(r);\
           let none = match (RefCell.tryBorrowMut(r)) { Option.Some some => { 0 } Option.None => { 1000 } };\
           return none + a.x * 100 + b.sum();\
         }",
        "1307",
    );
}

#[test]
fn accepts_a_second_borrow_after_the_guard_is_dropped() {
    returns_project(
        "type Point = { x: i32; y: i32; }",
        "let write(r: RefCell<Point>, x: i32) { let mut g = RefCell.borrowMut(r); g.x = x; g = Point { x: g.x + 1; y: g.y; }; }\
         let read(r: RefCell<Point>): i32 { let g = RefCell.borrow(r); return g.x * 10 + g.y; }\
         let main(): i32 {\
           let r = RefCell.new(Point { x: 1; y: 2; });\
           write(r, 5);\
           let first = read(r);\
           write(r, 7);\
           return first * 100 + read(r);\
         }",
        "6282",
    );
}

#[test]
fn accepts_a_panic_on_a_conflicting_refcell_borrow() {
    aborts(
        "let main(): i32 {\
           let r = RefCell.new(1);\
           let a = RefCell.borrow(r);\
           let b = RefCell.borrowMut(r);\
           return a;\
         }",
        "panic at <core>/prelude.sr: the `RefCell` is already borrowed",
    );
}

#[test]
fn accepts_rc_try_new_giving_the_value_back_out_of_memory() {
    accepts_rc_try_new_giving_the_value_back_out_of_memory_with(&|source| source.to_owned());
}

fn accepts_rc_try_new_giving_the_value_back_out_of_memory_with(shared: &dyn Fn(&str) -> String) {
    // With a budget of one, the first block fits and the second gives its
    // value back in the `AllocError`.
    let project = TempProject::with_source(
        "native",
        &shared(
            "@effects(alloc) let tried(n: i32): Result<Rc<i32>, AllocError<i32>> { return Rc.tryNew(n); }\
             @effects(alloc) let main(): i32 {\
               let first = tried(3);\
               let second = tried(4);\
               let mut total = 0;\
               match (first) { Result.Ok ok => { total = total + ok.value * 10; } Result.Err err => { total = total - 100; } };\
               match (second) { Result.Ok ok => { total = total - 1000; } Result.Err err => { total = total + err.error.value; } };\
               return total;\
             }",
        ),
    );
    if let Some((did, _)) = compare_within(&project, Some(1)) {
        assert_eq!(did, Did::Returned("34".to_owned()), "{did:?}");
    }
}

// `Arc` and `WeakArc` keep `Rc` and `Weak`'s API with atomic counts
// (02 §06.04): the same programs give the same results.
fn atomic(source: &str) -> String {
    source.replace("Rc", "Arc").replace("Weak", "WeakArc")
}

#[test]
fn accepts_arc_clone_and_drop_in_any_order() {
    accepts_rc_clone_and_drop_in_any_order_with(&atomic);
}

#[test]
fn accepts_weak_arc_upgrade_before_and_after_the_last_owner_is_dropped() {
    accepts_weak_upgrade_before_and_after_the_last_owner_is_dropped_with(&atomic);
}

#[test]
fn accepts_arc_get_mut_only_with_one_owner() {
    accepts_rc_get_mut_only_with_one_owner_with(&atomic);
}

#[test]
fn accepts_arc_blocks_freed_when_their_owners_go() {
    accepts_rc_blocks_freed_when_their_owners_go_with(&atomic);
}

#[test]
fn accepts_reading_a_field_and_calling_a_method_through_arc() {
    accepts_reading_a_field_and_calling_a_method_through_rc_with(&atomic);
}

#[test]
fn accepts_a_graph_whose_parent_links_are_weak_arcs() {
    accepts_a_graph_whose_parent_links_are_weak_with(&atomic);
}

#[test]
fn accepts_arc_try_new_giving_the_value_back_out_of_memory() {
    accepts_rc_try_new_giving_the_value_back_out_of_memory_with(&atomic);
}
