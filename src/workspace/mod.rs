//! Content-addressed snapshots, shared across independent runs in a project.
mod checkout;
mod publish;
mod scope;
pub use checkout::{git_root, path_candidates};
pub use publish::{FilePlan, Outcome};
pub use scope::Scope;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions, Permissions},
    io::{Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub const MAX_FILE: usize = 16 << 20;
const MAX_BYTES: usize = 512 << 20;
const MAX_FILES: usize = 50_000;

pub type Tree = BTreeMap<String, Entry>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub mode: u32,
    pub size: usize,
}

#[derive(Debug, Clone)]
pub struct Store(pub PathBuf);

pub fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl Store {
    fn path(&self, id: &str) -> Result<PathBuf> {
        ensure!(valid_id(id), "invalid object id");
        Ok(self.0.join("objects").join(&id[..2]).join(&id[2..]))
    }

    pub fn put(&self, bytes: &[u8]) -> Result<String> {
        let id = digest(bytes);
        self.write_object(&id, bytes)?;
        self.finish_objects(std::iter::once(id.as_str()))?;
        Ok(id)
    }

    // Sync each object's data before making its name visible. On macOS,
    // File::sync_all also asks the drive to flush its cache. Reserve that
    // barrier for the end of the batch, before returning any snapshot.
    fn write_object(&self, id: &str, bytes: &[u8]) -> Result<()> {
        ensure!(bytes.len() <= MAX_FILE, "object exceeds 16 MiB");
        let path = self.path(id)?;
        if path.try_exists()? && self.get(id).is_ok() {
            return Ok(());
        }
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut f = NamedTempFile::new_in(dir)?;
        f.write_all(bytes)?;
        rustix::fs::fsync(f.as_file())?;
        f.persist(&path)?;
        Ok(())
    }

    fn finish_objects<'a>(&self, ids: impl Iterator<Item = &'a str>) -> Result<()> {
        // Include reused objects. A concurrent or interrupted capture can
        // have installed a complete file without syncing its directory yet.
        let shards = ids.map(|id| &id[..2]).collect::<BTreeSet<_>>();
        if !shards.is_empty() {
            let objects = self.0.join("objects");
            for shard in shards {
                rustix::fs::fsync(File::open(objects.join(shard))?)?;
            }
            rustix::fs::fsync(File::open(objects)?)?;
            File::open(&self.0)?.sync_all()?;
        }
        Ok(())
    }

    pub fn get(&self, id: &str) -> Result<Vec<u8>> {
        let mut buf = Vec::new();
        File::open(self.path(id)?)
            .with_context(|| format!("open object {id}"))?
            .take((MAX_FILE + 1) as u64)
            .read_to_end(&mut buf)?;
        ensure!(
            buf.len() <= MAX_FILE && digest(&buf) == id,
            "corrupt object {id}"
        );
        Ok(buf)
    }

    pub fn entry(&self, data: &[u8], mode: u32) -> Result<Entry> {
        Ok(Entry {
            id: self.put(data)?,
            mode,
            size: data.len(),
        })
    }

    pub fn save(&self, tree: &Tree) -> Result<String> {
        validate(tree)?;
        self.put(&serde_json::to_vec(tree)?)
    }

    pub fn load(&self, id: &str) -> Result<Tree> {
        let tree = serde_json::from_slice(&self.get(id)?)?;
        validate(&tree)?;
        Ok(tree)
    }

    /// Always create a fresh directory. Exclusive creation also detects aliases
    /// on case-insensitive filesystems.
    pub fn materialize(&self, dir: &Path, tree: &Tree) -> Result<()> {
        validate(tree)?;
        fs::create_dir(dir)?;
        let files = tree.iter().collect::<Vec<_>>();
        map_files(&files, |(name, file)| {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            let data = self.get(&file.id)?;
            ensure!(data.len() == file.size, "size mismatch for {name}");
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)?;
            out.write_all(&data)?;
            out.set_permissions(Permissions::from_mode(file.mode))?;
            Ok(())
        })?;
        Ok(())
    }
}

