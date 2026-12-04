//! The tutorial's sample session: the same data Loom's `/api/tutorial/demo` creates.

use loom_core::{
    model::{EntityKind, Provider},
    normalize::normalize,
};
use serde_json::{json, Value};

use crate::{
    enforce::enforce,
    mem::{Entity, EntRec, Fact, FactRec, Mem},
};

pub const DEMO: &str = "tutorial-demo";
const SEARCH: &str = "tutorial-demo/search";
const GREP: &str = "tutorial-demo/search/grep";
const TESTS: &str = "tutorial-demo/tests";
pub const ALL: [&str; 4] = [DEMO, SEARCH, GREP, TESTS];

pub fn is_tutorial(session: &str) -> bool {
    session == DEMO || session.starts_with("tutorial-demo/")
}

const PARSER_V1: &str = "fn parse_token(input: &str) -> Token {\n    // BUG: off by one when the header has a trailing space\n    let end = input.len() - 1;\n    Token::new(&input[..end])\n}\n\nfn parse_claims(body: &str) -> Claims {\n    serde_json::from_str(body).unwrap()\n}\n";
const PARSER_V2: &str = "fn parse_token(input: &str) -> Token {\n    let end = input.trim_end().len();\n    Token::new(&input[..end])\n}\n\nfn parse_claims(body: &str) -> Claims {\n    serde_json::from_str(body).unwrap()\n}\n";

fn test_log() -> String {
    let mut s: String = (0..36)
        .map(|i| {
            format!(
                "2024-03-0{} 12:0{}:{} info worker-{} processed {} items in {} ms",
                1 + i % 9,
                i % 10,
                10 + i,
                i % 7,
                100 + i * 3,
                20 + i
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    s.push_str("\nFAILED: parser rejects a header with a trailing space (ticket AUTH-4417)");
    s
}

fn call(id: &str, name: &str, input: Value, say: &str) -> Value {
    json!({"role": "assistant", "content": [{"type": "text", "text": say}, {"type": "tool_use", "id": id, "name": name, "input": input}]})
}

fn result(id: &str, content: &str) -> Value {
    json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": content}]})
}

/// The demo agent's conversation after `turn` requests (1 to 3): each request carries the whole history.
pub fn body(turn: usize) -> Value {
    let mut m = vec![json!({"role": "user", "content": "Fix the auth parser: it rejects headers with a trailing space. Keep notes as you go."})];
    m.push(call("t1", "read_file", json!({"path": "src/auth/parser.rs"}), "Let me read the parser first."));
    m.push(result("t1", PARSER_V1));
    if turn >= 2 {
        m.push(call("t2", "run_command", json!({"command": "cargo test auth"}), "Running the auth tests to see the failure."));
        m.push(result("t2", &test_log()));
        m.push(call("t3", "list_dir", json!({"path": "src/auth"}), "Checking what else lives next to it."));
        m.push(result("t3", "parser.rs\nclaims.rs\nmod.rs\nREADME.md"));
    }
    if turn >= 3 {
        m.push(call(
            "t4",
            "edit_file",
            json!({"path": "src/auth/parser.rs", "old": "input.len() - 1", "new": "input.trim_end().len()"}),
            "Found it: the length is off by one. Fixing.",
        ));
        m.push(result("t4", "edited src/auth/parser.rs"));
        m.push(call("t5", "read_file", json!({"path": "src/auth/parser.rs"}), "Reading the file again to check the fix."));
        m.push(result("t5", PARSER_V2));
        m.push(json!({"role": "assistant", "content": "The fix is in. The trailing space no longer shifts the end of the token."}));
        m.push(json!({"role": "user", "content": "thanks, now add a regression test for the trailing space case"}));
    }
    json!({"model": "demo-model", "system": "You are a careful coding agent.", "messages": m})
}

fn ingest(mem: &mut Mem, session: &str, b: &Value) -> Result<(), String> {
    let bytes = b.to_string();
    let n = normalize(Provider::Anthropic, bytes.as_bytes())?;
    mem.ingest(session, Provider::Anthropic, n.model.as_deref(), &n.msgs);
    Ok(())
}

/// Create the demo if it is not there yet. Returns whether anything was created.
pub fn seed(mem: &mut Mem) -> Result<bool, String> {
    if mem.session(DEMO).is_some() {
        return Ok(false);
    }
    for turn in 1..=3 {
        ingest(mem, DEMO, &body(turn))?;
    }
    let sub = |text: &str| json!({"model": "demo-model", "system": "You are a research helper.", "messages": [{"role": "user", "content": text}]});
    ingest(mem, SEARCH, &sub(&format!("Find every caller of parse_token and list them. {}", "context ".repeat(260))))?;
    ingest(mem, GREP, &sub("grep -rn parse_token src/"))?;
    ingest(mem, TESTS, &sub(&format!("Write regression tests for the trailing space case. {}", "details ".repeat(110))))?;
    mem.link_session(SEARCH, Some(DEMO), Some("researcher"));
    mem.link_session(GREP, Some(SEARCH), Some("grep"));
    mem.link_session(TESTS, Some(DEMO), Some("tests"));

    // One thing the user wants remembered, so the knowledge tab has something of its own in it.
    let eid = mem.id();
    mem.entities.push(EntRec {
        e: Entity { id: eid.clone(), session_id: DEMO.into(), kind: EntityKind::Note, name: "auth ticket".into(), note: Some("the open bug".into()), source: "user".into() },
        deleted: false,
    });
    let fid = mem.id();
    mem.facts.push(FactRec {
        f: Fact {
            id: fid.clone(),
            session_id: DEMO.into(),
            subject_id: eid,
            predicate: "note".into(),
            object_id: None,
            text: "the trailing space bug is ticket AUTH-4417".into(),
            source: "user".into(),
            node_id: None,
            inject: true,
        },
        key: format!("user:{fid}"),
        deleted: false,
    });
    mem.touch(Some(DEMO));
    Ok(true)
}

pub fn remove(mem: &mut Mem) {
    for s in ALL {
        mem.delete_session(s);
    }
}

pub struct Replayed {
    pub budget_tokens: i64,
    pub asked_tokens: u32,
    pub sent_tokens: u32,
    pub messages_before: usize,
    pub messages_after: usize,
    pub dropped: usize,
    pub summarized: usize,
}

/// Run one more request of the demo through Enforce under a tight budget, without any model.
pub fn replay(mem: &mut Mem, budget: i64) -> Result<Replayed, String> {
    let budget = budget.clamp(200, 200_000);
    seed(mem)?;
    if let Some(s) = mem.session_mut(DEMO) {
        s.mode = "Enforce".into();
        s.budget_tokens = budget;
        s.edited_at = crate::mem::now_ms();
    }
    let mut b = body(3);
    let n = mem.turn_count(DEMO);
    if let Some(m) = b["messages"].as_array_mut() {
        m.push(json!({"role": "assistant", "content": "On it."}));
        m.push(json!({"role": "user", "content": format!("Also double-check the error wording. (sample request {n})")}));
    }
    let before = b["messages"].as_array().map(Vec::len).unwrap_or(0);
    let done = enforce(mem, Provider::Anthropic, DEMO, b.to_string().as_bytes())?;
    let after = done.body.as_ref().and_then(|v| v["messages"].as_array().map(Vec::len)).unwrap_or(before);
    Ok(Replayed {
        budget_tokens: budget,
        asked_tokens: done.original_tokens,
        sent_tokens: done.sent_tokens,
        messages_before: before,
        messages_after: after,
        dropped: done.dropped,
        summarized: done.summarized,
    })
}
