use super::editor::Editor;
use anyhow::Result;
use crossterm::event::{KeyCode as K, KeyEvent};
use flash::{project::Project, workspace::path_candidates};

#[derive(Default)]
pub struct Files {
    index: Option<Vec<(String, String)>>,
    pub matches: Vec<String>,
    pub selected: usize,
    dismissed: Option<String>,
}

impl Files {
    pub fn refresh(
        &mut self,
        editor: &Editor,
        project: &Project,
        draft: Option<&str>,
    ) -> Result<()> {
        let Some(query) = editor.mention() else {
            *self = Self::default();
            return Ok(());
        };
        self.search(query, project, draft)
    }

    pub fn search(&mut self, query: &str, project: &Project, draft: Option<&str>) -> Result<()> {
        if self.dismissed.as_deref() == Some(query) {
            return Ok(());
        }
        self.dismissed = None;
        if self.index.is_none() {
            let paths = if let Some(id) = draft {
                let s = project.summary(id)?;
                project.store.load(&s.tree)?.into_keys().collect()
            } else {
                path_candidates(&project.root)?
            };
            self.index = Some(
                paths
                    .into_iter()
                    .filter(|p| !p.contains('"'))
                    .map(|p| (p.to_lowercase(), p))
                    .collect(),
            );
        }
        self.selected = 0;
        let needle = query.to_lowercase();
        let mut candidates = vec![];
        for (name, path) in self.index.as_ref().unwrap() {
            if *path == query {
                self.matches.clear();
                return Ok(());
            }
            if let Some(pos) = name.find(&needle) {
                let rank = if pos == 0 {
                    0
                } else if name.as_bytes()[pos - 1] == b'/' {
                    1
                } else {
                    2
                };
                candidates.push((rank, path.len(), path));
            }
        }
        candidates.sort_unstable();
        self.matches = candidates
            .into_iter()
            .take(40)
            .map(|(_, _, p)| p.clone())
            .collect();
        Ok(())
    }

    pub fn key(&mut self, editor: &mut Editor, key: KeyEvent) -> bool {
        let n = self.matches.len();
        if n == 0 {
            return false;
        }
        match key.code {
            K::Up => self.selected = (self.selected + n - 1) % n,
            K::Down => self.selected = (self.selected + 1) % n,
            K::Tab | K::Enter => {
                editor.complete_mention(&self.matches[self.selected]);
                *self = Self::default();
            }
            K::Esc => {
                self.dismissed = editor.mention().map(Into::into);
                self.matches.clear();
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers as M;
    #[test]
    fn completion_filters_sensitive_names_and_preserves_the_rest_of_a_prompt() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let home = tempfile::tempdir()?;
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(dir.path())
                .status()?
                .success()
        );
        for name in ["two words", "secret.key", ".env", "private", "two.txt"] {
            std::fs::write(dir.path().join(name), "")?;
        }
        std::fs::write(dir.path().join(".gitignore"), "private\n")?;
        let project = Project::open(dir.path(), home.path())?;
        let mut e = Editor::new("检查 @");
        let mut files = Files::default();
        files.refresh(&e, &project, None)?;
        assert_eq!(files.matches, ["two.txt", "two words", ".gitignore"]);
        e.insert("TWO");
        files.refresh(&e, &project, None)?;
        files.key(&mut e, KeyEvent::new(K::Down, M::NONE));
        files.key(&mut e, KeyEvent::new(K::Tab, M::NONE));
        assert_eq!(e.text(), "检查 @\"two words\" ");
        assert!(Editor::new("email@domain").mention().is_none());
        Ok(())
    }
}
