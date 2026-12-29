//! Render Markdown into terminal cells. Keep links inert and treat even
//! parser-decoded entities as untrusted terminal input.
use super::{
    style::*,
    transcript::{Row, span},
};
use pulldown_cmark::{CodeBlockKind, Event as E, Options, Parser, Tag as T, TagEnd as End};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

struct Flow {
    rows: Vec<Row>,
    current: Row,
    used: usize,
    width: usize,
    indent: usize,
    gap: bool,
}

impl Flow {
    fn newline(&mut self) {
        if self.used != 0 {
            self.rows.push(std::mem::take(&mut self.current));
            self.used = 0;
        }
    }

    fn separate(&mut self) {
        self.newline();
        self.gap = !self.rows.is_empty();
    }

    fn push(&mut self, s: &str, style: Style) {
        if self.gap {
            self.rows.push(Line::default());
            self.gap = false;
        }
        let s = single(s);
        for word in s.split_word_bounds() {
            let n = word.width();
            if self.used > 0 && self.used + n > self.width && self.indent + n <= self.width {
                self.newline();
                if word == " " {
                    continue;
                }
            }
            for g in word.graphemes(true) {
                if self.used + g.width() > self.width {
                    self.newline();
                }
                if self.used == 0 && self.indent > 0 {
                    self.current.push_span(" ".repeat(self.indent));
                    self.used = self.indent;
                }
                if let Some(last) = self.current.spans.last_mut().filter(|s| s.style == style) {
                    last.content.to_mut().push_str(g);
                } else {
                    self.current.push_span(Span::styled(g.to_string(), style));
                }
                self.used += g.width();
            }
        }
    }

    fn block(&mut self, language: &str, text: &str) {
        self.separate();
        let diff = matches!(language, "diff" | "patch");
        let width = self.width - 4;
        let start = self.rows.len();
        let label = if language.is_empty() {
            "code"
        } else {
            language
        };
        self.push(&format!("  {}", fit(label, width as u16)), bold(BLUE));
        self.newline();
        for (i, line) in text.lines().enumerate() {
            let color = if diff && line.starts_with('+') {
                MINT
            } else if diff && line.starts_with('-') {
                RED
            } else if line.trim_start().starts_with("//") {
                MUTED
            } else {
                TEXT
            };
            let gutter = format!("{:>3}  ", i + 1);
            let gutter_width = gutter.len();
            let mut current = Line::from(span(gutter, MUTED));
            let mut used = gutter_width;
            let mut segment = String::new();
            for g in line.graphemes(true) {
                if used + g.width() > self.width - 1 {
                    current.push_span(span(std::mem::take(&mut segment), color));
                    self.rows.push(current);
                    current = Line::from(span("  ↳  ", MUTED));
                    used = 5;
                }
                segment.push_str(g);
                used += g.width();
            }
            current.push_span(span(segment, color));
            self.rows.push(current);
        }
        for line in &mut self.rows[start..] {
            if !line.spans.is_empty() {
                line.style = Style::new().bg(PANEL);
            }
        }
        self.separate();
    }
}

