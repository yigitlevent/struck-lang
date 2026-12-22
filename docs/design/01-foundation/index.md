# 01 Design foundation

[Design documents](../00-intro.md)

This folder states what Struck is for and the decisions the rest of the design rests on. It holds the design goals, one line for every design decision with a link to its home, and the type system: core properties, algebraic data types, traits and dispatch, and generics.

## §01.01 Executive summary

- [§01.01 Executive summary](./01.01-executive-summary.md): what Struck combines and the goal that ties it together.

## §02.01 Design goals

- [§02.01 Design goals](./02.01-design-goals.md): the foundational principles, the non-goals and the criteria a feature must meet.

## §03.01 Design decisions

- [§03.01 Design decisions](./03.01-design-decisions.md): one line per decision, each linking to the page that holds its rules.

## §04.01 Syntax

- [§04.01 Syntax](./04.01-syntax.md): a pointer to [06 Syntax](../06-syntax/index.md), and the rule for globals.

## §05 Type system

- [§05.01 Core properties](./05.01-core-properties.md): static, strong, inferred where unambiguous, explicit at public boundaries.
- [§05.02 Type features](./05.02-type-features.md): the type system's features, `never`, and closure types.
- [§05.03 Algebraic data types](./05.03-algebraic-data-types.md): records, unions, the five variant forms, finite size, numeric codes and exhaustive matching.
- [§05.04 Traits and dispatch](./05.04-traits-and-dispatch/index.md): traits and impls, operators, coherence and the orphan rule, static dispatch, `dyn`.
- [§05.05 Generic type identity](./05.05-generic-type-identity.md): when two generic types are equal, and how type parameters are identified.
- [§05.06 Type substitution](./05.06-type-substitution/index.md): instantiation, generic bodies, bounds, projection types and local inference.
- [§05.07 Nominal types](./05.07-nominal-types.md): a type with its base type's representation and its own identity, `From` conversions and a read-only view of the base.
- [§05.08 Type aliases](./05.08-type-aliases.md): `type X = T;`, a second name for a type, generic aliases, cycles and impls.
- [§05.09 Type descriptors](./05.09-type-descriptors.md): `TypeInfo.of::<T>()`, a type's name, size, fields and variants as static data, and its shape.
- [§05.10 Field loops](./05.10-field-loops.md): `for field (name in T)`, a body unrolled once per field of a record, and the bound `fields(T): Trait`.
