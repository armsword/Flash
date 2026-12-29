//! Ordinary conversations have no Git checkout. Only completed question /
//! answer pairs enter the local log. Temporary conversations never do.
use super::{Desktop, Message, library::Entry};
use anyhow::{Context, Result, ensure};
use flash::{journal::Journal, model::Config, profile::Auth, workspace::digest};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::Read,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
struct Exchange {
    config: Config,
    question: String,
    answer: String,
}

type Log = Journal<Exchange>;

#[derive(Default)]
pub(super) struct Session {
    pub id: Option<String>,
    seq: usize,
    pub temporary: bool,
}

fn directory(home: &Path) -> Result<PathBuf> {
    ensure!(home.is_absolute(), "请使用绝对路径作为 FLASH_HOME");
    let dir = home.join("chats");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let meta = fs::symlink_metadata(&dir)?;
    ensure!(
        meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
        "聊天目录必须是 0700"
    );
    Ok(dir)
}

fn existing(dir: &Path, id: &str) -> Result<PathBuf> {
    ensure!(
        id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "无效的会话编号"
    );
    let path = dir.join(id);
    let meta = fs::symlink_metadata(&path)?;
    ensure!(
        meta.is_file() && meta.permissions().mode() & 0o077 == 0,
        "会话文件必须是私有普通文件"
    );
    Ok(path)
}

pub(super) fn list(home: &Path, limit: usize) -> Result<Vec<Entry>> {
    let dir = directory(home)?;
    let mut paths = vec![];
    for file in fs::read_dir(&dir)? {
        let file = file?;
        if let Some(id) = file.file_name().to_str()
            && let Ok(path) = existing(&dir, id)
        {
            paths.push((file.metadata()?.modified()?, id.to_owned(), path));
        }
    }
    paths.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    let mut entries = vec![];
    for (_, id, path) in paths.into_iter().take(limit) {
        if let Ok(records) = Log::read(&path)
            && let (Some(first), Some(last)) = (records.first(), records.last())
        {
            entries.push(Entry {
                id,
                label: first.event.question.clone(),
                model: last.event.config.model.clone(),
                updated: last.at_ms,
                status: "answered",
            });
        }
    }
    Ok(entries)
}

impl Desktop {
    pub(super) fn temporary(&self) -> bool {
        self.chat.temporary
            || self
                .profile
                .as_ref()
                .is_some_and(|p| p.auth() == Auth::Session)
    }

    pub(super) fn remember_chat(&mut self, question: String, answer: String) -> Result<()> {
        self.dialogue.remember(&question, &answer);
        self.messages.push(Message::Answer(answer.clone()));
        if self.temporary() || answer.trim().is_empty() {
            return Ok(());
        }
        let config = self
            .profile
            .as_ref()
            .context("请连接模型")?
            .config()
            .clone();
        let dir = directory(&self.home)?;
        let (id, mut log) = if let Some(id) = &self.chat.id {
            let log = Log::open(&existing(&dir, id)?, false)?;
            ensure!(
                log.records().len() == self.chat.seq,
                "另一个窗口已更新会话，本轮未保存。请重新打开会话"
            );
            (id.clone(), log)
        } else {
            let mut bytes = [0; 16];
            File::open("/dev/urandom")?.read_exact(&mut bytes)?;
            let id = digest(&bytes)[..24].to_owned();
            let log = Log::open(&dir.join(&id), true)?;
            (id, log)
        };
        let written = log.append(Exchange {
            config,
            question,
            answer,
        })?;
        self.chat.seq = written.seq;
        self.library.entries.retain(|entry| entry.id != id);
        let entry = Entry {
            id: id.clone(),
            label: self.title().into(),
            model: written.event.config.model.clone(),
            updated: written.at_ms,
            status: "answered",
        };
        self.library.entries.insert(0, entry);
        self.chat.id = Some(id);
        Ok(())
    }

    pub(super) fn reopen_chat(&mut self, id: &str) -> Result<()> {
        let items = Log::read(&existing(&directory(&self.home)?, id)?)?;
        let first = &items.first().context("空会话")?.event.config;
        let endpoint = first.endpoint()?;
        for item in &items {
            ensure!(
                item.event.config.endpoint()? == endpoint,
                "会话中的模型服务发生了变化"
            );
        }
        self.reset();
        self.library.origin = Some(first.clone());
        self.chat.id = Some(id.to_owned());
        self.chat.seq = items.len();
        for item in items {
            let Exchange {
                question, answer, ..
            } = item.event;
            self.dialogue.remember(&question, &answer);
            self.messages.push(Message::User(question));
            self.messages.push(Message::Answer(answer));
        }
        Ok(())
    }
}
