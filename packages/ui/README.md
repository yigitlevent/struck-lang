# ui

The shared layer of a Struck program with an interface: its element tree, layout and events, written once for every backend. The package names no terminal, window or browser: its manifest loads only the `alloc` and `collections` layers and has no dependency, so a name from any of them doesn't resolve here.

```sh
struck package add https://github.com/yigitlevent/struck-lang/tree/main/packages/ui
```

| Item | What it does |
| --- | --- |
| `Size`, `Point`, `Rect` | Sizes and places in a backend's units: cells on a terminal, logical pixels elsewhere |
| `rect.contains(point)` | Whether the point is inside; the top and left edges count, the bottom and right don't |

`snapshots/` is a test project beside the package: the texts it pins are what every backend is checked against.

Releases are tagged `ui-v<version>`. Before 1.0, a new minor version may break a project that uses this package.
