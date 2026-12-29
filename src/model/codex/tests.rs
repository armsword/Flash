use super::*;
use std::{fs, os::unix::fs::PermissionsExt};
use tempfile::TempDir;

// A deterministic stdio peer. It never opens a browser or reads user state.
fn peer(frames: &[(&str, Value)]) -> Result<(TempDir, Codex)> {
    let root = tempfile::tempdir()?;
    let executable = root.path().join("codex");
    let mut script =
        String::from("#!/bin/sh\nset -eu\ntest -z \"${OPENAI_API_KEY:-}\" || exit 6\n");
    let mut id = 0;
    let init = [("initialize", json!({})), ("initialized", Value::Null)];
    for (method, result) in init.iter().chain(frames) {
        let frame = if method.is_empty() {
            result.clone()
        } else {
            script.push_str(&format!("IFS= read -r request\ncase \"$request\" in *'\"method\":\"{method}\"'*) ;; *) exit 7 ;; esac\nprintf '%s\\n' \"$request\" >>\"$CODEX_HOME/requests\"\n"));
            if *method == "initialized" {
                continue;
            }
            id += 1;
            json!({"id":id,"result":result})
        };
        script.push_str(&format!(
            "printf '%s\\n' '{}'\n",
            frame.to_string().replace('\'', "'\\''")
        ));
    }
    script.push_str("cat >/dev/null\n");
    fs::write(&executable, script)?;
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700))?;
    let account = Codex {
        home: root.path().into(),
        executable,
    };
    Ok((root, account))
}

fn start() -> Value {
    json!({"type":"chatgpt","authUrl":"https://auth.openai.com/authorize?state=private-state","loginId":"abc"})
}
fn account() -> Value {
    json!({"account":{"type":"chatgpt","email":"unused@example.com"}})
}
fn completed(id: &str, success: bool) -> Value {
    json!({"method":"account/login/completed","params":{"loginId":id,"success":success,"error":"secret-should-not-leak"}})
}

#[test]
fn only_expected_login_origins_can_open() {
    for address in ["https://chatgpt.com/", "https://auth.openai.com/authorize"] {
        assert!(login_url(&json!({"type":"chatgpt","authUrl":address})).is_ok());
    }
    for address in [
        "http://auth.openai.com",
        "https://auth.openai.com.example.org/",
        "https://chatgpt.com:9443",
        "https://user@chatgpt.com",
        "file:///tmp/test",
    ] {
        assert!(login_url(&json!({"type":"chatgpt","authUrl":address})).is_err());
    }
}

#[tokio::test]
async fn matches_the_callback_rechecks_the_account_and_pages_the_catalog() -> Result<()> {
    let (dir, c) = peer(&[
        ("account/read", json!({"account":null})),
        ("account/login/start", start()),
        ("", completed("different", false)),
        ("", completed("abc", true)),
        ("account/read", account()),
        (
            "model/list",
            json!({"data":[{"model":"one"},{"model":"hidden","hidden":true}],"nextCursor":"cursor"}),
        ),
        (
            "model/list",
            json!({"data":[{"model":"two","isDefault":true},{"model":"one"}]}),
        ),
    ])?;
    let (_tx, rx) = oneshot::channel();
    let mut opened = false;
    let ids = c
        .login(
            |url| {
                opened = true;
                assert_eq!(url.host_str(), Some("auth.openai.com"));
                Ok(())
            },
            rx,
        )
        .await?;
    assert!(opened);
    assert_eq!(ids.unwrap(), ["two", "one"]);
    let input = fs::read_to_string(dir.path().join("openai/requests"))?;
    assert!(!input.contains("private-state") && !input.contains("example.com"));
    Ok(())
}

