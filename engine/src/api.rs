//! The same HTTP-style API Loom's server exposes, answered from memory. A request is
//! `(method, path, body)`; the answer is `(status, body text)`.

use loom_core::{
    knowledge::render_memory,
    learn::{learn, LearnConfig, Sample},
    matching::{count_tokens, message_overhead},
    model::{Action, EntityKind, NodeKind, Provider},
    policy::{self, Matcher, PolicyRule, Weights},
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    mem::{now_ms, Choice, EntRec, Entity, Fact, FactRec, Mem},
    tutorial,
};

pub type Resp = (u16, String);

const MAX_NAME: usize = 200;
const MAX_PREDICATE: usize = 60;
const MAX_TEXT: usize = 2000;
const MAX_OVERRIDE: usize = 100_000;

fn ok<T: serde::Serialize>(v: &T) -> Resp {
    (200, serde_json::to_string(v).unwrap_or_else(|_| "null".into()))
}
fn created<T: serde::Serialize>(v: &T) -> Resp {
    (201, serde_json::to_string(v).unwrap_or_else(|_| "null".into()))
}
fn no_content() -> Resp {
    (204, String::new())
}
fn bad(msg: &str) -> Resp {
    (400, msg.to_string())
}
fn not_found(what: &str) -> Resp {
    (404, format!("unknown {what}"))
}
fn conflict(msg: String) -> Resp {
    (409, msg)
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn json_body(body: &str) -> Result<Value, Resp> {
    if body.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(body).map_err(|e| (422, format!("invalid JSON: {e}")))
}

/// `Some(None)` when the key is present and null, `None` when absent (the server's "double option").
fn opt<'a>(v: &'a Value, key: &str) -> Option<Option<&'a Value>> {
    v.get(key).map(|x| if x.is_null() { None } else { Some(x) })
}

fn opt_string(v: &Value, key: &str) -> Result<Option<Option<String>>, Resp> {
    match opt(v, key) {
        None => Ok(None),
        Some(None) => Ok(Some(None)),
        Some(Some(x)) => x.as_str().map(|s| Some(Some(s.to_string()))).ok_or_else(|| (422, format!("{key} must be text"))),
    }
}

fn parse_kind(v: &Value) -> Result<EntityKind, Resp> {
    v.as_str().and_then(EntityKind::parse).ok_or_else(|| (422, "unknown entity kind".to_string()))
}

// ---------------------------------------------------------------------- the router

pub fn handle(mem: &mut Mem, method: &str, full_path: &str, body: &str) -> Resp {
    let (path, query) = full_path.split_once('?').unwrap_or((full_path, ""));
    let seg: Vec<String> = path.trim_matches('/').split('/').map(decode).collect();
    let s: Vec<&str> = seg.iter().map(String::as_str).collect();
    let b = match json_body(body) {
        Ok(b) => b,
        Err(e) => return e,
    };
    let q = |k: &str| -> Option<String> {
        query.split('&').filter_map(|p| p.split_once('=')).find(|(a, _)| *a == k).map(|(_, v)| decode(v))
    };

    match (method, s.as_slice()) {
        ("GET", ["api", "sessions"]) => sessions(mem),
        ("POST", ["api", "sessions"]) => create_session(mem, &b),
        ("GET", ["api", "sessions", id, "nodes"]) => nodes(mem, id),
        ("GET", ["api", "sessions", id, "graph"]) => graph(mem, id),
        ("GET", ["api", "sessions", id, "turns"]) => turns(mem, id),
        ("GET", ["api", "sessions", id, "family"]) => family(mem, id),
        ("GET", ["api", "sessions", id, "plan"]) => plan(mem, id),
        ("GET", ["api", "sessions", id, "diff", a, c]) => diff(mem, id, a, c),
        ("PUT", ["api", "sessions", id]) => update_session(mem, id, &b),
        ("POST", ["api", "sessions", id, "match"]) => match_rule(mem, id, &b),
        ("GET", ["api", "sessions", id, "knowledge"]) => knowledge(mem, id),
        ("POST", ["api", "sessions", id, "knowledge", "entities"]) => create_entity(mem, id, &b),
        ("POST", ["api", "sessions", id, "knowledge", "facts"]) => create_fact(mem, id, &b),
        ("PATCH", ["api", "knowledge", "entities", id]) => update_entity(mem, id, &b),
        ("DELETE", ["api", "knowledge", "entities", id]) => delete_entity(mem, id),
        ("PATCH", ["api", "knowledge", "facts", id]) => update_fact(mem, id, &b),
        ("DELETE", ["api", "knowledge", "facts", id]) => delete_fact(mem, id),
        ("PATCH", ["api", "nodes", id]) => patch_node(mem, id, &b),
        ("GET", ["api", "nodes", id]) => node_detail(mem, id),
        ("POST", ["api", "nodes", id, "restore"]) => restore_node(mem, id),
        ("PUT", ["api", "nodes", id, "content"]) => set_content(mem, id, &b),
        ("DELETE", ["api", "nodes", id, "content"]) => clear_content(mem, id),
        ("GET", ["api", "rules"]) => list_rules(mem, q("session").as_deref()),
        ("POST", ["api", "rules"]) => {
            let id = mem.id();
            save_rule(mem, id, &b, true)
        }
        ("PUT", ["api", "rules", id]) => save_rule(mem, id.to_string(), &b, false),
        ("DELETE", ["api", "rules", id]) => delete_rule(mem, id),
        ("GET", ["api", "learning"]) => learning(mem),
        ("DELETE", ["api", "learning"]) => {
            mem.choices.clear();
            no_content()
        }
        ("POST", ["api", "learning", "apply"]) => apply_learning(mem, &b),
        ("DELETE", ["api", "learning", "default"]) => {
            mem.default_weights = None;
            notify_all(mem);
            no_content()
        }
        ("POST", ["api", "tutorial", "demo"]) => tutorial_create(mem),
        ("DELETE", ["api", "tutorial", "demo"]) => {
            tutorial::remove(mem);
            no_content()
        }
        ("POST", ["api", "tutorial", "demo", "replay"]) => tutorial_replay(mem, &b),
        _ => (404, "not found".into()),
    }
}

