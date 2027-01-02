use crate::{
    history::Identities,
    mail::{Mail, Mailbox},
    store::Store,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    io::Read,
    path::Path,
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

pub type Shared = Rc<RefCell<Core>>;
pub type Directory = BTreeMap<String, Agent>;
pub const TTL: u64 = 86400;
pub const RETENTION: u64 = 7 * TTL;
// Time for the recipient's host to report an expiry before we stop waiting.
pub const RECEIPT_GRACE: u64 = 300;
pub const CAP: usize = 1024;
const MAX_PENDING: usize = 64;

pub fn random() -> Result<String> {
    let mut bytes = [0; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .context("cannot read OS randomness")?;
    Ok(hex::encode(bytes))
}
pub fn id() -> Result<String> {
    Ok(random()?[..32].to_owned())
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}
pub fn uid(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|x| x.is_ascii_hexdigit())
}
pub fn validate_body(s: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty() && s.len() <= 8192 && !s.chars().any(|c| c.is_control() && c != '\n'),
        "use 1–8192 bytes of text without terminal controls"
    );
    Ok(())
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Agent {
    pub name: String,
    pub session: String,
    pub provider: String,
    pub adapter: String,
    pub state: String,
}
impl Agent {
    pub fn inbox_only(&self) -> bool {
        matches!(self.adapter.as_str(), "manual" | "terminal")
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            uid(&self.session)
                && [&self.name, &self.provider, &self.adapter, &self.state]
                    .iter()
                    .all(|v| valid(v)),
            "invalid agent"
        );
        Ok(())
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Registration {
    pub agent: Agent,
    pub binding: String,
}

#[derive(Clone, PartialEq)]
pub struct Trust {
    pub key: String,
    pub node: Option<String>,
    pub ssh: Option<String>,
    pub pinned: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    Queued,
    Submitting,
    Submitted,
    Uncertain,
    Expired,
    Rejected,
}
impl Status {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Queued => "queued",
            Self::Submitting => "submitting",
            Self::Submitted => "submitted",
            Self::Uncertain => "uncertain",
            Self::Expired => "expired",
            Self::Rejected => "rejected",
        }
    }
    pub fn waiting(self) -> bool {
        matches!(self, Self::Pending | Self::Queued)
    }
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Message {
    pub id: String,
    pub from: String,
    pub to: String,
    pub src: String,
    pub dst: String,
    pub body: String,
    pub asked: bool,
    pub reply_to: Option<String>,
    pub created: u64,
}
impl Message {
    pub fn sender(&self) -> &str {
        self.from.split_once('@').map(|x| x.1).unwrap_or("")
    }
    pub fn recipient(&self) -> &str {
        self.to.split_once('@').map(|x| x.1).unwrap_or("")
    }
    pub fn endpoint(&self, sent: bool) -> (&str, &str) {
        if sent {
            (&self.from, &self.src)
        } else {
            (&self.to, &self.dst)
        }
    }
}
// Sent only to the peer that already participated in each exchange.
// Keys are original message IDs. Values are current delivery sessions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReplyRoutes {
    pub sent: BTreeMap<String, String>,
    pub received: BTreeMap<String, String>,
}

/// What the daemon stores. The short lists are also kept in memory because it
/// checks them several times a second. Messages stay in the database.
#[derive(Clone)]
pub struct Disk {
    pub host: String,
    pub identity: String,
    pub trust: BTreeMap<String, Trust>,
    pub regs: BTreeMap<String, Registration>,
    pub identities: Identities,
    pub mail: Mailbox,
}

