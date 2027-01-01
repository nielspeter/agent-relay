//! Only a local registration can access its history. Neither durable identities
//! nor prior session IDs are ever advertised to peers.
use crate::core::{Agent, Disk, Mail, Message, RETENTION, ReplyRoutes, now, uid, valid};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Identity {
    name: String,
    sessions: BTreeSet<String>,
    retired: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    removal_reason: Option<String>,
    #[serde(default)]
    adapter: Option<String>,
    // The Claude Code conversation that last used this identity. Never
    // advertised to peers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conversation: Option<String>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Identities(BTreeMap<String, Identity>);

impl Identities {
    fn owner(&self, session: &str) -> Option<&Identity> {
        self.0.values().find(|p| p.sessions.contains(session))
    }

    pub fn bind(&mut self, agent: &Agent, resume: bool, selected: Option<&str>) -> Result<()> {
        ensure!(
            self.owner(&agent.session).is_none(),
            "session already bound"
        );
        let key = if let Some(key) = selected {
            Uuid::parse_str(key)
                .context("invalid identity UUID")?
                .to_string()
        } else if resume {
            let mut candidates = self.0.iter().filter(|(_, p)| p.name == agent.name);
            let (key, _) = candidates
                .next()
                .context("no saved identity for this name")?;
            ensure!(
                candidates.next().is_none(),
                "multiple saved identities. Use relay identities and --resume-id UUID"
            );
            key.clone()
        } else {
            // Keep the index bounded even with repeated empty registrations.
            ensure!(self.0.len() < 4096, "identity history full");
            let key = Uuid::new_v4().to_string();
            self.0.insert(
                key.clone(),
                Identity {
                    name: agent.name.clone(),
                    sessions: BTreeSet::new(),
                    retired: None,
                    removal_reason: None,
                    adapter: None,
                    conversation: None,
                },
            );
            key
        };
        let profile = self.0.get_mut(&key).context("unknown identity")?;
        if resume || selected.is_some() {
            ensure!(profile.retired.is_some(), "identity still registered");
        }
        profile.name.clone_from(&agent.name);
        profile.retired = None;
        profile.removal_reason = None;
        profile.adapter = Some(agent.adapter.clone());
        profile.sessions.insert(agent.session.clone());
        Ok(())
    }

    pub fn holds(&self, session: &str, conversation: &str) -> bool {
        self.owner(session)
            .is_some_and(|p| p.conversation.as_deref() == Some(conversation))
    }

    // A conversation belongs to one identity. A new registration takes it from
    // a retired one. Switching conversations inside a session never does.
    pub fn may_hold(&self, session: &str, conversation: &str) -> bool {
        let first = self
            .owner(session)
            .is_some_and(|p| p.conversation.is_none());
        !self.0.values().any(|p| {
            p.conversation.as_deref() == Some(conversation) && (p.retired.is_none() || !first)
        })
    }

    pub fn hold(&mut self, session: &str, conversation: &str) {
        for p in self.0.values_mut() {
            if p.sessions.contains(session) {
                p.conversation = Some(conversation.into());
            } else if p.conversation.as_deref() == Some(conversation) {
                p.conversation = None;
            }
        }
    }

    // Keep a restarted conversation from getting this name back.
    pub fn forget(&mut self, name: &str) -> bool {
        let mut found = false;
        for p in self.0.values_mut().filter(|p| p.name == name) {
            found |= p.conversation.take().is_some();
        }
        found
    }

    // The identity this conversation lost when its last session ended. Only the
    // latest owner of a name keeps a removal reason, so an older one never
    // takes the name back.
    pub fn lost(&self, conversation: &str) -> Option<(String, String)> {
        let held = |p: &&Identity| p.conversation.as_deref() == Some(conversation);
        let (key, p) = self.0.iter().find(|(_, p)| held(p))?;
        let ended = p.retired.is_some()
            && p.adapter.as_deref() == Some("claude")
            && p.removal_reason.is_some();
        ended.then(|| (key.clone(), p.name.clone()))
    }

    pub fn is(&self, session: &str, key: &str) -> bool {
        let owner = Uuid::parse_str(key)
            .ok()
            .and_then(|key| self.0.get(&key.to_string()));
        owner.is_some_and(|p| p.sessions.contains(session))
    }

    pub fn retire(&mut self, agent: &Agent, reason: &str) {
        // Keep only the latest reason per local name, even if two
        // registrations were retired in the same second.
        for p in self.0.values_mut().filter(|p| p.name == agent.name) {
            if p.sessions.contains(&agent.session) {
                p.retired = Some(now());
                p.removal_reason = Some(reason.into());
            } else {
                p.removal_reason = None;
            }
        }
    }

    pub fn removal(&self, name: &str) -> Option<(u64, &str)> {
        let p = self
            .0
            .values()
            .find(|p| p.name == name && p.removal_reason.is_some())?;
        Some((p.retired?, p.removal_reason.as_deref()?))
    }

    // Only migrate registrations whose session IDs are still in the old DB.
    // The address on a historical message never proves who owned that session.
    pub fn migrate(&mut self, agent: &Agent) -> Result<()> {
        if let Some(p) = self
            .0
            .values_mut()
            .find(|p| p.sessions.contains(&agent.session))
        {
            p.adapter = Some(agent.adapter.clone());
        } else {
            self.bind(agent, false, None)?;
        }
        Ok(())
    }

    pub fn prune(&mut self, keep: &BTreeSet<&str>, time: u64) {
        self.0.retain(|_, p| {
            p.sessions.retain(|sid| keep.contains(sid.as_str()));
            !p.sessions.is_empty() || p.retired.is_none_or(|t| time.saturating_sub(t) < RETENTION)
        });
    }

    pub fn list(&self, host: &str, mail: &[Mail]) -> Value {
        // Count only the local side of a message. The other host chooses
        // its own session IDs, which can overlap with local ones.
        let owners: BTreeMap<_, _> = self
            .0
            .iter()
            .flat_map(|(id, p)| p.sessions.iter().map(move |sid| (sid, id)))
            .collect();
        let mut activity = BTreeMap::<&String, Vec<&Message>>::new();
        let time = now();
        for row in mail {
            let m = &row.message;
            if time.saturating_sub(m.created) >= RETENTION {
                continue;
            }
            for (endpoint, session) in [(m.sender(), &m.src), (m.recipient(), &m.dst)] {
                if endpoint == host
                    && let Some(id) = owners.get(session)
                {
                    activity.entry(id).or_default().push(m);
                }
            }
        }
        let mut profiles: Vec<_> = self.0.iter().collect();
        profiles.sort_by_key(|(_, p)| (&p.name, p.retired.is_some(), std::cmp::Reverse(p.retired)));
        let mut rows = Vec::new();
        for (key, p) in profiles {
            let messages = activity.get(key).map(Vec::as_slice).unwrap_or_default();
            let last = messages.iter().max_by_key(|m| m.created);
            rows.push(json!({
                "id":key,"name":p.name,"active":p.retired.is_none(),"retired_at":p.retired,
                "adapter":p.adapter,"message_count":messages.len(),"last_activity":last.map(|m|m.created),
                "last_message_id":last.map(|m|&m.id)
            }));
        }
        Value::Array(rows)
    }
}

#[derive(clap::Args, Serialize, Deserialize)]
pub struct Filters {
    /// Match a peer by historical name or exact name@host, including offline peers.
    #[arg(long)]
    pub with: Option<String>,
    /// Look back a duration, for example 30m, 12h or 7d.
    #[arg(long)]
    pub since: Option<String>,
    /// Number of previews to return, from 1 to 100.
    #[arg(long, default_value_t = 20)]
    #[serde(default = "default_limit")]
    pub limit: usize,
    /// Skip this many matches, starting with the newest.
    #[arg(long, default_value_t = 0)]
    #[serde(default)]
    pub offset: usize,
}
fn default_limit() -> usize {
    20
}

fn lookback(value: &str) -> Result<u64> {
    let (digits, scale) = match value.as_bytes().last() {
        Some(b's') => (&value[..value.len() - 1], 1),
        Some(b'm') => (&value[..value.len() - 1], 60),
        Some(b'h') => (&value[..value.len() - 1], 3600),
        Some(b'd') => (&value[..value.len() - 1], 86400),
        _ => bail!("expected a duration such as 30m, 12h or 7d"),
    };
    ensure!(
        digits.bytes().all(|d| d.is_ascii_digit()),
        "invalid history duration"
    );
    let seconds = digits
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(scale));
    seconds
        .filter(|s| *s > 0)
        .context("invalid history duration")
}

