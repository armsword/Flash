//! Measure the cost of a complete headless turn without model computation.
//! The two CLIs get separate, temporary state and a scripted loopback service.
use anyhow::{Context, Result, ensure};
use axum::{Router, body::Bytes, extract::State, http::StatusCode, routing::post};
use clap::Parser;
use serde_json::{Value, json};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{Sender, channel},
    time::Instant,
};

const TASK: &str = "Reply with exactly OK. Use no tools.";
const EDIT: &str = "Read lib.rs, change the function to return 43, and reply with exactly OK.";
const SOURCE: &str = "pub fn value() -> i32 { 42 }\n";
const MODEL: &str = "test-model";
const REPLY: &str = concat!(
    "data: {\"id\":\"t\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"test-model\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"OK\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"t\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"test-model\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":1,\"total_tokens\":11}}\n\n",
    "data: [DONE]\n\n",
);

#[derive(Parser)]
struct Options {
    flash: PathBuf,
    maka: PathBuf,
    /// Read and change a real file. Include Flash's separate apply command.
    #[arg(long)]
    edit: bool,
}

// Emit the same action through each CLI's advertised tool protocol.
fn action(native: bool, operation: &str, args: Value, code: &str) -> String {
    let (name, args) = if native {
        (operation, args)
    } else {
        ("exec", json!({"code":code}))
    };
    let call = json!({
        "index":0, "id":format!("call_{operation}"), "type":"function",
        "function":{"name":name,"arguments":args.to_string()}
    });
    let frame = json!({
        "id":"t", "object":"chat.completion.chunk", "created":1, "model":MODEL,
        "choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[call]},"finish_reason":"tool_calls"}]
    });
    format!("data: {frame}\n\ndata: [DONE]\n\n")
}

fn edit_reply(input: &Value) -> Result<String, StatusCode> {
    let results = input["messages"]
        .as_array()
        .ok_or(StatusCode::BAD_REQUEST)?
        .iter()
        .filter(|m| m["role"] == "tool")
        .collect::<Vec<_>>();
    let native = input["tools"]
        .as_array()
        .ok_or(StatusCode::BAD_REQUEST)?
        .iter()
        .any(|tool| tool["function"]["name"] == "read");
    match results.as_slice() {
        [] => Ok(action(
            native,
            "read",
            json!({"path":"lib.rs"}),
            r#"text((await tools.Read({path:"lib.rs"})).value.content)"#,
        )),
        [read] if read["content"].to_string().contains(SOURCE.trim()) => Ok(action(
            native,
            "edit",
            json!({"path":"lib.rs","old":"42","new":"43"}),
            r#"text(await tools.Edit({path:"lib.rs",old_string:"42",new_string:"43"}))"#,
        )),
        [_, _] => Ok(REPLY.into()),
        _ => Err(StatusCode::UNPROCESSABLE_ENTITY),
    }
}

async fn reply(
    State(tx): State<Sender<(Instant, usize)>>,
    body: Bytes,
) -> Result<([(&'static str, &'static str); 1], String), StatusCode> {
    let arrival = Instant::now();
    let input: Value = serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let messages = input["messages"].to_string();
    let edit = messages.contains(EDIT);
    if edit || messages.contains(TASK) {
        let _ = tx.send((arrival, body.len()));
    }
    let response = if edit {
        edit_reply(&input)?
    } else {
        REPLY.into()
    };
    Ok(([("content-type", "text/event-stream")], response))
}

struct Fixture {
    root: PathBuf,
    flash: PathBuf,
    maka: PathBuf,
    url: String,
}

impl Fixture {
    fn command(&self, bin: &Path) -> Command {
        let mut cmd = Command::new(bin);
        let home = self.root.join("home");
        cmd.env_clear()
            .current_dir(self.root.join("repo"))
            .env("PATH", env::var_os("PATH").unwrap_or_default())
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("TMPDIR", self.root.join("tmp"))
            .env("LC_ALL", "C")
            .stdin(Stdio::null());
        cmd
    }