impl Disk {
    fn load(store: Store) -> Result<Self> {
        let setting = |key: &str| -> Result<String> {
            let rows = store.query(
                "SELECT value FROM settings WHERE key=?1",
                &[key.into()],
                |row| row.text(0),
            )?;
            rows.into_iter().next().context("incomplete relay database")
        };
        let trust = store.query("SELECT host, key, node, ssh, pinned FROM peers", &[], |r| {
            let peer = Trust {
                key: r.text(1)?,
                node: r.maybe(2)?,
                ssh: r.maybe(3)?,
                pinned: r.maybe(4)?,
            };
            Ok((r.text(0)?, peer))
        })?;
        let regs = store.query(
            "SELECT name, session, provider, adapter, state, binding FROM agents",
            &[],
            |r| {
                let agent = Agent {
                    name: r.text(0)?,
                    session: r.text(1)?,
                    provider: r.text(2)?,
                    adapter: r.text(3)?,
                    state: r.text(4)?,
                };
                let binding = r.text(5)?;
                Ok((agent.name.clone(), Registration { agent, binding }))
            },
        )?;
        Ok(Self {
            host: setting("host")?,
            identity: setting("identity")?,
            trust: trust.into_iter().collect(),
            regs: regs.into_iter().collect(),
            identities: Identities::load(&store)?,
            mail: Mailbox::new(store),
        })
    }

    // Save the short lists. Only entries that differ are written.
    fn save(&self, old: &Self) -> Result<()> {
        let store = &self.mail.store;
        for host in old.trust.keys().filter(|k| !self.trust.contains_key(*k)) {
            store.run("DELETE FROM peers WHERE host=?1", &[host.into()])?;
        }
        for (host, p) in &self.trust {
            if old.trust.get(host) != Some(p) {
                store.run(
                    "INSERT INTO peers (host, key, node, ssh, pinned) VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (host) DO UPDATE SET key=?2, node=?3, ssh=?4, pinned=?5",
                    &[
                        host.into(),
                        (&p.key).into(),
                        (&p.node).into(),
                        (&p.ssh).into(),
                        (&p.pinned).into(),
                    ],
                )?;
            }
        }
        for name in old.regs.keys().filter(|k| !self.regs.contains_key(*k)) {
            store.run("DELETE FROM agents WHERE name=?1", &[name.into()])?;
        }
        for (name, r) in &self.regs {
            if old.regs.get(name) != Some(r) {
                store.run(
                    "INSERT INTO agents (name, session, provider, adapter, state, binding)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT (name) DO UPDATE
                     SET session=?2, provider=?3, adapter=?4, state=?5, binding=?6",
                    &[
                        name.into(),
                        (&r.agent.session).into(),
                        (&r.agent.provider).into(),
                        (&r.agent.adapter).into(),
                        (&r.agent.state).into(),
                        (&r.binding).into(),
                    ],
                )?;
            }
        }
        self.identities.save(&old.identities, store)
    }

