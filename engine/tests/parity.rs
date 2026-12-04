//! The guide's engine must answer exactly as Loom does. Each scenario runs the same calls against
//! Loom's real server (SQLite) and against the in-memory engine, then compares every response once
//! ids and timestamps are made comparable.

use std::{collections::HashMap, sync::Arc};

use axum::{body::Bytes, routing::post, Router};
use loom_guide_engine::{api, mem::Mem};
use loom_server::gateway;
use serde_json::{json, Value};

async fn serve(app: Router) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

enum Side {
    Real { base: String, c: reqwest::Client },
    Mem(Box<Mem>),
}

impl Side {
    async fn real() -> Side {
        async fn ok(_b: Bytes) -> &'static str {
            r#"{"id":"m","type":"message","role":"assistant","model":"x","content":[{"type":"text","text":"ok"}],"usage":{"input_tokens":1,"output_tokens":1}}"#
        }
        let up = serve(Router::new().fallback(post(ok))).await;
        let store = Arc::new(loom_store::Store::open(":memory:").await.unwrap());
        let base = serve(gateway::router(Arc::new(gateway::State::new(up.clone(), up).with_store(store)))).await;
        Side::Real { base, c: reqwest::Client::new() }
    }

    async fn call(&mut self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        match self {
            Side::Real { base, c } => {
                let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
                let mut r = c.request(m, format!("{base}{path}"));
                if let Some(b) = &body {
                    r = r.json(b);
                }
                let resp = r.send().await.unwrap();
                let status = resp.status().as_u16();
                let text = resp.text().await.unwrap();
                (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
            }
            Side::Mem(m) => {
                let (status, text) = api::handle(m, method, path, &body.map(|b| b.to_string()).unwrap_or_default());
                (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
            }
        }
    }

    /// An agent's request, recorded in Observe mode (the model is a stub, so only Loom's record matters).
    async fn send(&mut self, session: &str, body: Value) {
        match self {
            Side::Real { base, c } => {
                let t: Value = c.get(format!("{base}/api/sessions/{session}/turns")).send().await.unwrap().json().await.unwrap_or(Value::Null);
                let before = t.as_array().map(Vec::len).unwrap_or(0);
                let r = c
                    .post(format!("{base}/v1/messages"))
                    .header("x-loom-session", session)
                    .header("x-api-key", "k")
                    .header("anthropic-version", "2023-06-01")
                    .json(&body)
                    .send()
                    .await
                    .unwrap();
                assert!(r.status().is_success(), "{}", r.status());
                // Recording happens beside forwarding; wait until the new turn is in.
                let turns = |c: reqwest::Client, url: String| async move {
                    let t: Value = c.get(url).send().await.unwrap().json().await.unwrap();
                    t.as_array().map(Vec::len).unwrap_or(0)
                };
                let url = format!("{base}/api/sessions/{session}/turns");
                for _ in 0..100 {
                    if turns(c.clone(), url.clone()).await > before {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            Side::Mem(m) => {
                let n = loom_core::normalize::normalize(loom_core::model::Provider::Anthropic, body.to_string().as_bytes()).unwrap();
                m.ingest(session, loom_core::model::Provider::Anthropic, n.model.as_deref(), &n.msgs);
            }
        }
    }
}

/// Make a response comparable: ids become their order of first appearance, timestamps vanish.
struct Norm {
    ids: HashMap<String, usize>,
}

impl Norm {
    fn new() -> Self {
        Norm { ids: HashMap::new() }
    }
    fn is_id(s: &str) -> bool {
        s.len() == 26 && s.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
    }
    /// Number node ids by their position in any node list first, so the numbering never depends on edge order.
    fn register_nodes(&mut self, v: &Value) {
        match v {
            Value::Array(a) => {
                if a.iter().all(|x| x.get("preview").is_some()) {
                    for x in a {
                        if let Some(id) = x["id"].as_str() {
                            let n = self.ids.len();
                            self.ids.entry(id.to_string()).or_insert(n);
                        }
                    }
                }
                a.iter().for_each(|x| self.register_nodes(x));
            }
            Value::Object(o) => o.values().for_each(|x| self.register_nodes(x)),
            _ => {}
        }
    }

    fn sort_edges(v: &mut Value) {
        match v {
            Value::Array(a) => a.iter_mut().for_each(Self::sort_edges),
            Value::Object(o) => {
                if let Some(Value::Array(e)) = o.get_mut("edges") {
                    e.sort_by_key(|x| (x["from"].to_string(), x["to"].to_string(), x["kind"].to_string()));
                }
                o.values_mut().for_each(Self::sort_edges);
            }
            _ => {}
        }
    }

    fn walk(&mut self, v: &mut Value) {
        match v {
            Value::String(s) if Self::is_id(s) => {
                let n = self.ids.len();
                let i = *self.ids.entry(s.clone()).or_insert(n);
                *s = format!("#{i}");
            }
            Value::Array(a) => a.iter_mut().for_each(|x| self.walk(x)),
            Value::Object(o) => {
                for k in ["created_at", "edited_at", "pending_changes"] {
                    o.remove(k);
                }
                // Reasons quote the last characters of a random rule or node id.
                if let Some(Value::String(r)) = o.get_mut("reason") {
                    for lead in ["rule ", "by "] {
                        let mut out = String::new();
                        let mut rest = r.as_str();
                        while let Some(i) = rest.find(lead) {
                            let (head, tail) = rest.split_at(i + lead.len());
                            out.push_str(head);
                            let n = tail.bytes().take_while(|b| b.is_ascii_digit() || b.is_ascii_uppercase()).count();
                            if n == 6 {
                                out.push_str("######");
                                rest = &tail[6..];
                            } else {
                                rest = tail;
                            }
                        }
                        out.push_str(rest);
                        *r = out;
                    }
                }
                o.values_mut().for_each(|x| self.walk(x));
            }
            _ => {}
        }
    }
}

struct Run {
    side: Side,
    norm: Norm,
    log: Vec<(String, u16, Value)>,
}

impl Run {
    async fn new(side: Side) -> Run {
        Run { side, norm: Norm::new(), log: vec![] }
    }

    /// Call, log the normalized response, and return the raw one (for picking ids).
    async fn call(&mut self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, raw) = self.side.call(method, path, body).await;
        let mut v = raw.clone();
        if path == "/api/sessions" {
            if let Value::Array(a) = &mut v {
                a.sort_by(|x, y| x["id"].as_str().cmp(&y["id"].as_str()));
            }
        }
        self.norm.register_nodes(&v);
        self.norm.walk(&mut v);
        Norm::sort_edges(&mut v);
        let label_path: Vec<String> = path
            .split('/')
            .map(|seg| {
                if Norm::is_id(seg) {
                    let n = self.norm.ids.len();
                    format!("#{}", self.norm.ids.entry(seg.to_string()).or_insert(n))
                } else {
                    seg.to_string()
                }
            })
            .collect();
        self.log.push((format!("{method} {}", label_path.join("/")), status, v));
        raw
    }

    async fn node(&mut self, session: &str, text: &str) -> String {
        let nodes = self.call("GET", &format!("/api/sessions/{session}/nodes"), None).await;
        nodes
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["preview"].as_str().unwrap_or("").contains(text))
            .unwrap_or_else(|| panic!("no node containing {text}"))["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    async fn views(&mut self, session: &str) {
        let session = session.replace('/', "%2F");
        for part in ["nodes", "graph", "turns", "plan", "family", "knowledge"] {
            self.call("GET", &format!("/api/sessions/{session}/{part}"), None).await;
        }
    }
}

fn compare(a: &Run, b: &Run) {
    assert_eq!(a.log.len(), b.log.len());
    for (x, y) in a.log.iter().zip(&b.log) {
        assert_eq!(x.0, y.0);
        assert_eq!(x.1, y.1, "status differs for {}", x.0);
        assert_eq!(x.2, y.2, "response differs for {}\n real: {}\n  mem: {}", x.0, x.2, y.2);
    }
}

async fn both<F, Fut>(scenario: F)
where
    F: Fn(Run) -> Fut,
    Fut: std::future::Future<Output = Run>,
{
    let real = scenario(Run::new(Side::real().await).await).await;
    let mem = scenario(Run::new(Side::Mem(Box::new(Mem::new()))).await).await;
    compare(&real, &mem);
    assert!(real.log.len() > 5, "the scenario did nothing");
}

const T: &str = "tutorial-demo";

#[tokio::test(flavor = "multi_thread")]
async fn the_tutorial_demo_looks_the_same() {
    both(|mut r| async move {
        r.call("GET", "/api/sessions", None).await;
        r.call("POST", "/api/tutorial/demo", Some(json!({}))).await;
        r.call("POST", "/api/tutorial/demo", Some(json!({}))).await; // idempotent
        r.call("GET", "/api/sessions", None).await;
        for s in [T, "tutorial-demo/search", "tutorial-demo/search/grep", "tutorial-demo/tests"] {
            r.views(s).await;
        }
        r.call("GET", &format!("/api/sessions/{T}/diff/0/2"), None).await;
        r.call("GET", &format!("/api/sessions/{T}/diff/0/9"), None).await;
        let id = r.node(T, "BUG: off by one").await;
        r.call("GET", &format!("/api/nodes/{id}"), None).await;
        r
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn enforce_replay_trims_the_same_nodes() {
    both(|mut r| async move {
        r.call("POST", "/api/tutorial/demo/replay", Some(json!({}))).await;
        r.views(T).await;
        r.call("GET", &format!("/api/sessions/{T}/diff/2/3"), None).await;
        r.call("POST", "/api/tutorial/demo/replay", Some(json!({"budget_tokens": 900}))).await;
        r.views(T).await;
        r.call("POST", "/api/tutorial/demo/replay", Some(json!({"budget_tokens": 5}))).await;
        r.views(T).await;
        r.call("GET", "/api/sessions", None).await;
        r
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn editing_the_context_behaves_the_same() {
    both(|mut r| async move {
        r.call("POST", "/api/tutorial/demo", Some(json!({}))).await;
        let log = r.node(T, "worker-0 processed 100 items").await;
        let old = r.node(T, "BUG: off by one").await;
        let user = r.node(T, "Fix the auth parser").await;
        let sys = r.node(T, "careful coding agent").await;
        for body in [
            json!({"importance": 0.9}),
            json!({"importance": 7.5}),
            json!({"pinned": true}),
            json!({"user_action": "Summarize"}),
            json!({"user_action": "Drop"}),
            json!({"user_action": null}),
        ] {
            r.call("PATCH", &format!("/api/nodes/{log}"), Some(body)).await;
            r.call("GET", &format!("/api/sessions/{T}/plan"), None).await;
        }
        r.call("PATCH", &format!("/api/nodes/{sys}"), Some(json!({"user_action": "Drop"}))).await;
        r.call("PATCH", &format!("/api/nodes/{user}"), Some(json!({"user_action": "Drop"}))).await;
        r.call("GET", &format!("/api/sessions/{T}/plan"), None).await;
        r.call("POST", &format!("/api/nodes/{old}/restore"), None).await;
        r.call("PATCH", "/api/nodes/nope", Some(json!({"pinned": true}))).await;
        r.call("POST", "/api/nodes/nope/restore", None).await;

        // replacing a node's text
        r.call("PUT", &format!("/api/nodes/{old}/content"), Some(json!({"text": "fn parse_token() { /* shortened */ }"}))).await;
        r.call("PUT", &format!("/api/nodes/{old}/content"), Some(json!({"text": "   "}))).await;
        r.call("PUT", &format!("/api/nodes/{sys}/content"), Some(json!({"text": "x"}))).await;
        r.call("GET", &format!("/api/nodes/{old}"), None).await;
        r.call("GET", &format!("/api/sessions/{T}/plan"), None).await;
        r.call("GET", &format!("/api/sessions/{T}/knowledge"), None).await;
        r.call("POST", "/api/tutorial/demo/replay", Some(json!({"budget_tokens": 700}))).await;
        r.views(T).await;
        r.call("DELETE", &format!("/api/nodes/{old}/content"), None).await;
        r.call("GET", &format!("/api/nodes/{old}"), None).await;

        // settings
        for body in [
            json!({"budget_tokens": 400}),
            json!({"mode": "Suggest"}),
            json!({"mode": "Nope"}),
            json!({"budget_tokens": -3}),
            json!({"weights": {"w_imp": 2.0, "w_rec": 0.2, "w_ref": 0.5, "w_task": 1.0, "w_sup": 1.5, "tau": 8.0, "summarize_threshold": 0.8, "protect_tail": 4}}),
            json!({"weights": {"tau": 0.0}}),
        ] {
            r.call("PUT", &format!("/api/sessions/{T}"), Some(body)).await;
            r.call("GET", &format!("/api/sessions/{T}/plan"), None).await;
        }
        r.call("PUT", "/api/sessions/ghost", Some(json!({"mode": "Observe"}))).await;
        r
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rules_behave_the_same() {
    both(|mut r| async move {
        r.call("POST", "/api/tutorial/demo", Some(json!({}))).await;
        let m = json!({"kind": "ToolResult", "min_tokens": 100});
        r.call("POST", &format!("/api/sessions/{T}/match"), Some(m.clone())).await;
        r.call("POST", &format!("/api/sessions/{T}/match"), Some(json!({"source_glob": "read_*"}))).await;
        r.call("POST", "/api/sessions/ghost/match", Some(m.clone())).await;
        let made = r.call("POST", "/api/rules", Some(json!({"session_id": T, "matcher": m, "action": "Drop", "priority": 5}))).await;
        r.call("POST", "/api/rules", Some(json!({"session_id": null, "matcher": {"older_than_turns": 1}, "action": "Summarize", "priority": 1}))).await;
        r.call("POST", "/api/rules", Some(json!({"session_id": T, "matcher": {}, "action": "Drop"}))).await;
        r.call("GET", &format!("/api/rules?session={T}"), None).await;
        r.call("GET", "/api/sessions/tutorial-demo/plan", None).await;
        let id = made["id"].as_str().unwrap().to_string();
        r.call("PUT", &format!("/api/rules/{id}"), Some(json!({"session_id": T, "matcher": {"kind": "ToolResult"}, "action": "Keep", "priority": 9}))).await;
        r.call("GET", &format!("/api/rules?session={T}"), None).await;
        r.call("GET", "/api/rules", None).await;
        r.call("DELETE", &format!("/api/rules/{id}"), None).await;
        r.call("DELETE", &format!("/api/rules/{id}"), None).await;
        r.call("GET", &format!("/api/rules?session={T}"), None).await;
        r
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_knowledge_graph_behaves_the_same() {
    both(|mut r| async move {
        r.call("POST", "/api/tutorial/demo", Some(json!({}))).await;
        let k = r.call("GET", &format!("/api/sessions/{T}/knowledge"), None).await;
        let ents = k["entities"].as_array().unwrap().clone();
        let a = ents[0]["id"].as_str().unwrap().to_string();
        let b = ents[1]["id"].as_str().unwrap().to_string();
        let mine = r.call("POST", &format!("/api/sessions/{T}/knowledge/entities"), Some(json!({"kind": "Concept", "name": "  trailing space ", "note": "the bug"}))).await;
        let mine = mine["id"].as_str().unwrap().to_string();
        r.call("POST", &format!("/api/sessions/{T}/knowledge/entities"), Some(json!({"kind": "Concept", "name": "trailing space"}))).await;
        r.call("POST", &format!("/api/sessions/{T}/knowledge/entities"), Some(json!({"kind": "Concept", "name": ""}))).await;
        r.call("POST", "/api/sessions/ghost/knowledge/entities", Some(json!({"kind": "Concept", "name": "x"}))).await;
        r.call("PATCH", &format!("/api/knowledge/entities/{mine}"), Some(json!({"name": "trailing-space bug", "note": null}))).await;
        r.call("PATCH", &format!("/api/knowledge/entities/{mine}"), Some(json!({"kind": "Goal"}))).await;
        r.call("PATCH", &format!("/api/knowledge/entities/{a}"), Some(json!({"name": "renamed", "kind": "Concept"}))).await;
        let f = r.call("POST", &format!("/api/sessions/{T}/knowledge/facts"), Some(json!({"subject_id": mine, "predicate": "blocks", "object_id": a, "text": "must fix first", "inject": true}))).await;
        let f = f["id"].as_str().unwrap().to_string();
        r.call("POST", &format!("/api/sessions/{T}/knowledge/facts"), Some(json!({"subject_id": mine, "predicate": " "}))).await;
        r.call("POST", &format!("/api/sessions/{T}/knowledge/facts"), Some(json!({"subject_id": "nope", "predicate": "x"}))).await;
        r.call("GET", &format!("/api/sessions/{T}/knowledge"), None).await;
        r.call("GET", &format!("/api/sessions/{T}/plan"), None).await;
        r.call("PATCH", &format!("/api/knowledge/facts/{f}"), Some(json!({"inject": false}))).await;
        r.call("PATCH", &format!("/api/knowledge/facts/{f}"), Some(json!({"text": "now says something else", "object_id": null, "inject": true}))).await;
        r.call("GET", &format!("/api/sessions/{T}/knowledge"), None).await;
        r.call("POST", "/api/tutorial/demo/replay", Some(json!({"budget_tokens": 800}))).await;
        r.views(T).await;
        // deleting something extracted keeps it deleted when the same request is recorded again
        r.call("DELETE", &format!("/api/knowledge/entities/{b}"), None).await;
        r.call("DELETE", &format!("/api/knowledge/facts/{f}"), None).await;
        r.call("DELETE", &format!("/api/knowledge/facts/{f}"), None).await;
        r.call("GET", &format!("/api/sessions/{T}/knowledge"), None).await;
        r.call("POST", "/api/tutorial/demo/replay", Some(json!({"budget_tokens": 800}))).await;
        r.call("GET", &format!("/api/sessions/{T}/knowledge"), None).await;
        r
    })
    .await;
}

fn convo(extra: usize) -> Value {
    let mut m = vec![json!({"role": "user", "content": "Plan the migration of the billing service."})];
    for i in 0..(4 + extra) {
        m.push(json!({"role": "assistant", "content": format!("Step {i}: check table t{i} and update src/billing/mod{i}.rs. {}", "detail ".repeat(40 + i * 7))}));
        m.push(json!({"role": "user", "content": format!("Ok, and what about src/billing/mod{i}.rs? Mention ticket BILL-{}.", 100 + i)}));
    }
    json!({"model": "claude-test", "system": "You are a migration assistant.", "messages": m})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_real_session_learns_the_same_weights() {
    both(|mut r| async move {
        r.call("POST", "/api/sessions", Some(json!({"id": "work", "budget_tokens": 600}))).await;
        r.call("POST", "/api/sessions", Some(json!({"id": "work"}))).await;
        r.call("POST", "/api/sessions", Some(json!({"id": "work/child", "parent": "work", "agent": "helper"}))).await;
        r.call("POST", "/api/sessions", Some(json!({"id": "work", "parent": "work/child"}))).await; // a loop
        r.call("POST", "/api/sessions", Some(json!({"id": "  "}))).await;
        for n in 0..3 {
            r.side.send("work", convo(n)).await;
        }
        r.views("work").await;
        r.call("GET", "/api/sessions/work/family", None).await;
        r.call("GET", "/api/sessions", None).await;
        r.call("GET", "/api/learning", None).await;
        // make some choices that point one way, so there is something to learn from
        let nodes = r.call("GET", "/api/sessions/work/nodes", None).await;
        let ids: Vec<String> = nodes.as_array().unwrap().iter().map(|n| n["id"].as_str().unwrap().to_string()).collect();
        for (i, id) in ids.iter().enumerate().skip(1).take(12) {
            let body = if i % 3 == 0 { json!({"user_action": "Drop"}) } else if i % 3 == 1 { json!({"pinned": true}) } else { json!({"user_action": "Summarize"}) };
            r.call("PATCH", &format!("/api/nodes/{id}"), Some(body)).await;
        }
        r.call("POST", &format!("/api/nodes/{}/restore", ids[2]), None).await;
        r.call("GET", "/api/learning", None).await;
        r.call("POST", "/api/learning/apply", Some(json!({"session": "work"}))).await;
        r.call("GET", "/api/sessions/work/plan", None).await;
        r.call("POST", "/api/learning/apply", Some(json!({}))).await;
        r.call("GET", "/api/learning", None).await;
        r.call("GET", "/api/sessions/work/plan", None).await;
        r.call("DELETE", "/api/learning/default", None).await;
        r.call("DELETE", "/api/learning", None).await;
        r.call("GET", "/api/learning", None).await;
        r.call("POST", "/api/learning/apply", Some(json!({"session": "ghost"}))).await;
        r
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_the_demo_leaves_nothing() {
    both(|mut r| async move {
        r.call("POST", "/api/tutorial/demo", Some(json!({}))).await;
        r.call("POST", "/api/tutorial/demo/replay", Some(json!({}))).await;
        r.call("DELETE", "/api/tutorial/demo", None).await;
        r.call("GET", "/api/sessions", None).await;
        r.call("GET", &format!("/api/sessions/{T}/plan"), None).await;
        r.call("POST", "/api/tutorial/demo", Some(json!({}))).await;
        r.views(T).await;
        r
    })
    .await;
}