fn notify_all(mem: &mut Mem) {
    let ids: Vec<String> = mem.sessions.iter().map(|s| s.id.clone()).collect();
    for id in ids {
        mem.notify(&id, "plan_updated");
    }
}

fn changed(mem: &mut Mem, session: &str, plan_too: bool) {
    mem.notify(session, "knowledge_updated");
    if plan_too {
        mem.notify(session, "plan_updated");
    }
}

// ---------------------------------------------------------------------- sessions and context

fn sessions(mem: &Mem) -> Resp {
    let mut rows: Vec<Value> = Vec::new();
    let mut ordered: Vec<&crate::mem::SessionRec> = mem.sessions.iter().collect();
    ordered.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    for s in ordered {
        let saved: i64 = mem.turns.iter().filter(|t| t.session_id == s.id).map(|t| t.original_tokens - t.sent_tokens).sum();
        rows.push(json!({
            "id": s.id, "name": s.name, "provider": s.provider, "model": s.model, "mode": s.mode,
            "budget_tokens": s.budget_tokens,
            "turns": mem.turn_count(&s.id), "nodes": mem.nodes_of(&s.id).len(), "saved_tokens": saved,
            "created_at": s.created_at, "parent_id": s.parent_id, "agent": s.agent,
        }));
    }
    ok(&rows)
}

// Responses are built from typed structs, never `json!`: that would widen f32 numbers to f64 and
// print them with extra digits, unlike Loom's server.
#[derive(serde::Serialize)]
struct NodeView {
    #[serde(flatten)]
    node: loom_core::model::Node,
    preview: String,
}

fn node_view(rec: &crate::mem::NodeRec) -> NodeView {
    let mut n = rec.node.clone();
    n.edited = rec.override_text.is_some();
    let preview: String = n.content.chars().take(200).collect();
    n.content.clear();
    NodeView { node: n, preview }
}

fn nodes(mem: &Mem, id: &str) -> Resp {
    let v: Vec<NodeView> = mem.nodes_of(id).into_iter().map(node_view).collect();
    ok(&v)
}

fn graph(mem: &Mem, id: &str) -> Resp {
    #[derive(serde::Serialize)]
    struct Graph {
        nodes: Vec<NodeView>,
        edges: Vec<loom_core::graph::Edge>,
    }
    ok(&Graph { nodes: mem.nodes_of(id).into_iter().map(node_view).collect(), edges: mem.edges_of(id) })
}

fn turns(mem: &Mem, id: &str) -> Resp {
    let mut rows: Vec<&crate::mem::TurnRec> = mem.turns.iter().filter(|t| t.session_id == id).collect();
    rows.sort_by_key(|t| t.idx);
    let v: Vec<Value> = rows
        .iter()
        .map(|t| json!({"idx": t.idx, "request_tokens": t.request_tokens, "sent_tokens": t.sent_tokens, "rewritten": t.rewritten, "created_at": t.created_at, "nodes": t.sent_node_ids.len()}))
        .collect();
    ok(&v)
}

