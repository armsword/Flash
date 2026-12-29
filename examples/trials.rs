//! Run a small repair suite against a configured model. Only the visible
//! check is available during generation. Keep each run for offline review.
use anyhow::{Context, Result, ensure};
use clap::Parser;
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

#[derive(Parser)]
#[command(about = "Evaluate Rust repairs with real model calls and local checks")]
struct Options {
    /// Flash executable
    bin: PathBuf,
    /// New directory for evidence, outside the checkout
    output: PathBuf,
    /// Send the initial failure to the model
    #[arg(long)]
    check_first: bool,
}

struct Trial {
    name: &'static str,
    task: &'static str,
    source: &'static str,
    visible: &'static str,
    held_out: &'static str,
}

const TRIALS: &[Trial] = &[
    Trial {
        name: "stock",
        task: "Return the remaining stock after sales. If sales exceed stock, return zero.",
        source: "pub fn remaining(stock: u32, sold: u32) -> u32 {\n    stock - sold\n}\n",
        visible: "assert_eq!(remaining(3, 5), 0);",
        held_out: "assert_eq!(remaining(10, 4), 6); assert_eq!(remaining(0, u32::MAX), 0); assert_eq!(remaining(u32::MAX, 0), u32::MAX);",
    },
    Trial {
        name: "unicode",
        task: "Return the first Unicode scalar in the input, or None on empty input.",
        source: "pub fn first(s: &str) -> Option<char> {\n    s.chars().last()\n}\n",
        visible: r#"assert_eq!(first("ab"), Some('a'));"#,
        held_out: r#"assert_eq!(first(""), None); assert_eq!(first("中a"), Some('中')); assert_eq!(first("💡b"), Some('💡'));"#,
    },
    Trial {
        name: "pages",
        task: "Return the number of pages required for all items. Page size is nonzero. Handle every usize input without overflow.",
        source: "pub fn pages(items: usize, size: usize) -> usize {\n    items / size\n}\n",
        visible: "assert_eq!(pages(21, 10), 3);",
        held_out: "assert_eq!(pages(0, 3), 0); assert_eq!(pages(12, 3), 4); assert_eq!(pages(usize::MAX, 2), usize::MAX / 2 + 1);",
    },
];

fn suite(assertions: &str) -> String {
    format!(
        "#[path=\"src/lib.rs\"] mod lib;\nuse lib::*;\n#[test] fn contract() {{ {assertions} }}\n"
    )
}

const CHECK: &str = r#"rustc --test contract.rs -o "$TMPDIR/contract" && "$TMPDIR/contract""#;

fn trial(bin: &Path, output: &Path, case: &Trial, check_first: bool) -> Result<bool> {
    let repo = output.join(case.name);
    fs::create_dir_all(repo.join("src"))?;
    ensure!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()?
            .success(),
        "git init failed"
    );
    let file = repo.join("src/lib.rs");
    fs::write(&file, case.source)?;
    fs::write(repo.join("contract.rs"), suite(case.visible))?;
    let invoke = |args: &[&str]| -> Result<Value> {
        let result = Command::new(bin)
            .env("FLASH_HOME", output.join("state"))
            .current_dir(&repo)
            .args(args)
            .arg("--json")
            .output()?;
        let error = String::from_utf8_lossy(&result.stderr);
        ensure!(
            matches!(result.status.code(), Some(0 | 2)),
            "flash {}: {error}",
            args[0]
        );
        serde_json::from_slice(&result.stdout)
            .with_context(|| format!("flash {}: {error}", args[0]))
    };
    let task = format!(
        "Fix src/lib.rs. {} Read the file and edit just the expression. Keep the function signature.",
        case.task
    );
    let mut args = vec![
        "run",
        "--allow-write",
        "src/lib.rs",
        "--check",
        CHECK,
        "--stop-on-pass",
        "--max-requests",
        "7",
        &task,
    ];
    if check_first {
        args.push("--check-first");
    }
    let start = Instant::now();
    let run = invoke(&args)?;
    let elapsed = start.elapsed();
    let id = run["id"].as_str().context("missing run id")?;
    ensure!(
        fs::read_to_string(&file)? == case.source,
        "unexpected checkout edit"
    );
    let initial = if check_first {
        run["initial_passed"].clone()
    } else {
        invoke(&["verify", id, "--at", "1"])?["passed"].clone()
    };
    ensure!(initial == false, "baseline must fail");
    let mut accepted = false;
    if run["status"] == "verified" {
        let assertions = format!("{} {}", case.visible, case.held_out);
        let check = format!(
            "printf '%s' '{}' >contract.rs && {CHECK}",
            suite(&assertions).replace('\'', "'\\''")
        );
        let receipt = invoke(&["verify", id, "--check", &check])?;
        ensure!(
            receipt["requests"] == 0 && receipt["tree"] == run["tree"],
            "independent verification changed the candidate"
        );
        if receipt["passed"] == true {
            let child = receipt["id"].as_str().context("missing verification id")?;
            invoke(&["apply", child])?;
            ensure!(fs::read_to_string(&file)? != case.source, "missing change");
            invoke(&["undo", child])?;
            ensure!(
                fs::read_to_string(&file)? == case.source,
                "failed to restore source"
            );
            accepted = true;
        }
    }
    println!(
        "{}",
        json!({"case":case.name, "check_first":check_first, "id":id, "model":run["model"],"status":run["status"],
        "requests":run["requests"],"tools":run["tools"],"usage":run["usage"],
        "elapsed_ms":elapsed.as_millis(), "accepted":accepted})
    );
    Ok(accepted)
}

fn main() -> Result<()> {
    let Options {
        bin,
        output,
        check_first,
    } = Options::parse();
    let bin = fs::canonicalize(bin)?;
    env::var("FLASH_BASE_URL").context("select an explicit FLASH_BASE_URL")?;
    env::var("FLASH_MODEL").context("select an explicit FLASH_MODEL")?;
    fs::create_dir(&output)?;
    let output = fs::canonicalize(output)?;
    let mut passed = 0;
    for case in TRIALS {
        passed += usize::from(trial(&bin, &output, case, check_first)?);
    }
    ensure!(
        passed == TRIALS.len(),
        "{passed}/{} accepted. Review the saved runs.",
        TRIALS.len()
    );
    Ok(())
}
