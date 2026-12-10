# Editor support plan

Editor tooling for Struck. It lives in this repo so grammar changes can ship in the same commit as lexer and parser changes. One folder per editor (`editors/vscode/`, later others); language intelligence lives in the compiler crate, not in any editor folder.

**Depends on:** the `struck --stdio` SAI server (exists). Step 1b stays in this plan. The language server is done (`struck --lsp`: diagnostics, hover, definition, references, rename, completion, formatting); the editor work still to do is the Editor table of the [roadmap](../docs/plan/roadmap.md#editor). Steps run in the order listed; each step's **Implement after** names the one step it waits for.

## Publish to VS Code Marketplace and Open VSX

**Implement after:** Step 1. Needs no compiler work, so it can run now.

**Done**

- `.github/workflows/publish-vscode-ext.yml`: a push to `main` that changes `editors/vscode/` packages `struck.vsix` once and publishes that file to both stores. Each store accepts a version once, so publishing uses `--skip-duplicate`: a change without a `version` bump in `package.json` packages but publishes nothing. Running the workflow by hand from the Actions tab only packages it and uploads `struck-vsix` as an artifact.
- `package.json` has `repository`, `homepage` and `bugs`; `vsce` needs `repository` to rewrite the README's relative links.

**To do (owner, about 30–45 minutes)**

1. **License.** ✅ MIT: `LICENSE` at the repo root and in `editors/vscode/`, `license` set in `package.json` and `Cargo.toml`.
2. **VS Code Marketplace**
   1. Sign in at <https://dev.azure.com> and create an organization (any name).
   2. User settings → Personal access tokens → New token: **Organization: All accessible organizations**, **Scopes: Custom defined → Marketplace → Manage**. Copy the token.
   3. At <https://marketplace.visualstudio.com/manage>, create a publisher with ID **`struck-lang`**. It must equal `publisher` in `package.json`; if the ID is taken, change both.
   4. If Azure DevOps refuses an all-organizations token, switch the workflow to Microsoft Entra sign-in (`vsce publish --azure-credential` with `azure/login`).
3. **Open VSX**
   1. Create an Eclipse account at <https://accounts.eclipse.org> and put your GitHub username in its profile.
   2. Log in to <https://open-vsx.org> with GitHub, link the Eclipse account, and sign the Publisher Agreement in your profile settings.
   3. Settings → Access Tokens → generate a token. Copy it.
   4. Claim the namespace once: `npx --yes ovsx create-namespace struck-lang -p <token>`.
4. **GitHub**
   1. Repo Settings → Environments → New environment **`vscode-marketplace`**.
   2. Add environment secrets **`VSCE_PAT`** (Marketplace token) and **`OVSX_PAT`** (Open VSX token).
   3. Optional: add yourself as a required reviewer so each release waits for approval.
5. **Optional polish before the first release:** a 128×128 PNG `icon` in `package.json`; pin `ovsx` to a version in the workflow, as `@vscode/vsce@3` is.
6. **Release**
   1. Commit and push everything to `main`.
   2. Run the workflow by hand; check that it uploads `struck-vsix`.
   3. The push to `main` that adds `editors/vscode/` publishes version `0.0.1`.
   4. For later releases, bump `version` in `package.json` in the same push as the change.

**Acceptance**

- A manual workflow run uploads `struck.vsix` as an artifact.
- After the first push to `main`, searching "Struck" in the VS Code Extensions view and on open-vsx.org finds the extension, and installing it highlights `stl/types/core/core.srd`.
