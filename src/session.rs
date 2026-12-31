//! Local standalone bindings. Only the public Agent crosses the peer link.
use crate::{codex, core::*, delivery};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
};
use tokio::{
    io::AsyncWriteExt,
    net::UnixStream,
    time::{Duration, sleep, timeout},
};

#[derive(Serialize, Deserialize, PartialEq, Clone)]
pub enum Session {
    Codex { thread: String },
    Claude { path: PathBuf, stamp: String },
    Terminal { sid: i32, stamp: String },
}

// A terminal ID can be reused. Include the session leader's birth time.
#[cfg(target_os = "linux")]
fn leader(sid: i32) -> Result<String> {
    let line = fs::read_to_string(format!("/proc/{sid}/stat"))?;
    let fields = line
        .rsplit_once(')')
        .context("invalid session leader")?
        .1
        .split_whitespace()
        .collect::<Vec<_>>();
    ensure!(
        fields.len() >= 20
            && fields[0] != "Z"
            && fields[3].parse::<i32>()? == sid
            && fields[4] != "0",
        "terminal session ended"
    );
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    Ok(format!("{}-{}-{}", boot.trim(), fields[19], fields[4]))
}

#[cfg(target_os = "macos")]
fn leader(sid: i32) -> Result<String> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: proc_pidinfo is given exactly one writable proc_bsdinfo.
    let bytes = unsafe {
        libc::proc_pidinfo(
            sid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    ensure!(bytes == size, "terminal session ended");
    // SAFETY: the OS returned the complete requested record.
    let info = unsafe { info.assume_init() };
    ensure!(
        info.pbi_pid == sid as u32 && info.e_tdev != u32::MAX,
        "no controlling terminal"
    );
    Ok(format!(
        "{}-{}-{}",
        info.pbi_start_tvsec, info.pbi_start_tvusec, info.e_tdev
    ))
}

pub(crate) fn checked_socket(path: &Path) -> Result<fs::Metadata> {
    ensure!(path.is_absolute(), "socket path must be absolute");
    let dir = fs::metadata(path.parent().context("missing socket directory")?)?;
    let socket = fs::symlink_metadata(path)?;
    // SAFETY: geteuid has no arguments or preconditions.
    let uid = unsafe { libc::geteuid() };
    ensure!(
        dir.uid() == uid
            && dir.mode() & 0o022 == 0
            && socket.uid() == uid
            && socket.file_type().is_socket(),
        "expected an owned socket in a user-controlled directory"
    );
    Ok(socket)
}

// chmod changes ctime on a live inbox. Birth time, when the filesystem
// supplies it, also distinguishes later reuse of the same inode.
fn socket_stamp(socket: &fs::Metadata) -> String {
    let birth = socket
        .created()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|t| t.as_nanos().to_string())
        .unwrap_or_default();
    format!("v2:{}:{}:{birth}", socket.dev(), socket.ino())
}

fn verified_stamp(path: &Path, saved: &str) -> Result<String, &'static str> {
    let socket = checked_socket(path).map_err(|e| match e.downcast_ref::<std::io::Error>() {
        Some(err) if err.kind() == std::io::ErrorKind::NotFound => "socket missing",
        _ => "socket verification failed",
    })?;
    let current = socket_stamp(&socket);
    if saved == current {
        return Ok(current);
    }
    if saved.starts_with("v2:") {
        return Err("socket replaced");
    }
    // Older daemons and clients recorded ctime. Only upgrade an exact
    // match, since the original birth time is unknown.
    let legacy = format!(
        "{}-{}-{}-{}",
        socket.dev(),
        socket.ino(),
        socket.ctime(),
        socket.ctime_nsec()
    );
    if saved != legacy {
        return Err("legacy socket identity changed");
    }
    Ok(current)
}

impl Session {
    pub fn codex_thread(raw: &str) -> Result<Self> {
        ensure!(codex::valid_thread(raw), "expected a Codex thread UUID");
        Ok(Self::Codex {
            thread: raw.to_ascii_lowercase(),
        })
    }

