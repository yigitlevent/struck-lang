# color

Colors for Struck programs: `Rgb`, three 8-bit sRGB channels, with its hex text and terminal coloring.

```sh
struck package add https://github.com/yigitlevent/struck-lang/tree/main/packages/color
```

```struck-sketch
import color(Rgb);

let main() {
  let orange = Rgb.new(255, 128, 0);
  let shown = orange.paint(orange.hex());
  print("{shown}");
}
```

| Item | What it does |
| --- | --- |
| `Rgb { r; g; b }` | A color; its fields are `pub`, so a project reads and builds them |
| `Rgb.new(r, g, b)` | The color of those channels |
| `color.hex()` | `#rrggbb`, in lowercase |
| `color.paint(text)` | `text` colored for a terminal that shows 24-bit color |
| `==` | `Rgb` is `Eq` and `Copy` |

Releases are tagged `color-v<version>`. Before 1.0, a new minor version may break a project that uses this package.
