use super::*;
use crate::driver::analyze;
use crate::driver::test_helpers::{check_codes, check_source};
use crate::ownership::test_helpers::*;
use crate::project::load_project;
use crate::resolver::resolve_project;
use crate::test_support::TempProject;

#[test]
fn rejects_destructor_bodies_calling_recursive_allocating_helpers() {
    let self_recursive = temp_project(
        "type Bin = { value: i32; }\
     impl Bin = { let drop(mut this): unit; }",
        "let rec spin(value: i32) { let b = Box.new(value); spin(value); }\
     impl Bin = { let drop(mut this) { spin(this.value); } }",
    );
    assert!(
        self_recursive
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == "O0008"),
        "{:?}",
        self_recursive.diagnostics()
    );

    let mutually_recursive = temp_project(
        "type Bin = { value: i32; }\
     impl Bin = { let drop(mut this): unit; }",
        "let ping(value: i32) { pong(value); }\
     let pong(value: i32) { let b = Box.new(value); ping(value); }\
     impl Bin = { let drop(mut this) { ping(this.value); } }",
    );
    assert!(
        mutually_recursive
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == "O0008"),
        "{:?}",
        mutually_recursive.diagnostics()
    );
}

#[test]
fn accepts_foreign_data_access_in_an_unsafe_block_of_a_drop() {
    let diags = check_source(
        "type Box4 = { value: i32; }\
     impl Box4 = { let drop(mut this): unit; }",
        "extern \"C\" { import let global_counter: i32; }\
     impl Box4 = { let drop(mut this) { unsafe { let val = global_counter; } } }",
    );
    let all_str: Vec<_> = diags
        .iter()
        .map(|d| format!("{}: {}", d.code, d.message))
        .collect();
    eprintln!("drop_allows_unsafe diagnostics: {:?}", all_str);
    let reported = diags
        .iter()
        .filter(|d| d.code == "O0008")
        .collect::<Vec<_>>();
    assert!(
        reported.is_empty(),
        "foreign data in unsafe inside drop must be allowed; all={:?}",
        all_str
    );
}

#[test]
fn rejects_foreign_data_access_outside_unsafe_in_a_drop() {
    let diagnostics = check_source(
        "type Box5 = { value: i32; }\
     impl Box5 = { let drop(mut this): unit; }",
        "extern \"C\" { import let leaked_int: i32; }\
     impl Box5 = { let drop(mut this) { let val = leaked_int; } }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == "O0008" || d.code == "U0001"),
        "{diagnostics:?}"
    );
}

