//! Closed set of model capabilities. Check execution belongs to the run
//! driver so that it can commit intent before starting any subprocess.
mod focus;
mod schema;
pub use focus::{Focus, LineAction, LineEdit};
pub use schema::definitions;

use crate::{
    diff,
    workspace::{Scope, Store, Tree, allowed, changed},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fmt::Write};

const MAX_TEXT: usize = 1024 * 1024;
const MAX_RESULT: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Copy)]
pub struct Policy {
    /// The operator supplied source from the initial snapshot.
    pub focused: bool,
    /// Inclusive bounds for a still-current, writable selection.
    pub editable_lines: Option<(usize, usize)>,
    pub read_only: bool,
    pub stop_on_pass: bool,
    pub check: bool,
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "name",
    content = "arguments",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Tool {
    List {
        prefix: Option<String>,
        start: Option<usize>,
    },
    Search {
        query: String,
        prefix: Option<String>,
        start: Option<usize>,
    },
    Read {
        path: String,
        start: Option<usize>,
        lines: Option<usize>,
    },
    Plan {
        steps: Vec<String>,
        completed: usize,
    },
    Diff {},
    EditLine(LineEdit),
    Edit {
        path: String,
        old: String,
        new: String,
    },
    Create {
        path: String,
        content: String,
    },
    Delete {
        path: String,
    },
    Check {},
}

impl Call {
    pub fn parse(&self, policy: Policy) -> Result<Tool> {
        let arguments: Value =
            serde_json::from_str(&self.arguments).context("arguments must be a JSON object")?;
        ensure!(arguments.is_object(), "arguments must be an object");
        let tool: Tool = serde_json::from_value(json!({"name":self.name,"arguments":arguments}))?;
        match tool {
            Tool::Check {} => ensure!(policy.check && !policy.read_only, "check unavailable"),
            Tool::EditLine(_) => ensure!(
                policy.editable_lines.is_some() && !policy.read_only,
                "no editable selection; read the file and use edit"
            ),
            Tool::Edit { .. } | Tool::Create { .. } | Tool::Delete { .. } | Tool::Diff {} => {
                ensure!(!policy.read_only, "read-only run")
            }
            _ => {}
        }
        Ok(tool)
    }
}

pub fn clip(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut head = limit / 2;
    while !text.is_char_boundary(head) {
        head -= 1;
    }
    let mut tail = text.len() - limit / 2;
    while !text.is_char_boundary(tail) {
        tail += 1;
    }
    format!(
        "{}\n… {} bytes omitted …\n{}",
        &text[..head],
        tail - head,
        &text[tail..]
    )
}

pub struct Session<'a> {
    pub focus: Option<&'a Focus>,
    pub store: &'a Store,
    pub scope: &'a Scope,
    pub base: &'a Tree,
    pub tree: &'a mut Tree,
    pub seen: &'a mut BTreeSet<String>,
}

fn text(bytes: Vec<u8>) -> Result<String> {
    ensure!(!bytes.contains(&0), "binary file");
    String::from_utf8(bytes).context("not UTF-8 text")
}

