const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const vscode = require("vscode");
const { LanguageClient } = require("vscode-languageclient/node");

let client;

/**
 * The configured server command: `stoic.serverPath`, or `stoic`. `~`, `~/…`
 * and `~\…` are the home folder; a relative path (`target/debug/stoic`) is
 * relative to the first workspace folder, not to wherever VS Code started.
 * A bare name is left for the PATH lookup.
 */
function serverCommand() {
  const configured = vscode.workspace.getConfiguration("stoic").get("serverPath", "stoic");
  let command = (configured || "stoic").trim() || "stoic";
  if (command === "~") return os.homedir();
  if (command.startsWith("~/") || command.startsWith("~\\")) {
    command = path.join(os.homedir(), command.slice(2));
  }
  if (!command.includes("/") && !command.includes("\\")) return command;
  if (path.isAbsolute(command)) return command;
  const folder = (vscode.workspace.workspaceFolders || [])[0];
  return folder ? path.resolve(folder.uri.fsPath, command) : command;
}

function isExecutable(file) {
  try {
    if (!fs.statSync(file).isFile()) return false;
    if (process.platform !== "win32") fs.accessSync(file, fs.constants.X_OK);
    return true;
  } catch {
    return false;
  }
}

/** Resolve `command` the way a shell would: a path as-is, a bare name through PATH. */
function findExecutable(command, env = process.env) {
  if (command.includes("/") || command.includes("\\")) {
    return isExecutable(command) ? command : undefined;
  }
  const exts = process.platform === "win32" ? ["", ...(env.PATHEXT || ".EXE;.CMD;.BAT").split(";")] : [""];
  for (const dir of (env.PATH || "").split(path.delimiter)) {
    if (!dir) continue;
    for (const ext of exts) {
      const candidate = path.join(dir, command + ext);
      if (isExecutable(candidate)) return candidate;
    }
  }
  return undefined;
}

async function notFound(command) {
  const open = "Open Settings";
  const choice = await vscode.window.showErrorMessage(
    `Stoic: can't find the language server \`${command}\`. Build it with \`cargo build --release\` ` +
      "and put it on your PATH, or set `stoic.serverPath` to the binary.",
    open
  );
  if (choice === open) {
    await vscode.commands.executeCommand("workbench.action.openSettings", "stoic.serverPath");
  }
}

/** Start `stoic lsp`; resolves to the running client, or undefined. */
async function startClient() {
  const command = serverCommand();
  if (!findExecutable(command)) {
    // Not awaited: the message stays open until the user clicks it, and
    // activation (and every queued restart) must not wait for that.
    notFound(command).catch(() => {});
    return undefined;
  }
  const next = new LanguageClient(
    "stoic",
    "Stoic",
    { command, args: ["lsp"] },
    { documentSelector: [{ language: "stoic" }] }
  );
  try {
    await next.start();
  } catch (err) {
    // Not awaited either: it resolves only when the message is dismissed.
    Promise.resolve(
      vscode.window.showErrorMessage(`Stoic: the language server (\`${command} lsp\`) failed to start: ${err.message || err}`)
    ).catch(() => {});
    return undefined;
  }
  return next;
}

// Every start and stop runs through one promise chain, so a restart while the
// server is still starting (or two restarts at once, or deactivate mid-start)
// never leaves a second server running. `generation` counts requests: a
// queued restart that a newer request has superseded does nothing, and a
// client that finishes starting after it was superseded is stopped at once.
let queue = Promise.resolve();
let generation = 0;
let disposed = false;

function enqueue(task) {
  const run = queue.then(task);
  queue = run.catch(() => {});
  return run;
}

async function stopCurrent() {
  const current = client;
  client = undefined;
  if (current) await current.stop();
}

/** Stop the running client (if any) and start a fresh one, in order. */
function restart() {
  const ticket = ++generation;
  return enqueue(async () => {
    if (ticket !== generation || disposed) return;
    await stopCurrent();
    const started = await startClient();
    if (ticket !== generation || disposed) {
      if (started) await started.stop();
      return;
    }
    client = started;
  });
}

/** Stop the client and ignore later restarts. */
function shutdown() {
  disposed = true;
  ++generation;
  return enqueue(stopCurrent);
}

async function activate(context) {
  disposed = false;
  context.subscriptions.push(
    vscode.commands.registerCommand("stoic.restartServer", restart),
    { dispose: () => shutdown() }
  );
  if (vscode.workspace.onDidChangeConfiguration) {
    context.subscriptions.push(
      vscode.workspace.onDidChangeConfiguration((e) => {
        if (e.affectsConfiguration("stoic.serverPath")) restart();
      })
    );
  }
  await restart();
}

function deactivate() {
  return shutdown();
}

module.exports = { activate, deactivate, findExecutable };