// Use a small, fixed upper bound for filesystem concurrency. A worker can
// hold a complete 16 MiB object. Return results in the original file order.
fn map_files<T: Sync, U: Send>(
    files: &[T],
    visit: impl Fn(&T) -> Result<U> + Sync,
) -> Result<Vec<U>> {
    if files.len() < 256 {
        return files.iter().map(visit).collect();
    }
    let workers = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .min(4);
    let visit = &visit;
    std::thread::scope(|scope| {
        let mut tasks = Vec::with_capacity(workers);
        for chunk in files.chunks(files.len().div_ceil(workers)) {
            let task = std::thread::Builder::new().spawn_scoped(scope, move || {
                chunk.iter().map(visit).collect::<Result<Vec<_>>>()
            })?;
            tasks.push(task);
        }
        let mut results = Vec::with_capacity(files.len());
        for task in tasks {
            results.extend(
                task.join()
                    .map_err(|_| anyhow::anyhow!("file worker panicked"))??,
            );
        }
        Ok(results)
    })
}

pub(crate) fn validate(tree: &Tree) -> Result<()> {
    ensure!(
        tree.len() <= MAX_FILES,
        "snapshot exceeds {MAX_FILES} files"
    );
    let mut total = 0;
    for (name, file) in tree {
        ensure!(
            allowed(name) && file.mode <= 0o777 && valid_id(&file.id) && file.size <= MAX_FILE,
            "invalid file {name:?}"
        );
        for (index, _) in name.match_indices('/') {
            ensure!(
                !tree.contains_key(&name[..index]),
                "parent is a file: {name}"
            );
        }
        total += file.size;
        ensure!(total <= MAX_BYTES, "snapshot exceeds 512 MiB");
    }
    Ok(())
}

pub fn allowed(name: &str) -> bool {
    !name.contains('\\')
        && !name.chars().any(char::is_control)
        && name.split('/').all(|part| {
            let part = part.to_lowercase();
            !matches!(
                part.as_str(),
                "" | "."
                    | ".."
                    | ".git"
                    | ".ssh"
                    | ".gnupg"
                    | ".aws"
                    | ".netrc"
                    | ".npmrc"
                    | ".pypirc"
                    | "id_rsa"
                    | "id_ed25519"
                    | "credentials.json"
                    | ".env"
            ) && !part.starts_with(".env.")
                && ![".pem", ".key", ".p12"]
                    .iter()
                    .any(|suffix| part.ends_with(suffix))
        })
}

