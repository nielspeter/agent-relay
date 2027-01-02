//! Only a local registration can access its history. Neither durable identities
//! nor prior session IDs are ever advertised to peers.
use crate::{
    core::{Agent, Disk, RETENTION, ReplyRoutes, now, uid, valid},
    mail::{COLUMNS, Mail},
    store::{Arg, Store},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, PartialEq)]
struct Identity {
    name: String,
    sessions: BTreeSet<String>,
    retired: Option<u64>,
    removal_reason: Option<String>,
    adapter: Option<String>,
    // The Claude Code conversation that last used this identity. Never
    // advertised to peers.
    conversation: Option<String>,
}

#[derive(Clone, Default)]
pub struct Identities(BTreeMap<String, Identity>);

impl Identities {
    fn owner(&self, session: &str) -> Option<&Identity> {
        self.0.values().find(|p| p.sessions.contains(session))
    }

    pub fn load(store: &Store) -> Result<Self> {
        let rows = store.query(
            "SELECT id, name, retired, removal_reason, adapter, conversation FROM identities",
            &[],
            |r| {
                let identity = Identity {
                    name: r.text(1)?,
                    sessions: BTreeSet::new(),
                    retired: r.time(2),
                    removal_reason: r.maybe(3)?,
                    adapter: r.maybe(4)?,
                    conversation: r.maybe(5)?,
                };
                Ok((r.text(0)?, identity))
            },
        )?;
        let mut all: BTreeMap<_, _> = rows.into_iter().collect();
        store.each(
            "SELECT identity, session FROM identity_sessions",
            &[],
            |r| {
                let identity = all.get_mut(&r.text(0)?).context("session of no identity")?;
                identity.sessions.insert(r.text(1)?);
                Ok(true)
            },
        )?;
        Ok(Self(all))
    }

    // Write only the identities and sessions that differ.
    pub fn save(&self, old: &Self, store: &Store) -> Result<()> {
        let none = BTreeSet::new();
        for (key, before) in &old.0 {
            let now = self.0.get(key);
            for session in before
                .sessions
                .difference(now.map_or(&none, |p| &p.sessions))
            {
                let sql = "DELETE FROM identity_sessions WHERE session=?1";
                store.run(sql, &[session.into()])?;
            }
            if now.is_none() {
                store.run("DELETE FROM identities WHERE id=?1", &[key.into()])?;
            }
        }
        for (key, p) in &self.0 {
            let before = old.0.get(key);
            if before == Some(p) {
                continue;
            }
            store.run(
                "INSERT INTO identities (id, name, retired, removal_reason, adapter, conversation)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (id) DO UPDATE
                 SET name=?2, retired=?3, removal_reason=?4, adapter=?5, conversation=?6",
                &[
                    key.into(),
                    (&p.name).into(),
                    p.retired.into(),
                    (&p.removal_reason).into(),
                    (&p.adapter).into(),
                    (&p.conversation).into(),
                ],
            )?;
            for session in p.sessions.difference(before.map_or(&none, |p| &p.sessions)) {
                let sql = "INSERT INTO identity_sessions (session, identity) VALUES (?1, ?2)";
                store.run(sql, &[session.into(), key.into()])?;
            }
        }
        Ok(())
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

    pub fn prune(&mut self, keep: &BTreeSet<String>, time: u64) {
        self.0.retain(|_, p| {
            p.sessions.retain(|sid| keep.contains(sid));
            !p.sessions.is_empty() || p.retired.is_none_or(|t| time.saturating_sub(t) < RETENTION)
        });
    }

    fn list(&self, activity: &BTreeMap<String, Activity>) -> Value {
        let mut profiles: Vec<_> = self.0.iter().collect();
        profiles.sort_by_key(|(_, p)| (&p.name, p.retired.is_some(), std::cmp::Reverse(p.retired)));
        let rows = profiles.into_iter().map(|(key, p)| {
            let seen = activity.get(key);
            json!({
                "id":key,"name":p.name,"active":p.retired.is_none(),"retired_at":p.retired,
                "adapter":p.adapter,"message_count":seen.map_or(0, |a| a.count),
                "last_activity":seen.map(|a| a.last),"last_message_id":seen.map(|a| &a.id)
            })
        });
        Value::Array(rows.collect())
    }
}

struct Activity {
    count: usize,
    last: u64,
    id: String,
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

// Messages of the identity behind session ?1 on host ?2, sent after ?3. Peers
// choose their own session IDs, which must never confer local history access.
const HISTORY: &str = "
    WITH mine AS (
      SELECT session FROM identity_sessions WHERE identity=
        (SELECT identity FROM identity_sessions WHERE session=?1)
    ), owned AS (
      SELECT *, sender_host=?2 AND sender_session IN mine AS sent FROM messages
      WHERE created>?3 AND (sender_host=?2 AND sender_session IN mine
                            OR recipient_host=?2 AND recipient_session IN mine)
    ), history AS (
      SELECT *, CASE WHEN sent THEN recipient ELSE sender END AS peer FROM owned
    )";

impl Disk {
    pub fn owns_endpoint(&self, agent: &Agent, row: &Mail, sent: bool) -> bool {
        let (address, session) = row.message.endpoint(sent);
        let Some((name, host)) = address.split_once('@') else {
            return false;
        };
        host == self.host
            && name == agent.name
            && (session == agent.session
                || ((row.recoverable() || row.unread_answer(sent))
                    && self
                        .identities
                        .owner(&agent.session)
                        .is_some_and(|owner| owner.sessions.contains(session))))
    }

