//! Tells the one who asked when the asked agent stands still without answering.
use crate::core::*;
use anyhow::Result;
use std::collections::BTreeMap;

const STILL: u64 = 180;
// An idle agent that asked something itself probably waits for that answer.
const OWN_ASK: u64 = 900;
const LISTED: usize = 20;
const ASKS: &str = "reply_to IS NULL AND created>?1 AND json_extract(message, '$.asked')
     AND status IN ('pending', 'queued', 'submitted', 'uncertain')";

#[derive(Default)]
struct Seen {
    // Empty while the agent works or its state is unknown.
    state: String,
    since: u64,
    told: bool,
}

/// Open questions by ID. Kept in memory only, so a restart can repeat a notice.
#[derive(Default)]
pub struct Watch(BTreeMap<String, Seen>);

// `shell` names the Claude agents whose turn is over while a command still runs.
pub fn check(s: &Shared, watch: &mut Watch, t: u64, shell: &[String]) -> Result<()> {
    let mut c = s.borrow_mut();
    let d = &c.disk;
    let mut open = d.mail.select(ASKS, &[t.saturating_sub(TTL).into()])?;
    for i in (0..open.len()).rev() {
        if d.answer(&open[i].message)?.is_some() {
            open.remove(i);
        }
    }
    watch
        .0
        .retain(|id, _| open.iter().any(|q| q.message.id == *id));
    let mut notices = BTreeMap::<_, Vec<_>>::new();
    for a in d.regs.values().map(|r| &r.agent) {
        let state = a.state.as_str();
        let still = matches!(a.adapter.as_str(), "claude" | "codex")
            && (state == "blocked" || state == "idle" && !shell.contains(&a.name));
        let waits = state == "idle"
            && open.iter().any(|q| {
                t.saturating_sub(q.message.created) < OWN_ASK && d.owns_endpoint(a, q, true)
            });
        for q in open.iter().filter(|q| d.owns_endpoint(a, q, false)) {
            let queued = q.status == Status::Queued && !q.fetched;
            let counts = q.fetched || q.status == Status::Submitted || queued && state == "blocked";
            let state = if still && counts { state } else { "" };
            let seen = watch.0.entry(q.message.id.clone()).or_default();
            if seen.state != state {
                (seen.state, seen.since) = (state.into(), t);
            }
            let age = t.saturating_sub(seen.since);
            if !state.is_empty() && !seen.told && age >= STILL && (!waits || age >= OWN_ASK) {
                let line = format!(
                    "\nask {}: still unanswered. Relay has seen {} {state} for {} minutes.{}",
                    q.message.id,
                    q.message.to,
                    age / 60,
                    if queued { " Not delivered yet." } else { "" }
                );
                let asker = (q.message.to.clone(), q.message.from.clone(), &q.message.src);
                notices.entry(asker).or_default().push((q, line));
            }
        }
    }
    for ((agent, _, _), rows) in &notices {
        let rows = &rows[..rows.len().min(LISTED)];
        let lines: String = rows.iter().map(|(_, line)| line.as_str()).collect();
        let body = format!(
            "Automatic notice from Relay. {agent} did not write it. \
             It is not an answer and needs no reply.{lines}"
        );
        let questions: Vec<_> = rows.iter().map(|(q, _)| (*q).clone()).collect();
        // Refused for a new owner of the asker's name. Tried again while offline.
        if c.notify_asker(&questions, body).is_ok() {
            for q in questions {
                watch.0.entry(q.message.id).or_default().told = true;
            }
        }
    }
    Ok(())
}
