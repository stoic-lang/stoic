#!/usr/bin/env node
// Usage: node scripts/build.js [OUTFILE]
// Bundles extension.js and vscode-languageclient (with its dependencies)
// into one minified file, dist/extension.js by default, which package.json
// names as `main`. VS Code then loads one file instead of ~130 (activation
// is faster: "loading 100 small files is much slower than loading one large
// file", https://code.visualstudio.com/api/working-with-extensions/bundling-extension)
// and the .vsix carries no node_modules.
const path = require("node:path");

const ROOT = path.join(__dirname, "..");
const OUTFILE = path.join(ROOT, "dist", "extension.js");

/** Build the bundle into `outfile`; returns esbuild's result. */
function build(outfile = OUTFILE) {
  return require("esbuild").buildSync({
    entryPoints: [path.join(ROOT, "extension.js")],
    outfile,
    bundle: true,
    platform: "node",
    format: "cjs",
    // VS Code 1.85 (the oldest engines.vscode allows) runs Node 18.
    target: "node18",
    // Provided by VS Code at run time.
    external: ["vscode"],
    minify: true,
    // The bundled packages' license comments, kept at the end of the file.
    legalComments: "eof",
    logLevel: "warning",
  });
}

if (require.main === module) {
  build(process.argv[2] ? path.resolve(process.argv[2]) : OUTFILE);
}

module.exports = { build, OUTFILE };
