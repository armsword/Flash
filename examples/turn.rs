//! Measure the cost of a complete headless turn without model computation.
//! The two CLIs get separate, temporary state and the same loopback reply.
use anyhow::{Context, Result, ensure};
use axum::{Router, body::Bytes, extract::State, http::StatusCode, routing::post};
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
const MODEL: &str = "test-model";
const REPLY: &str = concat!(
    "data: {\"id\":\"t\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"test-model\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"OK\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"t\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"test-model\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":1,\"total_tokens\":11}}\n\n",
    "data: [DONE]\n\n",
);

async fn reply(
    State(tx): State<Sender<(Instant, usize)>>,
    body: Bytes,
) -> Result<([(&'static str, &'static str); 1], &'static str), StatusCode> {
    let input: Value = serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    if input["messages"].to_string().contains(TASK) {
        let _ = tx.send((Instant::now(), body.len()));
    }
    Ok(([("content-type", "text/event-stream")], REPLY))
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
        fs::write(repo.join("lib.rs"), "pub fn value() -> i32 { 42 }\n")?;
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

    fn turn(&self, maka: bool) -> Result<()> {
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
            cmd
        };
        let out = cmd.arg(TASK).output()?;
        ensure!(
            out.status.success() && out.stdout == b"OK\n",
            "maka={maka}: {out:?}"
        );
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
    let mut args = env::args_os().skip(1);
    let flash = fs::canonicalize(args.next().context("pass Flash and Maka executables")?)?;
    let maka = fs::canonicalize(args.next().context("pass a Maka executable")?)?;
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
                fixture.turn(index == 1)?;
                let total = start.elapsed().as_micros();
                let (arrival, bytes) = rx.try_recv().context("missing fixture request")?;
                ensure!(
                    arrival >= start && rx.try_recv().is_err(),
                    "expected one task request"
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
