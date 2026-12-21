# ui

The shared layer of a Struck program with an interface: its element tree, layout and events, written once for every backend. The package names no terminal, window or browser: its manifest loads only the `alloc` and `collections` layers and has no dependency, so a name from any of them doesn't resolve here.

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
| `.key`, `.width`, `.height`, `.minWidth`, `.maxWidth`, `.minHeight`, `.maxHeight`, `.padding`, `.paddingEdges`, `.gap`, `.align` | The key and the layout |
| `.onClick(message)`, `.onDoubleClick(message)` | The message of a click, a primary press and release on the element, and of a second click within 500 ms and a unit |
| `.onText(call)`, `.onKey(call)`, `.onPaste(call)`, `.onPointer(call)`, `.onDrag(call)` | The functions that give a message for typed text, a key, a paste, the pointer coming over, leaving or moving over the element, and each phase of a drag that started on it; one that returns `None` passes the event on to the parent |
| `Length.fixed`, `percent`, `fill`, `content` | How long an element is along one axis |
| `Program.of(update, view)` | A program's two functions, each boxed: one with an effect other than `alloc` is O0017 |
| `Action<Msg>` | The work `update` asks for; `Action.none()` and `Action.batch(…)` |
| `Driver.new(model, program, size)` | A backend with no screen, for tests: `send`, `event`, `press`, `typeText`, `paste`, `resize`, `advance`, `pointerMove`, `pointerPress`, `pointerRelease`, `click`, `wheel`, `focusKey`, `clickKey`, `typeInto`, then `focusedKey()`, `hoveredKey()`, `scrollOffset(key)`, `model()`, `tree()`, `laid()`, `patches()`, `actions()` and `screen()` |
| `Laid.of(element, area, measure)` | The tree laid out: a rectangle for each element. Fixed and percent lengths first, then content, then the fills share the rest by weight within their bounds; a row or column that overflows shrinks its fixed and percent children down to their minimums, and a content length never below its content |
| `laid.snapped()` | Every edge rounded to a whole unit, so elements that meet still meet |
| `Measure` | The trait a backend gives the layout to measure text; `CellMeasure` measures one cell a `char`, as a terminal does, and `wrap` gives its lines |
| `Patch.between(old, new)` | The patches from one tree to the next, by path: `Replace`, `SetText`, `SetLayout`, `Insert`, `Remove` and `Move`. Children with keys are matched by key and moved, others by position; handlers are never compared |
| `Event`, `Key`, `KeyPress`, `Modifiers`, `PointerInput` | What a backend tells the program: a key, text, a paste, the pointer, the window's focus, a resize, each with the time since the program started. The pointer reaches the topmost element under it; a press focuses the deepest element under it that takes keys or text; the wheel scrolls the deepest scroll under it |
| `Size`, `Point`, `Rect` | Sizes and places in a backend's units: cells on a terminal, logical pixels elsewhere |
| `rect.contains(point)` | Whether the point is inside; the top and left edges count, the bottom and right don't |

`snapshots/` is a test project beside the package: the texts it pins are what every backend is checked against.

Releases are tagged `ui-v<version>`. Before 1.0, a new minor version may break a project that uses this package.
