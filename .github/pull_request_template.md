## What and why

<!-- What the change does and why. Link the issue: "Fixes #123". -->

## Checklist

- [ ] The pull request targets `dev`.
- [ ] The title is a Conventional Commit (`fix: …`, `feat: …`, `docs: …`).
- [ ] A new rule has a test that failed before the change.
- [ ] The design page of a changed rule is updated in this pull request.
- [ ] Every re-pinned golden was reviewed, and each one is meant to change.
- [ ] `struck fmt --check --root compiler` and `struck test --native --root compiler` pass.
- [ ] No version and no `CHANGELOG.md` is edited by hand.