#[tokio::test]
async fn catalog_preserves_only_the_selected_models_advertised_efforts() -> Result<()> {
    let (_dir, c) = peer(&[
        ("account/read", account()),
        (
            "model/list",
            json!({"data":[
            {"model":"legacy"},
            {"model":"small","defaultReasoningEffort":"max",
                "supportedReasoningEfforts":[{"reasoningEffort":"low"}]},
            {"model":"hidden","hidden":true}
        ],"nextCursor":"next"}),
        ),
        (
            "model/list",
            json!({"data":[
                {"model":"large","isDefault":true,"defaultReasoningEffort":"medium",
                    "supportedReasoningEfforts":[
                        {"reasoningEffort":"medium"}, {"reasoningEffort":"high"},
                        {"reasoningEffort":"xhigh"}, {"reasoningEffort":"max"},
                        {"reasoningEffort":"ultra"}, {"reasoningEffort":"future-level"},
                        {"reasoningEffort":"high"}, {"reasoningEffort":"<bad>"},
                        {"reasoningEffort":""}, {"reasoningEffort":3}
                    ]},
                {"model":"legacy"}
            ]}),
        ),
    ])?;
    let (_tx, rx) = oneshot::channel();
    let models = c
        .login_catalog(|_| panic!("already signed in"), rx)
        .await?
        .unwrap();
    assert_eq!(models.len(), 3);
    let large = &models[0];
    assert_eq!(large.id, "large");
    assert_eq!(large.default_effort.as_ref().unwrap().as_str(), "medium");
    assert_eq!(
        large
            .efforts
            .iter()
            .map(ReasoningEffort::as_str)
            .collect::<Vec<_>>(),
        ["medium", "high", "xhigh", "max", "ultra", "future-level"]
    );
    assert_eq!(large.effort(Some("max"))?.unwrap().as_str(), "max");
    assert!(large.effort(None)?.is_none());
    assert!(models[1].efforts.is_empty());
    assert!(models[2].effort(Some("max")).is_err());
    assert!(models[2].default_effort.is_none());
    Ok(())
}

#[tokio::test]
async fn cancellation_signals_the_active_login_and_errors_do_not_leak() -> Result<()> {
    let (dir, c) = peer(&[
        ("account/read", json!({"account":null})),
        ("account/login/start", start()),
        ("account/login/cancel", json!({"status":"canceled"})),
    ])?;
    let (tx, rx) = oneshot::channel();
    assert!(
        c.login(
            |_| {
                tx.send(()).unwrap();
                Ok(())
            },
            rx
        )
        .await?
        .is_none()
    );
    let data = fs::read_to_string(dir.path().join("openai/requests"))?;
    assert!(data.contains(r#""loginId":"abc""#));
    let (_dir, c) = peer(&[
        ("account/read", json!({})),
        ("account/login/start", start()),
        ("", completed("abc", false)),
        ("account/login/cancel", json!({})),
    ])?;
    let (_tx, rx) = oneshot::channel();
    let e = c.login(|_| Ok(()), rx).await.unwrap_err();
    assert!(e.to_string().contains("登录未完成") && !format!("{e:#}").contains("secret"));
    Ok(())
}

#[tokio::test]
async fn cancel_also_interrupts_a_stalled_account_or_catalog_request() -> Result<()> {
    for (frames, request) in [
        (vec![], "account/read"),
        (vec![("account/read", json!({}))], "account/login/start"),
        (vec![("account/read", account())], "model/list"),
    ] {
        let (dir, c) = peer(&frames)?;
        let mut script = fs::read_to_string(&c.executable)?;
        script = script.replace(
            "cat >/dev/null",
            r#"
IFS= read -r request
printf '%s\n' "$request" >"$CODEX_HOME/stalled"
IFS= read -r ignored
"#,
        );
        fs::write(&c.executable, script)?;
        let (tx, rx) = oneshot::channel();
        let stop = async {
            let path = dir.path().join("openai/stalled");
            while !fs::read_to_string(&path).is_ok_and(|s| s.contains(request)) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            tx.send(()).unwrap();
        };
        let login = c.login(|_| panic!("unexpected browser"), rx);
        let (_, outcome) =
            tokio::time::timeout(Duration::from_secs(3), async { tokio::join!(stop, login) })
                .await?;
        assert!(outcome?.is_none());
    }
    Ok(())
}

#[tokio::test]
async fn reuses_only_the_managed_account_and_confirms_logout() -> Result<()> {
    let (_dir, c) = peer(&[
        ("account/read", account()),
        ("model/list", json!({"data":[{"model":"available"}]})),
    ])?;
    let (_tx, rx) = oneshot::channel();
    let ids = c.login(|_| panic!("unneeded login"), rx).await?;
    assert_eq!(ids.unwrap(), ["available"]);
    let (_dir, c) = peer(&[
        ("account/logout", json!({})),
        ("account/read", json!({"account":null})),
    ])?;
    c.logout().await
}

#[tokio::test]
#[ignore = "starts and cancels the official browser flow in an empty CODEX_HOME"]
async fn official_login_handshake() -> Result<()> {
    let home = tempfile::tempdir()?;
    let client = Codex::new(home.path())?;
    let (tx, rx) = oneshot::channel();
    let mut opened = false;
    assert!(
        client
            .login(
                |_| {
                    opened = true;
                    let _ = tx.send(());
                    Ok(())
                },
                rx
            )
            .await?
            .is_none()
    );
    assert!(opened);
    assert!(!signed_in(&mut client.rpc().await?).await?);
    Ok(())
}

use crate::model::Model;
use crate::tools::Policy;

fn policy() -> Policy {
    Policy {
        focused: false,
        editable_lines: None,
        read_only: true,
        check: false,
        stop_on_pass: false,
    }
}

fn turn_peer(text: &str, status: &str, effort: Option<&str>) -> Result<(TempDir, Session)> {
    let mut frames = vec![
        ("account/read", account()),
        (
            "thread/start",
            json!({"thread":{"id":"thread"},"sandbox":{"type":"readOnly","networkAccess":false}}),
        ),
        ("turn/start", json!({"turn":{"id":"turn"}})),
        (
            "",
            json!({"method":"item/agentMessage/delta","params":{"threadId":"thread","turnId":"other","delta":"unrelated"}}),
        ),
        (
            "",
            json!({"method":"item/agentMessage/delta","params":{"threadId":"thread","turnId":"turn","delta":text}}),
        ),
        (
            "",
            json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"type":"agentMessage","text":text}}}),
        ),
        (
            "",
            json!({"method":"thread/tokenUsage/updated","params":{"threadId":"thread","turnId":"turn","tokenUsage":{"total":{"inputTokens":10,"outputTokens":5}}}}),
        ),
        (
            "",
            json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":status}}}),
        ),
    ];
    if let Some(level) = effort {
        frames.insert(
            1,
            (
                "model/list",
                json!({"data":[{
                    "model":"test-model","supportedReasoningEfforts":[{"reasoningEffort":level}]
                }]}),
            ),
        );
    }
    let (dir, account) = peer(&frames)?;
    Ok((dir, account.select("test-model", 10)?))
}

