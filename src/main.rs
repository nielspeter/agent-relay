mod api;
mod claude;
mod codex;
mod core;
mod delivery;
mod doctor;
mod herdr;
mod history;
mod link;
mod mail;
mod mcp;
mod network;
mod session;
mod store;
mod watch;
use anyhow::{Context, Result, ensure};
use api::Action;
use clap::{Parser, Subcommand};
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    pin::pin,
};
use tokio::{
    net::{UnixListener, UnixStream},
    task::{LocalSet, spawn_local},
    time::Duration,
};

#[derive(Parser)]
#[command(
    name = "relay",
    version,
    about,
    after_help = "Quick start (with a running daemon)
  relay register my-name          Publish this session to paired hosts
  relay whoami                    Verify the active address
  relay agents                    List available recipients
  relay doctor reviewer@mac       Diagnose a delivery route
  relay ask reviewer@mac 'Ready?' Ask and wait for a reply
  relay history --with reviewer   Preview recent sent and received messages
  relay inbox                     Check received messages

Use relay register -h for automatic detection or relay skill for the agent guide."
)]
struct Cli {
    /// Print machine-readable results.
    #[arg(long, global = true)]
    json: bool,
    /// Use the current Codex thread or Claude inbox even inside Herdr.
    #[arg(long, global = true)]
    native: bool,
    #[command(subcommand)]
    command: Cmd,
}
#[derive(Subcommand)]
enum Cmd {
    /// Run one foreground relay for this user.
    Start {
        #[arg(long)]
        host: Option<String>,
        /// Discover peers and listen only on the local Tailscale IPv4 address.
        #[arg(long)]
        tailscale: bool,
        #[arg(long, default_value_t = 47319)]
        port: u16,
    },
    /// Restricted SSH peer transport helper.
    Peer {
        #[arg(long, required = true)]
        stdio: bool,
    },
    /// Print the bundled agent skill as Markdown.
    Skill,
    /// Serve messaging tools and prompts over MCP stdio.
    Mcp,
    #[command(flatten)]
    Api(Action),
}

fn custom_home() -> Option<PathBuf> {
    std::env::var_os("RELAY_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

fn home() -> Result<PathBuf> {
    if let Some(dir) = custom_home() {
        return Ok(dir);
    }
    Ok(
        PathBuf::from(std::env::var_os("HOME").context("set HOME or RELAY_HOME")?)
            .join(".agent-relay"),
    )
}

fn bind(path: &Path) -> Result<UnixListener> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        ensure!(
            meta.file_type().is_socket(),
            "refusing to overwrite {}",
            path.display()
        );
        fs::remove_file(path)?;
    }
    UnixListener::bind(path).with_context(|| format!("bind local socket {}", path.display()))
}

fn lock_home(dir: &Path) -> Result<fs::File> {
    let md = fs::symlink_metadata(dir)?;
    // SAFETY: geteuid has no arguments or preconditions.
    ensure!(
        md.is_dir() && md.uid() == unsafe { libc::geteuid() } && md.mode() & 0o077 == 0,
        "{} must be a private directory (chmod 700)",
        dir.display()
    );
    let lock = fs::File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join("lock"))?;
    lock.try_lock()
        .context("another relay owns this directory. Stop it before upgrading")?;
    Ok(lock)
}