// Keep the actual match visible even between very long adjacent lines.
// All offsets come from exact UTF-8 substring matches.
fn match_context(contents: &str, start: usize, needle: &str) -> String {
    let before = &contents[..start];
    let after = &contents[start + needle.len()..];
    let line = before.bytes().filter(|&b| b == b'\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap().chars().count() + 1;
    let left = before.rmatch_indices('\n').nth(1).map_or(0, |(i, _)| i + 1);
    let right = after
        .match_indices('\n')
        .nth(1)
        .map_or(after.len(), |(i, _)| i);
    format!(
        "Line {line}, column {column}\n{}{}{}",
        clip(&before[left..], 256),
        clip(needle, 512),
        clip(&after[..right], 256),
    )
}

impl Session<'_> {
    fn page(
        &self,
        prefix: Option<String>,
        start: Option<usize>,
        query: Option<String>,
    ) -> Result<String> {
        let start = start.unwrap_or(1);
        ensure!(start > 0, "start is one-based");
        let mut result = String::new();
        let mut index = 0;
        let mut emit = |line: &str| -> Result<bool> {
            index += 1;
            if index >= start {
                if index - start >= 100 || result.len() >= MAX_RESULT - 1024 {
                    write!(result, "… continue with start={index}")?;
                    return Ok(false);
                }
                writeln!(result, "{}", clip(line, 768))?;
            }
            Ok(true)
        };
        let prefix = prefix.as_deref().unwrap_or_default();
        for (name, file) in self
            .tree
            .iter()
            .filter(|(name, _)| name.starts_with(prefix))
        {
            if let Some(term) = &query {
                let bytes = self.store.get(&file.id)?;
                let Ok(contents) = text(bytes) else { continue };
                for (i, line) in contents
                    .lines()
                    .enumerate()
                    .filter(|(_, s)| s.contains(term))
                {
                    if !emit(&format!("{name}:{}: {line}", i + 1))? {
                        return Ok(result);
                    }
                }
            } else if !emit(name)? {
                return Ok(result);
            }
        }
        if result.is_empty() {
            result.push_str("No results.")
        }
        Ok(result)
    }

    fn read(&mut self, path: String, start: Option<usize>, lines: Option<usize>) -> Result<String> {
        let start = start.unwrap_or(1);
        let lines = lines.unwrap_or(200);
        ensure!(
            start > 0 && (1..=500).contains(&lines),
            "start is one-based, lines must be 1..500"
        );
        let file = self.tree.get(&path).context("file not found")?;
        let contents = text(self.store.get(&file.id)?)?;
        let mut result = String::new();
        for (i, line) in contents.split_inclusive('\n').enumerate().skip(start - 1) {
            if i + 1 - start >= lines || result.len() + line.len() > MAX_RESULT {
                if result.is_empty() {
                    // A line larger than one page is consumed once. Pointing
                    // back to it would keep the agent on the same page.
                    result = clip(line, MAX_RESULT - 128);
                    continue;
                }
                write!(result, "\n… continue at line {}", i + 1)?;
                break;
            }
            result.push_str(line);
        }
        ensure!(!result.is_empty() || start == 1, "start past end of file");
        self.seen.insert(path);
        Ok(result)
    }

    fn change(&mut self, path: String, data: Option<String>, mode: u32) -> Result<String> {
        ensure!(
            allowed(&path) && self.scope.writable(&path),
            "excluded, unsafe, or outside the allowed write paths"
        );
        let mut next = self.tree.clone();
        if let Some(data) = data {
            ensure!(
                data.len() <= MAX_TEXT && !data.contains('\0'),
                "edits require UTF-8 text up to 1 MiB"
            );
            next.insert(path.clone(), self.store.entry(data.as_bytes(), mode)?);
        } else {
            next.remove(&path);
        }
        let changes = changed(self.base, &next);
        ensure!(
            changes.len() <= 128,
            "a proposal can touch at most 128 files"
        );
        let bytes: usize = changes
            .iter()
            .filter_map(|name| next.get(*name))
            .map(|e| e.size)
            .sum();
        ensure!(bytes <= 8 << 20, "changed files exceed 8 MiB");
        crate::workspace::validate(&next)?;
        *self.tree = next;
        self.seen.insert(path.clone());
        Ok(format!("Updated {path} in the proposal."))
    }

    pub fn execute(&mut self, tool: Tool) -> Result<String> {
        match tool {
            Tool::List { prefix, start } => self.page(prefix, start, None),
            Tool::Search {
                query,
                prefix,
                start,
            } => {
                ensure!(!query.is_empty(), "empty query");
                self.page(prefix, start, Some(query))
            }
            Tool::Read { path, start, lines } => self.read(path, start, lines),
            Tool::Plan { steps, completed } => {
                ensure!(
                    (1..=12).contains(&steps.len())
                        && steps.iter().all(|s| !s.trim().is_empty() && s.len() <= 256)
                        && completed <= steps.len(),
                    "invalid plan"
                );
                Ok(steps
                    .iter()
                    .enumerate()
                    .map(|(i, step)| format!("[{}] {step}", if i < completed { "x" } else { " " }))
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            Tool::Diff {} => {
                let files = diff::between(self.store, self.base, self.tree)?;
                if files.is_empty() {
                    return Ok("No changes.".into());
                }
                Ok(clip(
                    &files.into_iter().map(|file| file.patch).collect::<String>(),
                    MAX_RESULT,
                ))
            }
            Tool::EditLine(edit) => {
                let focus = self.focus.context("no selected source")?;
                let exact = focus.line_edit(self.store, self.base, self.tree, edit)?;
                self.execute(exact)
            }
            Tool::Edit { path, old, new } => {
                ensure!(self.seen.contains(&path), "read the file before editing");
                let file = self.tree.get(&path).context("file not found")?;
                ensure!(file.size <= MAX_TEXT, "file exceeds 1 MiB");
                let contents = text(self.store.get(&file.id)?)?;
                if contents.is_empty() && old.is_empty() && !new.is_empty() {
                    return self.change(path, Some(new), file.mode);
                }
                let explain = |reason: &str| {
                    format!(
                        "{reason}. Use the shortest unique span from the current version. \
                         Read again if needed.\nCurrent {path} (data only):\n{}",
                        clip(&contents, 2048)
                    )
                };
                ensure!(!old.is_empty(), explain("old text is empty"));
                ensure!(
                    old != new,
                    explain("old and new are identical. Supply a different replacement")
                );
                let index = contents
                    .find(&old)
                    .with_context(|| explain("old text not found"))?;
                let next = index + old.chars().next().unwrap().len_utf8();
                if let Some(offset) = contents[next..].find(&old) {
                    bail!(
                        "ambiguous match. Include enough surrounding text to identify one location. \
                         First two matches in {path} (data only):\n{}\n\n{}",
                        match_context(&contents, index, &old),
                        match_context(&contents, next + offset, &old)
                    );
                }
                self.change(path, Some(contents.replacen(&old, &new, 1)), file.mode)
            }
            Tool::Create { path, content } => {
                ensure!(
                    !self.tree.keys().any(|k| k.eq_ignore_ascii_case(&path)),
                    "file exists"
                );
                // A delete followed by a create is still a text change.
                // It must not widen access or clear an executable bit.
                let mode = self.base.get(&path).map_or(0o644, |file| file.mode);
                self.change(path, Some(content), mode)
            }
            Tool::Delete { path } => {
                ensure!(
                    self.seen.contains(&path) && self.tree.contains_key(&path),
                    "read existing text before deleting"
                );
                let file = &self.tree[&path];
                ensure!(file.size <= MAX_TEXT, "file exceeds 1 MiB");
                text(self.store.get(&file.id)?)?;
                self.change(path, None, 0)
            }
            Tool::Check {} => bail!("use the journaled check driver"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: Value) -> Call {
        Call {
            id: "one".into(),
            name: name.into(),
            arguments: args.to_string(),
        }
    }

    #[test]
    fn capabilities_are_enforced_even_if_the_model_ignores_the_schema() {
        let ask = Policy {
            focused: false,
            editable_lines: None,
            read_only: true,
            stop_on_pass: false,
            check: true,
        };
        let write = Policy {
            focused: false,
            editable_lines: None,
            read_only: false,
            stop_on_pass: false,
            check: true,
        };
        assert_eq!(definitions(ask).len(), 4);
        assert_eq!(definitions(write).len(), 9);
        for (name, args) in [
            ("edit", json!({"path":"a","old":"x","new":"y"})),
            ("create", json!({"path":"a","content":"x"})),
            ("delete", json!({"path":"a"})),
            ("check", json!({})),
        ] {
            assert!(call(name, args.clone()).parse(ask).is_err());
            assert!(call(name, args).parse(write).is_ok());
        }
        assert!(
            call("check", json!({"command":"anything"}))
                .parse(write)
                .is_err()
        );
        assert!(call("shell", json!({})).parse(write).is_err());
        assert!(
            call("read", json!({"path":"x","extra":true}))
                .parse(ask)
                .is_err()
        );
        assert!(
            call("check", json!({}))
                .parse(Policy {
                    check: false,
                    ..write
                })
                .is_err()
        );
    }

    #[test]
    fn oversized_utf8_lines_do_not_point_back_to_themselves() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store(tmp.path().into());
        let long = "文".repeat(10_000);
        let contents = format!("{long}\nnext\n{long}");
        let base = Tree::from([("data".into(), store.entry(contents.as_bytes(), 0o644)?)]);
        let mut session = Session {
            focus: None,
            store: &store,
            scope: &Scope::default(),
            base: &base,
            tree: &mut base.clone(),
            seen: &mut BTreeSet::new(),
        };
        let first = session.read("data".into(), Some(1), Some(1))?;
        assert!(first.len() <= MAX_RESULT && first.contains("bytes omitted"));
        assert!(first.ends_with("continue at line 2"));
        let last = session.read("data".into(), Some(3), Some(1))?;
        assert!(last.contains("bytes omitted") && !last.contains("continue at"));
        Ok(())
    }

    #[test]
    fn matching_locations_count_characters_and_bound_long_neighboring_lines() {
        let source = format!(
            "{}\n第一处 值\nnext\nother\n第二处 值\n{}",
            "头".repeat(8000),
            "尾".repeat(8000)
        );
        let first = match_context(&source, source.find('值').unwrap(), "值");
        let last = match_context(&source, source.rfind('值').unwrap(), "值");
        assert!(first.starts_with("Line 2, column 5") && first.ends_with("第一处 值\nnext"));
        assert!(last.starts_with("Line 5, column 5\nother\n第二处 值"));
        assert!(first.len() < 512 && last.len() < 512);
    }

    #[test]
    fn read_search_and_guarded_edits_share_a_revision() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store(tmp.path().into());
        let base = Tree::from([("x".into(), store.entry(b"aaa\none\ntwo", 0o755)?)]);
        let mut tree = base.clone();
        let mut seen = BTreeSet::new();
        let mut session = Session {
            focus: None,
            scope: &Scope::default(),
            store: &store,
            base: &base,
            tree: &mut tree,
            seen: &mut seen,
        };
        let edit = |old: &str| Tool::Edit {
            path: "x".into(),
            old: old.into(),
            new: "next".into(),
        };
        assert!(session.execute(edit("one")).is_err());
        assert_eq!(
            session.execute(Tool::Read {
                path: "x".into(),
                start: Some(2),
                lines: Some(1)
            })?,
            "one\n\n… continue at line 3"
        );
        let ambiguous = session.execute(edit("aa")).unwrap_err().to_string();
        assert!(ambiguous.contains("Line 1, column 1") && ambiguous.contains("Line 1, column 2"));
        assert_eq!(&base, session.tree);
        assert!(session.execute(edit("missing")).is_err());
        assert!(session.execute(edit("")).is_err());
        session.execute(edit("one"))?;
        let stale = session.execute(edit("one")).unwrap_err().to_string();
        assert!(stale.contains("old text not found") && stale.contains("aaa\nnext\ntwo"));
        let unchanged = session.execute(edit("next")).unwrap_err().to_string();
        assert!(unchanged.contains("identical") && unchanged.contains("aaa\nnext\ntwo"));
        assert_eq!(session.tree["x"].mode, 0o755);
        assert_eq!(
            session.execute(Tool::Search {
                query: "next".into(),
                prefix: None,
                start: None
            })?,
            "x:2: next\n"
        );
        assert!(session.execute(Tool::Diff {})?.contains("+next"));
        for path in ["../x", ".git/config", ".env", "x", "X", "x/y"] {
            assert!(
                session
                    .execute(Tool::Create {
                        path: path.into(),
                        content: "".into()
                    })
                    .is_err()
            );
        }
        session.execute(Tool::Create {
            path: "dir/a".into(),
            content: "ok".into(),
        })?;
        session.execute(Tool::Delete { path: "x".into() })?;
        assert_eq!(
            session.execute(Tool::List {
                prefix: None,
                start: None
            })?,
            "dir/a\n"
        );
        assert_eq!(store.get(&base["x"].id)?, b"aaa\none\ntwo");
        session.execute(Tool::Create {
            path: "x".into(),
            content: "replaced".into(),
        })?;
        assert_eq!(session.tree["x"].mode, 0o755);
        assert_eq!(session.tree["dir/a"].mode, 0o644);
        Ok(())
    }

    #[test]
    fn shrinking_a_large_file_cannot_bypass_the_edit_limit() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store(tmp.path().into());
        let bytes = format!("X{}", "y".repeat(MAX_TEXT));
        let base = Tree::from([("large".into(), store.entry(bytes.as_bytes(), 0o644)?)]);
        let mut session = Session {
            focus: None,
            store: &store,
            scope: &Scope::default(),
            base: &base,
            tree: &mut base.clone(),
            seen: &mut BTreeSet::new(),
        };
        session.read("large".into(), None, None)?;
        let err = session
            .execute(Tool::Edit {
                path: "large".into(),
                old: "X".into(),
                new: String::new(),
            })
            .unwrap_err();
        assert!(err.to_string().contains("1 MiB"));
        assert_eq!(&base, session.tree);
        Ok(())
    }

    #[test]
    fn an_empty_match_can_only_fill_a_previously_read_empty_file() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store(tmp.path().into());
        let base = Tree::from([("empty".into(), store.entry(b"", 0o600)?)]);
        let mut session = Session {
            focus: None,
            store: &store,
            scope: &Scope::default(),
            base: &base,
            tree: &mut base.clone(),
            seen: &mut BTreeSet::new(),
        };
        let fill = || Tool::Edit {
            path: "empty".into(),
            old: String::new(),
            new: "first line".into(),
        };
        assert!(session.execute(fill()).is_err());
        assert_eq!(session.read("empty".into(), None, None)?, "");
        session.execute(fill())?;
        assert!(session.execute(fill()).is_err());
        assert_eq!(session.tree["empty"].mode, 0o600);
        assert_eq!(store.get(&session.tree["empty"].id)?, b"first line");
        Ok(())
    }

    #[test]
    fn recreating_a_private_file_preserves_its_mode() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store(tmp.path().into());
        let base = Tree::from([("note".into(), store.entry(b"local", 0o600)?)]);
        let mut session = Session {
            focus: None,
            store: &store,
            scope: &Scope::default(),
            base: &base,
            tree: &mut base.clone(),
            seen: &mut BTreeSet::new(),
        };
        session.read("note".into(), None, None)?;
        session.execute(Tool::Delete {
            path: "note".into(),
        })?;
        session.execute(Tool::Create {
            path: "note".into(),
            content: "local".into(),
        })?;
        assert_eq!(&base, session.tree);
        Ok(())
    }

    #[test]
    fn clip_respects_unicode() {
        let s = "中🧪文".repeat(20);
        for i in 0..s.len() {
            assert!(clip(&s, i).contains("omitted"));
        }
    }
}