#[tokio::test]
async fn uses_ephemeral_threads_and_only_streams_chat_text() -> Result<()> {
    let (dir, session) = turn_peer("你好", "completed", None)?;
    let mut text = String::new();
    let response = session
        .talk(&Default::default(), "hi", &mut |s| text.push_str(s))
        .await?;
    assert_eq!(text, "你好");
    assert_eq!(response.text, text);
    assert_eq!(response.usage.unwrap().prompt_tokens, 10);
    let requests = fs::read_to_string(dir.path().join("openai/requests"))?;
    let thread: Value = serde_json::from_str(
        requests
            .lines()
            .find(|s| s.contains("thread/start"))
            .unwrap(),
    )?;
    assert_eq!(thread["params"]["ephemeral"], true);
    assert_eq!(thread["params"]["approvalPolicy"], "never");
    assert_eq!(thread["params"]["sandbox"], "read-only");
    assert!(!requests.contains("outputSchema"));
    assert!(!requests.contains("\"effort\""));
    Ok(())
}

#[tokio::test]
async fn a_retired_effort_stops_before_sending_any_messages() -> Result<()> {
    let (dir, session) = turn_peer("unused", "completed", Some("medium"))?;
    let session = session.with_effort(Some(ReasoningEffort::try_from("max".to_owned()).unwrap()));
    let error = session
        .talk(&Default::default(), "never send this", &mut |_| {})
        .await
        .err()
        .unwrap();
    assert!(error.to_string().contains("不支持推理强度 max"));
    let requests = fs::read_to_string(dir.path().join("openai/requests"))?;
    assert!(requests.contains("model/list"));
    assert!(!requests.contains("thread/start") && !requests.contains("never send this"));
    Ok(())
}

#[tokio::test]
async fn effort_reaches_both_plain_and_structured_turns() -> Result<()> {
    for (level, project) in [
        ("high", false),
        ("xhigh", true),
        ("max", true),
        ("ultra", false),
    ] {
        let reply = if project {
            r#"{"decision":{"answer":"ok"}}"#
        } else {
            "ok"
        };
        let (dir, session) = turn_peer(reply, "completed", Some(level))?;
        let mut session =
            session.with_effort(Some(ReasoningEffort::try_from(level.to_owned()).unwrap()));
        if project {
            session.complete(&[], policy(), &mut |_| {}).await?;
        } else {
            session.talk(&Default::default(), "hi", &mut |_| {}).await?;
        }
        let requests = fs::read_to_string(dir.path().join("openai/requests"))?;
        let turn: Value =
            serde_json::from_str(requests.lines().find(|s| s.contains("turn/start")).unwrap())?;
        assert_eq!(turn["params"]["effort"], level);
        assert_eq!(turn["params"].get("outputSchema").is_some(), project);
    }
    Ok(())
}