    pub fn available(&self, name: &str) -> Option<&Agent> {
        self.regs
            .get(name)
            .map(|r| &r.agent)
            .filter(|a| a.state != "unavailable")
    }
    pub fn verifying(&self, session: &str) -> bool {
        self.regs
            .values()
            .any(|r| r.agent.session == session && r.agent.state == "unavailable")
    }
    pub fn directory(&self) -> Directory {
        self.regs
            .keys()
            .filter_map(|k| self.available(k).map(|a| (k.clone(), a.clone())))
            .collect()
    }
    // Remove old messages and identities, and give up on undelivered messages.
    fn expire(&mut self) -> Result<()> {
        let t = now();
        self.mail.drop_older_than(t.saturating_sub(RETENTION))?;
        let mut keep = self.mail.sessions(&self.host)?;
        keep.extend(self.regs.values().map(|r| r.agent.session.clone()));
        self.identities.prune(&keep, t);
        let waiting = "status IN ('pending', 'queued') AND created<=?1";
        for mut m in self.mail.select(waiting, &[t.saturating_sub(TTL).into()])? {
            if m.message.recipient() == self.host {
                m.settle(&self.host, Status::Expired)
            } else if t.saturating_sub(m.message.created) >= TTL + RECEIPT_GRACE {
                m.settle(&self.host, Status::Uncertain)
            } else {
                continue;
            }
            self.mail.update(&m)?;
        }
        Ok(())
    }
    fn unpublish(&mut self, name: &str, reason: &str) -> Result<()> {
        if let Some(r) = self.regs.remove(name) {
            self.identities.retire(&r.agent, reason);
            // Another host may already hold what this agent sent there.
            // Only its receipt can settle those messages. An answer waits
            // until it expires, in case its asker's identity comes back.
            for mut m in self.mail.select(
                "status IN ('pending', 'queued') AND recipient_host=?1 AND reply_to IS NULL
                 AND (recipient_session=?2 OR (sender_host=?1 AND sender_session=?2))",
                &[(&self.host).into(), (&r.agent.session).into()],
            )? {
                m.settle(&self.host, Status::Rejected);
                self.mail.update(&m)?;
            }
        }
        Ok(())
    }
    fn insert(
        &mut self,
        msg: Message,
        status: Status,
        original_sessions: Option<(String, String)>,
    ) -> Result<()> {
        let row = Mail::new(msg, status, original_sessions);
        let msg = &row.message;
        // An answer proves the request arrived, so it needs no further notice.
        if let Some(question) = &msg.reply_to {
            let waiting = "id=?1 AND status IN ('pending', 'queued')";
            for mut request in self.mail.select(waiting, &[question.into()])? {
                if row.answers(&request.message) {
                    request.status = Status::Submitted;
                    self.mail.update(&request)?;
                }
            }
        }
        // Both directions share a limit for this pair of hosts.
        let waiting = self.mail.count(
            "status IN ('pending', 'queued')
             AND ((sender_host=?1 AND recipient_host=?2)
               OR (sender_host=?2 AND recipient_host=?1))",
            &[msg.sender().into(), msg.recipient().into()],
        )?;
        ensure!(waiting < MAX_PENDING, "peer queue full");
        // Keep the newest messages.
        let count = self.mail.count("true", &[])?;
        if count >= CAP {
            self.mail.drop_oldest(count + 1 - CAP)?;
        }
        self.mail.insert(&row)
    }
    // A reply that failed before anyone read it leaves the question open.
    // So does one another host never confirmed. That host refuses a second
    // answer if the first did arrive.
    pub fn answer(&self, question: &Message) -> Result<Option<Message>> {
        let rows = self.mail.select("reply_to=?1", &[(&question.id).into()])?;
        Ok(rows
            .into_iter()
            .find(|m| {
                m.answers(question)
                    && (m.fetched
                        || match m.status {
                            Status::Rejected | Status::Expired => false,
                            Status::Uncertain => m.message.recipient() == self.host,
                            _ => true,
                        })
            })
            .map(|m| m.message))
    }
}

