use super::Project;
use crate::{
    model::Config,
    run::{Dialogue, Log, Mode, Parent, Spec, State},
    tools::Focus,
    workspace::{Store, Tree},
};
use anyhow::{Result, ensure};

// The first explicit file mention supplies the same bounded, numbered
// excerpt as CLI --focus. Look up exact names only in the captured tree.
fn mention(goal: &str, store: &Store, tree: &Tree) -> Result<Option<Focus>> {
    for (index, _) in goal.match_indices('@') {
        if !goal[..index]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace)
        {
            continue;
        }
        let rest = &goal[index + 1..];
        let name = if let Some(quoted) = rest.strip_prefix('"') {
            let Some((name, _)) = quoted.split_once('"') else {
                continue;
            };
            name
        } else {
            rest.split_whitespace()
                .next()
                .unwrap_or_default()
                .trim_end_matches(['，', '。', '？', ',', '?'])
        };
        if let Some(entry) = tree.get(name) {
            if entry.size > 1024 * 1024 {
                continue;
            }
            let bytes = store.get(&entry.id)?;
            let Ok(text) = std::str::from_utf8(&bytes) else {
                continue;
            };
            if text.contains('\0') {
                continue;
            }
            let mut used = 0;
            let end = text
                .split_inclusive('\n')
                .take(200)
                .take_while(|s| {
                    used += s.len();
                    used <= 8192
                })
                .count();
            if end != 0 {
                return Ok(Some(Focus {
                    path: name.to_owned(),
                    start: 1,
                    end,
                }));
            }
        } else if let Ok(focus) = name.parse::<Focus>()
            && tree.contains_key(&focus.path)
        {
            return Ok(Some(focus));
        }
    }
    Ok(None)
}

/// Check policies for an interactive turn. Repair stops as soon as an
/// edited revision passes. The model cannot declare success itself.
pub enum TurnCheck {
    Verify(String),
    Repair(String),
}

impl Project {
    /// Rechecking a proposal from the terminal creates a new record. Keep
    /// the visible dialogue as of this check, including read-only follow-ups.
    pub fn verify_turn(
        &self,
        id: &str,
        command: String,
        history: Dialogue,
    ) -> Result<(String, Log)> {
        let mut spec = self.verification_spec(id, None, Some(command), false)?;
        spec.dialogue = Some(history);
        self.create(spec)
    }

    /// Continue a pending proposal without capturing the user's concurrent edits.
    /// Keep a read-only follow-up separate from the publishable proposal.
    /// Every turn starts with fresh read permissions and no inherited command.
    pub fn turn(
        &self,
        goal: String,
        provider: Config,
        history: Dialogue,
        draft: Option<&str>,
        mode: Mode,
        check: Option<TurnCheck>,
    ) -> Result<(String, Log)> {
        ensure!(
            matches!(mode, Mode::Ask | Mode::Propose),
            "invalid turn mode"
        );
        let (check, repair) = match check {
            None => (None, false),
            Some(TurnCheck::Verify(cmd)) => (Some(cmd), false),
            Some(TurnCheck::Repair(cmd)) => (Some(cmd), true),
        };
        let mut spec = Spec {
            goal,
            provider,
            mode,
            dialogue: Some(history),
            check,
            check_secs: 120,
            max_requests: 30,
            context_bytes: 96 * 1024,
            check_first: repair,
            stop_on_pass: repair,
            scope: Default::default(),
            parent: None,
            focus: None,
            base: String::new(),
            start: String::new(),
            skipped: 0,
        };
        spec.validate()?;
        if let Some(id) = draft {
            let items = self.read(id, None)?;
            let previous = State::from(&items)?;
            ensure!(
                matches!(previous.spec.mode, Mode::Propose | Mode::Verify)
                    && !previous.applied
                    && previous.publishing.is_none()
                    && previous.spec.base != previous.tree,
                "补丁状态已变化，请重新打开历史记录"
            );
            ensure!(
                previous.spec.provider.endpoint()? == spec.provider.endpoint()?,
                "服务地址不同。请用 /new 开始新对话"
            );
            spec.base = previous.spec.base.clone();
            spec.start = previous.tree.to_owned();
            spec.scope = previous.spec.scope.clone();
            spec.skipped = previous.spec.skipped;
            spec.parent = Some(Parent {
                id: id.to_owned(),
                seq: items.len(),
                recaptured: false,
            });
        } else {
            let (tree, skipped) = self.store.capture(&self.root)?;
            spec.base = self.store.save(&tree)?;
            spec.start = spec.base.clone();
            spec.skipped = skipped;
        }
        if spec.goal.contains('@') {
            spec.focus = mention(&spec.goal, &self.store, &self.store.load(&spec.start)?)?;
        }
        self.create(spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::Response,
        run::{Direction, Event, fixture},
        workspace::Tree,
    };
    use std::{fs, process::Command};

    #[test]
    fn mentions_use_snapshot_names_and_the_focus_budget() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store(temp.path().into());
        let tree = Tree::from([
            (
                "file.txt".into(),
                store.entry("line\n".repeat(201).as_bytes(), 0o644)?,
            ),
            (
                "two words".into(),
                store.entry("字\n".repeat(10).as_bytes(), 0o644)?,
            ),
        ]);
        assert!(mention("email@file.txt @unknown", &store, &tree)?.is_none());
        assert_eq!(mention("read @file.txt", &store, &tree)?.unwrap().end, 200);
        assert_eq!(
            mention("看 @file.txt:7-9", &store, &tree)?.unwrap().start,
            7
        );
        assert_eq!(mention("@\"two words\"", &store, &tree)?.unwrap().end, 10);
        Ok(())
    }

