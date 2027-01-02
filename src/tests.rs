use super::*;
use crate::{
    api::Caller,
    core::{Agent, Core, Registration, Shared, Status},
    mail::Mail,
};
use serde_json::json;
use std::process::Stdio;
use tempfile::tempdir;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    time::{sleep, timeout},
};

fn node(dir: &Path, host: &str) -> Shared {
    Core::open(&dir.join(host), Some(host.to_string())).unwrap()
}
fn caller(token: &str) -> Caller {
    Caller {
        pane: None,
        token: Some(token.into()),
        ..Caller::default()
    }
}
async fn call(s: &Shared, token: &str, a: Action) -> Result<Value> {
    // Exercise both halves of the local API, including its JSON framing.
    let (client, server) = tokio::io::duplex(8192);
    let (result, served) = tokio::join!(
        api::exchange(client, caller(token), a),
        api::serve(s.clone(), server)
    );
    served?;
    result
}
async fn reg(s: &Shared, name: &str) -> String {
    call(
        s,
        "",
        Action::Register {
            resume: false,
            resume_id: None,
            name: Some(name.into()),
            manual: true,
            pane: None,
        },
    )
    .await
    .unwrap()
    .as_str()
    .unwrap()
    .to_string()
}
async fn trust(s: &Shared, host: &str, key: String) {
    call(
        s,
        "",
        Action::Trust {
            host: host.into(),
            node: None,
            key,
        },
    )
    .await
    .unwrap();
}
async fn invite(s: &Shared, host: &str) -> String {
    call(
        s,
        "",
        Action::Invite {
            host: host.into(),
            node: None,
        },
    )
    .await
    .unwrap()
    .as_str()
    .unwrap()
    .into()
}
fn launch(s: &Shared, stream: tokio::io::DuplexStream) -> tokio::task::JoinHandle<Result<()>> {
    let (r, w) = tokio::io::split(stream);
    spawn_local(link::run(
        s.clone(),
        r,
        w,
        link::Endpoint {
            expected: None,
            node: None,
        },
    ))
}
fn connect(a: &Shared, b: &Shared) {
    let (x, y) = tokio::io::duplex(8192);
    launch(a, x);
    launch(b, y);
}
async fn wait_for(mut f: impl FnMut() -> bool) {
    timeout(Duration::from_secs(8), async {
        while !f() {
            sleep(Duration::from_millis(20)).await
        }
    })
    .await
    .unwrap()
}
// Publish a live agent without running its adapter, so messages stay queued.
fn live(s: &Shared, name: &str, resume: bool) -> Agent {
    let agent = Agent {
        name: name.into(),
        session: core::id().unwrap(),
        provider: "claude".into(),
        adapter: "claude".into(),
        state: "available".into(),
    };
    let reg = Registration {
        binding: agent.session.clone(),
        agent: agent.clone(),
    };
    s.borrow_mut()
        .edit(|d| {
            d.identities.bind(&agent, resume, None)?;
            d.regs.insert(name.into(), reg);
            Ok(())
        })
        .unwrap();
    agent
}
async fn end(s: &Shared, name: &str) {
    call(s, "", Action::Unregister { name: name.into() })
        .await
        .unwrap();
}
fn mail(s: &Shared) -> Vec<Mail> {
    s.borrow().disk.mail.select("true", &[]).unwrap()
}
fn statuses(s: &Shared) -> Vec<Status> {
    mail(s).iter().map(|m| m.status).collect()
}
fn alerts(s: &Shared) -> Vec<bool> {
    mail(s).iter().map(|m| m.alert.is_some()).collect()
}
// Simulate another host, another time or an adapter.
fn change(s: &Shared, i: usize, f: impl FnOnce(&mut Mail)) {
    let mut row = mail(s).remove(i);
    f(&mut row);
    s.borrow_mut().edit(|d| d.mail.replace(&row)).unwrap()
}
fn change_all(s: &Shared, f: impl Fn(&mut Mail)) {
    (0..mail(s).len()).for_each(|i| change(s, i, &f))
}
fn set(s: &Shared, i: usize, status: Status) {
    change(s, i, |m| m.status = status)
}
fn answered(s: &Shared, question: &core::Message) -> bool {
    s.borrow().disk.answer(question).unwrap().is_some()
}
fn receipt(s: &Shared, i: usize) -> Value {
    s.borrow().disk.receipt(&mail(s)[i]).unwrap()
}
fn next(s: &Shared, r: &Registration) -> Option<core::Message> {
    delivery::next(s, r).unwrap()
}
async fn answer(s: &Shared, token: &str, body: &str) {
    wait_for(|| {
        mail(s)
            .iter()
            .any(|m| m.message.asked && m.message.recipient() == s.borrow().disk.host)
    })
    .await;
    let inbox = call(
        s,
        token,
        Action::Inbox {
            sent: false,
            id: None,
        },
    )
    .await
    .unwrap();
    let question = inbox
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["asked"] == true)
        .unwrap();
    let id = question["id"].as_str().unwrap().to_string();
    call(
        s,
        token,
        Action::Reply {
            id,
            body: body.into(),
        },
    )
    .await
    .unwrap();
}
async fn ask(s: &Shared, token: &str, address: &str) -> Value {
    call(
        s,
        token,
        Action::Ask {
            address: address.into(),
            body: "Is this bidirectional?".into(),
            timeout: "6s".into(),
            no_wait: false,
        },
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn child_relay() {
    let Ok(key) = std::env::var("RELAY_TEST_CHILD_KEY") else {
        return;
    };
    LocalSet::new()
        .run_until(async {
            let tmp = tempdir().unwrap();
            let s = node(tmp.path(), "linux");
            trust(&s, "macbook", key).await;
            let token = reg(&s, "backend").await;
            // Leave stdout to the Rust test runner. stdin/stderr carry the two pipe directions.
            let task = spawn_local(link::run(
                s.clone(),
                tokio::io::stdin(),
                tokio::io::stderr(),
                link::Endpoint {
                    expected: None,
                    node: None,
                },
            ));
            wait_for(|| s.borrow().resolve("architect@macbook").is_ok()).await;
            assert_eq!(
                ask(&s, &token, "architect@macbook").await,
                "answer from Mac"
            );
            answer(&s, &token, "answer from Linux").await;
            wait_for(|| {
                statuses(&s)
                    .iter()
                    .all(|status| *status == Status::Submitted)
            })
            .await;
            task.abort();
        })
        .await;
}

#[tokio::test]
async fn two_processes_one_stream_both_directions() {
    LocalSet::new()
        .run_until(async {
            let tmp = tempdir().unwrap();
            let s = node(tmp.path(), "macbook");
            let key = invite(&s, "linux").await;
            let token = reg(&s, "architect").await;
            let mut child = tokio::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tests::child_relay"])
                .env("RELAY_TEST_CHILD_KEY", key)
                .stdin(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let task = spawn_local(link::run(
                s.clone(),
                child.stderr.take().unwrap(),
                child.stdin.take().unwrap(),
                link::Endpoint {
                    expected: Some("linux".into()),
                    node: None,
                },
            ));
            answer(&s, &token, "answer from Mac").await;
            assert_eq!(ask(&s, &token, "backend@linux").await, "answer from Linux");
            sleep(Duration::from_millis(700)).await;
            s.borrow_mut().links.clear();
            let _ = task.await;
            assert!(
                timeout(Duration::from_secs(8), child.wait())
                    .await
                    .unwrap()
                    .unwrap()
                    .success()
            );
            wait_for(|| s.borrow().links.is_empty()).await;
        })
        .await;
}

#[tokio::test]
async fn directory_reconnect_revocation_and_late_reply() {
    LocalSet::new()
        .run_until(async {
            let tmp = tempdir().unwrap();
            let a = node(tmp.path(), "a");
            let b = node(tmp.path(), "b");
            trust(&b, "a", invite(&a, "b").await).await;
            let first = reg(&a, "alice").await;
            connect(&a, &b);
            wait_for(|| b.borrow().resolve("alice@a").is_ok()).await;
            let other = reg(&b, "bob").await;
            wait_for(|| a.borrow().resolve("bob@b").is_ok()).await;
            let result = call(
                &a,
                &first,
                Action::Ask {
                    address: "bob@b".into(),
                    body: "test".into(),
                    timeout: "1s".into(),
                    no_wait: false,
                },
            )
            .await;
            assert!(result.unwrap_err().to_string().contains("timed out"));
            a.borrow_mut().links.clear();
            wait_for(|| b.borrow().links.is_empty()).await;
            connect(&a, &b);
            wait_for(|| b.borrow().resolve("alice@a").is_ok()).await;
            answer(&b, &other, "late").await;
            wait_for(|| mail(&a).len() == 2).await;
            assert_eq!(
                call(
                    &a,
                    &first,
                    Action::Inbox {
                        sent: false,
                        id: None
                    }
                )
                .await
                .unwrap()[0]["body"],
                "late"
            );
            call(
                &a,
                "",
                Action::Unregister {
                    name: "alice".into(),
                },
            )
            .await
            .unwrap();
            wait_for(|| b.borrow().resolve("alice@a").is_err()).await;
            call(&b, "", Action::Revoke { host: "a".into() })
                .await
                .unwrap();
            wait_for(|| a.borrow().links.is_empty()).await;
            assert!(a.borrow().resolve("bob@b").is_err());
        })
        .await;
}

#[tokio::test]
async fn wrong_pairing_never_exposes_directory() {
    LocalSet::new()
        .run_until(async {
            let tmp = tempdir().unwrap();
            let a = node(tmp.path(), "a");
            let b = node(tmp.path(), "b");
            invite(&a, "b").await;
            invite(&b, "a").await;
            let (x, y) = tokio::io::duplex(8192);
            let (l, r) = tokio::join!(launch(&a, x), launch(&b, y));
            assert!(l.unwrap().is_err() && r.unwrap().is_err());
            assert!(a.borrow().links.is_empty() && b.borrow().links.is_empty());
        })
        .await;
}

#[tokio::test]
async fn sqlite_recovery_and_identity_checks() {
    let tmp = tempdir().unwrap();
    let s = node(tmp.path(), "a");
    let alice = reg(&s, "alice").await;
    let bob = reg(&s, "bob").await;
    assert!(call(&s, "wrong", Action::Whoami).await.is_err());
    assert!(
        call(
            &s,
            &alice,
            Action::Send {
                address: "bob@a".into(),
                body: "bad\x1b[A".into()
            }
        )
        .await
        .is_err()
    );
    call(
        &s,
        &alice,
        Action::Send {
            address: "bob@a".into(),
            body: "hello ' 🦀".into(),
        },
    )
    .await
    .unwrap();
    set(&s, 0, Status::Submitting);
    drop(s);
    let s = node(tmp.path(), "a");
    let rows = call(
        &s,
        &bob,
        Action::Inbox {
            sent: false,
            id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(rows[0]["body"], "hello ' 🦀");
    assert_eq!(rows[0]["status"], "uncertain");
    call(&s, "", Action::Unregister { name: "bob".into() })
        .await
        .unwrap();
    let replacement = reg(&s, "bob").await;
    assert!(call(&s, &bob, Action::Whoami).await.is_err());
    assert_eq!(
        call(
            &s,
            &replacement,
            Action::Inbox {
                sent: false,
                id: None
            }
        )
        .await
        .unwrap(),
        json!([])
    );
}

#[test]
fn tailscale_only_advertised_ipv4() {
    let report = json!({"Self":{"TailscaleIPs":["100.70.1.1"]},"Peer":{
        "key":{"ID":"node1","HostName":"a","Online":true,"TailscaleIPs":["100.70.1.2"]},
        "other":{"ID":"unrelated","TailscaleIPs":["10.0.0.1"]}}});
    let (_, peers) = network::parse_report(report.to_string().as_bytes()).unwrap();
    assert_eq!(peers.len(), 1);
    assert!(peers["node1"].online);
}
#[tokio::test]
async fn adapter_holds_replaced_target() {
    let tmp = tempdir().unwrap();
    let s = node(tmp.path(), "a");
    let token = reg(&s, "sender").await;
    s.borrow_mut()
        .edit(|d| {
            d.regs.insert(
                "receiver".into(),
                Registration {
                    agent: Agent {
                        name: "receiver".into(),
                        session: core::id()?,
                        adapter: "herdr".into(),
                        provider: "claude".into(),
                        state: "blocked".into(),
                    },
                    binding: "p1|old".into(),
                },
            );
            Ok(())
        })
        .unwrap();
    let r = call(
        &s,
        &token,
        Action::Send {
            address: "receiver@a".into(),
            body: "queued".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(r["status"], "queued");
    let reg = s.borrow().disk.regs["receiver"].clone();
    s.borrow_mut().unpublish(&reg, "pane missing").unwrap();
    assert_eq!(mail(&s)[0].status, Status::Rejected);
}

#[tokio::test]
async fn mcp_denies_operator_tools() {
    let v = mcp::handle(
        Path::new("/"),
        &json!({"id":1,"method":"tools/call","params":{"name":"relay_trust"}}),
    )
    .await;
    assert_eq!(v["result"]["isError"], true)
}

async fn mcp_answers(input: &str) -> Vec<Value> {
    let (mut client, server) = tokio::io::duplex(8192);
    mcp::serve(Path::new("/"), input.as_bytes(), server)
        .await
        .unwrap();
    let mut out = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut client, &mut out)
        .await
        .unwrap();
    out.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[tokio::test]
async fn mcp_answers_after_a_malformed_line() {
    let ping = |id: u8| format!("{}\n", json!({"jsonrpc":"2.0","id":id,"method":"ping"}));
    // The end of the long line would be a request if it were read on its own.
    let long = " ".repeat(link::MAX_FRAME + 1) + &ping(9);
    let input = [&ping(1), "not json\n", &ping(2), &long, &ping(3)].concat();
    let answers = mcp_answers(&input).await;
    let ids: Vec<&Value> = answers.iter().map(|a| &a["id"]).collect();
    assert_eq!(
        ids,
        [&json!(1), &json!(null), &json!(2), &json!(null), &json!(3)]
    );
    for i in [1, 3] {
        assert_eq!(answers[i]["error"]["code"], -32700);
    }
}

#[tokio::test]
async fn mcp_rejects_invalid_requests_but_ignores_notifications() {
    let input = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}
42
[{"jsonrpc":"2.0","id":9,"method":"ping"}]
{}
{"jsonrpc":"2.0","method":false}
{"jsonrpc":"2.0","id":8}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"ping"}
"#;
    let answers = mcp_answers(input).await;
    assert_eq!(answers.len(), 7);
    assert_eq!(answers[0]["id"], 1);
    for answer in &answers[1..5] {
        assert_eq!(
            answer,
            &json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"Invalid Request"}})
        );
    }
    assert_eq!(answers[5]["id"], 8);
    assert_eq!(answers[5]["error"]["code"], -32600);
    assert_eq!(answers[6]["id"], 2);
}

#[tokio::test]
async fn simulated_herdr_readiness_failure_and_replacement() {
    // Isolate CLI environment changes in a child test process.
    if std::env::var_os("RELAY_TEST_FIXTURE").is_none() {
        let dir = tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::simulated_herdr_readiness_failure_and_replacement",
            ])
            .env("RELAY_TEST_FIXTURE", "1")
            .env("RELAY_FIXTURE", dir.path())
            .env(
                "HERDR_BIN_PATH",
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-herdr.sh"),
            )
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let dir = PathBuf::from(std::env::var_os("RELAY_FIXTURE").unwrap());
    let set = |k: &str, v: &str| fs::write(dir.join(k), v).unwrap();
    set("state", "working");
    set("pid", "510");
    set("foreground", "codex");
    let s = node(&dir, "mac");
    let sender = reg(&s, "sender").await;
    let preview = call(&s, "", Action::Local).await.unwrap();
    assert_eq!(preview[0]["default_address"], "writer@mac");
    let published = call(
        &s,
        "",
        Action::Register {
            resume: false,
            resume_id: None,
            name: None,
            manual: false,
            pane: Some("w1:p1".into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(published, "writer@mac");
    let message = || Action::Send {
        address: "writer".into(),
        body: "One 'argument' with spaces".into(),
    };
    call(&s, &sender, message()).await.unwrap();
    for state in ["working", "blocked", "unknown"] {
        set("state", state);
        herdr::reconcile(&s).await.unwrap();
        assert!(!dir.join("prompts").exists());
    }
    set("state", "idle");
    set("foreground", "bash");
    herdr::reconcile(&s).await.unwrap();
    assert!(!dir.join("prompts").exists());
    set("foreground", "codex");
    for _ in 0..2 {
        herdr::reconcile(&s).await.unwrap()
    }
    let prompts = || fs::read_to_string(dir.join("prompts")).unwrap();
    let id = mail(&s)[0].message.id.clone();
    assert!(prompts().starts_with("[RELAY_AGENT_MESSAGE]\nFrom: sender@mac\nTo: writer@mac\n"));
    assert_eq!(
        prompts().matches(&format!("relay inbox --id {id}")).count(),
        1
    );
    assert!(!prompts().contains("One 'argument'"));
    assert_eq!(mail(&s)[0].status, Status::Submitted);
    set("fail", "");
    call(&s, &sender, message()).await.unwrap();
    assert!(herdr::reconcile(&s).await.is_err());
    herdr::reconcile(&s).await.unwrap();
    assert_eq!(mail(&s)[1].status, Status::Uncertain);
    call(&s, &sender, message()).await.unwrap();
    set("pid", "999");
    herdr::reconcile(&s).await.unwrap();
    assert_eq!(mail(&s)[2].status, Status::Rejected);
    assert_eq!(prompts().matches("[RELAY_AGENT_MESSAGE]").count(), 2);
}

#[tokio::test]
async fn a_retired_ask_cannot_consume_the_replacements_answer() {
    let tmp = tempdir().unwrap();
    let s = node(tmp.path(), "home");
    let alice = reg(&s, "alice").await;
    let bob = reg(&s, "bob").await;
    let request = call(
        &s,
        &alice,
        Action::Ask {
            address: "bob".into(),
            body: "before restart".into(),
            timeout: "5s".into(),
            no_wait: false,
        },
    );
    tokio::pin!(request);
    // Keep the API connection open but pause its poll loop during recovery.
    tokio::select! {
        result = &mut request => panic!("ask completed too early: {result:?}"),
        _ = wait_for(|| !s.borrow().waiting_asks.is_empty()) => {}
    }
    call(
        &s,
        "",
        Action::Unregister {
            name: "alice".into(),
        },
    )
    .await
    .unwrap();
    let new = call(
        &s,
        "",
        Action::Register {
            name: Some("alice".into()),
            resume: true,
            resume_id: None,
            manual: true,
            pane: None,
        },
    )
    .await
    .unwrap();
    answer(&s, &bob, "after restart").await;
    assert!(
        request
            .await
            .unwrap_err()
            .to_string()
            .contains("registration changed")
    );
    let rows = call(
        &s,
        new.as_str().unwrap(),
        Action::Inbox {
            sent: false,
            id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(rows[0]["body"], "after restart");
}

#[tokio::test]
async fn an_undelivered_reply_does_not_use_up_the_question() {
    let dir = tempdir().unwrap();
    let s = node(dir.path(), "home");
    let bob = reg(&s, "bob").await;
    let alice = live(&s, "alice", false);
    let question = s
        .borrow_mut()
        .send(&alice, "bob@home", "question".into(), false, None)
        .unwrap();
    let reply = |body: &str| Action::Reply {
        id: question.id.clone(),
        body: body.into(),
    };
    call(&s, &bob, reply("lost")).await.unwrap();
    end(&s, "alice").await;
    set(&s, 1, Status::Expired);
    live(&s, "alice", true);
    let fetched = |value| change(&s, 1, |m| m.fetched = value);
    // The sender read this reply before its session ended, so it counts.
    fetched(true);
    assert_eq!(receipt(&s, 0), "answered");
    assert!(call(&s, &bob, reply("extra")).await.is_err());
    fetched(false);
    assert_eq!(receipt(&s, 0), "submitted");
    call(&s, &bob, reply("again")).await.unwrap();
    assert_eq!(receipt(&s, 0), "answered");
    let err = call(&s, &bob, reply("third")).await.unwrap_err();
    assert!(err.to_string().contains("already answered"));
}

#[tokio::test]
async fn an_answer_waits_for_its_asker_to_come_back() {
    let dir = tempdir().unwrap();
    let s = node(dir.path(), "home");
    let bob = reg(&s, "bob").await;
    let alice = live(&s, "alice", false);
    let send = |from: &Agent, to: &str, asked| {
        let mut c = s.borrow_mut();
        c.send(from, to, "text".into(), asked, None).unwrap()
    };
    let question = send(&alice, "bob@home", true);
    let reply = Action::Reply {
        id: question.id.clone(),
        body: "the answer".into(),
    };
    call(&s, &bob, reply).await.unwrap();
    let sender = s.borrow().resolve("bob@home").unwrap();
    send(&sender, "alice@home", false);
    end(&s, "alice").await;
    // Only the answer is kept.
    assert_eq!(statuses(&s)[1..], [Status::Queued, Status::Rejected]);
    assert!(answered(&s, &question));
    let session = |agent: &Agent| Registration {
        binding: agent.session.clone(),
        agent: agent.clone(),
    };
    let readable = |agent: &Agent| s.borrow().disk.owns_endpoint(agent, &mail(&s)[1], false);
    // A different agent that takes the name never gets it.
    let stranger = live(&s, "alice", false);
    assert!(next(&s, &session(&stranger)).is_none() && !readable(&stranger));
    end(&s, "alice").await;
    // Nor does it matter that the one who answered ends.
    end(&s, "bob").await;
    assert_eq!(statuses(&s)[1], Status::Queued);
    // A restarted conversation gets its name back like this.
    let identities = s.borrow().disk.list_identities().unwrap();
    let key = identities.as_array().unwrap().iter().find_map(|row| {
        let key = row["id"].as_str()?;
        let c = s.borrow();
        c.disk.identities.is(&alice.session, key).then_some(key)
    });
    let back = Agent {
        session: core::id().unwrap(),
        ..alice.clone()
    };
    s.borrow_mut()
        .edit(|d| {
            d.identities.bind(&back, false, key)?;
            d.regs.insert("alice".into(), session(&back));
            Ok(())
        })
        .unwrap();
    // An ask of the earlier session that is still being answered goes first.
    let asks = |id: Option<String>| {
        let mut c = s.borrow_mut();
        c.waiting_asks = id
            .into_iter()
            .map(|id| (id, alice.session.clone()))
            .collect();
    };
    asks(Some(question.id.clone()));
    assert!(next(&s, &session(&back)).is_none());
    asks(None);
    assert_eq!(next(&s, &session(&back)).unwrap().body, "the answer");
    assert!(readable(&back));
    // An answer that nobody fetches still expires.
    change(&s, 1, |m| m.message.created -= core::TTL);
    s.borrow_mut().edit(|_| Ok(())).unwrap();
    assert_eq!(statuses(&s)[1], Status::Expired);
    assert!(next(&s, &session(&back)).is_none() && !readable(&back));
}

#[tokio::test]
async fn recovered_replies_require_both_hosts_and_the_original_peer() {
    LocalSet::new()
        .run_until(async {
            let tmp = tempdir().unwrap();
            let a = node(tmp.path(), "a");
            let b = node(tmp.path(), "b");
            trust(&b, "a", invite(&a, "b").await).await;
            let token = reg(&a, "alice").await;
            reg(&b, "bob").await;
            connect(&a, &b);
            wait_for(|| a.borrow().resolve("bob@b").is_ok()).await;
            let sent = call(
                &a,
                &token,
                Action::Send {
                    address: "bob@b".into(),
                    body: "question".into(),
                },
            )
            .await
            .unwrap();
            let id = sent["id"].as_str().unwrap();
            wait_for(|| mail(&a)[0].status == Status::Submitted).await;
            call(&b, "", Action::Unregister { name: "bob".into() })
                .await
                .unwrap();
            let bob = call(
                &b,
                "",
                Action::Register {
                    name: Some("bob".into()),
                    resume: true,
                    resume_id: None,
                    manual: true,
                    pane: None,
                },
            )
            .await
            .unwrap();
            let session = b.borrow().disk.regs["bob"].agent.session.clone();
            {
                let routes = |peer| b.borrow().disk.reply_routes(peer).unwrap();
                assert_eq!(routes("a").received[id], session);
                assert_eq!(routes("other"), core::ReplyRoutes::default());
                for status in [
                    Status::Rejected,
                    Status::Expired,
                    Status::Uncertain,
                    Status::Queued,
                ] {
                    set(&b, 0, status);
                    assert!(routes("a").received.is_empty());
                    let c = b.borrow();
                    let bob = &c.disk.regs["bob"].agent;
                    assert!(!c.disk.owns_endpoint(bob, &mail(&b)[0], false));
                }
                set(&b, 0, Status::Submitted);
                b.borrow_mut().links.get_mut("a").unwrap().routes = None;
            }
            let reply = Action::Reply {
                id: id.into(),
                body: "answer".into(),
            };
            let err = call(&b, bob.as_str().unwrap(), reply).await.unwrap_err();
            assert!(
                err.to_string()
                    .contains("does not support recovered replies")
            );
            assert_eq!(mail(&b).len(), 1);
            wait_for(|| {
                a.borrow()
                    .resolve("bob@b")
                    .is_ok_and(|agent| agent.session == session)
            })
            .await;
            let mut answer = mail(&a)[0].message.clone();
            let mut c = a.borrow_mut();
            answer.reply_to = Some(answer.id.clone());
            answer.id = core::id().unwrap();
            std::mem::swap(&mut answer.from, &mut answer.to);
            answer.dst = answer.src;
            answer.src = session;
            // A replacement session alone cannot reply to an old request.
            let routes = c.links.get_mut("b").unwrap().routes.take().unwrap();
            assert!(c.receive("b", answer.clone()).is_err());
            c.links.get_mut("b").unwrap().routes = Some(core::ReplyRoutes::default());
            assert!(c.receive("b", answer.clone()).is_err());
            c.links.get_mut("b").unwrap().routes = Some(routes);
            assert_eq!(c.receive("b", answer).unwrap(), Status::Submitted);
            drop(c);
            assert_eq!(receipt(&a, 0), "answered");
        })
        .await;
}

#[tokio::test]
async fn duplicate_and_forged_messages() {
    LocalSet::new()
        .run_until(async {
            let tmp = tempdir().unwrap();
            let a = node(tmp.path(), "a");
            let b = node(tmp.path(), "b");
            trust(&b, "a", invite(&a, "b").await).await;
            let token = reg(&a, "alice").await;
            reg(&b, "bob").await;
            connect(&a, &b);
            wait_for(|| {
                a.borrow().resolve("bob@b").is_ok() && b.borrow().resolve("alice@a").is_ok()
            })
            .await;
            call(
                &a,
                &token,
                Action::Send {
                    address: "bob@b".into(),
                    body: "hello".into(),
                },
            )
            .await
            .unwrap();
            wait_for(|| mail(&b).len() == 1).await;
            let mut copy = mail(&a)[0].message.clone();
            let mut c = b.borrow_mut();
            assert_eq!(c.receive("a", copy.clone()).unwrap(), Status::Submitted);
            copy.body = "different".into();
            assert!(c.receive("a", copy.clone()).is_err());
            copy.id = core::id().unwrap();
            copy.reply_to = Some(core::id().unwrap());
            assert!(c.receive("a", copy.clone()).is_err());
            copy.reply_to = None;
            copy.src = core::id().unwrap();
            assert!(c.receive("a", copy).is_err());
            drop(c);
            assert_eq!(mail(&b).len(), 1);
        })
        .await;
}

#[tokio::test]
async fn tailscale_identity_required_before_exchange() {
    LocalSet::new()
        .run_until(async {
            let tmp = tempdir().unwrap();
            let a = node(tmp.path(), "a");
            let b = node(tmp.path(), "b");
            let key = call(
                &a,
                "",
                Action::Invite {
                    host: "b".into(),
                    node: Some("nodeB".into()),
                },
            )
            .await
            .unwrap();
            call(
                &b,
                "",
                Action::Trust {
                    host: "a".into(),
                    node: Some("nodeA".into()),
                    key: key.as_str().unwrap().into(),
                },
            )
            .await
            .unwrap();
            let attach = |s: &Shared, stream, host: &str, node: &str| {
                let (r, w) = tokio::io::split::<tokio::io::DuplexStream>(stream);
                spawn_local(link::run(
                    s.clone(),
                    r,
                    w,
                    link::Endpoint {
                        expected: Some(host.into()),
                        node: Some(node.into()),
                    },
                ))
            };
            let (x, y) = tokio::io::duplex(8192);
            let (left, right) =
                tokio::join!(attach(&a, x, "b", "other"), attach(&b, y, "a", "nodeA"));
            assert!(left.unwrap().is_err() && right.unwrap().is_err());
            assert!(a.borrow().links.is_empty());
            let (x, y) = tokio::io::duplex(8192);
            attach(&a, x, "b", "nodeB");
            attach(&b, y, "a", "nodeA");
            wait_for(|| a.borrow().links.get("b").is_some_and(|l| l.ready)).await;
            assert_eq!(a.borrow().links["b"].transport, "tailscale");
        })
        .await;
}

#[tokio::test]
async fn rejects_large_frames() {
    let mut bytes = &b"1234567890\n"[..];
    assert!(link::read::<_, Value>(&mut bytes, 8).await.is_err());
}

#[tokio::test]
async fn pinned_host_cannot_be_replaced_silently() {
    LocalSet::new()
        .run_until(async {
            let tmp = tempdir().unwrap();
            let other = tempdir().unwrap();
            let a = node(tmp.path(), "a");
            let b = node(tmp.path(), "b");
            let replacement = node(other.path(), "b");
            let key = invite(&a, "b").await;
            trust(&b, "a", key.clone()).await;
            trust(&replacement, "a", key).await;
            connect(&a, &b);
            wait_for(|| a.borrow().links.get("b").is_some_and(|l| l.ready)).await;
            a.borrow_mut().links.clear();
            let (x, y) = tokio::io::duplex(8192);
            let (left, right) = tokio::join!(launch(&a, x), launch(&replacement, y));
            assert!(left.unwrap().is_err() && right.unwrap().is_err());
            assert!(a.borrow().links.is_empty());
        })
        .await;
}

#[tokio::test]
async fn local_and_remote_queues_have_separate_limits() {
    LocalSet::new()
        .run_until(async {
            let tmp = tempdir().unwrap();
            let a = node(tmp.path(), "a");
            let b = node(tmp.path(), "b");
            trust(&b, "a", invite(&a, "b").await).await;
            let sender = live(&a, "sender", false);
            live(&a, "local", false);
            live(&b, "remote", false);
            connect(&a, &b);
            wait_for(|| a.borrow().resolve("remote@b").is_ok()).await;

            // Don't yield to the link while filling both queues.
            let mut c = a.borrow_mut();
            for target in ["remote@b", "local@a"] {
                let mut send = || c.send(&sender, target, "work".into(), false, None);
                for _ in 0..64 {
                    send().unwrap();
                }
                assert_eq!(send().unwrap_err().to_string(), "peer queue full");
            }
        })
        .await;
}

#[tokio::test]
async fn queued_message_expires_and_unsent_outbox_recovers() {
    LocalSet::new()
        .run_until(async {
            let tmp = tempdir().unwrap();
            let a = node(tmp.path(), "a");
            let b = node(tmp.path(), "b");
            trust(&b, "a", invite(&a, "b").await).await;
            let token = reg(&a, "sender").await;
            reg(&b, "target").await;
            connect(&a, &b);
            wait_for(|| a.borrow().resolve("target@b").is_ok()).await;
            {
                let mut c = a.borrow_mut();
                let sender = c.resolve("sender@a").unwrap();
                c.send(&sender, "target@b", "expires".into(), false, None)
                    .unwrap();
                c.send(&sender, "target@b", "recover".into(), false, None)
                    .unwrap();
            }
            change(&a, 0, |m| m.message.created = core::now() - core::TTL - 1);
            a.borrow_mut().links.clear();
            wait_for(|| b.borrow().links.is_empty()).await;
            drop(a);
            let a = node(tmp.path(), "a");
            connect(&a, &b);
            wait_for(|| mail(&a)[1].status == Status::Submitted).await;
            // The peer gets time to report an expiry. Without one it stays unknown.
            assert_eq!(mail(&a)[0].status, Status::Pending);
            change(&a, 0, |m| m.message.created -= core::RECEIPT_GRACE);
            a.borrow_mut().edit(|_| Ok(())).unwrap();
            assert_eq!(mail(&a)[0].status, Status::Uncertain);
            assert_eq!(mail(&b).len(), 1);
            assert_eq!(mail(&b)[0].message.body, "recover");
            assert_eq!(call(&a, &token, Action::Whoami).await.unwrap(), "sender@a");
        })
        .await;
}

#[tokio::test]
async fn the_receiving_host_settles_messages_after_their_sender_ends() {
    LocalSet::new()
        .run_until(async {
            let tmp = tempdir().unwrap();
            let a = node(tmp.path(), "a");
            let b = node(tmp.path(), "b");
            trust(&b, "a", invite(&a, "b").await).await;
            let alice = live(&a, "alice", false);
            let bob = live(&b, "bob", false);
            connect(&a, &b);
            wait_for(|| a.borrow().resolve("bob@b").is_ok()).await;
            let sent = a
                .borrow_mut()
                .send(&alice, "bob@b", "work".into(), true, None)
                .unwrap();
            wait_for(|| statuses(&a) == [Status::Queued]).await;
            end(&a, "alice").await;
            assert_eq!(statuses(&a), [Status::Queued]);
            // Bob still gets it, and the resumed sender still gets the answer.
            let reg = b.borrow().disk.regs["bob"].clone();
            let notice = next(&b, &reg).unwrap();
            delivery::submit(&b, &reg, notice, async { Ok(()) })
                .await
                .unwrap();
            wait_for(|| statuses(&a) == [Status::Submitted]).await;
            // Only the sending host owes its agent a notice.
            let mut row = mail(&b).remove(0);
            row.status = Status::Queued;
            row.settle("b", Status::Rejected);
            assert!(row.alert.is_none());
            live(&a, "alice", true);
            wait_for(|| {
                let c = b.borrow();
                let routes = c.links["a"].routes.as_ref();
                routes.is_some_and(|r| r.sent.contains_key(&sent.id))
            })
            .await;
            let question = mail(&b)[0].clone();
            b.borrow_mut()
                .send(&bob, "alice@a", "done".into(), false, Some(&question))
                .unwrap();
            wait_for(|| answered(&a, &sent)).await;
        })
        .await;
}

#[tokio::test(start_paused = true)]
async fn temporary_peer_failures_leave_the_message_pending_for_reconnect() {
    LocalSet::new()
        .run_until(async {
            let tmp = tempdir().unwrap();
            let a = node(tmp.path(), "a");
            let b = node(tmp.path(), "b");
            trust(&b, "a", invite(&a, "b").await).await;
            let alice = live(&a, "alice", false);
            live(&b, "bob", false);
            connect(&a, &b);
            wait_for(|| a.borrow().resolve("bob@b").is_ok()).await;
            let sent = a
                .borrow_mut()
                .send(&alice, "bob@b", "work".into(), false, None)
                .unwrap();
            let pending = async || {
                sleep(Duration::from_secs(1)).await;
                assert_eq!(statuses(&a), [Status::Pending]);
                assert!(a.borrow().links.is_empty());
                assert!(mail(&b).is_empty());
            };

            // The sender still has the snapshot from before the failed check.
            b.borrow_mut().disk.regs.get_mut("bob").unwrap().agent.state = "unavailable".into();
            pending().await;
            b.borrow_mut().disk.regs.get_mut("bob").unwrap().agent.state = "available".into();

            let store = b.borrow().disk.mail.store.clone();
            store
                .run(
                    "CREATE TRIGGER block_insert BEFORE INSERT ON messages
                     BEGIN SELECT RAISE(ABORT, 'insert blocked'); END",
                    &[],
                )
                .unwrap();
            connect(&a, &b);
            pending().await;
            store.run("DROP TRIGGER block_insert", &[]).unwrap();

            connect(&a, &b);
            wait_for(|| statuses(&a) == [Status::Queued]).await;
            assert_eq!(mail(&b).len(), 1);
            assert_eq!(mail(&b)[0].message, sent);
        })
        .await;
}

#[tokio::test]
async fn an_unconfirmed_message_is_settled_on_reconnect() {
    LocalSet::new()
        .run_until(async {
            use Status::*;
            let tmp = tempdir().unwrap();
            let a = node(tmp.path(), "a");
            let b = node(tmp.path(), "b");
            trust(&b, "a", invite(&a, "b").await).await;
            reg(&b, "bob").await;
            let online = async || {
                wait_for(|| b.borrow().links.is_empty()).await;
                connect(&a, &b);
                wait_for(|| a.borrow().resolve("bob@b").is_ok()).await;
            };
            let send = |from: &Agent, body: &str| {
                a.borrow_mut()
                    .send(from, "bob@b", body.into(), false, None)
                    .unwrap();
            };
            let alice = live(&a, "alice", false);
            online().await;
            send(&alice, "arrived, receipt lost");
            send(&alice, "arrived, guessed wrong");
            wait_for(|| statuses(&a) == [Submitted, Submitted]).await;
            send(&alice, "never sent");
            a.borrow_mut().links.clear();
            set(&a, 0, Pending);
            set(&a, 1, Uncertain);
            end(&a, "alice").await;
            assert_eq!(statuses(&a), [Pending, Uncertain, Pending]);
            online().await;
            wait_for(|| statuses(&a) == [Submitted, Submitted, Rejected]).await;
            assert_eq!(mail(&b).len(), 2);
            assert_eq!(alerts(&a), [false, false, true]);

            // The same holds when the recipient was replaced meanwhile.
            let alice = live(&a, "alice", false);
            send(&alice, "for the old bob");
            a.borrow_mut().links.clear();
            set(&a, 0, Pending);
            end(&b, "bob").await;
            reg(&b, "bob").await;
            online().await;
            wait_for(|| statuses(&a) == [Submitted, Submitted, Rejected, Rejected]).await;

            // A sender that is still being verified after a restart has not ended.
            send(&alice, "later");
            a.borrow_mut().links.clear();
            let state = |state: &str| {
                a.borrow_mut()
                    .edit(|d| {
                        d.regs.get_mut("alice").unwrap().agent.state = state.into();
                        Ok(())
                    })
                    .unwrap()
            };
            state("unavailable");
            online().await;
            sleep(Duration::from_millis(600)).await;
            assert_eq!(statuses(&a)[4], Pending);
            state("available");
            wait_for(|| statuses(&a)[4] == Submitted).await;
            assert_eq!(mail(&b).len(), 3);
        })
        .await;
}

#[tokio::test]
async fn a_lost_reply_can_be_sent_again_after_resuming() {
    LocalSet::new()
        .run_until(async {
            let tmp = tempdir().unwrap();
            let a = node(tmp.path(), "a");
            let b = node(tmp.path(), "b");
            trust(&b, "a", invite(&a, "b").await).await;
            reg(&a, "alice").await;
            let bob = live(&b, "bob", false);
            connect(&a, &b);
            wait_for(|| b.borrow().resolve("alice@a").is_ok()).await;
            let asked = b
                .borrow_mut()
                .send(&bob, "alice@a", "question".into(), true, None)
                .unwrap();
            wait_for(|| statuses(&b) == [Status::Submitted]).await;
            let question = mail(&a)[0].clone();
            let reply = |body: &str| {
                let alice = a.borrow().resolve("alice@a").unwrap();
                a.borrow_mut()
                    .send(&alice, "bob@b", body.into(), false, Some(&question))
            };
            reply("lost").unwrap();
            a.borrow_mut().links.clear();
            end(&a, "alice").await;
            wait_for(|| b.borrow().links.is_empty()).await;
            connect(&a, &b);
            wait_for(|| statuses(&a)[1] == Status::Rejected).await;
            live(&a, "alice", true);
            wait_for(|| {
                let c = b.borrow();
                let routes = c.links["a"].routes.as_ref();
                routes.is_some_and(|r| r.received.contains_key(&asked.id))
            })
            .await;
            reply("again").unwrap();
            wait_for(|| answered(&b, &asked)).await;
            let answer = b.borrow().disk.answer(&asked).unwrap().unwrap();
            assert_eq!(answer.body, "again");

            // Revoking settles what is waiting here but cannot recall what was sent.
            // An answer that was never confirmed leaves the question open.
            wait_for(|| statuses(&a)[2] == Status::Queued).await;
            set(&a, 0, Status::Queued);
            call(&a, "", Action::Revoke { host: "b".into() })
                .await
                .unwrap();
            assert_eq!(
                statuses(&a),
                [Status::Rejected, Status::Rejected, Status::Uncertain]
            );
            assert!(!answered(&a, &question.message));
        })
        .await;
}

#[tokio::test]
async fn short_names_require_unique_agents_and_never_appear_on_the_wire() {
    LocalSet::new()
        .run_until(async {
            let tmp = tempdir().unwrap();
            let a = node(tmp.path(), "worker");
            let b = node(tmp.path(), "mac");
            let sender = reg(&a, "codex").await;
            reg(&b, "worker").await;
            trust(&b, "worker", invite(&a, "mac").await).await;
            connect(&a, &b);
            wait_for(|| a.borrow().resolve("worker@mac").is_ok()).await;
            {
                let c = a.borrow();
                assert_eq!(c.qualify("worker").unwrap(), "worker@mac");
                assert_eq!(c.qualify("codex").unwrap(), "codex@worker");
                assert!(c.resolve("worker").is_err());
                for bad in ["missing", "worker@", "@mac", "worker@mac@other"] {
                    assert!(c.qualify(bad).is_err());
                }
            }
            reg(&a, "worker").await;
            let err = call(
                &a,
                &sender,
                Action::Send {
                    address: "worker".into(),
                    body: "test".into(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
            assert!(err.contains("worker@worker") && err.contains("worker@mac"));
            assert!(mail(&a).is_empty());
            call(
                &a,
                &sender,
                Action::Send {
                    address: "worker@mac".into(),
                    body: "explicit".into(),
                },
            )
            .await
            .unwrap();
            wait_for(|| mail(&b).len() == 1).await;
            assert_eq!(mail(&b)[0].message.to, "worker@mac");
        })
        .await;
}

#[tokio::test]
async fn only_an_unambiguous_recipient_lookup_records_a_fetch() {
    let dir = tempdir().unwrap();
    let s = node(dir.path(), "home");
    let sender = reg(&s, "alice").await;
    let receiver = reg(&s, "bob").await;
    let unrelated = reg(&s, "other").await;
    let sent = call(
        &s,
        &sender,
        Action::Send {
            address: "bob".into(),
            body: "receipt".into(),
        },
    )
    .await
    .unwrap();
    let lookup = |sent_only| Action::Inbox {
        id: Some(sent["id"].as_str().unwrap().into()),
        sent: sent_only,
    };
    assert_eq!(
        call(&s, &unrelated, lookup(false)).await.unwrap(),
        json!([])
    );
    assert_eq!(
        call(&s, &sender, lookup(true)).await.unwrap()[0]["receipt"],
        "submitted"
    );
    let mut second = mail(&s)[0].clone();
    second.message.from = "other@peer".into();
    s.borrow_mut().edit(|d| d.mail.insert(&second)).unwrap();
    let result = call(&s, &receiver, lookup(false)).await.unwrap();
    assert_eq!(result.as_array().unwrap().len(), 2);
    assert!(mail(&s).iter().all(|row| !row.fetched));
    // Without the other sender's message, the lookup is unambiguous.
    change(&s, 1, |m| m.message.to = "other@home".into());
    set(&s, 0, Status::Uncertain);
    let result = call(&s, &receiver, lookup(false)).await.unwrap();
    assert_eq!(result[0]["receipt"], "received");
    assert_eq!(result[0]["status"], "uncertain");
    drop(s);
    let s = node(dir.path(), "home");
    assert_eq!(
        call(&s, &sender, lookup(true)).await.unwrap()[0]["receipt"],
        "received"
    );
}

#[tokio::test]
async fn an_answered_request_no_longer_needs_a_notice() {
    let dir = tempdir().unwrap();
    let s = node(dir.path(), "home");
    let alice = reg(&s, "alice").await;
    let bob = reg(&s, "bob").await;
    for body in ["answered early", "still open"] {
        let send = Action::Send {
            address: "bob".into(),
            body: body.into(),
        };
        call(&s, &alice, send).await.unwrap();
    }
    // Hold both requests as a busy live agent would.
    change_all(&s, |m| m.status = Status::Queued);
    let bob_reg = s.borrow().disk.regs["bob"].clone();
    let next = || next(&s, &bob_reg).map(|m| m.body);
    assert_eq!(next().as_deref(), Some("answered early"));
    let id = mail(&s)[0].message.id.clone();
    let reply = Action::Reply {
        id,
        body: "done".into(),
    };
    call(&s, &bob, reply).await.unwrap();
    assert_eq!(next().as_deref(), Some("still open"));
    assert_eq!(statuses(&s)[..2], [Status::Submitted, Status::Queued]);
    assert_eq!(receipt(&s, 0), "answered");
}

#[tokio::test]
async fn failed_messages_notify_their_sender_once() {
    let dir = tempdir().unwrap();
    let s = node(dir.path(), "home");
    let alice = live(&s, "alice", false);
    let bob = live(&s, "bob", false);
    let send = |from: &Agent, to: &str, body: &str, asked| {
        s.borrow_mut()
            .send(from, to, body.into(), asked, None)
            .unwrap()
    };
    let due = || {
        // Skip the delay.
        change_all(&s, |m| m.alert = m.alert.and(Some(0)));
        let reg = s.borrow().disk.regs["alice"].clone();
        let notice = delivery::due(&s, &reg).unwrap();
        (reg, notice)
    };

    let first = send(&alice, "bob@home", "private one", true);
    let second = send(&alice, "bob@home", "private two", false);
    send(&alice, "bob@home", "read", false);
    change(&s, 2, |m| m.fetched = true);
    // A reply waits for its asker to come back, and never needs a notice.
    send(&bob, "alice@home", "question", true);
    let question = mail(&s)[3].clone();
    s.borrow_mut()
        .send(&alice, "bob@home", "reply".into(), false, Some(&question))
        .unwrap();
    end(&s, "bob").await;
    use Status::*;
    assert_eq!(
        statuses(&s),
        [Rejected, Rejected, Rejected, Submitted, Queued]
    );
    assert_eq!(alerts(&s), [true, true, true, false, false]);
    let reg = s.borrow().disk.regs["alice"].clone();
    assert!(
        delivery::due(&s, &reg).unwrap().is_none(),
        "a receipt may still come"
    );

    // The sender resumes first and gets one notice for both.
    end(&s, "alice").await;
    live(&s, "alice", true);
    let (reg, notice) = due();
    let notice = notice.unwrap();
    for (codex, native) in [(false, true), (false, false), (true, true), (true, false)] {
        let text = notice.text(codex, native).unwrap();
        assert!(text.contains("2 messages you sent"), "{text}");
        assert!(text.contains(&format!("ask {} to bob@home: rejected\n", first.id)));
        assert!(text.contains(&format!("message {} to bob@home: rejected\n", second.id)));
        assert!(!text.contains("private") && text.contains("relay_read") == native);
        let header = "[RELAY_DELIVERY_NOTICE]\nTo: alice@home\nSource: agent-relay\n";
        assert_eq!(text.starts_with(header), codex);
    }
    // Even an unconfirmed notice is never repeated, and it changes no status.
    let lost = delivery::deliver(&s, &reg, notice, async { anyhow::bail!("lost") }).await;
    assert!(lost.is_err());
    assert_eq!(mail(&s)[0].status, Rejected);
    assert!(due().1.is_none());

    // An uncertain message waits longer, and a later receipt cancels the notice.
    live(&s, "bob", false);
    let alice = reg.agent.clone();
    send(&alice, "bob@home", "maybe", false);
    let bob_reg = s.borrow().disk.regs["bob"].clone();
    let next = next(&s, &bob_reg).unwrap();
    let failed = async { anyhow::bail!("no confirmation") as Result<()> };
    assert!(delivery::submit(&s, &bob_reg, next, failed).await.is_err());
    assert_eq!(*statuses(&s).last().unwrap(), Uncertain);
    assert!(mail(&s).last().unwrap().alert.unwrap() > core::now() + 50);
    assert!(due().1.is_some());
    let settle = |status| {
        let last = mail(&s).len() - 1;
        change(&s, last, |m| m.settle("home", status))
    };
    settle(Submitted);
    assert!(due().1.is_none());
    // Only a message still on its way can newly fail, so old rows stay quiet.
    settle(Expired);
    settle(Rejected);
    assert!(due().1.is_none());

    // Many failures still make one short notice.
    for i in 0..12 {
        send(&alice, "bob@home", &format!("job {i}"), true);
    }
    end(&s, "bob").await;
    let carol = live(&s, "carol", false);
    send(&carol, "alice@home", "for alice", false);
    let notice = due().1.unwrap();
    assert!(
        matches!(notice, delivery::Notice::Message(_)),
        "messages first"
    );
    let last = mail(&s).len() - 1;
    set(&s, last, Submitted);
    let text = due().1.unwrap().text(false, true).unwrap();
    assert!(text.contains("12 messages") && text.contains("and 2 more in your history"));
    assert_eq!(text.matches(" to bob@home: rejected").count(), 10);
}

#[tokio::test]
async fn a_blocking_ask_that_reports_the_failure_needs_no_notice() {
    let dir = tempdir().unwrap();
    let s = node(dir.path(), "home");
    let alice = reg(&s, "alice").await;
    for (timeout, reported) in [("5s", true), ("1s", false)] {
        live(&s, "bob", false);
        let ask = Action::Ask {
            address: "bob".into(),
            body: "work".into(),
            timeout: timeout.into(),
            no_wait: false,
        };
        let fail = async {
            wait_for(|| !s.borrow().waiting_asks.is_empty()).await;
            if !reported {
                wait_for(|| s.borrow().waiting_asks.is_empty()).await;
            }
            end(&s, "bob").await;
        };
        let (result, ()) = tokio::join!(call(&s, &alice, ask), fail);
        let error = result.unwrap_err().to_string();
        assert_eq!(error.contains("Rejected"), reported, "{error}");
        assert_eq!(error.contains("timed out"), !reported, "{error}");
        let row = mail(&s).pop().unwrap();
        assert_eq!(row.status, Status::Rejected);
        assert_eq!(row.alert.is_none(), reported);
    }
}

#[tokio::test]
async fn a_full_history_drops_the_oldest_delivered_message() {
    let dir = tempdir().unwrap();
    let s = node(dir.path(), "home");
    let alice = reg(&s, "alice").await;
    reg(&s, "bob").await;
    let send = |body: &str| Action::Send {
        address: "bob".into(),
        body: body.into(),
    };
    call(&s, &alice, send("seed")).await.unwrap();
    let mut row = mail(&s).remove(0);
    s.borrow_mut()
        .edit(|d| {
            for _ in 1..core::CAP {
                row.message.id = core::id()?;
                d.mail.insert(&row)?;
            }
            Ok(())
        })
        .unwrap();
    set(&s, 0, Status::Queued);
    let ids = || -> Vec<String> { mail(&s).into_iter().map(|m| m.message.id).collect() };
    let before = ids();
    let sent = call(&s, &alice, send("newest")).await.unwrap();
    let after = ids();
    assert_eq!(after.len(), core::CAP);
    assert_eq!(after[0], before[0], "undelivered work must survive");
    assert_eq!(after[1..core::CAP - 1], before[2..]);
    assert_eq!(sent["id"], after[core::CAP - 1].as_str());

    // Refuse new work only if nothing can be dropped safely.
    change_all(&s, |m| m.status = Status::Submitting);
    assert!(call(&s, &alice, send("refused")).await.is_err());
    assert_eq!(ids(), after);
}

#[tokio::test]
async fn local_history_checks_sides_and_historical_addresses_even_when_offline() {
    let dir = tempdir().unwrap();
    let s = node(dir.path(), "home");
    let token = reg(&s, "alice").await;
    reg(&s, "other").await;
    let sent = call(
        &s,
        &token,
        Action::Send {
            address: "other".into(),
            body: "first".into(),
        },
    )
    .await
    .unwrap();
    let first = sent["id"].as_str().unwrap();
    s.borrow_mut()
        .edit(|d| {
            let mut row = d.mail.select("true", &[])?.remove(0);
            row.message.id = core::id()?;
            row.message.to = "other@away".into();
            row.message.dst = core::id()?;
            row.message.created -= 3600;
            row.message.body = "offline".into();
            d.mail.insert(&row)?;
            // A remote source chooses its own session ID, even one equal to Alice's.
            row.message.id = core::id()?;
            row.message.from = "other@away".into();
            row.message.to = "other@home".into();
            row.message.dst = d.regs["other"].agent.session.clone();
            row.message.body = "unrelated".into();
            d.mail.insert(&row)
        })
        .unwrap();
    let query = |args: Value| Action::History {
        filters: serde_json::from_value(args).unwrap(),
        grep: None,
    };
    let rows = call(&s, &token, query(json!({}))).await.unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(rows[0]["id"], first);
    assert_eq!(rows[1]["preview"], "offline");
    assert!(
        call(&s, &token, query(json!({"with":"other"})))
            .await
            .is_err()
    );
    let rows = call(&s, &token, query(json!({"with":"other@away","since":"5m"})))
        .await
        .unwrap();
    assert_eq!(rows, json!([]));
    let rows = call(&s, &token, query(json!({"since":"10m"})))
        .await
        .unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);

    // Duplicated IDs must not cause a full read of an arbitrary body.
    change(&s, 1, |m| m.message.id = first.to_string());
    let read = || Action::Read {
        id: first.to_owned(),
    };
    assert!(call(&s, &token, read()).await.is_err());
    // In one change, because the next one removes them.
    let rows = mail(&s);
    s.borrow_mut()
        .edit(|d| {
            for mut row in rows {
                row.message.created -= core::RETENTION;
                d.mail.replace(&row)?;
            }
            Ok(())
        })
        .unwrap();
    assert!(call(&s, &token, read()).await.is_err());
    assert_eq!(call(&s, &token, query(json!({}))).await.unwrap(), json!([]));
    s.borrow_mut().edit(|_| Ok(())).unwrap();
    assert!(mail(&s).is_empty());
    assert_eq!(call(&s, &token, query(json!({}))).await.unwrap(), json!([]));
}

#[tokio::test(start_paused = true)]
async fn daemon_retries_expiry_after_a_database_error() -> Result<()> {
    let tmp = tempfile::tempdir_in("/tmp")?;
    let dir = tmp.path().join("relay");
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let s = Core::open(&dir.join("relay.sqlite"), Some("home".into()))?;
    let alice = reg(&s, "alice").await;
    reg(&s, "bob").await;
    let send = Action::Send {
        address: "bob".into(),
        body: "old".into(),
    };
    call(&s, &alice, send).await?;
    let store = s.borrow().disk.mail.store.clone();
    let check = async {
        // Let startup and the interval's immediate first tick finish.
        sleep(Duration::from_secs(1)).await;
        change(&s, 0, |m| m.message.created -= core::RETENTION);
        store.run(
            "CREATE TRIGGER block_expiry BEFORE DELETE ON messages
             BEGIN SELECT RAISE(ABORT, 'expiry blocked'); END",
            &[],
        )?;
        sleep(Duration::from_secs(30)).await;
        assert_eq!(mail(&s).len(), 1);
        let who = api::request_as(&dir, caller(&alice), Action::Whoami);
        assert_eq!(timeout(Duration::from_secs(5), who).await??, "alice@home");

        store.run("DROP TRIGGER block_expiry", &[])?;
        sleep(Duration::from_secs(30)).await;
        assert!(mail(&s).is_empty());
        Ok(())
    };
    let local = LocalSet::new();
    tokio::select! {
        biased;
        result = local.run_until(start(&dir, None, false, 0)) => panic!("daemon exited: {result:?}"),
        result = check => result,
    }
}

#[tokio::test]
async fn daemon_survives_running_out_of_open_files() -> Result<()> {
    // The limit applies to a whole process, so the daemon runs in a child.
    if let Some(dir) = std::env::var_os("RELAY_TEST_START_DIR") {
        let daemon = start(Path::new(&dir), Some("home".into()), false, 0);
        return LocalSet::new().run_until(daemon).await;
    }
    let tmp = tempfile::tempdir_in("/tmp")?;
    let dir = tmp.path().join("relay");
    let mut daemon = tokio::process::Command::new("sh")
        .args(["-c", "ulimit -n 40 && exec \"$0\" \"$@\""])
        .arg(std::env::current_exe()?)
        .args(["--exact", "--nocapture"])
        .arg("tests::daemon_survives_running_out_of_open_files")
        .env("RELAY_TEST_START_DIR", &dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut log = BufReader::new(daemon.stderr.take().unwrap()).lines();
    let check = async {
        let ready = log.next_line().await?.context("daemon did not start")?;
        ensure!(ready.contains("ready at"), "{ready}");
        let mut clients = Vec::new();
        for _ in 0..40 {
            clients.push(UnixStream::connect(dir.join("api.sock")).await?);
        }
        // Connect peers only while no files are left, or one could take the last.
        loop {
            let line = log.next_line().await?.context("daemon exited")?;
            if line.contains("connection on api.sock") {
                clients.push(UnixStream::connect(dir.join("peer.sock")).await?);
            } else if line.contains("connection on peer.sock") {
                break;
            }
        }
        // The first connection was accepted before the daemon hit its limit.
        let register = Action::Register {
            name: Some("alice".into()),
            manual: true,
            pane: None,
            resume: false,
            resume_id: None,
        };
        let err = api::exchange(clients.remove(0), Caller::default(), register)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Too many open files"), "{err}");
        drop(clients);
        // macOS closes a connection that could not be accepted, so try again
        // until the daemon has closed the old clients.
        while api::request_as(&dir, Caller::default(), Action::Peers)
            .await
            .is_err()
        {
            sleep(Duration::from_millis(100)).await;
        }
        Ok(())
    };
    timeout(Duration::from_secs(15), check).await?
}

#[tokio::test]
async fn every_change_removes_old_messages_and_writes_only_what_differs() {
    let dir = tempdir().unwrap();
    let s = node(dir.path(), "home");
    let alice = live(&s, "alice", false);
    reg(&s, "bob").await;
    for body in ["old", "recent", "it's \"new\"\n🦀"] {
        s.borrow_mut()
            .send(&alice, "bob@home", body.into(), false, None)
            .unwrap();
    }
    change(&s, 1, |m| m.message.created -= core::RETENTION - 60);
    let bodies = || -> Vec<String> { mail(&s).into_iter().map(|m| m.message.body).collect() };
    let written = || s.borrow().disk.mail.store.changes();
    let state = |state: &str| {
        let before = written();
        s.borrow_mut()
            .edit(|d| {
                d.regs.get_mut("alice").unwrap().agent.state = state.into();
                Ok(())
            })
            .unwrap();
        written() - before
    };
    assert_eq!(state("working"), 1, "one agent row");
    assert_eq!(state("working"), 0, "nothing changed");
    let revision = s.borrow().revision;
    s.borrow_mut().edit(|_| Ok(())).unwrap();
    assert_eq!(s.borrow().revision, revision);
    assert_eq!(bodies().len(), 3);

    change(&s, 0, |m| m.message.created -= core::RETENTION);
    // Any change will do, even one that has nothing to do with messages.
    assert_eq!(state("idle"), 2, "one agent row and one old message");
    assert_eq!(bodies(), ["recent", "it's \"new\"\n🦀"]);
    drop(s);
    let s = node(dir.path(), "home");
    assert_eq!(mail(&s).len(), 2);
    assert_eq!(s.borrow().disk.regs["alice"].agent.state, "unavailable");
}

#[tokio::test]
async fn a_failed_change_leaves_everything_as_it_was() {
    let dir = tempdir().unwrap();
    let s = node(dir.path(), "home");
    let alice = live(&s, "alice", false);
    let bob = reg(&s, "bob").await;
    let send = |body: &str| {
        s.borrow_mut()
            .send(&alice, "bob@home", body.into(), false, None)
    };
    send("kept").unwrap();
    let before = mail(&s);
    let unchanged = || {
        let c = s.borrow();
        assert!(c.disk.regs.contains_key("alice") && c.disk.trust.is_empty());
        assert_eq!(mail(&s), before);
    };
    let failed = s.borrow_mut().edit(|d| {
        d.regs.remove("alice");
        d.mail.drop_oldest(1)?;
        anyhow::bail!("stopped halfway") as Result<()>
    });
    assert!(failed.is_err());
    unchanged();
    // Two agents cannot share a session. The database refuses the second one.
    let twin = s.borrow().disk.regs["alice"].clone();
    let failed = s.borrow_mut().edit(|d| {
        d.regs.insert("twin".into(), twin);
        Ok(())
    });
    assert!(failed.unwrap_err().to_string().contains("UNIQUE"));
    unchanged();
    // Another program that keeps reading the file blocks the commit.
    let reader = store::Store::open(&dir.path().join("home"), None).unwrap();
    reader
        .each("SELECT seq FROM messages", &[], |_| {
            assert!(send("blocked").unwrap_err().to_string().contains("locked"));
            Ok(false)
        })
        .unwrap();
    unchanged();
    send("works again").unwrap();
    assert_eq!(mail(&s).len(), 2);
    drop(s);
    let s = node(dir.path(), "home");
    assert_eq!(mail(&s).len(), 2);
    assert_eq!(call(&s, &bob, Action::Whoami).await.unwrap(), "bob@home");
}

#[tokio::test]
async fn only_this_database_version_is_opened() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("relay.sqlite");
    let open = |host: Option<&str>| {
        let result = Core::open(&path, host.map(String::from));
        result.map(|_| ()).map_err(|e| e.to_string())
    };
    // A first start that forgets the host name does not spoil the next one.
    assert!(open(None).unwrap_err().contains("--host"));
    assert!(open(Some("no good")).unwrap_err().contains("invalid host"));
    open(Some("home")).unwrap();
    open(None).unwrap();
    assert!(open(Some("other")).unwrap_err().contains("differs"));
    // The first format, a later version, and a file that is no database.
    let other = |sql: &str| {
        fs::remove_file(&path).unwrap();
        let status = std::process::Command::new("python3")
            .args([
                "-Ic",
                "import sqlite3,sys; sqlite3.connect(sys.argv[1]).executescript(sys.argv[2])",
            ])
            .args([path.as_os_str(), sql.as_ref()])
            .status();
        assert!(status.unwrap().success());
    };
    for sql in [
        "CREATE TABLE state_v1 (id INTEGER PRIMARY KEY, doc TEXT); INSERT INTO state_v1 VALUES (1, '{}')",
        "CREATE TABLE messages (id TEXT); PRAGMA user_version=3",
    ] {
        other(sql);
        let before = fs::read(&path).unwrap();
        assert!(
            open(Some("home"))
                .unwrap_err()
                .contains("another Relay version")
        );
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    fs::write(&path, "x".repeat(4096)).unwrap();
    assert!(open(Some("home")).unwrap_err().contains("not a database"));
}

#[tokio::test]
async fn frequent_checks_do_not_read_every_message() {
    LocalSet::new()
        .run_until(async {
            let dir = tempdir().unwrap();
            let (a, b) = (node(dir.path(), "a"), node(dir.path(), "b"));
            let alice = reg(&a, "alice").await;
            let bob = reg(&b, "bob").await;
            trust(&b, "a", invite(&a, "b").await).await;
            connect(&a, &b);
            wait_for(|| a.borrow().resolve("bob@b").is_ok()).await;
            // Peer links, a waiting ask and notices all look again and again.
            let (reply, ()) =
                tokio::join!(ask(&a, &alice, "bob@b"), answer(&b, &bob, "All indexed"));
            assert_eq!(reply, "All indexed");
            for s in [&a, &b] {
                let agents = s.borrow().disk.regs.clone();
                for r in agents.values() {
                    assert!(delivery::due(s, r).unwrap().is_none());
                }
                watch::check(s, &mut watch::Watch::default(), core::now(), &[]).unwrap();
                let mut scans = s.borrow().disk.mail.scans();
                // Only this test and the inbox may do that.
                scans.retain(|q| !q.contains("WHERE true") && !q.contains("CASE WHEN ?1"));
                assert_eq!(scans, Vec::<String>::new());
            }
        })
        .await;
}

// A worker that is asked by a lead, and what Relay told the lead about it.
struct Standstill {
    s: Shared,
    lead: Agent,
    worker: Agent,
    watch: watch::Watch,
    t: u64,
    _dir: tempfile::TempDir,
}
impl Standstill {
    fn new() -> Self {
        let dir = tempdir().unwrap();
        let s = node(dir.path(), "home");
        Self {
            lead: live(&s, "lead", false),
            worker: live(&s, "worker", false),
            watch: watch::Watch::default(),
            t: core::now(),
            s,
            _dir: dir,
        }
    }
    fn ask(&self, from: &Agent, to: &str) -> core::Message {
        let mut c = self.s.borrow_mut();
        c.send(from, to, "question".into(), true, None).unwrap()
    }
    fn state(&self, state: &str) {
        let mut c = self.s.borrow_mut();
        c.edit(|d| {
            d.regs.get_mut("worker").unwrap().agent.state = state.into();
            Ok(())
        })
        .unwrap()
    }
    // The key that gives an agent its identity back under a new session.
    fn key(&self, agent: &Agent) -> String {
        let identities = self.s.borrow().disk.list_identities().unwrap();
        let mut keys = identities.as_array().unwrap().iter();
        let c = self.s.borrow();
        let own = |key: &&str| c.disk.identities.is(&agent.session, key);
        let key = keys.find_map(|row| row["id"].as_str().filter(own));
        key.unwrap().to_owned()
    }
    fn back(&self, agent: &Agent, key: &str, state: &str) -> Agent {
        let back = Agent {
            session: core::id().unwrap(),
            state: state.into(),
            ..agent.clone()
        };
        let mut c = self.s.borrow_mut();
        c.edit(|d| {
            d.identities.bind(&back, false, Some(key))?;
            let (agent, binding) = (back.clone(), back.session.clone());
            d.regs
                .insert(agent.name.clone(), Registration { agent, binding });
            Ok(())
        })
        .unwrap();
        back
    }
    // Look again after so many seconds and return every notice so far.
    fn after(&mut self, seconds: u64) -> Vec<core::Message> {
        self.after_shell(seconds, &[])
    }
    fn after_shell(&mut self, seconds: u64, shell: &[String]) -> Vec<core::Message> {
        watch::check(&self.s, &mut self.watch, self.t + seconds, shell).unwrap();
        let rows = mail(&self.s).into_iter().map(|m| m.message);
        rows.filter(|m| m.body.starts_with("Automatic notice from Relay"))
            .collect()
    }
}

#[tokio::test]
async fn a_blocked_agent_with_a_queued_question_is_reported() {
    let mut x = Standstill::new();
    let question = x.ask(&x.lead, "worker@home");
    // A question that an idle agent never received is not its standstill.
    x.state("idle");
    assert!(x.after(0).is_empty() && x.after(600).is_empty());
    x.state("blocked");
    assert!(x.after(600).is_empty() && x.after(779).is_empty());
    let notices = x.after(780);
    assert_eq!(notices.len(), 1);
    let n = &notices[0];
    assert_eq!(
        (n.from.as_str(), n.to.as_str()),
        ("worker@home", "lead@home")
    );
    assert_eq!((&n.src, &n.dst), (&x.worker.session, &x.lead.session));
    assert!(!n.asked && n.reply_to.is_none());
    assert_eq!(
        n.body,
        format!(
            "Automatic notice from Relay. worker@home did not write it. \
             It is not an answer and needs no reply.\n\
             ask {}: still unanswered. Relay has seen worker@home blocked for 3 minutes. \
             Not delivered yet.",
            question.id
        )
    );
    // It wakes the lead like any other message and leaves the question open.
    assert_eq!(mail(&x.s)[1].status, Status::Queued);
    assert_eq!(statuses(&x.s)[0], Status::Queued);
    assert!(!answered(&x.s, &question));
}

#[tokio::test]
async fn an_idle_agent_is_reported_once_and_its_answer_still_arrives() {
    let mut x = Standstill::new();
    let first = x.ask(&x.lead, "worker@home");
    let second = x.ask(&x.lead, "worker@home");
    x.state("idle");
    assert!(x.after(200).is_empty());
    // Fetching is what makes a question count for an idle agent.
    change(&x.s, 0, |m| m.fetched = true);
    set(&x.s, 1, Status::Submitted);
    assert!(x.after(200).is_empty() && x.after(379).is_empty());
    // Both questions of one asker share a notice.
    let notices = x.after(380);
    assert_eq!(notices.len(), 1);
    let body = &notices[0].body;
    assert!(body.contains(&first.id) && body.contains(&second.id));
    assert!(body.contains("idle for 3 minutes") && !body.contains("Not delivered"));
    // Nothing more, whatever the agent does next.
    assert_eq!(x.after(5000).len(), 1);
    x.state("working");
    assert_eq!(x.after(5010).len(), 1);
    x.state("blocked");
    assert_eq!(x.after(5020).len() + x.after(9000).len(), 2);
    // The notice did not use up the reply.
    let row = mail(&x.s).remove(0);
    let worker = x.s.borrow().resolve("worker@home").unwrap();
    let mut c = x.s.borrow_mut();
    let reply = c.send(&worker, "lead@home", "the answer".into(), false, Some(&row));
    assert_eq!(reply.unwrap().reply_to, Some(first.id.clone()));
    drop(c);
    assert!(answered(&x.s, &first) && !answered(&x.s, &second));
    assert_eq!(x.after(20000).len(), 1);
    // Nor when that answer is lost and its question is open again.
    set(&x.s, 3, Status::Rejected);
    assert!(!answered(&x.s, &first));
    assert_eq!(x.after(20010).len() + x.after(30000).len(), 2);
}

#[tokio::test]
async fn work_or_an_unknown_state_starts_the_three_minutes_again() {
    let mut x = Standstill::new();
    x.ask(&x.lead, "worker@home");
    set(&x.s, 0, Status::Submitted);
    x.state("idle");
    assert!(x.after(0).is_empty());
    for (i, state) in ["working", "available", "unavailable", "blocked"]
        .iter()
        .enumerate()
    {
        let start = 200 * i as u64;
        x.state(state);
        assert!(x.after(start + 100).is_empty());
        x.state("idle");
        assert!(x.after(start + 110).is_empty() && x.after(start + 289).is_empty());
    }
    // A background command that still runs is not a standstill either.
    let shell = ["worker".to_owned()];
    assert!(x.after_shell(700, &shell).is_empty() && x.after_shell(900, &shell).is_empty());
    assert!(x.after(910).is_empty() && x.after(1089).is_empty());
    assert_eq!(x.after(1090).len(), 1);
}

#[tokio::test]
async fn an_idle_agent_that_asked_something_itself_gets_fifteen_minutes() {
    let mut x = Standstill::new();
    x.ask(&x.lead, "worker@home");
    x.ask(&x.worker, "lead@home");
    set(&x.s, 0, Status::Submitted);
    x.state("idle");
    assert!(x.after(0).is_empty() && x.after(180).is_empty() && x.after(899).is_empty());
    // Its own question keeps being new, but the wait still ends.
    change(&x.s, 1, |m| m.message.created += 600);
    assert!(x.after(899).is_empty());
    assert_eq!(x.after(900).len(), 1);

    // An answer to its own question ends the wait at once.
    let mut x = Standstill::new();
    x.ask(&x.lead, "worker@home");
    x.ask(&x.worker, "lead@home");
    let own_row = mail(&x.s).remove(1);
    set(&x.s, 0, Status::Submitted);
    x.state("idle");
    assert!(x.after(0).is_empty() && x.after(400).is_empty());
    let mut c = x.s.borrow_mut();
    c.send(&x.lead, "worker@home", "yes".into(), false, Some(&own_row))
        .unwrap();
    drop(c);
    assert_eq!(x.after(401).len(), 1);

    // A blocked agent does not wait for its own question.
    let mut x = Standstill::new();
    x.ask(&x.lead, "worker@home");
    x.ask(&x.worker, "lead@home");
    x.state("blocked");
    assert!(x.after(0).is_empty());
    assert_eq!(x.after(180).len(), 1);
}

#[tokio::test]
async fn a_new_owner_of_the_askers_name_is_told_nothing() {
    let mut x = Standstill::new();
    let question = x.ask(&x.lead, "worker@home");
    set(&x.s, 0, Status::Submitted);
    x.state("idle");
    let key = x.key(&x.lead);
    end(&x.s, "lead").await;
    assert!(x.after(0).is_empty() && x.after(180).is_empty());
    let stranger = live(&x.s, "lead", false);
    assert!(x.after(200).is_empty() && x.after(2000).is_empty());
    assert!(mail(&x.s).iter().all(|m| m.message.dst != stranger.session));
    end(&x.s, "lead").await;
    // The same identity gets it after it came back.
    let back = x.back(&x.lead, &key, "available");
    let notices = x.after(2010);
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].dst, back.session);
    assert!(notices[0].body.contains(&question.id));
}

#[tokio::test]
async fn a_question_that_cannot_be_reported_does_not_hold_back_another() {
    let mut x = Standstill::new();
    let first = x.ask(&x.lead, "worker@home");
    let second = x.ask(&x.lead, "worker@home");
    set(&x.s, 0, Status::Submitted);
    // The lead restarts. Only a submitted question follows it.
    let key = x.key(&x.lead);
    end(&x.s, "lead").await;
    x.back(&x.lead, &key, "available");
    set(&x.s, 1, Status::Queued);
    x.state("blocked");
    assert!(x.after(0).is_empty());
    let notices = x.after(180);
    assert_eq!(notices.len(), 1);
    assert!(notices[0].body.contains(&first.id) && !notices[0].body.contains(&second.id));
}

#[tokio::test]
async fn an_agent_that_was_away_starts_the_three_minutes_again() {
    let mut x = Standstill::new();
    x.ask(&x.lead, "worker@home");
    set(&x.s, 0, Status::Submitted);
    x.state("idle");
    assert!(x.after(0).is_empty());
    let key = x.key(&x.worker);
    end(&x.s, "worker").await;
    assert!(x.after(80).is_empty() && x.after(350).is_empty());
    x.back(&x.worker, &key, "idle");
    assert!(x.after(360).is_empty() && x.after(539).is_empty());
    let notices = x.after(540);
    assert_eq!(notices.len(), 1);
    assert!(notices[0].body.contains("idle for 3 minutes"));
}

#[tokio::test]
async fn an_asker_on_another_host_is_told_over_the_existing_link() {
    LocalSet::new()
        .run_until(async {
            let dir = tempdir().unwrap();
            let (a, b) = (node(dir.path(), "a"), node(dir.path(), "b"));
            let alice = live(&a, "alice", false);
            live(&b, "bob", false);
            trust(&b, "a", invite(&a, "b").await).await;
            connect(&a, &b);
            wait_for(|| a.borrow().resolve("bob@b").is_ok()).await;
            let sent = a
                .borrow_mut()
                .send(&alice, "bob@b", "question".into(), true, None);
            let question = sent.unwrap();
            wait_for(|| mail(&b).len() == 1).await;
            b.borrow_mut()
                .edit(|d| {
                    d.regs.get_mut("bob").unwrap().agent.state = "blocked".into();
                    Ok(())
                })
                .unwrap();
            let (mut watch, t) = (watch::Watch::default(), core::now());
            watch::check(&b, &mut watch, t, &[]).unwrap();
            watch::check(&b, &mut watch, t + 180, &[]).unwrap();
            wait_for(|| mail(&a).len() == 2).await;
            let notice = mail(&a).remove(1);
            assert_eq!(notice.status, Status::Queued);
            assert_eq!(notice.message.dst, alice.session);
            assert!(notice.message.body.contains(&question.id));
        })
        .await;
}
