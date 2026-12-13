# §05.04 Traits and dispatch

[01 Design foundation](../index.md) · [Design documents](../../00-intro.md)

Traits provide shared behavior without class inheritance. Static dispatch and monomorphization are the default for generic code; dynamic dispatch requires an explicit `dyn` type and produces a performance warning. This section is the home of traits and `dyn`: other pages link here.

1. [Traits and impls](./05.04.01-traits-and-impls.md): declaring a trait, associated types and generic parameters, checking an impl, default method bodies, `Copy` and `Clone`.
2. [Operators](./05.04.02-operators.md): the operator traits, the arithmetic traits numbers have built in, and how an operator call is resolved.
3. [Coherence and the orphan rule](./05.04.03-coherence-and-the-orphan-rule.md): where an impl may be written, uniqueness, generic and blanket impls, overlap.
4. [Static dispatch](./05.04.04-static-dispatch.md): which impl a call runs, and monomorphization.
5. [`dyn`](./05.04.05-dyn.md): `@dyn` traits, `dyn` types, their drop effects and coercion.
6. [`when` sections](./05.04.06-when-sections.md): a type's one `impl` block, and what a section takes from its trait.
7. [Derived impls](./05.04.07-derived-impls.md): the `Clone`, `Eq`, `Ord` and `Show` a type has from its parts, with nothing written.
8. [Bit operators](./05.04.08-bit-operators.md): `&`, `|`, `^`, `<<`, `>>` and `!` on integers, rotation, and their traits.
9. [Number bounds](./05.04.09-number-bounds.md): `Integer` and `Float`, the sealed traits of one body for every integer or float type.
