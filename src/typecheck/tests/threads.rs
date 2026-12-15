//! `Send` and `Sync` (03 §10.01).
use super::*;

const NEED: &str =
    "let needSend<T: Send>(move t: T): unit {} let needSync<T: Sync>(move t: T): unit {}";

fn check(types: &str, source: &str) -> Vec<crate::diagnostic::Diagnostic> {
    check_source(types, &format!("{NEED} {source}"))
}

#[test]
fn accepts_send_for_a_record_of_scalars() {
    let diagnostics = check(
        "type Point = { x: f32; y: f32; name: bool; }",
        "let main() { needSend(Point { x: 1.0; y: 2.0; name: true; }); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_send_for_a_record_holding_an_arena_box() {
    let diagnostics = check(
        "type Game = { cache: Box<i32, Arena>; }",
        "let main(move game: Game) { needSend(move game); }",
    );
    assert_eq!(codes(&diagnostics), ["T0079"], "{diagnostics:?}");
    let message = &diagnostics[0].message;
    assert!(
        message.contains("Game` is not `Send`")
            && message.contains("its field `cache`")
            && message.contains("Arena` is not `Sync`"),
        "the message names the field path: {message:?}"
    );
}

#[test]
fn accepts_sync_for_a_shared_reference_to_a_sync_type() {
    let diagnostics = check(
        "type Point = { x: f32; }",
        "let main(move p: Point) { let r: View<Point> = p; needSync(move r); needSend(move r); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_send_for_a_shared_reference_to_a_type_that_is_not_sync() {
    let diagnostics = check(
        "",
        "let main(move arena: Arena) { let r: View<Arena> = arena; needSend(move r); }",
    );
    assert_eq!(codes(&diagnostics), ["T0079"], "{diagnostics:?}");
}

#[test]
fn accepts_send_for_an_arena_itself() {
    let diagnostics = check("", "let main(move arena: Arena) { needSend(move arena); }");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_send_for_a_recursive_union() {
    let diagnostics = check(
        "type List = | Nil | Cons { head: i32; tail: Box<List>; }",
        "let main(move list: List) { needSend(move list); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_send_for_global_collections_of_send_values() {
    let diagnostics = check(
        "",
        "let main(move v: Vec<i32>, move s: String, move b: Box<f32>, t: (i32, bool)) {\
             needSend(move v); needSend(move s); needSend(move b); needSend(t); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_generic_call_whose_argument_is_not_send() {
    let diagnostics = check(
        "type Inner = { cache: Box<i32, Arena>; } type Game = { inner: Inner; }",
        "let main(move game: Game) { needSend(move game); }",
    );
    assert_eq!(codes(&diagnostics), ["T0079"], "{diagnostics:?}");
    let message = &diagnostics[0].message;
    assert!(
        message.contains("inner") && message.contains("cache"),
        "the message names the field path: {message:?}"
    );
}

#[test]
fn accepts_a_generic_body_passing_a_bounded_parameter_on() {
    let diagnostics = check(
        "",
        "let pass<T: Send>(move t: T): unit { needSend(move t); } let main() { pass(1); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_generic_body_passing_an_unbounded_parameter_on() {
    let diagnostics = check(
        "",
        "let pass<T>(move t: T): unit { needSend(move t); } let main() { pass(1); }",
    );
    assert_eq!(codes(&diagnostics), ["T0079"], "{diagnostics:?}");
}

#[test]
fn rejects_a_sync_bound_on_a_parameter_bounded_only_by_send() {
    let diagnostics = check(
        "",
        "let pass<T: Send>(move t: T): unit { needSync(move t); } let main() { pass(1); }",
    );
    assert_eq!(codes(&diagnostics), ["T0079"], "{diagnostics:?}");
}

#[test]
fn accepts_send_for_a_named_function() {
    let diagnostics = check(
        "",
        "let work(): i32 { return 1; } let main() { needSend(work); needSync(work); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_send_for_a_closure_capturing_a_copy_value() {
    let diagnostics = check(
        "",
        "let main() { let n = 1; let f = () => { return n + 1; }; needSend(move f); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_send_for_a_closure_capturing_a_shared_reference_to_a_type_that_is_not_sync() {
    let diagnostics = check(
        "type Holder = { arena: Arena; count: i32; }\
         impl Holder = { let size(this): i32; }",
        "impl Holder = { let size(this): i32 { return this.count; } }\
         let main(move holder: Holder) { let f = () => { return holder.size(); }; needSend(move f); }",
    );
    assert_eq!(codes(&diagnostics), ["T0079"], "{diagnostics:?}");
    let message = &diagnostics[0].message;
    assert!(
        message.contains("`holder`"),
        "the message names the captured variable: {message:?}"
    );
}

#[test]
fn accepts_send_for_a_move_closure_of_a_send_value() {
    let diagnostics = check(
        "type Bin = { value: i32; }",
        "let main() { let owned = Bin { value: 1; };\
             let f = move () => { return owned.value; }; needSend(move f); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_send_for_a_move_closure_of_an_arena_box() {
    let diagnostics = check(
        "",
        "let main() { let arena = Arena.new();\
             let b = Box.newIn(1, arena);\
             let f = move () => { return b; }; needSend(move f); }",
    );
    assert_eq!(codes(&diagnostics), ["T0079"], "{diagnostics:?}");
}

// `dyn … + Send` (03 §10.01): a coercion to it checks the source.
#[test]
fn accepts_a_send_closure_boxed_as_dyn_fn_send() {
    let diagnostics = check(
        "",
        "let make(n: i32): Box<dyn Fn() -> i32 + Send> {\
             return Box.new(move () => { return n + 1; }); }\
         let main(): i32 { let f = make(1); needSend(move f); return 0; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_closure_that_is_not_send_coerced_to_dyn_fn_send() {
    let diagnostics = check(
        "type Holder = { arena: Arena; count: i32; }",
        "let make(move holder: Holder): Box<dyn Fn() -> i32 + Sync> {\
             return Box.new(move () => { return holder.count; }); }",
    );
    assert_eq!(codes(&diagnostics), ["T0079"], "{diagnostics:?}");
    let message = &diagnostics[0].message;
    assert!(
        message.contains("`holder`") && message.contains("+ Sync"),
        "the message names the capture and the `dyn` type: {message:?}"
    );
}

#[test]
fn rejects_dyn_fn_passed_where_dyn_fn_send_is_expected() {
    let diagnostics = check(
        "",
        "let run(f: dyn Fn() -> i32 + Send): i32 { return f(); }\
         let main(f: dyn Fn() -> i32): i32 { return run(f); }",
    );
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("dyn Fn() -> i32 + Send"),
        "the message prints the set: {diagnostics:?}"
    );
}

#[test]
fn accepts_dyn_fn_send_passed_where_dyn_fn_is_expected() {
    let diagnostics = check(
        "",
        "let run(f: dyn Fn() -> i32): i32 { return f(); }\
         let main(f: dyn Fn() -> i32 + Send + Sync): i32 { needSync(f); return run(f); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_send_for_a_dyn_type_that_does_not_state_it() {
    let diagnostics = check("", "let main(f: dyn Fn() -> i32) { needSend(f); }");
    assert_eq!(codes(&diagnostics), ["T0079"], "{diagnostics:?}");
}

// `unsafe when Send` (03 §10.01).
#[test]
fn rejects_impl_send_without_unsafe() {
    let diagnostics = check(
        "type Pool = { arena: Arena; } impl Pool = { when Sync; }",
        "",
    );
    assert_eq!(codes(&diagnostics), ["T0080"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("unsafe when Sync"),
        "the message gives the repair: {diagnostics:?}"
    );
}

#[test]
fn rejects_unsafe_impl_of_an_ordinary_trait() {
    let diagnostics = check(
        "trait Named = {} type Pool = { size: i32; } impl Pool = { unsafe when Named; }\
         type Other = { size: i32; } unsafe impl Other = {}",
        "",
    );
    assert_eq!(codes(&diagnostics), ["T0080", "T0080"], "{diagnostics:?}");
}

#[test]
fn accepts_unsafe_impl_sync_for_a_type_holding_an_arena() {
    let diagnostics = check(
        "type Pool = { arena: Arena; } impl Pool = { unsafe when Sync; }",
        "let main(move pool: Pool) { let r: View<Pool> = pool; needSync(move r); needSend(move r); needSend(move pool); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_the_unsafe_fact_of_a_manual_capability() {
    let project = TempProject::with_files(
        "threads",
        "type Pool = { arena: Arena; }\nimpl Pool = { unsafe when Sync; }",
        "let main() {}",
    );
    let loaded = load_project(project.path()).unwrap();
    let mut resolved = resolve_project(&loaded);
    let analysis = crate::driver::analyze(&mut resolved);
    assert!(
        analysis.diagnostics.is_empty(),
        "{:?}",
        analysis.diagnostics
    );
    let facts: Vec<_> = analysis
        .safety_facts
        .iter()
        .filter(|fact| fact.operation == crate::safety::SafetyOperation::UnsafeImpl)
        .collect();
    assert_eq!(facts.len(), 1, "{:?}", analysis.safety_facts);
    let at = "type Pool = { arena: Arena; }\nimpl Pool = { ".len();
    assert_eq!(
        facts[0].range.start_byte as usize, at,
        "the fact starts at `unsafe`: {facts:?}"
    );
}

#[test]
fn rejects_rc_sent_to_another_thread() {
    for (call, what) in [
        ("needSend(Rc.new(1))", "Rc<i32>` is not `Send`"),
        ("needSync(Rc.new(1))", "Rc<i32>` is not `Sync`"),
        (
            "let r = Rc.new(1); needSend(Rc.downgrade(r))",
            "Weak<i32>` is not `Send`",
        ),
        ("needSend(Box.new(Rc.new(1)))", "`Rc` is not `Send`"),
    ] {
        let diagnostics = check("", &format!("let main() {{ {call}; }}"));
        assert_eq!(codes(&diagnostics), ["T0079"], "{call}: {diagnostics:?}");
        let message = &diagnostics[0].message;
        assert!(
            message.contains(what) && message.contains("Arc"),
            "{call}: the message names the type and the way out: {message:?}"
        );
    }
}

#[test]
fn rejects_a_refcell_shared_between_threads() {
    for (call, what) in [
        ("needSync(RefCell.new(1))", "RefCell<i32>` is not `Sync`"),
        ("needSync(Cell.new(1))", "Cell<i32>` is not `Sync`"),
        (
            "let r = RefCell.new(1); needSend(RefCell.borrow(r))",
            "Ref<i32>` is not `Send`",
        ),
        (
            "let r = Rc.new(1); needSend(RefCell.new(move r))",
            "`Rc` is not `Send`",
        ),
    ] {
        let diagnostics = check("", &format!("let main() {{ {call}; }}"));
        assert_eq!(codes(&diagnostics), ["T0079"], "{call}: {diagnostics:?}");
        let message = &diagnostics[0].message;
        assert!(message.contains(what), "{call}: {message:?}");
    }
    for call in ["needSend(RefCell.new(1))", "needSend(Cell.new(1))"] {
        let diagnostics = check("", &format!("let main() {{ {call}; }}"));
        assert!(diagnostics.is_empty(), "{call}: {diagnostics:?}");
    }
}

#[test]
fn accepts_arc_of_a_send_and_sync_value_as_send() {
    for call in [
        "needSend(Arc.new(1))",
        "needSync(Arc.new(1))",
        "let a = Arc.new(1); needSend(Arc.downgrade(a))",
        "needSend(Arc.new(Cell.new(1)).clone())",
    ] {
        let diagnostics = check("", &format!("let main() {{ {call}; }}"));
        let found = codes(&diagnostics);
        let expected: &[&str] = if call.contains("Cell") {
            &["T0079"]
        } else {
            &[]
        };
        assert_eq!(found, expected, "{call}: {diagnostics:?}");
    }
}

#[test]
fn rejects_arc_of_a_refcell_as_send() {
    for (call, what) in [
        (
            "needSend(Arc.new(RefCell.new(1)))",
            "RefCell<i32>` is `Sync`; `RefCell` is not `Sync`",
        ),
        (
            "needSend(Arc.new(Rc.new(1)))",
            "Rc<i32>` is `Send`; `Rc` is not `Send`",
        ),
    ] {
        let diagnostics = check("", &format!("let main() {{ {call}; }}"));
        assert_eq!(codes(&diagnostics), ["T0079"], "{call}: {diagnostics:?}");
        let message = &diagnostics[0].message;
        assert!(message.contains(what), "{call}: {message:?}");
    }
}

#[test]
fn accepts_an_atomic_as_send_and_sync() {
    for ty in [
        "AtomicBool",
        "AtomicI32",
        "AtomicU32",
        "AtomicI64",
        "AtomicU64",
        "AtomicUsize",
    ] {
        let source = format!("let main(a: {ty}, b: {ty}) {{ needSend(move a); needSync(b); }}");
        let diagnostics = check("", &source);
        assert!(diagnostics.is_empty(), "{ty}: {diagnostics:?}");
    }
}

#[test]
fn rejects_a_spawned_closure_that_is_not_send() {
    let diagnostics = check(
        "type Count = { v: i32; }",
        "let main(): i32 {\
           let r = Rc.new(Count { v: 1; });\
           let h = Thread.spawn(move () => { return r.v; });\
           return JoinHandle.join(move h);\
         }",
    );
    assert_eq!(codes(&diagnostics), ["T0079"], "{diagnostics:?}");
    let message = &diagnostics[0].message;
    assert!(
        message.contains("`r`") && message.contains("Rc"),
        "the message names the capture: {message:?}"
    );
}

#[test]
fn rejects_a_spawned_result_that_is_not_send() {
    let diagnostics = check(
        "",
        "let main() {\
           let h = Thread.spawn(move () => { return Rc.new(1); });\
           let back = JoinHandle.join(move h);\
         }",
    );
    assert_eq!(codes(&diagnostics), ["T0079"], "{diagnostics:?}");
}

#[test]
fn rejects_a_mutex_guard_sent_to_another_thread() {
    let diagnostics = check(
        "",
        "let main() { let one: i64 = 1; let m = Mutex.new(one); needSend(m.lock()); }",
    );
    assert_eq!(codes(&diagnostics), ["T0079"], "{diagnostics:?}");
    assert!(
        diagnostics[0]
            .message
            .contains("MutexGuard<i64>` is not `Send`"),
        "{diagnostics:?}"
    );
    for call in [
        "needSend(Mutex.new(1))",
        "needSync(Mutex.new(1))",
        "needSync(RwLock.new(1))",
    ] {
        let diagnostics = check("", &format!("let main() {{ {call}; }}"));
        assert!(diagnostics.is_empty(), "{call}: {diagnostics:?}");
    }
    let diagnostics = check("", "let main() { needSync(RwLock.new(Cell.new(1))); }");
    assert_eq!(codes(&diagnostics), ["T0079"], "{diagnostics:?}");
}

#[test]
fn accepts_send_for_types_that_share_their_parts_at_once() {
    let started = std::time::Instant::now();
    let diagnostics = check(
        &doubling_types("i32"),
        "let main(move t: T40) { needSend(move t); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "each type is decided once {:?}",
        started.elapsed()
    );
}

#[test]
fn rejects_send_for_types_that_share_a_part_without_it() {
    let diagnostics = check(
        &doubling_types("Box<i32, Arena>"),
        "let main(move t: T40) { needSend(move t); }",
    );
    assert_eq!(codes(&diagnostics), ["T0079"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("its field `x`"),
        "the path reaches the field {:?}",
        diagnostics[0].message
    );
}
