// The packaged extension holds what VS Code needs and none of the dev setup.
const test = require("node:test");
const assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

const ROOT = path.join(__dirname, "..");
const CHECK = path.join(ROOT, "scripts", "check-package.js");
const BUILD = path.join(ROOT, "scripts", "build.js");
const pkg = require("../package.json");

test("npm run package builds the bundle, then checks what vsce lists", () => {
  assert.equal(pkg.scripts.prepackage, "node scripts/build.js && node scripts/check-package.js");
  require(BUILD).build();
  const r = spawnSync(process.execPath, [CHECK], { cwd: ROOT, encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /check-package: ok/);
});

test("the package check fails when vsce lists nothing but exits 0", () => {
  // `**` in .vscodeignore makes `vsce ls` leave extension.js out and still
  // succeed: the same symptom as the environments where npm masks part of the
  // path (there the list is empty).
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "stoic-vsce-empty-"));
  try {
    const manifest = {
      name: "x",
      version: "0.0.1",
      publisher: "p",
      engines: { vscode: "^1.85.0" },
      main: "./extension.js",
      activationEvents: [],
    };
    fs.writeFileSync(path.join(dir, "package.json"), JSON.stringify(manifest));
    fs.writeFileSync(path.join(dir, "extension.js"), "");
    fs.writeFileSync(path.join(dir, ".vscodeignore"), "**\n");
    const r = spawnSync(process.execPath, [CHECK, dir], { encoding: "utf8" });
    assert.equal(r.status, 1);
    assert.match(r.stderr, /lists \d+ file\(s\) but not dist\/extension\.js/);
    assert.match(r.stderr, /would be broken/);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("the check script itself is not packaged", () => {
  const { listPackaged, missing } = require(CHECK);
  const files = listPackaged();
  assert.deepEqual(missing(files), []);
  assert.ok(!files.some((f) => f.startsWith("scripts/")), "scripts/ is left out");
});

test("the manifest has what vsce and VS Code need", () => {
  assert.ok(pkg.publisher, "publisher");
  assert.ok(pkg.license, "license");
  assert.ok(pkg.engines.vscode, "engines.vscode");
  assert.deepEqual(pkg.activationEvents, ["onLanguage:stoic"]);
  assert.ok(pkg.categories.includes("Programming Languages"));
  assert.equal(pkg.contributes.grammars[0].path, "./syntaxes/stoic.tmLanguage.json");
  assert.deepEqual(pkg.contributes.languages[0].extensions, [".stoic"]);
});

test("vsce packages the bundle and nothing else that runs", () => {
  require(BUILD).build();
  const { listPackaged } = require(CHECK);
  assert.deepEqual(listPackaged().sort(), [
    "dist/extension.js",
    "images/icon.png",
    "images/stoic-file-dark.svg",
    "images/stoic-file-light.svg",
    "language-configuration.json",
    "package.json",
    "syntaxes/stoic.tmLanguage.json",
  ]);
  assert.equal(pkg.main, "./dist/extension.js");
  assert.match(pkg.scripts.package, /--no-dependencies/);
  assert.equal(pkg.scripts["vscode:prepublish"], "node scripts/build.js");
  assert.equal(pkg.dependencies, undefined, "everything the extension runs is bundled");
});

test("the bundle needs nothing at run time but vscode and Node", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "stoic-vscode-bundle-"));
  const out = path.join(dir, "extension.js");
  const Module = require("node:module");
  const load = Module._load;
  try {
    require(BUILD).build(out);
    // A stand-in `vscode` whose every member is a class: enough for the
    // language client's top-level `class … extends vscode.X`.
    const anything = () => new Proxy(class {}, { get: (t, k) => (k in t ? t[k] : anything()) });
    const vscode = new Proxy({}, { get: () => anything() });
    const asked = [];
    Module._load = function (request, ...rest) {
      if (request === "vscode") return vscode;
      if (request !== out && !Module.isBuiltin(request)) asked.push(request);
      return load.call(this, request, ...rest);
    };
    const ext = require(out);
    Module._load = load;
    assert.deepEqual(asked, []);
    for (const name of ["activate", "deactivate", "findExecutable"]) {
      assert.equal(typeof ext[name], "function", name);
    }
  } finally {
    Module._load = load;
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
