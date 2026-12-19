// Starts the Struck language server (`struck --lsp`) for `.sr` and `.srd`
// files. Highlighting comes from the TextMate grammar and works without it.
import { execFile } from "child_process";
import * as fs from "fs";
import * as os from "os";
import * as path from "path";
import * as vscode from "vscode";
import { extendMarkdownIt } from "./markdown";
import { registerMirror } from "./mirror";
import { registerTasks } from "./tasks";
import { registerTests } from "./testing";
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
} from "vscode-languageclient/node";

let client: LanguageClient | undefined;

// Returns the Markdown preview's plugin: the preview activates the
// extension to read it.
export async function activate(
  context: vscode.ExtensionContext,
): Promise<{ extendMarkdownIt: typeof extendMarkdownIt }> {
  context.subscriptions.push(
    vscode.commands.registerCommand("struck.restartServer", async () => {
      if (await restartServer()) {
        void vscode.window.showInformationMessage("Struck: language server restarted.");
      }
    }),
    // A diagnostic's code links to `struck-explain:T0002.md`; the link
    // opens this read-only document (05 §14.01.06).
    vscode.workspace.registerTextDocumentContentProvider("struck-explain", {
      provideTextDocumentContent: (uri) => explain(uri.path.replace(/\.md$/, "")),
    }),
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (event.affectsConfiguration("struck.serverPath")) {
        void restartServer();
      }
    }),
  );
  const server = (): string =>
    findServer(vscode.workspace.getConfiguration("struck").get<string>("serverPath", "struck"));
  registerTests(context, server);
  registerTasks(context, server);
  registerMirror(context);
  await startServer();
  return { extendMarkdownIt };
}

// Starts a new server process and reports whether it started. The binary
// is looked up again each time, so a restart picks up a newly installed
// `struck` or a changed `struck.serverPath`.
async function startServer(): Promise<boolean> {
  const command = findServer(
    vscode.workspace.getConfiguration("struck").get<string>("serverPath", "struck"),
  );
  // No `transport`: with `TransportKind.stdio` the client appends
  // `--stdio`, which `struck` reads as the SAI server and rejects beside
  // `--lsp`. Without it the client still talks over stdio.
  const serverOptions: ServerOptions = {
    command,
    args: ["--lsp"],
  };
  const clientOptions: LanguageClientOptions = {
    documentSelector: [{ scheme: "file", language: "struck" }],
    outputChannelName: "Struck",
    // The `struck` settings, at start and on each change: the server reads
    // `struck.inlayHints.*` at each request.
    initializationOptions: {
      inlayHints: {
        types: vscode.workspace.getConfiguration("struck").get<boolean>("inlayHints.types", true),
        chains: vscode.workspace.getConfiguration("struck").get<boolean>("inlayHints.chains", false),
      },
    },
    synchronize: { configurationSection: "struck" },
  };
  const started = new LanguageClient("struck", "Struck", serverOptions, clientOptions);
  try {
    await started.start();
  } catch (error) {
    void vscode.window.showWarningMessage(
      `Struck: couldn't start \`${command} --lsp\` (${String(error)}). ` +
        "Highlighting still works; set `struck.serverPath` or put `struck` on PATH.",
    );
    return false;
  }
  client = started;
  return true;
}

// The `code.explain` text of a diagnostic code as Markdown, from
// `struck explain <code> --json` with the binary the server runs.
function explain(code: string): Promise<string> {
  const command = findServer(
    vscode.workspace.getConfiguration("struck").get<string>("serverPath", "struck"),
  );
  return new Promise((resolve) => {
    execFile(command, ["explain", code, "--json"], (error, stdout) => {
      try {
        const entry = JSON.parse(stdout) as {
          code: string;
          summary: string;
          rule: string;
          cause: string;
          repairs: { label: string; certainty: string }[];
        };
        const repairs = entry.repairs.length > 0
          ? `\n\n## Repairs\n\n${entry.repairs.map((repair) => `- ${repair.label} (${repair.certainty})`).join("\n")}`
          : "";
        resolve(
          `# ${entry.code}: ${entry.summary}\n\nRule: \`${entry.rule}\`\n\n${entry.cause}${repairs}\n`,
        );
      } catch {
        resolve(`# ${code}\n\n\`${command} explain ${code}\` failed: ${String(error ?? stdout)}\n`);
      }
    });
  });
}

// Stops the running server, if any, and starts a new one. Stopping a
// client whose server has crashed can fail; the new one starts anyway.
async function restartServer(): Promise<boolean> {
  const old = client;
  client = undefined;
  try {
    await old?.stop();
  } catch {
    // The old server is gone already.
  }
  return startServer();
}

// A bare name is looked up on PATH, then in `~/.local/bin`, where
// `scripts/install.sh` puts `struck`, then in Cargo's bin folder: an editor
// started from a desktop menu often has a PATH without them. A path is used
// as written.
function findServer(setting: string): string {
  if (setting.includes("/") || setting.includes("\\")) {
    return setting;
  }
  const names = process.platform === "win32" ? [`${setting}.exe`, setting] : [setting];
  const cargoHome = process.env.CARGO_HOME ?? path.join(os.homedir(), ".cargo");
  const folders = [
    ...(process.env.PATH ?? "").split(path.delimiter).filter((folder) => folder !== ""),
    path.join(os.homedir(), ".local", "bin"),
    path.join(cargoHome, "bin"),
  ];
  for (const folder of folders) {
    for (const name of names) {
      const candidate = path.join(folder, name);
      if (fs.existsSync(candidate)) {
        return candidate;
      }
    }
  }
  return setting;
}

export async function deactivate(): Promise<void> {
  await client?.stop();
}
