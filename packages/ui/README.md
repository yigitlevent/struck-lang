# ui

The shared layer of a Struck program with an interface: its element tree, layout and events, written once for every backend. The package names no terminal, window or browser: its manifest loads only the `alloc` and `collections` layers and depends only on `color`, which loads no more, so a name from any of them doesn't resolve here.

```sh
struck package add https://github.com/yigitlevent/struck-lang/tree/main/packages/ui
```

```struck-sketch
import ui(Action, Element, Length, Program);

type Counter = { count: i32; }
type Step = | Add | Reset;

let update(mut model: Counter, step: Step): Action<Step> {
  match (step) {
    | Add => { model.count = model.count + 1; }
    | Reset => { model.count = 0; }
  };
  return Action.none();
}

let view(model: Counter): Element<Step> {
  let add: Step = Step.Add;
  let reset: Step = Step.Reset;
  return Element.column(Vec.from([
    Element.text("{model.count}"),
    Element.row(Vec.from([Element.text("add").onClick(add), Element.text("reset").onClick(reset)])).gap(1.0),
  ])).width(Length.fill(1.0));
}

let program(): Program<Counter, Step> { return Program.of(Box.new(update), Box.new(view)); }
```

A message given to `onClick` is bound to a typed local first: a variant value types as its own variant.

| Item | What it does |
| --- | --- |
| `Element<Msg>` | A node of the tree `view` builds: its kind, an optional key, its layout and its handlers |
| `Element.text`, `row`, `column`, `layers`, `scroll`, `spacer` | The kinds of element; children are a `Vec`, written `Vec.from([…])` |
| `Element.canvas(width, height, figures)` | `Figure`s, a `Dot`, a `Segment` or a `Block` filled or outlined, each with a paint, in canvas units: a unit wide and half a cell high on a terminal, drawn with `▀`, `▄` and `█`. A figure past the canvas is cut at its edge |
| `.key`, `.width`, `.height`, `.minWidth`, `.maxWidth`, `.minHeight`, `.maxHeight`, `.padding`, `.paddingEdges`, `.gap`, `.align` | The key and the layout |
| `.onClick(message)`, `.onDoubleClick(message)` | The message of a click, a primary press and release on the element, and of a second click within 500 ms and a unit |
| `.onText(call)`, `.onKey(call)`, `.onPaste(call)`, `.onPointer(call)`, `.onDrag(call)` | The functions that give a message for typed text, a key, a paste, the pointer coming over, leaving or moving over the element, and each phase of a drag that started on it; one that returns `None` passes the event on to the parent |
| `Length.fixed`, `percent`, `fill`, `content` | How long an element is along one axis |
| `.style(style)`, `.foreground(paint)`, `.background(paint)`, `.bold()`, `.italic()`, `.underline()`, `.dim()` | How the element is drawn. An element with a background covers what is under it. A `Paint` is the backend's `Default`, a `Tone` (`Text`, `Muted`, `Accent`, `Danger`, `Focus`, `Surface`, `Outline`) or a `Color` of `color`'s `Rgb`; a backend drops what it can't show |
| `Theme.light()`, `Theme.dark()`, `theme.resolve(paint)` | The color of each tone, held by the backend: a theme recolors the widgets without a new tree |
| `.border(border)`, `.title(text)`, `.titleAt(side, align, text)` | A border, `Border.plain()`, `rounded()`, `double()`, `thick()` or `Border.sides(top, right, bottom, left)` of `Line`s: each drawn side takes one unit inside the element, outside its padding. A title sits in the top or bottom border at the start, center or end, cut to fit, and shows only on a drawn side |
| `button(key, label, message)`, `checkbox(key, label, checked, toggled)`, `radio(key, label, selected, chosen)` | In `ui:widgets`: `[ label ]`, `[x] label`, `(•) label`. Each takes the focus and gives its message for a click, Enter or Space |
| `tabs(key, labels, selected, picked)`, `list(key, items, selected, picked)` | A row of tabs, the selected one in brackets, and a column of items, the selected one marked `> `. A click, or the arrows, Home and End while it has the focus, give what `picked` returns for an index; tab or item `i` is keyed `key.i` |
| `progress(fraction, cells)`, `dataTable(key, headers, rows)` | A bar of `cells` cells and a percentage; columns as wide as their longest cell under a ruled header (`table` is a keyword) |
| `textInput(key, field, edited)`, `textArea(key, field, edited)`, `TextField` | A field's text and cursor (a count of `char`s) live in the model as a `TextField`; typing, a paste, Backspace, Delete, Left, Right, Home and End give what `edited` returns for the field after the edit. An area also takes Enter as a new line, keeps a paste's lines, and moves between lines with Up and Down. The element's `caret` is where a backend shows the cursor |
| `select(key, choice, changed)`, `Choice` | The chosen option and `▾`; open, the options under it, Up and Down moving a mark, Enter, Space or a click choosing, Escape closing unchanged |
| `dialog(key, title, body, closed)` | `body` in a titled rounded frame on the surface tone; Escape anywhere inside gives `closed` |
| `.role(role, name)`, `.semantics(semantics)`, `accessibility(tree, focus)`, `accessText(nodes)` | What an element is to a screen reader: a `Role`, a name and an `AccessState` (checked, selected, expanded, a value). The widgets set their own. The tree has a node for each element with semantics, a `label` for a text with none; any other element gives its nodes to its parent, and `Role.Hidden` hides an element and what is below it |
| `screenOf(tree, size)` | The screen a tree alone shows, in the format of `Driver.screen` |
| `Program.of(update, view)` | A program's two functions, each boxed: one with an effect other than `alloc` is O0017 |
| `.subscribe(subscriptions)` | A third function: what the program listens to for a model, read again after each `update` |
| `Subscription.none()`, `batch`, `every(id, interval, tick)`, `resizes(resized)` | A tick each interval, with the time in a `Tick`, and the screen's size each time it changes, in a `Resized`. An interval whose id and length stay the same keeps its times; a changed one starts again; one no longer given stops |
| `Action<Msg>` | The work `update` asks for, which the backend does: `Action.none()`, `batch`, `after(delay, message)`, `readFile`, `writeFile`, `request`, `copyText`, `readClipboard`, `store`, `load` and `quit`. A result comes back through a function that gives a message; a failure is the error's text |
| `HttpRequest.get(url)`, `post(url, body)`, `.header(name, value)`, `HttpResponse` | An HTTP request and what came back, bodies as text |
| `Driver.new(model, program, size)` | A backend with no screen, for tests. It fires timers and intervals as `advance` moves the time, keeps a clipboard and a store, and holds file and HTTP actions until a test replies: `send`, `event`, `press`, `typeText`, `paste`, `resize`, `advance`, `pointerMove`, `pointerPress`, `pointerRelease`, `click`, `wheel`, `focusKey`, `clickKey`, `typeInto`, `replyText`, `replyDone`, `replyResponse`, `replyFailure`, then `focusedKey()`, `accessible()`, `pending()`, `clipboard()`, `stored(key)`, `quitted()`, `hoveredKey()`, `scrollOffset(key)`, `model()`, `tree()`, `laid()`, `patches()`, `actions()` and `screen()` |
| `Laid.of(element, area, measure)` | The tree laid out: a rectangle for each element. Fixed and percent lengths first, then content, then the fills share the rest by weight within their bounds; a row or column that overflows shrinks its fixed and percent children down to their minimums, and a content length never below its content |
| `laid.snapped()` | Every edge rounded to a whole unit, so elements that meet still meet |
| `Measure` | The trait a backend gives the layout to measure text; `CellMeasure` measures one cell a `char`, as a terminal does, and `wrap` gives its lines, keeping the spaces before a paragraph's first word |
| `Patch.between(old, new)` | The patches from one tree to the next, by path: `Replace`, `SetText`, `SetLayout`, `SetLook`, `Insert`, `Remove` and `Move`. Children with keys are matched by key and moved, others by position; handlers are never compared |
| `Event`, `Key`, `KeyPress`, `Modifiers`, `PointerInput` | What a backend tells the program: a key, text, a paste, the pointer, the window's focus, a resize, each with the time since the program started. The pointer reaches the topmost element under it; a press focuses the deepest element under it that takes the focus; the wheel scrolls the deepest scroll under it |
| `Size`, `Point`, `Rect` | Sizes and places in a backend's units: cells on a terminal, logical pixels elsewhere |
| `rect.contains(point)` | Whether the point is inside; the top and left edges count, the bottom and right don't |

