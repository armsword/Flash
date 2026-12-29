//! A review is tied to one journal revision. The WebView cannot supply a
//! path, an operation or a patch when it asks to confirm a write.
use super::{Desktop, Message, Sheet};
use anyhow::{Context, Result, ensure};
use flash::{
    diff::FileDiff,
    project::{Preview, Project},
    review::Summary,
    run::{Direction, Mode, State},
};

pub(super) struct Proposal {
    pub id: String,
    pub seq: usize,
    pub files: Vec<FileDiff>,
    pub direction: Option<Direction>,
    pub passed: Option<bool>,
}

impl Proposal {
    pub fn draft(&self) -> Option<String> {
        (self.direction != Some(Direction::Undo)).then(|| self.id.clone())
    }

    fn load(project: &Project, run: &Summary) -> Result<Option<Self>> {
        if run.tree == run.base {
            return Ok(None);
        }
        // A question about a draft runs read-only. Review the original
        // proposal, not the question that inherited it.
        let id = if run.mode == Mode::Ask {
            let Some(parent) = &run.parent else {
                return Ok(None);
            };
            &parent.id
        } else {
            &run.id
        };
        let review = project.review(id, None)?;
        ensure!(
            review.run.tree == run.tree && review.run.base == run.base,
            "补丁已变化，请重新打开原任务"
        );
        let direction = match review.run.status {
            _ if review.run.mode == Mode::Demo => None,
            "applied" => Some(Direction::Undo),
            "verified" | "unverified" => Some(Direction::Apply),
            "publishing" => State::from(&project.read(id, None)?)?.publishing,
            _ => None,
        };
        Ok(Some(Self {
            id: id.clone(),
            seq: review.run.seq,
            direction,
            files: review.files,
            passed: review.run.passed,
        }))
    }
}

impl Desktop {
    pub(super) fn project(&self) -> Result<&Project> {
        self.example
            .as_ref()
            .map(|(_, project)| project)
            .or(self.library.project.as_ref())
            .context("请先打开 Git 项目")
    }

    pub(super) fn changes(&mut self, run: &Summary) -> Result<()> {
        let previous = self.proposal.take();
        self.proposal = Proposal::load(self.project()?, run)?;
        self.show_diff = self
            .proposal
            .as_ref()
            .is_some_and(|next| self.show_diff || previous.is_none_or(|old| old.id != next.id));
        Ok(())
    }

    fn preview(&self) -> Result<Preview> {
        let project = self.project()?;
        let proposal = self.proposal.as_ref().context("没有待审阅的改动")?;
        let direction = proposal.direction.context("请先完成任务")?;
        ensure!(
            project.summary(&proposal.id)?.seq == proposal.seq,
            "任务已更新，请从历史记录重新打开"
        );
        project.preview(&proposal.id, direction)
    }

    pub(super) fn confirm_change(&mut self) -> Result<()> {
        self.sheet = Some(Sheet::Confirm(self.preview()?));
        Ok(())
    }

    pub(super) fn publish(&mut self) -> Result<()> {
        let Some(Sheet::Confirm(preview)) = self.sheet.take() else {
            anyhow::bail!("请先确认要写入的文件");
        };
        let now = self.preview()?;
        ensure!(
            preview.id == now.id && preview.direction == now.direction && preview.ready,
            "请重新审阅文件"
        );
        if !now.ready {
            self.sheet = Some(Sheet::Confirm(now));
            return Ok(());
        }
        let project = self.project()?;
        // The store checks the actual checkout again while publishing.
        let result = project.publish(&now.id, now.direction);
        let updated = project.summary(&now.id)?;
        self.changes(&updated)?;
        if self.library.latest.as_ref().is_some_and(|r| r.id == now.id) {
            self.library.latest = Some(updated);
        }
        self.library.refresh(&self.home, 24)?;
        result?;
        self.messages.push(Message::Note(
            match now.direction {
                Direction::Apply => "已写入项目，可在改动面板撤销",
                Direction::Undo => "已撤销本次改动",
            }
            .into(),
        ));
        Ok(())
    }
}