fn diff(mem: &Mem, id: &str, a: &str, b: &str) -> Resp {
    let (Ok(a), Ok(b)) = (a.parse::<i64>(), b.parse::<i64>()) else { return bad("invalid turn number") };
    let find = |i: i64| mem.turns.iter().find(|t| t.session_id == id && t.idx == i).map(|t| t.sent_node_ids.clone());
    let (Some(ia), Some(ib)) = (find(a), find(b)) else { return not_found("turn") };
    let (sa, sb): (std::collections::HashSet<_>, std::collections::HashSet<_>) = (ia.iter().collect(), ib.iter().collect());
    ok(&json!({
        "added": ib.iter().filter(|i| !sa.contains(i)).collect::<Vec<_>>(),
        "removed": ia.iter().filter(|i| !sb.contains(i)).collect::<Vec<_>>(),
    }))
}

fn family(mem: &Mem, id: &str) -> Resp {
    if mem.session(id).is_none() {
        return not_found("session");
    }
    let mut all: Vec<&crate::mem::SessionRec> = mem.sessions.iter().collect();
    all.sort_by_key(|s| s.created_at);
    let links: Vec<(String, Option<String>)> = all.iter().map(|s| (s.id.clone(), s.parent_id.clone())).collect();
    let tree = loom_core::agents::family(&links, id);
    let latest = |sid: &str| -> (i64, i64) {
        mem.turns
            .iter()
            .filter(|t| t.session_id == sid)
            .max_by_key(|t| t.idx)
            .map(|t| (t.request_tokens, t.sent_tokens))
            .unwrap_or((0, 0))
    };
    let (mut tt, mut tr, mut ts, mut tsv) = (0i64, 0i64, 0i64, 0i64);
    let mut members = Vec::new();
    for m in &tree {
        let Some(s) = mem.session(&m.id) else { continue };
        let (req, sent) = latest(&s.id);
        let turns = mem.turn_count(&s.id) as i64;
        let saved: i64 = mem.turns.iter().filter(|t| t.session_id == s.id).map(|t| t.original_tokens - t.sent_tokens).sum();
        tt += turns;
        tr += req;
        ts += sent;
        tsv += saved;
        members.push(json!({
            "id": s.id, "name": s.name, "parent_id": m.parent, "agent": s.agent, "depth": m.depth,
            "model": s.model, "mode": s.mode, "turns": turns, "nodes": mem.nodes_of(&s.id).len(),
            "request_tokens": req, "sent_tokens": sent, "saved_tokens": saved,
        }));
    }
    let root = members.first().and_then(|m| m["id"].as_str()).unwrap_or(id).to_string();
    ok(&json!({"root": root, "members": members, "totals": {
        "sessions": members.len(), "turns": tt, "request_tokens": tr, "sent_tokens": ts, "saved_tokens": tsv}}))
}

fn plan(mem: &Mem, id: &str) -> Resp {
    let (Some(data), Some(s)) = (mem.policy_data(id), mem.session(id)) else { return not_found("session") };
    let p = policy::plan(&data.input);
    #[derive(serde::Serialize)]
    struct PlanResponse<'a> {
        plan: &'a policy::Plan,
        mode: &'a str,
        budget_tokens: u32,
        budget_is_default: bool,
        notes_tokens: u32,
        weights: &'a Weights,
        pending_changes: bool,
        summarizer: Option<()>,
    }
    ok(&PlanResponse {
        plan: &p,
        mode: &s.mode,
        budget_tokens: data.input.budget,
        budget_is_default: s.budget_tokens <= 0,
        notes_tokens: data.memory_tokens,
        weights: &data.input.weights,
        pending_changes: mem.pending_changes(id),
        summarizer: None,
    })
}

/// Budget, mode and weights from a settings request.
type Update = (Option<i64>, Option<String>, Option<Weights>);

