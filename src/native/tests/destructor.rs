use super::*;

#[test]
fn accepts_drops_on_every_exit_path_natively() {
    logs(
        "",
        "let early(stop: bool): i32 {\
           let a = Guard { id: 1; };\
           if (stop) { let b = Guard { id: 2; }; return 1; }\
           let c = Guard { id: 3; };\
           return 0;\
         }\
         let take(move g: Guard, n: i32): i32 { return n; }\
         let main(): i32 { let x = early(true); let y = early(false); return take(Guard { id: 4; }, x + y); }",
        "1",
        &[
            "Guard { id: 2 }",
            "Guard { id: 1 }",
            "Guard { id: 3 }",
            "Guard { id: 1 }",
            "Guard { id: 4 }",
        ],
    );
}

#[test]
fn accepts_assignments_and_temporaries_destroyed_in_order_natively() {
    logs(
        "impl Guard = { let look(this): i32; let make(id: i32): Guard; }",
        "impl Guard = { let look(this) { return this.id; } let make(id) { return Guard { id: id; }; } }\
         let main(): i32 {\
           let mut g = Guard { id: 1; };\
           g = Guard { id: 2; };\
           let seen = Guard { id: 3; }.look();\
           Guard.make(4);\
           let c = Guard { id: 5; };\
           return seen;\
         }",
        "3",
        &[
            "Guard { id: 1 }",
            "Guard { id: 3 }",
            "Guard { id: 4 }",
            "Guard { id: 5 }",
            "Guard { id: 2 }",
        ],
    );
}

#[test]
fn accepts_a_destructor_that_sees_and_changes_its_value_natively() {
    if let Some((did, destroyed)) = compare_project(&TempProject::with_files(
        "native",
        "type Cask = { n: i64; ok: bool; c: char; f: f64; } impl Cask = { let drop(mut this): unit; }",
        "impl Cask = { let drop(this) { this.n = this.n + 1; } }\
         let main(): i64 { let cell = Cask { n: -5; ok: true; c: '\\n'; f: 0.1; }; return cell.n; }",
    )) {
        assert_eq!(did, Did::Returned("-5".into()), "{did:?}");
        assert_eq!(
            destroyed,
            ["Cask { n: -5, ok: true, c: '\\n', f: 0.1 }"],
            "{destroyed:?}"
        );
    }
}

#[test]
fn accepts_an_abort_that_runs_no_destructors_natively() {
    if let Some((did, destroyed)) = drops(
        "",
        "let main(): i32 { let a = Guard { id: 1; }; panic(\"stop\"); }",
    ) {
        assert!(matches!(did, Did::Aborted(_)), "{did:?}");
        assert!(destroyed.is_empty(), "{destroyed:?}");
    }
}

#[test]
fn accepts_globals_initialized_on_first_use_natively() {
    returns(
        "let twice(n: i32): i32 { return n * 2; }\
         let base = twice(21);\
         let mut count = twice(1);\
         let unused = twice(2147483647);\
         let main(): i32 { count += 1; return base + count + base; }",
        "87",
    );
}

#[test]
fn accepts_a_global_initializer_that_aborts_on_first_use_natively() {
    aborts(
        "let twice(n: i32): i32 { return n * 2; }\
         let big = twice(2147483647);\
         let main(): i32 { let before = 1; return before + big; }",
        "overflow at src/main.sr:1:33",
    );
}

// A module-level `let` is a place a shared borrow can take; the borrow
// runs the binding's first-use initialization (01 §04.01).
#[test]
fn accepts_a_borrow_of_a_module_level_string() {
    prints(
        "let greeting = String.from(\"hi\");\
         let limit = 3;\
         let first(n: i32): i32 { return n; }\
         @effects(io) let main(): unit {\
           print(greeting);\
           let again: View<String<Global>> = greeting;\
           print(again);\
           let n = first(limit);\
           if (n == 3) { print(\"three\"); }\
         }",
        &["hi", "hi", "three"],
    );
}

#[test]
fn accepts_an_interpolated_literal_at_module_level() {
    prints(
        "let name = \"world\";\
         let greeting: String = \"hello {name}!\";\
         @effects(io) let main(): unit { print(greeting); }",
        &["hello world!"],
    );
}

#[test]
fn accepts_a_borrow_of_a_field_of_a_module_level_record() {
    prints_project(
        "type Config = { pub name: String; pub level: i32; }",
        "let config = Config { name: String.from(\"prod\"); level: 2; };\
         let level(n: i32): i32 { return n; }\
         @effects(io) let main(): unit {\
           print(config.name);\
           if (level(config.level) == 2) { print(\"two\"); }\
         }",
        &["prod", "two"],
    );
}
