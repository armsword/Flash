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