pub struct Link {
    pub tag: String,
    pub transport: String,
    pub agents: Directory,
    pub routes: Option<ReplyRoutes>,
    pub ready: bool,
    pub cancel: tokio::sync::oneshot::Sender<()>,
}
#[derive(Clone, Serialize, Debug)]
pub struct Candidate {
    pub name: String,
    pub ip: std::net::Ipv4Addr,
    pub online: bool,
}
pub struct Core {
    pub disk: Disk,
    // Only live local API calls can consume replies instead of the adapter.
    // After a restart every queued reply is eligible for prompt delivery.
    pub waiting_asks: BTreeMap<String, String>,
    // Counts stored changes, so that peer links need not look again without one.
    pub revision: u64,
    pub links: BTreeMap<String, Link>,
    pub candidates: BTreeMap<String, Candidate>,
    pub tailscale_error: Option<String>,
}
impl Core {
    pub fn open(path: &Path, host: Option<String>) -> Result<Shared> {
        if let Some(host) = &host {
            ensure!(valid(host), "invalid host name");
        }
        let disk = Disk::load(Store::open(path, host.as_deref())?)?;
        ensure!(
            host.is_none_or(|h| h == disk.host),
            "host name differs from existing database"
        );
        let mut core = Self {
            disk,
            revision: 0,
            waiting_asks: BTreeMap::new(),
            links: BTreeMap::new(),
            candidates: BTreeMap::new(),
            tailscale_error: None,
        };
        // Nothing is certain after a restart until each adapter checks again.
        core.edit(|d| {
            for r in d.regs.values_mut() {
                if r.agent.adapter != "manual" {
                    r.agent.state = "unavailable".into()
                }
            }
            for mut m in d.mail.select("status='submitting'", &[])? {
                m.settle(&d.host, Status::Uncertain);
                d.mail.update(&m)?;
            }
            Ok(())
        })?;
        Ok(Rc::new(RefCell::new(core)))
    }
    // Every change also removes what is too old. A state transition becomes
    // observable only after SQLite commits it.
    pub fn edit<T>(&mut self, f: impl FnOnce(&mut Disk) -> Result<T>) -> Result<T> {
        let mut next = self.disk.clone();
        let store = self.disk.mail.store.clone();
        let (result, changed) = store.transaction(|| {
            next.expire()?;
            let result = f(&mut next)?;
            next.save(&self.disk)?;
            Ok(result)
        })?;
        self.disk = next;
        self.revision += u64::from(changed);
        Ok(result)
    }
    pub fn publish(
        &mut self,
        reg: &Registration,
        resume: bool,
        selected: Option<&str>,
    ) -> Result<()> {
        reg.agent.check()?;
        self.edit(|d| {
            ensure!(d.regs.len() < 128, "directory full");
            ensure!(
                !d.regs.contains_key(&reg.agent.name),
                "name taken. Choose a different name"
            );
            ensure!(
                reg.agent.adapter == "manual"
                    || !d.regs.values().any(|r| r.agent.adapter == reg.agent.adapter
                        && if reg.agent.adapter == "herdr" {
                            crate::herdr::pane(r) == crate::herdr::pane(reg)
                        } else {
                            r.binding == reg.binding
                        }),
                "session already registered"
            );
            d.identities.bind(&reg.agent, resume, selected)?;
            d.regs.insert(reg.agent.name.clone(), reg.clone());
            Ok(())
        })
    }
    // An adapter can be awaiting I/O when a new session takes the name.
    pub fn unpublish(&mut self, reg: &Registration, reason: &'static str) -> Result<()> {
        let name = &reg.agent.name;
        if self.disk.regs.get(name) != Some(reg) {
            return Ok(());
        }
        self.edit(|d| d.unpublish(name, reason))?;
        eprintln!(
            "unpublished {name}@{} ({}): {reason}",
            self.disk.host, reg.agent.adapter
        );
        Ok(())
    }
    // Expand short names only at the local command boundary. Peer frames and
    // persisted messages always use a complete, unambiguous address.
    pub fn qualify(&self, target: &str) -> Result<String> {
        if let Some((name, host)) = target.split_once('@') {
            ensure!(valid(name) && valid(host), "expected name or name@host");
            return Ok(target.to_owned());
        }
        ensure!(valid(target), "expected name or name@host");
        let mut matches = Vec::new();
        if self.disk.available(target).is_some() {
            matches.push(format!("{target}@{}", self.disk.host));
        }
        for (host, link) in &self.links {
            if link.ready && link.agents.contains_key(target) {
                matches.push(format!("{target}@{host}"));
            }
        }
        match matches.len() {
            0 => bail!("no available agent named {target}"),
            1 => Ok(matches.remove(0)),
            _ => bail!(
                "ambiguous agent {target}. Choose one of {}",
                matches.join(", ")
            ),
        }
    }

    pub fn resolve(&self, address: &str) -> Result<Agent> {
        let (name, host) = address
            .split_once('@')
            .context("missing host in routed address")?;
        let agent = if host == self.disk.host {
            self.disk.available(name)
        } else {
            self.links
                .get(host)
                .filter(|l| l.ready)
                .and_then(|l| l.agents.get(name))
        };
        agent.cloned().context("agent offline or unpublished")
    }
    // A replacement may participate only after explicit recovery on its
    // own host. Require the original address as well as that host's evidence.
    fn reply_sessions(
        &self,
        old: &Mail,
        responder: &Agent,
        requester: &Agent,
    ) -> Result<Option<(String, String)>> {
        let q = &old.message;
        ensure!(q.reply_to.is_none(), "cannot reply to a reply");
        ensure!(
            now().saturating_sub(q.created) < RETENTION
                && !matches!(old.status, Status::Expired | Status::Rejected),
            "message no longer eligible"
        );
        ensure!(self.disk.answer(q)?.is_none(), "already answered");
        if responder.session == q.dst && requester.session == q.src {
            return Ok(None);
        }
        for (agent, sent) in [(responder, false), (requester, true)] {
            let (address, session) = q.endpoint(sent);
            let (name, host) = address.split_once('@').context("missing host")?;
            ensure!(name == agent.name, "reply address changed");
            if host == self.disk.host {
                ensure!(
                    self.disk.owns_endpoint(agent, old, sent),
                    "reply session mismatch"
                );
            } else {
                let routes = self
                    .links
                    .get(host)
                    .and_then(|l| l.routes.as_ref())
                    .context("peer does not support recovered replies")?;
                let map = if sent { &routes.sent } else { &routes.received };
                ensure!(
                    session == agent.session || map.get(&q.id) == Some(&agent.session),
                    "reply session mismatch. The peer must resume the original identity"
                );
            }
        }
        Ok(Some((q.src.clone(), q.dst.clone())))
    }