// Destructor effects.
#[test]
fn rejects_destructor_calls_to_an_allocating_closure() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }\
     impl Bin = { let drop(mut this): unit; }",
 "impl Bin = { let drop(mut this) { let callback = () => { let b = Box.new(1); return 1; }; callback(); } }",
    );
    assert_eq!(count_code(&diagnostics, "O0008"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_destructor_helpers_whose_closures_allocate() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }\
     impl Bin = { let drop(mut this): unit; }",
 "let helper(value: i32) { let callback = () => { let b = Box.new(1); return 1; }; callback(); }\
     impl Bin = { let drop(mut this) { helper(this.value); } }",
    );
    assert_eq!(count_code(&diagnostics, "O0008"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_a_destructor_whose_operator_calls_a_blocking_impl() {
    let types = "type Bin = { value: i32; } type Num = { n: i32; }\
         impl Bin = { let drop(mut this): unit; }\
         impl Num = { when Add { type Output = Num; } }";
    let spin = format!("{SLEEP} let rec spin(value: i32): i32 {{ unsafe {{ sleep(value); }} return spin(value); }}");
    // `Add.add` states no effects, so the blocking impl is also O0018; the
    // operator in `drop` still counts as a call of it.
    let diagnostics = check_source(types, &format!(
        "{spin}\
         impl Num = {{ when Add {{ let add(this, other) {{ return Num {{ n: spin(this.n); }}; }} }} }}\
         impl Bin = {{ let drop(mut this) {{ let total = Num {{ n: 1; }} + Num {{ n: this.value; }}; }} }}"
    ));
    let destructor: Vec<&Diagnostic> = diagnostics.iter().filter(|d| d.code == "O0008").collect();
    assert!(
        destructor.len() == 1
            && destructor[0]
                .message
                .contains("Bin.drop → Num.add → spin → sleep (block)"),
        "{diagnostics:?}"
    );

    let builtin = check_source(types, &format!(
        "{spin}\
         impl Num = {{ when Add {{ let add(this, other) {{ return Num {{ n: this.n + other.n; }}; }} }} }}\
         impl Bin = {{ let drop(mut this) {{ let total = Num {{ n: 1; }} + Num {{ n: this.value + 1; }}; }} }}"
    ));
    let codes: Vec<String> = builtin.into_iter().map(|d| d.code).collect();
    assert!(codes.is_empty(), "{codes:?}");
}

/// A foreign function that waits, the one `block` source the tests need
/// without a thread or a lock.
const SLEEP: &str = "extern \"C\" { @effects(block) import let sleep(n: i32): i32; }";

/// The one proven edit of the one `code` diagnostic.
fn only_edit(diagnostics: &[Diagnostic], code: &str) -> crate::diagnostic::TextEdit {
    let [diagnostic] = diagnostics else {
        panic!("{diagnostics:?}");
    };
    assert_eq!(diagnostic.code, code, "{diagnostic:?}");
    let [repair] = &diagnostic.repairs[..] else {
        panic!("{diagnostic:?}");
    };
    assert_eq!(repair.certainty, crate::diagnostic::RepairCertainty::Proven);
    let [edit] = &repair.edits[..] else {
        panic!("{repair:?}");
    };
    edit.clone()
}

/// A generic whose `Fn` bound states no effects (03 §09.03.03): a closure
/// passed to it that runs `call` is O0016, which lists the call's effects.
fn limited(call: &str) -> String {
    format!(
        "let limit<F: Fn() -> unit @effects()>(move run: F): unit {{ run(); }}\
         let check(): unit {{ limit(() => {{ {call}; }}); }}"
    )
}

/// The effects each O0016 lists, and every other code.
fn beyond_limit(diagnostics: &[Diagnostic]) -> (Vec<String>, Vec<String>) {
    let extra = diagnostics
        .iter()
        .filter(|d| d.code == "O0016")
        .map(|d| d.message.rsplit(": ").next().unwrap_or_default().to_owned())
        .collect();
    let others = diagnostics
        .iter()
        .filter(|d| d.code != "O0016")
        .map(|d| d.code.clone())
        .collect();
    (extra, others)
}

/// Asserts that running `call` has exactly `effects`, or none when it is
/// empty (03 §09.03.01).
fn assert_computed(types: &str, source: &str, call: &str, effects: &str) {
    let diagnostics = check_source(types, &format!("{source} {}", limited(call)));
    let (extra, others) = beyond_limit(&diagnostics);
    let expected: Vec<&str> = [effects].into_iter().filter(|e| !e.is_empty()).collect();
    assert!(
        extra == expected && others.is_empty(),
        "`{call}` has {effects}: {diagnostics:?}"
    );
}

#[test]
fn accepts_a_computed_effect_through_a_chain_of_helpers() {
    assert_computed(
        "",
        &format!(
            "{PUTS}\
             let log(n: i32) {{ unsafe {{ puts(n); }} }}\
             let shout(n: i32) {{ log(n); }}"
        ),
        "shout(1)",
        "io, unsafe",
    );
}

#[test]
fn accepts_an_extern_item_without_effects_as_having_every_effect() {
    assert_computed(
        "",
        "extern \"C\" { import let raw(n: i32): i32; }\
         let call(n: i32) { unsafe { raw(n); } }",
        "call(1)",
        "alloc, io, state, block, unsafe",
    );
}

// Every table operation that may grow the storage is
// `alloc`, its `try` form too.
#[test]
fn accepts_growing_a_table_as_alloc() {
    for call in [
        "Table.insert(t, 0, move p)",
        "Table.reserve(t, 1)",
        "Table.extend(t, move other)",
        "Table.extendRows(t, move rows)",
        "Table.tryInsert(t, 0, move p)",
        "Table.tryPush(t, move p)",
        "Table.tryPushHandle(t, move p)",
        "Table.tryReserve(t, 1)",
        "Table.tryExtend(t, move other)",
        "Table.tryExtendRows(t, move rows)",
    ] {
        assert_computed(
            TABLES,
            &format!(
                "let f(mut t: Table<Player>, move p: Player, move other: Table<Player>, move rows: Vec<Player>) {{ let a = {call}; }}"
            ),
            "let mut t: Table<Player> = Table.new(); let v = Vec2 { x: 0.0; y: 0.0; };\
             let p = Player { id: 1; position: v; velocity: v; health: 1.0; name: String.new(); };\
             f(mut t, move p, Table.new(), Vec.new())",
            "alloc",
        );
    }
}

#[test]
fn accepts_allocating_as_alloc() {
    assert_computed(
        "",
        "let make(): Box<i32> { return Box.new(1); }",
        "make()",
        "alloc",
    );
}

#[test]
fn accepts_a_method_body_with_the_effects_of_the_methods_it_calls() {
    assert_computed(
        "type Logger = { level: i32; }\
         impl Logger = { let write(this): unit; let quiet(this): unit; }",
        &format!(
            "{PUTS}\
             impl Logger = {{\
                let write(this) {{ unsafe {{ puts(this.level); }} }}\
                let quiet(this) {{ this.write(); }}\
             }}"
        ),
        "Logger { level: 1; }.quiet()",
        "io, unsafe",
    );
}

#[test]
fn rejects_effects_on_a_generic_function_as_redundant() {
    let project = check_source(
        "",
        "@effects(io) let id<T>(move value: T): T { return value; }",
    );
    let edit = only_edit(&project, "W0006");
    assert_eq!(edit.replacement, "");
}

#[test]
fn accepts_the_effects_of_a_bare_pipeline_stage() {
    assert_computed(
        "",
        &format!("{LOG} let main(): i32 {{ return 1 |> log; }}"),
        "main()",
        "io",
    );
}

#[test]
fn rejects_an_unknown_effect_in_a_schema_without_an_undeclared_effect() {
    let project = TempProject::with_files(
        "ownership",
        "type Logger = { level: i32; }\
         impl Logger = { @effects(network) let write(this): unit; }",
        "impl Logger = { let write(this) { } }",
    );
    let project = load_project(project.path()).unwrap();
    let mut resolved = resolve_project(&project);
    let analysis = analyze(&mut resolved);
    let codes: Vec<&str> = analysis
        .diagnostics
        .iter()
        .chain(&resolved.diagnostics)
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    // A parse error in the schema stops the checks, so no O0014 follows.
    assert!(
        codes.contains(&"P0012") && !codes.contains(&"O0014"),
        "{codes:?}"
    );
}

// Effects of generic functions, closures, `Fn`
// bounds, `dyn Fn` and trait methods.
const LOG: &str = "let log(n: i32): i32 { print(\"log\"); return n; }";

#[test]
fn rejects_passing_an_effectful_closure_for_an_effect_free_fn_bound() {
    let codes = check_codes(
        "",
        &format!(
            "{LOG}\
         let apply<F: Fn(i32) -> i32 @effects()>(move f: F, x: i32): i32 {{ return f(x); }}\
         let main(): i32 {{ return apply((y: i32) => {{ return log(y); }}, 1); }}"
        ),
    );
    assert_eq!(codes, ["O0016"]);
}

#[test]
fn accepts_an_effectful_closure_for_an_fn_bound_that_states_its_effects() {
    let codes = check_codes(
        "",
        &format!(
            "{LOG}\
         let apply<F: Fn(i32) -> i32 @effects(io)>(move f: F, x: i32): i32 {{ return f(x); }}\
         let main(): i32 {{ return apply((y: i32) => {{ return log(y); }}, 1); }}"
        ),
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn accepts_a_generic_function_with_the_effects_of_its_body() {
    assert_computed(
        "",
        &format!(
            "{LOG}\
         let applyAll<F: Fn(i32) -> i32 @effects(io)>(move f: F, x: i32): i32 {{ return f(f(x)); }}\
         let logDouble(x: i32): i32 {{ return log(x * 2); }}\
         let main(): i32 {{ return applyAll(logDouble, 1); }}"
        ),
        "main()",
        "io",
    );
}

#[test]
fn accepts_a_recursive_generic_pair_with_their_effects() {
    assert_computed("", &format!("{LOG}\
         let ping<T>(move x: T, n: i32): i32 {{ if (n > 0) {{ return pong(move x, n - 1); }} return log(n); }}\
         let pong<T>(move x: T, n: i32): i32 {{ return ping(move x, n); }}\
         let main(): i32 {{ return pong(true, 3); }}"
    ), "main()", "io");
}

#[test]
fn accepts_calling_a_closure_local_with_the_effects_of_its_body() {
    assert_computed(
        "",
        &format!(
            "{LOG}\
         let main(): i32 {{ let f = (y: i32) => {{ return log(y); }}; return f(1); }}"
        ),
        "main()",
        "io",
    );
}

#[test]
fn accepts_returning_an_io_lambda_without_declaring_io() {
    let codes = check_codes(
        "",
        &format!(
            "{LOG}\
         let make(): Box<dyn Fn(i32) -> i32 @effects(io)> {{\
            return Box.new((x: i32) => {{ return log(x); }});\
         }}"
        ),
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn accepts_calling_through_a_dyn_fn_with_its_stated_effects() {
    assert_computed(
        "",
        "let apply(f: dyn Fn(i32) -> i32 @effects(io), x: i32): i32 { return f(x); }\
         let quiet(x: i32): i32 { return x; }",
        "let q = quiet; apply(q, 1)",
        "io",
    );
}

#[test]
fn rejects_coercing_an_effectful_callable_to_a_dyn_fn_that_does_not_state_its_effects() {
    let lambda = check_codes(
        "",
        &format!(
            "{LOG}\
         let apply(f: dyn Fn(i32) -> i32, x: i32): i32 {{ return f(x); }}\
         let main(): i32 {{ return apply((y: i32) => {{ return log(y); }}, 1); }}"
        ),
    );
    assert_eq!(lambda, ["O0017"]);
    let function = check_codes(
        "",
        &format!(
            "{LOG}\
         let make(): Box<dyn Fn(i32) -> i32> {{ return Box.new(log); }}"
        ),
    );
    assert_eq!(function, ["O0017"]);
}

#[test]
fn rejects_an_impl_method_declaring_an_effect_its_trait_method_does_not() {
    let codes = check_codes(
        "type P = { v: i32; }\
         trait Echo = { let echo(this): i32; }\
         impl P = { when Echo; }",
        &format!(
            "{LOG}\
         impl P = {{ when Echo {{ let echo(this) {{ return log(this.v); }} }} }}"
        ),
    );
    assert_eq!(codes, ["O0018"]);
}

#[test]
fn accepts_calling_through_a_trait_bound_with_the_trait_method_effects() {
    assert_computed(
        "type P = { v: i32; }\
         trait Echo = { @effects(io) let echo(this): i32; }\
         impl P = { when Echo; }",
        &format!(
            "{LOG}\
         impl P = {{ when Echo {{ let echo(this) {{ return log(this.v); }} }} }}\
         let display<T: Echo>(move x: T): i32 {{ return x.echo(); }}\
         let main(move p: P): i32 {{ return display(move p); }}"
        ),
        "main(P { v: 1; })",
        "io",
    );
}

#[test]
fn accepts_boxing_a_function_as_a_dyn_fn_that_states_its_effects() {
    let codes = check_codes(
        "",
        &format!(
            "{LOG}\
         let double(x: i32): i32 {{ return x * 2; }}\
         let pure(): Box<dyn Fn(i32) -> i32> {{ return Box.new(double); }}\
         let logged(): Box<dyn Fn(i32) -> i32 @effects(io)> {{ return Box.new(log); }}"
        ),
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn accepts_calling_a_boxed_callable_with_its_effects() {
    for body in [
        "let g: Box<dyn Fn(i32) -> i32 @effects(io)> = Box.new(log); return g(2);",
        "let local = Box.new((x: i32) => { return log(x); }); return local(3);",
        "let arena = Arena.new(); let local = Box.newIn((x: i32) => { return log(x); }, arena); return local(3);",
    ] {
        assert_computed(
            "",
            &format!("{LOG} let main(): i32 {{ {body} }}"),
            "main()",
            "alloc, io",
        );
    }
}

#[test]
fn accepts_calling_through_a_dyn_trait_with_the_trait_method_effects() {
    assert_computed(
        "type P = { v: i32; }\
         @dyn trait Echo = { @effects(io) let echo(this): i32; }\
         impl P = { when Echo; }",
        &format!(
            "{LOG}\
         impl P = {{ when Echo {{ let echo(this) {{ return log(this.v); }} }} }}\
         let main(move p: P): i32 {{ let s: View<dyn Echo> = p; return s.echo(); }}"
        ),
        "main(P { v: 1; })",
        "io",
    );
}

#[test]
fn rejects_a_callable_with_an_effect_its_own_fn_bound_lacks() {
    let program = |first: &str, second: &str| {
        check_codes("", &format!("{LOG}\
             let quiet(x: i32): i32 {{ return x; }}\
             let both<F: Fn(i32) -> i32 @effects(), G: Fn(i32) -> i32 @effects(io)>(move f: F, move g: G): i32 {{ return f(1) + g(2); }}\
             let main(): i32 {{ return both({first}, {second}); }}"
        ))
    };
    assert!(
        program("quiet", "log").is_empty(),
        "{:?}",
        program("quiet", "log")
    );
    assert_eq!(program("log", "quiet"), ["O0016"]);
}

#[test]
fn rejects_a_trait_impl_for_a_builtin_type_with_an_effect_its_trait_lacks() {
    let impl_for = |trait_effects: &str| {
        check_source(
            &format!(
                "trait Echo = {{ {trait_effects} let echo(this): i32; }}\
             impl i32 = {{ when Echo {{ }} }}"
            ),
            &format!(
                "{LOG}\
             impl i32 = {{ when Echo {{ let echo(this) {{ return log(this); }} }} }}\
             let main(): i32 {{ let n: i32 = 1; return n.echo(); }}"
            ),
        )
    };
    let codes: Vec<String> = impl_for("@effects(io)")
        .iter()
        .map(|d| d.code.clone())
        .collect();
    assert!(codes.is_empty(), "the trait states io: {codes:?}");
    let codes: Vec<String> = impl_for("").iter().map(|d| d.code.clone()).collect();
    assert_eq!(codes, ["O0018"]);
}

// The destructor gate is the effect analysis,
// restricted to `alloc` and `block`.
const BIN: &str = "type Bin = { value: i32; } impl Bin = { let drop(mut this): unit; }";

#[test]
fn rejects_a_destructor_calling_an_alloc_function_with_the_chain() {
    let diagnostics = check_source(
        BIN,
        "let make(): i32 { let b = Box.new(1); return 1; }\
         let step(): i32 { return make(); }\
         impl Bin = { let drop(mut this) { let n = step(); } }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["O0008"], "{diagnostics:?}");
    assert!(
        diagnostics[0]
            .message
            .contains("Bin.drop → step → make → Box.new (alloc)"),
        "the message names the chain: {:?}",
        diagnostics[0].message
    );
}

#[test]
fn rejects_a_destructor_calling_a_function_that_blocks() {
    let diagnostics = check_source(
        BIN,
        &format!(
            "{SLEEP} let wait() {{ unsafe {{ sleep(1); }} }}\
             impl Bin = {{ let drop(mut this) {{ wait(); }} }}"
        ),
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["O0008"], "{diagnostics:?}");
    assert!(
        diagnostics[0]
            .message
            .contains("Bin.drop → wait → sleep (block)"),
        "{:?}",
        diagnostics[0].message
    );
}

#[test]
fn rejects_a_destructor_that_allocates() {
    let codes = check_codes(
        "type Bin = { value: i32; } impl Bin = { let drop(mut this): unit; }",
        "impl Bin = { let drop(mut this) { let b = Box.new(1); } }",
    );
    assert_eq!(codes, ["O0008"]);
}

#[test]
fn rejects_a_destructor_that_grows_a_deque() {
    let codes = check_codes(
        BIN,
        "impl Bin = { let drop(mut this) {\
             let mut d: Deque<i32> = Deque.new();\
             d.pushBack(this.value);\
             d.pushFront(this.value);\
         } }",
    );
    assert_eq!(codes, ["O0008", "O0008"]);
}

#[test]
fn rejects_a_destructor_that_grows_a_heap_or_a_bit_set() {
    let codes = check_codes(
        BIN,
        "impl Bin = { let drop(mut this) {\
             let mut q: PriorityQueue<i32> = PriorityQueue.new();\
             q.push(this.value);\
             let mut s = BitSet.new();\
             let grew = s.insert(3);\
             let t = BitSet.new();\
             s.union(t);\
         } }",
    );
    assert_eq!(codes, ["O0008", "O0008", "O0008"]);
}

#[test]
fn accepts_a_destructor_with_io_it_declares() {
    let codes = check_codes(
        "type Bin = { value: i32; } impl Bin = { let drop(mut this): unit; }",
        &format!(
            "{LOG}\
         impl Bin = {{ let drop(mut this) {{ let n = log(this.value); }} }}"
        ),
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn accepts_effect_free_recursion_and_closures_in_a_destructor() {
    let codes = check_codes(
        BIN,
        "let rec spin(value: i32): i32 { return spin(value); }\
         impl Bin = { let drop(mut this) {\
             let n = spin(this.value);\
             let callback = () => { return 1; };\
             let m = callback();\
         } }",
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn accepts_a_destructor_building_a_variant_and_converting_a_number() {
    let codes = check_codes(
        &format!("{BIN} type Shape = | Circle {{ radius: i32 }} | Empty;"),
        "impl Bin = { let drop(mut this) {\
             let s = Shape.Circle { radius: this.value; };\
             let wide = i64.from(this.value);\
         } }",
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn accepts_holding_a_value_whose_destructor_has_io_as_io() {
    let types = "type Journal = { fd: i32; } impl Journal = { let drop(mut this): unit; }";
    let source = |main: &str| {
        format!(
            "{LOG}\
             impl Journal = {{ let drop(mut this) {{ let n = log(this.fd); }} }}\
             {main}"
        )
    };
    assert_computed(
        types,
        &source("let main(): i32 { let f = Journal { fd: 1; }; return f.fd; }"),
        "main()",
        "io",
    );
    // A value moved out is dropped by its new owner.
    assert_computed(
        types,
        &source("let open(): Journal { return Journal { fd: 1; }; }"),
        "let f = open()",
        "io",
    );
    assert_computed(
        types,
        &source("let open(): Journal { return Journal { fd: 1; }; }"),
        "open().fd",
        "io",
    );
    let codes = check_codes(
        types,
        &source("let open(): Journal { return Journal { fd: 1; }; }"),
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn accepts_boxing_a_function_value_stored_in_a_local() {
    let codes = check_codes(
        "",
        &format!(
            "{LOG}\
         let make(): Box<dyn Fn(i32) -> i32 @effects(io)> {{ let h = log; return Box.new(h); }}"
        ),
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn rejects_a_foreign_call_outside_unsafe_in_a_destructor() {
    let codes = check_codes(
        "type Bin = { value: i32; } impl Bin = { let drop(mut this): unit; }",
        "extern \"C\" { @effects() import let release(handle: i32): i32; }\
         impl Bin = { let drop(mut this) { let n = release(this.value); } }",
    );
    assert_eq!(codes, ["U0001"]);
}

#[test]
fn accepts_a_lambdas_drops_where_it_is_called() {
    let types = "type Journal = { fd: i32; } impl Journal = { let drop(mut this): unit; }";
    let source = |main: &str| {
        format!(
            "{LOG}\
             impl Journal = {{ let drop(mut this) {{ let n = log(this.fd); }} }}\
             {main}"
        )
    };
    assert_computed(
        types,
        &source(
            "let main(): i32 { let g = () => { let f = Journal { fd: 1; }; return 0; }; return 0; }",
        ),
        "main()",
        "",
    );
    assert_computed(
        types,
        &source(
            "let main(): i32 { let g = () => { let f = Journal { fd: 1; }; return 0; }; return g(); }",
        ),
        "main()",
        "io",
    );
}

#[test]
fn rejects_a_destructor_naming_the_chain_through_a_closure() {
    let diagnostics = check_source(
        BIN,
        "let make(): i32 { let b = Box.new(1); return 1; }\
         impl Bin = { let drop(mut this) { let f = () => { return make(); }; let n = f(); } }",
    );
    let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
    assert!(
        messages.len() == 1 && messages[0].contains("Bin.drop → f → make → Box.new (alloc)"),
        "{messages:?}"
    );
}

const JOURNAL_TYPES: &str =
    "type Journal = { fd: i32; } impl Journal = { let drop(mut this): unit; }";

fn with_file(main: &str) -> String {
    format!(
        "{LOG}\
         impl Journal = {{ let drop(mut this) {{ let n = log(this.fd); }} }}\
         {main}"
    )
}

#[test]
fn accepts_calling_a_generic_that_drops_a_value_with_its_destructor_effects() {
    let generics = "let consume<T>(move x: T): unit { } let keep<T>(move x: T): T { return x; }\
                    let pass<T>(move x: T): unit { consume(move x); }";
    let computed = |main: &str, call: &str, effects: &str| {
        assert_computed(
            JOURNAL_TYPES,
            &with_file(&format!("{generics} {main}")),
            call,
            effects,
        );
    };
    // consume<Journal> drops a Journal.
    computed(
        "let main(): unit { consume(Journal { fd: 1; }); }",
        "main()",
        "io",
    );
    // pass<Journal> drops it through consume.
    computed(
        "let main(): unit { pass(Journal { fd: 1; }); }",
        "main()",
        "io",
    );
    // A generic that returns its value drops nothing.
    computed(
        "let open(): Journal { return keep(Journal { fd: 1; }); }",
        "open().fd",
        "io",
    );
    let kept = check_codes(
        JOURNAL_TYPES,
        &with_file(&format!(
            "{generics} let open(): Journal {{ return keep(Journal {{ fd: 1; }}); }}"
        )),
    );
    assert!(kept.is_empty(), "{kept:?}");
    computed("let main(): unit { consume(1); }", "main()", "");
}

#[test]
fn accepts_dropping_a_container_of_a_value_with_a_destructor_with_its_effects() {
    // Dropping a Box<Journal> runs Journal.drop.
    assert_computed(
        JOURNAL_TYPES,
        &with_file("let main(): i32 { let b = Box.new(Journal { fd: 1; }); return 0; }"),
        "main()",
        "alloc, io",
    );
    // Dropping an Option<Journal> runs Journal.drop.
    assert_computed(
        JOURNAL_TYPES,
        &with_file(
            "let main(): i32 { let o = Option.Some { value: Journal { fd: 1; }; }; return 0; }",
        ),
        "main()",
        "io",
    );
    // A Box<Journal> field is dropped with its record.
    assert_computed(
        &format!("{JOURNAL_TYPES} type Holder = {{ f: Box<Journal>; }}"),
        &with_file(
            "let main(): i32 { let h = Holder { f: Box.new(Journal { fd: 1; }); }; return 0; }",
        ),
        "main()",
        "alloc, io",
    );
    assert_computed(
        JOURNAL_TYPES,
        &with_file("let main(): i32 { let b = Box.new(1); return 0; }"),
        "main()",
        "alloc",
    );
}

#[test]
fn accepts_projecting_a_temporary_with_a_destructor_with_its_effects() {
    // The temporary mk() is dropped.
    assert_computed(
        JOURNAL_TYPES,
        &with_file(
            "let mk(): Journal { return Journal { fd: 1; }; }\
             let main(): i32 { let n = mk().fd; return n; }",
        ),
        "main()",
        "io",
    );
}

#[test]
fn accepts_dropping_a_closure_that_moved_a_value_with_a_destructor_with_its_effects() {
    // Dropping g drops the Journal it moved in.
    assert_computed(JOURNAL_TYPES, &with_file(
        "let main(): i32 { let f = Journal { fd: 1; }; let g = move () => { return f.fd; }; return 0; }",
    ), "main()", "io");
    // A borrowing closure leaves the Journal to `main`.
    assert_computed(JOURNAL_TYPES, &with_file(
        "let main(): i32 { let f = Journal { fd: 1; }; let g = () => { return f.fd; }; return g(); }",
    ), "main()", "io");
    let borrowed = check_codes(JOURNAL_TYPES, &with_file(
        "let main(): i32 { let f = Journal { fd: 1; }; let g = () => { return f.fd; }; return g(); }",
    ));
    assert!(borrowed.is_empty(), "{borrowed:?}");
}

#[test]
fn accepts_a_reference_local_without_its_targets_destructor_effects() {
    let codes = check_codes(
        JOURNAL_TYPES,
        &with_file("let peek(f: Journal): i32 { let r = f; return r.fd; }"),
    );
    assert!(codes.is_empty(), "a reference drops nothing: {codes:?}");
}

#[test]
fn accepts_matching_an_owned_option_of_a_value_with_a_destructor_with_its_effects() {
    assert_computed(JOURNAL_TYPES, &with_file(
        "let take(move o: Option<Journal>): i32 { return match (o) { Option.Some s => { 0 } Option.None => { 1 } }; }",
    ), "take(Option.None)", "io");
}

#[test]
fn accepts_a_value_moved_on_one_path_only_with_its_destructor_effects() {
    // The other path drops f.
    assert_computed(
        JOURNAL_TYPES,
        &with_file(
            "let sink(move f: Journal): unit { } let wrap(move f: Journal): unit { sink(move f); }\
         let main(flag: bool): i32 { let f = Journal { fd: 1; }; if (flag) { sink(move f); } return 0; }",
        ),
        "main(true)",
        "io",
    );
}

#[test]
fn accepts_a_static_call_on_a_type_with_a_destructor() {
    let codes = check_codes(&format!("{JOURNAL_TYPES} impl Journal = {{ let make(): Journal; }}"), &format!("{LOG}\
         impl Journal = {{ let drop(mut this) {{ let n = log(this.fd); }} let make(): Journal {{ return Journal {{ fd: 1; }}; }} }}\
         let open(): Journal {{ return Journal.make(); }}"
    ));
    assert!(codes.is_empty(), "the type name is no temporary: {codes:?}");
}

#[test]
fn accepts_a_consuming_method_of_a_generic_impl_with_its_values_drop_effects() {
    // eat drops a Holder<Journal>.
    assert_computed(&format!("{JOURNAL_TYPES} type Holder<T> = {{ item: T; }} impl<T> Holder<T> = {{ let eat(move this: Self): unit; }}"), &format!("{LOG}\
         impl Journal = {{ let drop(mut this) {{ let n = log(this.fd); }} }}\
         impl<T> Holder<T> = {{ let eat(move this: Self) {{ }} }}\
         let main(): unit {{ let h = Holder {{ item: Journal {{ fd: 1; }}; }}; h.eat(); }}"
    ), "main()", "io");
}

#[test]
fn accepts_a_turbofish_stage_into_a_generic_with_its_values_drop_effects() {
    assert_computed(
        JOURNAL_TYPES,
        &with_file(
            "let consume<T>(move x: T): unit { }\
         let main(): unit { Journal { fd: 1; } |> consume::<Journal>; }",
        ),
        "main()",
        "io",
    );
}

#[test]
fn accepts_replacing_or_matching_a_value_with_a_destructor_with_its_effects() {
    // The assignment drops the old Journal.
    assert_computed(
        JOURNAL_TYPES,
        &with_file(
            "let open(): i32 { let mut g = Journal { fd: 1; }; g = Journal { fd: 2; }; let n = g.fd; return 0; }",
        ),
        "open()",
        "io",
    );
    // The matched temporary is dropped.
    assert_computed(
        JOURNAL_TYPES,
        &with_file(
            "let mo(): Option<Journal> { return Option.None; }\
         let main(): i32 { return match (mo()) { Option.Some s => { 0 } Option.None => { 1 } }; }",
        ),
        "main()",
        "io",
    );
}

// `panic`, `unwrap` and `expect` have the `panic`
// effect, which a destructor may have (03 §09.05).
// `panic` is computed, never required (03 §09.03).
#[test]
fn accepts_unwrap_and_panic_without_declaring_panic() {
    let codes = check_codes(
        "",
        "let get(o: Option<i32>): i32 { return Option.unwrap(o); }\
         let stop(): i32 { return panic(\"stop\"); }",
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn accepts_a_destructor_calling_unwrap() {
    let codes = check_codes(
        "type Slot = { value: i32; } impl Slot = { let drop(mut this): unit; }",
 "impl Slot = { let drop(mut this) { let n = Option.unwrap(Option.Some { value: this.value; }); } }",
    );
    assert!(codes.is_empty(), "{codes:?}");
}

// 03 §09.05: a panic aborts without running destructors, so a value alive at
// `panic(…)` is not dropped there; it still is on every other path.
#[test]
fn accepts_a_panic_path_without_its_values_destructor_effects() {
    let source = with_file(
        "let stop(): i32 { let f = Journal { fd: 1; }; panic(\"stop\"); }\
         let pick(o: Option<i32>): i32 { let f = Journal { fd: 1; }; return match (o) { Option.Some s => { s.value } Option.None => { panic(\"none\") } }; }",
    );
    assert_computed(JOURNAL_TYPES, &source, "stop()", "");
    // Only `pick`'s `Some` path drops `f`.
    assert_computed(JOURNAL_TYPES, &source, "pick(Option.None)", "io");
}

// A `$` stage is the call it stands for, not a partial application.
#[test]
fn accepts_the_effects_of_a_placeholder_stage() {
    assert_computed(
        "",
        "let log2(a: i32, n: i32): i32 { print(\"log\"); return n; }\
         let main(): i32 { return 1 |> log2(2, $); }",
        "main()",
        "io",
    );
}

// A `dyn` hides whose destructor runs, so it
// states the effects that drop may have (03 §09.03, 01 §05.04).
fn show_types() -> String {
    format!(
        "{JOURNAL_TYPES} @dyn trait Echo = {{ let echo(this): i32; }}\
         impl Journal = {{ when Echo {{ }} }}"
    )
}

fn with_show(main: &str) -> String {
    format!(
        "{LOG}\
         impl Journal = {{ let drop(mut this) {{ let n = log(this.fd); }} }}\
         impl Journal = {{ when Echo {{ let echo(this) {{ return this.fd; }} }} }}\
         {main}"
    )
}

#[test]
fn rejects_coercing_a_value_whose_drop_has_effects_to_a_dyn_without_them() {
    let codes = check_codes(
        &show_types(),
        &with_show("let main(): unit { let s: Box<dyn Echo> = Box.new(Journal { fd: 1; }); }"),
    );
    assert_eq!(codes, ["O0019"], "{codes:?}");
    let closure = check_codes(
        JOURNAL_TYPES,
        &with_file(
            "let main(): unit { let f = Journal { fd: 1; };\
         let g: Box<dyn Fn() -> i32> = Box.new(move () => { return f.fd; }); }",
        ),
    );
    assert_eq!(
        closure,
        ["O0019"],
        "a moved `Journal` is dropped with the closure: {closure:?}"
    );
}

#[test]
fn accepts_a_dyn_that_states_the_drop_effects_of_what_it_holds() {
    let codes = check_codes(
        &show_types(),
        &with_show(
            "let main(): unit { let s: Box<dyn Echo @effects(io)> = Box.new(Journal { fd: 1; }); }\
         let other(): unit { let f = Journal { fd: 1; };\
         let g: Box<dyn Fn() -> i32 @effects(io)> = Box.new(move () => { return f.fd; }); }",
        ),
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn accepts_dropping_a_dyn_with_its_stated_drop_effects() {
    // Dropping `s` may run a `Journal`'s destructor.
    assert_computed(
        &show_types(),
        &with_show("let take(move s: Box<dyn Echo @effects(io)>): unit { }"),
        "take(Box.new(Journal { fd: 1; }))",
        "alloc, io",
    );
}

#[test]
fn accepts_a_consuming_generic_operator_with_its_values_drop_effects() {
    let types = format!(
        "{JOURNAL_TYPES} type Wrap<T> = {{ value: T; }}\
         impl<T> Wrap<T> = {{ when Add {{ type Output = Wrap<T>; }} }}"
    );
    let source = format!(
        "{LOG}\
         impl Journal = {{ let drop(mut this) {{ let n = log(this.fd); }} }}\
         impl<T> Wrap<T> = {{ when Add {{ let add(this, other) {{ return this; }} }} }}\
         let main(move a: Wrap<Journal>, move b: Wrap<Journal>): Wrap<Journal> {{ return a + b; }}"
    );
    // `add` drops `other`, a `Wrap<Journal>`.
    assert_computed(
        &types,
        &source,
        "main(Wrap { value: Journal { fd: 1; }; }, Wrap { value: Journal { fd: 2; }; }).value.fd",
        "io",
    );
}

// A lambda borrowed in place as `&dyn Fn` is dropped by its owner, not
// through the `dyn`; a `dyn` owned inside its body is still checked.
#[test]
fn accepts_a_move_lambda_borrowed_in_place_as_a_dyn_fn() {
    let codes = check_codes(
        &show_types(),
        &with_show(
            "let take(s: dyn Fn() -> i32): i32 { return s(); }\
         let mk(): i32 { let f = Journal { fd: 1; };\
         return take((move () => { return f.fd; })); }",
        ),
    );
    assert!(codes.is_empty(), "{codes:?}");
    let inner = check_codes(
        &show_types(),
        &with_show(
            "let take(s: dyn Fn() -> i32 @effects(alloc, io)): i32 { return s(); }\
         let mk(): i32 { return take(() => {\
         let s: Box<dyn Echo> = Box.new(Journal { fd: 1; }); return 1; }); }",
        ),
    );
    assert_eq!(inner, ["O0019"], "{inner:?}");
}

#[test]
fn rejects_storing_a_value_in_a_dyn_field_without_its_drop_effects() {
    let types = |effects: &str| {
        format!(
            "{JOURNAL_TYPES} type H = {{ s: Box<dyn Echo{effects}>; }}\
             @dyn trait Echo = {{ let echo(this): i32; }}\
             impl Journal = {{ when Echo {{ }} }}"
        )
    };
    let source = format!(
        "{LOG}\
             impl Journal = {{ let drop(mut this) {{ let n = log(this.fd); }} }}\
             impl Journal = {{ when Echo {{ let echo(this) {{ return this.fd; }} }} }}\
             let mk(): H {{ return H {{ s: Box.new(Journal {{ fd: 1; }}); }}; }}"
    );
    let codes = check_codes(&types(""), &source);
    assert_eq!(codes, ["O0019"], "{codes:?}");
    let stated = check_codes(&types(" @effects(io)"), &source);
    assert!(stated.is_empty(), "{stated:?}");
}

// A type parameter's value made a `dyn` is
// checked where the generic is instantiated.
#[test]
fn rejects_instantiating_a_generic_that_makes_a_dyn_of_a_value_without_its_drop_effects() {
    let generics = "let boxed<T: Echo>(move x: T): Box<dyn Echo> { return Box.new(move x); }\
                    let forward<U: Echo>(move x: U): Box<dyn Echo> { return boxed(move x); }";
    let codes = check_codes(
        &show_types(),
        &with_show(&format!(
            "{generics} let main(): unit {{ let s = boxed(Journal {{ fd: 1; }}); }}"
        )),
    );
    assert_eq!(codes, ["O0019"], "{codes:?}");
    let codes = check_codes(
        &show_types(),
        &with_show(&format!(
            "{generics} let main(): unit {{ let s = forward(Journal {{ fd: 1; }}); }}"
        )),
    );
    assert_eq!(codes, ["O0019"], "through a forwarding generic: {codes:?}");
    // The generic used as a value takes its `T` where it is named.
    let codes = check_codes(
        &show_types(),
        &with_show(&format!(
            "{generics} let main(): unit {{ let f = boxed; let s = f(Journal {{ fd: 1; }}); }}"
        )),
    );
    assert_eq!(codes, ["O0019"], "a generic bound to a local: {codes:?}");
    let codes = check_codes(
        &show_types(),
        &with_show(&format!(
            "{generics} let pass<V: Echo>(move x: V): Box<dyn Echo> {{ let f = boxed; return f(move x); }}\
         let main(): unit {{ let s = pass(Journal {{ fd: 1; }}); }}"
        )),
    );
    assert_eq!(codes, ["O0019"], "forwarded through a local: {codes:?}");
}

#[test]
fn accepts_instantiating_a_generic_that_makes_a_dyn_of_a_value_its_effects_cover() {
    let source = with_show(
        "impl Plain = { when Echo { let echo(this) { return this.n; } } }\
         let boxed<T: Echo>(move x: T): Box<dyn Echo> { return Box.new(move x); }\
         let loud<T: Echo>(move x: T): Box<dyn Echo @effects(io)> { return Box.new(move x); }\
         let main(): unit { let s = boxed(Plain { n: 1; }); }\
         let other(): unit { let s = loud(Journal { fd: 1; }); }",
    );
    let types = format!(
        "{} type Plain = {{ n: i32; }} impl Plain = {{ when Echo {{ }} }}",
        show_types()
    );
    let codes = check_codes(&types, &source);
    assert!(codes.is_empty(), "{codes:?}");
}

// Allocating is the `alloc` effect, for every constructor; freeing is not,
// so a destructor may free a box but not make one (02 §06.03, 03 §09.03).
#[test]
fn rejects_allocating_in_a_destructor_but_frees_boxes_anywhere() {
    let types = "type Bin = { value: i32; }\
                 type Holder = { inner: Box<Bin>; }\
                 impl Holder = { let drop(mut this): unit; }";
    for body in [
        "let main() { let b = Box.tryNew(1); }",
        "let main() { let arena = Arena.new(); let b = Box.newIn(1, arena); }",
        "let main() { let arena = Arena.new(); let b = Box.tryNewIn(1, arena); }",
    ] {
        assert_computed(
            types,
            &format!("impl Holder = {{ let drop(mut this) {{ }} }} {body}"),
            "main()",
            "alloc",
        );
    }
    let destructor = check_source(
        types,
        "impl Holder = { let drop(mut this) { let b = Box.tryNew(this.inner.value); } }",
    );
    assert_eq!(count_code(&destructor, "O0008"), 1, "{destructor:?}");
    let frees = check_source(
        types,
        "impl Holder = { let drop(mut this) { this.inner.value = 0; } }\
         let release(move b: Box<Bin>) { }\
         let discard(move h: Holder) { }",
    );
    assert!(frees.is_empty(), "{frees:?}");
}

// The `Vec` and `String` forms of the allocation
// rules (02 §06.03, §07.06). Growing one is the `alloc` effect; `Vec.newIn`
// holds the arena's borrow as an arena box does.
#[test]
fn accepts_growing_a_collection_as_alloc() {
    for body in [
        "let main() { let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); }",
        "let main() { let mut v: Vec<i32> = Vec.new(); let r = Vec.tryPush(mut v, 1); }",
        "let main() { let mut v: Vec<i32> = Vec.new(); Vec.insert(mut v, 0, 1); }",
        "let main() { let mut v: Vec<i32> = Vec.new(); Vec.reserve(mut v, 4); }",
        "let main() { let v: Vec<i32> = Vec.withCapacity(4); }",
        "let main() { let mut v: Vec<i32> = Vec.new(); let w: Vec<i32> = Vec.new(); Vec.extend(mut v, move w); }",
        "let main() { let s = String.from(\"a\"); }",
        "let main() { let mut s = String.new(); String.push(mut s, \"a\"); }",
        "let main() { let arena = Arena.new(); let mut v: Vec<i32, Arena> = Vec.newIn(arena); Vec.push(mut v, 1); }",
        // Through a generic helper, too.
        "let grow<T>(mut v: Vec<T>, move x: T): unit { Vec.push(v, move x); } let main() { let mut v: Vec<i32> = Vec.new(); grow(mut v, 1); }",
    ] {
        assert_computed("", body, "main()", "alloc");
    }
    let reads = check_source(
        "",
        "let main(): usize { let mut v: Vec<i32> = Vec.new(); let n = Vec.len(v); \
         let s = String.new(); Vec.clear(mut v); return n + String.len(s); }",
    );
    assert!(reads.is_empty(), "{reads:?}");
}

// Guaranteed fusion (03 §09.04). The decision depends only
// on the source: steps then a consumer or a `for`, nothing but `panic` in
// the steps and in destroying what a consuming step drops, and no
// intermediate bound to a name.
fn pipelines(project: &TempProject) -> (Vec<Pipeline>, Vec<Diagnostic>) {
    let output = project.output();
    (output.pipelines, output.diagnostics)
}

const PLAYER: &str = "type Player = { alive: bool; score: i32; }";

const PLAYER_FUNCTIONS: &str = "let isAlive(p: Player): bool { return p.alive; }\
     let calculateScore(move p: Player): i32 { return p.score; }\
     let scoreOf(p: Player): i32 { return p.score; }";

#[test]
fn accepts_the_guaranteed_fusion_example_as_fused_in_both_namespaces() {
    let project = temp_project(
        PLAYER,
        &format!(
            "{PLAYER_FUNCTIONS}\
             let total(move players: Vec<Player>): i32 {{\
                 return players |> Vec.filter(move $, isAlive) |> Vec.map(calculateScore) |> Vec.sum(); }}\
             let borrowed(players: Vec<Player>): i32 {{\
                 return Vec.sum(Slice.map(players, scoreOf)); }}\
             let pairs(a: Vec<i32>, b: Vec<i32>): usize {{\
                 return Slice.zip(a, b) |> Vec.enumerate() |> Vec.count(); }}"
        ),
    );
    let (pipelines, diagnostics) = pipelines(&project);
    assert!(diagnostics.is_empty(), "no alloc needed: {diagnostics:?}");
    let shapes: Vec<(Vec<String>, String, bool)> = pipelines
        .iter()
        .map(|p| (p.steps.clone(), p.consumer.clone(), p.fused))
        .collect();
    assert_eq!(
        shapes,
        [
            (
                vec!["Vec.filter".to_owned(), "Vec.map".to_owned()],
                "Vec.sum".to_owned(),
                true
            ),
            (vec!["Slice.map".to_owned()], "Vec.sum".to_owned(), true),
            (
                vec!["Slice.zip".to_owned(), "Vec.enumerate".to_owned()],
                "Vec.count".to_owned(),
                true
            ),
        ],
        "{pipelines:?}"
    );
}

#[test]
fn accepts_a_chain_whose_stages_write_the_piped_value_as_fused() {
    // `x |> f($, a)` is `x |> f(a)` (03 §09.04.01): the stage is still a step.
    let project = temp_project(
        "",
        "let isBig(n: i32): bool { return n > 2; }\
         let big(v: Vec<i32>): usize { return v |> Slice.filter($, isBig) |> Vec.count($); }",
    );
    let (pipelines, diagnostics) = pipelines(&project);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert!(
        matches!(&pipelines[..], [p] if p.fused && p.consumer == "Vec.count" && p.steps == ["Slice.filter"]),
        "{pipelines:?}"
    );
}

#[test]
fn accepts_a_for_loop_over_zip_mut_as_fused() {
    let project = temp_project(
        "",
        "let addAll(mut w: Vec<i32>, v: Vec<i32>) {\
             for (let (a, b) in Slice.zipMut(w, v)) { a = a + b; } }",
    );
    let (pipelines, diagnostics) = pipelines(&project);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert!(
        matches!(&pipelines[..], [p] if p.fused && p.consumer == "for" && p.steps == ["Slice.zipMut"]),
        "{pipelines:?}"
    );
}

#[test]
fn rejects_fusing_a_chain_with_a_named_intermediate() {
    let source = |effects: &str| {
        format!(
            "{effects} let double(move v: Vec<i32>): i32 {{\
                 let m: Vec<i32> = Vec.map(move v, (x: i32) => {{ return x * 2; }});\
                 return Vec.sum(move m); }}"
        )
    };
    let project = temp_project("", &source(""));
    let (pipelines, diagnostics) = pipelines(&project);
    assert!(
        matches!(&pipelines[..], [p] if !p.fused && p.steps == ["Vec.map"]
            && p.reason.as_deref().is_some_and(|reason| reason.contains("`m`"))),
        "{pipelines:?}"
    );
    assert!(
        matches!(&diagnostics[..], [d] if d.code == "W0001"
            && d.severity == crate::diagnostic::Severity::Warning
            && d.message.contains("`m`")),
        "the lint names why: {diagnostics:?}"
    );
}

#[test]
fn rejects_fusing_a_chain_that_drops_elements_with_io() {
    let project = temp_project(
        "type Journal = { fd: i32; } impl Journal = { let drop(mut this): unit; }",
        "impl Journal = { let drop(this) { print(\"close\"); } }\
         let fdOf(f: Journal): i32 { return f.fd; }\
         let open(move files: Vec<Journal>): usize {\
             return files |> Vec.filter(move $, (f: Journal) => { return f.fd > 2; }) |> Vec.count(); }\
         let borrowed(files: Vec<Journal>): i32 { return Vec.sum(Slice.map(files, fdOf)); }",
    );
    let (pipelines, diagnostics) = pipelines(&project);
    let fused: Vec<bool> = pipelines.iter().map(|p| p.fused).collect();
    assert_eq!(
        fused,
        [false, true],
        "borrowed elements are never dropped: {pipelines:?}"
    );
    assert!(
        pipelines[0]
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("Journal`") && reason.contains("io")),
        "{pipelines:?}"
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["W0001"], "{diagnostics:?}");
}

// A `for` may leave early, which destroys the elements its chain built and
// the loop never reached: their drop counts too.
#[test]
fn rejects_fusing_a_for_loop_whose_elements_drop_with_io() {
    let project = temp_project(
        "type Journal = { fd: i32; } impl Journal = { let drop(mut this): unit; }",
        "impl Journal = { let drop(this) { print(\"close\"); } }\
         let open(fd: i32): Journal { return Journal { fd: fd; }; }\
         let first(fds: Vec<i32>): i32 {\
             for (let f in Slice.map(fds, open)) { return f.fd; } return 0; }",
    );
    let (pipelines, diagnostics) = pipelines(&project);
    assert!(
        matches!(&pipelines[..], [p] if !p.fused && p.consumer == "for"),
        "{pipelines:?}"
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["W0001"], "{diagnostics:?}");
}

// One warning for a bound intermediate however many consumers read it, and
// a turbofish stage is a stage.
#[test]
fn accepts_one_lint_per_bound_intermediate_and_turbofish_stages() {
    let project = temp_project(
        "",
        "let twice(v: Vec<i32>): usize {\
             let m: Vec<i32> = Slice.map(v, (x: i32) => { return x; });\
             return Slice.count(m) + Slice.count(m); }\
         let typed(move v: Vec<i32>, move w: Vec<i32>): usize { return Vec.zip::<i32, Global>(move v, move w) |> Vec.count(); }",
    );
    let (pipelines, diagnostics) = pipelines(&project);
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["W0001"], "{diagnostics:?}");
    let fused: Vec<bool> = pipelines.iter().map(|p| p.fused).collect();
    assert_eq!(fused, [false, true], "{pipelines:?}");
}

// A lazy step's effects count where the step is written (03 §09.04). An
// operation that destroys elements runs their `drop` where it is called
// (03 §09.03): a dropping consumer of a `Vec` or a sequence, `Vec.clear`, and
// a `drain` sequence destroyed unconsumed.
#[test]
fn accepts_sequence_and_element_drop_effects_where_they_run() {
    let diagnostics = check_source(
        "type Journal = { fd: i32; } impl Journal = { let drop(mut this): unit; }",
        "impl Journal = { let drop(this) { print(\"close\"); } }\
         let say(x: i32): i32 { print(\"say\"); return x; }\
         let loud(mut v: Vec<i32>): usize { return Slice.sequence(v) |> Sequence.map(say) |> Sequence.count(); }\
         let close(mut files: Vec<Journal>): usize { return Vec.drain(files) |> Sequence.count(); }\
         let leave(mut files: Vec<Journal>): usize { let q = Vec.drain(files); return 0; }\
         let count(mut files: Vec<Journal>): usize { return Vec.count(Vec.drain(files) |> Sequence.collect()); }\
         let clear(mut files: Vec<Journal>): usize { Vec.clear(files); return 0; }\
         let borrowed(mut files: Vec<Journal>): usize { return Slice.sequence(files) |> Sequence.count(); }\
         let limit<T, F: Fn(mut Vec<T>) -> usize @effects()>(move run: F, mut v: Vec<T>): usize { return run(v); }\
         let check(mut numbers: Vec<i32>, mut files: Vec<Journal>): usize {\
             return limit(loud, numbers) + limit(close, files) + limit(leave, files)\
                 + limit(count, files) + limit(clear, files) + limit(borrowed, files); }",
    );
    let (extra, others) = beyond_limit(&diagnostics);
    assert!(
        extra == ["io"; 5] && others.is_empty(),
        "every function but `borrowed` is io: {diagnostics:?}"
    );
}

// `print` is `io`, which a destructor may have (03 §09.03); only `alloc` and
// `block` are O0008 there.
#[test]
fn accepts_print_as_io_in_a_function_and_a_destructor() {
    assert_computed("", "let quiet() { print(\"x\"); }", "quiet()", "io");
    let types = "type Log = { n: i32; } impl Log = { let drop(mut this): unit; }";
    let declared = check_source(
        types,
        "impl Log = { let drop(this) { print(\"bye\"); } }\
         let loud() { print(\"x\"); }",
    );
    assert!(declared.is_empty(), "{:?}", declared);
}

// A default body is checked against its signature's
// `@effects` once, in the trait.
#[test]
fn rejects_a_default_body_with_an_undeclared_effect() {
    let schema = "trait Make = {\
            let size(this): i32;\
            let boxed(this): Box<i32> { return Box.new(this.size()); }\
         }";
    let diagnostics = check_source(schema, "");
    let edit = only_edit(&diagnostics, "O0014");
    assert_eq!(edit.replacement, "@effects(alloc) ");
    assert!(edit.range.path.ends_with("main.srd"), "{edit:?}");
    assert_eq!(
        edit.range.start_byte as usize,
        schema.find("let boxed").unwrap()
    );
}

// An impl that inherits a method has the effects its trait declares.
#[test]
fn accepts_the_effects_of_an_inherited_method() {
    let schema = "type Bin = { v: i32; }\
         trait Make = {\
            let size(this): i32;\
            @effects(alloc) let boxed(this): Box<i32> { return Box.new(this.size()); }\
         }\
         impl Bin = { when Make; }";
    let project = temp_project(
        schema,
        "impl Bin = { when Make { let size(this) { return this.v; } } }\
         let main(): i32 { let b: Bin = { v: 1; }; let x = b.boxed(); return x; }",
    );
    let output = project.output();
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let key = crate::resolver::SymbolKey {
        module: vec!["main".to_owned()],
        name: "Bin.boxed".to_owned(),
        kind: crate::resolver::SymbolKind::Method,
    };
    let effects = output.effects.get(&key);
    assert!(
        effects.is_some_and(|set| set.contains(crate::effect::Effect::Alloc)),
        "{:?}",
        output.effects
    );
}

#[test]
fn accepts_knowing_the_effects_of_dropping_a_record_with_a_text_field() {
    // `String` is `String<A = Global>`: dropping it runs `Global`'s drop,
    // never an unknown `A` (04 §11.03.08 "Type, effects and constraints").
    let project = temp_project(
        "type Entry = { name: String; score: i32; }",
        "let makeEntry() { let entry = Entry { name: String.from(\"Ada\"); score: 1 }; }\
         let dropText(move s: String) {}",
    );
    let output = project.output();
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    for name in ["makeEntry", "dropText"] {
        let key = crate::resolver::SymbolKey {
            module: vec!["main".to_owned()],
            name: name.to_owned(),
            kind: crate::resolver::SymbolKind::Function,
        };
        assert!(
            output.effects.contains_key(&key),
            "{name} has known effects {:?}",
            output.effects.keys().collect::<Vec<_>>()
        );
    }
}

#[test]
fn accepts_calling_a_generic_that_drops_an_associated_type_with_its_destructor_effects() {
    let types = format!(
        "{JOURNAL_TYPES}\
         trait Source = {{ type Item; let take(mut this): Self.Item; }}\
         type Files = {{ n: i32; }}\
         impl Files = {{ when Source {{ type Item = Journal; }} }}\
         type Numbers = {{ n: i32; }}\
         impl Numbers = {{ when Source {{ type Item = i32; }} }}"
    );
    let source = |main: &str| {
        with_file(&format!(
            "impl Files = {{ when Source {{ let take(this) {{ return Journal {{ fd: this.n; }}; }} }} }}\
             impl Numbers = {{ when Source {{ let take(this) {{ return this.n; }} }} }}\
             let drain<S: Source>(mut s: S): unit {{ let item: S.Item = s.take(); }}\
             {main}"
        ))
    };
    // drain<Files> drops a Journal.
    assert_computed(
        &types,
        &source("let main(): unit { let mut s = Files { n: 1; }; drain(mut s); }"),
        "main()",
        "io",
    );
    // outer<Files> drops a Journal through drain.
    assert_computed(
        &types,
        &source(
            "let outer<S: Source>(mut s: S): unit { drain(s); }\
             let main(): unit { let mut s = Files { n: 1; }; outer(mut s); }",
        ),
        "main()",
        "io",
    );
    assert_computed(
        &types,
        &source("let main(): unit { let mut s = Numbers { n: 1; }; drain(mut s); }"),
        "main()",
        "",
    );
}

#[test]
fn rejects_instantiating_a_generic_that_makes_a_dyn_of_an_associated_type_without_its_drop_effects()
{
    let types = format!(
        "{} trait Source = {{ type Item: Echo; let take(mut this): Self.Item; }}\
         type Files = {{ n: i32; }}\
         impl Files = {{ when Source {{ type Item = Journal; }} }}\
         type Numbers = {{ n: i32; }}\
         impl Numbers = {{ when Echo {{ }} }}\
         impl Numbers = {{ when Source {{ type Item = Numbers; }} }}",
        show_types()
    );
    let source = |main: &str| {
        with_show(&format!(
            "impl Files = {{ when Source {{ let take(this) {{ return Journal {{ fd: this.n; }}; }} }} }}\
             impl Numbers = {{ when Echo {{ let echo(this) {{ return this.n; }} }} }}\
             impl Numbers = {{ when Source {{ let take(this) {{ return Numbers {{ n: this.n; }}; }} }} }}\
             let boxed<S: Source>(mut s: S): Box<dyn Echo> {{ return Box.new(s.take()); }}\
             let wrap<T: Echo>(move x: T): Box<dyn Echo> {{ return Box.new(move x); }}\
             let forward<S: Source>(mut s: S): Box<dyn Echo> {{ return wrap(s.take()); }}\
             {main}"
        ))
    };
    let files = check_codes(
        &types,
        &source("let main(): unit { let mut s = Files { n: 1; }; let b = boxed(mut s); }"),
    );
    assert_eq!(files, ["O0019"], "boxed<Files> makes a dyn of a Journal");
    let forwarded = check_codes(
        &types,
        &source("let main(): unit { let mut s = Files { n: 1; }; let b = forward(mut s); }"),
    );
    assert_eq!(forwarded, ["O0019"], "through wrap: {forwarded:?}");
    let numbers = check_codes(
        &types,
        &source("let main(): unit { let mut s = Numbers { n: 1; }; let b = boxed(mut s); }"),
    );
    assert!(numbers.is_empty(), "{numbers:?}");
}

// A method named as a value has its declared effects where it is named
// (03 §09.01, §09.03).
#[test]
fn accepts_an_allocating_operation_value_as_alloc_where_it_is_called() {
    assert_computed(
        "",
        "let fill(mut v: Vec<i32>): unit { let push = Vec.push; push(v, 1); }",
        "let mut v: Vec<i32> = Vec.new(); fill(mut v)",
        "alloc",
    );
    let codes = check_codes(
        "",
        "let apply<F: Fn(mut Vec<i32>, i32) -> unit @effects()>(move f: F, mut v: Vec<i32>): unit { f(v, 1); }\
         let fill(mut v: Vec<i32>): unit { apply(Vec.push, v); }",
    );
    assert_eq!(codes, ["O0016"]);
}

#[test]
fn accepts_a_method_value_coerced_to_dyn_fn_with_its_effects() {
    let types = "type P = { v: i32; } impl P = { let get(this): i32; let echo(this): i32; }";
    let codes = check_codes(
        types,
        &format!(
            "{LOG}\
         impl P = {{ let get(this) {{ return this.v; }} let echo(this) {{ return log(this.v); }} }}\
         let pure(): Box<dyn Fn(P) -> i32> {{ return Box.new(P.get); }}\
         let logged(): Box<dyn Fn(P) -> i32 @effects(io)> {{ return Box.new(P.echo); }}"
        ),
    );
    assert!(codes.is_empty(), "{codes:?}");
    let codes = check_codes(
        types,
        &format!(
            "{LOG}\
         impl P = {{ let get(this) {{ return this.v; }} let echo(this) {{ return log(this.v); }} }}\
         let wrong(): Box<dyn Fn(P) -> i32> {{ return Box.new(P.echo); }}"
        ),
    );
    assert_eq!(codes, ["O0017"]);
}

// Dropping the last owner of an `Rc<T>` destroys the `T`, so dropping an
// `Rc<T>` has `T`'s drop effects, as dropping a `Box<T>` does (02 §06.04).
#[test]
fn accepts_the_drop_effects_of_the_value_at_an_rc_drop() {
    let types = "type Journal = { fd: i32; } impl Journal = { let drop(mut this): unit; }";
    let file = "impl Journal = { let drop(this) { print(\"close\"); } }";
    // An `Rc<Journal>` drop is `io`.
    assert_computed(
        types,
        &format!("{file} let main(): i32 {{ let f = Rc.new(Journal {{ fd: 1; }}); return f.fd; }}"),
        "main()",
        "alloc, io",
    );
    assert_computed(
        types,
        &format!("{file} let main(): i32 {{ let f = Rc.new(Journal {{ fd: 1; }}); let g = f.clone(); return g.fd; }}"),
        "main()",
        "alloc, io",
    );
}

// Atomic operations never wait, so they are no effect (02 §06.04, 03 §09.03).
#[test]
fn accepts_atomic_operations_in_a_function_without_effects() {
    let diagnostics = check_source(
        "",
        "let bump(a: AtomicU64): u64 {\
           a.store(a.load());\
           let old = a.swap(5);\
           let found = match (a.compareExchange(5, 6)) { Result.Ok ok => { ok.value } Result.Err err => { err.error } };\
           let added = a.fetchAdd(1);\
           let taken = a.fetchSub(1);\
           let anded = a.fetchAnd(3);\
           return a.fetchOr(4);\
         }\
         let main(): u64 { let a = AtomicU64.new(0); return bump(a); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// Waiting for a thread is `block` (03 §09.03); starting one is `alloc`.
#[test]
fn accepts_join_as_block_and_spawn_as_alloc() {
    assert_computed(
        "",
        "let main(): i32 {\
           let h = Thread.spawn(move () => { return 1; });\
           return JoinHandle.join(move h);\
         }",
        "main()",
        "alloc, block",
    );
}

#[test]
fn accepts_lock_as_block() {
    let source = "let wait(m: Mutex<i64>, l: RwLock<i64>, which: i32) {\
         if (which == 0) { let g = m.lock(); }\
         if (which == 1) { let g = l.read(); }\
         if (which == 2) { let g = l.write(); } }\
         let attempt(m: Mutex<i64>) { let g = m.tryLock(); }";
    let locks = "let one: i64 = 1; let m = Mutex.new(one); let l = RwLock.new(one); ";
    for which in 0..3 {
        assert_computed("", source, &format!("{locks}wait(m, l, {which})"), "block");
    }
    // `tryLock` never waits.
    assert_computed("", source, &format!("{locks}attempt(m)"), "");
}

#[test]
fn rejects_lock_inside_drop() {
    let codes = check_codes(
        "type Bin = { m: Mutex<i32>; }\
         impl Bin = { let drop(mut this): unit; }",
        "impl Bin = { let drop(mut this) { let g = this.m.lock(); } }",
    );
    assert!(codes.contains(&"O0008".to_owned()), "{codes:?}");
}

#[test]
fn accepts_parallel_for_as_alloc_and_block() {
    assert_computed(
        "",
        "let fill(mut out: Vec<i64>, n: usize) { parallel for (let i in 0..n) { out[i] = 1; } }",
        "let mut v: Vec<i64> = Vec.new(); fill(mut v, 0)",
        "alloc, block",
    );
}

// `String.of` and `with` have the `alloc` of `show` (02 §07.06).
#[test]
fn accepts_string_with_as_alloc() {
    assert_computed(
        "",
        "let label(n: i32): String { return String.withText(String.with(String.new(), n), \"!\"); }",
        "label(1)",
        "alloc",
    );
}

#[test]
fn rejects_limited_callbacks_that_call_compiler_implemented_operations() {
    // `print` has a placeholder body (04 §11.02): its effects are the stated
    // ones, never computed from the body.
    let diagnostics = check_source(
        "",
        "let apply<F>(move f: F, x: i32): i32 where F: Fn(i32) -> i32 @effects() { return f(x); }\
         let main(): i32 { return apply((value: i32) => { print(\"called\"); return value; }, 1); }",
    );
    assert_eq!(count_code(&diagnostics, "O0016"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_compiler_implemented_operations_without_redundant_declarations() {
    let diagnostics = check_source("", "let main(): unit { }");
    let redundant: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "W0006")
        .filter(|diagnostic| {
            diagnostic.message.starts_with("`panic`") || diagnostic.message.starts_with("`print`")
        })
        .collect();
    assert!(
        redundant.is_empty(),
        "built-ins keep their @effects {redundant:?}"
    );
}

#[test]
fn rejects_fusing_a_chain_whose_step_prints_with_the_lint() {
    // 03 §09.04.02 condition 2: a step with `io` runs as written.
    let diagnostics = check_source(
        "",
        "let total(move v: Vec<i32>): i32 { \
         return Vec.map(move v, (x: i32) => { print(\"x\"); return x; }) |> Vec.sum(); }",
    );
    assert_eq!(
        count_code(&diagnostics, "W0001"),
        1,
        "a printing step is unfused {diagnostics:?}"
    );
}

#[test]
fn accepts_fusing_a_chain_whose_step_allocates() {
    let diagnostics = check_source(
        "",
        "let total(move v: Vec<i32>): i32 { \
         return Vec.map(move v, (x: i32) => { let b = Box.new(x); return x; }) |> Vec.sum(); }",
    );
    assert_eq!(
        count_code(&diagnostics, "W0001"),
        0,
        "alloc keeps the chain fused {diagnostics:?}"
    );
}

#[test]
fn rejects_fusing_a_chain_whose_step_is_an_unstated_bound_with_the_lint() {
    // 03 §09.04.02 "In the checker and interpreter" rule 3: the caller picks
    // the function, so its effects aren't known where the chain is.
    let diagnostics = check_source(
        "",
        "let total<F>(move v: Vec<i32>, move f: F): i32 where F: Fn(i32) -> i32 { \
         return Vec.map(move v, move f) |> Vec.sum(); }",
    );
    assert_eq!(
        count_code(&diagnostics, "W0001"),
        1,
        "an unstated bound is unfused {diagnostics:?}"
    );
}

#[test]
fn accepts_fusing_a_chain_whose_step_is_a_bound_stating_no_effects() {
    let diagnostics = check_source(
        "",
        "let total<F>(move v: Vec<i32>, move f: F): i32 where F: Fn(i32) -> i32 @effects() { \
         return Vec.map(move v, move f) |> Vec.sum(); }",
    );
    assert_eq!(
        count_code(&diagnostics, "W0001"),
        0,
        "a pure bound fuses {diagnostics:?}"
    );
}

mod sweep {
    /// Every test of the effects pass has a counterpart in
    /// `compiler/tests/effects.tests.sr` (04 §11.01.01).
    #[test]
    fn accepts_a_struck_counterpart_of_every_effects_test() {
        let missing = crate::driver::stage_compare::missing_counterparts(
            &[include_str!("tests.rs")],
            &[include_str!("../../compiler/tests/effects.tests.sr")],
        );
        assert!(
            missing.is_empty(),
            "tests with no Struck counterpart: {missing:?}"
        );
    }

    use crate::driver::stage::effects_text;
    use crate::driver::stage_compare::{compare_projects, project_inputs, struck_compiler};

    /// The Struck effects pass of `compiler/` (04 §11.01.01), built
    /// natively, gives the effects, causes, chains and diagnostics of this
    /// one on every conformance fixture, package and example and on
    /// `compiler/`.
    #[test]
    fn accepts_the_struck_effects_pass_equal_to_this_one() {
        let Some(compiler) = struck_compiler() else {
            return;
        };
        let roots = project_inputs();
        let failures = compare_projects(&compiler.path, "effects", &roots, |root| {
            crate::driver::on_large_stack(|| effects_text(root))
        });
        assert!(
            failures.is_empty(),
            "the Struck effects pass differs on {} of {} projects:\n{}",
            failures.len(),
            roots.len(),
            failures.join("\n")
        );
    }
}
