//! A review always owns a run ID. Neither a newly created run nor a new
//! "latest" query can change the target between preview and confirmation.
use super::{
    screen::Screen,
    style::*,
    transcript::{Row, span, wrapped},
};
use anyhow::{Result, ensure};
use crossterm::event::{Event, KeyCode as K, KeyModifiers as M};
use flash::{
    diff::{self, FileDiff},
    project::Project,
    run::{Direction, Mode},
    workspace::Outcome,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::Color,
    text::{Line, Span},
};

pub struct Sheet {
    pub title: String,
    pub subtitle: String,
    pub rows: Vec<Row>,
    pub marks: Vec<usize>,
    pub offset: usize,
}

impl Sheet {
    pub fn new(title: String, subtitle: String) -> Self {
        Self {
            title,
            subtitle,
            rows: vec![],
            marks: vec![],
            offset: 0,
        }
    }
    pub fn width(f: &Frame<'_>) -> u16 {
        f.area().width.saturating_sub(4).min(128)
    }

    pub fn draw(&mut self, f: &mut Frame<'_>, hint: &str, tint: Color) -> usize {
        if small(f, 12) {
            return 0;
        }
        let w = Self::width(f);
        let area = f.area();
        let x = (area.width - w) / 2;
        let height = usize::from(area.height - 8);
        self.offset = self.offset.min(self.rows.len().saturating_sub(height));
        let position = format!(
            "{} / {}",
            (self.offset + height).min(self.rows.len()),
            self.rows.len()
        );
        put(
            f,
            x,
            1,
            w.saturating_sub(position.len() as u16 + 1),
            &self.title,
            bold(TEXT),
        );
        put(f, x + w - position.len() as u16, 1, w, &position, MUTED);
        put(f, x, 2, w, &self.subtitle, SOFT);
        put(f, x, 3, w, &"─".repeat(w as usize), LINE);
        for (i, line) in self.rows.iter().skip(self.offset).take(height).enumerate() {
            let y = i as u16 + 4;
            if let Some(bg) = line.style.bg {
                fill(f, Rect::new(x, y, w, 1), bg);
            }
            rich(f, x, y, w, line);
        }
        put(f, x, area.height - 3, w, hint, bold(tint));
        put(
            f,
            x,
            area.height - 2,
            w,
            if w >= 60 {
                "↑↓ 滚动   PgUp / PgDn 翻页   Tab 下一节   Esc 返回对话"
            } else {
                "↑↓ 滚动   Tab 跳转   Esc 返回"
            },
            MUTED,
        );
        height
    }
    pub fn navigate(&mut self, key: K, page: usize) {
        let next = match key {
            K::Up | K::Char('k') => self.offset.saturating_sub(1),
            K::Down | K::Char('j') => self.offset.saturating_add(1),
            K::PageUp => self.offset.saturating_sub(page.saturating_sub(1)),
            K::PageDown | K::Char(' ') => self.offset.saturating_add(page.saturating_sub(1)),
            K::Home | K::Char('g') => 0,
            K::End | K::Char('G') => self.rows.len(),
            K::Tab => self
                .marks
                .iter()
                .copied()
                .find(|&n| n > self.offset)
                .unwrap_or(0),
            K::BackTab => self
                .marks
                .iter()
                .copied()
                .rev()
                .find(|&n| n < self.offset)
                .unwrap_or(0),
            _ => return,
        };
        self.offset = next.min(self.rows.len().saturating_sub(page));
    }
}

