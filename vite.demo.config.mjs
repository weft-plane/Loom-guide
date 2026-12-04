// Builds Loom's real web UI into docs/demo/, wired to the in-browser engine instead of a server.
//
// Loom's UI source is read where it lives (LOOM_DIR, default ../Loom) and never modified: this
// plugin rewrites exactly two places in memory while building, the function that calls the server
// (`call` and `tokenWorks` in src/api.ts) and the live-update socket (`useLive` in src/hooks.ts).
// If Loom changes those places, the build stops with a clear message rather than guessing.

import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const loom = path.resolve(process.env.LOOM_DIR ?? path.join(here, "..", "Loom"));
const ui = path.join(loom, "ui");
const pkg = path.join(here, "pkg");

if (!fs.existsSync(path.join(ui, "src", "api.ts"))) throw new Error(`Loom's UI was not found at ${ui}. Set LOOM_DIR to the Loom checkout.`);
if (!fs.existsSync(path.join(ui, "node_modules"))) throw new Error(`Run "npm install" in ${ui} first (the guide builds Loom's UI with its packages).`);
if (!fs.existsSync(path.join(pkg, "loom_guide_engine.js"))) throw new Error('Build the engine first: node scripts/build.mjs');

// Use the plugin and Vite from Loom's own node_modules, so the guide installs nothing of its own.
const req = createRequire(path.join(ui, "package.json"));
const loaded = await import(pathToFileURL(req.resolve("@vitejs/plugin-react")).href);
const react = loaded.default?.default ?? loaded.default ?? loaded;

const VIRTUAL = "virtual:loom-demo-backend";

/** Replace the text between two markers, failing loudly if either is missing. */
function between(code, file, from, to, replacement) {
  const a = code.indexOf(from);
  const b = code.indexOf(to, a + 1);
  if (a < 0 || b < 0) {
    throw new Error(
      `The guide could not patch ${file}: the marker ${a < 0 ? JSON.stringify(from) : JSON.stringify(to)} is gone.\n` +
        `Loom's UI changed; update the markers in vite.demo.config.mjs.`,
    );
  }
  return code.slice(0, a) + replacement + code.slice(b);
}

function demoBackend() {
  return {
    name: "loom-demo-backend",
    enforce: "pre",
    resolveId(id) {
      return id === VIRTUAL ? "\0" + VIRTUAL : null;
    },
    load(id) {
      if (id !== "\0" + VIRTUAL) return null;
      return fs.readFileSync(path.join(here, "src", "demoBackend.js"), "utf8").replaceAll("__ENGINE__", JSON.stringify(path.join(pkg, "loom_guide_engine.js").replaceAll("\\", "/")));
    },
    transform(code, id) {
      const file = id.split("?")[0].replaceAll("\\", "/");
      if (file.endsWith("/ui/src/api.ts")) {
        code = between(
          code,
          "src/api.ts",
          "/** Whether the server accepts this token (or needs none). */",
          "const enc = encodeURIComponent;",
          `/** The demo has no server and needs no token. */
export async function tokenWorks(_token: string | null): Promise<boolean> {
  return true;
}

async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  return demoCall<T>(method, path, body);
}

`,
        );
        return `import { demoCall } from "${VIRTUAL}";\n` + code;
      }
      if (file.endsWith("/ui/src/hooks.ts")) {
        code = between(
          code,
          "src/hooks.ts",
          "/** Subscribe to a session WebSocket",
          "export function useInterval",
          `/** Live updates from the in-browser engine, in place of the server's WebSocket. */
export function useLive(sessionId: string, onEvent: (e: LiveEvent) => void) {
  const cb = useRef(onEvent);
  cb.current = onEvent;
  useEffect(() => {
    const off = demoSubscribe(sessionId, (e) => cb.current(e as LiveEvent));
    cb.current({ type: "resync", turn: 0, new: 0, missing: 0, tokens: 0 });
    return off;
  }, [sessionId]);
  return true;
}

`,
        );
        return `import { demoSubscribe } from "${VIRTUAL}";\n` + code;
      }
      return null;
    },
    transformIndexHtml(html) {
      return html.replace("<title>Loom</title>", "<title>Loom · interactive demo</title>");
    },
  };
}

export default {
  root: ui,
  base: "./",
  plugins: [demoBackend(), react()],
  build: {
    outDir: path.join(here, "docs", "demo"),
    emptyOutDir: true,
    target: "esnext",
    chunkSizeWarningLimit: 1500,
  },
  server: { fs: { allow: [ui, here, loom] } },
};
