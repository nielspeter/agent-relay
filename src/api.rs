use crate::{core::*, herdr, history::Filters, link, session::Session};
use anyhow::{Context, Result, bail, ensure};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use tokio::{
    io::BufReader,
    net::UnixStream,
    time::{Duration, sleep, timeout},
};

const MAX_RESPONSE: usize = 24 * 1024 * 1024;
#[derive(Subcommand, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// List agents, including those published by connected peers.
    #[command(visible_alias = "list")]
    Agents,
    /// List paired hosts and Tailscale candidates.
    Peers,
    /// Check the daemon, connected peers and optional recipient without sending a message.
    Doctor {
        address: Option<String>,
        /// Query local Tailscale discovery without opening a listener or pairing.
        #[arg(long)]
        tailscale: bool,
    },
    /// Generate a private pairing key for a host. Transfer it securely once.
    Invite {
        host: String,
        #[arg(long)]
        node: Option<String>,
    },
    /// Accept a pairing key from stdin.
    Trust {
        host: String,
        #[arg(long)]
        node: Option<String>,
        #[arg(skip)]
        key: String,
    },
    /// Stop sharing with a host and remove its key.
    Revoke { host: String },
    /// Persist an SSH route to a paired host.
    Connect {
        #[arg(long)]
        ssh: String,
        #[arg(long)]
        peer: Option<String>,
    },
    /// Detect and publish this Herdr, Claude Code, Codex or terminal session.
    #[command(after_help = "Examples
  relay register reviewer          Start a fresh identity, even for a reused name
  relay register reviewer --resume Recover saved history and unanswered requests
  relay --native register reviewer --resume-id UUID
  relay --native whoami           Check a native registration inside Herdr
  relay register                   Use the Herdr workspace name
  relay register reviewer --pane w1:p2
  relay whoami                     Check the active identity
  relay status reviewer            Check the selected adapter

Automatic detection
  A manual RELAY_SESSION selects a mailbox for messaging. Otherwise Relay uses
  a Herdr pane, then a Claude inbox or Codex thread, then a terminal mailbox.
  Use --native on each command for the same Claude or Codex identity as MCP.
  Registration publishes the name to paired hosts. Use relay unregister NAME
  to remove it. A Codex thread stays registered after closing its terminal.")]
    // Older daemons must reject resume requests rather than ignore their flags.
    #[serde(rename = "register_v2", alias = "register")]
    Register {
        /// Resume the only saved identity with this name. Local operator only.
        #[arg(long, requires = "name")]
        #[serde(default)]
        resume: bool,
        /// Resume an inactive identity by UUID, optionally under a new name.
        #[arg(long, requires = "name", conflicts_with = "resume")]
        #[serde(default)]
        resume_id: Option<String>,
        /// Public agent name. Required outside Herdr.
        name: Option<String>,
        /// Create a persistent mailbox and print its private token.
        #[arg(long)]
        manual: bool,
        /// Select a Herdr pane from relay local.
        #[arg(long, conflicts_with = "manual")]
        pane: Option<String>,
    },
    /// List this host's durable identities for local recovery.
    Identities,
    /// Preview your retained incoming and outgoing messages, newest first.
    History {
        #[command(flatten)]
        filters: Filters,
        /// Filter by case-insensitive literal text anywhere in the body.
        #[arg(long)]
        grep: Option<String>,
    },
    /// Search your retained message bodies for literal text.
    Search {
        query: String,
        #[command(flatten)]
        filters: Filters,
    },
    /// Read one retained message without changing its receipt.
    Read { id: String },
    /// Unpublish an agent and reject outstanding queued work.
    Unregister { name: String },
    /// Identify this caller.
    Whoami,
    /// Look up a published agent by unique name or name@host.
    Status { address: String },
    /// Notify an agent without waiting. A reply wakes your agent.
    Send { address: String, body: String },
    /// Notify an agent and wait for the answer. A late reply wakes your agent.
    Ask {
        address: String,
        body: String,
        #[arg(long, default_value = "2m")]
        timeout: String,
        /// Return the message ID at once. The answer or a failed delivery wakes your agent.
        #[arg(long, conflicts_with = "timeout")]
        #[serde(default)]
        no_wait: bool,
    },
    /// Answer a send or ask once by ID. Relay returns it to the waiting call or wakes the sender.
    Reply { id: String, body: String },
    /// Read received messages, or outbound receipts with --sent.
    Inbox {
        /// Select one ID. Fetching one incoming row records a received receipt.
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        sent: bool,
    },
    /// Inspect local Herdr agents before selecting a pane for publication.
    Local,
}
#[derive(Serialize, Deserialize, Default)]
pub struct Caller {
    pub pane: Option<String>,
    pub token: Option<String>,
    pub session: Option<Session>,
}
impl Caller {
    pub fn current(action: &Action) -> Result<Self> {
        let var = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
        let pane = var("HERDR_PANE_ID");
        let token = var("RELAY_SESSION");
        let mut session = None;
        if pane.is_none()
            && token.is_none()
            && matches!(
                action,
                Action::Register {
                    manual: false,
                    pane: None,
                    ..
                } | Action::Whoami
                    | Action::Inbox { .. }
                    | Action::History { .. }
                    | Action::Search { .. }
                    | Action::Read { .. }
                    | Action::Send { .. }
                    | Action::Ask { .. }
                    | Action::Reply { .. }
            )
        {
            session = Some(Session::current()?);
        }
        Ok(Self {
            pane,
            token,
            session,
        })
    }
}

