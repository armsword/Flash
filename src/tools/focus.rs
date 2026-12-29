//! A small, explicit source selection. Read it from a captured tree, never
//! from a live path. An incomplete range must not look like a complete one.
use super::text;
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
        self.validate()?;
        let entry = tree
            .get(&self.path)
            .context("focus file missing from snapshot")?;
        let contents = text(store.get(&entry.id)?)?;
        let mut lines = contents.split_inclusive('\n').skip(self.start - 1);
        let mut excerpt = String::new();
        for _ in self.start..=self.end {
            let line = lines
                .next()
                .context("focus range extends beyond the file")?;
            ensure!(excerpt.len() + line.len() <= 8192, "focus exceeds 8 KiB");
            excerpt.push_str(line);
        }
        Ok(excerpt)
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
}