    fn init(&self) -> Result<()> {
        for dir in ["repo", "tmp", "home"] {
            fs::create_dir(self.root.join(dir))?;
        }
        let repo = self.root.join("repo");
        ensure!(
            self.command(Path::new("git"))
                .args(["init", "-q"])
                .status()?
                .success(),
            "git init failed"
        );
        fs::write(repo.join("lib.rs"), SOURCE)?;
        let config = json!({
            "chatDefaults":{"sandboxMode":"workspace-write"},
            "projectDirectoryRoots":[{"label":"Fixture","path":repo}],
            "connections":[{
                "name":"Local fixture","slug":"fixture","enabled":true,"provider":"openai-compatible",
                "configuration":{"baseUrl":self.url}, "enabledModelIds":[MODEL], "apiKey":"test-only"
            }],
            "defaultTarget":{"slug":"fixture","modelId":MODEL}
        });
        let mut child = self
            .command(&self.maka)
            .args(["host", "init", "--settings-stdin", "--root"])
            .arg(self.root.join("maka"))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&config)?)?;
        ensure!(child.wait()?.success(), "Maka initialization failed");
        Ok(())
    }

    fn turn(&self, maka: bool, edit: bool) -> Result<()> {
        let mut cmd = if maka {
            let mut cmd = self.command(&self.maka);
            cmd.args(["run", "--root"])
                .arg(self.root.join("maka"))
                .arg("--workspace")
                .arg(self.root.join("repo"));
            cmd
        } else {
            let mut cmd = self.command(&self.flash);
            cmd.args(["run", "--model", MODEL, "--base-url", &self.url]);
            if edit {
                cmd.arg("--events");
            }
            cmd
        };
        let out = cmd.arg(if edit { EDIT } else { TASK }).output()?;
        ensure!(
            out.status.success() && out.stdout == b"OK\n",
            "maka={maka}: {out:?}"
        );
        if edit && !maka {
            let start: Value =
                serde_json::from_slice(out.stderr.split(|&b| b == b'\n').next().unwrap())?;
            let id = start["id"].as_str().context("missing Flash run ID")?;
            let out = self.command(&self.flash).args(["apply", id]).output()?;
            ensure!(out.status.success(), "apply failed: {out:?}");
        }
        Ok(())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self
            .command(&self.maka)
            .args(["host", "retire", "--root"])
            .arg(self.root.join("maka"))
            .output();
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Options::parse();
    let flash = fs::canonicalize(args.flash)?;
    let maka = fs::canonicalize(args.maka)?;
    let tmp = tempfile::Builder::new()
        .prefix("turn-")
        .tempdir_in("/tmp")?;
    let (tx, rx) = channel();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let app = Router::new()
        .route("/v1/chat/completions", post(reply))
        .with_state(tx);
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let fixture = Fixture {
        root: tmp.path().canonicalize()?,
        flash,
        maka,
        url,
    };
    let result = tokio::task::spawn_blocking(move || -> Result<()> {
        fixture.init()?;
        let mut samples = [[vec![], vec![], vec![]], [vec![], vec![], vec![]]];
        for round in 0..13 {
            for offset in 0..2 {
                let index = (round + offset) % 2;
                let start = Instant::now();
                fixture.turn(index == 1, args.edit)?;
                let total = start.elapsed().as_micros();
                let (arrival, mut bytes) = rx.try_recv().context("missing fixture request")?;
                if args.edit {
                    bytes += rx.try_recv().context("missing read result")?.1;
                    bytes += rx.try_recv().context("missing edit result")?.1;
                    let file = fixture.root.join("repo/lib.rs");
                    ensure!(
                        fs::read_to_string(&file)? == SOURCE.replace("42", "43"),
                        "wrong checkout contents"
                    );
                    fs::write(file, SOURCE)?;
                }
                ensure!(
                    arrival >= start && rx.try_recv().is_err(),
                    "unexpected task request"
                );
                if round >= 2 {
                    samples[index][0].push((arrival - start).as_micros());
                    samples[index][1].push(total);
                    samples[index][2].push(bytes as u128);
                }
            }
        }
        println!("median      to_request_us   complete_us    body_bytes");
        for (name, row) in ["Flash", "Maka"].iter().zip(samples) {
            let [request, total, bytes] = row.map(|mut v| {
                v.sort_unstable();
                v[v.len() / 2]
            });
            println!("{name:10} {request:14} {total:13} {bytes:13}");
        }
        Ok(())
    })
    .await?;
    server.abort();
    result
}
