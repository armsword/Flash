//! A private run catalog per canonical checkout. No runtime data in .git.
mod conversation;
use crate::{
    run::{Direction, Event, Item, Log, Mode, Parent, Spec, State},
    workspace::{FilePlan, Outcome, Store, Tree, changed, digest, git_root},
};
use anyhow::{Context, Result, bail, ensure};
pub use conversation::TurnCheck;
use std::{
    fs::{self, DirBuilder, File},
    io::Read,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub struct Project {
    pub root: PathBuf,
    pub store: Store,
}

#[derive(serde::Serialize)]
pub struct Preview {
    pub id: String,
    pub direction: Direction,
    pub recovering: bool,
    pub ready: bool,
    pub files: Vec<FilePlan>,
}

fn valid_id(id: &str) -> bool {
    id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn random_id() -> Result<String> {
    let mut bytes = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(digest(&bytes)[..12].to_owned())
}

impl Project {
    pub fn open(dir: &Path, home: &Path) -> Result<Self> {
        ensure!(home.is_absolute(), "FLASH_HOME must be an absolute path");
        // Git discovers new projects. For a known checkout we can replay the
        // log with no subprocess. Never step across a nested Git boundary.
        let current = dir.canonicalize()?;
        let known = current
            .ancestors()
            .find(|p| p.join(".git").exists())
            .filter(|p| {
                home.join(digest(p.as_os_str().as_encoded_bytes()))
                    .join("runs")
                    .is_dir()
            });
        let root = match known {
            Some(root) => root.to_owned(),
            None => git_root(&current)?,
        };
        ensure!(
            !home.starts_with(&root),
            "store Flash data outside the checkout"
        );
        let mut builder = DirBuilder::new();
        builder.recursive(true).mode(0o700).create(home)?;
        let home = fs::canonicalize(home)?;
        ensure!(
            !home.starts_with(&root),
            "store Flash data outside the checkout"
        );
        let path = home.join(digest(root.as_os_str().as_encoded_bytes()));
        builder.create(path.join("runs"))?;
        let path = path.canonicalize()?;
        ensure!(
            path.starts_with(home) && fs::metadata(&path)?.permissions().mode() & 0o077 == 0,
            "Flash project state must be private"
        );
        Ok(Self {
            root,
            store: Store(path),
        })
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        ensure!(valid_id(id), "invalid run id");
        Ok(self.store.0.join("runs").join(format!("{id}.log")))
    }

    pub fn ids(&self) -> Result<Vec<String>> {
        let mut items = vec![];
        for entry in fs::read_dir(self.store.0.join("runs"))? {
            let entry = entry?;
            let file = entry.file_name();
            if let Some(id) = file.to_str().and_then(|s| s.strip_suffix(".log"))
                && valid_id(id)
                && entry.file_type()?.is_file()
            {
                let metadata = entry.metadata()?;
                if metadata.len() != 0 {
                    items.push((metadata.modified()?, id.to_owned()));
                }
            }
        }
        items.sort_unstable_by(|a, b| b.cmp(a));
        Ok(items.into_iter().map(|(_, id)| id).collect())
    }

    pub fn resolve(&self, prefix: Option<&str>) -> Result<String> {
        let ids = self.ids()?;
        let Some(prefix) = prefix else {
            return ids
                .into_iter()
                .next()
                .context("no runs yet; try flash demo");
        };
        ensure!(
            prefix.len() >= 4,
            "supply at least four characters of a run id"
        );
        let mut found = ids.into_iter().filter(|id| id.starts_with(prefix));
        let id = found.next().context("run not found in this checkout")?;
        ensure!(found.next().is_none(), "ambiguous run id");
        Ok(id)
    }

    pub fn create(&self, spec: Spec) -> Result<(String, Log)> {
        spec.validate()?;
        let base = self.store.load(&spec.base)?;
        let start = if spec.base == spec.start {
            base
        } else {
            self.store.load(&spec.start)?
        };
        if let Some(focus) = &spec.focus {
            focus.excerpt(&self.store, &start)?;
        }
        let id = random_id()?;
        let mut log = Log::open(&self.path(&id)?, true)?;
        log.append(Event::Started {
            spec: Box::new(spec),
        })?;
        Ok((id, log))
    }

    pub fn writer(&self, id: &str) -> Result<Log> {
        Log::open(&self.path(id)?, false)
    }

    pub fn reader(&self, id: &str) -> Result<crate::journal::Reader<Event>> {
        crate::journal::Reader::open(&self.path(id)?)
    }

    pub fn read(&self, id: &str, at: Option<usize>) -> Result<Vec<Item>> {
        let mut items = Log::read(&self.path(id)?)?;
        if let Some(seq) = at {
            ensure!((1..=items.len()).contains(&seq), "no event {seq}");
            items.truncate(seq);
        }
        Ok(items)
    }

    pub fn fork(&self, id: &str, at: Option<usize>, goal: String) -> Result<(String, Log)> {
        self.create(self.fork_spec(id, at, goal)?)
    }

    /// Prepare a new goal against one immutable revision. The caller can
    /// select another provider before creating the run. No prior messages
    /// or provider-specific continuation fields belong to this spec.
    pub fn fork_spec(&self, id: &str, at: Option<usize>, goal: String) -> Result<Spec> {
        let items = self.read(id, at)?;
        let state = State::from(&items)?;
        ensure!(
            state.spec.mode != Mode::Demo,
            "demo proposals are self-contained"
        );
        let mut spec = state.spec.clone();
        spec.start = state.tree.to_owned();
        if spec.mode == Mode::Verify {
            spec.mode = Mode::Propose;
        }
        spec.goal = goal;
        spec.dialogue = None;
        spec.focus = None;
        spec.check_first = false;
        spec.parent = Some(Parent {
            id: id.into(),
            seq: items.len(),
            recaptured: false,
        });
        Ok(spec)
    }

    /// Recheck a historical proposal without asking a model or changing the
    /// original run. Failed verification never grants publication rights.
    pub fn verification(
        &self,
        id: &str,
        at: Option<usize>,
        command: Option<String>,
    ) -> Result<(String, Log)> {
        self.create(self.verification_spec(id, at, command, false)?)
    }

    /// Test a saved patch together with later work on unrelated paths.
    /// The new baseline keeps that work out of the patch and its inverse.
    pub fn verification_on_current(
        &self,
        id: &str,
        at: Option<usize>,
        command: Option<String>,
    ) -> Result<(String, Log)> {
        let mut spec = self.verification_spec(id, at, command, true)?;
        let from = self.store.load(&spec.base)?;
        let to = self.store.load(&spec.start)?;
        let (current, skipped) = self.store.capture_in(&self.root, &spec.scope)?;
        spec.base = self.store.save(&current)?;
        let candidate = self.store.overlay(&self.root, &from, &to, current)?;
        spec.start = self.store.save(&candidate)?;
        spec.skipped = skipped;
        self.create(spec)
    }

    fn verification_spec(
        &self,
        id: &str,
        at: Option<usize>,
        command: Option<String>,
        recaptured: bool,
    ) -> Result<Spec> {
        let items = self.read(id, at)?;
        let state = State::from(&items)?;
        ensure!(
            matches!(state.spec.mode, Mode::Propose | Mode::Verify),
            "select a coding proposal"
        );
        ensure!(
            !state.uncertain,
            "check outcome is unknown; inspect the run before retrying"
        );
        let mut spec = state.spec.clone();
        spec.mode = Mode::Verify;
        spec.dialogue = None;
        spec.focus = None;
        spec.stop_on_pass = false;
        spec.check_first = false;
        spec.start = state.tree.into();
        spec.check = command.or(spec.check);
        spec.parent = Some(Parent {
            id: id.into(),
            seq: items.len(),
            recaptured,
        });
        spec.validate()?;
        Ok(spec)
    }

    fn publication(&self, state: &State<'_>, direction: Direction) -> Result<(Tree, Tree, bool)> {
        ensure!(
            matches!(state.spec.mode, Mode::Propose | Mode::Verify) && state.done,
            "only complete coding proposals can be applied"
        );
        ensure!(state.spec.base != state.tree, "proposal has no changes");
        let recovering = match state.publishing {
            Some(active) if active != direction => {
                bail!("finish the interrupted {active:?} operation first")
            }
            Some(_) => true,
            None => {
                ensure!(
                    state.applied == (direction == Direction::Undo),
                    "proposal already in requested state"
                );
                false
            }
        };
        let base = self.store.load(&state.spec.base)?;
        let proposal = self.store.load(state.tree)?;
        for path in changed(&base, &proposal) {
            ensure!(
                state.spec.scope.writable(path),
                "write outside allowed paths: {path}"
            );
        }
        Ok(match direction {
            Direction::Apply => (base, proposal, recovering),
            Direction::Undo => (proposal, base, recovering),
        })
    }

    pub fn preview(&self, id: &str, direction: Direction) -> Result<Preview> {
        let items = self.read(id, None)?;
        let (from, to, recovering) = self.publication(&State::from(&items)?, direction)?;
        let files = self
            .store
            .preflight(&File::open(&self.root)?, &from, &to, recovering)?;
        Ok(Preview {
            id: id.into(),
            direction,
            recovering,
            ready: files
                .iter()
                .all(|f| !matches!(f.outcome, Outcome::Conflict(_))),
            files,
        })
    }

    pub fn publish(&self, id: &str, direction: Direction) -> Result<()> {
        let mut log = self.writer(id)?;
        let (from, to, recovering) = self.publication(&State::from(log.records())?, direction)?;
        self.store.publish(&self.root, &from, &to, recovering, || {
            log.append(Event::Publishing { direction })?;
            Ok(())
        })?;
        log.append(Event::Published { direction })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::Response, run::fixture, workspace::Tree};
    use std::process::Command;

    #[test]
    fn verification_recaptures_unrelated_work_but_rejects_hidden_conflicts() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = tempfile::tempdir()?;
        let root = root.path();
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(root)
                .status()?
                .success()
        );
        let project = Project::open(root, home.path())?;
        let store = &project.store;
        fs::write(root.join("code"), "old")?;
        fs::write(root.join("obsolete"), "delete")?;
        let (mut files, _) = store.capture(root)?;
        let mut spec = fixture();
        spec.scope.exclude.push("private".into());
        spec.base = store.save(&files)?;
        files.remove("obsolete");
        files.insert("code".into(), store.entry(b"updated", 0o644)?);
        files.insert("added".into(), store.entry(b"new", 0o644)?);
        spec.start = store.save(&files)?;
        let (id, parent) = project.create(spec)?;

        fs::write(root.join("other"), "mine")?;
        fs::write(root.join("private"), "excluded")?;
        let (_, child) = project.verification_on_current(&id, None, None)?;
        let state = State::from(child.records())?;
        assert!(state.spec.parent.as_ref().unwrap().recaptured);
        let before = store.load(&state.spec.base)?;
        let after = store.load(state.tree)?;
        assert_eq!(
            changed(&before, &after).into_iter().collect::<Vec<_>>(),
            ["added", "code", "obsolete"]
        );
        assert_eq!(store.get(&after["other"].id)?, b"mine");
        assert!(!after.contains_key("private"));
        assert_eq!(fs::read(root.join("code"))?, b"old");
        assert_eq!(fs::read(root.join("obsolete"))?, b"delete");
        assert!(!root.join("added").exists());

        // Both a new ignored file and a now-ignored input are conflicts.
        fs::write(root.join(".gitignore"), "added\n")?;
        fs::write(root.join("added"), "ignored")?;
        let attempt = || project.verification_on_current(&id, None, None);
        assert!(
            attempt()
                .err()
                .unwrap()
                .to_string()
                .contains("conflict in added")
        );
        fs::remove_file(root.join("added"))?;
        fs::write(root.join(".gitignore"), "code\n")?;
        assert!(
            attempt()
                .err()
                .unwrap()
                .to_string()
                .contains("conflict in code")
        );
        assert_eq!(project.ids()?.len(), 2);
        assert_eq!(parent.records().len(), 1);
        Ok(())
    }

    #[test]
    fn offline_review_fork_and_reconciled_publication() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let home = tempfile::tempdir()?;
        assert!(
            Command::new("git")
                .arg("init")
                .current_dir(dir.path())
                .output()?
                .status
                .success()
        );
        let project = Project::open(dir.path(), home.path())?;
        let mut spec = fixture();
        spec.base = project.store.save(&Tree::new())?;
        spec.start = project.store.save(&Tree::from([(
            "a".into(),
            project.store.entry(b"one", 0o644)?,
        )]))?;
        spec.check = None;
        let (id, mut log) = project.create(spec)?;
        log.append(Event::Assistant {
            reply: Response::new("ok".into(), vec![]),
            elapsed_ms: 0,
        })?;
        log.append(Event::Done)?;
        assert!(project.publish(&id, Direction::Apply).is_err());
        log.append(Event::Publishing {
            direction: Direction::Apply,
        })?;
        drop(log);
        assert_eq!(project.resolve(Some(&id[..6]))?, id);
        assert!(project.read("../../", None).is_err());
        assert!(project.read(&id, Some(999)).is_err());
        assert!(project.publish(&id, Direction::Undo).is_err());
        project.publish(&id, Direction::Apply)?;
        assert_eq!(fs::read(project.root.join("a"))?, b"one");
        let records = project.read(&id, None)?;
        assert!(State::from(&records)?.applied);
        let (fork, child) = project.fork(&id, Some(2), "follow up".into())?;
        assert_ne!(fork, id);
        let state = State::from(child.records())?;
        assert!(!state.applied && !state.done && state.last_check.is_none());
        assert_eq!(state.spec.parent.as_ref().unwrap().seq, 2);
        project.publish(&id, Direction::Undo)?;
        assert!(!project.root.join("a").exists());
        assert!(!State::from(&project.read(&id, None)?)?.applied);
        Ok(())
    }
}
