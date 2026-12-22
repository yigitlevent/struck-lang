# ui snapshots

Tests of [`ui`](../README.md) that read and write files, which the package itself can't: it loads no `io` layer. This project is not published; it names `ui` by its path.

A test compares a driver's `screen()` with a pinned file: `matchesPin(app.screen(), "counter-two-adds")` reads `pins/counter-two-adds.txt`, and on a difference prints the first line that differs and fails. The tests run natively, `struck test --native`: an interpreted test runs on scripted inputs and reads no file. With `UI_BLESS=1` set, each pin is written with the text the test got instead; review the change before it is committed.

A pin is the screen as text:

```text
size 20x3

+--------------------+
|count 2             |
|add reset           |
|                    |
+--------------------+

column @0,0 20x3
  text "count 2" key=count @0,0 20x1
  row gap=1 @0,1 20x1
    text "add" key=add on-click @0,1 3x1
    text "reset" key=reset on-click @4,1 5x1
```

The first line is the size. Then come the screen's cells in a frame, each element's text drawn inside its rectangle and its parents'. Last is the tree, one element a line: its kind, the text of a text element, its key, each layout attribute that isn't the default, its handlers, its rectangle as `@x,y widthxheight`, a scroll's `extent` when its content is longer, and its style as written: `fg=` and `bg=` with a tone or `#rrggbb`, then `bold`, `italic`, `underline` and `dim`; its `border=` (one line, or four from the top clockwise) each `title=side-align:"text"`, and a text field's `caret=`. A border is drawn with box characters, its titles in it. A child is indented two spaces below its parent.
