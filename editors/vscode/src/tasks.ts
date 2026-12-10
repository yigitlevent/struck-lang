// Tasks for a Struck project: `struck check`, `struck build`, and one
// `struck run <script>` per script in `struck.json`. Each runs in its
// project's root, and the `$struck` problem matcher puts the diagnostics
// it prints (`path:line:column: error[CODE]: message`) in the Problems view.
import * as fs from "fs";
import * as path from "path";
import * as vscode from "vscode";

const TYPE = "struck";

interface StruckTaskDefinition extends vscode.TaskDefinition {
  // `check`, `build` or `run`.
  command: string;
  // The script's name, for `run`.
  script?: string;
  // The folder that holds `struck.json`, relative to the workspace folder.
  root?: string;
}

export function registerTasks(context: vscode.ExtensionContext, server: () => string): void {
  context.subscriptions.push(
    vscode.tasks.registerTaskProvider(TYPE, {
      provideTasks: () => provideTasks(server),
      resolveTask: (task) => {
        const folder = task.scope;
        if (folder === undefined || typeof folder === "number") {
          return undefined;
        }
        return taskFor(folder, task.definition as StruckTaskDefinition, server);
      },
    }),
    vscode.commands.registerCommand("struck.check", () => runCommand("check", server)),
    vscode.commands.registerCommand("struck.build", () => runCommand("build", server)),
    vscode.commands.registerCommand("struck.run", () => runCommand("run", server)),
  );
}

async function provideTasks(server: () => string): Promise<vscode.Task[]> {
  const tasks: vscode.Task[] = [];
  for (const { folder, root } of await projects()) {
    for (const command of ["check", "build"]) {
      tasks.push(taskFor(folder, { type: TYPE, command, root }, server));
    }
    for (const script of scripts(path.join(folder.uri.fsPath, root))) {
      tasks.push(taskFor(folder, { type: TYPE, command: "run", script, root }, server));
    }
  }
  return tasks;
}

function taskFor(
  folder: vscode.WorkspaceFolder,
  definition: StruckTaskDefinition,
  server: () => string,
): vscode.Task {
  const root = path.join(folder.uri.fsPath, definition.root ?? "");
  const args = definition.command === "run" ? ["run", definition.script ?? ""] : [definition.command];
  const name = args.join(" ");
  const task = new vscode.Task(
    definition,
    folder,
    definition.root ? `${name} (${definition.root})` : name,
    TYPE,
    new vscode.ProcessExecution(server(), args, { cwd: root }),
    "$struck",
  );
  if (definition.command === "build") {
    task.group = vscode.TaskGroup.Build;
  }
  return task;
}

// Every project in the workspace: each folder with a `struck.json`, outside
// `.out` and `node_modules`.
async function projects(): Promise<{ folder: vscode.WorkspaceFolder; root: string }[]> {
  const manifests = await vscode.workspace.findFiles(
    "**/struck.json",
    "{**/node_modules/**,**/.out/**}",
  );
  const found = [];
  for (const manifest of manifests) {
    const folder = vscode.workspace.getWorkspaceFolder(manifest);
    if (folder !== undefined) {
      const root = path.relative(folder.uri.fsPath, path.dirname(manifest.fsPath));
      found.push({ folder, root });
    }
  }
  return found.sort((left, right) => left.root.localeCompare(right.root));
}

// The names in `struck.json`'s `scripts`; none when it doesn't parse.
function scripts(root: string): string[] {
  try {
    const manifest = JSON.parse(fs.readFileSync(path.join(root, "struck.json"), "utf8")) as {
      scripts?: Record<string, string>;
    };
    return Object.keys(manifest.scripts ?? {});
  } catch {
    return [];
  }
}

// `Struck: Check`, `Struck: Build` and `Struck: Run Script`: runs the task
// of the project the active file is in, or asks which one.
async function runCommand(command: string, server: () => string): Promise<void> {
  const tasks = (await provideTasks(server)).filter(
    (task) => (task.definition as StruckTaskDefinition).command === command,
  );
  const active = vscode.window.activeTextEditor?.document.uri.fsPath;
  const rootOf = (task: vscode.Task): string =>
    path.join(
      (task.scope as vscode.WorkspaceFolder).uri.fsPath,
      (task.definition as StruckTaskDefinition).root ?? "",
    );
  // The innermost project that holds the active file.
  const holding = tasks
    .map(rootOf)
    .filter((root) => active !== undefined && !path.relative(root, active).startsWith(".."));
  const innermost = holding.reduce((deepest, root) => (root.length > deepest.length ? root : deepest), "");
  const mine = tasks.filter((task) => holding.length > 0 && rootOf(task) === innermost);
  const choices = mine.length > 0 ? mine : tasks;
  if (choices.length === 0) {
    void vscode.window.showWarningMessage(
      command === "run" ? "Struck: no script in any `struck.json`." : "Struck: no `struck.json` in the workspace.",
    );
    return;
  }
  const task = choices.length === 1
    ? choices[0]
    : (await vscode.window.showQuickPick(
        choices.map((choice) => ({ label: choice.name, task: choice })),
        { placeHolder: "Which task?" },
      ))?.task;
  if (task !== undefined) {
    await vscode.tasks.executeTask(task);
  }
}
