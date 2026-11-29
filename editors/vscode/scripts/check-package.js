#!/usr/bin/env node
// Usage: node scripts/check-package.js [EXTENSION_DIR]
// Runs `vsce ls` and fails unless the files VS Code needs are in it.
//
// In some environments `vsce ls` lists nothing and still exits 0 (seen when
// the extension's path has a UUID-like folder that npm masks as `***`), and
// `vsce package` then builds an empty .vsix without complaint. This runs
// before `npm run package` (as `prepackage`) so that fails loudly instead.
const { execFileSync } = require("node:child_process");
const path = require("node:path");

const ROOT = path.join(__dirname, "..");
const REQUIRED = ["dist/extension.js", "package.json"];

/** The files `vsce ls` would package, one per line. */
function listPackaged(cwd = ROOT) {
  const vsce = require.resolve("@vscode/vsce/vsce");
  const out = execFileSync(process.execPath, [vsce, "ls"], { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  return out.split(/\r?\n/).map((line) => line.trim()).filter(Boolean);
}

/** The required files missing from `files`. */
function missing(files) {
  return REQUIRED.filter((f) => !files.includes(f));
}

function main(dir = process.argv[2] ? path.resolve(process.argv[2]) : ROOT) {
  let files;
  try {
    files = listPackaged(dir);
  } catch (err) {
    console.error(`check-package: \`vsce ls\` failed: ${err.stderr || err.message}`);
    process.exit(1);
  }
  const absent = missing(files);
  if (absent.length) {
    console.error(
      `check-package: \`vsce ls\` (in ${dir}) lists ${files.length} file(s) but not ${absent.join(" or ")}, ` +
        "so the .vsix would be broken. vsce exits 0 when this happens; it has been seen when the " +
        "extension's path contains a folder npm masks as `***` (a UUID-like name). Package from a " +
        "plainer path, or check .vscodeignore and the `files` field in package.json."
    );
    process.exit(1);
  }
  console.log(`check-package: ok (${files.length} files)`);
}

if (require.main === module) main();

module.exports = { listPackaged, missing, REQUIRED };
