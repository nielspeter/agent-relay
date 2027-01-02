//! A symmetric peer link carried only inside authenticated SSH or Tailscale.
//! Peer frames never enter the operator command dispatcher.
use crate::core::*;
use anyhow::{Context, Result, bail, ensure};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::Sha256;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::{
    io::{
        AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt,
        BufReader,
    },
    sync::{mpsc, oneshot},
    time::{interval, timeout},
};

pub const MAX_FRAME: usize = 256 * 1024;
pub async fn read<R: AsyncBufRead + Unpin, T: DeserializeOwned>(
    reader: &mut R,
    limit: usize,
) -> Result<T> {
    let mut line = Vec::new();
    reader
        .take(limit as u64 + 1)
        .read_until(b'\n', &mut line)
        .await?;
    ensure!(line.len() <= limit, "oversized frame");
    ensure!(
        line.last() == Some(&b'\n'),
        "connection closed before receiving a complete frame"
    );
    Ok(serde_json::from_slice(&line)?)
}
pub async fn write<W: AsyncWrite + Unpin, T: Serialize>(
    writer: &mut W,
    data: &T,
    limit: usize,
) -> Result<()> {
    let mut bytes = serde_json::to_vec(data)?;
    ensure!(bytes.len() < limit, "oversized frame");
    bytes.push(b'\n');
    timeout(Duration::from_secs(10), async {
        writer.write_all(&bytes).await?;
        writer.flush().await
    })
    .await??;
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Hello {
    version: u32,
    host: String,
    identity: String,
    nonce: String,
}
#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Frame {
    Snapshot {
        revision: u64,
        agents: Vec<Agent>,
        #[serde(default)]
        routes: Option<ReplyRoutes>,
    },
    Delta {
        revision: u64,
        upsert: Vec<Agent>,
        removed: Vec<String>,
        #[serde(default)]
        routes: Option<ReplyRoutes>,
    },
    Refresh,
    Message {
        message: Message,
    },
    Receipt {
        id: String,
        status: Status,
        #[serde(default)]
        fetched: bool,
    },
    Heartbeat,
}
fn proof(key: &str, first: &Hello, second: &Hello) -> Result<Hmac<Sha256>> {
    let mut mac = Hmac::<Sha256>::new_from_slice(&hex::decode(key)?)?;
    // Protocol v1 domain separator. Changing it would break existing peer links.
    mac.update(b"remote-a2a/1 peer proof\0");
    mac.update(&serde_json::to_vec(&(first, second))?);
    Ok(mac)
}
pub struct Endpoint {
    pub expected: Option<String>,
    pub node: Option<String>,
}
async fn handshake<R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin>(
    s: &Shared,
    r: &mut R,
    w: &mut W,
    ep: &Endpoint,
) -> Result<(String, String)> {
    let me = {
        let c = s.borrow();
        Hello {
            host: c.disk.host.clone(),
            version: 1,
            identity: c.disk.identity.clone(),
            nonce: id()?,
        }
    };
    write(w, &me, 1024).await?;
    let peer: Hello = read(r, 1024).await?;
    ensure!(
        peer.version == 1
            && peer.nonce != me.nonce
            && uid(&peer.nonce)
            && uid(&peer.identity)
            && peer.host != me.host
            && ep.expected.as_ref().is_none_or(|e| *e == peer.host),
        "unexpected peer"
    );
    let trust = s
        .borrow()
        .disk
        .trust
        .get(&peer.host)
        .cloned()
        .context("unpaired peer")?;
    ensure!(
        ep.node.is_none() || trust.node == ep.node,
        "Tailscale identity mismatch"
    );
    ensure!(
        trust.pinned.as_ref().is_none_or(|p| *p == peer.identity),
        "peer installation changed"
    );
    let value = hex::encode(proof(&trust.key, &me, &peer)?.finalize().into_bytes());
    write(w, &value, 256).await?;
    let their: String = read(r, 256).await?;
    proof(&trust.key, &peer, &me)?
        .verify_slice(&hex::decode(their)?)
        .map_err(|_| anyhow::anyhow!("peer proof failed"))?;
    s.borrow_mut().edit(|d| {
        let p = d.trust.get_mut(&peer.host).context("revoked")?;
        ensure!(
            p.key == trust.key && p.pinned.as_ref().is_none_or(|v| v == &peer.identity),
            "pairing changed"
        );
        p.pinned = Some(peer.identity.clone());
        Ok(())
    })?;
    let mut nonces = [me.nonce, peer.nonce];
    nonces.sort();
    Ok((peer.host, nonces.concat()))
}

