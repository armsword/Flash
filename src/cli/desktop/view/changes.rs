use super::{Desktop, control, icon};
use crate::cli::desktop::review::Proposal;
use flash::{diff::FileDiff, project::Preview, run::Direction, workspace::Outcome};
use maud::{Markup, html};

fn totals(p: &Proposal) -> Markup {
    let added: usize = p.files.iter().map(|f| f.added).sum();
    let removed: usize = p.files.iter().map(|f| f.removed).sum();
    html! {span.counts { span.add {"+" (added)} span.remove {"−" (removed)} }}
}

fn file(file: &FileDiff, first: bool) -> Markup {
    html! {
        details.patch open[first] {
            summary {
                (icon("right"))
                span.cut title=(file.path) {(file.path)}
                .spacer {}
                span.counts {span.add {"+" (file.added)} span.remove {"−" (file.removed)}}
            }
            pre {
                @for line in file.patch.lines().skip(1) {
                    @let class = if line.starts_with("@@") { "hunk" }
                        else if line.starts_with("+++") || line.starts_with("---") { "meta" }
                        else if line.starts_with('+') {"insert"}
                        else if line.starts_with('-') {"delete"}
                        else { "context" };
                    span class=(class) {(line) "\n"}
                }
            }
        }
    }
}

impl Desktop {
    pub(super) fn diff_toggle(&self) -> Markup {
        html! {
            @if let Some(p)=&self.proposal {
                button.diff-toggle.active[self.show_diff] data-do="diff" title="查看改动" {
                    (icon("diff")) "改动" (totals(p))
                }
            }
        }
    }

    pub(super) fn diff(&self) -> Markup {
        let Some(proposal) = &self.proposal else {
            return html! {};
        };
        if !self.show_diff {
            return html! {};
        }
        let undo = proposal.direction == Some(Direction::Undo);
        html! {
            .diff-head {
                strong {"文件改动"} small {(proposal.files.len()) " 个文件"}
                .spacer {}
                (control("diff","close","收起改动"))
            }
            .diff-scroll {
                @for (i,f) in proposal.files.iter().enumerate() {
                    (file(f, i==0 || proposal.files.len()<=3))
                }
            }
            .diff-actions {
                .verdict {
                    @if self.library.latest.as_ref().is_some_and(|s|s.mode==flash::run::Mode::Demo) {
                        @if proposal.passed==Some(true) {(icon("check")) "示例测试通过 · 未写入项目"}
                        @else {"仅供演示"}
                    }
                    @else if undo { (icon("check")) "已应用到项目" }
                    @else if proposal.direction.is_none() {"任务未完成，暂时不能应用"}
                    @else {
                        @match proposal.passed {
                            Some(true) => {(icon("check")) "检查通过"}
                            Some(false) => {span.error {"检查未通过"}}
                            None => {"尚未运行检查"}
                        }
                    }
                }
                @if proposal.direction==Some(Direction::Apply) {
                    button.secondary data-do="verify" {"检查"}
                }
                @if proposal.direction.is_some() {
                    button.primary data-do="review" {
                        @if undo {"撤销改动…"} @else {"应用到项目…"}
                    }
                }
            }
        }
    }
}

pub(super) fn confirm(app: &Desktop, preview: &Preview) -> Markup {
    let undo = preview.direction == Direction::Undo;
    html! {
        h2 #dialog-title {
            @if !preview.ready {"项目文件有冲突"}
            @else if preview.recovering {"继续上次中断的操作？"}
            @else if undo {"撤销这次改动？"}
            @else {"应用到项目？"}
        }
        @if !preview.ready {
            p {"以下文件在审阅期间发生了变化。Flash 没有写入新的内容。"}
        } @else {
            p {
                @if let Some(repo) = &app.library.project { (repo.root.display()) }
            }
            @if !undo && app.proposal.as_ref().is_none_or(|p|p.passed!=Some(true)) {
                .warning {"此版本尚未通过检查。"}
            }
        }
        .plans {
            @for f in &preview.files {
                .plan {
                    @match &f.outcome {
                        Outcome::Conflict(_) => {span.error {"冲突"}}
                        Outcome::AlreadyWritten => {small {"已写入"}}
                        Outcome::Ready => {small {
                            (match f.action { "create"=>"新增", "delete"=>"删除", _=>"修改" })
                        }}
                    }
                    span {(f.path)}
                }
            }
        }
        .actions {
            button.secondary data-do="dismiss" {"取消"}
            @if preview.ready {
                button.primary data-do="publish" { @if undo {"确认撤销"} @else {"确认写入"} }
            } @else {
                button.secondary data-do="review" {"重新检查冲突"}
            }
        }
    }
}