fn check_update(b: &Value) -> Result<Update, Resp> {
    let mode = b.get("mode").and_then(Value::as_str).map(str::to_string);
    if let Some(m) = &mode {
        if !["Observe", "Suggest", "Enforce"].contains(&m.as_str()) {
            return Err(bad("mode must be Observe, Suggest or Enforce"));
        }
    }
    let budget = b.get("budget_tokens").and_then(Value::as_i64);
    if budget.is_some_and(|x| x < 0) {
        return Err(bad("budget_tokens must be >= 0 (0 = model default)"));
    }
    let weights = match b.get("weights") {
        Some(w) if !w.is_null() => {
            let w: Weights = serde_json::from_value(w.clone()).map_err(|e| (422, format!("invalid weights: {e}")))?;
            let nums = [w.w_imp, w.w_rec, w.w_ref, w.w_task, w.w_sup, w.tau, w.summarize_threshold];
            if nums.iter().any(|x| !x.is_finite()) || w.tau <= 0.0 {
                return Err(bad("weights must be finite numbers and tau must be > 0"));
            }
            Some(w)
        }
        _ => None,
    };
    Ok((budget, mode, weights))
}

fn apply_update(mem: &mut Mem, id: &str, u: Update) -> bool {
    let now = now_ms();
    let Some(s) = mem.session_mut(id) else { return false };
    if let Some(b) = u.0 {
        s.budget_tokens = b;
    }
    if let Some(m) = u.1 {
        s.mode = m;
    }
    if let Some(w) = u.2 {
        s.weights = Some(w);
    }
    s.edited_at = now;
    true
}

fn update_session(mem: &mut Mem, id: &str, b: &Value) -> Resp {
    let u = match check_update(b) {
        Ok(u) => u,
        Err(e) => return e,
    };
    if apply_update(mem, id, u) {
        mem.notify(id, "plan_updated");
        no_content()
    } else {
        not_found("session")
    }
}

fn create_session(mem: &mut Mem, b: &Value) -> Resp {
    let id = b.get("id").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if id.is_empty() || id.chars().count() > 200 || id.chars().any(char::is_control) {
        return bad("id must be 1 to 200 characters, without control characters");
    }
    let u = match check_update(b) {
        Ok(u) => u,
        Err(e) => return e,
    };
    let clean = |k: &str| b.get(k).and_then(Value::as_str).map(str::trim).filter(|x| !x.is_empty()).map(str::to_string);
    let (parent, agent) = (clean("parent"), clean("agent"));
    if parent.as_deref().is_some_and(|p| p.chars().count() > 200 || p.chars().any(char::is_control)) {
        return bad("parent must be 1 to 200 characters, without control characters");
    }
    if agent.as_deref().is_some_and(|a| a.chars().count() > 80 || a.chars().any(char::is_control)) {
        return bad("agent must be 1 to 80 characters, without control characters");
    }
    let is_new = mem.ensure_session(&id);
    if (parent.is_some() || agent.is_some()) && !mem.link_session(&id, parent.as_deref(), agent.as_deref()) {
        return conflict("that parent would make a loop or a tree that is too deep".into());
    }
    apply_update(mem, &id, u);
    mem.notify(&id, "plan_updated");
    let body = json!({"id": id, "created": is_new});
    if is_new { created(&body) } else { ok(&body) }
}

// ---------------------------------------------------------------------- node edits

fn choice_of(pinned: Option<bool>, action: &Option<Option<Action>>) -> Option<Choice> {
    if pinned == Some(true) {
        return Some(Choice::Pin);
    }
    match action {
        Some(Some(Action::Keep)) => Some(Choice::Keep),
        Some(Some(Action::Summarize)) => Some(Choice::Summarize),
        Some(Some(Action::Drop)) => Some(Choice::Drop),
        _ => None,
    }
}

fn patch_node(mem: &mut Mem, id: &str, b: &Value) -> Resp {
    let importance = match b.get("importance") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => Some(x as f32),
            _ => return bad("importance must be a number between 0 and 1"),
        },
    };
    let pinned = b.get("pinned").and_then(Value::as_bool);
    let action: Option<Option<Action>> = match opt(b, "user_action") {
        None => None,
        Some(None) => Some(None),
        Some(Some(v)) => match v.as_str().and_then(Action::parse) {
            Some(a) => Some(Some(a)),
            None => return (422, "unknown action".into()),
        },
    };
    let choice = choice_of(pinned, &action);
    let before = choice.and_then(|_| mem.choice_context(id));
    match mem.patch_node(id, importance, pinned, action) {
        Some(session) => {
            if let (Some(c), Some((_, f))) = (choice, before.filter(|_| !tutorial::is_tutorial(&session))) {
                mem.record_choice(id, c, f);
            }
            mem.notify(&session, "plan_updated");
            no_content()
        }
        None => not_found("node"),
    }
}

