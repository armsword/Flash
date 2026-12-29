use super::{style::*, worker::Message};
use flash::tools::clip;
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub type Row = Line<'static>;
pub fn span(text: impl Into<String>, color: Color) -> Span<'static> {
    Span::styled(text.into(), Style::new().fg(color))
}

pub fn wrapped(out: &mut Vec<Row>, text: &str, width: u16, fg: Color) {
    let mut line = Line::default();
    let mut used = 0;
    let mut piece = String::new();
    let w = usize::from(width.max(2));
    for word in text.split_word_bounds() {
        if used > 0 && used + word.width() > w && word.width() <= w {
            out.push(Line::from(span(std::mem::take(&mut piece), fg)));
            used = 0;
            if word == " " {
                continue;
            }
        }
        for g in word.graphemes(true) {
            if used + g.width() > w {
                out.push(Line::from(span(std::mem::take(&mut piece), fg)));
                used = 0;
            }
            piece.push_str(g);
            used += g.width();
        }
    }
    line.push_span(span(piece, fg));
    out.push(line);
}

pub fn body(out: &mut Vec<Row>, text: &str, w: u16, color: Color) {
    let trimmed = super::super::clean(&clip(text, 64000)).replace('\t', "    ");
    for part in trimmed.lines() {
        wrapped(out, part, w, color);
    }
}

pub fn answer(out: &mut Vec<Row>, text: &str, w: u16) {
    out.push(Line::default());
    out.push(Line::styled("◆  Flash", bold(MINT)));
    super::markdown::render(out, text, w);
}

fn tool(name: &str) -> &str {
    match name {
        "list" => "列出文件",
        "read" => "读取",
        "search" => "搜索",
        "plan" => "计划",
        "check" => "检查",
        "edit" | "edit_line" => "修改",
        "create" => "新建",
        "delete" => "删除",
        "diff" => "差异",
        _ => name,
    }
}

pub fn row(out: &mut Vec<Row>, message: &Message, w: u16) {
    match message {
        Message::User(text) => {
            out.push(Line::default());
            out.push(Line::styled("›  你", bold(PEACH)));
            body(out, text, w, TEXT);
            out.push(Line::default());
        }
        Message::Answer(text) => answer(out, text, w),
        Message::Note(text) => {
            out.push(Line::default());
            body(out, text, w, SOFT);
        }
        Message::Problem(text) => {
            out.push(Line::default());
            body(out, text, w, RED);
        }
        Message::Tool {
            name,
            target,
            ok,
            detail,
        } => {
            let color = if *ok { MINT } else { RED };
            let title = tool(name);
            let detail_target = if name == "plan" {
                detail
                    .lines()
                    .find(|line| line.contains("[ ]"))
                    .unwrap_or("计划已更新")
            } else {
                target
            };
            let target = fit(detail_target, w.saturating_sub(title.width() as u16 + 6));
            out.push(Line::from(vec![
                span(if *ok { "  ✓  " } else { "  ×  " }, color),
                span(format!("{}  ", single(title)), SOFT),
                span(target, MUTED),
            ]));
            if !*ok {
                let detail = detail.lines().find(|s| !s.trim().is_empty()).unwrap_or("");
                out.push(Line::from(span(fit(&format!("     {detail}"), w), RED)));
            }
        }
    }
}

/// Committed messages are immutable. Reflow them only on resize. Replace
/// the transient tail in place without adding it twice on completion.
#[derive(Default)]
pub struct Layout {
    width: u16,
    count: usize,
    committed: usize,
    tail: String,
    lines: Vec<Row>,
}

impl Layout {
    pub fn update(
        &mut self,
        messages: &[Message],
        partial: &str,
        width: u16,
        scroll: &mut usize,
    ) -> &[Row] {
        if self.width != width || messages.len() < self.count {
            *self = Self {
                width,
                ..Self::default()
            };
        }
        if messages.len() == self.count && self.tail == partial {
            return &self.lines;
        }
        let old_height = self.lines.len();
        self.lines.truncate(self.committed);
        for message in &messages[self.count..] {
            row(&mut self.lines, message, width);
        }
        self.committed = self.lines.len();
        self.count = messages.len();
        self.tail.clear();
        if !partial.is_empty() {
            self.tail.push_str(partial);
            answer(&mut self.lines, partial, width);
        }
        if *scroll != 0 {
            // A reader above the live edge keeps the same message on screen.
            *scroll = scroll
                .saturating_add(self.lines.len())
                .saturating_sub(old_height);
        }
        &self.lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_text_is_replaced_and_scroll_position_is_stable() {
        let mut layout = Layout::default();
        let mut messages = vec![Message::User("User".into())];
        let mut scroll = 0;
        let n = layout.update(&messages, "partial", 48, &mut scroll).len();
        scroll = 1;
        let m = layout
            .update(&messages, "partial\nmore", 48, &mut scroll)
            .len();
        assert_eq!(n + 1, m);
        assert_eq!(scroll, 2);
        messages.push(Message::Answer("new answer".into()));
        let final_lines = layout.update(&messages, "", 48, &mut scroll);
        let visible = final_lines
            .iter()
            .map(|row| row.to_string())
            .collect::<String>();
        assert!(!visible.contains("partial"));
        assert_eq!(visible.matches("new answer").count(), 1);
        assert_eq!(scroll, 1);
        assert_eq!(layout.update(&messages, "", 48, &mut scroll).len(), n);
        assert!(
            layout
                .update(&messages, "", 12, &mut scroll)
                .iter()
                .all(|row| row.width() <= 12)
        );
    }
}
