# 13. Modules and packages

In this chapter you split a program into modules, one for each file, and decide which names each module shows to the others. You read the manifest, `struck.json`, that describes the whole project, and you meet the fields that name its dependencies.

## One module per file

So far the whole program was `src/main.sr` and `types/main.srd`, the module `main` (chapter 1). A bigger program has one module for each topic. A module's name is its path below `src/` without the extension, and its types go in the `.srd` file of the same name:

| File | Holds |
| --- | --- |
| `types/geometry.srd` | The types of module `geometry`. |
| `src/geometry.sr` | The code of module `geometry`. |
| `tests/geometry.tests.sr` | Its tests (chapter 14). |

Here is a project with two modules, `geometry` and `main`. The types of `geometry`:

```struck-types id=rect file=types/geometry.srd
type Rect = {
  pub width: i32;
  pub height: i32;
}
```

Its code. `area` and `perimeter` are `export`ed; `double` is not:

```struck id=geometry file=src/geometry.sr uses=rect
let double(n: i32): i32 {
  return n * 2;
}

export let area(rect: Rect): i32 {
  return rect.width * rect.height;
}

export let perimeter(rect: Rect): i32 {
  return double(rect.width + rect.height);
}
```

And `main`, which imports the two exported functions:

```struck id=main uses=geometry
import geometry(area, perimeter);

let main() {
  let rect = Rect { width: 3; height: 4 };
  let a = area(rect);
  let p = perimeter(rect);
  print("area {a}, perimeter {p}");
}
```

`struck run start` prints `area 12, perimeter 14`.

Three things to see:

1. **`import geometry(area, perimeter);`** names the module, then the names to bring in, in parentheses.
2. **`Rect` needs no import.** Every type of `types/` is visible in every `.sr` file, whichever module declares it. Only functions and values (the `let` declarations) are imported.
3. **A type's name is unique in the whole project.** Two `type Rect` in different `.srd` files are an error, so a name means one type everywhere.

Without the import, the name isn't there:

```struck uses=rect
let main() {
  let rect = Rect { width: 3; height: 4 };
  let a = area(rect); // R0005
}
```

```text
src/main.sr:3:11: error[R0005]: name `area` is not declared
```

### Folders and aliases

A folder is part of the module's path, written with `:` between its parts. A file `src/utils/maths.sr` is the module `utils:maths`:

```struck id=maths file=src/utils/maths.sr
export let square(n: i32): i32 {
  return n * n;
}
```

`as` gives an imported name another name here. It is the only place `as` appears in Struck:

```struck uses=maths
import utils:maths(square as sq);

let main() {
  let nine = sq(3);
  print("{nine}");
}
```

It prints `9`. Use an alias when an imported name would clash with one of your own: importing a name that the module also declares is R0001.

```struck uses=geometry
import geometry(area); // R0001

let area(rect: Rect): i32 {
  return 0;
}
```

```text
src/main.sr:1:17: error[R0001]: duplicate declaration of imported name `area`
```

## Visibility and `import`

A module shows to the others only what it marks `export`. Everything else is private to the module, as `double` is.

```struck uses=geometry
import geometry(double); // R0004
```

```text
src/main.sr:1:17: error[R0004]: `double` is private in module `geometry`
  = src/geometry.sr:1:1: private declaration is here
```

The diagnostic points at both places: the import that asks, and the declaration that refuses. The repair is a decision of yours: export `double`, or call something that is exported.

An import of a module that has no file is R0002:

```struck
import physics(step); // R0002
```

```text
src/main.sr:1:1: error[R0002]: module `physics` does not exist
```

Only `let` functions and `let` values in a `.sr` file may be `export`ed. A type is global without it, so `export` on one is P0007, and its repair deletes the word. `struck fix` applies it (chapter 15):

```struck-types
export type Point = { pub x: i32; pub y: i32; } // P0007
```

### Private fields

A field is private to its module unless it says `pub`. `Rect` above has two `pub` fields, so every module reads and writes them. A type that keeps its fields private is how a module hides how a value is built.

A private field belongs to the module whose name is the `.srd` file's: the methods in `src/square.sr` see the fields of `types/square.srd`. This is the **mirror** rule, and it is why a type with methods needs both files:

```struck-types id=square file=types/square.srd
type Square = {
  side: i32;
}

impl Square = {
  let new(side: i32): Square;
  let area(this): i32;
}
```

```struck id=squarebody file=src/square.sr uses=square
impl Square = {
  let new(side: i32): Square {
    return Square { side: side };
  }

  let area(this): i32 {
    return this.side * this.side;
  }
}
```

The methods read `this.side` freely. Any other module sees the methods only:

```struck uses=squarebody
let main() {
  let square = Square.new(4);
  let area = square.area();
  print("area {area}");
  let side = square.side; // R0024
}
```

```text
src/main.sr:5:14: error[R0024]: non-public field `side` cannot be accessed from module `main`
  = types/square.srd:2:3: private field declared here
```

Without `src/square.sr`, the `.srd` file has signatures and no bodies, and the check says so, at the last signature (R0016):

```struck-types file=types/square.srd alone
type Square = {
  side: i32;
}

impl Square = {
  let new(side: i32): Square;
  let area(this): i32; // R0016
}
```

