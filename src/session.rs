//! Local standalone bindings. Only the public Agent crosses the peer link.
use crate::{claude, codex, core::*, delivery};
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

// The fields Relay needs from kinfo_proc in <sys/sysctl.h>. The libc crate
// does not define it. Offsets are the same on Apple Silicon and Intel.
#[cfg(target_os = "macos")]
#[repr(C)]
struct KinfoProc {
    start: libc::timeval,
    _before_stat: [u8; 20],
    stat: u8,
    pid: libc::pid_t,
    _before_tty: [u8; 528],
    tty: libc::dev_t,
    _rest: [u8; 72],
}
#[cfg(target_os = "macos")]
const _: () = {
    assert!(std::mem::size_of::<KinfoProc>() == 648);
    assert!(std::mem::offset_of!(KinfoProc, stat) == 36);
    assert!(std::mem::offset_of!(KinfoProc, pid) == 40);
    assert!(std::mem::offset_of!(KinfoProc, tty) == 572);
};

// Terminal windows belong to a login process owned by root. proc_pidinfo
// refuses to describe another user's process, but sysctl allows it.
#[cfg(target_os = "macos")]
fn leader(sid: i32) -> Result<String> {
    let mut info = std::mem::MaybeUninit::<KinfoProc>::uninit();
    let expected = std::mem::size_of::<KinfoProc>();
    let mut size = expected;
    let mut query = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, sid];
    // SAFETY: sysctl gets a valid query and one writable record of the given size.
    let status = unsafe {
        libc::sysctl(
            query.as_mut_ptr(),
            query.len() as u32,
            info.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    // A missing process succeeds with no data.
    ensure!(status == 0 && size == expected, "terminal session ended");
    // SAFETY: the OS returned the complete record, and any bytes are valid here.
    let info = unsafe { info.assume_init() };
    ensure!(
        info.pid == sid && u32::from(info.stat) != libc::SZOMB,
        "terminal session ended"
    );
    ensure!(info.tty != -1, "no controlling terminal");
    // Keep the format that older versions saved with each registration.
    Ok(format!(
        "{}-{}-{}",
        info.start.tv_sec, info.start.tv_usec, info.tty as u32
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

// Restarting Claude Code gives the same conversation a new inbox. Give it its
// name and history back. Only an exact, unambiguous match counts.
pub(crate) async fn restore(
    s: &Shared,
    running: &[claude::Running],
    caller: Option<&Path>,
) -> Result<()> {
    let inboxes = || -> Vec<(Registration, PathBuf)> {
        let c = s.borrow();
        let regs = c.disk.regs.values();
        regs.filter_map(|r| match serde_json::from_str(&r.binding).ok()? {
            Session::Claude { path, .. } if r.agent.adapter == "claude" => Some((r.clone(), path)),
            _ => None,
        })
        .collect()
    };
    let verified = |r: &Registration| {
        let session: Session = serde_json::from_str(&r.binding)?;
        Ok::<_, anyhow::Error>(session.verified().err())
    };
    if caller.is_some_and(|path| {
        inboxes()
            .iter()
            .any(|(r, p)| p == path && matches!(verified(r), Ok(None)))
    }) {
        return Ok(());
    }
    for (r, path) in inboxes() {
        if let Some(reason) = verified(&r)? {
            s.borrow_mut().unpublish(&r, reason)?;
        } else if !running.iter().any(|x| x.socket == path)
            && running.iter().any(|x| {
                let c = s.borrow();
                c.disk.identities.holds(&r.agent.session, &x.conversation)
            })
            && UnixStream::connect(&path)
                .await
                .is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused)
        {
            // The old process crashed without removing its socket.
            s.borrow_mut().unpublish(&r, "socket closed")?;
        } else if let Some(live) = running.iter().find(|x| x.socket == path) {
            let (session, conversation) = (&r.agent.session, &live.conversation);
            let mut c = s.borrow_mut();
            if c.disk.identities.may_hold(session, conversation) {
                c.edit(|d| {
                    d.identities.hold(session, conversation);
                    Ok(())
                })?;
            }
        }
    }
    let taken = inboxes();
    for live in running {
        let twins = running
            .iter()
            .filter(|x| x.conversation == live.conversation);
        if twins.count() > 1 || taken.iter().any(|(_, path)| *path == live.socket) {
            continue;
        }
        let lost = s.borrow().disk.identities.lost(&live.conversation);
        let Some((key, name)) = lost else { continue };
        if s.borrow().disk.regs.contains_key(&name) {
            continue;
        }
        let Ok(socket) = checked_socket(&live.socket) else {
            continue;
        };
        if UnixStream::connect(&live.socket).await.is_err() {
            continue;
        }
        let session = Session::Claude {
            path: live.socket.clone(),
            stamp: socket_stamp(&socket),
        };
        let reg = session.register(name.clone()).await?;
        let mut c = s.borrow_mut();
        c.publish(&reg, false, Some(&key))?;
        eprintln!(
            "restored {name}@{} (claude): its conversation was restarted",
            c.disk.host
        );
    }
    Ok(())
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
    let Some(notice) = delivery::due(s, &r) else {
        return Ok(());
    };
    let path = match &session {
        Session::Terminal { .. } => return Ok(()),
        Session::Codex { thread } => {
            let text = notice.text(true, true)?;
            let route = codex::prepare(thread).await;
            if matches!(route, codex::Route::Busy) {
                return Ok(());
            }
            return delivery::deliver(s, &r, notice, codex::notify(route, thread, &text)).await;
        }
        Session::Claude { path, .. } => path,
    };
    // Claude Code expects one JSON object per line. Only the content
    // contains peer data, including any embedded newlines or JSON.
    let mut frame = serde_json::to_vec(&serde_json::json!({
        "type": "user",
        "message": {"role": "user", "content": notice.text(false, true)?}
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
    delivery::deliver(s, &r, notice, async {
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
    let threads: Vec<_> = bindings.iter().map(|(_, _, t)| t.clone()).collect();
    let states = codex::states(&threads).await;
    let states = bindings
        .into_iter()
        .map(|(name, session, t)| (name, session, codex::state(states.as_ref(), &t)))
        .collect();
    set_states(s, states)
}

fn refresh_claude(s: &Shared, running: &[claude::Running]) -> Result<()> {
    let states = s
        .borrow()
        .disk
        .regs
        .values()
        // Still unverified after a daemon restart.
        .filter(|r| r.agent.adapter == "claude" && r.agent.state != "unavailable")
        .filter_map(|r| {
            let Session::Claude { path, .. } = serde_json::from_str(&r.binding).ok()? else {
                return None;
            };
            let live = running.iter().find(|x| x.socket == path);
            let state = live.map_or("available", |x| x.state());
            Some((r.agent.name.clone(), r.agent.session.clone(), state))
        })
        .collect();
    set_states(s, states)
}

// Runs in the delivery loop, so a registration never changes during a delivery.
fn set_states(s: &Shared, states: Vec<(String, String, &str)>) -> Result<()> {
    let mut c = s.borrow_mut();
    let changes: Vec<_> = states
        .into_iter()
        .filter(|(name, session, state)| {
            let reg = c.disk.regs.get(name);
            reg.is_some_and(|r| r.agent.session == *session && r.agent.state != *state)
        })
        .collect();
    if changes.is_empty() {
        return Ok(());
    }
    c.edit(|d| {
        for (name, _, state) in changes {
            if let Some(reg) = d.regs.get_mut(&name) {
                reg.agent.state = state.into();
            }
        }
        Ok(())
    })
}

pub async fn run(s: Shared) {
    let mut next_check = tokio::time::Instant::now();
    loop {
        let running = claude::running();
        if let Err(e) = restore(&s, &running, None).await {
            eprintln!("session restore: {e}");
        }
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
        if let Err(e) = refresh_claude(&s, &running) {
            eprintln!("Claude state: {e}");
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

    // launchd belongs to root and has no terminal. An ordinary Terminal
    // window is led by root's login process, so reading it must be allowed.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_session_leader_owned_by_root_can_be_read() {
        let error = leader(1).unwrap_err().to_string();
        assert_eq!(error, "no controlling terminal");
        assert!(leader(i32::MAX).is_err());
    }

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
