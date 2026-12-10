// The Testing view: every `test "…"` in a project's `tests/**/*.tests.sr`
// files, run with `struck test --json <file>` (05 §14.01.03). A test is
// found by its line, `test "name"`; the run's results name each test by
// its file and line.
import { execFile } from "child_process";
import * as fs from "fs";
import * as path from "path";
import * as vscode from "vscode";

// A `test "name"` line, after any attributes on it (`@effects(io)`); the
// name may hold escaped quotes.
const TEST_LINE = /^\s*(?:@\w+(?:\([^)]*\))?\s+)*test\s+"((?:[^"\\]|\\.)*)"/;

// One test of `struck test --json`.
interface TestResult {
  name: string;
  path: string;
  line: number;
  outcome: "passed" | "failed" | "not_run";
  report?: string;
  left?: string;
  right?: string;
  printed?: string[];
}

// The whole `struck test --json` result.
interface TestRun {
  diagnostics: { code: string; message: string }[];
  tests: TestResult[];
}

export function registerTests(
  context: vscode.ExtensionContext,
  binary: () => string,
): void {
  const controller = vscode.tests.createTestController("struck", "Struck");
  context.subscriptions.push(controller);

  // The file's tests as children of its item, from the editor's text when
  // it is open.
  const parse = (uri: vscode.Uri, text: string): void => {
    const file = fileItem(controller, uri);
    const tests: vscode.TestItem[] = [];
    text.split("\n").forEach((line, index) => {
      const found = TEST_LINE.exec(line);
      if (found === null) {
        return;
      }
      const name = found[1].replace(/\\(.)/g, "$1");
      const item = controller.createTestItem(`${uri.toString()}#${index + 1}`, name, uri);
      item.range = new vscode.Range(index, 0, index, line.length);
      tests.push(item);
    });
    file.children.replace(tests);
    if (tests.length === 0) {
      controller.items.delete(file.id);
    }
  };
  const read = async (uri: vscode.Uri): Promise<void> => {
    const open = vscode.workspace.textDocuments.find(
      (document) => document.uri.toString() === uri.toString(),
    );
    if (open !== undefined) {
      parse(uri, open.getText());
      return;
    }
    try {
      parse(uri, Buffer.from(await vscode.workspace.fs.readFile(uri)).toString("utf8"));
    } catch {
      controller.items.delete(uri.toString());
    }
  };
  const isTestFile = (uri: vscode.Uri): boolean =>
    uri.scheme === "file" && uri.path.endsWith(".tests.sr");

  controller.resolveHandler = async (item) => {
    if (item === undefined) {
      const files = await vscode.workspace.findFiles("**/tests/**/*.tests.sr", "**/node_modules/**");
      await Promise.all(files.map(read));
    }
  };

  const watcher = vscode.workspace.createFileSystemWatcher("**/*.tests.sr");
  context.subscriptions.push(
    watcher,
    watcher.onDidCreate(read),
    watcher.onDidChange(read),
    watcher.onDidDelete((uri) => controller.items.delete(uri.toString())),
    vscode.workspace.onDidChangeTextDocument((event) => {
      if (isTestFile(event.document.uri)) {
        parse(event.document.uri, event.document.getText());
      }
    }),
    vscode.workspace.onDidOpenTextDocument((document) => {
      if (isTestFile(document.uri)) {
        parse(document.uri, document.getText());
      }
    }),
  );

  controller.createRunProfile(
    "Run",
    vscode.TestRunProfileKind.Run,
    async (request, token) => {
      const run = controller.createTestRun(request);
      // The files to run, each with the tests of it the request names.
      const files = new Map<vscode.TestItem, vscode.TestItem[]>();
      const roots: vscode.TestItem[] = [];
      if (request.include === undefined) {
        controller.items.forEach((item) => roots.push(item));
      } else {
        roots.push(...request.include);
      }
      for (const item of roots) {
        const file = item.parent ?? item;
        const tests = item.parent === undefined ? childrenOf(item) : [item];
        files.set(file, [...(files.get(file) ?? []), ...tests]);
      }
      for (const [file, tests] of files) {
        if (token.isCancellationRequested) {
          break;
        }
        const wanted = tests.filter((test) => !(request.exclude ?? []).includes(test));
        wanted.forEach((test) => run.started(test));
        await runFile(binary(), file, wanted, run);
      }
      run.end();
    },
    true,
  );
}