pub fn changed<'a>(before: &'a Tree, after: &'a Tree) -> BTreeSet<&'a str> {
    before
        .keys()
        .chain(after.keys())
        .filter(|name| before.get(*name) != after.get(*name))
        .map(String::as_str)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use checkout::git;
    use std::os::unix::fs::symlink;
    use tempfile::tempdir;

    #[test]
    fn working_bytes_and_index_are_independent() -> Result<()> {
        let tmp = tempdir()?;
        let dir = tmp.path();
        assert!(git(dir).args(["init", "-q"]).status()?.success());
        fs::create_dir(dir.join("dir"))?;
        fs::write(dir.join("dir/名字.txt"), "index")?;
        fs::write(dir.join("gone"), "deleted")?;
        assert!(git(dir).args(["add", "."]).status()?.success());
        fs::write(dir.join("dir/名字.txt"), "working")?;
        fs::remove_file(dir.join("gone"))?;
        fs::write(dir.join(".env"), "secret")?;
        fs::write(dir.join(".gitignore"), "build/\n")?;
        fs::create_dir(dir.join("build"))?;
        fs::write(dir.join("build/a"), "generated")?;
        fs::write(dir.join("script"), "#!/bin/sh\n")?;
        fs::set_permissions(dir.join("script"), Permissions::from_mode(0o755))?;
        symlink(".env", dir.join("alias"))?;
        let root = git_root(&dir.join("dir"))?;
        let home = tempdir()?;
        let store = Store(home.path().into());
        let (tree, skipped) = store.capture(&root)?;
        assert_eq!(skipped, 3);
        assert_eq!(
            changed(&Tree::new(), &tree),
            BTreeSet::from([".gitignore", "dir/名字.txt", "script"])
        );
        let id = store.save(&tree)?;
        assert_eq!(tree, store.load(&id)?);
        let out = home.path().join("copy");
        store.materialize(&out, &tree)?;
        assert!(store.materialize(&out, &tree).is_err());
        assert_eq!(fs::read_to_string(out.join("dir/名字.txt"))?, "working");
        assert_eq!(
            fs::metadata(out.join("script"))?.permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(
            git(dir).args(["show", ":dir/名字.txt"]).output()?.stdout,
            b"index"
        );
        fs::rename(dir.join("dir"), dir.join("moved"))?;
        symlink("moved", dir.join("dir"))?;
        assert!(store.capture(&root).is_err());
        Ok(())
    }

    #[test]
    fn concurrent_captures_reuse_complete_objects_and_repair_damage() -> Result<()> {
        let home = tempdir()?;
        let repo = tempdir()?;
        let root = repo.path();
        assert!(git(root).args(["init", "-q"]).status()?.success());
        let store = Store(home.path().into());
        for i in 0..320 {
            fs::write(root.join(format!("file-{i}")), format!("text-{}", i % 32))?;
        }
        fs::write(root.join(".env"), "private")?;
        symlink("file-0", root.join("link"))?;
        let first = std::thread::scope(|scope| -> Result<Tree> {
            let other = scope.spawn(|| store.capture(root));
            let (tree, skipped) = store.capture(root)?;
            assert_eq!(skipped, 2);
            assert_eq!(tree, other.join().unwrap()?.0);
            Ok(tree)
        })?;
        assert_eq!(first.len(), 320);
        let id = &first["file-0"].id;
        fs::write(store.path(id)?, b"torn")?;
        assert!(store.get(id).is_err());
        let (again, _) = store.capture(root)?;
        assert_eq!(first, again);
        let copy = home.path().join("copy");
        store.materialize(&copy, &again)?;
        for (path, entry) in again {
            assert_eq!(store.get(&entry.id)?, fs::read(root.join(&path))?);
            assert_eq!(fs::read(copy.join(&path))?, fs::read(root.join(path))?);
        }
        assert!(!copy.join(".env").exists() && !copy.join("link").exists());
        let oversized = File::create(root.join("oversized"))?;
        oversized.set_len((MAX_FILE + 1) as u64)?;
        assert!(
            store
                .capture(root)
                .unwrap_err()
                .to_string()
                .contains("oversized")
        );
        Ok(())
    }

    #[test]
    fn integrity_and_path_conflicts() -> Result<()> {
        let home = tempdir()?;
        let store = Store(home.path().into());
        let f = store.entry(b"before", 0o644)?;
        fs::write(store.path(&f.id)?, b"damage")?;
        assert!(store.get(&f.id).is_err());
        assert!(store.get("../foo").is_err());
        assert!(store.get(&"/".repeat(64)).is_err());
        assert_eq!(store.put(b"before")?, f.id);
        assert_eq!(store.get(&f.id)?, b"before");
        assert!(
            store
                .save(&Tree::from([("a".into(), f.clone()), ("a/b".into(), f)]))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn path_policy() {
        for name in [
            ".",
            "",
            "a/../b",
            "./a",
            "/a",
            "a//b",
            "a/\n",
            "a\\b",
            "a/.Git/config",
            "sub/.env.local",
            "private.KEY",
            ".ssh/key",
            ".npmrc",
        ] {
            assert!(!allowed(name), "{name:?}");
        }
        for name in [
            ".github/workflows/ci.yml",
            ".editorconfig",
            "文件 名",
            "cmd/main.rs",
        ] {
            assert!(allowed(name), "{name:?}");
        }
    }
}
