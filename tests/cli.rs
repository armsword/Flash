use serde_json::Value;
use std::{
    fs,
    process::{Command, Output},
};
use tempfile::TempDir;

struct Fixture {
    root: TempDir,
    home: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let root = TempDir::new().unwrap();
        let home = TempDir::new().unwrap();
        assert!(
            Command::new("git")
                .arg("init")
                .current_dir(root.path())
                .output()
                .unwrap()
                .status
                .success()
        );
        Self { root, home }
    }

    fn flash(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_flash"));
        cmd.current_dir(self.root.path())
            .env("FLASH_HOME", self.home.path())
            .env_remove("FLASH_API_KEY")
            .env_remove("OPENAI_API_KEY")
            .env_remove("DEEPSEEK_API_KEY");
        cmd
    }

    fn run(&self, args: &[&str]) -> Output {
        let out = self.flash().args(args).output().unwrap();
        assert!(out.status.success(), "{args:?} failed {out:?}");
        out
    }

    fn json(&self, args: &[&str]) -> Value {
        let mut args = args.to_vec();
        args.push("--json");
        serde_json::from_slice(&self.run(&args).stdout).unwrap()
    }
}

#[test]
fn demo_is_self_contained_and_replayable() {
    let fixture = Fixture::new();
    let summary = fixture.json(&["demo"]);
    assert_eq!(summary["status"], "verified");
    let id = summary["id"].as_str().unwrap();
    assert_eq!(fixture.json(&["runs"])[0], summary);
    let review = fixture.json(&["show", id]);
    let checks: Vec<_> = review["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "check")
        .collect();
    assert_eq!(checks.len(), 2);
    assert_eq!(checks[0]["ok"], false);
    assert_eq!(checks[1]["ok"], true);
    assert_eq!(review["files"][0]["added"], 1);
    let first = checks[0]["seq"].to_string();
    assert!(fixture.run(&["diff", id, "--at", &first]).stdout.is_empty());
    let patch = String::from_utf8(fixture.run(&["diff", id]).stdout).unwrap();
    assert!(patch.contains("+    items.div_ceil(page_size)"));
    assert_eq!(fs::read_dir(fixture.root.path()).unwrap().count(), 1);
}

fn response(content: &str, calls: &[(&str, &str, Value)]) -> Value {
    serde_json::json!({
        "choices":[{"message":{"content":content,"tool_calls":calls.iter().map(|(id,name,args)|serde_json::json!({
            "id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}
        })).collect::<Vec<_>>()},"finish_reason":if calls.is_empty(){"stop"}else{"tool_calls"}}],
        "usage":{"prompt_tokens":120,"completion_tokens":24}
    })
}

fn serve(replies: Vec<Value>) -> (String, std::thread::JoinHandle<Vec<Value>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let mut requests = vec![];
        for reply in replies {
            let (mut client, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&client);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut headers).unwrap() > 0);
            }
            assert!(!headers.to_ascii_lowercase().contains("authorization"));
            let n = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .unwrap()
                .parse()
                .unwrap();
            let mut body = vec![0; n];
            reader.read_exact(&mut body).unwrap();
            requests.push(serde_json::from_slice(&body).unwrap());
            let body = reply.to_string();
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
        }
        requests
    });
    (url, server)
}