    pub fn reply_routes(&self, peer: &str) -> Result<ReplyRoutes> {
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
            return Ok(routes);
        }
        // Only what is needed to match, without the message itself.
        self.mail.store.each(
            "SELECT id, sender_host=?1, CASE WHEN sender_host=?1 THEN sender ELSE recipient END,
                    CASE WHEN sender_host=?1 THEN sender_session ELSE recipient_session END
             FROM messages WHERE status='submitted' AND reply_to IS NULL AND created>?3
             AND ?2=CASE WHEN sender_host=?1 THEN recipient_host ELSE sender_host END",
            &[(&self.host).into(), peer.into(), oldest().into()],
            |row| {
                if let Some(agent) = previous.get(row.text(3)?.as_str())
                    && row.text(2)?.split_once('@') == Some((&agent.name, &self.host))
                {
                    let map = if row.int(1) != 0 {
                        &mut routes.sent
                    } else {
                        &mut routes.received
                    };
                    map.insert(row.text(0)?, agent.session.clone());
                }
                Ok(true)
            },
        )?;
        Ok(routes)
    }

    pub fn receipt(&self, mail: &Mail) -> Result<Value> {
        Ok(if self.answer(&mail.message)?.is_some() {
            json!("answered")
        } else if mail.fetched {
            json!("received")
        } else {
            json!(mail.status)
        })
    }

    pub fn list_identities(&self) -> Result<Value> {
        // Count only the local side of a message. The other host chooses
        // its own session IDs, which can overlap with local ones.
        let mut activity = BTreeMap::<String, Activity>::new();
        self.mail.store.each(
            "SELECT identity, id, created FROM (
               SELECT seq, id, created, sender_session AS session FROM messages
               WHERE sender_host=?1
               UNION ALL SELECT seq, id, created, recipient_session FROM messages
               WHERE recipient_host=?1
             ) JOIN identity_sessions USING (session) WHERE created>?2 ORDER BY created, seq",
            &[(&self.host).into(), oldest().into()],
            |row| {
                let count = activity.get(&row.text(0)?).map_or(0, |a| a.count);
                let latest = Activity {
                    count: count + 1,
                    last: row.time(2).unwrap_or_default(),
                    id: row.text(1)?,
                };
                activity.insert(row.text(0)?, latest);
                Ok(true)
            },
        )?;
        Ok(self.identities.list(&activity))
    }

