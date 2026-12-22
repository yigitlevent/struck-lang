# §05.06 Type substitution

[01 Design foundation](../index.md) · [Design documents](../../00-intro.md)

When a generic declaration is instantiated, the compiler builds a substitution map from each type parameter to its concrete type argument at the use site, and replaces the parameters with it. A generic body is checked once, against its bounds; each use is checked after substitution.

1. [Instantiation](./05.06.01-instantiation.md): a worked example with its substitution table, the two phases, defaults, and what is instantiated.
2. [Generic bodies](./05.06.02-generic-bodies.md): how a generic body is checked, and what its signature must write.
3. [Bounds](./05.06.03-bounds.md): what a bound may be, `Fn` bounds, `where` predicates, generic methods, and several impls of one generic trait.
4. [Projection types](./05.06.04-projection-types.md): `S.Item`, the associated type of a type parameter.
5. [Local inference](./05.06.05-local-inference.md): how expected types flow, ambiguity, and explicit public signatures.
6. [Constant parameters](./05.06.06-constant-parameters.md): `const N: usize`, a number a declaration is instantiated with.
