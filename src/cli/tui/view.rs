use super::{app::App, style::*, transcript::span};
use flash::run::Mode;
use ratatui::{Frame, layout::Rect, text::Line};
use unicode_width::UnicodeWidthStr;

fn scroll_marker(f: &mut Frame<'_>, area: Rect, first: usize, total: usize) {
    let height = usize::from(area.height);
    if height < 2 || height >= total {
        return;
    }
    let size = (height * height / total).max(1);
    let top = (first * (height - size) + (total - height) / 2) / (total - height);
    let color = if first + height < total { MINT } else { MUTED };
    for row in top..top + size {
        put(f, area.right() + 1, area.y + row as u16, 1, "▏", color);
    }
}

impl App {
    fn header(&self, f: &mut Frame<'_>, x: u16, w: u16) {
        let name = self
            .project
            .as_ref()
            .and_then(|p| p.root.file_name())
            .map_or_else(|| "自由对话".into(), |s| s.to_string_lossy());
        let model = self
            .profile
            .as_ref()
            .map_or("未配置模型", |p| p.config().model.as_str());
        let space = w.saturating_sub(20).min(w / 2);
        let model = if let Some(level) = self
            .profile
            .as_ref()
            .and_then(|p| p.config().reasoning_effort.as_ref())
        {
            let label = fit(crate::cli::providers::effort_label(level), space / 2);
            let prefix = fit(model, space.saturating_sub(3 + label.width() as u16));
            fit(&format!("{prefix} · {label}"), space)
        } else {
            fit(model, space)
        };
        let end = x + w - model.width() as u16;
        let title = fit(&name, end.saturating_sub(x + 15));
        let line = Line::from(vec![
            span("ϟ ", PEACH),
            span("FLASH", MINT),
            span("   /   ", LINE),
            span(title, TEXT),
        ]);
        rich(f, x, 1, w, &line);
        put(f, end, 1, w, &model, SOFT);
        put(f, x, 2, w, &"─".repeat(w as usize), LINE);
    }

    fn welcome(&self, f: &mut Frame<'_>, rect: Rect) {
        if rect.height < 3 {
            return;
        }
        let tall = rect.height >= 11 && rect.width >= BRAND_WIDTH;
        let w = rect.width.min(BRAND_WIDTH + 3);
        let x = rect.x + (rect.width - w) / 2;
        let top = rect.y + rect.height.saturating_sub(if tall { 11 } else { 5 }) / 2;
        if tall {
            brand(f, x, top);
        }
        let y = top + if tall { 7 } else { 0 };
        let editing = !self.editor.text().is_empty();
        let (title, description) = if self.profile.is_none() {
            ("连接你的模型", "选择服务并填写密钥，或稍后再配置。")
        } else if self.project.is_none() {
            (
                "想聊点什么？",
                "当前没有打开项目。用 /open 路径连接 Git 仓库。",
            )
        } else if editing {
            ("想在这个项目里做什么？", "用 @ 引用文件。按 Ctrl+J 换行。")
        } else {
            ("想在这个项目里做什么？", "输入任务，或从下面的示例开始。")
        };
        put(f, x, y, w, title, bold(TEXT));
        if y + 1 < rect.bottom() {
            put(f, x, y + 1, w, description, MUTED);
        }
        if !editing && y + 3 < rect.bottom() {
            let right = if w >= 48 { "  Tab 填入" } else { "  Tab" };
            let choice = self.starter();
            let text = fit(choice, w.saturating_sub(right.width() as u16 + 3));
            let line = Line::from(vec![span("›  ", PEACH), span(text, SOFT)]);
            rich(f, x, y + 3, w, &line);
            put(
                f,
                x + w - right.width() as u16,
                y + 3,
                right.width() as u16,
                right,
                MINT,
            );
            if y + 5 < rect.bottom() {
                for i in 0..3 {
                    let selected = i == self.starter_index;
                    put(
                        f,
                        x + i as u16 * 3,
                        y + 5,
                        2,
                        "━━",
                        if selected { MINT } else { LINE },
                    );
                }
                put(f, x + 11, y + 5, w - 11, "← → 切换", MUTED);
            }
        }
    }