fn restore_node(mem: &mut Mem, id: &str) -> Resp {
    let before = mem.choice_context(id);
    match mem.patch_node(id, None, None, Some(Some(Action::Keep))) {
        Some(session) => {
            if let Some((_, f)) = before.filter(|_| !tutorial::is_tutorial(&session)) {
                mem.record_choice(id, Choice::Restore, f);
            }
            mem.notify(&session, "plan_updated");
            no_content()
        }
        None => not_found("node"),
    }
}

fn node_detail(mem: &Mem, id: &str) -> Resp {
    let Some(rec) = mem.nodes.iter().find(|n| n.node.id == id) else { return not_found("node") };
    let mut n = rec.node.clone();
    n.edited = rec.override_text.is_some();
    #[derive(serde::Serialize)]
    struct NodeDetail {
        #[serde(flatten)]
        node: loom_core::model::Node,
        #[serde(rename = "override")]
        override_text: Option<String>,
    }
    ok(&NodeDetail { node: n, override_text: rec.override_text.clone() })
}

fn set_content(mem: &mut Mem, id: &str, b: &Value) -> Resp {
    let text = b.get("text").and_then(Value::as_str).unwrap_or("").to_string();
    if text.trim().is_empty() {
        return bad("the text cannot be empty (use Drop to remove a node)");
    }
    if text.len() > MAX_OVERRIDE {
        return bad(&format!("the text is longer than {MAX_OVERRIDE} bytes"));
    }
    let Some(rec) = mem.nodes.iter_mut().find(|n| n.node.id == id) else { return not_found("node") };
    if matches!(rec.node.kind, NodeKind::System | NodeKind::ToolCall | NodeKind::Summary) || rec.node.locked {
        return bad(&format!("{} nodes cannot be edited (their exact form matters to the provider)", rec.node.kind.as_str()));
    }
    rec.override_text = Some(text);
    rec.node.edited = true;
    let session = rec.node.session_id.clone();
    mem.touch(Some(&session));
    changed(mem, &session, true);
    no_content()
}

fn clear_content(mem: &mut Mem, id: &str) -> Resp {
    let Some(rec) = mem.nodes.iter_mut().find(|n| n.node.id == id) else { return not_found("node") };
    rec.override_text = None;
    rec.node.edited = false;
    let session = rec.node.session_id.clone();
    mem.touch(Some(&session));
    changed(mem, &session, true);
    no_content()
}

// ---------------------------------------------------------------------- rules

fn list_rules(mem: &Mem, session: Option<&str>) -> Resp {
    ok(&mem.rules_for(session))
}

fn save_rule(mem: &mut Mem, id: String, b: &Value, is_new: bool) -> Resp {
    #[derive(Deserialize)]
    struct Body {
        session_id: Option<String>,
        matcher: Matcher,
        action: Action,
        #[serde(default)]
        priority: i32,
    }
    let body: Body = match serde_json::from_value(b.clone()) {
        Ok(x) => x,
        Err(e) => return (422, format!("invalid rule: {e}")),
    };
    if body.matcher.is_empty() {
        return bad("a rule needs at least one condition (kind, source_glob, min_tokens, older_than_turns)");
    }
    let _ = is_new;
    let rule = PolicyRule { id: id.clone(), session_id: body.session_id, matcher: body.matcher, action: body.action, priority: body.priority };
    match mem.rules.iter_mut().find(|r| r.id == id) {
        Some(r) => *r = rule.clone(),
        None => mem.rules.push(rule.clone()),
    }
    mem.touch(rule.session_id.as_deref());
    match &rule.session_id {
        Some(s) => mem.notify(s, "plan_updated"),
        None => notify_all(mem),
    }
    ok(&rule)
}

fn delete_rule(mem: &mut Mem, id: &str) -> Resp {
    let Some(pos) = mem.rules.iter().position(|r| r.id == id) else { return not_found("rule") };
    let scope = mem.rules.remove(pos).session_id;
    mem.touch(scope.as_deref());
    notify_all(mem);
    no_content()
}

fn match_rule(mem: &Mem, id: &str, b: &Value) -> Resp {
    let m: Matcher = match serde_json::from_value(b.clone()) {
        Ok(m) => m,
        Err(e) => return (422, format!("invalid matcher: {e}")),
    };
    match mem.matches_rule(id, &m) {
        Some((count, tokens, ids)) => ok(&json!({"count": count, "tokens": tokens, "ids": ids})),
        None => not_found("session"),
    }
}

