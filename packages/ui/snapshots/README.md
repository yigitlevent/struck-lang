# ui snapshots

Tests of [`ui`](../README.md) that read and write files, which the package itself can't: it loads no `io` layer. This project is not published; it names `ui` by its path.

A test compares a driver's `screen()` with a pinned file: `matchesPin(app.screen(), "counter-two-adds")` reads `pins/counter-two-adds.txt`, and on a difference prints the first line that differs and fails. The tests run natively, `struck test --native`: an interpreted test runs on scripted inputs and reads no file. With `UI_BLESS=1` set, each pin is written with the text the test got instead; review the change before it is committed.

A pin is the screen as text:

```text
size 40x10

column
  text "count 2" key=count
  row gap=1
    text "add" key=add on-click
```

The first line is the size, then an empty line, then the tree, one element a line: its kind, the text of a text element, its key, each layout attribute that isn't the default, and its handlers. A child is indented two spaces below its parent.
