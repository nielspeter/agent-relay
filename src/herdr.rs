//! Herdr 0.9.5 CLI adapter. Local process metadata never enters the directory.
use crate::core::*;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{path::Path, process::Stdio};
use tokio::{
    process::Command,
    time::{Duration, sleep, timeout},
};

async fn command(args: &[&str]) -> Result<Value> {
    let bin = std::env::var_os("HERDR_BIN_PATH").unwrap_or_else(|| "herdr".into());
    let out = timeout(
        Duration::from_secs(6),
        Command::new(bin)
            .args(args)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await??;
    ensure!(
        out.status.success(),
        "Herdr command failed ({})",
        out.status
    );
    Ok(serde_json::from_slice::<Value>(&out.stdout)?["result"].take())
}

pub async fn agents() -> Result<Vec<Value>> {
    let mut result = command(&["agent", "list"]).await?;
    serde_json::from_value(result["agents"].take()).context("expected Herdr result.agents")
}

pub async fn workspaces() -> Result<Vec<Value>> {
    let mut result = command(&["workspace", "list"]).await?;
    serde_json::from_value(result["workspaces"].take()).context("expected Herdr result.workspaces")
}

pub fn workspace_label<'a>(item: &Value, workspaces: &'a [Value]) -> Option<&'a str> {
    let id = item["workspace_id"].as_str()?;
    workspaces.iter().find(|w| w["workspace_id"] == id)?["label"].as_str()
}

fn identify(item: &Value, process: &Value) -> Result<(String, String, String)> {
    let provider = item["agent"]
        .as_str()
        .filter(|p| valid(p))
        .context("missing agent kind")?;
    let terminal = item["terminal_id"].as_str().context("missing terminal")?;
    let foreground = process["foreground_processes"]
        .as_array()
        .context("missing foreground processes")?;
    let matched = foreground
        .iter()
        .find(|p| {
            let name = p["name"].as_str().unwrap_or("").to_ascii_lowercase();
            name == provider
                || name.starts_with(&format!("{provider}-"))
                || name.starts_with(&format!("{provider} "))
        })
        // Native Claude Code can report a version as its process name.
        // Prefer existing name matches so a helper cannot change a bound PID.
        .or_else(|| {
            foreground.iter().find(|p| {
                p["argv0"]
                    .as_str()
                    .and_then(|arg| Path::new(arg).file_name())
                    .and_then(|base| base.to_str())
                    .is_some_and(|base| base.eq_ignore_ascii_case(provider))
            })
        })
        .context("agent not confirmed in foreground")?;
    let pid = matched["pid"].as_u64().context("no foreground pid")?;
    let state = if item["launch_pending"] == true
        || item["screen_detection_skipped"] == true
        || item["interactive_ready"] == false
    {
        "unknown"
    } else {
        item["agent_status"].as_str().unwrap_or("unknown")
    };
    ensure!(valid(state), "invalid agent state");
    let binding =
        serde_json::to_string(&(terminal, provider, pid, &item["agent_session"]["value"]))?;
    Ok((binding, provider.to_owned(), state.to_owned()))
}

async fn foreground(item: &Value, pane: &str) -> Result<(String, String, String)> {
    let info = command(&["pane", "process-info", "--pane", pane]).await?;
    let proc = &info["process_info"];
    ensure!(proc["pane_id"] == pane, "pane mismatch");
    identify(item, proc)
}

pub async fn register(pane: &str, name: Option<String>) -> Result<Registration> {
    let item = agents()
        .await?
        .into_iter()
        .find(|a| a["pane_id"] == pane)
        .context("no agent in calling pane")?;
    let (witness, provider, state) = foreground(&item, pane).await?;
    let name = match name {
        Some(explicit) => explicit,
        None => workspace_label(&item, &workspaces().await?)
            .filter(|s| valid(s))
            .context("workspace label is unavailable or invalid. Provide an explicit agent name")?
            .to_owned(),
    };
    Ok(Registration {
        binding: format!("{pane}|{witness}"),
        agent: Agent {
            name,
            session: id(),
            provider,
            adapter: "herdr".into(),
            state,
        },
    })
}
pub fn pane(r: &Registration) -> Option<&str> {
    r.binding.split_once('|').map(|v| v.0)
}

