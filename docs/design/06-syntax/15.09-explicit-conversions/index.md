# §15.09 Explicit conversions

[06 Syntax](../index.md) · [Design documents](../../00-intro.md)

A value never changes type implicitly: every conversion is a call, and a literal takes its type from where it is written.

1. [Conversion functions](./15.09.01-conversion-functions.md): `from`, `fromLossy` and `tryFrom`, and the literals they take.
2. [Float to integer](./15.09.02-float-to-integer.md): `floor`, `ceil`, `round` and `trunc`, and their `try` forms.
3. [Number types and literals](./15.09.03-number-types-and-literals.md): the number types and the type a literal takes.
4. [Arithmetic and overflow](./15.09.04-arithmetic-and-overflow.md): overflow, wrapping, saturating and checked operations, and floating point.
5. [Strings](./15.09.05-strings.md): `String`, `str`, `char`, and string literals with parts.
6. [Half floats](./15.09.06-half-floats.md): `f16`, a float for storage, and its two conversions.
