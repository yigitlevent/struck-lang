# Bugs

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-244"></a>244 | A user type's type argument can't be a closure that holds no view | — | `type Holder<F> = { f: F; }` with `let h = Holder { f: move (x: usize) => { return x * 10; } };` is T0024 ("`Holder` is a user type, and user types can't hold references"), though the closure captures nothing. 02 §06.01.01 "Which types hold views" says a closure holds the views it captures, so a closure with only moved or copied captures holds none. `holds_borrow` in `src/typecheck/generics.rs` counts every `Type::Closure` as a borrow, and it runs before the capture kinds are final (`finish_captures`): the check needs to move after them and read the closure's captures. | 3–5 hours | Low | Low | A generic record can hold a callback without boxing it. |
