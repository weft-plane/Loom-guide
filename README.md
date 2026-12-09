# Loom guide site

A static website that shows how to set Loom up and lets visitors try **Loom's real web interface** in the
browser, with no server and nothing to install. It is separate from the Loom repository: it only *reads*
Loom's source (by path) and never changes it.

```
docs/            the website (index.html, style.css, guide.js, config.js)
docs/demo/       Loom's real UI, built against the in-browser engine (generated)
engine/          Rust crate compiled to WebAssembly: an in-memory Loom that runs Loom's own planner
vite.demo.config.mjs   builds Loom's UI for the browser (patches two server calls in memory)
src/demoBackend.js     how the page talks to the engine
scripts/         build.mjs, serve.mjs
```

## How the demo stays faithful

- The **interface** is Loom's own `ui/` source. At build time only two places are replaced in memory:
  the function that calls the server (`call`, `tokenWorks` in `src/api.ts`) and the live-update socket
  (`useLive` in `src/hooks.ts`). If Loom changes those, the build stops and says which marker is gone.
- The **decisions** (matching, scoring, planning, rewriting, validation, knowledge extraction, learning) are
  Loom's own `loom-core` code, used as is.
- The **engine** (`engine/src/mem.rs`, `api.rs`) is a small in-memory copy of Loom's store and API.
  `engine/tests/parity.rs` guards it: it runs the same calls against Loom's real server (SQLite) and the
  engine, and requires identical responses (ids and timestamps aside). Run it after Loom changes:

  ```sh
  cargo test -p loom-guide-engine --test parity
  ```

## Build and preview

Needs Rust with the `wasm32-unknown-unknown` target, `wasm-bindgen-cli`, and Node.js. Loom's own `ui`
folder needs `npm install` once (its packages are reused).

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --locked      # must match the wasm-bindgen version in engine/Cargo.toml

node scripts/build.mjs                       # engine -> WebAssembly -> pkg/, then the UI -> docs/demo/
node scripts/serve.mjs                       # http://127.0.0.1:8080/
```

Loom is expected next to this folder (`../Loom`); set `LOOM_DIR` if it lives elsewhere.

## Publishing

`docs/` is a plain static folder: put it on any static host. Nothing is set up for any host here, on
purpose. Before publishing, set the repository address in `docs/config.js` so the clone command is real.
`target/` and `pkg/` are build output and can be ignored by version control; `docs/demo/` is the built demo.

## What is simulated

The demo has no model and no agent. It starts with Loom's own tutorial sample session. Everything you do
to it is computed for real by the same code as Loom, but lives in the page's memory and is lost on reload.
There are no summaries (no summarizer is configured), exactly as in a Loom without one: the plan can only
keep or drop.

## License

AGPL-3.0-only. See [LICENSE](LICENSE). Third-party libraries and fonts are listed in [docs/THIRD-PARTY-NOTICES.txt](docs/THIRD-PARTY-NOTICES.txt), which the site also serves.