    pub fn draw(&mut self, f: &mut Frame<'_>) {
        if small(f, 12) {
            return;
        }
        let area = f.area();
        let w = (area.width - if area.width < 66 { 4 } else { 8 }).min(108);
        let x = (area.width - w) / 2;
        self.header(f, x, w);
        let footer = area.height - 2;
        self.input_width = w - 7;
        let (lines, index, cursor) = self.editor.layout(self.input_width);
        let rows = (lines.len().min((area.height / 4).min(7) as usize)) as u16;
        let top = footer - rows - 2;
        let menu = self.menu();
        let paths = &self.files.matches;
        let suggestions = !paths.is_empty() || !menu.is_empty();
        let count = paths
            .len()
            .max(menu.len())
            .min(top.saturating_sub(5).clamp(1, 7) as usize);
        let end = top.saturating_sub(if suggestions { count as u16 + 1 } else { 1 });
        let mut bottom = end;
        if suggestions && end > 3 {
            bottom -= 1;
            let (label, selected, total) = if paths.is_empty() {
                ("命令", self.choice % menu.len(), menu.len())
            } else {
                ("项目文件", self.files.selected, paths.len())
            };
            let position = format!("{:02} / {total:02}", selected + 1);
            put(f, x + 2, bottom, w - 16, label, SOFT);
            if paths.is_empty() && w >= 51 {
                put(f, x + 10, bottom, w - 22, "输入名称或中文关键词筛选", MUTED);
            }
            put(f, x + w - 9, bottom, 7, &position, MINT);
        }
        let rect = Rect::new(x + 2, 3, w - 4, bottom.saturating_sub(3));
        self.page = usize::from(rect.height.saturating_sub(1));
        let mut can_scroll = false;
        if self.rows.is_empty() && self.busy.is_none() {
            self.scroll = 0;
            if !suggestions {
                self.welcome(f, rect);
            }
        } else {
            let partial = self.busy.as_ref().map_or("", |b| b.partial.as_str());
            let rows = self
                .rendered
                .update(&self.rows, partial, rect.width, &mut self.scroll);
            self.scroll = self
                .scroll
                .min(rows.len().saturating_sub(rect.height as usize));
            let start = rows
                .len()
                .saturating_sub(rect.height as usize + self.scroll);
            can_scroll = rows.len() > usize::from(rect.height);
            scroll_marker(f, rect, start, rows.len());
            for (i, line) in rows
                .iter()
                .skip(start)
                .take(rect.height as usize)
                .enumerate()
            {
                if let Some(bg) = line.style.bg {
                    fill(f, Rect::new(rect.x, rect.y + i as u16, rect.width, 1), bg);
                }
                rich(f, rect.x, rect.y + i as u16, rect.width, line);
            }
        }
        let status = if !self.hint.is_empty() {
            (self.hint.clone(), PEACH)
        } else if let Some(b) = &self.busy {
            let elapsed = b.start.elapsed();
            let glyph = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"]
                [(elapsed.as_millis() / 85 % 10) as usize];
            let label = if b.partial.is_empty() {
                &b.label
            } else {
                "回复中"
            };
            (
                format!("{glyph}  {label}   {}s   Esc 中断", elapsed.as_secs()),
                MINT,
            )
        } else if self.scroll != 0 {
            (format!("↑  距底部 {} 行   Esc 返回", self.scroll), MUTED)
        } else if self.draft.is_some() {
            (
                "●  待审阅   Ctrl+G 查看补丁   Ctrl+O 执行记录".into(),
                PEACH,
            )
        } else if self.latest.is_some() {
            ("Ctrl+O  查看执行记录".into(), MUTED)
        } else {
            (String::new(), MUTED)
        };
        if !paths.is_empty() {
            let selected = self.files.selected;
            let start = selected.saturating_sub(count.saturating_sub(1));
            for (i, path) in paths.iter().enumerate().skip(start).take(count) {
                let y = end + (i - start) as u16;
                let on = i == selected;
                if on {
                    fill(f, Rect::new(x, y, w, 1), ACTIVE);
                }
                put(f, x + 2, y, 2, "@", MUTED);
                put(f, x + 5, y, w - 7, path, if on { MINT } else { TEXT });
            }
        } else if menu.is_empty() {
            put(f, x + 2, top - 1, w - 4, &status.0, status.1);
            if can_scroll && status.0.width() + 20 <= usize::from(w) {
                let key = if self.scroll == 0 {
                    "PgUp 回看"
                } else {
                    "PgDn 向下"
                };
                put(f, x + w - 11, top - 1, 9, key, MUTED);
            }
        } else {
            let selected = self.choice % menu.len();
            let start = selected.saturating_sub(count.saturating_sub(1));
            for (i, (key, description)) in menu.iter().enumerate().skip(start).take(count) {
                let y = end + (i - start) as u16;
                let on = i == selected;
                if on {
                    fill(f, Rect::new(x, y, w, 1), ACTIVE);
                }
                put(f, x + 2, y, 14, key, bold(if on { MINT } else { TEXT }));
                put(
                    f,
                    x + 17,
                    y,
                    w - 18,
                    description,
                    if on { TEXT } else { MUTED },
                );
            }
        }
        fill(f, Rect::new(x, top, w, rows + 2), PANEL);
        let mode = if self.project.is_none() {
            "对话"
        } else if self.mode == Mode::Ask {
            "只读"
        } else {
            "编程"
        };
        let color = if mode == "只读" { BLUE } else { MINT };
        for y in top..top + rows + 2 {
            put(f, x, y, 1, "▎", color);
        }
        put(f, x + 2, top + 1, 2, "›", bold(color));
        let start = index.saturating_sub(rows as usize - 1);
        for (i, line) in lines.iter().skip(start).take(rows as usize).enumerate() {
            put(f, x + 5, top + 1 + i as u16, self.input_width, line, TEXT);
        }
        if self.editor.text().is_empty() {
            let hint = if self.busy.is_some() {
                "可先写下下一条消息…"
            } else if self.profile.is_none() {
                "输入 /model 开始配置…"
            } else {
                if self.project.is_some() {
                    "输入消息，@ 引用文件，/ 查看命令…"
                } else {
                    "输入消息，或用 / 查看命令…"
                }
            };
            put(f, x + 5, top + 1, self.input_width, hint, MUTED);
        }
        f.set_cursor_position((x + 5 + cursor, top + 1 + (index - start) as u16));
        put(f, x + 2, footer, 5, mode, bold(color));
        let hint = if !paths.is_empty() {
            "↑↓ 选择   Tab 补全   Esc 收起"
        } else if !menu.is_empty() {
            "↑↓ 选择   Enter 确认   Esc 返回"
        } else if w < 65 {
            "Enter 发送   / 命令"
        } else if self.project.is_some() {
            "Shift+Tab 切换   Ctrl+J 换行   / 命令   Enter 发送"
        } else {
            "Ctrl+J 换行   / 命令   Enter 发送"
        };
        put(
            f,
            x + w - 2 - (hint.width() as u16).min(w - 10),
            footer,
            w - 10,
            hint,
            MUTED,
        );
    }
}