// Only daemon startup may migrate the default home. Keep the same lock across
// the rename so a running relay cannot be moved out from under its clients.
fn prepare_home(dir: &Path, default_home: bool) -> Result<fs::File> {
    if default_home {
        let old = dir.with_file_name(".remote-a2a");
        if old.is_symlink() || old.try_exists()? {
            ensure!(
                !dir.is_symlink() && !dir.try_exists()?,
                "both ~/.remote-a2a and ~/.agent-relay exist. Select one with RELAY_HOME or move the unused directory aside"
            );
            let lock = lock_home(&old)?;
            ensure!(
                fs::symlink_metadata(old.join("relay.sqlite"))
                    .is_ok_and(|m| m.is_file() && m.len() > 0),
                "expected an existing relay.sqlite in ~/.remote-a2a. Check the directory before migrating"
            );
            fs::rename(&old, dir).context("could not move ~/.remote-a2a to ~/.agent-relay")?;
            eprintln!("Moved ~/.remote-a2a to ~/.agent-relay");
            return Ok(lock);
        }
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    lock_home(dir)
}

// Accepting can fail for a while, for example with too many open files. Wait
// before trying again. Linux keeps the connection queued, so it would fail at
// once. macOS closes it, so every waiting client would lose its connection.
async fn accept(listener: &UnixListener, name: &str) -> UnixStream {
    loop {
        match listener.accept().await {
            Ok((conn, _)) => return conn,
            Err(e) => eprintln!(
                "Could not accept a connection on {name}. Relay will retry in 1 second. {e}"
            ),
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

async fn start(dir: &Path, host: Option<String>, tailscale: bool, port: u16) -> Result<()> {
    let _lock = prepare_home(dir, custom_home().is_none())?;
    // A refused database must not leave sockets behind.
    let s = core::Core::open(&dir.join("relay.sqlite"), host)?;
    let api = bind(&dir.join("api.sock"))?;
    let peer = bind(&dir.join("peer.sock"))?;
    eprintln!("relay {} ready at {}", s.borrow().disk.host, dir.display());
    spawn_local(session::run(s.clone()));
    spawn_local(herdr::run(s.clone()));
    spawn_local(network::maintain(s.clone(), port));
    if tailscale {
        spawn_local(network::tailscale(s.clone(), port));
    }
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut expiry = tokio::time::interval(Duration::from_secs(30));
    // Keep these across iterations, or other work would cut the retry delay short.
    let mut next_api = pin!(accept(&api, "api.sock"));
    let mut next_peer = pin!(accept(&peer, "peer.sock"));
    loop {
        tokio::select! {
            _=tokio::signal::ctrl_c()=>break,
            _=term.recv()=>break,
            _=expiry.tick()=>{
                if let Err(e) = s.borrow_mut().edit(|_| Ok(())) {
                    eprintln!(
                        "Could not remove expired messages. Relay will retry in {} seconds. {e}",
                        expiry.period().as_secs()
                    );
                }
            }
            conn=&mut next_api=>{
                next_api.set(accept(&api, "api.sock"));
                let s=s.clone();
                spawn_local(async move{if let Err(e)=api::serve(s,conn).await{eprintln!("client: {e}")}});
            }
            conn=&mut next_peer=>{
                next_peer.set(accept(&peer, "peer.sock"));
                let (r,w)=conn.into_split();
                let s=s.clone();
                spawn_local(async move{
                    if let Err(e)=link::run(s,r,w,link::Endpoint{expected:None,node:None}).await{eprintln!("peer: {e}")}
                });
            }
        }
    }
    for path in ["api.sock", "peer.sock"] {
        fs::remove_file(dir.join(path))?
    }
    Ok(())
}

// Do not use io::copy here. On Linux its socket-to-pipe splice fast path
// can block the pipe reader while waiting for the next socket frame. The
// remote peer needs the first frame before it can produce that next frame.
fn pump(mut src: impl std::io::Read, mut dst: impl std::io::Write) -> std::io::Result<()> {
    let mut buffer = [0; 16 * 1024];
    loop {
        let n = match src.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        dst.write_all(&buffer[..n])?;
        dst.flush()?;
    }
}

// Keep blocking stdin on a detached thread. Tokio's stdin worker can otherwise
// hold the SSH helper alive after the daemon has already closed its end.
fn bridge(dir: &Path) -> Result<()> {
    use std::{io, net::Shutdown, os::unix::net::UnixStream};
    let incoming = UnixStream::connect(dir.join("peer.sock"))?;
    let mut outgoing = incoming.try_clone()?;
    std::thread::spawn(move || {
        if let Err(e) = pump(io::stdin().lock(), &mut outgoing) {
            eprintln!("SSH input: {e}");
        }
        let _ = outgoing.shutdown(Shutdown::Write);
    });
    pump(incoming, io::stdout().lock())?;
    Ok(())
}

fn age(timestamp: &Value) -> String {
    let Some(t) = timestamp.as_u64() else {
        return "-".into();
    };
    let seconds = core::now().saturating_sub(t);
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}

fn render(value: Value, json: bool) {
    if json {
        println!("{value}");
        return;
    }
    match value {
        Value::String(s) => println!("{s}"),
        Value::Array(rows) if rows.first().is_some_and(|r| r.get("retired_at").is_some()) => {
            println!(
                "{:16} {:9} {:9} {:>5} {:>7} {:8}  IDENTITY UUID",
                "NAME", "ADAPTER", "RETIRED", "MSGS", "LAST", "LAST ID"
            );
            for row in rows {
                let v = |k: &str| row[k].as_str().unwrap_or("-");
                let retired = if row["active"] == true {
                    "active".into()
                } else {
                    age(&row["retired_at"])
                };
                println!(
                    "{:16} {:9} {:9} {:>5} {:>7} {:8.8}  {}",
                    v("name"),
                    v("adapter"),
                    retired,
                    row["message_count"],
                    age(&row["last_activity"]),
                    v("last_message_id"),
                    v("id")
                );
            }
        }
        Value::Array(rows) if rows.first().is_some_and(|r| r.get("preview").is_some()) => {
            println!("{:>6}  {:32}  MESSAGE", "AGE", "ID");
            for row in rows {
                let v = |k: &str| row[k].as_str().unwrap_or("-");
                let age = age(&row["created"]);
                println!(
                    "{age:>6}  {}  {} → {}  [{}]  {}",
                    v("id"),
                    v("from"),
                    v("to"),
                    v("receipt"),
                    v("preview")
                );
            }
        }
        Value::Array(rows) if rows.first().is_some_and(|r| r.get("address").is_some()) => {
            println!("{:30} {:14} {:12} STATE", "ADDRESS", "PROVIDER", "ADAPTER");
            for r in rows {
                let v = |k: &str| r[k].as_str().unwrap_or("-");
                println!(
                    "{:30} {:14} {:12} {}",
                    v("address"),
                    v("provider"),
                    v("adapter"),
                    v("state")
                );
            }
        }
        other => println!("{other:#}"),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    LocalSet::new()
        .run_until(async move {
            if cli.native {
                ensure!(
                    matches!(
                        &cli.command,
                        Cmd::Api(
                            Action::Register {
                                manual: false,
                                pane: None,
                                ..
                            } | Action::Whoami
                                | Action::Send { .. }
                                | Action::Ask { .. }
                                | Action::Reply { .. }
                                | Action::Inbox { .. }
                                | Action::History { .. }
                                | Action::Search { .. }
                                | Action::Read { .. }
                        )
                    ),
                    "--native requires a session command without --manual or --pane"
                );
            }
            match cli.command {
                Cmd::Start {
                    host,
                    tailscale,
                    port,
                } => start(&home()?, host, tailscale, port).await,
                Cmd::Peer { .. } => bridge(&home()?),
                Cmd::Skill => {
                    let text = include_str!("../skills/relay/SKILL.md");
                    if cli.json {
                        render(Value::String(text.into()), true)
                    } else {
                        print!("{text}")
                    }
                    Ok(())
                }
                Cmd::Mcp => mcp::run(&home()?).await,
                Cmd::Api(mut cmd) => {
                    if let Action::Trust { key, .. } = &mut cmd {
                        std::io::stdin().read_line(key)?;
                        *key = key.trim().to_owned();
                    }
                    let registering = matches!(cmd, Action::Register { .. });
                    let result = if cli.native {
                        let who = api::Caller {
                            session: Some(session::Session::native()?),
                            ..Default::default()
                        };
                        api::request_as(&home()?, who, cmd).await?
                    } else {
                        api::request(&home()?, cmd).await?
                    };
                    if cli.native && registering {
                        eprintln!("Native registration. Use relay --native whoami and relay --native inbox in this shell. MCP selects the native session automatically.");
                    }
                    render(result, cli.json);
                    Ok(())
                }
            }
        })
        .await
}

#[cfg(test)]
mod tests;