pub async fn run<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    s: Shared,
    reader: R,
    mut writer: W,
    ep: Endpoint,
) -> Result<()> {
    let mut r = BufReader::new(reader);
    let (host, tag) = timeout(
        Duration::from_secs(12),
        handshake(&s, &mut r, &mut writer, &ep),
    )
    .await??;
    let (cancel, stop) = oneshot::channel();
    {
        let mut c = s.borrow_mut();
        ensure!(
            c.links.get(&host).is_none_or(|l| l.tag < tag),
            "duplicate connection"
        );
        let transport = if ep.node.is_some() {
            "tailscale"
        } else {
            "ssh"
        }
        .to_owned();
        c.links.insert(
            host.clone(),
            Link {
                tag: tag.clone(),
                transport,
                agents: Directory::new(),
                routes: None,
                ready: false,
                cancel,
            },
        );
    }
    let (tx, rx) = mpsc::channel(64);
    let result = tokio::select! {
        biased;
        _=stop=>Ok(()),
        result=receive(&s,&host,&mut r,tx)=>result,
        result=transmit(&s,&host,&mut writer,rx)=>result,
    };
    let mut c = s.borrow_mut();
    if c.links.get(&host).is_some_and(|l| l.tag == tag) {
        c.links.remove(&host);
    }
    result
}

fn update(
    link: &mut Link,
    mut dir: Directory,
    agents: Vec<Agent>,
    routes: Option<ReplyRoutes>,
) -> Result<()> {
    for a in agents {
        a.check()?;
        dir.insert(a.name.clone(), a);
    }
    ensure!(dir.len() <= 128, "peer directory too large");
    let ids = dir
        .values()
        .map(|a| &a.session)
        .collect::<std::collections::BTreeSet<_>>();
    ensure!(ids.len() == dir.len(), "duplicate session");
    if let Some(r) = &routes {
        ensure!(
            r.sent.len() + r.received.len() <= CAP
                && r.sent
                    .iter()
                    .chain(&r.received)
                    .all(|(id, session)| uid(id) && ids.contains(session)),
            "invalid reply routes"
        );
    }
    link.routes = routes;
    link.agents = dir;
    link.ready = true;
    Ok(())
}

async fn receive<R: AsyncBufRead + Unpin>(
    s: &Shared,
    host: &str,
    r: &mut R,
    tx: mpsc::Sender<Frame>,
) -> Result<()> {
    let mut rev = 0;
    loop {
        let frame: Frame = timeout(Duration::from_secs(32), read(r, MAX_FRAME)).await??;
        let mut c = s.borrow_mut();
        let link = c.links.get_mut(host).context("disconnected")?;
        match frame {
            Frame::Snapshot {
                revision,
                agents,
                routes,
            } => {
                ensure!(revision > 0, "invalid revision");
                if revision >= rev {
                    update(link, Directory::new(), agents, routes)?;
                    rev = revision
                }
            }
            Frame::Delta {
                revision,
                upsert,
                removed,
                routes,
            } => {
                if revision <= rev {
                    continue;
                }
                if !link.ready || revision != rev + 1 {
                    link.ready = false;
                    tx.try_send(Frame::Refresh)?;
                    continue;
                }
                let mut dir = link.agents.clone();
                for name in removed {
                    dir.remove(&name);
                }
                update(link, dir, upsert, routes)?;
                rev = revision;
            }
            Frame::Heartbeat => {}
            Frame::Refresh => tx.try_send(Frame::Refresh)?,
            Frame::Message { message } => {
                ensure!(link.ready, "no peer snapshot");
                let id = message.id.clone();
                let status = match c.receive(host, message) {
                    // Closing without a receipt lets the peer offer it on reconnect.
                    Ok(Status::Pending) => bail!("recipient temporarily unavailable"),
                    Err(error) if error.is::<crate::store::SqliteError>() => return Err(error),
                    Ok(Status::Submitting) => Status::Queued,
                    Ok(st) => st,
                    Err(error) => {
                        eprintln!("rejected peer message: {error}");
                        Status::Rejected
                    }
                };
                tx.try_send(Frame::Receipt {
                    id,
                    status,
                    fetched: false,
                })?;
            }
            Frame::Receipt {
                id,
                status,
                fetched,
            } => {
                ensure!(
                    !matches!(status, Status::Pending | Status::Submitting),
                    "invalid receipt"
                );
                let rows = c.disk.mail.select(
                    "id=?1 AND sender_host=?2 AND recipient_host=?3",
                    &[(&id).into(), (&c.disk.host).into(), host.into()],
                )?;
                if let Some(mut row) = rows
                    .into_iter()
                    .find(|m| m.corrected_by(status) || (fetched && !m.fetched))
                {
                    c.edit(|d| {
                        if row.corrected_by(status) {
                            row.settle(&d.host, status);
                        }
                        // A replay or a peer without read receipts cannot undo a fetch.
                        row.fetched |= fetched;
                        d.mail.update(&row)
                    })?;
                }
            }
        }
    }
}

