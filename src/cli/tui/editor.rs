//! All offsets in the buffer are byte boundaries. All viewport coordinates
//! count displayed terminal cells. Never split a grapheme when moving.
use crossterm::event::{KeyCode as K, KeyEvent, KeyModifiers as M};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::style::single;

#[derive(Default)]
pub struct Editor {
    value: String,
    pos: usize,
}

impl Editor {
    pub fn new(text: &str) -> Self {
        Self {
            value: text.into(),
            pos: text.len(),
        }
    }
    pub fn text(&self) -> &str {
        &self.value
    }

    pub fn insert(&mut self, s: &str) {
        self.value.insert_str(self.pos, s);
        self.pos += s.len();
        self.snap_forward();
    }

    fn snap_forward(&mut self) {
        if self.pos == self.value.len() {
            return;
        }
        self.pos = self
            .value
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .find(|i| *i >= self.pos)
            .unwrap_or(self.value.len());
    }

    fn previous(&self) -> usize {
        self.value[..self.pos]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }
    fn next(&self) -> usize {
        self.pos
            + self.value[self.pos..]
                .graphemes(true)
                .next()
                .map_or(0, str::len)
    }
    fn word_left(&self) -> usize {
        self.value[..self.pos]
            .unicode_word_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }
    fn word_right(&self) -> usize {
        self.pos
            + self.value[self.pos..]
                .unicode_word_indices()
                .next()
                .map_or(self.value.len() - self.pos, |(i, s)| i + s.len())
    }
    fn remove_to(&mut self, p: usize) {
        let start = self.pos.min(p);
        self.value.drain(start..self.pos.max(p));
        self.pos = start;
        self.snap_forward();
    }
    pub fn key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(M::CONTROL);
        let word = key.modifiers.intersects(M::ALT | M::CONTROL);
        match key.code {
            K::Left => {
                self.pos = if word {
                    self.word_left()
                } else {
                    self.previous()
                }
            }
            K::Right => self.pos = if word { self.word_right() } else { self.next() },
            K::Home => self.pos = 0,
            K::End => self.pos = self.value.len(),
            K::Backspace => self.remove_to(if word {
                self.word_left()
            } else {
                self.previous()
            }),
            K::Delete => self.remove_to(self.next()),
            K::Char('a') if ctrl => self.pos = 0,
            K::Char('e') if ctrl => self.pos = self.value.len(),
            K::Char('k') if ctrl => self.value.truncate(self.pos),
            K::Char('u') if ctrl => self.remove_to(0),
            K::Char('w') if ctrl => self.remove_to(self.word_left()),
            K::Char('b') if ctrl => self.pos = self.previous(),
            K::Char('f') if ctrl => self.pos = self.next(),
            K::Char(c) if !word && !c.is_control() => self.insert(&single(&c.to_string())),
            _ => {}
        }
    }

    pub fn field(&self, width: u16, mask: bool) -> (String, u16) {
        let show = |s: &str| {
            if mask {
                "•".repeat(s.graphemes(true).count())
            } else {
                single(s)
            }
        };
        let left = show(&self.value[..self.pos]);
        let mut width_left = width.saturating_sub(1) as usize;
        let mut start = left.len();
        for (i, g) in left.grapheme_indices(true).rev() {
            if g.width() > width_left {
                break;
            }
            width_left -= g.width();
            start = i;
        }
        let mut visible = left[start..].to_owned();
        let pos = visible.width() as u16;
        visible.push_str(&show(&self.value[self.pos..]));
        (visible, pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_obeys_unicode_clusters_and_mask_never_leaks() {
        let mut e = Editor::new("前👩‍💻a\u{301}中");
        e.key(KeyEvent::new(K::Left, M::NONE));
        e.key(KeyEvent::new(K::Backspace, M::NONE));
        assert_eq!(e.text(), "前👩‍💻中");
        assert_eq!(e.field(12, true), ("•••".into(), 2));
        assert_eq!(e.field(4, false), ("👩‍💻中".into(), 2));
        e.key(KeyEvent::new(K::Backspace, M::NONE));
        e.insert("后");
        assert_eq!(e.text(), "前后中");
        e.key(KeyEvent::new(K::Char('u'), M::CONTROL));
        assert_eq!(e.text(), "中");
    }
}
