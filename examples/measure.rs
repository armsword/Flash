//! Small, reproducible, local measurements. No credentials, provider calls
//! or access to existing agent sessions. See docs/measurements.md.
use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::Instant,
};

fn sample(home: &Path, exe: &Path, args: &[&str]) -> Result<u128> {
    let mut cmd = Command::new(exe);
    cmd.env_clear()
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("FLASH_HOME", home.join("state"))
        .env(
            "RUSTUP_HOME",
            env::var_os("RUSTUP_HOME")
                .map(Into::into)
                .unwrap_or_else(|| Path::new(&env::var_os("HOME").unwrap()).join(".rustup")),
        )
        .env("LC_ALL", "C")
        .current_dir(home.join("repo"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .args(args);
    let now = Instant::now();
    let output = cmd.output()?;
    let elapsed = now.elapsed().as_micros();
    ensure!(
        output.status.success(),
        "{} {args:?}: {}",
        exe.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(elapsed)
}

fn bench(home: &Path, bins: &[&Path], args: &[&str]) -> Result<()> {
    const N: usize = 51;
    let mut samples = vec![vec![]; bins.len()];
    for i in 0..N + 5 {
        for j in 0..bins.len() {
            let index = (j + i) % bins.len();
            let us = sample(home, bins[index], args)?;
            if i >= 5 {
                samples[index].push(us);
            }
        }
    }
    for (exe, mut samples) in bins.iter().zip(samples) {
        samples.sort_unstable();
        println!(
            "{:<10} {:<15} {:>8} {:>8}",
            exe.file_name().unwrap().to_string_lossy(),
            args.join(" "),
            samples[N / 2],
            samples[48]
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let flash = fs::canonicalize(
        args.next()
            .context("pass the path to the release binary, optionally followed by a Maka binary")?,
    )?;
    let maka = args.next().map(fs::canonicalize).transpose()?;
    let mut bins = vec![flash.as_path()];
    if let Some(ref path) = maka {
        bins.push(path);
    }
    let temp = tempfile::tempdir()?;
    let home = temp.path();
    let repo = home.join("repo");
    fs::create_dir(&repo)?;
    ensure!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()?
            .success(),
        "git init failed"
    );
    for bin in &bins {
        println!("{}  {} bytes", bin.display(), fs::metadata(bin)?.len());
    }
    println!("program    command           p50 us   p95 us");
    bench(home, &bins, &["--version"])?;
    bench(home, &bins, &["run", "--help"])?;
    let us = sample(home, &flash, &["demo", "--json"])?;
    println!("flash demo with two Rust test builds: {us} us");
    std::io::stdout().flush()?;
    bench(home, &[&flash], &["show", "--json"])?;
    bench(home, &[&flash], &["diff"])?;
    Ok(())
}
