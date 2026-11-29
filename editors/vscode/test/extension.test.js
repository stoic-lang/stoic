// Loads extension.js with stand-ins for `vscode` and `vscode-languageclient/node`
// (neither exists outside the editor) and checks how it drives the client.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const Module = require("node:module");
const os = require("node:os");
const path = require("node:path");

const EXTENSION = path.join(__dirname, "..", "extension.js");

// A fake `stoic` binary on a private PATH, so lookups don't depend on the machine.
const BIN = fs.mkdtempSync(path.join(os.tmpdir(), "stoic-vscode-test-"));
const STOIC = path.join(BIN, process.platform === "win32" ? "stoic.cmd" : "stoic");
fs.writeFileSync(STOIC, "#!/bin/sh\n", { mode: 0o755 });
const savedPath = process.env.PATH;
test.before(() => {
  process.env.PATH = BIN;
});
test.after(() => {
  process.env.PATH = savedPath;
  fs.rmSync(BIN, { recursive: true, force: true });
});

/** A fresh fake VS Code API plus a record of what the extension did with it. */
function fakes({ serverPath, startFails = false, holdStarts = false, workspaceFolders } = {}) {
  const seen = { clients: [], errors: [], executed: [], commands: new Map(), configListeners: [], heldStarts: [] };
  const settings = { serverPath };

  class LanguageClient {
    constructor(id, name, serverOptions, clientOptions) {
      Object.assign(this, { id, name, serverOptions, clientOptions, running: false, stops: 0 });
      seen.clients.push(this);
    }
    async start() {
      // With holdStarts, start() waits until the test calls releaseStarts().
      if (holdStarts) await new Promise((resolve) => seen.heldStarts.push(resolve));
      if (startFails) throw new Error("spawn EACCES");
      this.running = true;
    }
    async stop() {
      this.running = false;
      this.stops++;
    }
  }

  const vscode = {
    workspace: {
      workspaceFolders: workspaceFolders && workspaceFolders.map((fsPath) => ({ uri: { fsPath } })),
      getConfiguration: (section) => ({
        get: (key, fallback) =>
          section === "stoic" && key === "serverPath" && settings.serverPath !== undefined ? settings.serverPath : fallback,
      }),
      onDidChangeConfiguration: (listener) => {
        seen.configListeners.push(listener);
        return { dispose() {} };
      },
    },
    window: {
      // Like VS Code, resolves when the user clicks; `seen.clicks` holds that
      // click back (a message nobody clicks stays open forever).
      showErrorMessage: (...args) => {
        seen.errors.push(args);
        return seen.clicks ? seen.clicks.then(() => seen.answer) : Promise.resolve(seen.answer);
      },
    },
    commands: {
      registerCommand: (name, fn) => {
        seen.commands.set(name, fn);
        return { dispose: () => seen.commands.delete(name) };
      },
      executeCommand: async (...args) => {
        seen.executed.push(args);
      },
    },
  };

  /** Change a setting and fire the configuration event, like VS Code does. */
  async function setServerPath(value) {
    settings.serverPath = value;
    const event = { affectsConfiguration: (key) => key === "stoic.serverPath" || key === "stoic" };
    for (const listener of seen.configListeners) await listener(event);
  }

  return { seen, setServerPath, vscode, languageclient: { LanguageClient } };
}

/** require() extension.js with `vscode` and the language client stubbed out. */
function loadExtension(f) {
  const load = Module._load;
  Module._load = function (request, parent, isMain) {
    if (request === "vscode") return f.vscode;
    if (request === "vscode-languageclient/node") return f.languageclient;
    return load.call(this, request, parent, isMain);
  };
  try {
    delete require.cache[require.resolve(EXTENSION)];
    return require(EXTENSION);
  } finally {
    Module._load = load;
  }
}

/** Let fire-and-forget promises (a restart from a settings change) settle. */
const settle = () => new Promise((resolve) => setImmediate(resolve));

/** Let every held start() finish, including ones queued behind them. */
async function releaseStarts(f) {
  for (let idle = 0; idle < 5; ) {
    await settle();
    const held = f.seen.heldStarts.splice(0);
    if (held.length) {
      idle = 0;
      for (const resolve of held) resolve();
    } else {
      idle++;
    }
  }
}

/** Clients whose server process would still be running. */
const live = (f) => f.seen.clients.filter((c) => c.running);

test("activate starts `stoic lsp` for stoic documents", async () => {
  const f = fakes();
  const ext = loadExtension(f);
  const ctx = { subscriptions: [] };
  await ext.activate(ctx);

  assert.equal(f.seen.clients.length, 1);
  const [client] = f.seen.clients;
  assert.equal(client.id, "stoic");
  assert.equal(client.serverOptions.command, "stoic");
  assert.deepEqual(client.serverOptions.args, ["lsp"]);
  assert.deepEqual(client.clientOptions.documentSelector, [{ language: "stoic" }]);
  assert.ok(client.running, "the client is started");
  assert.deepEqual(f.seen.errors, []);
  assert.ok(ctx.subscriptions.length > 0, "something is registered for disposal");
});

