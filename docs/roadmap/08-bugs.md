# Bugs

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-250"></a>250 | A string literal with parts can't be passed to a `str` parameter | — | `let main() { let name = "Ada"; print("Hello, {name}!"); }` is T0002 (`expected str, found String`), and the hint asks for a local: `let line = "…"; print(line);`. A named `String` passed to a read `str` parameter is accepted, and 06 §15.09.05 rule 7 lets a read parameter take a temporary as it is, so the temporary `String` should be lent as `str` for the call and destroyed after it, as a local would be. Fix in the type checker's argument coercion, with ownership and lowering giving the temporary a slot that lives to the end of the call; conformance fixtures pin the accepted call and its destruction. Then drop the hint in `src/typecheck/constants.rs` and the note in the tutorial's chapter 1. | 3–5 h | Medium | High | `print("…{x}…")` is the first line most programs write, and the tutorial has to teach a workaround in its first chapter. |
