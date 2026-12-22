# terminal

The terminal a Struck program runs in: styled text in as much color as it shows, and the sequences that move the cursor and clear the screen. Linux.

```sh
struck package add https://github.com/yigitlevent/struck-lang/tree/main/packages/terminal
```

```struck-sketch
import color(Rgb);
import terminal(Depth, Style);

let main() {
  let mut warning = Style.plain();
  warning.bold = true;
  warning.foreground = Option.Some(Rgb.new(230, 160, 40));
  let shown = warning.paint("careful", Depth.detect());
  print("{shown}");
}
```

| Item | What it does |
| --- | --- |
| `Depth.detect()` | How much color standard output shows: `Full`, `Indexed` (256), `Sixteen` or `None`. `None` when it isn't a terminal, `NO_COLOR` is set, or `TERM` is `dumb` or unset; else what `COLORTERM` and `TERM` say. An interpreted run gives `None` |
| `Depth.of(isTerminal, noColor, colorTerm, term)` | The same answer for given values |
| `Style`, `Style.plain()` | A foreground and a background (`color:Rgb`, or the terminal's own), bold, italic, underline, dim and reverse |
| `style.paint(text, depth)` | `text` in the style and a reset after it; the nearest color the depth has; `text` alone at `Depth.None` |
| `style.codes(depth)` | The sequence that turns the style on and anything else off |
| `terminal:screen` `cursorTo(column, row)`, `clear()`, `clearLine()`, `hideCursor()`, `showCursor()`, `title(text)` | The sequences as text, places from 0, so a frame is built whole and written once |
| `terminal:screen` `printable(text)` | `text` with its control characters but newlines and tabs replaced. Use it on any text that comes from outside (a file, a name, a reply), which could otherwise send the terminal a sequence |

Releases are tagged `terminal-v<version>`. Before 1.0, a new minor version may break a project that uses this package.
