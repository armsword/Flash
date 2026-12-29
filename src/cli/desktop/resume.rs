use super::{Desktop, Job, Message, Sheet, Work, check};
use anyhow::{Context, Result, ensure};
use flash::run::{Driver, Mode, State};

pub(super) struct Restart {
    id: String,
    seq: usize,
    pub command: Option<String>,
    pub extra: usize,
    pub retry: bool,
}

impl Desktop {
    pub(super) fn resume(&mut self) -> Result<Option<Work>> {
        let run = self.library.latest.as_ref().context("请先选择一个任务")?;
        if run.status == "publishing" {
            self.confirm_change()?;
            return Ok(None);
        }
        ensure!(
            matches!(run.status, "paused" | "open" | "check_pending"),
            "任务已完成"
        );
        if let Some(command) = &run.check {
            check::validate(command)?;
        }
        let extra = if run.requests >= run.budget && matches!(run.mode, Mode::Ask | Mode::Propose) {
            ensure!(run.budget < 1000, "已达请求上限，请新建任务");
            30.min(1000 - run.budget)
        } else {
            0
        };
        let prompt = Restart {
            id: run.id.clone(),
            seq: run.seq,
            command: run.check.clone(),
            extra,
            retry: run.status == "check_pending",
        };
        let needs_approval = prompt.command.is_some() || prompt.extra > 0;
        self.sheet = Some(Sheet::Restart(prompt));
        if needs_approval {
            Ok(None)
        } else {
            self.restart().map(Some)
        }
    }

    pub(super) fn restart(&mut self) -> Result<Work> {
        let Some(Sheet::Restart(prompt)) = self.sheet.take() else {
            anyhow::bail!("请先选中暂停的任务");
        };
        // Acquire the journal lock after the user decides, then check the
        // exact revision and command again before appending a resume event.
        let project = self.project()?.clone();
        let mut log = project.writer(&prompt.id)?;
        let state = State::from(log.records())?;
        ensure!(
            log.records().len() == prompt.seq
                && !state.done
                && state.uncertain == prompt.retry
                && state.spec.check == prompt.command,
            "任务已变化，请重新打开历史记录"
        );
        let model = match state.spec.mode {
            Mode::Ask | Mode::Propose => {
                let profile = self.profile.as_ref().context("请先连接原来的模型")?;
                let config = &state.spec.provider;
                ensure!(
                    profile.config().model == config.model
                        && profile.config().structured == config.structured,
                    "请切回原模型 {} 和原工具模式",
                    config.model
                );
                Some(profile.with_model(config.clone())?.connect(&self.home)?)
            }
            Mode::Verify | Mode::Demo => None,
        };
        Driver {
            store: &project.store,
            log: &mut log,
            observer: &mut (),
        }
        .resume(prompt.extra, prompt.retry)?;
        self.messages.push(Message::Note("从保存的位置继续".into()));
        Ok(Work::Run(
            Box::new(Job::Resume {
                project,
                id: prompt.id,
                log,
                model,
            }),
            String::new(),
        ))
    }
}