// ---------------------------------------------------------------------- knowledge graph

fn clean(s: &str, max: usize, what: &str) -> Result<String, Resp> {
    let t = s.trim();
    if t.is_empty() {
        return Err(bad(&format!("{what} cannot be empty")));
    }
    if t.chars().count() > max {
        return Err(bad(&format!("{what} is longer than {max} characters")));
    }
    Ok(t.to_string())
}

fn clean_text(s: &str) -> Result<String, Resp> {
    let t = s.trim();
    if t.chars().count() > MAX_TEXT {
        return Err(bad(&format!("text is longer than {MAX_TEXT} characters")));
    }
    Ok(t.to_string())
}

fn knowledge(mem: &Mem, id: &str) -> Resp {
    let Some(s) = mem.session(id) else { return not_found("session") };
    let provider = s.provider.as_deref().and_then(Provider::parse).unwrap_or(Provider::Anthropic);
    let entities: Vec<&Entity> = mem.entities.iter().filter(|e| e.e.session_id == id && !e.deleted).map(|e| &e.e).collect();
    let facts: Vec<&Fact> = mem
        .facts
        .iter()
        .filter(|f| f.f.session_id == id && !f.deleted)
        .filter(|f| mem.entities.iter().any(|e| e.e.id == f.f.subject_id && !e.deleted))
        .filter(|f| match &f.f.object_id {
            Some(o) => mem.entities.iter().any(|e| &e.e.id == o && !e.deleted),
            None => true,
        })
        .map(|f| &f.f)
        .collect();
    let injected = mem.injected_facts(id);
    let memory = render_memory(&injected)
        .map(|text| json!({"tokens": count_tokens(&text) + message_overhead(provider), "text": text, "facts": injected.len()}));
    let edited: Vec<&str> = mem.nodes.iter().filter(|n| n.node.session_id == id && n.override_text.is_some()).map(|n| n.node.id.as_str()).collect();
    ok(&json!({"entities": entities, "facts": facts, "memory": memory, "edited_nodes": edited}))
}

fn create_entity(mem: &mut Mem, session: &str, b: &Value) -> Resp {
    let kind = match b.get("kind").map(parse_kind) {
        Some(Ok(k)) => k,
        Some(Err(e)) => return e,
        None => return (422, "missing field `kind`".into()),
    };
    let name = match clean(b.get("name").and_then(Value::as_str).unwrap_or(""), MAX_NAME, "name") {
        Ok(n) => n,
        Err(e) => return e,
    };
    let note = match b.get("note").and_then(Value::as_str).map(clean_text).transpose() {
        Ok(n) => n.filter(|n| !n.is_empty()),
        Err(e) => return e,
    };
    if mem.session(session).is_none() {
        return not_found("session");
    }
    let existing = mem.entities.iter().position(|e| e.e.session_id == session && e.e.kind == kind && e.e.name == name);
    let id = match existing {
        Some(i) if !mem.entities[i].deleted => return conflict(format!("a {} named '{name}' already exists", kind.as_str())),
        Some(i) => {
            let e = &mut mem.entities[i];
            e.deleted = false;
            e.e.source = "user".into();
            e.e.note = note;
            e.e.id.clone()
        }
        None => {
            let id = mem.id();
            mem.entities.push(EntRec {
                e: Entity { id: id.clone(), session_id: session.into(), kind, name, note, source: "user".into() },
                deleted: false,
            });
            id
        }
    };
    mem.touch(Some(session));
    changed(mem, session, false);
    let e = mem.entities.iter().find(|e| e.e.id == id).map(|e| e.e.clone());
    created(&e)
}

