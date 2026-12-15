# Bugs

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-340"></a>340 | A method call on a value typed as one variant | — | `let p = Problem.Missing { path: String.from("a") }; p.message();`, where `Problem` declares `message`, is T0006 "type `main:Problem.Missing` has no field `message`"; so is `Json.Object { fields: f }.write()`. A written variant takes its union's type only where a union is expected (01 §05.03), and method lookup keys on the variant. Decide first, in 06 §15.06, that a value typed as a variant reaches its union's methods when the variant has none of that name. Then map the receiver to its union at the call in the type checker, and give ownership, effects, the interpreter and lowering the same owner (one helper beside `method_owner`). | 1–2 days | Medium | Medium | A value built as one variant can't call its own type's methods without a type annotation or a `Type.method(value)` call. |
