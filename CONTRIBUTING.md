# Contributing to Struck

Thanks for wanting to help. This page says how to set up, what a change must include, and how to send it. Everyone who takes part follows the [Code of Conduct](./CODE_OF_CONDUCT.md).

## Before you start

- **Small fix** (a bug, a typo, a wrong diagnostic message): send a pull request.
- **Anything larger** (new syntax, a new rule, a new library abstraction): open an issue first. Struck is opinionated, and a change to the language is decided in the design documents before it is coded.
- **A bug report** is a contribution too. Include the source that shows it, the command you ran, and the output of `struck --version`.
- **A security problem** is reported in private. [SECURITY.md](./SECURITY.md) says what counts and how.

## Set up

You need:

- A `struck` to build the compiler with: the release that `scripts/bootstrap.json` pins is downloaded for you, or set `STRUCK` to one you have.
- `clang`. CI uses clang 23, and the vectorizer tests pin what that version vectorizes. Without `clang`, the native tests are skipped.
- Node.js, only if you change the VS Code extension in [`editors/vscode/`](./editors/vscode/).

```sh
scripts/fixed-point.sh                 # builds stages 1–3 of compiler/ into target/fixed/
target/fixed/stage2 --help             # the commands, from source
```

Turn on the pre-commit hook once per clone. It runs CI's checks on the staged files: `struck fmt --check` when the commit stages Struck files, and JSON and the type check when it stages files of the VS Code extension:

```sh
git config core.hooksPath .githooks
```

## Make the change

[AGENTS.md](./AGENTS.md) holds the layout of the repository, the rules and the code style. It is written for people and for coding agents. The rules that matter most:

1. **The design documents are the source of truth.** [`docs/design/`](./docs/design/00-intro.md) is the language reference, and the code follows it. A change to a rule changes its page in the same pull request. The table "Docs to update with code" in AGENTS.md says which folder.
2. **Tests come first.** Every new rule starts as a failing test. Language rules are pinned as conformance fixtures in `tests/fixtures/conformance/<concern>/{valid,invalid}/`.
3. **Every diagnostic has a code.** Register a new code in `compiler/src/diagnostic/catalog.sr`. A code has one rule.
4. **No golden may break by accident.** If your change is meant to move a pinned output, re-pin it with `scripts/bless.sh` (`scripts/bless.sh all` for the conformance pins too) and review every file that changed.
5. **Never bump a version or edit a `CHANGELOG.md`.** The release tooling writes both from the commit messages.

## Check it

CI runs these, and a pull request must pass all of them:

```sh
target/fixed/stage2 fmt --check --root compiler
target/fixed/stage2 test --native --root compiler
```

CI splits the tests over seven jobs with `scripts/ci-tests.sh`. To run one job's part here, take its number from the job's name: `Test compiler/ (2)` is `scripts/ci-tests.sh 2/7`.

For the VS Code extension, run `npm run typecheck` and `npm run build` in `editors/vscode/`.

A change to markdown alone needs no test run, except the design pages and the site's table of contents (`docs/design/`, `docs/learn/`, `docs/SUMMARY.md`), which `struck test --native --root compiler tests/docs.tests.sr` checks.

## Commit messages

Commits follow [Conventional Commits](https://www.conventionalcommits.org/). The type decides the next version, so pick it with care:

| Type | Use it for | Release |
| --- | --- | --- |
| `fix:` | A bug fix | Patch |
| `feat:` | A new feature | Minor |
| `feat!:` or a `BREAKING CHANGE:` footer | A change that breaks existing programs | Major (minor while below 1.0) |
| `perf:`, `revert:` | A speed-up, a revert | Listed in the notes |
| `docs:`, `refactor:`, `test:`, `ci:`, `chore:` | Everything else | None |

A commit counts for the component whose folder it changes: the compiler (the crate at the root) or the VS Code extension (`editors/vscode/`).

## Send the pull request

1. Fork the repository and branch from `dev`.
2. Open the pull request against **`dev`**. Only the maintainer merges into `main`.
3. Say what the change does and why. Link the issue if there is one.
4. Keep one concern per pull request. A fix and an unrelated cleanup are two pull requests.

CI runs on every push to an open pull request, and the pull request must pass it and have the maintainer's review before it merges.

## Branches and releases

`dev` holds the work, `main` holds what is ready, and releases are made from `main`:

1. **Work lands on `dev`**, through pull requests like yours.
2. **`dev` goes to `main`** through a pull request from `dev`, once its CI passes.
3. **A release is made from `main`.** release-please keeps a release pull request open on `main`, with the next versions and the changelogs drawn from the commit messages. Merging it tags each changed component, publishes the release, and merges `main` back into `dev`.

## License

Struck is under the [MIT license](./LICENSE). By contributing, you agree that your contribution is under the same license.