impl Filters {
    pub fn cutoff(&self) -> Result<u64> {
        ensure!((1..=100).contains(&self.limit), "limit must be 1 to 100");
        if let Some(peer) = self.with.as_deref() {
            ensure!(
                match peer.split_once('@') {
                    Some((name, host)) => valid(name) && valid(host),
                    None => valid(peer),
                },
                "expected name or name@host"
            );
        }
        Ok(self
            .since
            .as_deref()
            .map(lookback)
            .transpose()?
            .map(|s| now().saturating_sub(s))
            .unwrap_or(0))
    }
}

impl Disk {
    pub fn owns_endpoint(&self, agent: &Agent, row: &Mail, sent: bool) -> bool {
        let (address, session) = row.message.endpoint(sent);
        let Some((name, host)) = address.split_once('@') else {
            return false;
        };
        host == self.host
            && name == agent.name
            && (session == agent.session
                || (row.recoverable()
                    && self
                        .identities
                        .owner(&agent.session)
                        .is_some_and(|owner| owner.sessions.contains(session))))
    }

    pub fn reply_routes(&self, peer: &str) -> ReplyRoutes {
        let mut routes = ReplyRoutes::default();
        let mut previous = BTreeMap::new();
        for owner in self
            .identities
            .0
            .values()
            .filter(|p| p.retired.is_none() && p.sessions.len() > 1)
        {
            let Some(agent) = self.available(&owner.name) else {
                continue;
            };
            if !owner.sessions.contains(&agent.session) {
                continue;
            }
            for session in &owner.sessions {
                if session != &agent.session {
                    previous.insert(session.as_str(), agent);
                }
            }
        }
        if previous.is_empty() {
            return routes;
        }
        for row in &self.mail {
            let m = &row.message;
            let sent = m.sender() == self.host;
            if !row.recoverable() || (if sent { m.recipient() } else { m.sender() }) != peer {
                continue;
            }
            let (address, session) = m.endpoint(sent);
            if let Some(agent) = previous.get(session)
                && address.split_once('@') == Some((&agent.name, &self.host))
            {
                let map = if sent {
                    &mut routes.sent
                } else {
                    &mut routes.received
                };
                map.insert(m.id.clone(), agent.session.clone());
            }
        }
        routes
    }

