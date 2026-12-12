# Bugs

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-243"></a>243 | A function value called through a field stops a native build | — | `let j = Job { run: Box.new(() => { return 1; }) }; return (j.run)();` with `type Job = { run: Box<dyn Fn() -> usize>; }` checks and runs in the interpreter, but `struck build` stops with "a call of a function value (not in the native backend yet)" (03 §09.01). In `src/lower/mod.rs` `call`, a field callee that is not a method returns that error; letting it fall through to the function-value path makes the ownership pass and drop elaboration disagree on `j`: the call must read the field through a borrow, not move it out. | 2–4 hours | Low | Low | A record of callbacks builds natively without binding each field to a local first. |
