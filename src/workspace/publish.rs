use super::{
    Entry, Store, Tree, changed,
    checkout::{Node, parent, read_at},
    validate,
};
use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{AtFlags, Mode, OFlags, RenameFlags, openat, renameat_with, unlinkat};
use serde::Serialize;
use std::{
    fs::{File, Permissions},
    io::Write,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

fn current(dir: &File, name: &str) -> Result<Option<Entry>> {
    match read_at(dir, name)? {
        Node::Missing => Ok(None),
        Node::Regular(entry, _) => Ok(Some(entry)),
        Node::Special => bail!("refusing a link or special file"),
    }
}

#[derive(Debug, Serialize)]
pub struct FilePlan {
    pub path: String,
    pub action: &'static str,
    #[serde(flatten)]
    pub outcome: Outcome,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", content = "reason", rename_all = "snake_case")]
pub enum Outcome {
    Ready,
    AlreadyWritten,
    Conflict(String),
}

fn inspect(root: &File, name: &str) -> Result<Option<Entry>> {
    match parent(root, name, false)? {
        None => Ok(None),
        Some((dir, leaf)) => current(&dir, leaf),
    }
}

impl Store {
    // A fresh capture alone cannot distinguish a missing path from an
    // ignored file or symlink. Check both the real paths and captured bytes.
    pub(crate) fn overlay(
        &self,
        root: &Path,
        from: &Tree,
        to: &Tree,
        mut current: Tree,
    ) -> Result<Tree> {
        for file in self.ready_plan(&File::open(root)?, from, to, false)? {
            let name = file.path;
            ensure!(
                current.get(&name) == from.get(&name),
                "conflict in {name}: changed or missing from current snapshot"
            );
            match to.get(&name) {
                Some(entry) => {
                    current.insert(name, entry.clone());
                }
                None => {
                    current.remove(&name);
                }
            }
        }
        validate(&current)?;
        Ok(current)
    }

    /// Inspect every affected path without changing the checkout. A caller
    /// must recheck the plan under the publication lock before writing.
    pub fn preflight(
        &self,
        root: &File,
        from: &Tree,
        to: &Tree,
        recovering: bool,
    ) -> Result<Vec<FilePlan>> {
        validate(from)?;
        validate(to)?;
        let mut files = vec![];
        for name in changed(from, to) {
            let before = from.get(name);
            let after = to.get(name);
            let action = match (before, after) {
                (None, _) => "create",
                (_, None) => "delete",
                _ => "update",
            };
            let outcome = match inspect(root, name) {
                Err(err) => Outcome::Conflict(format!("{err:#}")),
                Ok(actual) if recovering && actual.as_ref() == after => Outcome::AlreadyWritten,
                Ok(actual) if actual.as_ref() != before => {
                    Outcome::Conflict("checkout changed".into())
                }
                Ok(_) => {
                    if let Some(file) = after {
                        ensure!(
                            self.get(&file.id)?.len() == file.size,
                            "size mismatch for {name}"
                        );
                    }
                    Outcome::Ready
                }
            };
            files.push(FilePlan {
                path: name.into(),
                action,
                outcome,
            });
        }
        Ok(files)
    }

    fn ready_plan(
        &self,
        root: &File,
        from: &Tree,
        to: &Tree,
        recovering: bool,
    ) -> Result<Vec<FilePlan>> {
        let plan = self.preflight(root, from, to, recovering)?;
        for file in &plan {
            if let Outcome::Conflict(reason) = &file.outcome {
                bail!("conflict in {}: {reason}", file.path);
            }
        }
        Ok(plan)
    }

    /// Apply and undo are the same operation with different input trees. An
    /// unfinished publication may already have installed some target bytes.
    /// Only the caller holding a durable intent may opt into reconciliation.
    pub fn publish(
        &self,
        root: &Path,
        from: &Tree,
        to: &Tree,
        recovering: bool,
        record_intent: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let lock = File::options()
            .create(true)
            .append(true)
            .open(self.0.join("publish.lock"))?;
        let _guard = crate::journal::WriterLock::acquire(lock)
            .context("another publication is in progress")?;
        let root = File::open(root)?;
        let plan = self.ready_plan(&root, from, to, recovering)?;
        if !recovering {
            record_intent()?;
        }
        for file in plan.into_iter().filter(|f| f.outcome == Outcome::Ready) {
            let name = file.path.as_str();
            let (before, after) = (from.get(name), to.get(name));
            let (dir, leaf) = parent(&root, name, true)?.context("missing parent")?;
            self.install(&dir, leaf, before, after)
                .with_context(|| format!("publish {name}"))?;
            dir.sync_all()?;
        }
        Ok(())
    }

    fn install(
        &self,
        dir: &File,
        name: &str,
        before: Option<&Entry>,
        after: Option<&Entry>,
    ) -> Result<()> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let tmp = format!(
            ".flash-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let tmp = tmp.as_str();
        if let Some(new) = after {
            let data = self.get(&new.id)?;
            let flags =
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let mut file = File::from(openat(dir, tmp, flags, Mode::from_raw_mode(0o600))?);
            let result = (|| -> Result<()> {
                file.write_all(&data)?;
                file.set_permissions(Permissions::from_mode(new.mode))?;
                file.sync_all()?;
                let flags = if before.is_some() {
                    RenameFlags::EXCHANGE
                } else {
                    RenameFlags::NOREPLACE
                };
                renameat_with(dir, tmp, dir, name, flags)?;
                Ok(())
            })();
            if result.is_err() {
                let _ = unlinkat(dir, tmp, AtFlags::empty());
            }
            result?;
            if before.is_none() {
                return Ok(());
            }
        } else {
            renameat_with(dir, name, dir, tmp, RenameFlags::NOREPLACE)?;
        }
        // Inspect the actual displaced file, not just the one we saw during
        // preflight. Preserve both versions if another editor won the race.
        if !matches!(current(dir,tmp), Ok(ref old) if old.as_ref()==before) {
            if current(dir, name).is_ok_and(|now| now.as_ref() == after) {
                let flags = if after.is_some() {
                    RenameFlags::EXCHANGE
                } else {
                    RenameFlags::NOREPLACE
                };
                renameat_with(dir, tmp, dir, name, flags)
                    .with_context(|| format!("conflict; inspect {tmp}"))?;
                if after.is_some() {
                    unlinkat(dir, tmp, AtFlags::empty())?;
                }
                bail!("conflict during replacement, restored concurrent edit")
            }
            bail!("conflict during replacement, inspect {tmp}")
        }
        unlinkat(dir, tmp, AtFlags::empty())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};
    use tempfile::tempdir;

    #[test]
    fn preflight_all_files_and_reverse() -> Result<()> {
        let tmp = tempdir()?;
        let store = Store(tmp.path().into());
        let root = &tmp.path().join("repo");
        let old = store.entry(b"old", 0o644)?;
        let new = store.entry(b"new", 0o755)?;
        let a = Tree::from([("a".into(), old.clone()), ("z".into(), old.clone())]);
        let b = Tree::from([("a".into(), new.clone()), ("dir/next".into(), new.clone())]);
        store.materialize(root, &a)?;
        fs::write(root.join("z"), "mine")?;
        fs::write(root.join("other"), "unrelated")?;
        let plan = store.preflight(&File::open(root)?, &a, &b, false)?;
        assert_eq!(
            plan.iter().map(|p| p.action).collect::<Vec<_>>(),
            ["update", "create", "delete"]
        );
        assert!(matches!(plan[2].outcome, Outcome::Conflict(_)));
        assert!(!root.join("dir").exists());
        assert!(store.publish(root, &a, &b, false, || panic!()).is_err());
        assert_eq!(fs::read(root.join("a"))?, b"old");
        fs::write(root.join("z"), "old")?;
        assert!(
            store
                .publish(root, &a, &b, false, || bail!("journal unavailable"))
                .is_err()
        );
        assert_eq!(fs::read(root.join("a"))?, b"old");
        store.publish(root, &a, &b, false, || Ok(()))?;
        assert_eq!(fs::read(root.join("a"))?, b"new");
        assert_eq!(fs::read(root.join("dir/next"))?, b"new");
        assert!(!root.join("z").exists());
        fs::write(root.join("dir/next"), "mine")?;
        assert!(store.publish(root, &b, &a, false, || panic!()).is_err());
        assert_eq!(fs::read(root.join("a"))?, b"new");
        fs::write(root.join("dir/next"), "new")?;
        store.publish(root, &b, &a, false, || Ok(()))?;
        assert_eq!(fs::read(root.join("z"))?, b"old");
        assert_eq!(fs::read(root.join("other"))?, b"unrelated");
        assert!(!root.join("dir/next").exists());
        Ok(())
    }

    #[test]
    fn unexpected_race_is_reversible_and_partial_progress_can_resume() -> Result<()> {
        let tmp = tempdir()?;
        let store = Store(tmp.path().into());
        let root = &tmp.path().join("repo");
        let a = Tree::from([("z".into(), store.entry(b"old", 0o644)?)]);
        let b = Tree::from([
            ("a".into(), store.entry(b"first", 0o644)?),
            ("z".into(), store.entry(b"last", 0o644)?),
        ]);
        store.materialize(root, &a)?;
        let result = store.publish(root, &a, &b, false, || {
            fs::write(root.join("z"), "late")?;
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(fs::read(root.join("z"))?, b"late");
        assert_eq!(fs::read(root.join("a"))?, b"first");
        let plan = store.preflight(&File::open(root)?, &a, &b, true)?;
        assert_eq!(plan[0].outcome, Outcome::AlreadyWritten);
        assert!(matches!(plan[1].outcome, Outcome::Conflict(_)));
        assert!(store.publish(root, &a, &b, true, || panic!()).is_err());
        fs::write(root.join("z"), "old")?;
        store.publish(root, &a, &b, true, || panic!())?;
        assert_eq!(fs::read(root.join("z"))?, b"last");
        Ok(())
    }

    #[test]
    fn no_follow_on_both_sides_of_preflight() -> Result<()> {
        let tmp = tempdir()?;
        let store = Store(tmp.path().into());
        let root = &tmp.path().join("repo");
        let tree = Tree::from([("dir/target".into(), store.entry(b"new", 0o644)?)]);
        fs::create_dir(root)?;
        assert!(
            store
                .publish(root, &Tree::new(), &tree, false, || {
                    symlink(tmp.path(), root.join("dir"))?;
                    Ok(())
                })
                .is_err()
        );
        assert!(
            store
                .publish(root, &Tree::new(), &tree, true, || panic!())
                .is_err()
        );
        assert!(!tmp.path().join("target").exists());
        Ok(())
    }
}
