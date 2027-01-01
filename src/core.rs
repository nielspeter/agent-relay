use crate::store::Store;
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

pub fn random() -> String {
    let mut bytes = [0; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .expect("OS randomness");
    hex::encode(bytes)
}
pub fn id() -> String {
    random()[..32].to_owned()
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

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Registration {
    pub agent: Agent,
    pub binding: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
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
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Mail {
    pub message: Message,
    pub status: Status,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fetched: bool,
    // Pin an accepted recovered answer to its original pair locally. Never
    // change the live endpoints on the wire or trust a peer-supplied override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    original_sessions: Option<(String, String)>,
    // When to tell the local sender that this message failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert: Option<u64>,
}

impl Mail {
    pub fn answers(&self, question: &Message) -> bool {
        let m = &self.message;
        m.reply_to.as_ref() == Some(&question.id)
            && m.from == question.to
            && m.to == question.from
            && match &self.original_sessions {
                Some((src, dst)) => src == &question.src && dst == &question.dst,
                None => m.src == question.dst && m.dst == question.src,
            }
    }

    // Record a reported status. Only the first failure of a message that was still
    // on its way owes the sender a notice. A lost reply leaves its question open
    // instead. The delay lets a read receipt arrive first.
    pub fn settle(&mut self, host: &str, status: Status) {
        let active = self.status.waiting() || self.status == Status::Submitting;
        self.status = status;
        if status == Status::Submitted {
            self.alert = None;
        } else if active
            && !status.waiting()
            && self.message.sender() == host
            && self.message.reply_to.is_none()
        {
            let delay = if status == Status::Uncertain { 60 } else { 5 };
            self.alert = Some(now() + delay);
        }
    }

    // The recipient's host decides the outcome, so its final receipt also
    // replaces a local guess. Nothing undoes a submission.
    pub fn corrected_by(&self, receipt: Status) -> bool {
        self.status != receipt
            && match self.status {
                Status::Submitted => false,
                Status::Pending => true,
                _ => !receipt.waiting(),
            }
    }

    pub fn recoverable(&self) -> bool {
        self.message.reply_to.is_none()
            && self.status == Status::Submitted
            && now().saturating_sub(self.message.created) < RETENTION
    }
}

// Sent only to the peer that already participated in each exchange.
// Keys are original message IDs. Values are current delivery sessions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReplyRoutes {
    pub sent: BTreeMap<String, String>,
    pub received: BTreeMap<String, String>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Disk {
    pub host: String,
    pub identity: String,
    pub trust: BTreeMap<String, Trust>,
    pub regs: BTreeMap<String, Registration>,
    pub mail: Vec<Mail>,
    #[serde(default)]
    pub identities: crate::history::Identities,
}

impl Disk {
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
    pub fn expire(&mut self) {
        let t = now();
        self.mail
            .retain(|m| t.saturating_sub(m.message.created) < RETENTION);
        let mut keep = self
            .regs
            .values()
            .map(|r| r.agent.session.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        for row in &self.mail {
            let m = &row.message;
            if m.sender() == self.host {
                keep.insert(&m.src);
            }
            if m.recipient() == self.host {
                keep.insert(&m.dst);
            }
        }
        self.identities.prune(&keep, t);
        for m in &mut self.mail {
            let age = t.saturating_sub(m.message.created);
            if !m.status.waiting() || age < TTL {
                continue;
            }
            if m.message.recipient() == self.host {
                m.settle(&self.host, Status::Expired)
            } else if age >= TTL + RECEIPT_GRACE {
                m.settle(&self.host, Status::Uncertain)
            }
        }
    }
    fn unpublish(&mut self, name: &str, reason: &str) {
        if let Some(r) = self.regs.remove(name) {
            self.identities.retire(&r.agent, reason);
            // Another host may already hold what this agent sent there.
            // Only its receipt can settle those messages.
            for m in &mut self.mail {
                if m.status.waiting()
                    && m.message.recipient() == self.host
                    && (m.message.dst == r.agent.session
                        || (m.message.sender() == self.host && m.message.src == r.agent.session))
                {
                    m.settle(&self.host, Status::Rejected);
                }
            }
        }
    }
    fn insert(
        &mut self,
        msg: Message,
        status: Status,
        original_sessions: Option<(String, String)>,
    ) -> Result<()> {
        self.expire();
        let row = Mail {
            message: msg,
            status,
            fetched: false,
            original_sessions,
            alert: None,
        };
        // An answer proves the request arrived, so it needs no further notice.
        for request in &mut self.mail {
            if request.status.waiting() && row.answers(&request.message) {
                request.status = Status::Submitted;
            }
        }
        let msg = &row.message;
        let other = if msg.sender() == self.host {
            msg.recipient()
        } else {
            msg.sender()
        };
        ensure!(
            self.mail
                .iter()
                .filter(|m| m.status.waiting()
                    && (m.message.sender() == other || m.message.recipient() == other))
                .count()
                < MAX_PENDING,
            "peer queue full"
        );
        // Keep the newest messages, but never drop work still being delivered.
        while self.mail.len() >= CAP {
            let oldest = self
                .mail
                .iter()
                .position(|m| !m.status.waiting() && m.status != Status::Submitting)
                .context("history full of undelivered messages")?;
            self.mail.remove(oldest);
        }
        self.mail.push(row);
        Ok(())
    }
    // A reply that failed before anyone read it leaves the question open.
    // So does one another host never confirmed. That host refuses a second
    // answer if the first did arrive.
    pub fn answer(&self, question: &Message) -> Option<&Message> {
        self.mail
            .iter()
            .find(|m| {
                m.answers(question)
                    && (m.fetched
                        || match m.status {
                            Status::Rejected | Status::Expired => false,
                            Status::Uncertain => m.message.recipient() == self.host,
                            _ => true,
                        })
            })
            .map(|m| &m.message)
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
    store: Store,
    pub links: BTreeMap<String, Link>,
    pub candidates: BTreeMap<String, Candidate>,
    pub tailscale_error: Option<String>,
}
impl Core {
    pub fn open(path: &Path, host: Option<String>) -> Result<Shared> {
        let store = Store::open(path)?;
        let mut disk = match store.load()? {
            Some(d) => {
                ensure!(
                    host.as_ref().is_none_or(|h| *h == d.host),
                    "host name differs from existing database"
                );
                d
            }
            None => Disk {
                host: host.context("first start requires --host NAME")?,
                identity: id(),
                trust: BTreeMap::new(),
                regs: BTreeMap::new(),
                mail: vec![],
                identities: Default::default(),
            },
        };
        ensure!(valid(&disk.host), "invalid host name");
        for r in disk.regs.values_mut() {
            disk.identities.migrate(&r.agent)?;
            // Normalize old socket stamps before accepting any local calls,
            // including attempts to register the same inbox under another name.
            if r.agent.adapter == "claude"
                && let Ok(session) = serde_json::from_str::<crate::session::Session>(&r.binding)
                && let Ok(current) = session.verified()
            {
                r.binding = serde_json::to_string(&current)?;
            }
            if r.agent.adapter != "manual" {
                r.agent.state = "unavailable".into()
            }
        }
        for m in &mut disk.mail {
            if m.status == Status::Submitting {
                m.settle(&disk.host, Status::Uncertain)
            }
        }
        disk.expire();
        store.save(&disk)?;
        Ok(Rc::new(RefCell::new(Self {
            store,
            disk,
            waiting_asks: BTreeMap::new(),
            links: BTreeMap::new(),
            candidates: BTreeMap::new(),
            tailscale_error: None,
        })))
    }
    // A state transition becomes observable only after SQLite commits it.
    pub fn edit<T>(&mut self, f: impl FnOnce(&mut Disk) -> Result<T>) -> Result<T> {
        let mut next = self.disk.clone();
        let r = f(&mut next)?;
        if next != self.disk {
            self.store.save(&next)?;
            self.disk = next
        }
        Ok(r)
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
        self.edit(|d| {
            d.unpublish(name, reason);
            Ok(())
        })?;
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
        ensure!(self.disk.answer(q).is_none(), "already answered");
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
            id: id(),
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
        if let Some(old) = self
            .disk
            .mail
            .iter()
            .find(|r| r.message.id == m.id && r.message.sender() == host)
        {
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
        let target = self.resolve(&m.to)?;
        ensure!(target.session == m.dst, "recipient replaced");
        let original_sessions = if let Some(rid) = &m.reply_to {
            ensure!(uid(rid) && !m.asked, "invalid reply");
            let original = self
                .disk
                .mail
                .iter()
                .find(|row| {
                    let q = &row.message;
                    q.id == *rid && q.from == m.to && q.to == m.from
                })
                .context("unknown question")?;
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
