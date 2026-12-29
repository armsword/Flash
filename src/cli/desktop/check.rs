//! An approval is scoped to the next coding turn or a single frozen
//! revision. Never accept a network-supplied command as authorization.
use super::{Desktop, Job, Message, Sheet, Work};
use anyhow::{Context, Result, ensure};
use flash::run::Direction;

pub(super) struct Check {
    pub command: String,
    pub revision: Option<(String, usize)>,
}

pub(super) fn validate(command: &str) -> Result<()> {
    ensure!(
        !command.trim().is_empty() && command.len() <= 4096,
        "请输入 1 至 4096 字节的检查命令"
    );
    ensure!(
        !command.chars().any(char::is_control) && crate::cli::clean(command) == command,
        "检查命令只能包含一行可见字符"
    );
    Ok(())
}

impl Desktop {
    pub(super) fn edit_check(&mut self, verify: bool) -> Result<()> {
        let project = self.project()?;
        let (revision, previous) = if verify {
            let draft = self.proposal.as_ref().context("没有待检查的改动")?;
            ensure!(
                draft.direction != Some(Direction::Undo),
                "请选择已完成且未应用的补丁"
            );
            let summary = project.summary(&draft.id)?;
            ensure!(
                summary.status != "publishing"
                    && (draft.direction.is_some()
                        || (summary.mode == flash::run::Mode::Verify
                            && summary.passed == Some(false))),
                "请先完成上次写入"
            );
            (Some((draft.id.clone(), draft.seq)), summary.check)
        } else {
            (None, self.check.clone())
        };
        let command =
            previous.unwrap_or_else(|| crate::cli::tui::check::suggestion(&project.root).into());
        self.sheet = Some(Sheet::Check(Check { revision, command }));
        Ok(())
    }

    pub(super) fn show_command(&mut self, command: String) -> Result<()> {
        validate(&command)?;
        let Some(Sheet::Check(form)) = self.sheet.take() else {
            anyhow::bail!("请先设置检查命令");
        };
        self.sheet = Some(Sheet::Approval(Check { command, ..form }));
        Ok(())
    }

    pub(super) fn approve(&mut self) -> Result<Option<Work>> {
        let Some(Sheet::Approval(check)) = self.sheet.take() else {
            anyhow::bail!("请先确认检查命令");
        };
        if let Some((id, seq)) = check.revision {
            let project = self.project()?.clone();
            ensure!(project.summary(&id)?.seq == seq, "补丁已更新，请重新审阅");
            self.messages
                .push(Message::Note(format!("检查补丁 · {}", check.command)));
            let job = Job::Verify {
                project,
                id,
                command: check.command,
                history: self.dialogue.clone(),
            };
            Ok(Some(Work::Run(Box::new(job), String::new())))
        } else {
            self.check = Some(check.command);
            Ok(None)
        }
    }
}