    pub fn receipt(&self, mail: &Mail) -> Value {
        if self.answer(&mail.message).is_some() {
            json!("answered")
        } else if mail.fetched {
            json!("received")
        } else {
            json!(mail.status)
        }
    }

    fn owned<'a>(
        &'a self,
        caller: &Agent,
    ) -> Result<impl DoubleEndedIterator<Item = (&'a Mail, bool)> + 'a> {
        ensure!(
            self.available(&caller.name) == Some(caller),
            "registration changed"
        );
        let owner = self
            .identities
            .owner(&caller.session)
            .context("no local identity")?;
        let time = now();
        Ok(self.mail.iter().filter_map(move |row| {
            let m = &row.message;
            if time.saturating_sub(m.created) >= RETENTION {
                return None;
            }
            // Peer-chosen session IDs must never confer local history access.
            if m.sender() == self.host && owner.sessions.contains(&m.src) {
                Some((row, true))
            } else if m.recipient() == self.host && owner.sessions.contains(&m.dst) {
                Some((row, false))
            } else {
                None
            }
        }))
    }

    // Messages this identity sent, now or before a resume, that failed
    // without anyone reading or answering them.
    pub fn failures<'a>(&'a self, agent: &Agent) -> impl Iterator<Item = &'a Mail> + 'a {
        let time = now();
        self.owned(agent)
            .into_iter()
            .flatten()
            .filter(move |(row, sent)| {
                *sent
                    && row.alert.is_some_and(|due| due <= time)
                    && !row.fetched
                    && self.answer(&row.message).is_none()
            })
            .map(|(row, _)| row)
    }

    fn history_row(&self, row: &Mail, sent: bool, full: bool) -> Value {
        let m = &row.message;
        let mut value = json!({
            "id":m.id, "from":m.from, "to":m.to, "created":m.created,
            "direction": if sent {"sent"} else {"received"},
            "status":row.status, "receipt":self.receipt(row),
            "asked":m.asked, "reply_to":m.reply_to,
        });
        if full {
            value["body"] = json!(m.body);
        } else {
            let mut preview: String = m
                .body
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(120)
                .collect();
            if preview.len() < m.body.len() {
                preview.push('…');
            }
            value["preview"] = json!(preview);
        }
        value
    }

    pub fn history(
        &self,
        caller: &Agent,
        filters: Filters,
        query: Option<String>,
    ) -> Result<Value> {
        let cutoff = filters.cutoff()?;
        let needle = if let Some(q) = query {
            ensure!(
                !q.trim().is_empty() && q.len() <= 8192,
                "expected 1–8192 bytes of search text"
            );
            Some(q.to_lowercase())
        } else {
            None
        };
        let mut owned: Vec<_> = self.owned(caller)?.rev().collect();
        fn peer(m: &Message, sent: bool) -> &str {
            if sent { &m.to } else { &m.from }
        }
        if let Some(address) = filters.with {
            let target = if address.contains('@') {
                address
            } else {
                let matches: BTreeSet<_> = owned
                    .iter()
                    .map(|(row, sent)| peer(&row.message, *sent))
                    .filter(|addr| {
                        addr.split_once('@')
                            .is_some_and(|(name, _)| name == address)
                    })
                    .collect();
                ensure!(
                    matches.len() <= 1,
                    "ambiguous historical peer. Use name@host"
                );
                let Some(addr) = matches.first() else {
                    return Ok(json!([]));
                };
                addr.to_string()
            };
            owned.retain(|(row, sent)| peer(&row.message, *sent) == target);
        }
        owned.retain(|(row, _)| {
            row.message.created >= cutoff
                && needle
                    .as_ref()
                    .is_none_or(|q| row.message.body.to_lowercase().contains(q))
        });
        // Stable sort preserves reverse insertion order within each second.
        owned.sort_by_key(|(row, _)| std::cmp::Reverse(row.message.created));
        Ok(Value::Array(
            owned
                .into_iter()
                .skip(filters.offset)
                .take(filters.limit)
                .map(|(row, sent)| self.history_row(row, sent, false))
                .collect(),
        ))
    }

    pub fn read_history(&self, caller: &Agent, id: &str) -> Result<Value> {
        ensure!(uid(id), "expected a message ID");
        let mut rows = self.owned(caller)?.filter(|(row, _)| row.message.id == id);
        let (row, sent) = rows.next().context("no such message in your history")?;
        ensure!(rows.next().is_none(), "ambiguous message ID");
        Ok(self.history_row(row, sent, true))
    }
}