    #[test]
    fn repair_uses_the_driver_verdict_and_an_ordinary_turn_can_answer() -> Result<()> {
        use crate::run::Action;
        let dir = tempfile::tempdir()?;
        let home = tempfile::tempdir()?;
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(dir.path())
                .status()?
                .success()
        );
        let project = Project::open(dir.path(), home.path())?;
        for (policy, repair) in [
            (TurnCheck::Verify("true".into()), false),
            (TurnCheck::Repair("true".into()), true),
        ] {
            let (_, log) = project.turn(
                "help".into(),
                fixture().provider,
                Dialogue::default(),
                None,
                Mode::Propose,
                Some(policy),
            )?;
            let state = State::from(log.records())?;
            assert_eq!(state.spec.stop_on_pass, repair);
            assert_eq!(matches!(state.next(), Action::Verify), repair);
        }
        Ok(())
    }

    #[test]
    fn a_turn_sees_the_proposal_until_apply_then_captures_the_checkout() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let home = tempfile::tempdir()?;
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(dir.path())
                .status()?
                .success()
        );
        let project = Project::open(dir.path(), home.path())?;
        let mut parent = fixture();
        parent.scope.allow_write.push("draft".to_owned());
        parent.base = project.store.save(&Tree::new())?;
        parent.start = project.store.save(&Tree::from([(
            "draft".into(),
            project.store.entry(b"one", 0o644)?,
        )]))?;
        parent.check = None;
        let mut config = parent.provider.clone();
        let (id, mut log) = project.create(parent)?;
        log.append(Event::Assistant {
            reply: Response::new("previous answer".into(), vec![]),
            elapsed_ms: 1,
        })?;
        log.append(Event::Done)?;
        drop(log);
        let start = |config: &Config, draft: Option<&str>, mode| {
            let mut history = Dialogue::default();
            history.remember("first", "previous answer");
            project.turn(
                "continue @draft".into(),
                config.clone(),
                history,
                draft,
                mode,
                None,
            )
        };
        fs::write(dir.path().join("other"), "concurrent")?;
        for mode in [Mode::Ask, Mode::Propose] {
            let (_, log) = start(&config, Some(&id), mode)?;
            let state = State::from(log.records())?;
            assert_eq!(state.spec.mode, mode);
            assert_eq!(state.spec.scope.allow_write, ["draft"]);
            assert!(state.spec.check.is_none());
            assert_eq!(state.spec.parent.as_ref().unwrap().id, id);
            assert!(state.spec.dialogue.is_some());
            let base = project.store.load(&state.spec.base)?;
            let tree = project.store.load(state.tree)?;
            let prompt = crate::run::build_prompt(&project.store, &base, &tree, log.records())?;
            assert!(
                prompt.messages.last().unwrap()["content"]
                    .as_str()
                    .unwrap()
                    .contains("1|one")
            );
            assert!(state.spec.policy().editable_lines.is_none());
            let files = project.store.load(state.tree)?;
            assert!(files.contains_key("draft") && !files.contains_key("other"));
        }
        config.base_url.push_str("/different");
        assert!(start(&config, Some(&id), Mode::Propose).is_err());
        config = fixture().provider;
        project.publish(&id, Direction::Apply)?;
        assert!(start(&config, Some(&id), Mode::Propose).is_err());
        let (_, log) = start(&config, None, Mode::Propose)?;
        let state = State::from(log.records())?;
        let files = project.store.load(state.tree)?;
        assert!(files.contains_key("draft") && files.contains_key("other"));
        assert_eq!(state.spec.base, state.tree);
        Ok(())
    }
}