    pub fn native() -> Result<Self> {
        let session = Self::current()?;
        ensure!(
            !matches!(session, Self::Terminal { .. }),
            "expected a Codex thread or Claude inbox"
        );
        Ok(session)
    }

    pub fn current() -> Result<Self> {
        let claude = std::env::var_os("CLAUDE_CODE_MESSAGING_SOCKET");
        if let Some(raw) = std::env::var_os("CODEX_THREAD_ID") {
            ensure!(
                claude.is_none(),
                "both Codex and Claude contexts present, select the intended session first"
            );
            return Self::codex_thread(raw.to_str().context("invalid CODEX_THREAD_ID")?);
        }
        if let Some(raw) = claude {
            let raw = raw.to_str().context("invalid Claude socket path")?;
            let path = PathBuf::from(raw.strip_prefix("uds:").unwrap_or(raw));
            let stamp = socket_stamp(&checked_socket(&path).context("cannot verify Claude inbox")?);
            return Ok(Self::Claude { path, stamp });
        }
        // SAFETY: getsid(0) queries the current process's session.
        let sid = unsafe { libc::getsid(0) };
        ensure!(
            sid > 0 && fs::File::open("/dev/tty").is_ok(),
            "no Codex thread, Claude inbox or controlling terminal, use --manual for a headless mailbox"
        );
        Ok(Self::Terminal {
            sid,
            stamp: leader(sid)?,
        })
    }

    pub(crate) fn verified(&self) -> Result<Self, &'static str> {
        match self {
            Self::Codex { thread } if !codex::valid_thread(thread) => Err("invalid thread"),
            Self::Terminal { sid, stamp }
                if *sid <= 0 || !leader(*sid).is_ok_and(|s| s == *stamp) =>
            {
                Err("terminal session ended")
            }
            Self::Claude { path, stamp } => Ok(Self::Claude {
                path: path.clone(),
                stamp: verified_stamp(path, stamp)?,
            }),
            _ => Ok(self.clone()),
        }
    }

    pub async fn register(&self, name: String) -> Result<Registration> {
        let session = self
            .verified()
            .map_err(|reason| anyhow::anyhow!("session is no longer available: {reason}"))?;
        let adapter = match self {
            Self::Codex { .. } => {
                codex::check_cli().await?;
                "codex"
            }
            Self::Claude { .. } => "claude",
            Self::Terminal { .. } => "terminal",
        };
        Ok(Registration {
            agent: Agent {
                name,
                session: id(),
                adapter: adapter.into(),
                provider: adapter.into(),
                state: self.state().into(),
            },
            binding: serde_json::to_string(&session)?,
        })
    }

    // A thread UUID outlives its CLI process. Do not claim it is running.
    fn state(&self) -> &'static str {
        if matches!(self, Self::Codex { .. }) {
            "registered"
        } else {
            "available"
        }
    }
}