fn patch_rows(sheet: &mut Sheet, files: &[FileDiff], w: u16) {
    sheet.marks.clear();
    sheet.rows.clear();
    for file in files {
        sheet.marks.push(sheet.rows.len());
        let counts = format!("  +{}  −{}", file.added, file.removed);
        let name = fit(&file.path, w.saturating_sub(counts.len() as u16 + 2));
        sheet.rows.push(
            Line::from(vec![
                Span::styled(format!("  {name}"), bold(TEXT)),
                span(counts, MINT),
            ])
            .style(ratatui::style::Style::new().bg(PANEL)),
        );
        let mut hunk = false;
        for raw in file.patch.lines().skip(1) {
            if !hunk && (raw.starts_with("--- ") || raw.starts_with("+++ ")) {
                continue;
            }
            hunk |= raw.starts_with("@@");
            let ink = match raw.chars().next() {
                Some('+') => MINT,
                Some('-') => RED,
                Some('@') => BLUE,
                _ => {
                    if hunk {
                        SOFT
                    } else {
                        PEACH
                    }
                }
            };
            let cleaned = super::super::clean(raw).replace('\t', "    ");
            let len = sheet.rows.len();
            wrapped(&mut sheet.rows, &cleaned, w.saturating_sub(5), ink);
            for (i, line) in sheet.rows[len..].iter_mut().enumerate() {
                line.spans
                    .insert(0, span(if i == 0 { "  " } else { "   ↳ " }, MUTED));
            }
        }
        sheet.rows.push(Line::default());
    }
}

pub async fn review(
    screen: &mut Screen,
    project: &Project,
    id: &str,
    requested: Option<Direction>,
) -> Result<Option<Direction>> {
    let run = project.summary(id)?;
    ensure!(run.base != run.tree, "这次任务没有文件改动");
    let requested = if run.status == "publishing" && requested.is_none() {
        flash::run::State::from(&project.read(id, None)?)?.publishing
    } else {
        requested
    };
    let reverse = requested == Some(Direction::Undo);
    let dir = requested.unwrap_or(Direction::Apply);
    let (from, to) = if reverse {
        (&run.tree, &run.base)
    } else {
        (&run.base, &run.tree)
    };
    let files = diff::between(
        &project.store,
        &project.store.load(from)?,
        &project.store.load(to)?,
    )?;
    let title = if reverse {
        "撤销预览"
    } else {
        "代码变更"
    };
    let verdict = match run.passed {
        Some(true) => "检查通过",
        Some(false) => "检查失败",
        None => "未验证",
    };
    let title = format!("{title}   {} 个文件  ·  {verdict}", files.len());
    let mut sheet = Sheet::new(title, format!("{}  ·  {}", run.id, single(&run.goal)));
    let can_publish = matches!(run.mode, Mode::Propose | Mode::Verify)
        && (matches!(run.status, "verified" | "unverified" | "publishing")
            || reverse && run.status == "applied");
    let mut confirm = requested.is_some() && can_publish;
    let mut width = 0;
    let mut check = can_publish;
    let mut conflict = None;
    loop {
        if check {
            let preview = project.preview(id, dir)?;
            conflict = preview.files.iter().find_map(|file| match &file.outcome {
                Outcome::Conflict(_) => Some(format!("文件有冲突，未写入 · {}", file.path)),
                _ => None,
            });
            check = false;
        }
        let (hint, tint) = if let Some(msg) = conflict.as_deref() {
            (msg, RED)
        } else if !can_publish {
            if run.mode == Mode::Demo {
                ("离线演示 · 仅供查看", SOFT)
            } else if run.status == "applied" {
                ("已写入工作区 · /undo 可撤销", SOFT)
            } else {
                ("此任务尚不能应用，请先完成任务", PEACH)
            }
        } else if confirm && run.status == "publishing" {
            if reverse {
                ("撤销中断 · Y 继续撤销   N 取消", PEACH)
            } else {
                ("写入中断 · Y 继续写入   N 取消", PEACH)
            }
        } else if confirm && reverse {
            ("Y 确认撤销   N 取消", PEACH)
        } else if confirm && run.passed != Some(true) {
            ("尚未验证 · Y 仍然应用   N 取消", PEACH)
        } else if confirm {
            ("Y 确认写入工作区   N 取消", PEACH)
        } else {
            ("A 应用补丁   Esc 继续修改", MINT)
        };
        let mut page = 0;
        screen.draw(|f| {
            let w = Sheet::width(f);
            if w != width && w >= 36 {
                patch_rows(&mut sheet, &files, w);
                width = w;
            }
            page = sheet.draw(f, hint, tint);
        })?;
        let Event::Key(key) = screen.next().await? else {
            continue;
        };
        match key.code {
            K::Esc | K::Char('q' | 'n' | 'N') => return Ok(None),
            K::Char('c') if key.modifiers.contains(M::CONTROL) => return Ok(None),
            K::Char('a' | 'A') if can_publish && !reverse && page > 0 => {
                check = true;
                confirm = true;
            }
            K::Char('y' | 'Y')
                if confirm
                    && conflict.is_none()
                    && page > 0
                    && !key.modifiers.contains(M::CONTROL) =>
            {
                // publish preflights again after acquiring the journal lock.
                project.publish(id, dir)?;
                return Ok(Some(dir));
            }
            code => sheet.navigate(code, page),
        }
    }
}

