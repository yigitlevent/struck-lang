# Bugs

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-354"></a>354 | The move cross-check merges two bindings of one name | — | In `let main(): i32 { let a = match (make(1)) { \| Result.Ok ok => { ok.value } \| Result.Err err => { return 0; } }; match (count(2)) { \| Result.Ok ok => {} \| Result.Err err => {} }; return a.id; }`, where `make` gives `Result<Guard, i32>` (`Guard` has a destructor) and `count` gives `Result<i32, i32>`, `crosscheck::project_drop_disagreements` reports `ok` as `{Whole, Partial}` for the ownership pass and `{Partial}` for drop elaboration: it keys a local by its function and name, so the two `ok`s are one, and only the ownership pass records the one with no destructor. The program is right; the check is wrong (04 §11.02 "Two move analyses"). Key both sides by where the local is declared: the ownership pass has `declared_at`; give the IR's named locals their declaration's byte offset in lowering and carry it in `LocalDrop`. A test in `src/lower/tests.rs` beside `accepts_move_analyses_that_agree_on_whole_moved_and_partly_moved_locals`. | 2–3 hours | Low | Low | The native sweep and the fuzz run fail on a correct program that reuses a binding name. |
