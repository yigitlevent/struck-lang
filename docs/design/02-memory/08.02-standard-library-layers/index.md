# §08.02 Standard library layers

[02 Memory](../index.md) · [Design documents](../../00-intro.md)

This section gives the layers of the standard library and the prelude that declares its names.

1. [Layers](./08.02.01-layers.md): `core`, `alloc`, `collections`, `io`, `platform`, `wasm`, `concurrent`, `net` and `json`, the layer of each prelude name, layer needs, and one toolchain install.
2. [The prelude](./08.02.02-the-prelude.md): the module `core`, reserved names, its declarations, `Option` and `Result`, `panic` and `print`.
3. [Assets](./08.02.03-assets.md): `Asset.bytes`, the files the manifest lists, carried inside the program.
