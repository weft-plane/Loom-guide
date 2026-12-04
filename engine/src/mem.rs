//! An in-memory stand-in for Loom's SQLite store. It keeps the same records and follows the same
//! rules as `loom-store`, and every decision (matching, scoring, planning, rewriting) comes from
//! Loom's own `loom-core` code, so what the guide shows is what Loom computes.

use std::collections::{HashMap, HashSet};

use loom_core::{
    graph::{build_edges, Edge, GNode},
    knowledge::{self, AutoFact, EntityRef, InjectFact},
    matching::{canonical_hash, count_tokens, match_nodes, message_overhead, occurrences, Match},
    model::{Action, CanonMsg, EntityKind, Node, Provider, Status},
    policy::{budget_for, node_features, Features, Matcher, PNode, PolicyInput, PolicyRule, Weights},
};
use serde::Serialize;
use serde_json::{json, Value};

pub fn now_ms() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now() as i64
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
    }
}

#[derive(Debug, Clone)]
pub struct SessionRec {
    pub id: String,
    pub name: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub budget_tokens: i64,
    pub mode: String,
    pub created_at: i64,
    pub weights: Option<Weights>,
    pub edited_at: i64,
    pub parent_id: Option<String>,
    pub agent: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NodeRec {
    pub node: Node,
    pub override_text: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TurnRec {
    pub id: String,
    pub session_id: String,
    pub idx: i64,
    pub request_tokens: i64,
    pub created_at: i64,
    pub sent_node_ids: Vec<String>,
    pub sent_tokens: i64,
    pub original_tokens: i64,
    pub rewritten: bool,
    pub decisions: Option<HashMap<String, Action>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Entity {
    pub id: String,
    pub session_id: String,
    pub kind: EntityKind,
    pub name: String,
    pub note: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Fact {
    pub id: String,
    pub session_id: String,
    pub subject_id: String,
    pub predicate: String,
    pub object_id: Option<String>,
    pub text: String,
    pub source: String,
    pub node_id: Option<String>,
    pub inject: bool,
}

#[derive(Debug, Clone)]
pub struct EntRec {
    pub e: Entity,
    pub deleted: bool,
}

#[derive(Debug, Clone)]
pub struct FactRec {
    pub f: Fact,
    pub key: String,
    pub deleted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Pin,
    Restore,
    Keep,
    Summarize,
    Drop,
}

impl Choice {
    pub fn as_str(self) -> &'static str {
        match self {
            Choice::Pin => "pin",
            Choice::Restore => "restore",
            Choice::Keep => "keep",
            Choice::Summarize => "summarize",
            Choice::Drop => "drop",
        }
    }
    pub fn keeps(self) -> bool {
        matches!(self, Choice::Pin | Choice::Restore | Choice::Keep)
    }
}

#[derive(Debug, Clone)]
pub struct ChoiceRec {
    pub node_id: String,
    pub kind: Choice,
    pub keep: bool,
    pub features: Features,
    pub created_at: i64,
    pub seq: u64,
}

/// What a request left behind in the record.
#[derive(Debug, Clone, Copy)]
pub struct Ingested {
    pub turn: u32,
    pub new: usize,
    pub missing: usize,
    pub tokens: u32,
}

pub struct PolicyData {
    pub input: PolicyInput,
    pub summaries: HashMap<String, String>,
    pub overrides: HashMap<String, String>,
    pub memory: Option<String>,
    pub memory_tokens: u32,
}

#[derive(Default)]
pub struct Mem {
    pub sessions: Vec<SessionRec>,
    pub nodes: Vec<NodeRec>,
    pub edges: Vec<Edge>,
    pub turns: Vec<TurnRec>,
    pub entities: Vec<EntRec>,
    pub facts: Vec<FactRec>,
    pub rules: Vec<PolicyRule>,
    pub choices: Vec<ChoiceRec>,
    pub default_weights: Option<Weights>,
    counter: u64,
    /// Live-update notices for the page, drained by the caller.
    pub events: Vec<(String, Value)>,
}

impl Mem {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn id(&mut self) -> String {
        self.counter += 1;
        // A bijection of the counter, so ids stay unique but their last characters look random like a real id's.
        let scrambled = self.counter.wrapping_mul(0x9E37_79B9_7F4A_7C15) & 0x0FFF_FFFF_FFFF_FFFF;
        format!("{:011X}{:015X}", now_ms() & 0xFFF_FFFF_FFFF, scrambled)
    }

    pub fn notify(&mut self, session: &str, kind: &str) {
        self.events.push((session.to_string(), json!({"type": kind, "turn": 0, "new": 0, "missing": 0, "tokens": 0})));
    }

    // ------------------------------------------------------------------ sessions

    pub fn session(&self, id: &str) -> Option<&SessionRec> {
        self.sessions.iter().find(|s| s.id == id)
    }

    pub fn session_mut(&mut self, id: &str) -> Option<&mut SessionRec> {
        self.sessions.iter_mut().find(|s| s.id == id)
    }

    /// Create a session that has not sent a request yet. Returns whether it was new.
    pub fn ensure_session(&mut self, id: &str) -> bool {
        if self.session(id).is_some() {
            return false;
        }
        self.sessions.push(SessionRec {
            id: id.into(),
            name: Some(id.into()),
            provider: None,
            model: None,
            budget_tokens: 0,
            mode: "Observe".into(),
            created_at: now_ms(),
            weights: None,
            edited_at: 0,
            parent_id: None,
            agent: None,
        });
        true
    }

    pub fn link_session(&mut self, session: &str, parent: Option<&str>, agent: Option<&str>) -> bool {
        self.ensure_session(session);
        if let Some(p) = parent {
            self.ensure_session(p);
            let parents: loom_core::agents::Parents =
                self.sessions.iter().map(|s| (s.id.clone(), s.parent_id.clone())).collect();
            if !loom_core::agents::can_link(&parents, session, p) {
                return false;
            }
            if let Some(s) = self.session_mut(session) {
                s.parent_id = Some(p.to_string());
            }
        }
        if let Some(a) = agent {
            if let Some(s) = self.session_mut(session) {
                s.agent = Some(a.to_string());
            }
        }
        true
    }

    pub fn delete_session(&mut self, id: &str) {
        let ids: HashSet<String> = self.nodes.iter().filter(|n| n.node.session_id == id).map(|n| n.node.id.clone()).collect();
        self.edges.retain(|e| !ids.contains(&e.from) && !ids.contains(&e.to));
        self.turns.retain(|t| t.session_id != id);
        self.facts.retain(|f| f.f.session_id != id);
        self.entities.retain(|e| e.e.session_id != id);
        self.choices.retain(|c| !ids.contains(&c.node_id));
        self.rules.retain(|r| r.session_id.as_deref() != Some(id));
        self.nodes.retain(|n| n.node.session_id != id);
        for s in &mut self.sessions {
            if s.parent_id.as_deref() == Some(id) {
                s.parent_id = None;
            }
        }
        self.sessions.retain(|s| s.id != id);
    }

    pub fn weights_of(&self, s: &SessionRec) -> Weights {
        s.weights.clone().or_else(|| self.default_weights.clone()).unwrap_or_default()
    }

    /// Mark edits as pending: one session, or every session for a global rule.
    pub fn touch(&mut self, session: Option<&str>) {
        let now = now_ms();
        for s in &mut self.sessions {
            if session.is_none_or(|x| x == s.id) {
                s.edited_at = now;
            }
        }
    }

    pub fn pending_changes(&self, session: &str) -> bool {
        let Some(s) = self.session(session) else { return false };
        let last = self.turns.iter().filter(|t| t.session_id == session).map(|t| t.created_at).max().unwrap_or(0);
        s.edited_at > last
    }

    pub fn turn_count(&self, session: &str) -> usize {
        self.turns.iter().filter(|t| t.session_id == session).count()
    }

    // ------------------------------------------------------------------ recording a request

    pub fn ingest(&mut self, session: &str, provider: Provider, model: Option<&str>, msgs: &[CanonMsg]) -> Ingested {
        let now = now_ms();
        match self.session_mut(session) {
            Some(s) => {
                if let Some(m) = model {
                    s.model = Some(m.to_string());
                }
                if s.provider.is_none() {
                    s.provider = Some(provider.as_str().to_string());
                }
            }
            None => {
                self.ensure_session(session);
                if let Some(s) = self.session_mut(session) {
                    s.provider = Some(provider.as_str().to_string());
                    s.model = model.map(str::to_string);
                    s.created_at = now;
                }
            }
        }
        let turn = self.turns.iter().filter(|t| t.session_id == session).map(|t| t.idx).max().map_or(0, |m| m + 1);

        let mut existing: HashMap<([u8; 32], u32), String> = HashMap::new();
        for n in self.nodes.iter().filter(|n| n.node.session_id == session) {
            existing.insert((n.node.content_hash, n.node.occ), n.node.id.clone());
        }
        let hashes: Vec<[u8; 32]> = msgs.iter().map(canonical_hash).collect();
        let occs = occurrences(&hashes);
        let matches = match_nodes(&hashes, &occs, &existing);

        let overhead = message_overhead(provider);
        let mut ids: Vec<String> = Vec::with_capacity(msgs.len());
        let (mut new, mut tokens) = (0usize, 0u32);
        let mut new_ids: HashSet<String> = HashSet::new();
        let index: HashMap<String, usize> =
            self.nodes.iter().enumerate().map(|(i, n)| (n.node.id.clone(), i)).collect();
        for (i, ((m, h), (o, mt))) in msgs.iter().zip(&hashes).zip(occs.iter().zip(matches)).enumerate() {
            let t = count_tokens(&m.content) + overhead;
            tokens += t;
            match mt {
                Match::Existing(id) => {
                    if let Some(&ix) = index.get(&id) {
                        let n = &mut self.nodes[ix].node;
                        n.last_seen_turn = turn as u32;
                        n.status = Status::Full;
                        n.position = i as u32;
                    }
                    ids.push(id);
                }
                Match::New => {
                    let id = self.id();
                    self.nodes.push(NodeRec {
                        node: Node {
                            id: id.clone(),
                            session_id: session.to_string(),
                            content_hash: *h,
                            occ: *o,
                            kind: m.kind,
                            role: m.role,
                            content: m.content.clone(),
                            tokens: t,
                            first_seen_turn: turn as u32,
                            last_seen_turn: turn as u32,
                            position: i as u32,
                            source: m.source.clone(),
                            importance: 0.5,
                            pinned: false,
                            locked: m.opaque,
                            edited: false,
                            user_action: None,
                            status: Status::Full,
                            summary_node: None,
                            score: 0.0,
                        },
                        override_text: None,
                    });
                    new += 1;
                    new_ids.insert(id.clone());
                    ids.push(id);
                }
            }
        }

        let gnodes: Vec<GNode> = msgs
            .iter()
            .zip(&ids)
            .map(|(m, id)| GNode {
                id,
                kind: m.kind,
                source: m.source.as_deref(),
                tool_id: m.tool_id.as_deref(),
                text: Some(&m.content),
            })
            .collect();
        let new_refs: HashSet<&str> = new_ids.iter().map(String::as_str).collect();
        let fresh: Vec<Edge> = build_edges(&gnodes, &new_refs);
        for e in fresh {
            if !self.edges.iter().any(|x| x.from == e.from && x.to == e.to && x.kind == e.kind) {
                self.edges.push(e);
            }
        }

        let knodes: Vec<knowledge::KNode> = msgs
            .iter()
            .zip(&ids)
            .map(|(m, id)| knowledge::KNode {
                id,
                kind: m.kind,
                source: m.source.as_deref(),
                tool_id: m.tool_id.as_deref(),
                content: &m.content,
            })
            .collect();
        let facts = knowledge::extract(&knodes, &new_refs);
        self.insert_facts(session, &facts, "auto");

        let mut missing = 0;
        for n in self.nodes.iter_mut().filter(|n| n.node.session_id == session) {
            if n.node.last_seen_turn < turn as u32 && n.node.status != Status::DroppedByAgent {
                n.node.status = Status::DroppedByAgent;
                missing += 1;
            }
        }

        let tid = self.id();
        self.turns.push(TurnRec {
            id: tid,
            session_id: session.to_string(),
            idx: turn,
            request_tokens: tokens as i64,
            created_at: now,
            sent_node_ids: ids,
            sent_tokens: tokens as i64,
            original_tokens: tokens as i64,
            rewritten: false,
            decisions: None,
        });
        Ingested { turn: turn as u32, new, missing, tokens }
    }

    // ------------------------------------------------------------------ knowledge graph

    fn entity_id(&mut self, session: &str, e: &EntityRef, source: &str, cache: &mut HashMap<EntityRef, Option<String>>) -> Option<String> {
        if let Some(hit) = cache.get(e) {
            return hit.clone();
        }
        let found = self
            .entities
            .iter()
            .find(|x| x.e.session_id == session && x.e.kind == e.kind && x.e.name == e.name)
            .map(|x| (x.e.id.clone(), x.deleted));
        let id = match found {
            Some((id, deleted)) => (!deleted).then_some(id),
            None => {
                let id = self.id();
                self.entities.push(EntRec {
                    e: Entity {
                        id: id.clone(),
                        session_id: session.to_string(),
                        kind: e.kind,
                        name: e.name.clone(),
                        note: None,
                        source: source.to_string(),
                    },
                    deleted: false,
                });
                Some(id)
            }
        };
        cache.insert(e.clone(), id.clone());
        id
    }

    pub fn insert_facts(&mut self, session: &str, facts: &[AutoFact], source: &str) -> usize {
        let mut cache = HashMap::new();
        let mut added = 0;
        for f in facts {
            let Some(subject) = self.entity_id(session, &f.subject, source, &mut cache) else { continue };
            let object = match &f.object {
                Some(o) => match self.entity_id(session, o, source, &mut cache) {
                    Some(id) => Some(id),
                    None => continue,
                },
                None => None,
            };
            let key = f.key();
            if self.facts.iter().any(|x| x.f.session_id == session && x.key == key) {
                continue;
            }
            let id = self.id();
            self.facts.push(FactRec {
                f: Fact {
                    id,
                    session_id: session.to_string(),
                    subject_id: subject,
                    predicate: f.predicate.clone(),
                    object_id: object,
                    text: f.text.clone(),
                    source: source.to_string(),
                    node_id: Some(f.node_id.clone()),
                    inject: false,
                },
                key,
                deleted: false,
            });
            added += 1;
        }
        added
    }

    fn live_entity(&self, id: &str) -> Option<&EntRec> {
        self.entities.iter().find(|e| e.e.id == id && !e.deleted)
    }

    /// Facts the user chose to send to the model, in the order they were created.
    pub fn injected_facts(&self, session: &str) -> Vec<InjectFact> {
        self.facts
            .iter()
            .filter(|f| f.f.session_id == session && !f.deleted && f.f.inject)
            .filter_map(|f| {
                let subject = self.live_entity(&f.f.subject_id)?;
                let object = match &f.f.object_id {
                    Some(o) => Some(self.live_entity(o)?.e.name.clone()),
                    None => None,
                };
                Some(InjectFact {
                    subject: subject.e.name.clone(),
                    predicate: f.f.predicate.clone(),
                    object,
                    text: f.f.text.clone(),
                })
            })
            .collect()
    }

    // ------------------------------------------------------------------ what the policy sees

    pub fn nodes_of(&self, session: &str) -> Vec<&NodeRec> {
        self.nodes.iter().filter(|n| n.node.session_id == session).collect()
    }

    pub fn edges_of(&self, session: &str) -> Vec<Edge> {
        let ids: HashSet<&str> = self.nodes.iter().filter(|n| n.node.session_id == session).map(|n| n.node.id.as_str()).collect();
        self.edges.iter().filter(|e| ids.contains(e.from.as_str())).cloned().collect()
    }

    pub fn rules_for(&self, session: Option<&str>) -> Vec<PolicyRule> {
        let mut r: Vec<(usize, &PolicyRule)> = self
            .rules
            .iter()
            .enumerate()
            .filter(|(_, r)| session.is_none_or(|s| r.session_id.is_none() || r.session_id.as_deref() == Some(s)))
            .collect();
        r.sort_by(|a, b| b.1.priority.cmp(&a.1.priority).then(a.0.cmp(&b.0)));
        r.into_iter().map(|(_, r)| r.clone()).collect()
    }

    pub fn policy_data(&self, session: &str) -> Option<PolicyData> {
        let s = self.session(session)?;
        let latest = self.turns.iter().filter(|t| t.session_id == session).map(|t| t.idx).max()?;
        let provider = s.provider.as_deref().and_then(Provider::parse).unwrap_or(Provider::Anthropic);

        let mut recs: Vec<&NodeRec> = self
            .nodes
            .iter()
            .filter(|n| n.node.session_id == session && n.node.last_seen_turn as i64 == latest && n.node.status != Status::DroppedByAgent)
            .collect();
        recs.sort_by_key(|n| n.node.position);

        let mut overrides: HashMap<String, String> = HashMap::new();
        let mut nodes: Vec<Node> = Vec::with_capacity(recs.len());
        for r in &recs {
            let mut n = r.node.clone();
            if let Some(o) = &r.override_text {
                overrides.insert(n.id.clone(), o.clone());
                n.content = o.clone();
                n.tokens = count_tokens(o) + message_overhead(provider);
            }
            nodes.push(n);
        }
        let present: HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
        let edges: Vec<Edge> =
            self.edges_of(session).into_iter().filter(|e| present.contains(e.from.as_str()) && present.contains(e.to.as_str())).collect();

        let prev: HashMap<String, Action> = if latest == 0 {
            HashMap::new()
        } else {
            match self.turns.iter().find(|t| t.session_id == session && t.idx == latest - 1) {
                Some(t) => match &t.decisions {
                    Some(d) => d.clone(),
                    None => t.sent_node_ids.iter().map(|id| (id.clone(), Action::Keep)).collect(),
                },
                None => HashMap::new(),
            }
        };

        let mut budget = if s.budget_tokens > 0 { s.budget_tokens.min(u32::MAX as i64) as u32 } else { budget_for(s.model.as_deref()) };
        let memory = knowledge::render_memory(&self.injected_facts(session));
        let memory_tokens = memory.as_deref().map(|m| count_tokens(m) + message_overhead(provider)).unwrap_or(0);
        budget = budget.saturating_sub(memory_tokens);
        let no_summary: HashSet<String> = overrides.keys().cloned().collect();
        let pnodes = nodes
            .into_iter()
            .map(|n| PNode {
                prev: prev.get(&n.id).copied(),
                summary_tokens: None,
                id: n.id,
                kind: n.kind,
                content: n.content,
                content_hash: n.content_hash,
                tokens: n.tokens,
                first_seen_turn: n.first_seen_turn,
                source: n.source,
                importance: n.importance,
                pinned: n.pinned,
                locked: n.locked,
                user_action: n.user_action.as_deref().and_then(Action::parse),
            })
            .collect();
        Some(PolicyData {
            input: PolicyInput {
                nodes: pnodes,
                edges,
                latest_turn: latest as u32,
                budget,
                weights: self.weights_of(s),
                rules: self.rules_for(Some(session)),
                provider,
                no_summary,
                semantic: Default::default(),
            },
            summaries: HashMap::new(),
            overrides,
            memory,
            memory_tokens,
        })
    }

    pub fn policy_input(&self, session: &str) -> Option<PolicyInput> {
        self.policy_data(session).map(|d| d.input)
    }

    // ------------------------------------------------------------------ edits

    /// Apply a node edit; returns the node's session.
    pub fn patch_node(&mut self, id: &str, importance: Option<f32>, pinned: Option<bool>, user_action: Option<Option<Action>>) -> Option<String> {
        let rec = self.nodes.iter_mut().find(|n| n.node.id == id)?;
        if let Some(i) = importance {
            rec.node.importance = i.clamp(0.0, 1.0);
        }
        if let Some(p) = pinned {
            rec.node.pinned = p;
        }
        if let Some(a) = user_action {
            rec.node.user_action = a.map(|a| a.as_str().to_string());
        }
        let session = rec.node.session_id.clone();
        let now = now_ms();
        if let Some(s) = self.session_mut(&session) {
            s.edited_at = now;
        }
        Some(session)
    }

    /// The scoring features of one node as they are right now (taken before it is changed).
    pub fn choice_context(&self, node_id: &str) -> Option<(String, Features)> {
        let session = self.nodes.iter().find(|n| n.node.id == node_id)?.node.session_id.clone();
        let input = self.policy_input(&session)?;
        let feats = node_features(&input);
        input.nodes.iter().position(|n| n.id == node_id).map(|i| (session, feats[i]))
    }

    pub fn record_choice(&mut self, node_id: &str, choice: Choice, f: Features) {
        let now = now_ms();
        self.counter += 1;
        let seq = self.counter;
        let keep = choice.keeps();
        if let Some(c) = self.choices.iter_mut().find(|c| c.node_id == node_id && c.kind == choice) {
            c.keep = keep;
            c.features = f;
            c.created_at = now;
        } else {
            self.choices.push(ChoiceRec { node_id: node_id.into(), kind: choice, keep, features: f, created_at: now, seq });
        }
    }

    pub fn matches_rule(&self, session: &str, m: &Matcher) -> Option<(usize, u32, Vec<String>)> {
        let inp = self.policy_input(session)?;
        let hits: Vec<&PNode> = inp.nodes.iter().filter(|n| m.matches(n, inp.latest_turn.saturating_sub(n.first_seen_turn))).collect();
        Some((hits.len(), hits.iter().map(|n| n.tokens).sum(), hits.iter().map(|n| n.id.clone()).collect()))
    }

    /// Record what Enforce actually sent on `turn`.
    pub fn record_enforced(&mut self, session: &str, turn: u32, decisions: &[(String, Action)], sent_tokens: u32, changed: bool) {
        let rewritten = changed || decisions.iter().any(|d| d.1 != Action::Keep);
        let map: HashMap<String, Action> = decisions.iter().cloned().collect();
        if let Some(t) = self.turns.iter_mut().find(|t| t.session_id == session && t.idx == turn as i64) {
            t.sent_node_ids = decisions.iter().filter(|d| d.1 != Action::Drop).map(|d| d.0.clone()).collect();
            t.sent_tokens = sent_tokens as i64;
            t.rewritten = rewritten;
            t.decisions = rewritten.then_some(map);
        }
        for (id, a) in decisions {
            let status = match a {
                Action::Keep => continue,
                Action::Summarize => Status::Summarized,
                Action::Drop => Status::Dropped,
            };
            if let Some(n) = self.nodes.iter_mut().find(|n| &n.node.id == id) {
                n.node.status = status;
            }
        }
    }
}
