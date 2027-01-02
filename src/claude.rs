//! Claude Code's own list of running sessions. The format is undocumented, so
//! anything missing or unexpected means "unknown" and never an error.
use serde::Deserialize;
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Running {
    pid: i32,
    // Survives a restart with --continue or --resume. /clear starts a new one.
    #[serde(rename = "sessionId")]
    pub conversation: String,
    #[serde(rename = "messagingSocketPath")]
    pub socket: PathBuf,
    #[serde(default)]
    entrypoint: String,
    #[serde(default)]
    status: String,
}

impl Running {
    pub fn state(&self) -> &'static str {
        match self.status.as_str() {
            "busy" => "working",
            // "shell": the turn is over, but a background command still runs.
            "idle" | "shell" => "idle",
            // An approval, a question or another dialog is open.
            "waiting" => "blocked",
            _ => "available",
        }
    }
    pub fn background(&self) -> bool {
        self.status == "shell"
    }
}

fn directory() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    let home = var("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(var("HOME")?).join(".claude")))?;
    Some(home.join("sessions"))
}

pub fn running() -> Vec<Running> {
    directory().map(|d| running_in(&d)).unwrap_or_default()
}

// A crash can leave the file behind.
fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    pid > 0 && unsafe { libc::kill(pid, 0) } == 0
}

fn running_in(dir: &Path) -> Vec<Running> {
    // SAFETY: geteuid has no arguments or preconditions.
    let uid = unsafe { libc::geteuid() };
    let private = |m: &fs::Metadata| m.uid() == uid && m.mode() & 0o002 == 0;
    if !fs::metadata(dir).is_ok_and(|m| m.is_dir() && private(&m)) {
        return vec![];
    }
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter(|p| {
            fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && private(&m) && m.len() < 65536)
        })
        .filter_map(|p| serde_json::from_slice::<Running>(&fs::read(p).ok()?).ok())
        .filter(|r| Uuid::parse_str(&r.conversation).is_ok() && alive(r.pid))
        // A one-off claude -p run must not take over a conversation's name.
        .filter(|r| r.entrypoint != "sdk-cli")
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn only_complete_private_records_count() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("sessions");
        assert!(running_in(&dir).is_empty());
        fs::create_dir(&dir).unwrap();
        let id = "31111111-2222-4333-8444-555555555555";
        let pid = std::process::id() as i32;
        let good = format!(
            r#"{{"pid":{pid},"sessionId":"{id}","messagingSocketPath":"/run/7.sock","status":"busy"}}"#
        );
        for (name, text) in [
            ("1.json", good.as_str()),
            ("2.json", "{"),
            ("3.json", r#"{"pid":7,"status":"idle"}"#),
            ("4.json", &good.replace(id, "../x")),
            (
                "print.json",
                &good.replace("busy\"", "busy\",\"entrypoint\":\"sdk-cli\""),
            ),
            ("dead.json", &good.replace(&pid.to_string(), "0")),
            ("5.key", good.as_str()),
            ("open.json", good.as_str()),
        ] {
            fs::write(dir.join(name), text).unwrap();
        }
        symlink(dir.join("1.json"), dir.join("6.json")).unwrap();
        let mode = |path: &Path, mode| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap()
        };
        mode(&dir.join("open.json"), 0o666);
        let expected = Running {
            pid,
            entrypoint: String::new(),
            status: "busy".into(),
            conversation: id.into(),
            socket: "/run/7.sock".into(),
        };
        assert_eq!(running_in(&dir), [expected]);
        for (status, state) in [
            ("busy", "working"),
            ("idle", "idle"),
            ("shell", "idle"),
            ("waiting", "blocked"),
            ("new word", "available"),
        ] {
            fs::write(dir.join("1.json"), good.replace("busy", status)).unwrap();
            assert_eq!(running_in(&dir)[0].state(), state);
        }
        mode(&dir, 0o777);
        assert!(running_in(&dir).is_empty());
    }
}
