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
    // The standstill and the session it was seen in. Empty while the agent
    // works, is away or its state is unknown.
    at: (String, String),
    since: u64,
    told: bool,
}

/// Asks by ID, until they expire. Kept in memory only, so a restart can
/// repeat a notice.
#[derive(Default)]
pub struct Watch(BTreeMap<String, Seen>);

// `shell` names the Claude agents whose turn is over while a command still runs.
pub fn check(s: &Shared, watch: &mut Watch, t: u64, shell: &[String]) -> Result<()> {
    let mut c = s.borrow_mut();
    let d = &c.disk;
    let asks = d.mail.select(ASKS, &[t.saturating_sub(TTL).into()])?;
    // An answer can still fail and open its question again, so `told` stays.
    let (mut next, mut open) = (BTreeMap::new(), Vec::new());
    for q in &asks {
        let (told, since) = (watch.0.get(&q.message.id).is_some_and(|p| p.told), t);
        let seen = Seen {
            told,
            since,
            ..Seen::default()
        };
        next.insert(q.message.id.clone(), seen);
        if d.answer(&q.message)?.is_none() {
            open.push(q);
        }
    }
    // Only now, so that a failed read above forgets nothing.
    let old = std::mem::replace(&mut watch.0, next);
    let mut notices = BTreeMap::<_, (Agent, Vec<_>)>::new();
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
            if !(still && counts) {
                continue;
            }
            let seen = watch.0.entry(q.message.id.clone()).or_default();
            seen.at = (state.to_owned(), a.session.clone());
            if let Some(before) = old.get(&q.message.id).filter(|p| p.at == seen.at) {
                seen.since = before.since;
            }
            let age = t.saturating_sub(seen.since);
            let due = !seen.told && age >= STILL && (!waits || age >= OWN_ASK);
            // Only where the answer itself could still go. Tried again later.
            if due && let Ok(agent) = c.may_notify(q) {
                let line = format!(
                    "\nask {}: still unanswered. Relay has seen {} {state} for {} minutes.{}",
                    q.message.id,
                    q.message.to,
                    age / 60,
                    if queued { " Not delivered yet." } else { "" }
                );
                let asker = (q.message.to.clone(), q.message.from.clone(), &q.message.src);
                let group = notices.entry(asker).or_insert((agent, Vec::new()));
                if group.1.len() < LISTED {
                    group.1.push((&q.message.id, line));
                }
            }
        }
    }
    for ((to, from, _), (agent, rows)) in notices {
        let lines: String = rows.iter().map(|(_, line)| line.as_str()).collect();
        let body = format!(
            "Automatic notice from Relay. {to} did not write it. \
             It is not an answer and needs no reply.{lines}"
        );
        if c.send(&agent, &from, body, false, None).is_ok() {
            for (id, _) in rows {
                watch.0.entry(id.clone()).or_default().told = true;
            }
        }
    }
    Ok(())
}