pub fn render(out: &mut Vec<Row>, text: &str, width: u16) {
    let text = crate::cli::clean(&flash::tools::clip(text, 64000)).replace('\t', "    ");
    let base = Style::new().fg(TEXT);
    let mut flow = Flow {
        rows: vec![],
        current: Line::default(),
        used: 0,
        width: usize::from(width.max(12)),
        indent: 0,
        gap: false,
    };
    let mut styles = vec![base];
    let mut links = vec![];
    let mut lists = Vec::<Option<u64>>::new();
    let mut block: Option<(String, String)> = None;
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES;
    for event in Parser::new_ext(&text, options) {
        let style = *styles.last().unwrap_or(&base);
        match event {
            E::Start(T::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Indented => String::new(),
                    CodeBlockKind::Fenced(s) => {
                        s.split_whitespace().next().unwrap_or_default().to_owned()
                    }
                };
                block = Some((lang, String::new()));
            }
            E::End(End::CodeBlock) => {
                if let Some((language, text)) = block.take() {
                    flow.block(&language, &text);
                }
            }
            E::Text(s) if block.is_some() => block.as_mut().unwrap().1.push_str(&s),
            E::Start(T::Heading { .. }) => {
                flow.separate();
                styles.push(bold(MINT));
            }
            E::End(End::Heading(_)) => {
                styles.pop();
                flow.newline();
            }
            E::Start(T::Strong) => styles.push(style.add_modifier(Modifier::BOLD)),
            E::Start(T::Emphasis) => styles.push(style.add_modifier(Modifier::ITALIC)),
            E::Start(T::Strikethrough) => styles.push(style.add_modifier(Modifier::CROSSED_OUT)),
            E::Start(T::Link { dest_url, .. } | T::Image { dest_url, .. }) => {
                links.push(dest_url);
                styles.push(style.fg(BLUE).add_modifier(Modifier::UNDERLINED));
            }
            E::End(End::Link | End::Image) => {
                styles.pop();
                if let Some(href) = links.pop()
                    && !href.is_empty()
                    && !flow.current.to_string().ends_with(&*href)
                {
                    flow.push(&format!(" ({href})"), Style::new().fg(MUTED));
                }
            }
            E::End(End::Strong | End::Emphasis | End::Strikethrough) => {
                styles.pop();
            }
            E::Text(s) | E::Html(s) | E::InlineHtml(s) => flow.push(&s, style),
            E::Code(s) => flow.push(&s, Style::new().fg(PEACH).bg(PANEL)),
            E::SoftBreak | E::HardBreak => flow.newline(),
            E::End(End::Paragraph) => flow.separate(),
            E::Start(T::BlockQuote(_)) => {
                flow.newline();
                flow.push("│ ", bold(BLUE));
                styles.push(Style::new().fg(SOFT));
            }
            E::End(End::BlockQuote(_)) => {
                styles.pop();
                flow.separate();
            }
            E::Start(T::List(index)) => {
                lists.push(index);
                flow.newline();
            }
            E::Start(T::Item) => {
                flow.newline();
                flow.indent = ((lists.len() - 1) * 2).min(flow.width / 2);
                let bullet = if let Some(Some(n)) = lists.last_mut() {
                    let s = format!("{n}. ");
                    *n = n.saturating_add(1);
                    s
                } else {
                    "• ".into()
                };
                flow.push(&bullet, Style::new().fg(MINT));
                flow.indent = (flow.indent + bullet.width()).min(flow.width / 2);
            }
            E::End(End::Item) => flow.newline(),
            E::End(End::List(_)) => {
                lists.pop();
                flow.indent = (lists.len() * 2).min(flow.width / 2);
                if lists.is_empty() {
                    flow.separate();
                }
            }
            E::TaskListMarker(checked) => {
                flow.push(if checked { "[✓] " } else { "[ ] " }, Style::new().fg(MINT))
            }
            E::Rule => {
                flow.newline();
                flow.push(&"─".repeat(flow.width), Style::new().fg(LINE));
                flow.newline();
            }
            E::Start(T::TableHead) => styles.push(bold(BLUE)),
            E::End(End::TableHead) => {
                styles.pop();
                flow.newline();
            }
            E::Start(T::TableCell) if flow.used != 0 => flow.push("  │  ", Style::new().fg(MUTED)),
            E::End(End::TableRow) => flow.newline(),
            E::End(End::Table) => flow.separate(),
            _ => {}
        }
    }
    flow.newline();
    out.extend(flow.rows);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wraps_code_and_inline_markup_without_executing_terminal_controls() {
        let mut rows = vec![];
        let tick = char::from(96);
        let fence = tick.to_string().repeat(3);
        let text = format!(
            "# 标题\n\n**不能折断**{tick}file.rs{tick} &#27;[2J\n\n1. 第一项\n2. 第二项\n\n{fence}rust\n    fn main() {{}}\n{}\n{fence}",
            "代码".repeat(24)
        );
        render(&mut rows, &text, 28);
        let visible = rows.iter().map(|r| r.to_string()).collect::<String>();
        assert!(!visible.contains(['*', '\u{1b}', tick]));
        assert!(visible.contains("1. 第一项") && visible.contains("2. 第二项"));
        assert_eq!(visible.matches('码').count(), 24);
        assert!(rows.iter().all(|r| r.width() <= 28));
        assert!(
            rows.iter()
                .any(|r| r.style.bg == Some(PANEL) && r.to_string().contains("    fn main"))
        );
        assert!(
            rows.iter()
                .flat_map(|r| &r.spans)
                .any(|s| s.content == "file.rs" && s.style.fg == Some(PEACH))
        );
    }
}
