use super::{
    Entry, Store, Tree, changed,
    checkout::{Node, parent, read_at},
    validate,
};
use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{AtFlags, Mode, OFlags, RenameFlags, openat, renameat_with, unlinkat};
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

impl Store {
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
        validate(from)?;
        validate(to)?;
        let root = File::open(root)?;
        let mut pending = vec![];
        for name in changed(from, to) {
            let before = from.get(name);
            let after = to.get(name);
            let actual =
                match parent(&root, name, false).with_context(|| format!("inspect {name}"))? {
                    None => None,
                    Some((dir, leaf)) => {
                        current(&dir, leaf).with_context(|| format!("inspect {name}"))?
                    }
                };
            if recovering && actual.as_ref() == after {
                continue;
            }
            ensure!(
                actual.as_ref() == before,
                "conflict in {name}: checkout changed"
            );
            if let Some(file) = after {
                ensure!(
                    self.get(&file.id)?.len() == file.size,
                    "size mismatch for {name}"
                );
            }
            pending.push((name, before, after));
        }
        if !recovering {
            record_intent()?;
        }
        for (name, before, after) in pending {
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
