use super::{Entry, MAX_BYTES, MAX_FILE, MAX_FILES, Scope, Store, Tree, allowed, digest, validate};
use anyhow::{Context, Result, bail, ensure};
use rustix::{
    fs::{AtFlags, FileType, Mode, OFlags, mkdirat, openat, statat},
    io::Errno,
};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::Read,
    os::unix::{ffi::OsStringExt, fs::PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

pub(super) fn git(dir: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", std::env::var_os("HOME").unwrap_or_default())
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .args(["-c", "core.fsmonitor=false"]);
    command
}

fn output(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = git(dir).args(args).output().context("start git")?;
    ensure!(
        out.status.success(),
        "git {}: {}",
        args[0],
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(out.stdout)
}

pub fn git_root(dir: &Path) -> Result<PathBuf> {
    let mut path = output(dir, &["rev-parse", "--show-toplevel"])?;
    if path.last() == Some(&b'\n') {
        path.pop();
    }
    Ok(fs::canonicalize(OsString::from_vec(path))?)
}

/// Candidate names only. Capture still validates every path against the
/// checkout before any contents can enter a model request.
pub fn path_candidates(root: &Path) -> Result<Vec<String>> {
    let names = output(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    let mut paths = names
        .split(|b| *b == 0)
        .filter_map(|raw| std::str::from_utf8(raw).ok())
        .filter(|name| allowed(name))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    paths.sort_unstable();
    paths.dedup();
    Ok(paths)
}

pub(super) enum Node {
    Missing,
    Special,
    Regular(Entry, Vec<u8>),
}

/// Walk relative to open handles. A replacement symlink at any depth must
/// never redirect a read, a temporary file, or a rename.
pub(super) fn parent<'a>(
    root: &File,
    name: &'a str,
    create: bool,
) -> Result<Option<(File, &'a str)>> {
    ensure!(allowed(name), "unsafe path {name:?}");
    let mut dir = root.try_clone()?;
    let mut parts = name.split('/');
    let leaf = parts.next_back().unwrap();
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    for part in parts {
        let fd = match openat(&dir, part, flags, Mode::empty()) {
            Ok(fd) => fd,
            Err(Errno::NOENT) if create => {
                mkdirat(&dir, part, Mode::from_raw_mode(0o755))?;
                openat(&dir, part, flags, Mode::empty())?
            }
            Err(Errno::NOENT) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        dir = fd.into();
    }
    Ok(Some((dir, leaf)))
}

pub(super) fn read_at(dir: &File, name: &str) -> Result<Node> {
    match statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile => {
            return Ok(Node::Special);
        }
        Err(Errno::NOENT) => return Ok(Node::Missing),
        Err(e) => return Err(e.into()),
        _ => {}
    }
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = File::from(openat(dir, name, flags, Mode::empty())?);
    let meta = file.metadata()?;
    ensure!(meta.is_file(), "file type changed");
    let mut data = vec![];
    file.take((MAX_FILE + 1) as u64).read_to_end(&mut data)?;
    ensure!(data.len() <= MAX_FILE, "file exceeds 16 MiB");
    let entry = Entry {
        id: digest(&data),
        size: data.len(),
        mode: meta.permissions().mode() & 0o777,
    };
    Ok(Node::Regular(entry, data))
}

impl Store {
    /// Use working bytes, including untracked and staged files. Never check
    /// out a commit or alter the index to construct a base.
    pub fn capture(&self, root: &Path) -> Result<(Tree, usize)> {
        self.capture_in(root, &Scope::default())
    }

    pub fn capture_in(&self, root: &Path, scope: &Scope) -> Result<(Tree, usize)> {
        scope.validate()?;
        ensure!(
            !self.0.canonicalize()?.starts_with(root),
            "Flash state must be outside the checkout"
        );
        let names = output(
            root,
            &[
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ],
        )?;
        let root = File::open(root)?;
        let files = names
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        let total = AtomicUsize::new(0);
        let count = AtomicUsize::new(0);
        let entries = super::map_files(&files, |raw| {
            let Ok(name) = std::str::from_utf8(raw) else {
                return Ok(None);
            };
            if !allowed(name) || scope.excludes(name) {
                return Ok(None);
            }
            let context = || format!("capture {name:?}");
            let Some((dir, leaf)) = parent(&root, name, false).with_context(context)? else {
                return Ok(None);
            };
            let Node::Regular(entry, data) = read_at(&dir, leaf).with_context(context)? else {
                return Ok(None);
            };
            if total.fetch_add(data.len(), Relaxed) + data.len() > MAX_BYTES
                || count.fetch_add(1, Relaxed) >= MAX_FILES
            {
                bail!("snapshot exceeds 512 MiB or 50000 files")
            }
            self.write_object(&entry.id, &data)?;
            Ok(Some((name.to_owned(), entry)))
        })?;
        let skipped = entries.iter().filter(|file| file.is_none()).count();
        let tree = entries.into_iter().flatten().collect();
        validate(&tree)?;
        self.finish_objects(tree.values().map(|entry| entry.id.as_str()))?;
        Ok((tree, skipped))
    }
}
