use super::{Desktop, control, icon};
use crate::cli::desktop::review::Proposal;
use flash::{diff::FileDiff, project::Preview, run::Direction, workspace::Outcome};
use maud::{Markup, html};

fn totals(p: &Proposal) -> Markup {
    let added: usize = p.files.iter().map(|f| f.added).sum();
    let removed: usize = p.files.iter().map(|f| f.removed).sum();
    html! {span.counts { span.add {"+" (added)} span.remove {"−" (removed)} }}
}

fn hunk(line: &str) -> Option<(usize, usize)> {
    let mut parts = line.strip_prefix("@@ ")?.split_whitespace();
    let start = |range: &str| range.split(',').next()?.parse::<usize>().ok();
    Some((
        start(parts.next()?.strip_prefix('-')?)?,
        start(parts.next()?.strip_prefix('+')?)?,
    ))
}

fn numbered(patch: &str) -> Markup {
    // Avoid expanding a pathological diff into millions of DOM nodes. Keep
    // every byte of the patch available for inspection in the fallback.
    if patch.len() > 1024 * 1024 || patch.lines().take(10001).count() > 10000 {
        return html! {pre.large-diff {(patch)}};
    }
    let mut pos = None;
    let mut width = 2usize;
    let rows = patch
        .lines()
        .skip(1)
        .filter_map(|line| {
            if let Some(bounds) = hunk(line) {
                pos = Some(bounds);
                return Some(("hunk", None, None, line));
            }
            let Some((old, new)) = &mut pos else {
                return if line.starts_with("--- ") || line.starts_with("+++ ") {
                    None
                } else {
                    Some(("meta", None, None, line))
                };
            };
            let advance = |n: &mut usize| {
                let value = *n;
                *n += 1;
                Some(value)
            };
            let (kind, before, after) = match line.as_bytes().first() {
                Some(b'+') => ("insert", None, advance(new)),
                Some(b'-') => ("delete", advance(old), None),
                Some(b' ') => ("context", advance(old), advance(new)),
                _ => ("meta", None, None),
            };
            width = width.max(before.max(after).unwrap_or(1).max(1).ilog10() as usize + 1);
            Some((kind, before, after, line))
        })
        .collect::<Vec<_>>();
    let label = |pos: Option<usize>| pos.map_or_else(String::new, |n| n.to_string());
    html! {
        pre {
            @for (kind,before,after,line) in rows {
                @if before.is_some() || after.is_some() {
                    @let gutter=format!("{:>width$} {:>width$}",label(before),label(after));
                    span class=(kind) data-lines=(gutter) {(line) "\n"}
                } @else {
                    span class=(kind) {(line) "\n"}
                }
            }
        }
    }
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
            (numbered(&file.patch))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_both_line_numbers_even_for_code_that_looks_like_a_header() {
        let diff = "diff --git a/file b/file\n--- a/file\n+++ b/file\n@@ -8,2 +12,2 @@\n same\n--- comment\n+++ addition\n\\ No newline at end of file\n@@ -100 +105 @@\n abc";
        let result = numbered(diff).into_string();
        assert!(result.contains("data-lines=\"  8  12\""));
        assert!(result.contains("class=\"delete\" data-lines=\"  9    \">--- comment"));
        assert!(result.contains("class=\"insert\" data-lines=\"     13\">+++ addition"));
        assert!(result.contains("data-lines=\"100 105\""));
        assert!(!result.contains("a/file"));
    }
}