function fileItem(controller: vscode.TestController, uri: vscode.Uri): vscode.TestItem {
  const existing = controller.items.get(uri.toString());
  if (existing !== undefined) {
    return existing;
  }
  const item = controller.createTestItem(uri.toString(), path.basename(uri.fsPath), uri);
  item.canResolveChildren = false;
  controller.items.add(item);
  return item;
}

function childrenOf(item: vscode.TestItem): vscode.TestItem[] {
  const children: vscode.TestItem[] = [];
  item.children.forEach((child) => children.push(child));
  return children;
}

// The project a test file belongs to: the nearest folder above it with a
// `struck.json`, else the folder that holds its `tests/` tree.
function projectRoot(file: string): string {
  let folder = path.dirname(file);
  let treeParent: string | undefined;
  for (;;) {
    if (fs.existsSync(path.join(folder, "struck.json"))) {
      return folder;
    }
    if (treeParent === undefined && path.basename(folder) === "tests") {
      treeParent = path.dirname(folder);
    }
    const parent = path.dirname(folder);
    if (parent === folder) {
      return treeParent ?? path.dirname(file);
    }
    folder = parent;
  }
}

// Runs one test file and reports each of `tests` from the result.
async function runFile(
  command: string,
  file: vscode.TestItem,
  tests: vscode.TestItem[],
  run: vscode.TestRun,
): Promise<void> {
  const uri = file.uri!;
  const root = projectRoot(uri.fsPath);
  const relative = path.relative(root, uri.fsPath).split(path.sep).join("/");
  const output = await new Promise<string>((resolve) => {
    execFile(
      command,
      ["test", "--root", root, "--json", relative],
      { cwd: root, maxBuffer: 64 * 1024 * 1024 },
      (error, stdout) => resolve(stdout !== "" ? stdout : String(error ?? "")),
    );
  });
  let result: TestRun;
  try {
    result = JSON.parse(output) as TestRun;
  } catch {
    const message = new vscode.TestMessage(`\`${command} test\` failed: ${output}`);
    tests.forEach((test) => run.errored(test, message));
    return;
  }
  const byLine = new Map<number, TestResult>();
  for (const test of result.tests) {
    if (test.path === relative) {
      byLine.set(test.line, test);
    }
  }
  const errors = result.diagnostics.map((d) => `${d.code}: ${d.message}`).join("\n");
  for (const test of tests) {
    const line = (test.range?.start.line ?? -1) + 1;
    const found = byLine.get(line);
    if (found === undefined) {
      run.errored(
        test,
        new vscode.TestMessage(errors !== "" ? errors : "`struck test` didn't run this test"),
      );
      continue;
    }
    const printed = found.printed ?? [];
    if (printed.length > 0) {
      run.appendOutput(`${found.name}:\r\n${printed.join("\r\n")}\r\n`, undefined, test);
    }
    switch (found.outcome) {
      case "passed":
        run.passed(test);
        break;
      case "not_run":
        run.skipped(test);
        break;
      case "failed": {
        const text = [found.report ?? "failed", ...printed.map((line) => `printed: ${line}`)].join(
          "\n",
        );
        const message =
          found.left !== undefined && found.right !== undefined
            ? vscode.TestMessage.diff(text, found.right, found.left)
            : new vscode.TestMessage(text);
        // At the failed `assert` when the report names it, else the test.
        const at = /:(\d+):(\d+)/.exec(found.report ?? "");
        const where =
          at !== null
            ? new vscode.Position(Number(at[1]) - 1, Number(at[2]) - 1)
            : test.range?.start ?? new vscode.Position(0, 0);
        message.location = new vscode.Location(uri, where);
        run.failed(test, message);
        break;
      }
    }
  }
}
