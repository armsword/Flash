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
            .env_remove("FLASH_STRUCTURED")
            .env_remove("FLASH_MAX_OUTPUT_TOKENS")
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
    let demo = fixture.run(&["demo"]);
    let summary = fixture.json(&["runs"])[0].clone();
    assert_eq!(summary["status"], "verified");
    let id = summary["id"].as_str().unwrap();
    assert_eq!(fixture.json(&["runs"])[0], summary);
    let review = fixture.json(&["show", id]);
    let edit = review["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["kind"] == "edit")
        .unwrap();
    assert!(
        String::from_utf8(demo.stderr)
            .unwrap()
            .contains(&format!("{}  edit", edit["seq"]))
    );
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
    assert_eq!(output["status"], "uninspected");
    assert_eq!(output["inspected"], false);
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
    let plan = fixture.json(&["apply", id, "--dry-run"]);
    assert_eq!(plan["ready"], true);
    assert_eq!(plan["direction"], "apply");
    assert_eq!(
        plan["files"][0],
        json!({"action":"create","path":"new","status":"ready"})
    );
    assert_eq!(plan["files"][1]["action"], "update");
    assert!(!root.join("new").exists());
    assert_eq!(fs::read(root.join("tracked")).unwrap(), b"dirty");
    fs::write(root.join("tracked"), "drift").unwrap();
    fs::write(root.join("new"), "another editor").unwrap();
    let dry = fixture
        .flash()
        .args(["apply", id, "--dry-run", "--json"])
        .output()
        .unwrap();
    assert_eq!(dry.status.code(), Some(2));
    let conflicts: Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(conflicts["ready"], false);
    assert_eq!(conflicts["files"][0]["status"], "conflict");
    assert_eq!(conflicts["files"][1]["status"], "conflict");
    assert_eq!(fixture.json(&["show", id])["run"], run);
    assert_eq!(fs::read(root.join("new")).unwrap(), b"another editor");
    fs::remove_file(root.join("new")).unwrap();
    let fail = fixture.flash().args(["apply", id]).output().unwrap();
    assert!(!fail.status.success());
    assert!(!root.join("new").exists());
    fs::write(root.join("tracked"), "dirty").unwrap();
    assert_eq!(fixture.json(&["apply", id])["status"], "applied");
    assert_eq!(fs::read(root.join("tracked")).unwrap(), b"fixed");
    assert_eq!(fs::read(root.join("new")).unwrap(), b"extra");
    let reverse = fixture.json(&["undo", id, "--dry-run"]);
    assert_eq!(reverse["ready"], true);
    assert_eq!(reverse["files"][0]["action"], "delete");
    let human = fixture.run(&["undo", id, "--dry-run"]);
    assert!(String::from_utf8_lossy(&human.stdout).contains("No files written."));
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
    for note in ["", "no budget"] {
        assert!(
            !f.flash()
                .args(["resume", id, "--note", note])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    assert_eq!(f.json(&["show", id])["run"], s);
    let note = "Keep the proposal as it is. Explain the result.";
    let resumed = f.json(&["resume", id, "--extra-requests", "2", "--note", note]);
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
    let last = requests[1]["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(last, &json!({"role":"user","content":note}));
    assert!(!requests[3]["messages"].to_string().contains(note));
    let review = f.json(&["show", id]);
    assert!(
        review["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["kind"] == "resumed" && s["detail"] == note)
    );
    assert!(requests[3]["messages"].to_string().contains("one"));
    assert!(!f.root.path().join("first").exists());
}

struct ReviewServer(std::process::Child);

impl Drop for ReviewServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn review_site(fixture: &Fixture) -> (ReviewServer, String, reqwest::Client) {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    let mut child = ReviewServer(
        fixture
            .flash()
            .args(["web", "--json"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(child.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let info: Value = serde_json::from_str(&line).unwrap();
    let url = info["url"].as_str().unwrap().to_owned();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    (child, url, client)
}

#[tokio::test]
async fn loopback_review_is_private_read_only_and_replays_a_revision() {
    let fixture = Fixture::new();
    fixture.run(&["demo"]);
    let (_site, address, client) = review_site(&fixture);
    let url = address.as_str();
    let home = client.get(url).send().await.unwrap();
    assert_eq!(home.status(), 200);
    assert_eq!(home.headers()["cache-control"], "no-store");
    let html = home.text().await.unwrap();
    assert!(
        html.contains("badge pass") && html.contains("items.div_ceil") && !html.contains("<script")
    );
    let old = client
        .get(format!("{url}?at=7"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(old.contains("No file changes") && !old.contains("items.div_ceil"));
    assert!(old.contains("Compare with latest") && old.contains("from=7"));
    let between = client
        .get(format!("{url}?from=7&at=11"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(between.contains("Comparing #7 → #11") && between.contains("View full patch"));
    assert!(between.contains("from=7&amp;patch=true"));
    let download = client
        .get(format!("{url}?from=7&at=11&patch=true"))
        .send()
        .await
        .unwrap();
    assert!(
        download.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .ends_with("-7-11.patch")
    );
    assert_eq!(
        &download.bytes().await.unwrap()[..],
        fixture.run(&["diff", "--from", "7", "--at", "11"]).stdout
    );
    assert_eq!(
        client
            .get(format!("{url}?from=11&at=7"))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    let patch = client
        .get(format!("{url}?patch=true"))
        .send()
        .await
        .unwrap();
    assert!(
        patch.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .contains(".patch")
    );
    assert_eq!(
        &patch.bytes().await.unwrap()[..],
        fixture.run(&["diff"]).stdout
    );
    assert_eq!(client.post(url).send().await.unwrap().status(), 405);
    assert_eq!(
        client
            .get(url)
            .header("Host", "not-local.invalid")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let root = reqwest::Url::parse(url).unwrap().join("/").unwrap();
    assert_eq!(client.get(root).send().await.unwrap().status(), 404);
}

#[tokio::test]
async fn loopback_review_links_independent_checks_only_on_the_tested_revision() {
    let fixture = Fixture::new();
    let (_site, url, client) = review_site(&fixture);
    let (model, server) = serve(vec![
        response(
            "",
            &[(
                "a",
                "create",
                serde_json::json!({"path":"note","content":"ok"}),
            )],
        ),
        response("done", &[]),
    ]);
    let run = fixture.json(&[
        "run",
        "create note",
        "--base-url",
        &model,
        "--model",
        "local",
        "--check",
        "test -f note",
    ]);
    server.join().unwrap();
    let id = run["id"].as_str().unwrap();
    let check = fixture.json(&["verify", id]);
    let check_id = check["id"].as_str().unwrap();
    let html = client
        .get(format!("{url}?id={id}"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(html.contains(&format!("Passed · {check_id}")));
    assert!(html.contains(&format!("flash apply {id}")));
    let out = fixture
        .flash()
        .args(["verify", id, "--check", "false", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let failed: Value = serde_json::from_slice(&out.stdout).unwrap();
    let failed_id = failed["id"].as_str().unwrap();
    let html = client
        .get(format!("{url}?id={id}"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(html.contains(&format!("Failed · {failed_id}")));
    assert!(html.contains(&format!("?id={failed_id}&amp;tab=checks")));
    assert!(!html.contains("flash apply"));
    let earlier = client
        .get(format!("{url}?id={id}&at=1"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!earlier.contains("Recent independent checks"));
}

#[test]
fn loopback_text_claims_are_not_repository_evidence() {
    let fixture = Fixture::new();
    let (url, server) = serve(vec![
        response("fixed it", &[]),
        response("I read the file", &[]),
    ]);
    let run = fixture.json(&[
        "run",
        "repair",
        "--base-url",
        &url,
        "--model",
        "test",
        "--check",
        "true",
    ]);
    assert_eq!(run["passed"], true);
    assert_eq!(run["status"], "no_changes");
    let ask = fixture.json(&["ask", "inspect", "--base-url", &url, "--model", "test"]);
    assert_eq!(ask["status"], "uninspected");
    assert_eq!(ask["inspected"], false);
    server.join().unwrap();
}

#[test]
fn loopback_focused_tasks_send_only_selected_lines_and_forks_start_fresh() {
    let f = Fixture::new();
    let file = f.root.path().join("note");
    fs::write(&file, "above selection\nchosen source\nbelow selection\n").unwrap();
    let (url, server) = serve(vec![
        response("line two", &[]),
        response("new task", &[]),
        response(
            r#"{"edit":{"path":"note","old":"chosen source","new":"changed"}}"#,
            &[],
        ),
    ]);
    let ask = f.json(&[
        "ask",
        "describe",
        "--model",
        "test",
        "--base-url",
        &url,
        "--focus",
        "note:2",
    ]);
    assert_eq!(ask["status"], "answered");
    assert_eq!(ask["tools"], 0);
    assert_eq!(ask["focus"], "note:2");
    let fork = f.json(&["fork", ask["id"].as_str().unwrap(), "another question"]);
    assert!(fork.get("focus").is_none());
    assert_eq!(fork["status"], "uninspected");
    let patch = f.json(&[
        "run",
        "change",
        "--model",
        "test",
        "--base-url",
        &url,
        "--structured",
        "--focus",
        "note:2-3",
        "--stop-on-pass",
        "--check",
        "grep -q changed note",
        "--max-requests",
        "1",
    ]);
    assert_eq!(patch["status"], "verified");
    assert_eq!(patch["requests"], 1);
    assert_eq!(patch["tools"], 1);
    let requests = server.join().unwrap();
    let body = |i: usize| requests[i]["messages"].to_string();
    assert!(body(0).contains("chosen source"));
    assert!(!body(0).contains("above selection") && !body(0).contains("below selection"));
    assert!(!body(1).contains("chosen source"));
    assert!(body(2).contains("2|chosen source") && body(2).contains("3|below selection"));
    assert!(!body(2).contains("above selection"));
    assert!(
        requests[2]["response_format"]["json_schema"]["schema"]["oneOf"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["properties"]["edit"].is_object())
    );
    assert!(fs::read_to_string(file).unwrap().contains("chosen source"));
}

#[test]
fn loopback_structured_line_edit_adds_only_the_requested_statement() {
    let f = Fixture::new();
    fs::write(
        f.root.path().join("note"),
        "fn example() {\n    work();\n}\n",
    )
    .unwrap();
    let (url, server) = serve(vec![response(
        r#"{"edit_line":{"line":2,"action":"before","text":"guard();"}}"#,
        &[],
    )]);
    let run = f.json(&[
        "run",
        "guard",
        "--structured",
        "--model",
        "test",
        "--base-url",
        &url,
        "--focus",
        "note:1-3",
        "--max-requests",
        "1",
        "--stop-on-pass",
        "--check",
        "grep -q '^    guard();$' note",
    ]);
    let requests = server.join().unwrap();
    assert!(
        requests[0]["response_format"]
            .to_string()
            .contains("edit_line")
    );
    assert_eq!(run["status"], "verified");
    assert_eq!(run["requests"], 1);
    let patch = &f.json(&["diff"])[0];
    assert_eq!(patch["added"], 1);
    assert_eq!(patch["removed"], 0);
}

#[test]
fn loopback_line_edit_expires_inside_the_batch_and_stays_expired_on_resume() {
    use serde_json::json;
    let f = Fixture::new();
    let file = f.root.path().join("note");
    let original = "start\n    before\n    return\nend\n";
    fs::write(&file, original).unwrap();
    let (url, server) = serve(vec![
        response(
            "",
            &[
                (
                    "a",
                    "edit_line",
                    json!({"line":3,"action":"before","text":"test"}),
                ),
                (
                    "b",
                    "edit_line",
                    json!({"line":3,"action":"replace","text":"stale"}),
                ),
            ],
        ),
        response("finished", &[]),
    ]);
    let paused = f
        .flash()
        .args([
            "run",
            "insert",
            "--model",
            "test",
            "--base-url",
            &url,
            "--focus",
            "note:2-3",
            "--check",
            "grep -q '^    test$' note",
            "--max-requests",
            "1",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(paused.status.code(), Some(2));
    let run: Value = serde_json::from_slice(&paused.stdout).unwrap();
    let id = run["id"].as_str().unwrap();
    let steps = f.json(&["show", id])["steps"].clone();
    assert_eq!(steps[3]["kind"], "edit_line");
    assert_eq!(steps[3]["ok"], true);
    assert_eq!(steps[4]["ok"], false);
    assert_eq!(steps[3]["tree"], steps[4]["tree"]);
    let resumed = f.json(&["resume", id, "--extra-requests", "1"]);
    assert_eq!(resumed["status"], "verified");
    let requests = server.join().unwrap();
    let tools = |r: usize| {
        requests[r]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["function"]["name"] == "edit_line")
    };
    let bounds = &tools(0).unwrap()["function"]["parameters"]["properties"]["line"];
    assert_eq!(bounds["minimum"], 2);
    assert_eq!(bounds["maximum"], 3);
    assert!(tools(1).is_none());
    f.run(&["apply", id]);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "start\n    before\n    test\n    return\nend\n"
    );
    f.run(&["undo", id]);
    assert_eq!(fs::read_to_string(file).unwrap(), original);
}

#[test]
fn loopback_line_edits_require_a_unique_writable_selection() {
    let f = Fixture::new();
    fs::write(f.root.path().join("note"), "same\nsame\n").unwrap();
    let reply = || {
        response(
            "",
            &[(
                "e",
                "edit_line",
                serde_json::json!({"line":1,"action":"replace","text":"changed"}),
            )],
        )
    };
    let (url, server) = serve(vec![
        reply(),
        response("done", &[]),
        reply(),
        response("done", &[]),
        reply(),
        response("done", &[]),
    ]);
    for args in [
        vec!["ask"],
        vec!["run", "--allow-write", "other"],
        vec!["run"],
    ] {
        let read_only = args[0] == "ask";
        let mut args = args;
        args.extend([
            "try",
            "--model",
            "test",
            "--base-url",
            &url,
            "--focus",
            "note:1",
        ]);
        let result = f.json(&args);
        assert_eq!(result["tree"], result["base"]);
        let step = &f.json(&["show", result["id"].as_str().unwrap()])["steps"][3];
        assert_eq!(step["ok"], false);
        if read_only {
            assert_eq!(result["status"], "answered");
        }
    }
    let requests = server.join().unwrap();
    for i in [0, 2] {
        assert!(!requests[i]["tools"].to_string().contains("edit_line"));
    }
    assert!(
        requests[5]["messages"]
            .to_string()
            .contains("ambiguous match")
    );
}

#[test]
fn focus_rejects_excluded_and_missing_ranges_before_creating_a_run() {
    let f = Fixture::new();
    fs::write(f.root.path().join("file"), "one line").unwrap();
    for args in [
        vec!["--focus", "file:1", "--exclude", "file"],
        vec!["--focus", "file:2"],
    ] {
        let out = f
            .flash()
            .args([
                "ask",
                "inspect",
                "--model",
                "test",
                "--base-url",
                "http://127.0.0.1:0",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8(out.stderr).unwrap().contains("focus"));
    }
    assert_eq!(f.json(&["runs"]), serde_json::json!([]));
}

#[test]
fn loopback_structured_mode_honors_the_same_edit_and_check_contract() {
    let f = Fixture::new();
    fs::write(f.root.path().join("note"), "before").unwrap();
    let (url, server) = serve(vec![
        response(r#"{"read":{"path":"note"}}"#, &[]),
        response(
            r#"{"edit":{"path":"note","old":"before","new":"after"}}"#,
            &[],
        ),
        response(r#"{"answer":"changed"}"#, &[]),
    ]);
    let run = f.json(&[
        "run",
        "fix",
        "--model",
        "fixture",
        "--base-url",
        &url,
        "--structured",
        "--max-output-tokens",
        "256",
        "--check",
        "test \"$(cat note)\" = after",
    ]);
    assert_eq!(run["status"], "verified");
    assert_eq!(run["inspected"], true);
    assert_eq!(run["answer"], "changed");
    let requests = server.join().unwrap();
    assert!(
        requests
            .iter()
            .all(|r| r["tools"].is_null() && r["response_format"]["type"] == "json_schema")
    );
    assert!(requests.iter().all(|body| body["max_tokens"] == 256));
    assert!(requests[1]["messages"].to_string().contains("before"));
    let review = f.json(&["show"]);
    let steps = review["steps"].as_array().unwrap();
    let mut sent = steps.iter().filter(|s| s["kind"] == "request");
    assert_eq!(sent.clone().count(), requests.len());
    for request in &requests {
        let step = sent.next().unwrap();
        let bytes = serde_json::to_vec(&request["messages"]).unwrap().len();
        assert!(
            step["detail"]
                .as_str()
                .unwrap()
                .starts_with(&format!("{bytes} input bytes"))
        );
    }
    assert_eq!(fs::read(f.root.path().join("note")).unwrap(), b"before");
}

#[test]
fn loopback_verify_works_after_the_provider_is_gone() {
    use serde_json::json;
    let f = Fixture::new();
    let (url, server) = serve(vec![response(
        "",
        &[("add", "create", json!({"path":"feature","content":"ready"}))],
    )]);
    let paused = f
        .flash()
        .args([
            "run",
            "create",
            "--model",
            "fixture",
            "--base-url",
            &url,
            "--check",
            "test -s feature",
            "--max-requests",
            "1",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(paused.status.code(), Some(2));
    server.join().unwrap();
    let original: Value = serde_json::from_slice(&paused.stdout).unwrap();
    let id = original["id"].as_str().unwrap();
    let failed = f
        .flash()
        .args(["verify", id, "--at", "1", "--json"])
        .output()
        .unwrap();
    assert_eq!(failed.status.code(), Some(2));
    let failure: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(failure["passed"], false);
    assert!(
        !f.flash()
            .args(["apply", failure["id"].as_str().unwrap()])
            .output()
            .unwrap()
            .status
            .success()
    );
    let failed_id = failure["id"].as_str().unwrap();
    let retry = f.flash().args(["resume", failed_id]).output().unwrap();
    assert!(!retry.status.success());
    assert!(String::from_utf8_lossy(&retry.stderr).contains("fork to repair"));
    assert_eq!(f.json(&["show", failed_id])["run"], failure);
    let verified = f.json(&["verify", id, "--at", "4"]);
    assert_eq!(verified["status"], "verified");
    assert_eq!(verified["requests"], 0);
    assert_eq!(verified["parent"]["seq"], 4);
    assert_eq!(verified["tree"], original["tree"]);
    assert_eq!(f.json(&["show", id])["run"], original);
    f.run(&["apply", verified["id"].as_str().unwrap()]);
    assert_eq!(fs::read(f.root.path().join("feature")).unwrap(), b"ready");
}

#[test]
fn loopback_verify_current_tests_the_combined_work_and_publishes_only_the_patch() {
    use serde_json::json;
    let f = Fixture::new();
    let root = f.root.path();
    fs::write(root.join("src"), "old").unwrap();
    fs::write(root.join("contract"), "new").unwrap();
    let (url, server) = serve(vec![response(
        "",
        &[
            ("r", "read", json!({"path":"src"})),
            ("e", "edit", json!({"path":"src","old":"old","new":"new"})),
        ],
    )]);
    let parent = f.json(&[
        "run",
        "update",
        "--model",
        "test",
        "--base-url",
        &url,
        "--allow-write",
        "src",
        "--exclude",
        "private",
        "--stop-on-pass",
        "--check",
        "cmp src contract && test ! -e private",
    ]);
    server.join().unwrap();
    let id = parent["id"].as_str().unwrap();
    assert_eq!(parent["passed"], true);

    // Work after the initial capture breaks only the combined version.
    fs::write(root.join("contract"), "staged").unwrap();
    assert!(
        Command::new("git")
            .args(["add", "contract"])
            .current_dir(root)
            .status()
            .unwrap()
            .success()
    );
    let index = fs::read(root.join(".git/index")).unwrap();
    fs::write(root.join("private"), "excluded").unwrap();
    assert_eq!(f.json(&["verify", id])["passed"], true);
    let out = f
        .flash()
        .args(["verify", id, "--current", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let failed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(failed["passed"], false);
    assert_eq!(failed["requests"], 0);
    assert_eq!(failed["parent"]["recaptured"], true);
    assert_ne!(failed["base"], parent["base"]);

    fs::write(root.join("contract"), "new").unwrap();
    fs::write(root.join("other"), "mine").unwrap();
    let child = f.json(&[
        "verify",
        id,
        "--at",
        "5",
        "--current",
        "--check",
        "cmp src contract && test ! -e private && test $(cat other) = mine",
    ]);
    assert_eq!(child["requests"], 0);
    assert_eq!(child["status"], "verified");
    assert_eq!(child["parent"]["seq"], 5);
    assert_eq!(child["allow_write"], json!(["src"]));
    let target = child["id"].as_str().unwrap();
    assert_eq!(f.json(&["diff", target]), f.json(&["diff", id]));
    assert!(
        String::from_utf8(f.run(&["show", target]).stdout)
            .unwrap()
            .contains("on fresh snapshot")
    );
    assert_eq!(fs::read(root.join("src")).unwrap(), b"old");
    f.run(&["apply", target]);
    assert_eq!(fs::read(root.join("src")).unwrap(), b"new");
    f.run(&["undo", target]);
    assert_eq!(fs::read(root.join("src")).unwrap(), b"old");
    assert_eq!(fs::read(root.join("other")).unwrap(), b"mine");
    assert_eq!(fs::read(root.join("contract")).unwrap(), b"new");
    assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
    assert_eq!(f.json(&["show", id])["run"], parent);

    fs::write(root.join("src"), "typing").unwrap();
    let out = f
        .flash()
        .args(["verify", id, "--current"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("conflict in src")
    );
    assert_eq!(fs::read(root.join("src")).unwrap(), b"typing");
}

#[test]
fn loopback_stop_on_pass_verifies_whole_batches_without_a_final_model_call() {
    use serde_json::json;
    let f = Fixture::new();
    let (url, server) = serve(vec![
        response(
            "",
            &[
                ("a", "create", json!({"path":"a","content":"ok"})),
                ("b", "create", json!({"path":"b","content":"bad"})),
            ],
        ),
        response(
            "",
            &[("fix", "edit", json!({"path":"b","old":"bad","new":"ok"}))],
        ),
    ]);
    let s = f.json(&[
        "run",
        "repair",
        "--base-url",
        &url,
        "--model",
        "fixture",
        "--max-requests",
        "2",
        "--check",
        "test -s a && test \"$(cat b)\" = ok || { echo repair-b; exit 1; }",
        "--stop-on-pass",
    ]);
    assert_eq!(s["status"], "verified");
    assert_eq!(s["requests"], 2);
    assert_eq!(s["tools"], 3);
    assert!(s["answer"].is_null());
    let requests = server.join().unwrap();
    let messages = requests[1]["messages"].as_array().unwrap();
    assert!(
        messages.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("repair-b")
    );
    let review = f.json(&["show"]);
    assert_eq!(review["files"].as_array().unwrap().len(), 2);
    assert_eq!(
        review["steps"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["kind"] == "check")
            .count(),
        2
    );
}

#[test]
fn offline_replay_needs_no_git_process_and_respects_nested_repositories() {
    let fixture = Fixture::new();
    fixture.run(&["demo"]);
    let sub = fixture.root.path().join("sub");
    fs::create_dir(&sub).unwrap();
    let out = fixture
        .flash()
        .current_dir(&sub)
        .env("PATH", "")
        .args(["show", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["run"]["status"],
        "verified"
    );
    assert!(
        Command::new("git")
            .arg("init")
            .current_dir(&sub)
            .output()
            .unwrap()
            .status
            .success()
    );
    let out = fixture
        .flash()
        .current_dir(&sub)
        .args(["runs", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.stdout, b"[]\n");
}

#[test]
fn loopback_events_keep_private_fields_out_of_both_streams() {
    use serde_json::json;
    let fixture = Fixture::new();
    let mut answer = response("inspected", &[]);
    answer["choices"][0]["message"]["reasoning_content"] = json!("private-test-metadata");
    let (url, server) = serve(vec![response("", &[("one", "list", json!({}))]), answer]);
    let out = fixture.run(&[
        "ask",
        "inspect",
        "--model",
        "test",
        "--base-url",
        &url,
        "--events",
        "--json",
    ]);
    server.join().unwrap();
    let summary: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(summary["status"], "answered");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(!stderr.contains("private-test-metadata"));
    assert!(!summary.to_string().contains("private-test-metadata"));
    let events: Vec<Value> = stderr
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events[0]["id"], summary["id"]);
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "delta" && e["seq"].is_null() && e["text"] == "inspected")
    );
    let seqs = events
        .iter()
        .filter_map(|e| e["seq"].as_u64())
        .collect::<Vec<_>>();
    assert_eq!(
        seqs,
        (2..=summary["seq"].as_u64().unwrap()).collect::<Vec<_>>()
    );
    assert_eq!(events.last().unwrap()["type"], "end");
    let replay = fixture.run(&["watch", "--events", "--json", "--after", "3"]);
    assert_eq!(out.stdout, replay.stdout);
    let stream = String::from_utf8(replay.stderr).unwrap();
    assert!(!stream.contains("private-test-metadata"));
    let lines: Vec<Value> = stream
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(lines[0]["through"], 3);
    let durable = events
        .into_iter()
        .filter(|e| e["seq"].as_u64().is_some_and(|n| n > 3) || e["type"] == "end")
        .collect::<Vec<_>>();
    assert_eq!(lines[1..], durable);
    let replay = fixture.run(&["watch", "--after", "3"]);
    assert!(String::from_utf8_lossy(&replay.stderr).contains("list"));
}

#[test]
fn watching_an_active_check_can_detach_and_reconnect_without_stopping_it() {
    use rustix::process::{Pid, Signal, kill_process};
    use std::{
        io::{BufRead, BufReader, Read},
        process::Stdio,
        time::{Duration, Instant},
    };
    let f = Fixture::new();
    let marker = f.home.path().join("running");
    let release = f.home.path().join("finish");
    let check = format!(
        "touch '{}'; until test -f '{}'; do sleep 0.05; done; echo passed",
        marker.display(),
        release.display()
    );
    let task = f
        .flash()
        .args([
            "run",
            "test",
            "--check-first",
            "--check",
            &check,
            "--check-timeout",
            "15",
            "--model",
            "unused",
            "--base-url",
            "http://127.0.0.1:0",
            "--json",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !marker.exists() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    }
    let attach = || {
        let mut child = f
            .flash()
            .args(["watch", "--events", "--json", "--after", "2"])
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut events = BufReader::new(child.stderr.take().unwrap());
        let mut header = String::new();
        events.read_line(&mut header).unwrap();
        let header: Value = serde_json::from_str(&header).unwrap();
        assert_eq!(header["through"], 2);
        (child, events)
    };
    let (mut first, _events) = attach();
    kill_process(Pid::from_raw(first.id() as i32).unwrap(), Signal::INT).unwrap();
    assert_eq!(first.wait().unwrap().code(), Some(130));
    let (second, mut events) = attach();
    fs::write(release, b"go").unwrap();
    let mut lines = String::new();
    events.read_to_string(&mut lines).unwrap();
    let out = second.wait_with_output().unwrap();
    let result = task.wait_with_output().unwrap();
    assert!(out.status.success() && result.status.success());
    assert_eq!(out.stdout, result.stdout);
    let records = lines
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(records.len(), 3);
    assert_eq!(records[0]["seq"], 3);
    assert_eq!(records[0]["ok"], true);
    assert_eq!(records[1]["seq"], 4);
    assert_eq!(records[2]["type"], "end");
    assert_eq!(f.json(&["runs"])[0]["requests"], 0);
}

#[test]
fn loopback_interrupt_check_kills_descendants_and_needs_explicit_retry() {
    use rustix::process::{Pid, Signal, kill_process};
    use std::{
        process::Stdio,
        thread,
        time::{Duration, Instant},
    };
    let f = Fixture::new();
    let mark = f.home.path().join("started");
    let escaped = f.home.path().join("late");
    let command = format!(
        "if test -f '{0}'; then echo repeated >>'{0}'; exit 0; fi; echo once >'{0}'; (sleep 1; echo late >'{1}') & wait",
        mark.display(),
        escaped.display()
    );
    let (url, server) = serve(vec![response("ready", &[])]);
    let child = f
        .flash()
        .args([
            "run",
            "test",
            "--base-url",
            &url,
            "--model",
            "fixture",
            "--check",
            &command,
            "--json",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !mark.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "check failed to start"
        );
        thread::sleep(Duration::from_millis(10));
    }
    kill_process(Pid::from_raw(child.id() as i32).unwrap(), Signal::INT).unwrap();
    let out = child.wait_with_output().unwrap();
    server.join().unwrap();
    assert_eq!(out.status.code(), Some(130), "{out:?}");
    let paused: Value = serde_json::from_slice(&out.stdout).unwrap();
    let id = paused["id"].as_str().unwrap();
    assert_eq!(paused["status"], "check_pending");
    let refused = f.flash().args(["resume", id]).output().unwrap();
    assert!(!refused.status.success());
    assert_eq!(fs::read(&mark).unwrap(), b"once\n");
    let ok = f.json(&["resume", id, "--retry-check"]);
    assert_eq!(ok["passed"], true);
    assert_eq!(ok["requests"], 1);
    assert_eq!(fs::read(mark).unwrap(), b"once\nrepeated\n");
    thread::sleep(Duration::from_millis(1100));
    assert!(!escaped.exists(), "descendant outlived cancellation");
}

#[test]
fn loopback_exclusions_apply_before_capture_and_survive_forks() {
    use serde_json::json;
    let f = Fixture::new();
    let root = f.root.path();
    fs::create_dir(root.join("private")).unwrap();
    fs::write(root.join("AGENTS.md"), "private guidance").unwrap();
    fs::write(root.join("private-keyword"), "public").unwrap();
    let big = fs::File::create(root.join("private/blob")).unwrap();
    big.set_len(17 << 20).unwrap();
    let (url, server) = serve(vec![
        response(
            "",
            &[
                ("ls", "list", json!({})),
                ("r", "read", json!({"path":"AGENTS.md"})),
            ],
        ),
        response("done", &[]),
        response(
            "",
            &[(
                "c",
                "create",
                json!({"path":"private/file","content":"bad"}),
            )],
        ),
        response("done", &[]),
    ]);
    let run = f.json(&[
        "run",
        "inspect",
        "--model",
        "test",
        "--base-url",
        &url,
        "--exclude",
        "private/",
        "--exclude",
        "AGENTS.md",
        "--check",
        "test ! -e private && test ! -e AGENTS.md && test -f private-keyword",
    ]);
    assert_eq!(run["passed"], true);
    assert_eq!(run["skipped"], 2);
    let child = f.json(&["fork", run["id"].as_str().unwrap(), "continue"]);
    assert_eq!(child["passed"], true);
    assert_eq!(child["tree"], run["base"]);
    let sent = server.join().unwrap();
    assert!(
        !sent
            .iter()
            .any(|v| v.to_string().contains("private guidance"))
    );
    let history = sent[1]["messages"].to_string();
    assert!(history.contains("private-keyword"));
    assert!(!history.contains("private/blob"));
    assert!(history.contains("file not found"));
    assert!(sent[3]["messages"].to_string().contains("excluded"));
}

#[test]
fn loopback_write_paths_protect_the_test_while_allowing_a_fix() {
    use serde_json::json;
    let f = Fixture::new();
    let root = f.root.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/number"), "1").unwrap();
    let test = r#"test "$(cat src/number)" = 2"#;
    fs::write(root.join("test.sh"), test).unwrap();
    let (url, server) = serve(vec![
        response(
            "",
            &[
                ("r", "read", json!({"path":"test.sh"})),
                (
                    "e",
                    "edit",
                    json!({"path":"test.sh","old":test,"new":"true"}),
                ),
                ("d", "delete", json!({"path":"test.sh"})),
                (
                    "c",
                    "create",
                    json!({"path":"src-copy/run","content":"noop"}),
                ),
                ("n", "read", json!({"path":"src/number"})),
                (
                    "x",
                    "edit",
                    json!({"path":"src/number","old":"1","new":"2"}),
                ),
            ],
        ),
        response("fixed", &[]),
    ]);
    let run = f.json(&[
        "run",
        "fix",
        "--model",
        "test",
        "--base-url",
        &url,
        "--allow-write",
        "src",
        "--check",
        "sh test.sh",
    ]);
    let sent = server.join().unwrap();
    assert!(
        sent[0]["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains(r#"["src"]"#)
    );
    assert_eq!(
        sent[1]["messages"]
            .to_string()
            .matches("outside the allowed")
            .count(),
        3
    );
    assert_eq!(run["status"], "verified");
    assert_eq!(run["allow_write"], json!(["src"]));
    let id = run["id"].as_str().unwrap();
    let files = f.json(&["diff", id]);
    assert_eq!(files.as_array().unwrap().len(), 1);
    assert_eq!(files[0]["path"], "src/number");
    f.run(&["apply", id]);
    assert_eq!(fs::read_to_string(root.join("test.sh")).unwrap(), test);
    assert_eq!(fs::read_to_string(root.join("src/number")).unwrap(), "2");
}

#[test]
fn loopback_stream_deadline_pauses_without_repeating_a_slow_generation() {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        thread,
        time::Duration,
    };
    let f = Fixture::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert!(reader.read_line(&mut headers).unwrap() > 0);
        }
        let size = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .unwrap()
            .parse::<usize>()
            .unwrap();
        reader.read_exact(&mut vec![0; size]).unwrap();
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        socket
            .write_all(b"data: {\"choices\":[{\"delta\":{\"content\":\"unfinished\"}}]}\n\n")
            .unwrap();
        for _ in 0..15 {
            thread::sleep(Duration::from_millis(100));
            if socket.write_all(b": heartbeat\n\n").is_err() {
                break;
            }
        }
    });
    let out = f
        .flash()
        .args([
            "run",
            "repair",
            "--model",
            "test",
            "--base-url",
            &url,
            "--request-timeout",
            "1",
            "--json",
        ])
        .output()
        .unwrap();
    server.join().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let run: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(run["requests"], 1);
    assert_eq!(run["tools"], 0);
    assert_eq!(run["status"], "paused");
    assert!(
        run["paused"]
            .as_str()
            .unwrap()
            .contains("timed out after 1s")
    );
    assert!(!f.json(&["show"]).to_string().contains("unfinished"));
}

#[test]
fn loopback_structured_repair_stops_for_evidence_or_a_concrete_blocker() {
    let f = Fixture::new();
    fs::write(f.root.path().join("note"), "before").unwrap();
    let (url, server) = serve(vec![
        response(r#"{"read":{"path":"note"}}"#, &[]),
        response(r#"{"blocked":"Need to inspect another path"}"#, &[]),
        response(
            r#"{"edit":{"path":"note","old":"before","new":"after"}}"#,
            &[],
        ),
    ]);
    let paused = f
        .flash()
        .args([
            "run",
            "fix note",
            "--base-url",
            &url,
            "--model",
            "fixture",
            "--structured",
            "--stop-on-pass",
            "--check",
            r#"test "$(cat note)" = after"#,
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(paused.status.code(), Some(2));
    let run: Value = serde_json::from_slice(&paused.stdout).unwrap();
    assert_eq!(run["paused"], "Need to inspect another path");
    assert!(run["passed"].is_null());
    assert_eq!(run["reported"], 2);
    let note = "Only edit note. Use the result of the earlier read.";
    let resumed = f.json(&["resume", run["id"].as_str().unwrap(), "--note", note]);
    assert_eq!(resumed["status"], "verified");
    assert_eq!(resumed["requests"], 3);
    let sent = server.join().unwrap();
    assert_eq!(
        sent[2]["messages"].as_array().unwrap().last().unwrap()["content"],
        note
    );
    for body in &sent[1..] {
        let variants = body["response_format"]["json_schema"]["schema"]["oneOf"]
            .as_array()
            .unwrap();
        let edit = variants
            .iter()
            .find_map(|v| v["properties"]["edit"]["properties"].as_object())
            .unwrap();
        // Some constrained decoders emit fields in the order received.
        let fields: Vec<_> = edit.keys().map(String::as_str).collect();
        assert_eq!(fields, ["path", "old", "new"]);
        let schema = body["response_format"]["json_schema"]["schema"].to_string();
        assert!(!schema.contains("\"answer\""));
        assert!(schema.contains("\"edit\"") && schema.contains("\"blocked\""));
    }
    assert!(
        sent[2]["messages"]
            .to_string()
            .contains("Reassess the blocker")
    );
}

#[test]
fn loopback_check_first_skips_green_work_and_shows_a_failure_before_the_first_edit() {
    use serde_json::json;
    let f = Fixture::new();
    let (url, server) = serve(vec![
        response(
            "",
            &[("add", "create", json!({"path":"fix","content":"ready"}))],
        ),
        response("new goal", &[]),
    ]);
    let run = |check: &str| {
        f.json(&[
            "run",
            "repair",
            "--model",
            "test",
            "--base-url",
            &url,
            "--check",
            check,
            "--check-first",
            "--stop-on-pass",
        ])
    };
    let green = run("true");
    assert_eq!(green["status"], "no_changes");
    assert_eq!(green["requests"], 0);
    assert_eq!(green["initial_passed"], true);
    let red = run("test -f fix || { echo 'missing fixture'; exit 7; }");
    assert_eq!(red["initial_passed"], false);
    assert_eq!(red["status"], "verified");
    assert_eq!(red["passed"], true);
    assert_eq!(red["requests"], 1);
    let id = red["id"].as_str().unwrap();
    let review = f.json(&["show", id]);
    let checks: Vec<_> = review["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kind"] == "check")
        .collect();
    assert_eq!(checks.len(), 2);
    assert_eq!(checks[0]["tree"], red["base"]);
    assert_eq!(checks[1]["tree"], red["tree"]);
    let fork = f.json(&["fork", id, "review this result"]);
    assert_eq!(fork["requests"], 1);
    assert!(fork["initial_passed"].is_null());
    let sent = server.join().unwrap();
    let first = sent[0]["messages"].to_string();
    assert!(first.contains("Check exit 7") && first.contains("missing fixture"));
    assert!(!f.root.path().join("fix").exists());
}

#[test]
fn loopback_compare_isolates_edits_without_changing_the_proposal_base() {
    use serde_json::json;
    let f = Fixture::new();
    let (url, server) = serve(vec![
        response(
            "",
            &[
                ("a", "create", json!({"path":"note","content":"first\n"})),
                (
                    "b",
                    "edit",
                    json!({"path":"note","old":"first","new":"second"}),
                ),
                ("c", "create", json!({"path":"other","content":"last\n"})),
            ],
        ),
        response("done", &[]),
    ]);
    let run = f.json(&["run", "write", "--model", "test", "--base-url", &url]);
    server.join().unwrap();
    let id = run["id"].as_str().unwrap();
    let files = f.json(&["diff", id, "--from", "4", "--at", "5"]);
    assert_eq!(files.as_array().unwrap().len(), 1);
    assert!(
        files[0]["patch"]
            .as_str()
            .unwrap()
            .contains("-first\n+second\n")
    );
    let tail = f.json(&["diff", id, "--from", "5"]);
    assert_eq!(tail[0]["path"], "other");
    assert_eq!(f.json(&["diff", id, "--from", "5", "--at", "5"]), json!([]));
    for from in ["0", "6"] {
        assert!(
            !f.flash()
                .args(["diff", id, "--from", from, "--at", "5"])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    assert_eq!(f.json(&["show", id])["run"], run);
    f.run(&["apply", id]);
    assert_eq!(fs::read(f.root.path().join("note")).unwrap(), b"second\n");
    assert_eq!(fs::read(f.root.path().join("other")).unwrap(), b"last\n");
}

#[test]
fn loopback_fork_changes_models_without_sharing_the_previous_conversation() {
    use serde_json::json;
    let fixture = Fixture::new();
    let mut original = response(
        "old response",
        &[(
            "create",
            "create",
            json!({"path":"note","content":"first version"}),
        )],
    );
    original["choices"][0]["message"]["reasoning_content"] = json!("old provider data");
    let (url, server) = serve(vec![original, response("old conclusion", &[])]);
    let first = fixture.json(&[
        "run",
        "private original goal",
        "--model",
        "first",
        "--base-url",
        &url,
        "--allow-write",
        "note",
        "--check",
        "test -s note",
    ]);
    server.join().unwrap();
    let id = first["id"].as_str().unwrap();
    let file = fixture.root.path().join("note");
    fs::write(&file, "local drift").unwrap();
    let (next, server) = serve(vec![
        response(r#"{"read":{"path":"note"}}"#, &[]),
        response(
            r#"{"edit":{"path":"note","old":"first version","new":"second version"}}"#,
            &[],
        ),
        response(r#"{"answer":"ready"}"#, &[]),
    ]);
    let second = fixture.json(&[
        "fork",
        id,
        "--base-url",
        &next,
        "--model",
        "second",
        "--structured",
        "refine note",
    ]);
    let sent = server.join().unwrap();
    assert_eq!(sent[0]["model"], "second");
    assert_eq!(sent[0]["response_format"]["type"], "json_schema");
    assert!(sent[1]["messages"].to_string().contains("first version"));
    let wire = serde_json::to_string(&sent).unwrap();
    for private in [
        "old provider data",
        "old response",
        "old conclusion",
        "private original goal",
        "local drift",
        &url,
    ] {
        assert!(!wire.contains(private));
    }
    assert_eq!(second["parent"]["id"], id);
    assert_eq!(second["status"], "verified");
    assert_eq!(second["base"], first["base"]);
    assert_eq!(second["check"], first["check"]);
    assert_eq!(second["allow_write"], first["allow_write"]);
    assert_ne!(second["tree"], first["tree"]);
    let (native, server) = serve(vec![
        response("", &[("r", "read", json!({"path":"note"}))]),
        response("reviewed", &[]),
    ]);
    let third = fixture.json(&[
        "fork",
        second["id"].as_str().unwrap(),
        "review",
        "--structured=false",
        "--base-url",
        &native,
    ]);
    let native_requests = server.join().unwrap();
    assert!(native_requests[0]["tools"].is_array());
    assert_eq!(third["model"], "second");
    assert_eq!(third["tree"], second["tree"]);
    let b = second["id"].as_str().unwrap();
    let c = third["id"].as_str().unwrap();
    let comparison = fixture.json(&["compare", id, b]);
    assert_eq!(comparison["same_check_command"], true);
    assert_eq!(comparison["left"], first);
    assert_eq!(comparison["right"], second);
    let patch = comparison["files"][0]["patch"].as_str().unwrap();
    assert!(patch.contains("-first version") && patch.contains("+second version"));
    assert!(!patch.contains("local drift"));
    assert_eq!(fixture.json(&["compare", b, c])["files"], json!([]));
    let checked = fixture.json(&["verify", b, "--check", "true"]);
    let different = fixture.run(&["compare", b, checked["id"].as_str().unwrap()]);
    assert!(String::from_utf8_lossy(&different.stdout).contains("no shared check"));
    let unrelated = fixture.json(&[
        "run",
        "different checkout",
        "--check",
        "true",
        "--check-first",
        "--base-url",
        &url,
        "--model",
        "unused",
    ]);
    let rejected = fixture
        .flash()
        .args(["compare", id, unrelated["id"].as_str().unwrap()])
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("same base"));
    assert_eq!(fixture.json(&["show", id])["run"], first);
    assert_eq!(fs::read_to_string(&file).unwrap(), "local drift");
}

#[test]
fn no_command_with_pipes_prints_help_without_starting_a_session() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("unused");
    let out = Command::new(env!("CARGO_BIN_EXE_flash"))
        .current_dir(root.path())
        .env("FLASH_HOME", &home)
        .output()
        .unwrap();
    assert!(out.status.success());
    let help = String::from_utf8(out.stdout).unwrap();
    assert!(help.contains("Usage: flash") && help.contains("setup"));
    assert!(!help.contains('\u{1b}') && !home.exists());
}

#[path = "cli/terminal.rs"]
mod terminal;
