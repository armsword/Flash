//! Only the official local app-server handles tokens and the login callback.
//! Its stdout is a protocol stream. Never forward raw frames to a UI or log.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    env, fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    time::timeout,
};

pub(super) fn executable() -> Option<PathBuf> {
    let mut paths = Vec::new();
    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        paths.push(home.join(".local/bin/codex"));
        paths.push(home.join(".cargo/bin/codex"));
    }
    paths.extend([
        PathBuf::from("/opt/homebrew/bin/codex"),
        PathBuf::from("/usr/local/bin/codex"),
        PathBuf::from("/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex"),
        PathBuf::from("/Applications/Codex.app/Contents/Resources/codex"),
    ]);
    paths.extend(
        env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute())
            .map(|p| p.join("codex")),
    );
    paths.into_iter().find(|p| {
        p.metadata()
            .is_ok_and(|s| s.is_file() && s.permissions().mode() & 0o111 != 0)
    })
}

pub(super) struct Rpc {
    _child: Child,
    pub cwd: TempDir,
    reader: BufReader<ChildStdout>,
    input: ChildStdin,
    frame: Vec<u8>,
    queued: VecDeque<Value>,
    seq: u64,
}

impl Rpc {
    pub async fn open(path: &Path, home: &Path) -> Result<Self> {
        ensure!(home.is_absolute(), "Flash 状态目录需要绝对路径");
        let state = home.join("openai");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&state)?;
        let stat = fs::symlink_metadata(&state)?;
        ensure!(
            stat.is_dir() && stat.permissions().mode() & 0o077 == 0,
            "请检查 OpenAI 登录目录权限，需要 0700"
        );
        let state = state.canonicalize()?;
        let cwd = tempfile::tempdir()?;
        let mut cmd = Command::new(path);
        cmd.current_dir(cwd.path())
            .env_clear()
            .env("CODEX_HOME", &state)
            .args(["app-server", "--listen", "stdio://"])
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for key in [
            "HOME",
            "USER",
            "LOGNAME",
            "PATH",
            "TMPDIR",
            "LANG",
            "LC_ALL",
            "SSL_CERT_FILE",
            "SSL_CERT_DIR",
            "HTTPS_PROXY",
            "NO_PROXY",
        ] {
            if let Some(value) = env::var_os(key) {
                cmd.env(key, value);
            }
        }
        for option in [
            "cli_auth_credentials_store=\"file\"",
            "analytics.enabled=false",
            "features.shell_tool=false",
            "features.unified_exec=false",
            "features.shell_snapshot=false",
            "features.multi_agent=false",
            "features.multi_agent_v2=false",
            "features.hooks=false",
            "features.goals=false",
            "features.view_image=false",
            "features.image_generation=false",
            "features.apps=false",
            "features.plugins=false",
            "features.memories=false",
            "web_search=\"disabled\"",
        ] {
            cmd.args(["-c", option]);
        }
        let mut child = cmd.spawn().context("无法启动官方 Codex CLI")?;
        let mut rpc = Self {
            input: child.stdin.take().context("Codex 输入不可用")?,
            reader: BufReader::new(child.stdout.take().context("Codex 输出不可用")?),
            _child: child,
            cwd,
            frame: vec![],
            queued: VecDeque::new(),
            seq: 0,
        };
        let started = rpc.call("initialize",json!({
            "clientInfo":{"name":"flash","title":"Flash","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":false}
        })).await?;
        if let Some(reported) = started["codexHome"].as_str() {
            ensure!(
                Path::new(reported).canonicalize()? == state,
                "Codex 未使用 Flash 的独立账号目录"
            );
        }
        rpc.write(json!({"method":"initialized","params":{}}))
            .await?;
        Ok(rpc)
    }

    async fn write(&mut self, frame: Value) -> Result<()> {
        let mut data = serde_json::to_vec(&frame)?;
        data.push(b'\n');
        self.input
            .write_all(&data)
            .await
            .context("Codex 连接中断")?;
        Ok(())
    }

    // Keep partially read bytes across cancellation of a login wait.
    async fn read(&mut self) -> Result<Value> {
        loop {
            let buf = self.reader.fill_buf().await?;
            ensure!(!buf.is_empty(), "Codex 已停止。请检查 CLI 版本与登录状态");
            let newline = buf.iter().position(|b| *b == b'\n');
            let n = newline.unwrap_or(buf.len());
            ensure!(self.frame.len() + n <= 8 * 1024 * 1024, "Codex 消息过大");
            self.frame.extend_from_slice(&buf[..n]);
            self.reader.consume(n + usize::from(newline.is_some()));
            if newline.is_some() {
                let frame = serde_json::from_slice(&self.frame).context("Codex 返回无效消息")?;
                self.frame.clear();
                return Ok(frame);
            }
        }
    }

    async fn receive(&mut self) -> Result<Value> {
        loop {
            let message = self.read().await?;
            if message.get("method").is_some() && message.get("id").is_some() {
                // Flash provides no server-side filesystem, approval or token APIs.
                self.write(json!({"id":message["id"],"error":{"code":-32601,"message":"Unsupported client request"}})).await?;
                continue;
            }
            return Ok(message);
        }
    }

    pub async fn event(&mut self) -> Result<Value> {
        match self.queued.pop_front() {
            Some(pending) => Ok(pending),
            None => self.receive().await,
        }
    }

    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.seq += 1;
        let id = self.seq;
        timeout(Duration::from_secs(35), async {
            self.write(json!({"id":id, "method":method, "params":params}))
                .await?;
            loop {
                let msg = self.receive().await?;
                if msg["id"] == id {
                    if let Some(err) = msg.get("error") {
                        let code = err["code"].as_i64().unwrap_or_default();
                        bail!("Codex 请求 {method} 失败（{code}）。请检查登录状态和 CLI 版本");
                    }
                    return msg.get("result").cloned().context("缺少 Codex 结果");
                }
                if msg.get("method").is_some() {
                    ensure!(self.queued.len() < 1024, "收到过多 Codex 通知");
                    self.queued.push_back(msg);
                }
            }
        })
        .await
        .context("Codex 服务响应超时")?
    }
}
