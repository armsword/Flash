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
