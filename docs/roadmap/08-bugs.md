# Bugs

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-355"></a>355 | A named function passed to a `dyn Fn` parameter | — | `let double(x: i32): i32 { return x * 2; }` `let apply(f: dyn Fn(i32) -> i32, x: i32): i32 { return f(x); }` `let main(): i32 { return apply(double, 4); }` gives O0004 ("borrow target is not a supported local place") at `double`, though a function value becomes a `dyn Fn` (04 §11.02.12). A method path (`Parser.parseUnary`) passes, and binding the function to a local first (`let f = double; apply(f, 4)`) works around it, as `compiler/src/parser/expressions.sr` does. The read parameter lends its argument, and the ownership pass finds no place for a function name. | 2 hours | Low | Low | A function name is a value wherever a closure is. |