#[tokio::test]
async fn only_valid_complete_decisions_become_flash_tools() -> Result<()> {
    let read = r#"{"decision":{"read":{"path":"note","start":null,"lines":null}}}"#;
    let (dir, mut session) = turn_peer(read, "completed", None)?;
    let answer = session
        .complete(&[], policy(), &mut |_| panic!("raw decision leaked"))
        .await?;
    assert_eq!(answer.calls[0].name, "read");
    let requests = fs::read_to_string(dir.path().join("openai/requests"))?;
    let turn: Value =
        serde_json::from_str(requests.lines().find(|s| s.contains("turn/start")).unwrap())?;
    let schema = &turn["params"]["outputSchema"];
    assert!(schema["properties"]["decision"]["anyOf"].is_array());
    assert!(!schema.to_string().contains("\"edit\""));
    for (raw, status) in [
        (read, "failed"),
        ("partial", "completed"),
        (r#"{"decision":{"delete":{"path":"note"}}}"#, "completed"),
    ] {
        let (_dir, mut s) = turn_peer(raw, status, None)?;
        assert!(s.complete(&[], policy(), &mut |_| {}).await.is_err());
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires the official Codex CLI and a loopback listener, no account"]
async fn official_app_server_turn_with_loopback_provider() -> Result<()> {
    use axum::{Router, body::Bytes, routing::post};
    use tokio::{net::TcpListener, sync::mpsc};
    let (tx, mut rx) = mpsc::unbounded_channel();
    let app=Router::new().route("/v1/responses",post(move |body:Bytes| async move {
        let _=tx.send(serde_json::from_slice::<Value>(&body).unwrap());
        let text=r#"{"decision":{"answer":"local answer"}}"#;
        let item=json!({"type":"message","id":"msg_1","role":"assistant","status":"completed","content":[{"type":"output_text","text":text}]});
        let events=[
            json!({"type":"response.created","response":{"id":"resp_1","status":"in_progress"}}),
            json!({"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":"msg_1","role":"assistant","content":[]}}),
            json!({"type":"response.output_text.delta","item_id":"msg_1","output_index":0,"content_index":0,"delta":text}),
            json!({"type":"response.output_item.done","output_index":0,"item":item}),
            json!({"type":"response.completed","response":{"id":"resp_1","status":"completed","output":[item]}}),
        ];
        let stream=events.into_iter().map(|msg|format!("event: {}\ndata: {msg}\n\n",msg["type"].as_str().unwrap())).collect::<String>();
        ([("content-type","text/event-stream")],stream)
    }));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let serve = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let home = tempfile::tempdir()?;
    let state = home.path().join("openai");
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(&state)?;
    fs::write(
        state.join("config.toml"),
        format!(
            r#"
model_provider = "flash_local"
[model_providers.flash_local]
name = "Local test"
base_url = "http://{addr}/v1"
wire_api = "responses"
requires_openai_auth = false
request_max_retries = 0
stream_max_retries = 0
"#
        ),
    )?;
    let account = Codex::new(home.path())?;
    let mut rpc = account.rpc().await?;
    let result = tokio::time::timeout(
        Duration::from_secs(25),
        turn::turn(
            &mut rpc,
            "gpt-5.4-mini",
            Some(&ReasoningEffort::try_from("high".to_owned()).unwrap()),
            &[json!({"role":"user","content":"hello"})],
            Some(policy()),
            &mut |_| {},
        ),
    )
    .await?;
    serve.abort();
    let body = rx.try_recv().context("no local request")?;
    let tools: Vec<_> = body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v["name"].as_str().unwrap_or_default())
        .collect();
    eprintln!("Local transport saw these built-in tools: {tools:?}");
    assert!(tools.iter().all(|name| *name == "request_user_input"));
    assert_eq!(body["text"]["format"]["type"], "json_schema");
    assert_eq!(body["reasoning"]["effort"], "high");
    assert_eq!(result?.text, "local answer");
    Ok(())
}