## Who gets an event

- **Keys, text and pastes** go to the focused element, then to each parent up to the root until a handler gives a message. At each element a paste takes its `onPaste`, else its `onText`. A key with no element focused goes to the root; text and a paste go to none.
- **The focus** goes to an element with a key, text or paste handler, or `.focusable()`. A key no handler gives a message for has a default: Tab moves the focus to the next such element in tree order, depth first, and Shift+Tab to the one before, both wrapping; Enter and Space click the focused element.
- **The focus** is a path that follows its element through the patches, so a keyed element keeps it when its list is reordered. It is dropped when the element or a parent of it is removed or replaced. The window's focus (`Event.Focus`) leaves the element's unchanged.
- **The pointer** reaches the topmost element under it: the last of `layers`, then the deepest. Hover gives `onPointer` `Enter` and `Leave`, the outer element first in and last out, and `Moved` at a place from the element's top left corner, to the nearest element with a pointer handler.
- **A click** is a primary press and release on the same element with `onClick`. A second click there within 500 ms and a unit is also a double click. A press focuses the deepest element under it that takes the focus, or none.
- **A drag** is a press that moves more than a unit before its release: it goes to the nearest element of the press with `onDrag` as one `Start`, its `Move`s and one `End`, and is no click.
- **A scrollbar** is drawn in a scroll's last column when its content is longer than it, the content laid out in the rest: a track (`░`) and a thumb (`█`) as long as the part shown is of the content, at least a unit. A press on the track scrolls a page toward it; a drag of the thumb scrolls in proportion, and is no click.
- **The wheel** scrolls the deepest scroll under the pointer, from 0 to as far as its content is longer than it. The offset is kept by the scroll's key, or by its path when it has none. Only the vertical wheel scrolls.
- **A resize** lays the tree out again at the new size; the root fills the screen.

`KeyPress` is not `Copy`, and a tick and a resize reach their handler in `Tick` and `Resized` rather than as a `Duration` and a `Size`: a `Copy` type as a handler's parameter doesn't match ([#116](https://github.com/yigitlevent/struck-lang/issues/116)).

`snapshots/` is a test project beside the package: the texts it pins are what every backend is checked against.

Releases are tagged `ui-v<version>`. Before 1.0, a new minor version may break a project that uses this package.
