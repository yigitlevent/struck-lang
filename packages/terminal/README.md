# terminal

The terminal a Struck program runs in: styled text in as much color as it shows, the sequences that move the cursor and clear the screen, and the keys, mouse, pastes and focus changes it sends. Linux.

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
| `Session.open(options)`, `Session.openAt(path, options)` | The terminal in raw mode, at `/dev/tty` or another device, so it works while input or output is a pipe. One is open at a time (`AlreadyExists`); `NotFound` when there is no terminal |
| `Options.fullScreen()`, `Options.inline()`, `MouseMode` | What a session turns on: a screen of its own, a hidden cursor, pastes, focus changes, and the mouse `Off`, `Buttons`, `Drag` or `Motion` |
| `session.read(limit)` | Every `Input` that has come, waiting up to `limit` for the first; none when the time runs out |
| `session.write(text)`, `session.size()` | Sends `text` as it is; the size in cells, 80 by 24 when the terminal doesn't say |
| `session.suspend()` | Stops the program as Ctrl+Z does outside a session. When it continues, everything is on again and the next read gives a `Resize` |
| `session.close()` | Gives the terminal back, as dropping the session does |
| `terminal:progress` `progressLine(fraction, width)`, `spinner(step)`, `redrawn(line)` | A bar with its percentage, a spinner's shape at a step, and a line put over the last one. The program writes them to `Console.output()` with no newline, and flushes |
| `Decoder.new()`, `decoder.feed(bytes)` | The bytes a terminal sends as `Input`s. How the bytes are cut between reads never changes the inputs, and a sequence it doesn't know is dropped whole |
| `decoder.isWaiting()`, `decoder.settle()` | Whether something unfinished waits, and what it is when nothing follows: a lone Escape byte is the Escape key only then |
| `Input` | `Press { press }`, `Mouse { mouse }`, `Paste { text }`, `Focus { gained }` or `Resize { size }`; `input.text()` writes it on one line (`ctrl+c`, `press primary 3,4`) |
| `KeyPress`, `Key`, `Modifiers` | A key and the modifiers held. With a key that types something, a terminal tells Control and Alt but not Shift, and sends the same bytes for Ctrl+I and Tab, and for Ctrl+M and Enter |

[`examples/keys`](../../examples/keys/README.md) prints each input as it comes.

In raw mode the terminal passes Ctrl+C and Ctrl+Z on as keys: the program ends or calls `suspend` itself.

The terminal is given back when the session is dropped or closed, and when SIGTERM, SIGHUP, SIGINT or SIGABRT ends the program. After a panic, `Process.exit` or SIGKILL it isn't, and the shell is left in raw mode: run `reset`.

Releases are tagged `terminal-v<version>`. Before 1.0, a new minor version may break a project that uses this package.