test("activate uses the stoic.serverPath setting", async () => {
  const f = fakes({ serverPath: STOIC });
  const ext = loadExtension(f);
  await ext.activate({ subscriptions: [] });
  assert.equal(f.seen.clients[0].serverOptions.command, STOIC);
  assert.deepEqual(f.seen.clients[0].serverOptions.args, ["lsp"]);
});

/** Run `fn` with the home folder pointing at `dir`. */
async function withHome(dir, fn) {
  const saved = { HOME: process.env.HOME, USERPROFILE: process.env.USERPROFILE };
  process.env.HOME = process.env.USERPROFILE = dir;
  try {
    return await fn();
  } finally {
    for (const [k, v] of Object.entries(saved)) {
      if (v === undefined) delete process.env[k];
      else process.env[k] = v;
    }
  }
}

/** The command the extension would start for this serverPath (or report). */
async function commandFor(serverPath, options = {}) {
  const f = fakes({ serverPath, ...options });
  const ext = loadExtension(f);
  await ext.activate({ subscriptions: [] });
  await ext.deactivate();
  if (f.seen.clients.length) return f.seen.clients[0].serverOptions.command;
  return f.seen.errors[0][0].match(/`([^`]*)`/)[1];
}

test("stoic.serverPath expands ~, ~/ and ~\\ to the home folder", async () => {
  await withHome(BIN, async () => {
    assert.equal(await commandFor("~/" + path.basename(STOIC)), STOIC);
    assert.equal(await commandFor("~\\" + path.basename(STOIC)), STOIC);
    assert.equal(await commandFor("~"), BIN, "a bare ~ is the home folder (not executable, so reported)");
  });
});

test("a relative stoic.serverPath is relative to the first workspace folder", async () => {
  const relative = path.join(path.basename(BIN), path.basename(STOIC));
  const workspace = path.dirname(BIN);
  assert.equal(await commandFor(relative, { workspaceFolders: [workspace, os.homedir()] }), STOIC);
  assert.equal(await commandFor("./" + relative, { workspaceFolders: [workspace] }), STOIC);
  assert.equal(await commandFor(relative), relative, "no workspace: left as written");
  assert.equal(await commandFor("stoic", { workspaceFolders: [workspace] }), "stoic", "a bare name still uses PATH");
});

test("an empty stoic.serverPath falls back to `stoic`", async () => {
  const f = fakes({ serverPath: "  " });
  const ext = loadExtension(f);
  await ext.activate({ subscriptions: [] });
  assert.equal(f.seen.clients[0].serverOptions.command, "stoic");
});

test("a missing binary is reported instead of starting a client", async () => {
  const f = fakes({ serverPath: path.join(BIN, "nope", "stoic") });
  f.seen.answer = "Open Settings";
  const ext = loadExtension(f);
  await ext.activate({ subscriptions: [] });
  assert.equal(f.seen.clients.length, 0);
  assert.equal(f.seen.errors.length, 1);
  assert.match(f.seen.errors[0][0], /can't find the language server/);
  assert.match(f.seen.errors[0][0], /stoic\.serverPath/);
  await settle();
  assert.deepEqual(f.seen.executed, [["workbench.action.openSettings", "stoic.serverPath"]]);
});

test("activation doesn't wait for the server-not-found message to be clicked", async () => {
  const f = fakes({ serverPath: path.join(BIN, "nope", "stoic") });
  let click;
  f.seen.clicks = new Promise((resolve) => (click = resolve));
  f.seen.answer = "Open Settings";
  const ext = loadExtension(f);
  const outcome = await Promise.race([
    ext.activate({ subscriptions: [] }).then(() => "activated"),
    new Promise((resolve) => setTimeout(() => resolve("hung"), 200)),
  ]);
  assert.equal(outcome, "activated");
  assert.equal(f.seen.errors.length, 1, "the message is shown");
  assert.deepEqual(f.seen.executed, [], "nothing clicked yet");

  // A restart (after fixing the setting) doesn't wait for it either.
  await f.setServerPath(STOIC);
  await settle();
  assert.equal(live(f).length, 1);

  click();
  await settle();
  assert.deepEqual(f.seen.executed, [["workbench.action.openSettings", "stoic.serverPath"]]);
  await ext.deactivate();
});

test("activation doesn't wait for the failed-to-start message to be dismissed", async () => {
  const f = fakes({ startFails: true });
  f.seen.clicks = new Promise(() => {});
  const ext = loadExtension(f);
  const outcome = await Promise.race([
    ext.activate({ subscriptions: [] }).then(() => "activated"),
    new Promise((resolve) => setTimeout(() => resolve("hung"), 200)),
  ]);
  assert.equal(outcome, "activated");
  assert.match(f.seen.errors[0][0], /failed to start/);
});

test("a bare name is looked up on PATH", async () => {
  const f = fakes({ serverPath: "stoic-not-installed" });
  const ext = loadExtension(f);
  await ext.activate({ subscriptions: [] });
  assert.equal(f.seen.clients.length, 0);
  assert.match(f.seen.errors[0][0], /`stoic-not-installed`/);
  assert.equal(ext.findExecutable("stoic"), STOIC);
  assert.equal(ext.findExecutable("stoic", { PATH: "" }), undefined);
});

test("a server that fails to start is reported", async () => {
  const f = fakes({ startFails: true });
  const ext = loadExtension(f);
  await ext.activate({ subscriptions: [] });
  assert.equal(f.seen.errors.length, 1);
  assert.match(f.seen.errors[0][0], /failed to start: spawn EACCES/);
  assert.equal(await ext.deactivate(), undefined, "nothing to stop");
});

test("Stoic: Restart Server replaces the client", async () => {
  const f = fakes();
  const ext = loadExtension(f);
  await ext.activate({ subscriptions: [] });
  const restart = f.seen.commands.get("stoic.restartServer");
  assert.ok(restart, "stoic.restartServer is registered");
  await restart();
  assert.equal(f.seen.clients.length, 2);
  assert.equal(f.seen.clients[0].running, false);
  assert.equal(f.seen.clients[0].stops, 1);
  assert.ok(f.seen.clients[1].running);
});

test("changing stoic.serverPath restarts the server with the new path", async () => {
  const f = fakes();
  const ext = loadExtension(f);
  await ext.activate({ subscriptions: [] });
  await f.setServerPath(STOIC);
  await settle();
  assert.equal(f.seen.clients.length, 2);
  assert.equal(f.seen.clients[0].running, false);
  assert.equal(f.seen.clients[1].serverOptions.command, STOIC);
});

test("deactivate stops the client", async () => {
  const f = fakes();
  const ext = loadExtension(f);
  await ext.activate({ subscriptions: [] });
  await ext.deactivate();
  assert.equal(f.seen.clients[0].running, false);
  assert.equal(f.seen.clients[0].stops, 1);
});

test("deactivate before activate does nothing", async () => {
  const ext = loadExtension(fakes());
  assert.equal(await ext.deactivate(), undefined);
});

test("restarting while activation is still starting leaves one server", async () => {
  const f = fakes({ holdStarts: true });
  const ext = loadExtension(f);
  const ctx = { subscriptions: [] };
  const activating = ext.activate(ctx);
  await settle();
  const restarting = f.seen.commands.get("stoic.restartServer")();
  await releaseStarts(f);
  await Promise.all([activating, restarting]);
  assert.equal(live(f).length, 1);
  await ext.deactivate();
  assert.equal(live(f).length, 0);
});

test("two concurrent restarts leave one server", async () => {
  const f = fakes({ holdStarts: true });
  const ext = loadExtension(f);
  const activating = ext.activate({ subscriptions: [] });
  await releaseStarts(f);
  await activating;
  const restart = f.seen.commands.get("stoic.restartServer");
  const both = Promise.all([restart(), restart()]);
  await releaseStarts(f);
  await both;
  assert.equal(live(f).length, 1);
  assert.notEqual(live(f)[0], f.seen.clients[0], "the first server was replaced");
  await ext.deactivate();
  assert.equal(live(f).length, 0);
});

test("a settings change during a restart leaves one server", async () => {
  const f = fakes({ holdStarts: true });
  const ext = loadExtension(f);
  const activating = ext.activate({ subscriptions: [] });
  await settle();
  const restarting = f.seen.commands.get("stoic.restartServer")();
  await f.setServerPath(STOIC);
  await releaseStarts(f);
  await Promise.all([activating, restarting]);
  assert.equal(live(f).length, 1);
  assert.equal(live(f)[0].serverOptions.command, STOIC, "the newest setting wins");
  await ext.deactivate();
  assert.equal(live(f).length, 0);
});

test("deactivate while activation is still starting leaves no server", async () => {
  const f = fakes({ holdStarts: true });
  const ext = loadExtension(f);
  const activating = ext.activate({ subscriptions: [] });
  await settle();
  const deactivating = ext.deactivate();
  await releaseStarts(f);
  await Promise.all([activating, deactivating]);
  assert.equal(live(f).length, 0);
  // Nothing restarts it afterwards.
  await f.setServerPath(STOIC);
  await releaseStarts(f);
  assert.equal(live(f).length, 0);
});

test("the restart command is contributed in package.json", () => {
  const pkg = require("../package.json");
  const cmd = pkg.contributes.commands.find((c) => c.command === "stoic.restartServer");
  assert.ok(cmd, "stoic.restartServer in contributes.commands");
  assert.equal(cmd.category, "Stoic");
  assert.equal(cmd.title, "Restart Server");
  assert.equal(pkg.main, "./dist/extension.js");
});
