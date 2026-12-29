use super::Project;
use crate::{
    model::Config,
    run::{Dialogue, Log, Mode, Parent, Spec, State},
};
use anyhow::{Result, ensure};

impl Project {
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
        check: Option<String>,
    ) -> Result<(String, Log)> {
        ensure!(
            matches!(mode, Mode::Ask | Mode::Propose),
            "invalid turn mode"
        );
        let mut spec = Spec {
            goal,
            provider,
            mode,
            dialogue: Some(history),
            check,
            check_secs: 120,
            max_requests: 30,
            context_bytes: 96 * 1024,
            check_first: false,
            stop_on_pass: false,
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
                "continue".into(),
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