async fn transmit<W: AsyncWrite + Unpin>(
    s: &Shared,
    host: &str,
    w: &mut W,
    mut rx: mpsc::Receiver<Frame>,
) -> Result<()> {
    let mut previous = Directory::new();
    let mut previous_routes = ReplyRoutes::default();
    let mut rev = 0;
    let mut refresh = true;
    let mut receipts = BTreeMap::new();
    // The stored changes already looked at, for the directory and for receipts.
    let mut listed = None;
    let mut reported = None;
    // Every message gets a receipt or the connection closes. Sending it again
    // here could deliver one the peer has just refused.
    let mut offered = BTreeSet::new();
    let mut tick = interval(Duration::from_millis(250));
    let mut last = tokio::time::Instant::now();
    loop {
        tokio::select! {
            event=rx.recv()=>match event{
                Some(Frame::Refresh)=>refresh=true,
                Some(frame)=>{write(w,&frame,MAX_FRAME).await?;continue}
                None=>bail!("reader closed")
            },
            _=tick.tick()=>{}
        }
        let mut frames = vec![];
        {
            let c = s.borrow();
            let revision = Some(c.revision);
            if refresh || listed != revision {
                listed = revision;
                let dir = c.disk.directory();
                let routes = c.disk.reply_routes(host)?;
                if refresh || dir != previous || routes != previous_routes {
                    rev += 1;
                    if refresh {
                        frames.push(Frame::Snapshot {
                            revision: rev,
                            routes: Some(routes.clone()),
                            agents: dir.values().cloned().collect(),
                        });
                        refresh = false;
                    } else {
                        let upsert = dir
                            .iter()
                            .filter(|(k, a)| previous.get(*k) != Some(*a))
                            .map(|(_, a)| a.clone())
                            .collect();
                        let removed = previous
                            .keys()
                            .filter(|k| !dir.contains_key(*k))
                            .cloned()
                            .collect();
                        frames.push(Frame::Delta {
                            revision: rev,
                            routes: Some(routes.clone()),
                            upsert,
                            removed,
                        });
                    }
                    previous = dir;
                    previous_routes = routes;
                }
            }
            let link = c.links.get(host).context("disconnected")?;
            if link.ready {
                if reported != revision {
                    reported = revision;
                    for (id, status, fetched) in c.disk.mail.receipts(host)? {
                        if receipts.get(&id) != Some(&(status, fetched)) {
                            receipts.insert(id.clone(), (status, fetched));
                            frames.push(Frame::Receipt {
                                id,
                                status,
                                fetched,
                            });
                        }
                    }
                }
                let oldest = now().saturating_sub(TTL);
                for item in c.disk.mail.select(
                    "status='pending' AND recipient_host=?1 AND created>?2",
                    &[host.into(), oldest.into()],
                )? {
                    let m = item.message;
                    if !offered.contains(&m.id)
                        // After a restart either host may still be verifying its agents.
                        && c.resolve(&m.to).is_ok()
                        && !c.disk.verifying(&m.src)
                    {
                        // Offer it even if an agent has since ended or been replaced.
                        // The peer knows if it arrived earlier and refuses it otherwise.
                        offered.insert(m.id.clone());
                        frames.push(Frame::Message { message: m });
                    }
                }
            }
            if offered.len() > 2048 {
                let stored = c.disk.mail.ids()?;
                offered.retain(|id| stored.contains(id))
            }
            if receipts.len() > 2048 {
                receipts.clear()
            }
        }
        if last.elapsed().as_secs() >= 8 {
            frames.push(Frame::Heartbeat);
            last = tokio::time::Instant::now();
        }
        for frame in frames {
            write(w, &frame, MAX_FRAME).await?;
        }
    }
}
