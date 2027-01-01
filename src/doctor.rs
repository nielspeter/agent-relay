//! Read-only diagnostics. No messages, session bindings or private identifiers.
use crate::{codex, core::*, network, session};
use serde_json::{Value, json};

fn diagnose(c: &Core, target: &str, states: Option<&codex::States>) -> Value {
    let address = match c.qualify(target) {
        Ok(address) => address,
        // A retired name must never hide an ambiguous live route.
        Err(_)
            if valid(target)
                && !c
                    .links
                    .values()
                    .any(|l| l.ready && l.agents.contains_key(target))
                && c.disk.identities.removal(target).is_some() =>
        {
            format!("{target}@{}", c.disk.host)
        }
        Err(e) => {
            return json!({"issue":e.to_string(),"hint":"Check relay agents and use a full address."});
        }
    };
    let (name, host) = address.split_once('@').expect("qualified address");
    if host != c.disk.host {
        if !c.disk.trust.contains_key(host) {
            return json!({"address":address,"issue":"unpaired host","hint":"Verify the host name and pairing."});
        }
        if !c.links.get(host).is_some_and(|l| l.ready) {
            return json!({"address":address,"issue":"peer disconnected","hint":"Check relay peers and the initiating host's saved route."});
        }
    }
    let Ok(mut a) = c.resolve(&address) else {
        if host == c.disk.host
            && !c.disk.regs.contains_key(name)
            && let Some((at, reason)) = c.disk.identities.removal(name)
        {
            return json!({"address":address,"issue":"agent unpublished","reason":reason,
                "removed_at":at,"hint":"Check relay whoami in the intended session."});
        }
        let issue = if host == c.disk.host && c.disk.regs.contains_key(name) {
            "local session unavailable"
        } else {
            "agent unpublished"
        };
        return json!({"address":address,"issue":issue,"hint":"Check relay whoami in the intended session."});
    };
    if host == c.disk.host
        && a.adapter == "codex"
        && let Some(reg) = c.disk.regs.get(name)
        && let Ok(session::Session::Codex { thread }) = serde_json::from_str(&reg.binding)
    {
        a.state = codex::state(states, &thread).into();
    }
    let hint = match (a.adapter.as_str(), a.state.as_str()) {
        (_, "blocked") => "Waiting for its user to answer an approval prompt or a question.",
        ("codex", "loaded" | "idle" | "working") => {
            "The App Server has this thread in memory. An open terminal is not guaranteed."
        }
        ("codex", "unloaded") => {
            "The thread is absent from the local App Server. Check the recipient's active thread and CODEX_HOME."
        }
        ("codex", _) => {
            "Thread availability is unknown. Check the recipient's App Server and service environment."
        }
        ("herdr", "idle" | "done") => {
            "The pane appears ready. Herdr verifies its identity again before submission."
        }
        ("herdr", _) => {
            "Waiting for the same pane to become ready. Check for busy work or an approval prompt."
        }
        ("terminal" | "manual", _) => "Inbox only. The recipient must check relay inbox.",
        ("claude", _) => "A socket write can still be held or refused by Claude Code.",
        _ => "Check the receiving adapter.",
    };
    json!({"address":address,"adapter":a.adapter,"state":a.state,"hint":hint})
}

pub async fn report(s: &Shared, address: Option<String>, tailscale: bool) -> Value {
    let probe = async {
        if !tailscale {
            return None;
        }
        Some(match network::discover().await {
            Ok((_, nodes)) => {
                json!({"candidates":nodes.values().map(|n| json!({"name":n.name,"online":n.online})).collect::<Vec<_>>()})
            }
            Err(_) => {
                json!({"issue":"Cannot read Tailscale IPv4 status. Check tailscale status on the daemon PATH."})
            }
        })
    };
    let threads: Vec<_> = s
        .borrow()
        .disk
        .regs
        .values()
        .filter_map(|r| match serde_json::from_str(&r.binding).ok()? {
            session::Session::Codex { thread } => Some(thread),
            _ => None,
        })
        .collect();
    let (states, cli, discovery) = tokio::join!(codex::states(&threads), codex::check_cli(), probe);
    let c = s.borrow();
    let peers = c
        .disk
        .trust
        .keys()
        .map(|name| {
            let link = c.links.get(name).filter(|l| l.ready);
            json!({"host":name,"connected":link.is_some(),"transport":link.map(|l| &l.transport)})
        })
        .collect::<Vec<_>>();
    let mut report = json!({"host":c.disk.host, "daemon_version":env!("CARGO_PKG_VERSION"),"peers":peers,
        "codex_queue_available":cli.is_ok(),"codex_app_server_available":states.is_some()});
    if let Some(results) = discovery {
        report["tailscale"] = results;
    }
    if let Some(address) = address {
        report["target"] = diagnose(&c, &address, states.as_ref());
    }
    report
}