pub fn duration(raw: &str) -> Result<Duration> {
    let seconds = if let Some(m) = raw.strip_suffix('m') {
        m.parse::<u64>()?.saturating_mul(60)
    } else {
        raw.strip_suffix('s').unwrap_or(raw).parse::<u64>()?
    };
    ensure!((1..=3600).contains(&seconds), "timeout must be 1s to 60m");
    Ok(Duration::from_secs(seconds))
}

async fn caller(s: &Shared, who: &Caller) -> Result<Agent> {
    let native = who
        .session
        .as_ref()
        .and_then(|s| s.verified().ok())
        .map(|s| serde_json::to_string(&s))
        .transpose()?;
    let reg = s
        .borrow()
        .disk
        .regs
        .values()
        .find(|r| match &who.token {
            Some(token) => r.agent.adapter == "manual" && *token == r.binding,
            None if who.pane.is_some() => {
                r.agent.adapter == "herdr" && herdr::pane(r) == who.pane.as_deref()
            }
            None => matches!(r.agent.adapter.as_str(), "terminal" | "claude" | "codex")
                && native.as_ref() == Some(&r.binding),
        })
        .cloned()
        .context(match (&who.token, &who.pane) {
            (Some(_), _) => "unregistered caller. RELAY_SESSION selected a manual mailbox. For Claude or Codex, check relay --native whoami and use --native on each command.",
            (_, Some(_)) => "unregistered caller. HERDR_PANE_ID selected a Herdr pane. For Claude or Codex, check relay --native whoami and use --native on each command.",
            _ => "unregistered caller, run relay register NAME in the intended session",
        })?;
    if reg.agent.adapter == "herdr" {
        herdr::verify(&reg).await?;
    }
    ensure!(
        s.borrow().disk.regs.get(&reg.agent.name) == Some(&reg),
        "registration changed"
    );
    Ok(reg.agent)
}

fn row(host: &str, a: &Agent) -> Value {
    json!({"address":format!("{}@{}",a.name,host),"provider":a.provider,"adapter":a.adapter,"state":a.state})
}

