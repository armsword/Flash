//! Measure a complete snapshot and an empty check. The second invocation
//! reuses the first one's store. Neither invocation should contact a model.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{env, fs, path::Path, process::Command, time::Instant};

fn fixture(repo: &Path) -> Result<()> {
    fs::create_dir(repo)?;
    ensure!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(repo)
            .status()?
            .success(),
        "git init failed"
    );
    let body = (0..60)
        .map(|n| format!("    ret += args[{n}];"))
        .collect::<Vec<_>>()
        .join("\n");
    for i in 0..2000 {
        let group = repo.join(format!("group_{}", i / 100));
        if i % 100 == 0 {
            fs::create_dir(&group)?;
        }
        fs::write(
            group.join(format!("item_{i}.rs")),
            format!(
                "pub fn item_{i}(args: [i32; 60]) -> i32 {{\n    let mut ret = {i};\n{body}\n    ret\n}}\n"
            ),
        )?;
    }
    Ok(())
}

fn sample(exe: &Path, repo: &Path, state: &Path) -> Result<(String, u128)> {
    let mut cmd = Command::new(exe);
    cmd.env_clear()
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .env("HOME", state.parent().unwrap())
        .env("FLASH_HOME", state)
        .current_dir(repo)
        .args([
            "run",
            "--model",
            "unused",
            "--base-url",
            "http://127.0.0.1:0",
            "--check-first",
            "--check",
            "true",
            "--json",
            "Capture and check.",
        ]);
    let start = Instant::now();
    let output = cmd.output()?;
    let ms = start.elapsed().as_millis();
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run: Value = serde_json::from_slice(&output.stdout)?;
    ensure!(
        run["passed"] == true && run["requests"] == 0 && run["status"] == "no_changes",
        "unexpected outcome"
    );
    Ok((run["tree"].as_str().context("missing tree")?.to_owned(), ms))
}

fn main() -> Result<()> {
    let bins = env::args_os()
        .skip(1)
        .map(fs::canonicalize)
        .collect::<std::io::Result<Vec<_>>>()?;
    ensure!(!bins.is_empty(), "pass one or more release binaries");
    let temp = tempfile::tempdir()?;
    let repo = temp.path().join("repo");
    fixture(&repo)?;
    let mut expected = None;
    let mut results = vec![[Vec::new(), Vec::new()]; bins.len()];
    for round in 0..3 {
        for i in 0..bins.len() {
            let index = (round + i) % bins.len();
            let home = tempfile::tempdir_in(temp.path())?;
            for samples in &mut results[index] {
                let (tree, ms) = sample(&bins[index], &repo, &home.path().join("state"))?;
                ensure!(
                    *expected.get_or_insert_with(|| tree.clone()) == tree,
                    "tree changed"
                );
                samples.push(ms);
            }
        }
    }
    println!("Tree {}", expected.unwrap());
    for (exe, [mut fresh, mut reused]) in bins.iter().zip(results) {
        fresh.sort_unstable();
        reused.sort_unstable();
        println!(
            "{}  median ms  fresh {}  reused {}  ({fresh:?} / {reused:?})",
            exe.display(),
            fresh[1],
            reused[1]
        );
    }
    Ok(())
}
