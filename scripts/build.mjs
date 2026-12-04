#!/usr/bin/env node
// Build the guide site:  node scripts/build.mjs
//
//   1. compile the engine (Loom's planner and API, from ../Loom) to WebAssembly,
//   2. generate its JavaScript bindings into pkg/,
//   3. build Loom's real web UI against that engine into docs/demo/.
//
// Needs: Rust with the wasm32-unknown-unknown target, wasm-bindgen-cli, and Node.js. Loom's own folder is
// only read: set LOOM_DIR if it is not next to this one (default ../Loom).

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const loom = path.resolve(process.env.LOOM_DIR ?? path.join(here, "..", "Loom"));

function run(cmd, args, opts = {}) {
  console.log(`\n> ${cmd} ${args.join(" ")}`);
  const r = spawnSync(cmd, args, { stdio: "inherit", cwd: here, shell: false, ...opts });
  if (r.error?.code === "ENOENT") fail(`"${cmd}" was not found. ${hint(cmd)}`);
  if (r.status !== 0) fail(`"${cmd}" failed (exit ${r.status}).`);
}
function hint(cmd) {
  if (cmd === "cargo") return "Install Rust from https://rustup.rs";
  if (cmd === "wasm-bindgen") return "Install it with: cargo install wasm-bindgen-cli --locked";
  return "";
}
function fail(msg) {
  console.error(`\nBuild stopped: ${msg}`);
  process.exit(1);
}

if (!fs.existsSync(path.join(loom, "crates", "loom-core"))) fail(`Loom was not found at ${loom}. Set LOOM_DIR to the Loom checkout.`);
const vite = path.join(loom, "ui", "node_modules", "vite", "bin", "vite.js");
if (!fs.existsSync(vite)) fail(`Loom's UI packages are missing. Run "npm install" in ${path.join(loom, "ui")} first.`);

run("cargo", ["build", "-p", "loom-guide-engine", "--release", "--target", "wasm32-unknown-unknown"]);
fs.mkdirSync(path.join(here, "pkg"), { recursive: true });
run("wasm-bindgen", [path.join("target", "wasm32-unknown-unknown", "release", "loom_guide_engine.wasm"), "--out-dir", "pkg", "--target", "web"]);
run(process.execPath, [vite, "build", "--config", "vite.demo.config.mjs"]);

console.log("\nDone. Preview it with:  node scripts/serve.mjs   (then open http://127.0.0.1:8080/)");
