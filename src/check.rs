//! Execute an operator-selected check on a disposable copy of a single tree.
//! This isolates ordinary build writes, not hostile programs or network access.
use crate::workspace::{Store, Tree};
use anyhow::{Context, Result, ensure};
use rustix::process::{Pid, Signal, kill_process_group};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    env, fs,
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, process::Command};

const EDGE: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Check {
    pub code: Option<i32>,
    pub timed_out: bool,
    pub elapsed_ms: u64,
    pub output: String,
    pub output_bytes: u64,
}

impl Check {
    pub fn passed(&self) -> bool {
        self.code == Some(0) && !self.timed_out
    }
}

#[derive(Default)]
struct Output {
    total: u64,
    head: Vec<u8>,
    tail: VecDeque<u8>,
}

impl Output {
    fn push(&mut self, data: &[u8]) {
        self.total += data.len() as u64;
        let first = data.len().min(EDGE - self.head.len());
        self.head.extend_from_slice(&data[..first]);
        self.tail.extend(&data[first..]);
        self.tail.drain(..self.tail.len().saturating_sub(EDGE));
    }

    fn text(mut self) -> String {
        let omitted = self.total - (self.head.len() + self.tail.len()) as u64;
        if omitted > 0 {
            self.head
                .extend_from_slice(format!("\n… {omitted} bytes omitted …\n").as_bytes());
        }
        self.head.extend(self.tail);
        String::from_utf8_lossy(&self.head).into_owned()
    }
}

// Cancelling the future must also stop descendants holding the pipes open.
struct Group(Pid);

impl Drop for Group {
    fn drop(&mut self) {
        // A fork in progress can join the process group after a signal was
        // delivered on macOS. Keep the leader unreaped while sweeping again.
        // In the normal path the group is already gone, so no delay applies.
        if kill_process_group(self.0, Signal::KILL).is_ok() {
            for delay_ms in [1, 4] {
                std::thread::sleep(Duration::from_millis(delay_ms));
                if kill_process_group(self.0, Signal::KILL).is_err() {
                    break;
                }
            }
        }
    }
}

pub async fn run(store: &Store, tree: &Tree, command: &str, limit: Duration) -> Result<Check> {
    ensure!(!command.trim().is_empty(), "empty check command");
    let temp = tempfile::Builder::new().prefix("flash-check-").tempdir()?;
    let repo = temp.path().join("repo");
    let home = temp.path().join("home");
    let tmp = temp.path().join("tmp");
    fs::create_dir(&home)?;
    fs::create_dir(&tmp)?;
    store.materialize(&repo, tree)?;
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg(command)
        .current_dir(&repo)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("TMPDIR", tmp)
        .env("CI", "true")
        .env("NO_COLOR", "1")
        .env("LANG", "C");
    // rustup proxies need the toolchain location when HOME is disposable.
    let toolchains = env::var_os("RUSTUP_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".rustup")));
    if let Some(path) = toolchains.filter(|p| p.is_absolute() && p.is_dir()) {
        cmd.env("RUSTUP_HOME", path);
    }
    let start = Instant::now();
    let mut child = cmd.spawn().context("start check")?;
    let group = Group(
        Pid::from_raw(child.id().context("missing check pid")? as i32)
            .context("invalid check pid")?,
    );
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let mut output = Output::default();
    let collect = async {
        let mut out = [0; 8192];
        let mut err = [0; 8192];
        let (mut eof_out, mut eof_err) = (false, false);
        while !eof_out || !eof_err {
            tokio::select! {
                n=stdout.read(&mut out), if !eof_out => {let n=n?;eof_out=n==0;output.push(&out[..n]);}
                n=stderr.read(&mut err), if !eof_err => {let n=n?;eof_err=n==0;output.push(&err[..n]);}
            }
        }
        child.wait().await
    };
    let status = tokio::time::timeout(limit, collect).await;
    drop(group);
    let (code, timed_out) = match status {
        Ok(status) => (status?.code(), false),
        Err(_) => {
            child.wait().await?;
            (None, true)
        }
    };
    Ok(Check {
        code,
        timed_out,
        elapsed_ms: start.elapsed().as_millis() as u64,
        output_bytes: output.total,
        output: output.text(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn check_writes_are_discarded_and_secrets_are_not_inherited() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store(tmp.path().into());
        let file = store.entry(b"before", 0o644)?;
        let tree = Tree::from([("a".into(), file.clone())]);
        let result=run(&store,&tree,
            r#"test -z "$CARGO_HOME" && test "$(cat a)" = before && echo after >a && echo yes >&2 && exit 7"#,
            Duration::from_secs(5)).await?;
        assert_eq!(result.code, Some(7));
        assert!(!result.passed());
        assert_eq!(result.output, "yes\n");
        assert_eq!(store.get(&file.id)?, b"before");
        let result = run(
            &store,
            &tree,
            "test \"$(cat a)\" = before",
            Duration::from_secs(5),
        )
        .await?;
        assert!(result.passed());
        Ok(())
    }

    #[tokio::test]
    async fn deadline_applies_to_descendant_pipes() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store(tmp.path().into());
        let result = run(
            &store,
            &Tree::new(),
            "echo hello; sleep 10 & wait",
            Duration::from_millis(150),
        )
        .await?;
        assert!(result.timed_out && result.elapsed_ms < 3000);
        assert_eq!(result.output, "hello\n");
        Ok(())
    }

    #[tokio::test]
    async fn cancellation_while_a_shell_is_starting_workers() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store(tmp.path().into());
        let tree = Tree::new();
        let escaped = tmp.path().join("late");
        // Vary cancellation across the shell's fork window.
        for i in 0..24 {
            let mark = tmp.path().join(format!("started-{i}"));
            let command = format!(
                "echo ready >'{}'; for x in 1 2 3 4 5 6; do (sleep 0.3; echo late >'{}') & done; wait",
                mark.display(),
                escaped.display()
            );
            tokio::select! {
                result = run(&store, &tree, &command, Duration::from_secs(3)) => {
                    anyhow::bail!("check ended before cancellation: {result:?}")
                }
                _ = async {
                    while !mark.exists() {
                        tokio::task::yield_now().await;
                    }
                    std::thread::sleep(Duration::from_micros(90 * i));
                } => {}
            }
        }
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(!escaped.exists(), "a worker survived cancellation");
        Ok(())
    }

    #[test]
    fn retention_keeps_both_ends() {
        let mut output = Output::default();
        output.push(b"start");
        output.push(&vec![b'a'; 2 * EDGE]);
        output.push(b"end");
        let text = output.text();
        assert!(
            text.starts_with("start") && text.ends_with("end") && text.contains("8 bytes omitted")
        );
    }
}
