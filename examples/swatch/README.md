# swatch

A program that depends on two packages, [`cli`](../../packages/cli/README.md) and [`color`](../../packages/color/README.md). It prints each color named on its command line as a swatch of hex text.

```sh
$ struck run start red blue
red #dc322f
blue #268bd2
$ ./.out/x86_64-unknown-linux-gnu/debug/swatch --help
swatch: swatch [--help] COLOR...
```

`cli` depends on `color` too. The build has one `color`, and `swatch` names it in its own `dependencies` because `src/main.sr` imports `Rgb`. Without that entry, `struck check` gives R0002 at the import.

The manifest names both packages by `path`, so the example builds from this repository with no network.
