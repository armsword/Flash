use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::Line,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub const BG: Color = Color::Rgb(16, 20, 28);
pub const PANEL: Color = Color::Rgb(25, 32, 43);
pub const ACTIVE: Color = Color::Rgb(29, 55, 58);
pub const TEXT: Color = Color::Rgb(234, 239, 246);
pub const SOFT: Color = Color::Rgb(167, 183, 203);
pub const MUTED: Color = Color::Rgb(125, 146, 170);
pub const LINE: Color = Color::Rgb(57, 72, 89);
pub const MINT: Color = Color::Rgb(107, 229, 194);
pub const PEACH: Color = Color::Rgb(255, 176, 126);
pub const BLUE: Color = Color::Rgb(152, 191, 252);
pub const RED: Color = Color::Rgb(255, 137, 145);

pub fn indexed(c: Color) -> Color {
    Color::Indexed(match c {
        BG => 233,
        PANEL => 235,
        ACTIVE => 23,
        TEXT => 255,
        SOFT => 250,
        MUTED => 245,
        LINE => 239,
        MINT => 79,
        Color::Rgb(161, 249, 218) | Color::Rgb(137, 240, 209) => 122,
        Color::Rgb(86, 211, 187) | Color::Rgb(71, 191, 176) => 73,
        PEACH => 216,
        BLUE => 111,
        RED => 210,
        _ => return c,
    })
}

pub fn bold(c: Color) -> Style {
    Style::new().fg(c).add_modifier(Modifier::BOLD)
}

pub fn single(s: &str) -> String {
    super::super::clean(s).replace(['\n', '\t'], " ")
}

pub fn fit(s: &str, width: u16) -> String {
    let s = single(s);
    if s.width() <= usize::from(width) {
        return s;
    }
    let mut result = String::new();
    let mut used = 1;
    for grapheme in s.graphemes(true) {
        used += grapheme.width();
        if used > usize::from(width) {
            break;
        }
        result.push_str(grapheme);
    }
    if width > 0 {
        result.push('…');
    }
    result
}

pub fn fill(f: &mut Frame<'_>, area: Rect, c: Color) {
    let area = f.area().intersection(area);
    f.buffer_mut().set_style(area, Style::new().bg(c));
}

pub fn put(f: &mut Frame<'_>, x: u16, y: u16, w: u16, text: &str, style: impl Into<Style>) {
    let area = f.area();
    if y < area.bottom() && x < area.right() && w > 0 {
        let w = w.min(area.right() - x);
        f.buffer_mut()
            .set_stringn(x, y, fit(text, w), w as usize, style);
    }
}

pub fn rich(f: &mut Frame<'_>, x: u16, y: u16, w: u16, line: &Line<'_>) {
    let area = f.area();
    if y < area.bottom() && x < area.right() && w > 0 {
        f.buffer_mut().set_line(x, y, line, w.min(area.right() - x));
    }
}

pub fn center(f: &mut Frame<'_>, y: u16, text: &str, style: impl Into<Style>) {
    let width = f.area().width;
    let s = fit(text, width.saturating_sub(2));
    put(
        f,
        width.saturating_sub(s.width() as u16) / 2,
        y,
        width,
        &s,
        style,
    );
}

pub const BRAND_WIDTH: u16 = 51;

pub fn brand(f: &mut Frame<'_>, x: u16, y: u16) {
    let lightning = ["   ▟███▛", " ▗███▛  ", "███████▛", "  ▟██▘  ", " ▝▀     "];
    let letters = [
        "██████  ██       ▄███▄    ▄█████  ██   ██",
        "██      ██      ██   ██  ██       ██   ██",
        "█████   ██      ███████   ▀████▄  ███████",
        "██      ██      ██   ██       ██  ██   ██",
        "██      ██████  ██   ██  █████▀   ██   ██",
    ];
    let tones = [
        Color::Rgb(161, 249, 218),
        Color::Rgb(137, 240, 209),
        MINT,
        Color::Rgb(86, 211, 187),
        Color::Rgb(71, 191, 176),
    ];
    for (i, row) in letters.iter().enumerate() {
        put(f, x, y + i as u16, 8, lightning[i], PEACH);
        put(f, x + 10, y + i as u16, BRAND_WIDTH - 10, row, tones[i]);
    }
}

pub fn small(f: &mut Frame<'_>, min_height: u16) -> bool {
    let area = f.area();
    if area.width >= 40 && area.height >= min_height {
        return false;
    }
    center(f, area.height / 2, "Flash  ·  请放大窗口", bold(MINT));
    true
}
