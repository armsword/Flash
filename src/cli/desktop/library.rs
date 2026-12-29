//! Remember only explicitly chosen folders. Conversation data stays in the
//! existing project journals. Replaying a log never calls a model or a tool.
use super::{Desktop, Message, Sheet};
use crate::cli::tui::worker;
use anyhow::{Context, Result, ensure};
use flash::{
    model::Config,
    project::Project,
    review::Summary,
    run::{Mode, State},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub(super) struct Appearance {
    pub theme: Theme,
    pub collapsed: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Library {
    pub appearance: Appearance,
    pub recent: Vec<PathBuf>,
    active: bool,
    #[serde(skip)]
    pub project: Option<Project>,
    #[serde(skip)]
    pub entries: Vec<Entry>,
    #[serde(skip)]
    pub latest: Option<Summary>,
    #[serde(skip)]
    pub origin: Option<Config>,
}

pub(super) struct Entry {
    pub id: String,
    pub label: String,
    pub model: String,
    pub updated: u64,
    pub status: &'static str,
}

impl From<Summary> for Entry {
    fn from(run: Summary) -> Self {
        Self {
            id: run.id,
            label: run.goal,
            model: run.model,
            updated: run.updated_ms,
            status: run.status,
        }
    }
}

fn settings(home: &Path) -> Result<PathBuf> {
    let dir = home.join("settings");
    let meta = fs::symlink_metadata(&dir)?;
    ensure!(
        meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
        "配置目录访问权限错误"
    );
    Ok(dir.join("desktop.json"))
}

impl Library {
    fn load(home: &Path) -> Result<Self> {
        let path = settings(home)?;
        if let Ok(stat) = fs::symlink_metadata(&path) {
            ensure!(
                stat.is_file() && stat.len() < 65536 && stat.permissions().mode() & 0o077 == 0,
                "请检查桌面设置文件"
            );
            let mut data: Self =
                serde_json::from_slice(&fs::read(path)?).context("桌面设置损坏")?;
            data.recent.retain(|p| p.is_absolute());
            data.recent.truncate(6);
            return Ok(data);
        }
        Ok(Self::default())
    }

    fn save(&self, home: &Path) -> Result<()> {
        let path = settings(home)?;
        let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        serde_json::to_writer(file.as_file_mut(), self)?;
        file.persist(path)?;
        Ok(())
    }

    pub fn remember_appearance(&mut self, home: &Path, settings: Appearance) -> Result<()> {
        // Another window may have opened a different project since startup.
        let mut current = Self::load(home)?;
        current.appearance = settings;
        current.save(home)?;
        self.appearance = settings;
        Ok(())
    }

    pub fn clear_turn(&mut self) {
        self.latest = None;
        self.origin = None;
    }

    pub fn refresh(&mut self, home: &Path, limit: usize) -> Result<()> {
        self.entries.clear();
        if let Some(project) = &self.project {
            for id in project.ids()?.into_iter().take(limit) {
                if let Ok(run) = project.summary(&id) {
                    self.entries.push(run.into());
                }
            }
        } else {
            self.entries = super::chat::list(home, limit)?;
        }
        Ok(())
    }
}

pub(super) fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl Desktop {
    pub(super) fn startup(&mut self, dir: Option<PathBuf>) -> Result<()> {
        self.library = Library::load(&self.home)?;
        let path = if let Some(dir) = dir {
            let path = dir.canonicalize().context("找不到启动目录")?;
            path.ancestors()
                .any(|p| p.join(".git").exists())
                .then_some(path)
        } else {
            self.library
                .recent
                .first()
                .filter(|_| self.library.active)
                .cloned()
        };
        if let Some(path) = path {
            self.open(Some(&path))?;
        } else {
            self.library.refresh(&self.home, 24)?;
        }
        Ok(())
    }

    pub(super) fn open(&mut self, path: Option<&Path>) -> Result<()> {
        let project = path
            .map(|path| {
                Project::open(path, &self.home)
                    .with_context(|| format!("无法打开 {}，请选择本地 Git 项目", name(path)))
            })
            .transpose()?;
        self.reset();
        if let Some(repo) = &project {
            self.library.recent.retain(|p| p != &repo.root);
            self.library.recent.insert(0, repo.root.clone());
            self.library.recent.truncate(6);
        }
        self.library.active = project.is_some();
        self.library.project = project;
        self.library.refresh(&self.home, 24)?;
        self.library.save(&self.home)
    }

    pub(super) fn search(&mut self) -> Result<()> {
        self.library.refresh(&self.home, usize::MAX)?;
        self.sheet = Some(Sheet::Search);
        Ok(())
    }

    pub(super) fn restore(&mut self, id: &str) -> Result<()> {
        let Some(repo) = self.library.project.as_ref() else {
            return self.reopen_chat(id);
        };
        let items = repo.read(id, None)?;
        let state = State::from(&items)?;
        let summary = Summary::new(id, &items)?;
        let spec = state.spec;
        self.reset();
        self.mode = if spec.mode == Mode::Ask {
            Mode::Ask
        } else {
            Mode::Propose
        };
        if spec.mode != Mode::Demo {
            self.library.origin = Some(spec.provider.clone());
        }
        self.dialogue = spec.dialogue.clone().unwrap_or_default();
        for (question, answer) in self.dialogue.pairs() {
            self.messages.push(Message::User(question.into()));
            self.messages.push(Message::Answer(answer.into()));
        }
        self.messages.push(match spec.mode {
            Mode::Demo => Message::Note("离线演示 · 固定脚本".into()),
            Mode::Verify => Message::Note(format!("检查 · {}", spec.goal)),
            _ => Message::User(spec.goal.clone()),
        });
        self.messages.extend(worker::replay(&items));
        self.record(summary)
    }

    pub(super) fn record(&mut self, run: Summary) -> Result<()> {
        if run.mode != Mode::Demo
            && let Some(answer) = &run.answer
        {
            self.dialogue.remember(&run.goal, answer);
        }
        if run.mode == Mode::Demo
            && run.passed == Some(true)
            && run.answer.is_some()
            && let Some(Message::Answer(text)) = self.messages.last_mut()
        {
            *text = "问题出在整数除法。改成 `items.div_ceil(page_size)` 后，21 条记录会分成 3 页。整页和尾页两项测试都已通过。".into();
        }
        if let Some(reason) = &run.paused {
            self.catalog.clear();
            self.messages
                .push(Message::Problem(format!("已暂停 · {reason}")));
        }
        if run.mode == Mode::Verify
            && let Some(passed) = run.passed
        {
            self.messages.push(if passed {
                Message::Note("检查通过".into())
            } else {
                Message::Problem("检查未通过，展开检查记录可查看输出".into())
            });
        }
        self.changes(&run)?;
        self.library.latest = Some(run);
        if self.example.is_some() {
            Ok(())
        } else {
            self.library.refresh(&self.home, 24)
        }
    }
}