fn update_entity(mem: &mut Mem, id: &str, b: &Value) -> Resp {
    let Some(cur) = mem.entities.iter().find(|e| e.e.id == id && !e.deleted).map(|e| e.e.clone()) else { return not_found("entity") };
    let name = match b.get("name").and_then(Value::as_str) {
        Some(n) => match clean(n, MAX_NAME, "name") {
            Ok(n) => n,
            Err(e) => return e,
        },
        None => cur.name.clone(),
    };
    let kind = match b.get("kind") {
        Some(k) => match parse_kind(k) {
            Ok(k) => k,
            Err(e) => return e,
        },
        None => cur.kind,
    };
    let note = match opt_string(b, "note") {
        Ok(None) => cur.note.clone(),
        Ok(Some(None)) => None,
        Ok(Some(Some(n))) => match clean_text(&n) {
            Ok(n) => Some(n).filter(|n| !n.is_empty()),
            Err(e) => return e,
        },
        Err(e) => return e,
    };
    if (name.as_str(), kind) != (cur.name.as_str(), cur.kind)
        && mem.entities.iter().any(|e| e.e.session_id == cur.session_id && e.e.kind == kind && e.e.name == name && e.e.id != id)
    {
        return conflict(format!("a {} named '{name}' already exists", kind.as_str()));
    }
    if let Some(e) = mem.entities.iter_mut().find(|e| e.e.id == id) {
        e.e.name = name;
        e.e.kind = kind;
        e.e.note = note;
        e.e.source = "user".into();
    }
    mem.touch(Some(&cur.session_id));
    changed(mem, &cur.session_id, true);
    ok(&mem.entities.iter().find(|e| e.e.id == id).map(|e| e.e.clone()))
}

fn delete_entity(mem: &mut Mem, id: &str) -> Resp {
    let Some(session) = mem.entities.iter().find(|e| e.e.id == id && !e.deleted).map(|e| e.e.session_id.clone()) else {
        return not_found("entity");
    };
    if let Some(e) = mem.entities.iter_mut().find(|e| e.e.id == id) {
        e.deleted = true;
    }
    for f in &mut mem.facts {
        if f.f.subject_id == id || f.f.object_id.as_deref() == Some(id) {
            f.deleted = true;
        }
    }
    mem.touch(Some(&session));
    changed(mem, &session, true);
    no_content()
}

fn check_entity(mem: &Mem, session: &str, id: &str) -> Result<(), Resp> {
    let e = mem.entities.iter().find(|e| e.e.id == id && !e.deleted).ok_or_else(|| not_found("entity"))?;
    if e.e.session_id != session {
        return Err(bad("that entity belongs to another session"));
    }
    Ok(())
}

fn create_fact(mem: &mut Mem, session: &str, b: &Value) -> Resp {
    let Some(subject) = b.get("subject_id").and_then(Value::as_str) else { return (422, "missing field `subject_id`".into()) };
    let predicate = match clean(b.get("predicate").and_then(Value::as_str).unwrap_or(""), MAX_PREDICATE, "predicate") {
        Ok(p) => p,
        Err(e) => return e,
    };
    let text = match clean_text(b.get("text").and_then(Value::as_str).unwrap_or("")) {
        Ok(t) => t,
        Err(e) => return e,
    };
    let object = b.get("object_id").and_then(Value::as_str).map(str::to_string);
    let inject = b.get("inject").and_then(Value::as_bool).unwrap_or(false);
    if let Err(e) = check_entity(mem, session, subject) {
        return e;
    }
    if let Some(o) = &object {
        if let Err(e) = check_entity(mem, session, o) {
            return e;
        }
    }
    let id = mem.id();
    let fact = Fact { id: id.clone(), session_id: session.into(), subject_id: subject.into(), predicate, object_id: object, text, source: "user".into(), node_id: None, inject };
    mem.facts.push(FactRec { f: fact.clone(), key: format!("user:{id}"), deleted: false });
    mem.touch(Some(session));
    changed(mem, session, fact.inject);
    created(&fact)
}

fn update_fact(mem: &mut Mem, id: &str, b: &Value) -> Resp {
    let Some(cur) = mem.facts.iter().find(|f| f.f.id == id && !f.deleted).map(|f| f.f.clone()) else { return not_found("fact") };
    let predicate = match b.get("predicate").and_then(Value::as_str) {
        Some(x) => match clean(x, MAX_PREDICATE, "predicate") {
            Ok(x) => x,
            Err(e) => return e,
        },
        None => cur.predicate.clone(),
    };
    let text = match b.get("text").and_then(Value::as_str) {
        Some(x) => match clean_text(x) {
            Ok(x) => x,
            Err(e) => return e,
        },
        None => cur.text.clone(),
    };
    let subject = b.get("subject_id").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| cur.subject_id.clone());
    let object = match opt_string(b, "object_id") {
        Ok(None) => cur.object_id.clone(),
        Ok(Some(o)) => o,
        Err(e) => return e,
    };
    if let Err(e) = check_entity(mem, &cur.session_id, &subject) {
        return e;
    }
    if let Some(o) = &object {
        if let Err(e) = check_entity(mem, &cur.session_id, o) {
            return e;
        }
    }
    let inject = b.get("inject").and_then(Value::as_bool).unwrap_or(cur.inject);
    let edited = predicate != cur.predicate || text != cur.text || subject != cur.subject_id || object != cur.object_id;
    if let Some(f) = mem.facts.iter_mut().find(|f| f.f.id == id) {
        f.f.predicate = predicate;
        f.f.text = text;
        f.f.subject_id = subject;
        f.f.object_id = object;
        f.f.inject = inject;
        if edited {
            f.f.source = "user".into();
        }
    }
    mem.touch(Some(&cur.session_id));
    changed(mem, &cur.session_id, true);
    ok(&mem.facts.iter().find(|f| f.f.id == id).map(|f| f.f.clone()))
}