    // A notice about open questions is an ordinary message from the asked
    // agent. It goes only where the answer itself could still go.
    pub fn notify_asker(&mut self, questions: &[Mail], body: String) -> Result<Message> {
        let q = &questions.first().context("no question")?.message;
        let name = q.to.split_once('@').context("missing host")?.0;
        let agent = self.disk.available(name).cloned();
        let agent = agent.context("agent unpublished")?;
        let asker = self.resolve(&q.from)?;
        for old in questions {
            self.reply_sessions(old, &agent, &asker)?;
        }
        self.send(&agent, &q.from, body, false, None)
    }

    pub fn send(
        &mut self,
        src: &Agent,
        address: &str,
        body: String,
        asked: bool,
        reply: Option<&Mail>,
    ) -> Result<Message> {
        validate_body(&body)?;
        let dest = self.resolve(address)?;
        ensure!(
            self.disk.available(&src.name) == Some(src),
            "sender changed"
        );
        ensure!(src.session != dest.session, "cannot send to yourself");
        let original_sessions = if let Some(old) = reply {
            ensure!(
                old.message.from == address && old.message.recipient() == self.disk.host,
                "reply address mismatch"
            );
            self.reply_sessions(old, src, &dest)?
        } else {
            None
        };
        let m = Message {
            id: id()?,
            from: format!("{}@{}", src.name, self.disk.host),
            to: address.into(),
            src: src.session.clone(),
            dst: dest.session.clone(),
            body,
            asked,
            reply_to: reply.map(|v| v.message.id.clone()),
            created: now(),
        };
        let state = if m.recipient() != self.disk.host {
            Status::Pending
        } else if dest.inbox_only() {
            Status::Submitted
        } else {
            Status::Queued
        };
        self.edit(|d| d.insert(m.clone(), state, original_sessions))?;
        Ok(m)
    }
    pub fn receive(&mut self, host: &str, m: Message) -> Result<Status> {
        ensure!(
            uid(&m.id) && m.sender() == host && m.recipient() == self.disk.host,
            "invalid routing"
        );
        let known = "id=?1 AND sender_host=?2";
        let known = self
            .disk
            .mail
            .select(known, &[(&m.id).into(), host.into()])?;
        if let Some(old) = known.first() {
            ensure!(old.message == m, "conflicting duplicate");
            return Ok(old.status);
        }
        validate_body(&m.body)?;
        ensure!(
            m.created <= now() + 120 && now().saturating_sub(m.created) < TTL,
            "stale message"
        );
        let source = self.resolve(&m.from)?;
        ensure!(source.session == m.src, "unknown sender");
        if self.disk.verifying(&m.dst) {
            return Ok(Status::Pending);
        }
        let target = self.resolve(&m.to)?;
        ensure!(target.session == m.dst, "recipient replaced");
        let original_sessions = if let Some(rid) = &m.reply_to {
            ensure!(uid(rid) && !m.asked, "invalid reply");
            let original = self.disk.mail.select(
                "id=?1 AND sender=?2 AND recipient=?3",
                &[rid.into(), (&m.to).into(), (&m.from).into()],
            )?;
            let original = original.first().context("unknown question")?;
            self.reply_sessions(original, &source, &target)?
        } else {
            None
        };
        let status = if target.inbox_only() {
            Status::Submitted
        } else {
            Status::Queued
        };
        self.edit(|d| d.insert(m, status, original_sessions))?;
        Ok(status)
    }
}
