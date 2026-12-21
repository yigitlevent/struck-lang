// "Run on save" (05 §14.01.06): the command turns it on or off for the
// project of the active file through the server's `struck/runOnSave`; the
// server then runs a `run.watch` cycle on each save and sends each as
// `struck/runCycle`, which the "Struck Run" panel shows.
import * as vscode from "vscode";
import type { LanguageClient } from "vscode-languageclient/node";

interface WatchedRun {
  output: string;
  errors: string[];
  status: number;
  report?: string | null;
  stopped: boolean;
}

interface Diagnostic {
  code: string;
  message: string;
  primary?: { path: string } | null;
}

interface CycleResult {
  diagnostics: Diagnostic[];
  cycle: string;
  cause: string;
  run: WatchedRun | null;
  tests: { ran: number; failed: number; tests: { name: string; outcome: string; report?: string }[] } | null;
}

interface RunCycle {
  root: string;
  result?: CycleResult;
  error?: string;
}

// The roots that run on save, so the command turns each off again.
const running = new Set<string>();
let panel: vscode.OutputChannel | undefined;

export function registerRunOnSave(context: vscode.ExtensionContext, client: () => LanguageClient | undefined): void {
  context.subscriptions.push(
    vscode.commands.registerCommand("struck.runOnSave", async () => {
      const current = client();
      const editor = vscode.window.activeTextEditor;
      if (current === undefined || editor === undefined) {
        void vscode.window.showWarningMessage("Struck: open a Struck file with the language server running.");
        return;
      }
      const uri = editor.document.uri.toString();
      const known = [...running].find((root) => editor.document.uri.fsPath.startsWith(root));
      const answer = await current.sendRequest<{ root: string; enabled: boolean }>("struck/runOnSave", {
        uri,
        enabled: known === undefined,
      });
      if (answer.enabled) {
        running.add(answer.root);
        output().show(true);
      } else {
        running.delete(answer.root);
      }
      void vscode.window.showInformationMessage(
        `Struck: run on save is ${answer.enabled ? "on" : "off"} for ${answer.root}.`,
      );
    }),
  );
}

// Listens for the server's cycles; called each time a client starts.
export function listenForCycles(client: LanguageClient): void {
  running.clear();
  client.onNotification("struck/runCycle", (cycle: RunCycle) => show(cycle));
}

function output(): vscode.OutputChannel {
  panel ??= vscode.window.createOutputChannel("Struck Run");
  return panel;
}

// One cycle, as `struck run --interpreted --watch` prints it.
function show(cycle: RunCycle): void {
  const channel = output();
  if (cycle.error !== undefined || cycle.result === undefined) {
    channel.appendLine(`── the cycle failed: ${cycle.error ?? "no result"} ──`);
    return;
  }
  const result = cycle.result;
  channel.appendLine(`── ${result.cause === "the first run" ? "started" : `restarted: ${result.cause}`} ──`);
  if (result.cycle === "not_run") {
    for (const diagnostic of result.diagnostics) {
      channel.appendLine(`${diagnostic.primary?.path ?? ""}: error[${diagnostic.code}]: ${diagnostic.message}`);
    }
    channel.appendLine("── not run: the project has errors ──");
    return;
  }
  if (result.run !== null) {
    channel.append(result.run.output);
    for (const line of result.run.errors) {
      channel.appendLine(line);
    }
    if (result.run.report) {
      channel.appendLine(result.run.report);
    }
    channel.appendLine(result.run.stopped ? "── stopped: past the time limit ──" : `── exited with ${result.run.status} ──`);
  }
  if (result.tests !== null) {
    for (const test of result.tests.tests) {
      if (test.outcome === "failed") {
        channel.appendLine(`FAIL ${test.name}: ${test.report ?? ""}`);
      }
    }
    channel.appendLine(`tests: ran ${result.tests.ran} · failed ${result.tests.failed}`);
  }
}