async fn reconcile(s: &Shared, mut r: Registration) -> Result<()> {
    let session: Session = serde_json::from_str(&r.binding)?;
    let session = match session.verified() {
        Ok(session) => session,
        Err(reason) => return s.borrow_mut().unpublish(&r, reason),
    };
    if r.agent.state == "unavailable" {
        r.agent.state = session.state().into();
        s.borrow_mut().edit(|d| {
            d.regs.insert(r.agent.name.clone(), r.clone());
            Ok(())
        })?;
    }
    let Some(m) = delivery::next(s, &r) else {
        return Ok(());
    };
    let path = match &session {
        Session::Terminal { .. } => return Ok(()),
        Session::Codex { thread } => {
            let notice = codex::notice(&m, true)?;
            let route = codex::prepare(thread).await;
            if matches!(route, codex::Route::Busy) {
                return Ok(());
            }
            return delivery::submit(s, &r, m, codex::notify(route, thread, &notice)).await;
        }
        Session::Claude { path, .. } => path,
    };
    // Claude Code expects one JSON object per line. Only the content
    // contains peer data, including any embedded newlines or JSON.
    let mut frame = serde_json::to_vec(&serde_json::json!({
        "type": "user",
        "message": {"role": "user", "content": delivery::prompt(&m, true)}
    }))?;
    frame.push(b'\n');
    let mut stream = match timeout(Duration::from_secs(2), UnixStream::connect(path)).await? {
        Ok(stream) => stream,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
            ) =>
        {
            // A crashed process can leave its socket file behind.
            let reason = if e.kind() == std::io::ErrorKind::NotFound {
                "socket missing"
            } else {
                "socket closed"
            };
            return s.borrow_mut().unpublish(&r, reason);
        }
        Err(e) => return Err(e.into()),
    };
    // SAFETY: geteuid has no arguments or preconditions.
    ensure!(
        stream.peer_cred()?.uid() == unsafe { libc::geteuid() } && session.verified().is_ok(),
        "Claude socket changed"
    );
    delivery::submit(s, &r, m, async {
        timeout(Duration::from_secs(3), stream.write_all(&frame)).await??;
        Ok(())
    })
    .await
}

pub(crate) async fn refresh_codex(s: &Shared) -> Result<()> {
    let bindings: Vec<_> = s
        .borrow()
        .disk
        .regs
        .values()
        .filter(|r| r.agent.adapter == "codex")
        .filter_map(
            |r| match serde_json::from_str::<Session>(&r.binding).ok()? {
                Session::Codex { thread } => {
                    Some((r.agent.name.clone(), r.agent.session.clone(), thread))
                }
                _ => None,
            },
        )
        .collect();
    if bindings.is_empty() {
        return Ok(());
    }
    let loaded = codex::loaded().await;
    let mut c = s.borrow_mut();
    let mut changes = vec![];
    for (name, session, thread) in bindings {
        let state = codex::state(loaded.as_ref(), &thread);
        if c.disk
            .regs
            .get(&name)
            .is_some_and(|r| r.agent.session == session && r.agent.state != state)
        {
            changes.push((name, state));
        }
    }
    if !changes.is_empty() {
        c.edit(|d| {
            for (name, state) in changes {
                if let Some(reg) = d.regs.get_mut(&name) {
                    reg.agent.state = state.into();
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

pub async fn run(s: Shared) {
    let mut next_check = tokio::time::Instant::now();
    loop {
        let regs = s
            .borrow()
            .disk
            .regs
            .values()
            .filter(|r| matches!(r.agent.adapter.as_str(), "terminal" | "claude" | "codex"))
            .cloned()
            .collect::<Vec<_>>();
        for r in regs {
            if s.borrow().disk.regs.get(&r.agent.name) != Some(&r) {
                continue;
            }
            if let Err(e) = reconcile(&s, r).await {
                eprintln!("standalone delivery: {e}")
            }
        }
        if tokio::time::Instant::now() >= next_check {
            if let Err(e) = refresh_codex(&s).await {
                eprintln!("Codex availability: {e}");
            }
            next_check = tokio::time::Instant::now() + Duration::from_secs(5);
        }
        sleep(Duration::from_secs(2)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::{fs::PermissionsExt, net::UnixListener};

    #[test]
    fn upgrade_requires_the_complete_legacy_socket_stamp() {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join("inbox");
        let _listener = UnixListener::bind(&path).unwrap();
        let meta = checked_socket(&path).unwrap();
        let prefix = format!("{}-{}-{}", meta.dev(), meta.ino(), meta.ctime());
        let legacy = format!("{prefix}-{}", meta.ctime_nsec());
        let stale = format!("{prefix}-{}", meta.ctime_nsec() ^ 1);
        let current = verified_stamp(&path, &legacy).unwrap();
        assert_ne!(legacy, current);
        assert!(verified_stamp(&path, &stale).is_err());
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o770)).unwrap();
        assert!(verified_stamp(&path, &current).is_err());
    }
}
