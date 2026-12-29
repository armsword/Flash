//! Drive the same journal as the CLI. UI messages deliberately contain only
//! display text. A partial response never becomes an accepted chat turn.
use crate::cli::demo;
use anyhow::{Context, Result};
use flash::{
    model::{Chat, Model},
    project::Project,
    review::{Summary, target},
    run::{Dialogue, Driver, Event, Item, Log, Mode, Observer},
    tools::{Call, clip},
};
use tokio::sync::{mpsc, oneshot};

pub enum Message {
    User(String),
    Answer(String),
    Tool {
        name: String,
        target: String,
        ok: bool,
        detail: String,
    },
    Note(String),
    Problem(String),
}

pub enum Update {
    Partial(String),
    Row(Message),
    Status(String),
}

pub enum Outcome {
    Text(String),
    Recorded(Box<Summary>),
    Cancelled,
}

pub enum Job {
    Talk {
        client: Chat,
        history: Dialogue,
        goal: String,
    },
    Task {
        project: Project,
        client: Chat,
        spec: NewTurn,
    },
    Verify {
        project: Project,
        id: String,
        command: String,
        history: Dialogue,
    },
    Resume {
        project: Project,
        id: String,
        log: Log,
        model: Option<Chat>,
    },
    Demo(Project),
}

pub struct NewTurn {
    pub goal: String,
    pub config: flash::model::Config,
    pub history: Dialogue,
    pub draft: Option<String>,
    pub mode: Mode,
    pub check: Option<flash::project::TurnCheck>,
}

struct Reporter(mpsc::UnboundedSender<Update>);
impl Reporter {
    fn send(&self, update: Update) {
        let _ = self.0.send(update);
    }
}

impl Observer for Reporter {
    fn delta(&mut self, text: &str) {
        self.send(Update::Partial(text.into()));
    }
    fn committed(&mut self, item: &Item, call: Option<&Call>) {
        match &item.event {
            Event::Request { omitted, .. } => {
                if *omitted > 0 {
                    self.send(Update::Row(Message::Note(format!(
                        "为当前任务省略了 {omitted} 组旧工具记录"
                    ))));
                }
                self.send(Update::Status("思考中".into()));
            }
            Event::Assistant { reply, .. } => {
                self.send(Update::Row(Message::Answer(reply.text.clone())));
                self.send(Update::Status("使用工具".into()));
            }
            Event::CheckStarted { .. } => self.send(Update::Status("运行检查".into())),
            Event::RequestFailed {
                message,
                transient: true,
            } => {
                self.send(Update::Status(format!("连接中断 · {message}")));
            }
            Event::Result { output } => {
                let name = call.map_or("check", |c| c.name.as_str());
                let target = if let Some(check) = &output.check {
                    format!("{} ms", check.elapsed_ms)
                } else {
                    call.map(target).unwrap_or_default()
                };
                self.send(Update::Row(Message::Tool {
                    name: name.into(),
                    target,
                    ok: output.ok,
                    detail: clip(&output.text, 8192),
                }));
            }
            _ => {}
        }
    }
}

impl Job {
    pub async fn run(
        self,
        tx: mpsc::UnboundedSender<Update>,
        mut stop: oneshot::Receiver<()>,
    ) -> Result<Outcome> {
        let mut observer = Reporter(tx);
        match self {
            Self::Talk {
                client,
                history,
                goal,
            } => {
                observer.send(Update::Status("思考中".into()));
                let mut append = |s: &str| observer.delta(s);
                tokio::select! {
                    result = client.talk(&history,&goal,&mut append) => Ok(Outcome::Text(result?.text)),
                    _ = &mut stop => Ok(Outcome::Cancelled),
                }
            }
            Self::Task {
                project,
                client,
                spec,
            } => {
                let repo = project.clone();
                let (id, log) = tokio::task::spawn_blocking(move || {
                    repo.turn(
                        spec.goal,
                        spec.config,
                        spec.history,
                        spec.draft.as_deref(),
                        spec.mode,
                        spec.check,
                    )
                })
                .await
                .context("创建工作快照失败")??;
                drive(&project, id, log, client, observer, stop).await
            }
            Self::Verify {
                project,
                id,
                command,
                history,
            } => {
                let (next, log) = project.verify_turn(&id, command, history)?;
                drive(
                    &project,
                    next,
                    log,
                    crate::cli::task::VerifyOnly,
                    observer,
                    stop,
                )
                .await
            }
            Self::Resume {
                project,
                id,
                log,
                model,
            } => {
                if let Some(client) = model {
                    drive(&project, id, log, client, observer, stop).await
                } else if flash::run::State::from(log.records())?.spec.mode == Mode::Demo {
                    drive(&project, id, log, demo::Demo, observer, stop).await
                } else {
                    drive(
                        &project,
                        id,
                        log,
                        crate::cli::task::VerifyOnly,
                        observer,
                        stop,
                    )
                    .await
                }
            }
            Self::Demo(project) => {
                let (id, log) = project.create(demo::spec(&project.store)?)?;
                drive(&project, id, log, demo::Demo, observer, stop).await
            }
        }
    }
}

async fn drive(
    project: &Project,
    id: String,
    mut log: Log,
    mut model: impl Model,
    mut observer: Reporter,
    mut stop: oneshot::Receiver<()>,
) -> Result<Outcome> {
    if log.records().len() == 1
        && let Some(focus) = &flash::run::State::from(log.records())?.spec.focus
    {
        observer.send(Update::Row(Message::Tool {
            name: "read".into(),
            target: focus.to_string(),
            ok: true,
            detail: "随首条请求发送".into(),
        }));
    }
    let mut driver = Driver {
        store: &project.store,
        log: &mut log,
        observer: &mut observer,
    };
    tokio::select! {
        biased;
        _=&mut stop => driver.pause("已中断")?,
        result=driver.drive(&mut model) => if let Err(err)=result {
            driver.pause(format!("{err:#}"))?;
        }
    }
    Ok(Outcome::Recorded(Box::new(Summary::new(
        &id,
        log.records(),
    )?)))
}

pub fn replay(items: &[Item]) -> Vec<Message> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut observer = Reporter(tx);
    for end in 1..=items.len() {
        observer.observe(&items[..end]);
    }
    let mut rows = vec![];
    while let Ok(update) = rx.try_recv() {
        if let Update::Row(row) = update {
            if matches!(&row,Message::Answer(s) if s.trim().is_empty()) {
                continue;
            }
            rows.push(row);
        }
    }
    rows
}
