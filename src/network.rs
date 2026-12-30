use crate::{
    core::*,
    link::{self, Endpoint},
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr},
    process::Stdio,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    process::Command,
    task::spawn_local,
    time::{sleep, timeout},
};

#[derive(Deserialize)]
struct Node {
    #[serde(rename = "ID", default)]
    id: String,
    #[serde(rename = "HostName", default)]
    name: String,
    #[serde(rename = "Online", default)]
    online: bool,
    #[serde(rename = "TailscaleIPs", default)]
    ips: Option<Vec<IpAddr>>,
}
impl Node {
    fn ip(&self) -> Option<Ipv4Addr> {
        self.ips.as_ref()?.iter().find_map(|addr| match addr {
            IpAddr::V4(ip) if ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]) => {
                Some(*ip)
            }
            _ => None,
        })
    }
}
#[derive(Deserialize)]
struct Report {
    #[serde(rename = "Self")]
    local: Node,
    #[serde(rename = "Peer")]
    peers: BTreeMap<String, Node>,
}
type Peers = BTreeMap<String, Candidate>;
pub fn parse_report(bytes: &[u8]) -> Result<(Ipv4Addr, Peers)> {
    let report: Report = serde_json::from_slice(bytes)?;
    let own = report.local.ip().context("missing local Tailscale IPv4")?;
    let mut peers = Peers::new();
    for p in report.peers.into_values() {
        if let Some(ip) = p.ip()
            && !p.id.is_empty()
        {
            peers.insert(
                p.id,
                Candidate {
                    name: p.name,
                    ip,
                    online: p.online,
                },
            );
        }
    }
    Ok((own, peers))
}
pub(crate) async fn discover() -> Result<(Ipv4Addr, Peers)> {
    let out = timeout(
        Duration::from_secs(5),
        Command::new("tailscale")
            .args(["status", "--json"])
            .kill_on_drop(true)
            .output(),
    )
    .await??;
    ensure!(out.status.success(), "tailscale status failed");
    parse_report(&out.stdout)
}

async fn listen(s: Shared, addr: Ipv4Addr, port: u16) -> Result<()> {
    let listener = TcpListener::bind((addr, port)).await?;
    loop {
        let (stream, remote) = listener.accept().await?;
        let known = {
            let c = s.borrow();
            c.disk.trust.iter().find_map(|(name, p)| {
                let node = p.node.as_ref()?;
                (IpAddr::V4(c.candidates.get(node)?.ip) == remote.ip())
                    .then(|| (name.clone(), node.clone()))
            })
        };
        if let Some((name, node)) = known {
            let s = s.clone();
            spawn_local(async move {
                let (r, w) = stream.into_split();
                if let Err(e) = link::run(
                    s,
                    r,
                    w,
                    Endpoint {
                        expected: Some(name),
                        node: Some(node),
                    },
                )
                .await
                {
                    eprintln!("incoming Tailscale link: {e}")
                }
            });
        }
    }
}
pub async fn tailscale(s: Shared, port: u16) {
    let mut binding = None;
    let mut task: Option<tokio::task::JoinHandle<()>> = None;
    loop {
        match discover().await {
            Ok((ip, candidates)) => {
                let mut c = s.borrow_mut();
                c.candidates = candidates;
                c.tailscale_error = None;
                if binding != Some(ip) || task.as_ref().is_none_or(|t| t.is_finished()) {
                    if let Some(t) = task.take() {
                        t.abort()
                    }
                    binding = Some(ip);
                    let shared = s.clone();
                    task = Some(spawn_local(async move {
                        if let Err(e) = listen(shared.clone(), ip, port).await {
                            shared.borrow_mut().tailscale_error = Some(format!("listen: {e}"));
                        }
                    }));
                }
            }
            Err(e) => {
                s.borrow_mut().tailscale_error = Some(e.to_string());
                s.borrow_mut().candidates.clear();
                if let Some(t) = task.take() {
                    t.abort()
                }
            }
        }
        sleep(Duration::from_secs(10)).await;
    }
}

async fn ssh(s: Shared, host: String, alias: String) -> Result<()> {
    ensure!(valid(&alias), "invalid SSH alias");
    let mut child = Command::new("ssh")
        .args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ServerAliveInterval=10",
            "-o",
            "ServerAliveCountMax=3",
            "--",
            &alias,
            "relay peer --stdio",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let r = child.stdout.take().unwrap();
    let w = child.stdin.take().unwrap();
    let result = link::run(
        s,
        r,
        w,
        Endpoint {
            expected: Some(host),
            node: None,
        },
    )
    .await;
    let _ = child.kill().await;
    result
}

async fn dial(s: Shared, host: String, port: u16) -> Result<()> {
    let (alias, remote) = {
        let c = s.borrow();
        let p = c.disk.trust.get(&host).context("revoked")?;
        (
            p.ssh.clone(),
            p.node
                .as_ref()
                .and_then(|n| Some((n.clone(), c.candidates.get(n)?.ip))),
        )
    };
    if let Some(alias) = alias {
        return ssh(s, host, alias).await;
    }
    let Some((node, ip)) = remote else {
        bail!("no route")
    };
    let conn = timeout(Duration::from_secs(6), TcpStream::connect((ip, port))).await??;
    let (r, w) = conn.into_split();
    link::run(
        s,
        r,
        w,
        Endpoint {
            expected: Some(host),
            node: Some(node),
        },
    )
    .await
}

pub async fn maintain(s: Shared, port: u16) {
    let active = std::rc::Rc::new(std::cell::RefCell::new(BTreeSet::new()));
    loop {
        let hosts = {
            let c = s.borrow();
            c.disk
                .trust
                .iter()
                .filter(|(h, p)| {
                    !c.links.contains_key(*h)
                        && (p.ssh.is_some()
                            || p.node
                                .as_ref()
                                .is_some_and(|id| c.candidates.get(id).is_some_and(|n| n.online)))
                })
                .map(|(h, _)| h.clone())
                .collect::<Vec<_>>()
        };
        for h in hosts {
            if !active.borrow_mut().insert(h.clone()) {
                continue;
            }
            let active = active.clone();
            let s = s.clone();
            spawn_local(async move {
                if let Err(e) = dial(s, h.clone(), port).await {
                    eprintln!("peer {h}: {e}")
                }
                sleep(Duration::from_secs(4)).await;
                active.borrow_mut().remove(&h);
            });
        }
        sleep(Duration::from_secs(1)).await;
    }
}