fn pair(s: &Shared, host: String, node: Option<String>, key: String) -> Result<()> {
    ensure!(
        valid(&host) && key.len() == 64 && hex::decode(&key).is_ok(),
        "invalid host or pairing key"
    );
    ensure!(
        node.as_ref().is_none_or(|n| valid(n)),
        "invalid Tailscale node ID"
    );
    s.borrow_mut().edit(|d| {
        ensure!(
            host != d.host && !d.trust.contains_key(&host),
            "host already registered"
        );
        ensure!(
            !d.trust
                .values()
                .any(|p| p.key == key || node.is_some() && p.node == node),
            "duplicate pairing key or Tailscale node"
        );
        d.trust.insert(
            host,
            Trust {
                key,
                node,
                ssh: None,
                pinned: None,
            },
        );
        Ok(())
    })
}

async fn dispatch(
    s: &Shared,
    who: Caller,
    action: Action,
    waiting: &mut Option<WaitingAsk>,
) -> Result<Value> {
    use Action::*;
    let host = s.borrow().disk.host.clone();
    // A restarted session may call before the daemon has noticed it.
    if let Some(Session::Claude { path, .. }) = &who.session
        && let Err(e) = crate::session::restore(s, &crate::claude::running(), Some(path)).await
    {
        eprintln!("session restore: {e}");
    }
    match action {
        Doctor { address, tailscale } => Ok(crate::doctor::report(s, address, tailscale).await),
        Agents => {
            let c = s.borrow();
            let mut list = c
                .disk
                .directory()
                .values()
                .map(|a| row(&host, a))
                .collect::<Vec<_>>();
            for (name, l) in &c.links {
                if l.ready {
                    list.extend(l.agents.values().map(|a| row(name, a)));
                }
            }
            Ok(json!(list))
        }
        Local => {
            let agents = herdr::agents().await?;
            let workspaces = herdr::workspaces().await?;
            let items = agents
                .iter()
                .map(|a| {
                    let label = herdr::workspace_label(a, &workspaces);
                    json!({
                        "pane":a["pane_id"],"provider":a["agent"],
                        "workspace":label,
                        "default_address":label.filter(|s|valid(s)).map(|s|format!("{s}@{host}")),
                        "name":a["name"],"state":a["agent_status"]
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!(items))
        }
        Status { address } => {
            let c = s.borrow();
            let full = c.qualify(&address)?;
            let (_, host) = full.split_once('@').context("missing host")?;
            Ok(row(host, &c.resolve(&full)?))
        }
        Peers => {
            let c = s.borrow();
            let mut list = vec![];
            for (name, p) in &c.disk.trust {
                let link = c.links.get(name);
                list.push(json!({"host":name,"trusted":true,"node":p.node,"ssh":p.ssh,"transport":link.map(|l|&l.transport),
                    "connected":link.is_some_and(|l|l.ready),"pinned":p.pinned,"candidate":p.node.as_ref().and_then(|n|c.candidates.get(n))}));
            }
            for (node, v) in &c.candidates {
                if !c.disk.trust.values().any(|p| p.node.as_ref() == Some(node)) {
                    list.push(json!({"host":v.name,"trusted":false,"node":node,"candidate":v,"connected":false}));
                }
            }
            Ok(
                json!({"local":host,"identity":c.disk.identity,"peers":list,"tailscale_error":c.tailscale_error}),
            )
        }
        Invite { host, node } => {
            let key = random()?;
            pair(s, host, node, key.clone())?;
            Ok(json!(key))
        }
        Trust { host, node, key } => {
            pair(s, host, node, key)?;
            Ok(json!("paired"))
        }
        Revoke { host } => {
            let mut c = s.borrow_mut();
            c.edit(|d| {
                d.trust.remove(&host).context("unknown host")?;
                let waiting =
                    "status IN ('pending', 'queued') AND ?1 IN (sender_host, recipient_host)";
                for mut m in d.mail.select(waiting, &[(&host).into()])? {
                    if m.message.sender() == host {
                        m.settle(&d.host, crate::core::Status::Rejected)
                    } else {
                        // The peer may already have accepted it.
                        m.settle(&d.host, crate::core::Status::Uncertain)
                    }
                    d.mail.update(&m)?;
                }
                Ok(())
            })?;
            if let Some(link) = c.links.remove(&host) {
                let _ = link.cancel.send(());
            }
            Ok(json!("revoked"))
        }
        Connect { ssh, peer } => {
            ensure!(valid(&ssh), "use an SSH config alias");
            let name = peer.unwrap_or_else(|| ssh.clone());
            s.borrow_mut().edit(|d| {
                d.trust.get_mut(&name).context("pair first")?.ssh = Some(ssh);
                Ok(())
            })?;
            Ok(json!(
                "route saved; check relay peers for connection status"
            ))
        }
        Identities => s.borrow().disk.list_identities(),
        History { filters, grep } => {
            let a = caller(s, &who).await?;
            s.borrow().disk.history(&a, filters, grep)
        }
        Search { query, filters } => {
            let a = caller(s, &who).await?;
            s.borrow().disk.history(&a, filters, Some(query))
        }
        Read { id } => {
            let a = caller(s, &who).await?;
            s.borrow().disk.read_history(&a, &id)
        }
        Register {
            name,
            manual,
            pane,
            resume,
            resume_id,
        } => {
            let recovering = resume || resume_id.is_some();
            ensure!(!recovering || name.is_some(), "resume requires a name");
            ensure!(
                !(resume && resume_id.is_some()),
                "choose one recovery option"
            );
            let reg = if manual {
                Registration {
                    agent: Agent {
                        name: name.context("manual mailbox needs a name")?,
                        session: id()?,
                        adapter: "manual".into(),
                        provider: "manual".into(),
                        state: "idle".into(),
                    },
                    binding: random()?,
                }
            } else if let Some(pane) = pane.as_deref().or(who.pane.as_deref()) {
                herdr::register(pane, name).await?
            } else {
                who.session
                    .as_ref()
                    .context("no standalone session, unset RELAY_SESSION or use --manual")?
                    .register(name.context("provide a name outside Herdr")?)
                    .await?
            };
            {
                let c = s.borrow();
                // Agents often register again after a restart. The name may
                // already be back, so confirm it instead of refusing it.
                if c.disk.regs.get(&reg.agent.name).is_some_and(|r| {
                    !manual
                        && r.agent.adapter == reg.agent.adapter
                        && r.binding == reg.binding
                        && resume_id
                            .as_ref()
                            .is_none_or(|key| c.disk.identities.is(&r.agent.session, key))
                }) {
                    return Ok(json!(format!("{}@{host}", reg.agent.name)));
                }
            }
            s.borrow_mut().publish(&reg, resume, resume_id.as_deref())?;
            // Note the conversation now, in case the session ends right away.
            if let Err(e) = crate::session::restore(s, &crate::claude::running(), None).await {
                eprintln!("session restore: {e}");
            }
            if recovering {
                eprintln!(
                    "resumed local history for {}@{host} via {}",
                    reg.agent.name, reg.agent.adapter
                );
            }
            if manual {
                Ok(json!(reg.binding))
            } else {
                Ok(json!(format!("{}@{host}", reg.agent.name)))
            }
        }
        Unregister { name } => {
            let mut c = s.borrow_mut();
            let reg = c.disk.regs.get(&name).cloned();
            // This also covers a session that already ended but could return.
            let held = c.edit(|d| Ok(d.identities.forget(&name)))?;
            ensure!(held || reg.is_some(), "unknown agent");
            if let Some(reg) = reg {
                c.unpublish(&reg, "explicit unregister")?;
            }
            Ok(json!("unpublished"))
        }
        Whoami => Ok(json!(format!("{}@{host}", caller(s, &who).await?.name))),
        Inbox { sent, id } => {
            ensure!(id.as_deref().is_none_or(uid), "expected a relay message ID");
            let a = caller(s, &who).await?;
            let mut c = s.borrow_mut();
            let address = format!("{}@{host}", a.name);
            let found = c.disk.mail.select(
                "CASE WHEN ?1 THEN sender ELSE recipient END=?2 AND (?3 IS NULL OR id=?3)",
                &[i64::from(sent).into(), (&address).into(), (&id).into()],
            )?;
            let mut rows = Vec::new();
            for r in found {
                if c.disk.owns_endpoint(&a, &r, sent)
                    && (sent || r.message.dst == a.session || c.disk.answer(&r.message)?.is_none())
                {
                    rows.push(r);
                }
            }
            // Only a targeted, unambiguous fetch is evidence of inbox access.
            // Keep the transport result separate so uncertain submissions stay visible.
            if !sent
                && id.is_some()
                && let [row] = rows.as_mut_slice()
                && !row.fetched
            {
                row.fetched = true;
                c.edit(|d| d.mail.update(row))?;
            }
            let mut msgs = Vec::new();
            for r in &rows {
                let m = &r.message;
                let receipt = c.disk.receipt(r)?;
                msgs.push(
                    json!({"id":m.id,"from":m.from,"to":m.to,"body":m.body,"reply_to":m.reply_to,
                       "asked":m.asked,"created":m.created,"status":r.status,"receipt":receipt,
                       "recovered":m.endpoint(sent).1 != a.session}),
                );
            }
            Ok(json!(msgs))
        }
        Send { address, body } => submit(s, &caller(s, &who).await?, &address, body, false, None),
        Ask {
            address,
            body,
            timeout,
            no_wait,
        } => {
            let agent = caller(s, &who).await?;
            if no_wait {
                return submit(s, &agent, &address, body, true, None);
            }
            let limit = duration(&timeout)?;
            let full = s.borrow().qualify(&address)?;
            let question = s.borrow_mut().send(&agent, &full, body, true, None)?;
            s.borrow_mut()
                .waiting_asks
                .insert(question.id.clone(), question.src.clone());
            let ask = waiting.insert(WaitingAsk {
                s: s.clone(),
                question,
                failed: Default::default(),
            });
            ask.wait(limit).await
        }
        Reply { id, body } => {
            let agent = caller(s, &who).await?;
            let old = {
                let c = s.borrow();
                let address = format!("{}@{host}", agent.name);
                let rows = c
                    .disk
                    .mail
                    .select("id=?1 AND recipient=?2", &[(&id).into(), (&address).into()])?;
                let mut matches = rows
                    .into_iter()
                    .filter(|m| c.disk.owns_endpoint(&agent, m, false));
                let old = matches.next().context("no such received message")?;
                ensure!(matches.next().is_none(), "ambiguous message ID");
                old
            };
            submit(s, &agent, &old.message.from, body, false, Some(&old))
        }
    }
}

fn submit(
    s: &Shared,
    a: &Agent,
    address: &str,
    body: String,
    asked: bool,
    reply: Option<&crate::mail::Mail>,
) -> Result<Value> {
    let mut c = s.borrow_mut();
    let full = c.qualify(address)?;
    let dest = c.resolve(&full)?;
    let m = c.send(a, &full, body, asked, reply)?;
    let status = c.disk.mail.find(&m)?.context("message missing")?.status;
    let mut result = json!({"id":m.id,"status":status});
    if dest.inbox_only() {
        result["warning"] = json!("Inbox only. This mailbox has no agent to wake.");
    } else if dest.adapter == "codex" && dest.state == "unloaded" {
        result["warning"] = json!("Codex thread unloaded. Notification may be delayed.");
    } else if asked && dest.state == "blocked" {
        result["warning"] =
            json!("The recipient is waiting for its user and may not answer until then.");
    }
    Ok(result)
}

// Hold off the adapter until the API response is written. On timeout,
// disconnect or cancellation, dropping the guard leaves the reply queued.
struct WaitingAsk {
    s: Shared,
    question: Message,
    failed: std::cell::Cell<bool>,
}

impl Drop for WaitingAsk {
    fn drop(&mut self) {
        self.s.borrow_mut().waiting_asks.remove(&self.question.id);
    }
}

impl WaitingAsk {
    async fn wait(&self, limit: Duration) -> Result<Value> {
        let s = &self.s;
        let m = &self.question;
        timeout(limit, async {
            loop {
                {
                    let c = s.borrow();
                    ensure!(
                        c.resolve(&m.from).is_ok_and(|a| a.session == m.src),
                        "ask registration changed"
                    );
                    if let Some(answer) = c.disk.answer(m)? {
                        return Ok(json!(answer.body));
                    }
                    let entry = c.disk.mail.find(m)?.context("message expired")?;
                    if matches!(
                        entry.status,
                        Status::Rejected | Status::Uncertain | Status::Expired
                    ) {
                        self.failed.set(true);
                        bail!("{}: {:?}", m.id, entry.status)
                    }
                }
                sleep(Duration::from_millis(100)).await
            }
        })
        .await
        .with_context(|| {
            let state = match s.borrow().resolve(&m.to) {
                Ok(a) if a.state == "blocked" => " is blocked, waiting for its user.",
                Ok(a) if a.state == "working" => " is still working.",
                Ok(_) => " has not answered.",
                Err(_) => " is offline or unpublished.",
            };
            format!(
                "{} timed out. {}{state} Late replies still notify agents and appear in relay inbox.",
                m.id, m.to
            )
        })?
    }

    // The caller has the answer or the failure, so neither needs a notice.
    fn delivered(&self) -> Result<()> {
        self.s.borrow_mut().edit(|d| {
            if self.failed.get() {
                if let Some(mut row) = d.mail.find(&self.question)? {
                    row.alert = None;
                    d.mail.update(&row)?;
                }
                return Ok(());
            }
            // An earlier failed reply can precede the one just returned.
            let queued = "reply_to=?1 AND status='queued'";
            let replies = d.mail.select(queued, &[(&self.question.id).into()])?;
            if let Some(mut row) = replies.into_iter().find(|r| r.answers(&self.question)) {
                row.status = Status::Submitted;
                // The caller has read it, so it is no unread answer later.
                row.fetched = true;
                d.mail.update(&row)?;
            }
            Ok(())
        })
    }
}

pub async fn serve(
    s: Shared,
    conn: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
) -> Result<()> {
    let (r, mut w) = tokio::io::split(conn);
    let mut r = BufReader::new(r);
    let (caller, action): (Caller, Action) =
        timeout(Duration::from_secs(10), link::read(&mut r, link::MAX_FRAME)).await??;
    let mut waiting = None;
    let result = dispatch(&s, caller, action, &mut waiting)
        .await
        .map_err(|e| format!("{e:#}"));
    link::write(&mut w, &result, MAX_RESPONSE).await?;
    if let Some(ask) = waiting
        && (result.is_ok() || ask.failed.get())
    {
        ask.delivered()?;
    }
    Ok(())
}

pub async fn request(dir: &Path, action: Action) -> Result<Value> {
    request_as(dir, Caller::current(&action)?, action).await
}

pub async fn request_as(dir: &Path, who: Caller, action: Action) -> Result<Value> {
    let stream = UnixStream::connect(dir.join("api.sock"))
        .await
        .context("cannot connect to local relay; check relay start and socket permissions")?;
    exchange(stream, who, action).await
}

pub async fn exchange(
    mut stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    who: Caller,
    action: Action,
) -> Result<Value> {
    link::write(&mut stream, &(who, action), link::MAX_FRAME).await?;
    let result: Result<Value, String> =
        link::read(&mut BufReader::new(stream), MAX_RESPONSE).await?;
    result.map_err(anyhow::Error::msg)
}
