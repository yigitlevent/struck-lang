// `Struck: Open Mirrored File`: a module's other file by path (06 §15.12):
// `src/foo/bar.sr` ↔ `types/foo/bar.srd`, and a test file
// `tests/foo/bar.tests.sr` → `src/foo/bar.sr`.
import * as fs from "fs";
import * as path from "path";
import * as vscode from "vscode";

const TREES = ["src", "types", "tests"];

export function registerMirror(context: vscode.ExtensionContext): void {
  context.subscriptions.push(
    vscode.commands.registerCommand("struck.openMirrored", openMirrored),
  );
}

async function openMirrored(): Promise<void> {
  const file = vscode.window.activeTextEditor?.document.uri;
  if (file === undefined || file.scheme !== "file") {
    return;
  }
  const mirror = mirrorOf(file.fsPath);
  if (mirror === undefined) {
    void vscode.window.showInformationMessage(
      "Struck: only a file under `src/`, `types/` or `tests/` has a mirror.",
    );
    return;
  }
  if (!fs.existsSync(mirror)) {
    const shown = vscode.workspace.asRelativePath(mirror);
    const create = await vscode.window.showInformationMessage(
      `Struck: \`${shown}\` doesn't exist.`,
      "Create It",
    );
    if (create === undefined) {
      return;
    }
    fs.mkdirSync(path.dirname(mirror), { recursive: true });
    fs.writeFileSync(mirror, "");
  }
  await vscode.window.showTextDocument(vscode.Uri.file(mirror));
}

// The mirror's path, or `undefined` for a file outside the three trees or
// of another kind.
function mirrorOf(file: string): string | undefined {
  const tree = treeOf(file);
  if (tree === undefined) {
    return undefined;
  }
  const root = path.dirname(tree);
  const inner = path.relative(tree, file);
  switch (path.basename(tree)) {
    case "src":
      return inner.endsWith(".sr")
        ? path.join(root, "types", inner.replace(/\.sr$/, ".srd"))
        : undefined;
    case "types":
      return inner.endsWith(".srd")
        ? path.join(root, "src", inner.replace(/\.srd$/, ".sr"))
        : undefined;
    default:
      return inner.endsWith(".tests.sr")
        ? path.join(root, "src", inner.replace(/\.tests\.sr$/, ".sr"))
        : undefined;
  }
}

// The `src`, `types` or `tests` folder above `file`: the one beside a
// `struck.json`, else the nearest.
function treeOf(file: string): string | undefined {
  let nearest: string | undefined;
  let folder = path.dirname(file);
  for (;;) {
    if (TREES.includes(path.basename(folder))) {
      if (fs.existsSync(path.join(path.dirname(folder), "struck.json"))) {
        return folder;
      }
      nearest ??= folder;
    }
    const parent = path.dirname(folder);
    if (parent === folder) {
      return nearest;
    }
    folder = parent;
  }
}