fn delete_fact(mem: &mut Mem, id: &str) -> Resp {
    let Some(cur) = mem.facts.iter().find(|f| f.f.id == id && !f.deleted).map(|f| f.f.clone()) else { return not_found("fact") };
    if cur.source == "user" {
        mem.facts.retain(|f| f.f.id != id);
    } else if let Some(f) = mem.facts.iter_mut().find(|f| f.f.id == id) {
        f.deleted = true;
        f.f.inject = false;
    }
    mem.touch(Some(&cur.session_id));
    changed(mem, &cur.session_id, true);
    no_content()
}

// ---------------------------------------------------------------------- learning

fn samples(mem: &Mem) -> Vec<Sample> {
    let mut c: Vec<&crate::mem::ChoiceRec> = mem.choices.iter().collect();
    c.sort_by_key(|c| (c.created_at, c.seq));
    c.iter().map(|c| Sample { keep: c.keep, features: c.features }).collect()
}

fn learning(mem: &Mem) -> Resp {
    let total = mem.choices.len() as i64;
    let keep = mem.choices.iter().filter(|c| c.keep).count() as i64;
    let current = mem.default_weights.clone().unwrap_or_default();
    let learned = learn(&samples(mem), &current, &LearnConfig::default());
    #[derive(serde::Serialize)]
    struct Counts {
        total: i64,
        keep: i64,
        reduce: i64,
    }
    #[derive(serde::Serialize)]
    struct Overview<'a> {
        counts: Counts,
        current: &'a Weights,
        current_is_learned: bool,
        learned: &'a loom_core::learn::Learned,
    }
    ok(&Overview { counts: Counts { total, keep, reduce: total - keep }, current: &current, current_is_learned: mem.default_weights.is_some(), learned: &learned })
}

fn apply_learning(mem: &mut Mem, b: &Value) -> Resp {
    let current = mem.default_weights.clone().unwrap_or_default();
    let learned = learn(&samples(mem), &current, &LearnConfig::default());
    #[derive(serde::Serialize)]
    struct Applied<'a> {
        applied: bool,
        reason: &'a str,
        weights: &'a Weights,
    }
    if !learned.changed {
        return ok(&Applied { applied: false, reason: &learned.reason, weights: &current });
    }
    let weights = learned.weights.clone();
    match b.get("session").and_then(Value::as_str) {
        Some(id) => {
            if !apply_update(mem, id, (None, None, Some(weights.clone()))) {
                return (404, "loom: unknown session".into());
            }
            mem.notify(id, "plan_updated");
        }
        None => {
            mem.default_weights = Some(weights.clone());
            notify_all(mem);
        }
    }
    ok(&Applied { applied: true, reason: &learned.reason, weights: &weights })
}

// ---------------------------------------------------------------------- tutorial

fn tutorial_create(mem: &mut Mem) -> Resp {
    match tutorial::seed(mem) {
        Ok(created) => {
            for s in tutorial::ALL {
                mem.notify(s, "plan_updated");
            }
            ok(&json!({"session": tutorial::DEMO, "created": created}))
        }
        Err(e) => (500, format!("loom: could not create the demo ({e})")),
    }
}

fn tutorial_replay(mem: &mut Mem, b: &Value) -> Resp {
    let budget = b.get("budget_tokens").and_then(Value::as_i64).unwrap_or(600);
    match tutorial::replay(mem, budget) {
        Ok(r) => {
            mem.notify(tutorial::DEMO, "plan_updated");
            ok(&json!({
                "mode": "Enforce", "budget_tokens": r.budget_tokens, "asked_tokens": r.asked_tokens,
                "sent_tokens": r.sent_tokens, "messages_before": r.messages_before,
                "messages_after": r.messages_after, "dropped": r.dropped, "summarized": r.summarized,
            }))
        }
        Err(e) => (500, format!("loom: the sample request failed ({e})")),
    }
}