```text
types/square.srd:7:3: error[R0016]: `types/square.srd` declares method signatures, but `src/square.sr` does not exist; create it to hold their bodies
```

A `.srd` file with no `impl` needs no mirror, as `types/geometry.srd` shows.

## The manifest, `struck.json`

`struck.json` is the one file that makes a folder a project. `struck init` writes it:

```json
{
  "name": "shapes",
  "version": "0.1.0",
  "kind": "binary",
  "struck": "0.5",
  "target": "x86_64-unknown-linux-gnu",
  "stl": "default",
  "assets": {},
  "dependencies": {},
  "dev_dependencies": {},
  "scripts": {
    "check": "struck check",
    "start": "struck build && ./.out/x86_64-unknown-linux-gnu/debug/shapes"
  }
}
```

Only `name` and `version` are required. The rest:

| Field | Meaning |
| --- | --- |
| `kind` | `"binary"` is a program, and needs `let main` in `src/main.sr`. `"library"` is code for others to import, and needs no `main`; `struck init --kind library` writes one. |
| `struck` | The compiler line the project is written for, `0.5` for `struck` 0.5.1. Another line refuses to check it (M0009). |
| `target` | The machine to build for, as a triple. |
| `stl` | Which layers of the standard library the program may use. `"default"` is all of them. |
| `assets` | Files from `assets/` that the program carries inside it. |
| `scripts` | Names mapped to shell commands. `struck run NAME` runs one. |

Scripts are how a project keeps its own commands in one place. Add one that checks and tests:

```json
"scripts": {
  "check": "struck check",
  "verify": "struck check && struck test",
  "start": "struck build && ./.out/x86_64-unknown-linux-gnu/debug/shapes"
}
```

```sh
struck run verify
```

```text
no errors
ran 1 · failed 0 · not run 0
```

The manifest is checked like source. A field the manifest doesn't have, here a misspelt `licence`, is M0002 at the line of the field:

```text
struck.json:5:3: error[M0002]: `licence` isn't a field of the manifest; the fields are `name`, `version`, `struck`, `kind`, `target`, `author`, `git_repo`, `stl`, `assets`, `dependencies`, `dev_dependencies`, `scripts`
```

A `binary` with no `main` is M0006:

```text
struck.json:1:1: error[M0006]: this project is a `binary`, so `src/main.sr` must declare `let main`; add it, or set `"kind": "library"` in `struck.json`
```

A `library` ships as source, so `struck build` checks it and writes nothing; `--emit obj` writes an object file for a C program.

## Dependencies and the lock file

A package is a `library` project that other projects use, read from its source. Two manifest fields name the packages a project needs: `dependencies` for the program, and `dev_dependencies` for its tests. Each maps a package's name to where it comes from: a git repository and a version, or a folder on disk:

```json
"dependencies": {
  "color": { "url": "https://github.com/yigitlevent/struck-lang/tree/main/packages/color", "version": "0.1.0" },
  "units": { "path": "../units" }
}
```

You rarely write these by hand. `struck package add` takes the URL, picks the newest release tag and writes both files:

```sh
struck package add https://github.com/yigitlevent/struck-lang/tree/main/packages/color
```

`struck-lock.json` is the second file of the pair. The manifest says which versions a project accepts, and the lock file says which exact commit each package is at, with a hash of its files, so two machines build the same program. A project with no dependencies has `{}` in it, as `struck init` writes. When the manifest and the lock disagree, `struck check` gives M0016 and `struck package install` writes the lock again.

A dependency's names stay under its name. Its types never join the global names of your `types/`, so a package can't clash with yours. Write a type with the package before a colon, or import it:

```struck-sketch
import color(Rgb);

let accent(): color:Rgb {
  return Rgb.new(255, 128, 0);
}
```

Only the packages your manifest names are in scope. A package that a dependency needs, but you don't name, is R0002 at the `import`, and the message says to add it.

## Exercise

Add a second type module to the `shapes` project:

1. Write `types/circle.srd` with `Circle`, whose `radius` is private, and `impl Circle` with `new(radius: i32)` and `area(this): i32` (use `3 * radius * radius`).
2. Write `src/circle.sr` with the bodies. Run `struck check`.
3. Delete `src/circle.sr`, and read R0016. Put it back.
4. In `main`, read `circle.radius` and read R0024. Then add a method `radius(this): i32` to the `impl`, and use that.
5. Add a script `shapes` to `struck.json` that runs `struck build && ./.out/x86_64-unknown-linux-gnu/debug/shapes`, and run it with `struck run shapes`.

## See also

- [06 §15.12 Modules, visibility and imports](../design/06-syntax/15.12-modules-visibility-and-imports.md): the source trees, mirrors, `export` and `import`.
- [05 §14.01.08 The project manifest](../design/05-tooling/14.01-command-line-interface/14.01.08-the-project-manifest.md): every field and its diagnostics.
- [05 §14.01.01 `struck init`](../design/05-tooling/14.01-command-line-interface/14.01.01-struck-init.md): what a new project holds.
- [05 §14.01.04 `struck explain` and `struck run`](../design/05-tooling/14.01-command-line-interface/14.01.04-struck-explain-and-struck-run.md): scripts.
