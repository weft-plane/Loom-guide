//! Enforce: plan, rewrite and validate one request. The same steps as Loom's server, minus the
//! network: there is no summarizer here, so anything the plan wants summarized can only be kept or
//! dropped (exactly what Loom does when no summarizer is configured).

use loom_core::{
    model::{Action, NodeKind, Provider},
    normalize::normalize,
    policy::{plan, validate_plan},
    rewrite::{rewrite_with, validate_request, Extras},
};
use serde_json::Value;

use crate::mem::Mem;

#[derive(Debug)]
pub struct Enforced {
    /// The rewritten request, or `None` when nothing changes.
    pub body: Option<Value>,
    pub original_tokens: u32,
    pub sent_tokens: u32,
    pub summarized: usize,
    pub dropped: usize,
    pub edited: usize,
    pub memory_tokens: u32,
}

pub fn enforce(mem: &mut Mem, provider: Provider, session: &str, body: &[u8]) -> Result<Enforced, String> {
    let norm = normalize(provider, body).map_err(|e| format!("unparseable body: {e}"))?;
    let ingested = mem.ingest(session, provider, norm.model.as_deref(), &norm.msgs);
    mem.notify(session, "turn_completed");

    let mut data = mem.policy_data(session).ok_or("session has no turns")?;
    if data.input.nodes.len() != norm.msgs.len() {
        return Err(format!("stored nodes ({}) do not match the request ({})", data.input.nodes.len(), norm.msgs.len()));
    }
    if !data.input.nodes.iter().zip(&norm.msgs).all(|(n, m)| n.kind == m.kind) {
        return Err("stored nodes do not line up with the request".into());
    }

    // No summarizer: nodes the plan would summarize can only be kept or dropped, so plan again without that option.
    let mut final_plan = None;
    for _ in 0..8 {
        let p = plan(&data.input);
        let missing: Vec<usize> = p
            .items
            .iter()
            .enumerate()
            .filter(|(i, it)| {
                it.decision == Action::Summarize
                    && data.input.nodes[*i].kind != NodeKind::ToolCall
                    && !data.summaries.contains_key(&it.id)
            })
            .map(|(i, _)| i)
            .collect();
        if missing.is_empty() {
            final_plan = Some(p);
            break;
        }
        for &i in &missing {
            data.input.no_summary.insert(data.input.nodes[i].id.clone());
        }
    }
    let plan = final_plan.ok_or("plan did not settle")?;
    validate_plan(&data.input, &plan).map_err(|e| format!("invalid plan: {e}"))?;

    let decisions: Vec<(String, Action)> = plan.items.iter().map(|i| (i.id.clone(), i.decision)).collect();
    let summarized = plan
        .items
        .iter()
        .zip(&data.input.nodes)
        .filter(|(i, n)| i.decision == Action::Summarize && n.kind != NodeKind::ToolCall)
        .count();
    let dropped = plan.items.iter().filter(|i| i.decision == Action::Drop).count();
    let edited = plan.items.iter().filter(|i| i.decision == Action::Keep && data.overrides.contains_key(&i.id)).count();
    let adds_notes = data.memory.is_some();

    if summarized == 0 && dropped == 0 && edited == 0 && !adds_notes {
        mem.record_enforced(session, ingested.turn, &decisions, ingested.tokens, false);
        return Ok(Enforced { body: None, original_tokens: ingested.tokens, sent_tokens: ingested.tokens, summarized, dropped, edited, memory_tokens: 0 });
    }

    let extras = Extras { overrides: Some(&data.overrides), memory: data.memory.as_deref() };
    let rewritten = rewrite_with(provider, &norm.raw, &norm.msgs, &plan, &data.summaries, &extras).map_err(|e| format!("rewrite failed: {e}"))?;
    validate_request(provider, &rewritten).map_err(|e| format!("rewritten request is invalid: {e}"))?;
    let size = serde_json::to_vec(&rewritten).map_err(|e| e.to_string())?.len();
    if edited == 0 && !adds_notes && size >= body.len() {
        return Err(format!("rewritten request is not smaller ({size} >= {} bytes)", body.len()));
    }
    let sent_tokens = plan.planned_tokens + data.memory_tokens;
    mem.record_enforced(session, ingested.turn, &decisions, sent_tokens, true);
    Ok(Enforced { body: Some(rewritten), original_tokens: ingested.tokens, sent_tokens, summarized, dropped, edited, memory_tokens: data.memory_tokens })
}
