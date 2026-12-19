# Struck for VS Code

Highlighting for Struck `.sr` and `.srd` files, and compiler features through the Struck language server (`struck --lsp`).

## The language server

The extension starts `struck --lsp` for each window. Install `struck` with `scripts/install.sh` from the repository root. The extension looks for it on `PATH`, then in `~/.local/bin`, then in `~/.cargo/bin` (`$CARGO_HOME/bin`), since an editor started from a desktop menu often has a `PATH` without it; or set `struck.serverPath` to the binary's path. Without it, highlighting still works and the extension shows one warning. The server's log is in the "Struck" output channel.

After installing a new `struck`, run **Struck: Restart Language Server** from the Command Palette (Ctrl+Shift+P): it stops the running server and starts the installed one, with no window reload. Changing `struck.serverPath` restarts the server too.

## Semantic highlighting

The server colors each name by what the compiler resolved it to: a type, a trait, a type parameter, a variant, a function, a method, a parameter, a local, a field or a module. A declaration, a read-only local or parameter (no `mut`), and a name from the standard library each get a modifier, which a theme can style. Keywords, literals, operators and comments keep the grammar's colors, and so does a name that resolves to nothing. While a file has a syntax error, the grammar colors it whole. It is on for Struck files (`editor.semanticHighlighting.enabled`); turn it off in the settings.

## Inlay hints

After each `let`, `for` binding and lambda parameter with no written type, the editor shows the type the compiler inferred (`: i64`, `: View<String>`); a type longer than 40 characters is cut, and hovering the hint shows it whole. No hint shows where the value states the type: a record or variant, written type arguments, or a number with a suffix. With `struck.inlayHints.chains` on, each pipeline ends in `fused` when it runs as one pass, or `allocates` when it builds a collection, with why in the tooltip. Turn the types off with `struck.inlayHints.types`; either change applies without a restart.

## A diagnostic's explanation

A diagnostic's code (`T0002`) is a link, in the Problems view and in the hover. It opens a read-only document with the code's summary, rule, cause and repairs, from `struck explain <code> --json`.

## Tests

The Testing view lists each `test "…"` in the project's `tests/**/*.tests.sr` files. Running a test, a file or all of them runs `struck test --json <file>` for each file. A failed `assert` shows its report, a diff of `right` (expected) against `left` (actual), and what the test printed, at the `assert`. A test with the `unsafe` effect is shown as skipped: the interpreter can't call C.

## The manifest

`schemas/struck.schema.json` describes `struck.json`: its fields complete, and an unknown field or a wrong value (a `kind`, a `target`, an `stl` layer, a version that isn't semantic) is marked while you type. A test in the compiler keeps the schema's fields equal to the manifest parser's.

## Check, build and run

Each folder with a `struck.json` gets tasks of type `struck` (**Tasks: Run Task**): `struck check`, `struck build` (the build task), and `struck run <script>` for each script in `scripts`. They run in the project's folder. The `$struck` problem matcher puts each `path:line:column: error[CODE]: message` line, and each `warning`, in the Problems view. **Struck: Check Project**, **Struck: Build Project** and **Struck: Run Script** run the task of the project the open file is in, or ask which one.

## Snippets and the mirrored file

Snippets: `match`, `test`, `impl` (signatures for `types/`, or bodies for `src/`), `type` (a record or a union) and `trait`. Each expands to code `struck check` accepts once its holes are filled.

**Struck: Open Mirrored File** (<kbd>Alt</kbd>+<kbd>O</kbd>) opens a module's other file: `src/foo/bar.sr` ↔ `types/foo/bar.srd`, and from `tests/foo/bar.tests.sr` its `src/foo/bar.sr`. When that file doesn't exist, it offers to create it.

## Markdown and format on save

In Markdown, a fenced block tagged `struck`, `struck-types` or `struck-tests` is highlighted as Struck, as in the `AGENTS.md` that `struck init` writes and the design pages. The editor uses the TextMate grammar. The preview uses a markdown-it plugin (`src/markdown.ts`) that takes its keywords, literals, primitive types and numbers from that grammar, with highlight.js's classes, so the preview's theme colours them. A Struck file is formatted when saved (`editor.formatOnSave`, on by default for `[struck]`; turn it off in the settings).

## Install locally

Run `scripts/install-vscode-ext.sh` from the repository root (needs Node.js). It does the same as these steps, run from this folder:

```sh
npm install
npx --yes @vscode/vsce@3 package --out struck.vsix
code --install-extension struck.vsix --force
```

## Keep it in sync

- **Keywords:** the `keywords` patterns in `syntaxes/struck.tmLanguage.json` must list every keyword in `src/lexer/helpers.rs`. The test `lexer::tests::accepts_every_keyword_in_vscode_grammar` fails if they drift.
- **Other syntax** (operators, literals, comments): update the grammar in the same commit as the lexer or parser change.

The client is `src/extension.ts`, bundled into `out/extension.js` by `npm run build` (`npm run watch` while developing). The server gives diagnostics, quick fixes, hover, go to definition and implementation, find references, rename, completion, document and workspace symbols, semantic highlighting, inlay hints, and Format Document; [05 §14.01](../../docs/design/05-tooling/14.01-command-line-interface/index.md) describes them.