#[test]
fn loopback_coding_and_read_only_tasks() {
    use serde_json::json;
    let f = Fixture::new();
    fs::write(f.root.path().join("note"), "before").unwrap();
    fs::write(f.root.path().join(".env"), "never exposed").unwrap();
    let (url, server) = serve(vec![
        response(
            "",
            &[
                ("read", "read", json!({"path":"note"})),
                (
                    "edit",
                    "edit",
                    json!({"path":"note","old":"before","new":"after"}),
                ),
            ],
        ),
        response("fixed", &[]),
        response(
            "",
            &[(
                "blocked",
                "create",
                json!({"path":"blocked","content":"no"}),
            )],
        ),
        response("answered", &[]),
    ]);
    let run = f.json(&[
        "run",
        "fix it",
        "--base-url",
        &url,
        "--model",
        "fixture",
        "--check",
        "test \"$(cat note)\" = after",
    ]);
    assert_eq!(run["status"], "verified");
    assert_eq!(run["usage"]["prompt_tokens"], 240);
    assert_eq!(fs::read(f.root.path().join("note")).unwrap(), b"before");
    let ask = f
        .flash()
        .env("OPENAI_API_KEY", "do-not-forward")
        .args([
            "ask",
            "explain",
            "--base-url",
            &url,
            "--model",
            "fixture",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(ask.status.success(), "{ask:?}");
    let output: Value = serde_json::from_slice(&ask.stdout).unwrap();
    assert_eq!(output["status"], "answered");
    assert_eq!(output["tree"], output["base"]);
    let requests = server.join().unwrap();
    assert_eq!(requests[2]["tools"].as_array().unwrap().len(), 4);
    assert!(
        requests[3]["messages"]
            .to_string()
            .contains("read-only run")
    );
    assert!(
        !requests
            .iter()
            .any(|r| r.to_string().contains("never exposed"))
    );
}

#[test]
fn loopback_apply_and_undo_preserve_dirty_and_staged_work() {
    use serde_json::json;
    let fixture = Fixture::new();
    let root = fixture.root.path();
    fs::write(root.join("tracked"), "index").unwrap();
    assert!(
        Command::new("git")
            .args(["add", "tracked"])
            .current_dir(root)
            .output()
            .unwrap()
            .status
            .success()
    );
    fs::write(root.join("tracked"), "dirty").unwrap();
    let (url, server) = serve(vec![
        response(
            "",
            &[
                ("read", "read", json!({"path":"tracked"})),
                (
                    "edit",
                    "edit",
                    json!({"path":"tracked","old":"dirty","new":"fixed"}),
                ),
                ("add", "create", json!({"path":"new","content":"extra"})),
            ],
        ),
        response("ok", &[]),
    ]);
    let run = fixture.json(&["run", "fix", "--model", "fixture", "--base-url", &url]);
    server.join().unwrap();
    let id = run["id"].as_str().unwrap();
    assert_eq!(run["status"], "unverified");
    fs::write(root.join("local"), "other").unwrap();
    fs::write(root.join("tracked"), "drift").unwrap();
    let fail = fixture.flash().args(["apply", id]).output().unwrap();
    assert!(!fail.status.success());
    assert!(!root.join("new").exists());
    fs::write(root.join("tracked"), "dirty").unwrap();
    assert_eq!(fixture.json(&["apply", id])["status"], "applied");
    assert_eq!(fs::read(root.join("tracked")).unwrap(), b"fixed");
    assert_eq!(fs::read(root.join("new")).unwrap(), b"extra");
    fixture.run(&["undo", id]);
    assert_eq!(fs::read(root.join("tracked")).unwrap(), b"dirty");
    assert_eq!(fs::read(root.join("local")).unwrap(), b"other");
    assert!(!root.join("new").exists());
    assert_eq!(
        Command::new("git")
            .args(["show", ":tracked"])
            .current_dir(root)
            .output()
            .unwrap()
            .stdout,
        b"index"
    );
}

#[test]
fn loopback_budget_pause_resume_and_fork_share_snapshots() {
    use serde_json::json;
    let f = Fixture::new();
    let (url, server) = serve(vec![
        response(
            "",
            &[("add", "create", json!({"path":"first","content":"one"}))],
        ),
        response("done", &[]),
        response("", &[("read", "read", json!({"path":"first"}))]),
        response("alternate", &[]),
    ]);
    let paused = f
        .flash()
        .args([
            "run",
            "create",
            "--model",
            "fixture",
            "--base-url",
            &url,
            "--max-requests",
            "1",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(paused.status.code(), Some(2));
    let s: Value = serde_json::from_slice(&paused.stdout).unwrap();
    assert_eq!(s["status"], "paused");
    let id = s["id"].as_str().unwrap();
    let resumed = f.json(&["resume", id, "--extra-requests", "2"]);
    assert_eq!(resumed["answer"], "done");
    assert_eq!(resumed["tree"], s["tree"]);
    let child = f
        .flash()
        .args(["fork", id, "inspect", "--json"])
        .output()
        .unwrap();
    assert_eq!(child.status.code(), Some(2));
    let branch: Value = serde_json::from_slice(&child.stdout).unwrap();
    assert_eq!(branch["parent"]["id"], id);
    let answer = f.json(&[
        "resume",
        branch["id"].as_str().unwrap(),
        "--extra-requests",
        "1",
    ]);
    assert_eq!(answer["answer"], "alternate");
    assert_eq!(f.json(&["show", id])["run"], resumed);
    let requests = server.join().unwrap();
    assert!(requests[3]["messages"].to_string().contains("one"));
    assert!(!f.root.path().join("first").exists());
}