pub async fn details(screen: &mut Screen, project: &Project, id: &str) -> Result<()> {
    let items = project.read(id, None)?;
    let summary = flash::review::Summary::new(id, &items)?;
    let steps = flash::review::steps(&items);
    let title = format!(
        "执行记录   {} 次请求 · {} 次工具调用",
        summary.requests, summary.tools
    );
    let usage = if summary.reported == 0 {
        "未上报用量".into()
    } else {
        format!(
            "输入 {} · 输出 {} token",
            summary.usage.prompt_tokens, summary.usage.completion_tokens
        )
    };
    let mut sheet = Sheet::new(title, format!("{id}   {}   {usage}", summary.model));
    let mut width = 0;
    loop {
        let mut page = 0;
        screen.draw(|f| {
            let w = Sheet::width(f);
            if w != width && w >= 36 {
                sheet.marks.clear();
                sheet.rows.clear();
                for step in &steps {
                    if matches!(step.kind.as_str(), "request" | "checking" | "done") {
                        continue;
                    }
                    if step.kind == "assistant" && step.title.ends_with("tool calls") {
                        continue;
                    }
                    let tint = match step.ok {
                        Some(true) => MINT,
                        Some(false) => RED,
                        None => BLUE,
                    };
                    sheet.marks.push(sheet.rows.len());
                    let header = format!(" #{:02}  {}   {}", step.seq, step.kind, step.title);
                    sheet
                        .rows
                        .push(Line::styled(fit(&header, w), bold(tint).bg(PANEL)));
                    super::transcript::body(&mut sheet.rows, &step.detail, w, TEXT);
                    sheet.rows.push(Line::default());
                }
                width = w;
            }
            page = sheet.draw(f, "按 Tab 查看下一项输出", MINT);
        })?;
        let Event::Key(key) = screen.next().await? else {
            continue;
        };
        match key.code {
            K::Esc | K::Char('q') => return Ok(()),
            K::Char('c' | 'o') if key.modifiers.contains(M::CONTROL) => return Ok(()),
            code => sheet.navigate(code, page),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_diff_wraps_at_character_boundaries_without_losing_patch_content() {
        let mut sheet = Sheet::new("title".into(), "detail".into());
        let files = [FileDiff {
            path: "中.txt".into(),
            added: 1,
            removed: 1,
            patch: format!(
                "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-old\n+{}\n",
                "好".repeat(80)
            ),
        }];
        patch_rows(&mut sheet, &files, 42);
        let content = sheet.rows.iter().map(|s| s.to_string()).collect::<String>();
        assert!(content.contains("-old") && content.contains("+好"));
        assert_eq!(content.matches('好').count(), 80);
        assert!(sheet.rows.iter().all(|row| row.width() <= 42));
    }
}