enum Observation {
    Same(String),
    Removed(&'static str),
    Unknown,
}

async fn observe(reg: &Registration, all: &[Value]) -> Observation {
    let Some(pane) = pane(reg) else {
        return Observation::Unknown;
    };
    let Some(item) = all.iter().find(|a| a["pane_id"] == pane) else {
        return Observation::Removed("pane missing");
    };
    match foreground(item, pane).await {
        Ok((witness, _, state)) if reg.binding == format!("{pane}|{witness}") => {
            Observation::Same(state)
        }
        Ok(_) => Observation::Removed("pane session replaced"),
        Err(_) => Observation::Unknown,
    }
}

pub async fn verify(reg: &Registration) -> Result<()> {
    ensure!(
        matches!(observe(reg, &agents().await?).await, Observation::Same(_)),
        "agent identity unconfirmed"
    );
    Ok(())
}

async fn deliver(s: &Shared, r: &Registration) -> Result<()> {
    let Some(m) = crate::delivery::next(s, r) else {
        return Ok(());
    };
    let Observation::Same(state) = observe(r, &agents().await?).await else {
        return Ok(());
    };
    if state != "idle" && state != "done" {
        return Ok(());
    }
    let pane = pane(r).context("missing pane")?;
    let prompt = if r.agent.provider.eq_ignore_ascii_case("codex") {
        crate::codex::notice(&m, false)?
    } else {
        crate::delivery::prompt(&m, false)
    };
    crate::delivery::submit(s, r, m, command(&["agent", "prompt", pane, &prompt])).await
}

pub(crate) async fn reconcile(s: &Shared) -> Result<()> {
    let regs = s
        .borrow()
        .disk
        .regs
        .values()
        .filter(|r| r.agent.adapter == "herdr")
        .cloned()
        .collect::<Vec<_>>();
    if regs.is_empty() {
        return Ok(());
    }
    let all = agents().await;
    for mut r in regs {
        let obs = match &all {
            Ok(list) => observe(&r, list).await,
            Err(_) => Observation::Unknown,
        };
        let state = match obs {
            Observation::Removed(reason) => {
                s.borrow_mut().unpublish(&r, reason)?;
                continue;
            }
            Observation::Unknown => "unavailable".into(),
            Observation::Same(state) => state,
        };
        let ready = s.borrow_mut().edit(|d| {
            if d.regs.get(&r.agent.name) != Some(&r) {
                return Ok(false);
            }
            r.agent.state = state;
            d.regs.insert(r.agent.name.clone(), r.clone());
            Ok(matches!(r.agent.state.as_str(), "idle" | "done"))
        })?;
        if ready {
            deliver(s, &r).await?
        }
    }
    Ok(())
}

pub async fn run(s: Shared) {
    loop {
        if let Err(e) = reconcile(&s).await {
            eprintln!("Herdr: {e}")
        }
        sleep(Duration::from_secs(2)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn claude() -> Value {
        json!({"agent":"claude","terminal_id":"t1","agent_status":"idle",
               "agent_session":{"value":"live"}})
    }

    #[test]
    fn version_named_claude_matches_argv0_basename() {
        for argv0 in ["claude", "/Users/test/.local/bin/claude"] {
            let process = json!({"foreground_processes":[
                {"pid":83775,"name":"2.1.358","argv0":argv0}
            ]});
            let (binding, provider, state) = identify(&claude(), &process).unwrap();
            assert_eq!(provider, "claude");
            assert_eq!(state, "idle");
            assert_eq!(binding, json!(["t1", "claude", 83775, "live"]).to_string());
        }
    }

    #[test]
    fn version_alone_or_unrelated_argv0_is_not_an_agent() {
        for argv0 in [
            Value::Null,
            json!("bash"),
            json!("/claude/bin/other"),
            json!("claude-helper"),
        ] {
            let process = json!({"foreground_processes":[
                {"pid":83775,"name":"2.1.358","argv0":argv0}
            ]});
            assert!(identify(&claude(), &process).is_err());
        }
    }

    #[test]
    fn existing_process_name_match_keeps_its_pid() {
        let process = json!({"foreground_processes":[
            {"pid":1,"name":"2.1.358","argv0":"claude"},
            {"pid":2,"name":"claude-code"}
        ]});
        let (binding, _, _) = identify(&claude(), &process).unwrap();
        assert_eq!(binding, json!(["t1", "claude", 2, "live"]).to_string());
    }
}
