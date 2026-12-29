//! A small, explicit source selection. Read it from a captured tree, never
//! from a live path. An incomplete range must not look like a complete one.
use super::{Tool, text};
use crate::workspace::{Store, Tree, allowed};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Focus {
    pub path: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineEdit {
    pub line: usize,
    pub action: LineAction,
    pub text: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineAction {
    Before,
    After,
    Replace,
}

impl FromStr for Focus {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        let (path, range) = value
            .rsplit_once(':')
            .context("use FILE:LINE or FILE:START-END")?;
        let (start, end) = range.split_once('-').unwrap_or((range, range));
        let focus = Self {
            path: path.into(),
            start: start.parse().context("invalid start line")?,
            end: end.parse().context("invalid end line")?,
        };
        focus.validate()?;
        Ok(focus)
    }
}

impl fmt::Display for Focus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.path, self.start)?;
        if self.end != self.start {
            write!(f, "-{}", self.end)?;
        }
        Ok(())
    }
}

impl Focus {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.path.len() <= 4096 && allowed(&self.path),
            "invalid focus path"
        );
        ensure!(
            self.start > 0 && self.end >= self.start && self.end - self.start < 200,
            "select 1..200 lines starting at line 1 or later"
        );
        Ok(())
    }

    pub fn excerpt(&self, store: &Store, tree: &Tree) -> Result<String> {
        Ok(self.selection(store, tree)?.0)
    }

    fn selection(&self, store: &Store, tree: &Tree) -> Result<(String, &'static str)> {
        self.validate()?;
        let entry = tree
            .get(&self.path)
            .context("focus file missing from snapshot")?;
        let contents = text(store.get(&entry.id)?)?;
        let newline = match contents.split_once('\n') {
            Some((first, _)) if first.ends_with('\r') => "\r\n",
            _ => "\n",
        };
        let mut lines = contents.split_inclusive('\n').skip(self.start - 1);
        let mut excerpt = String::new();
        for _ in self.start..=self.end {
            let line = lines
                .next()
                .context("focus range extends beyond the file")?;
            ensure!(excerpt.len() + line.len() <= 8192, "focus exceeds 8 KiB");
            excerpt.push_str(line);
        }
        Ok((excerpt, newline))
    }

    /// Lower a single-line suggestion to the ordinary exact edit. The
    /// caller still checks uniqueness, write permissions and size limits.
    pub fn line_edit(
        &self,
        store: &Store,
        base: &Tree,
        current: &Tree,
        edit: LineEdit,
    ) -> Result<Tool> {
        ensure!(
            base.get(&self.path) == current.get(&self.path),
            "selected source has changed; read the file and use edit"
        );
        let (old, newline) = self.selection(store, base)?;
        ensure!(
            (self.start..=self.end).contains(&edit.line),
            "line outside {self}"
        );
        let text = edit.text.trim_matches([' ', '\t']);
        ensure!(
            !text.is_empty() && !text.contains(['\r', '\n', '\0']),
            "supply one nonempty line without a line ending"
        );
        let mut new = String::new();
        for (index, original) in old.split_inclusive('\n').enumerate() {
            if index + self.start != edit.line {
                new.push_str(original);
                continue;
            }
            let line = original
                .strip_suffix("\r\n")
                .or_else(|| original.strip_suffix('\n'))
                .unwrap_or(original);
            let ending = &original[line.len()..];
            let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
            // A file without a final newline should keep that property.
            let separator = if ending.is_empty() { newline } else { ending };
            match edit.action {
                LineAction::Before => new.push_str(&format!("{indent}{text}{separator}{original}")),
                LineAction::After => {
                    new.push_str(&format!("{line}{separator}{indent}{text}{ending}"))
                }
                LineAction::Replace => new.push_str(&format!("{indent}{text}{ending}")),
            }
        }
        Ok(Tool::Edit {
            path: self.path.clone(),
            old,
            new,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_is_exact_and_never_silently_truncated() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store(tmp.path().into());
        let tree = Tree::from([
            (
                "a:b".into(),
                store.entry("first\r\n二\r\nlast".as_bytes(), 0o644)?,
            ),
            ("long".into(), store.entry(&[b'x'; 8193], 0o644)?),
            ("bin".into(), store.entry(b"a\0b", 0o644)?),
        ]);
        let excerpt = |s: &str| s.parse::<Focus>()?.excerpt(&store, &tree);
        assert_eq!(excerpt("a:b:2-3")?, "二\r\nlast");
        assert_eq!(excerpt("a:b:3")?, "last");
        for bad in [
            "file",
            "a:b:0",
            "a:b:3-2",
            "a:b:3-4",
            "a:b:1-201",
            ".env:1",
            "../a:1",
            "missing:1",
            "long:1",
            "bin:1",
        ] {
            assert!(excerpt(bad).is_err(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn line_edits_reuse_the_entire_frozen_span_and_preserve_whitespace() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store(tmp.path().into());
        let tree = Tree::from([(
            "file".into(),
            store.entry(b"fn\r\n\tcall();\r\n  last", 0o644)?,
        )]);
        let focus: Focus = "file:2-3".parse()?;
        let change = |current: &Tree, line, action, text: &str| -> Result<String> {
            let edit = LineEdit {
                line,
                action,
                text: text.into(),
            };
            let Tool::Edit { path, old, new } = focus.line_edit(&store, &tree, current, edit)?
            else {
                panic!("expected an exact text edit");
            };
            assert_eq!(path, "file");
            assert_eq!(old, "\tcall();\r\n  last");
            Ok(new)
        };
        use LineAction::*;
        assert_eq!(
            change(&tree, 2, Before, "  test();")?,
            "\ttest();\r\n\tcall();\r\n  last"
        );
        assert_eq!(change(&tree, 2, Replace, "test();")?, "\ttest();\r\n  last");
        assert_eq!(
            change(&tree, 3, After, "tail")?,
            "\tcall();\r\n  last\r\n  tail"
        );
        assert!(change(&tree, 1, Before, "wrong").is_err());
        assert!(change(&tree, 2, After, "one\ntwo").is_err());
        assert!(change(&Tree::new(), 2, Replace, "gone").is_err());
        Ok(())
    }
}
