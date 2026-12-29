//! Review only the files whose content or mode changed. No checkout required.
use crate::workspace::{Entry, Store, Tree, changed};
use anyhow::{Context, Result};
use serde::Serialize;
use similar::{ChangeTag, TextDiff};
use std::{fmt::Write, time::Duration};

#[derive(Debug, Serialize)]
pub struct FileDiff {
    pub path: String,
    pub added: usize,
    pub removed: usize,
    pub patch: String,
}

fn mode(file: &Entry) -> &'static str {
    if file.mode & 0o111 == 0 {
        "100644"
    } else {
        "100755"
    }
}

fn label(prefix: &str, path: &str) -> String {
    let s = format!("{prefix}/{path}");
    if s.contains([' ', '"']) {
        format!("{s:?}")
    } else {
        s
    }
}

pub fn between(store: &Store, from: &Tree, to: &Tree) -> Result<Vec<FileDiff>> {
    let mut files = vec![];
    for path in changed(from, to) {
        let before = from.get(path);
        let after = to.get(path);
        let text = |file: Option<&Entry>| -> Result<String> {
            match file {
                None => Ok(String::new()),
                Some(f) => String::from_utf8(store.get(&f.id)?)
                    .with_context(|| format!("non-text diff in {path}")),
            }
        };
        let a = label("a", path);
        let b = label("b", path);
        let mut patch = format!("diff --git {a} {b}\n");
        match (before, after) {
            (None, Some(new)) => writeln!(patch, "new file mode {}", mode(new))?,
            (Some(old), None) => writeln!(patch, "deleted file mode {}", mode(old))?,
            (Some(old), Some(new)) if mode(old) != mode(new) => {
                writeln!(patch, "old mode {}\nnew mode {}", mode(old), mode(new))?
            }
            _ => {}
        }
        let old = text(before)?;
        let new = text(after)?;
        let diff = TextDiff::configure()
            .timeout(Duration::from_secs(1))
            .diff_lines(&old, &new);
        let (mut added, mut removed) = (0, 0);
        for change in diff.iter_all_changes() {
            match change.tag() {
                ChangeTag::Delete => removed += 1,
                ChangeTag::Insert => added += 1,
                ChangeTag::Equal => {}
            }
        }
        let left = if before.is_some() { &a } else { "/dev/null" };
        let right = if after.is_some() { &b } else { "/dev/null" };
        write!(patch, "{}", diff.unified_diff().header(left, right))?;
        files.push(FileDiff {
            path: path.to_owned(),
            added,
            removed,
            patch,
        });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    #[test]
    fn git_accepts_the_reviewed_patch() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store(tmp.path().into());
        let a = store.entry(b"before\n", 0o644)?;
        let b = store.entry("修复".as_bytes(), 0o755)?;
        let from = Tree::from([("a b".into(), a.clone()), ("removed".into(), a)]);
        let to = Tree::from([
            ("a b".into(), b.clone()),
            ("dir/新".into(), b),
            ("empty".into(), store.entry(b"", 0o644)?),
        ]);
        let root = tmp.path().join("base");
        store.materialize(&root, &from)?;
        let files = between(&store, &from, &to)?;
        assert_eq!(files.len(), 4);
        assert_eq!((files[0].added, files[0].removed), (1, 1));
        let patch = tmp.path().join("review.patch");
        fs::write(
            &patch,
            files.iter().map(|f| f.patch.as_str()).collect::<String>(),
        )?;
        let out = Command::new("git")
            .args(["apply", "--no-index"])
            .arg(patch)
            .current_dir(&root)
            .output()?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!root.join("removed").exists());
        for (path, file) in to {
            assert_eq!(fs::read(root.join(path))?, store.get(&file.id)?);
        }
        Ok(())
    }
}
