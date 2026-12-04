// The browser stand-in for Loom's server: requests go to the in-memory engine (compiled from Loom's
// own planner code) and its live-update notices go to whoever is watching a session.
// The engine import below is pointed at the generated module when the page is built.

import init, { Engine } from __ENGINE__;

await init();
const engine = new Engine();

/** session id -> callbacks watching it */
const listeners = new Map();

function pump() {
  const events = JSON.parse(engine.take_events());
  for (const { session, event } of events) listeners.get(session)?.forEach((cb) => cb(event));
}

// Start with the sample session in place, so there is something to look at straight away.
engine.request("POST", "/api/tutorial/demo", "{}");
engine.take_events();

export async function demoCall(method, path, body) {
  const out = engine.request(method, path, body === undefined ? "" : JSON.stringify(body));
  const nl = out.indexOf("\n");
  const status = Number(out.slice(0, nl));
  const text = out.slice(nl + 1);
  setTimeout(pump, 0); // like a live update arriving just after the answer
  if (status >= 400) throw new Error(text || `${method} ${path}: ${status}`);
  return status === 204 ? undefined : JSON.parse(text);
}

export function demoSubscribe(session, cb) {
  let set = listeners.get(session);
  if (!set) listeners.set(session, (set = new Set()));
  set.add(cb);
  return () => set.delete(cb);
}

// For automated checks of the guide (reads the same engine the page uses).
globalThis.__loomDemo = { call: demoCall };
