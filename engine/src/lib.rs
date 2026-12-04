//! Loom's engine, running in the browser for the guide.
//!
//! The page calls `Engine.request(method, path, body)` where the real UI would call Loom's HTTP API.
//! Everything decided here (matching, scoring, planning, rewriting) is Loom's own `loom-core` code.

pub mod api;
pub mod enforce;
pub mod mem;
pub mod tutorial;

use wasm_bindgen::prelude::*;

/// One in-memory Loom. Reloading the page starts a fresh one.
#[wasm_bindgen]
pub struct Engine {
    mem: mem::Mem,
}

#[wasm_bindgen]
impl Engine {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Engine {
        Engine { mem: mem::Mem::new() }
    }

    /// Answer one API request. The result is the status code, a newline, then the response body.
    pub fn request(&mut self, method: &str, path: &str, body: &str) -> String {
        let (status, text) = api::handle(&mut self.mem, method, path, body);
        format!("{status}\n{text}")
    }

    /// Live-update notices since the last call, as a JSON array of `{session, event}`.
    pub fn take_events(&mut self) -> String {
        let evs: Vec<serde_json::Value> =
            self.mem.events.drain(..).map(|(session, event)| serde_json::json!({"session": session, "event": event})).collect();
        serde_json::to_string(&evs).unwrap_or_else(|_| "[]".into())
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}