    fn owner(&self, caller: &Agent) -> Result<&Identity> {
        ensure!(
            self.available(&caller.name) == Some(caller),
            "registration changed"
        );
        let owner = self.identities.owner(&caller.session);
        owner.context("no local identity")
    }

    // Messages this identity sent, now or before a resume, that failed
    // without anyone reading or answering them.
    pub fn failures(&self, agent: &Agent) -> Result<Vec<Mail>> {
        let Ok(owner) = self.owner(agent) else {
            return Ok(vec![]);
        };
        let mut rows = self.mail.select(
            "fetched=0 AND alert<=?1 AND sender_host=?2 AND created>?3",
            &[now().into(), (&self.host).into(), oldest().into()],
        )?;
        rows.retain(|row| owner.sessions.contains(&row.message.src));
        let mut failed = Vec::new();
        for row in rows {
            if self.answer(&row.message)?.is_none() {
                failed.push(row);
            }
        }
        Ok(failed)
    }

    fn history_row(&self, row: &Mail, sent: bool, full: bool) -> Result<Value> {
        let m = &row.message;
        let mut value = json!({
            "id":m.id, "from":m.from, "to":m.to, "created":m.created,
            "direction": if sent {"sent"} else {"received"},
            "status":row.status, "receipt":self.receipt(row)?,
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
        Ok(value)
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
        self.owner(caller)?;
        let store = &self.mail.store;
        let oldest = oldest();
        let mine = || [(&caller.session).into(), (&self.host).into(), oldest.into()];
        let peer = match filters.with {
            Some(name) if !name.contains('@') => {
                let sql = format!(
                    "{HISTORY} SELECT DISTINCT peer FROM history
                     WHERE substr(peer, 1, instr(peer, '@') - 1)=?4"
                );
                let args: Vec<Arg> = mine().into_iter().chain([(&name).into()]).collect();
                let mut peers = store.query(&sql, &args, |row| row.text(0))?;
                ensure!(peers.len() <= 1, "ambiguous historical peer. Use name@host");
                let Some(peer) = peers.pop() else {
                    return Ok(json!([]));
                };
                Some(peer)
            }
            exact => exact,
        };
        let sql = format!(
            "{HISTORY} SELECT {COLUMNS}, sent FROM history
             WHERE created>=?4 AND (?5 IS NULL OR peer=?5) ORDER BY created DESC, seq DESC"
        );
        let args: Vec<Arg> = mine()
            .into_iter()
            .chain([cutoff.into(), (&peer).into()])
            .collect();
        // Read one message at a time and stop when the page is full.
        let mut skip = filters.offset;
        let mut page = Vec::new();
        store.each(&sql, &args, |row| {
            let mail = Mail::read(row)?;
            let body = &mail.message.body;
            if needle
                .as_ref()
                .is_some_and(|q| !body.to_lowercase().contains(q))
            {
                return Ok(true);
            }
            if skip > 0 {
                skip -= 1;
                return Ok(true);
            }
            page.push(self.history_row(&mail, row.int(6) != 0, false)?);
            Ok(page.len() < filters.limit)
        })?;
        Ok(Value::Array(page))
    }

    pub fn read_history(&self, caller: &Agent, id: &str) -> Result<Value> {
        ensure!(uid(id), "expected a message ID");
        self.owner(caller)?;
        let rows = self.mail.store.query(
            &format!("{HISTORY} SELECT {COLUMNS}, sent FROM history WHERE id=?4"),
            &[
                (&caller.session).into(),
                (&self.host).into(),
                oldest().into(),
                id.into(),
            ],
            |row| Ok((Mail::read(row)?, row.int(6) != 0)),
        )?;
        ensure!(rows.len() <= 1, "ambiguous message ID");
        let (row, sent) = rows.first().context("no such message in your history")?;
        self.history_row(row, *sent, true)
    }
}

// History ends here even if old messages have not been removed yet.
fn oldest() -> u64 {
    now().saturating_sub(RETENTION)
}
