//! Only typed operator actions cross into the controller. The view receives
//! display fragments and text deltas, never a Profile or a server response.
mod api;
mod chat;
mod check;
mod library;
mod resume;
mod review;
mod view;
mod window;
pub use window::{in_app_bundle, start};

use super::tui::worker::{Job, Message, NewTurn, Outcome, Update};
use anyhow::{Context, Result, ensure};
use flash::{
    model::codex::{Codex, ModelOption},
    profile::{Auth, Profile},
    run::{Dialogue, Mode},
};
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;
use tokio::sync::{mpsc, oneshot};

#[derive(Deserialize)]
#[serde(tag = "action", content = "value", rename_all = "camelCase")]
enum Request {
    Ready,
    Drag,
    Help,
    Appearance(library::Appearance),
    New,
    Temporary,
    Demo,
    RunDemo,
    Open,
    #[serde(skip)]
    Folder(PathBuf),
    Recent(String),
    Leave,
    Search,
    Restore(String),
    Resume,
    Restart,
    Mode,
    Diff,
    Review,
    Publish,
    Check,
    Verify,
    ShowCommand(String),
    Approve,
    ClearCheck,
    Settings,
    Api,
    Connect(api::ApiForm),
    Discover(api::ApiForm),
    Login,
    Efforts,
    Select(String),
    ChooseEffort(String),
    BackToModels,
    Logout,
    ConfirmLogout,
    Dismiss,
    Send(String),
    Files {
        query: String,
        ticket: u64,
    },
    Stop,
    #[serde(skip)]
    Quit,
}

enum Sheet {
    Help,
    Demo,
    Restart(resume::Restart),
    Check(check::Check),
    Approval(check::Check),
    Api,
    Confirm(flash::project::Preview),
    Search,
    Settings,
    Login,
    LoadingEfforts,
    Models,
    Effort(usize),
    Logout,
}

struct Desktop {
    home: PathBuf,
    profile: Option<Profile>,
    library: library::Library,
    example: Option<(tempfile::TempDir, flash::project::Project)>,
    mode: Mode,
    proposal: Option<review::Proposal>,
    show_diff: bool,
    check: Option<String>,
    messages: Vec<Message>,
    dialogue: Dialogue,
    chat: chat::Session,
    sheet: Option<Sheet>,
    error: Option<String>,
    status: Option<String>,
    generation: u64,
    files: super::tui::files::Files,
    discovered: Vec<String>,
    catalog: Vec<ModelOption>,
}

enum Work {
    Login(Codex),
    FetchEfforts(Codex),
    Discover(Profile),
    Logout(Codex),
    Run(Box<Job>, String),
}

enum Completion {
    Catalog(Option<Vec<ModelOption>>),
    LoggedOut,
    Discovered(Vec<String>),
    Answer(Outcome, String),
}

impl Work {
    fn label(&self) -> &'static str {
        match self {
            Self::Discover(_) => "正在获取模型",
            Self::Login(_) => "正在等待浏览器授权",
            Self::FetchEfforts(_) => "正在获取推理强度",
            Self::Logout(_) => "正在退出登录",
            Self::Run(..) => "正在准备",
        }
    }

    async fn execute(
        self,
        tx: mpsc::UnboundedSender<Update>,
        stop: oneshot::Receiver<()>,
    ) -> Result<Completion> {
        Ok(match self {
            Self::Discover(profile) => {
                let client = profile.client()?;
                tokio::select! {
                    _ = stop => Completion::Discovered(Vec::new()),
                    result = client.models() => Completion::Discovered(result?),
                }
            }
            Self::FetchEfforts(account) => {
                // Changing a preference must never launch a new browser login.
                tokio::select! {
                    _ = stop => Completion::Catalog(None),
                    result = account.catalog() => Completion::Catalog(Some(result?)),
                }
            }
            Self::Login(account) => {
                let list = account
                    .login_catalog(super::providers::open_login, stop)
                    .await?;
                Completion::Catalog(list)
            }
            Self::Logout(account) => {
                account.logout().await?;
                Completion::LoggedOut
            }
            Self::Run(job, text) => Completion::Answer(job.run(tx, stop).await?, text),
        })
    }
}

impl Desktop {
    fn new(home: PathBuf) -> Self {
        let (profile, error) = match Profile::load(&home) {
            Ok(profile) => (profile, None),
            Err(err) => (None, Some(format!("无法读取模型配置 · {err}"))),
        };
        Self {
            home,
            profile,
            library: library::Library::default(),
            example: None,
            mode: Mode::Propose,
            proposal: None,
            show_diff: false,
            check: None,
            messages: vec![],
            dialogue: Dialogue::default(),
            chat: Default::default(),
            sheet: None,
            error,
            status: None,
            generation: 0,
            files: Default::default(),
            discovered: Vec::new(),
            catalog: Vec::new(),
        }
    }

    fn reset(&mut self) {
        self.messages.clear();
        self.library.clear_turn();
        self.example = None;
        self.proposal = None;
        self.show_diff = false;
        self.check = None;
        self.dialogue = Dialogue::default();
        self.chat = Default::default();
        self.sheet = None;
        self.generation += 1;
    }

    fn activate(&mut self, profile: Profile) -> Result<()> {
        profile.save(&self.home)?;
        if self
            .profile
            .as_ref()
            .is_some_and(|old| old.config().endpoint().ok() != profile.config().endpoint().ok())
        {
            self.reset();
        }
        if profile.auth() != Auth::ChatGpt {
            self.catalog.clear();
        }
        self.profile = Some(profile);
        self.sheet = None;
        Ok(())
    }

    fn active_model_index(&self) -> Option<usize> {
        let active = self
            .profile
            .as_ref()
            .filter(|p| p.auth() == Auth::ChatGpt)?;
        self.catalog
            .iter()
            .position(|model| model.id == active.config().model)
    }

    fn appearance(&mut self, settings: library::Appearance) -> Result<()> {
        self.library
            .remember_appearance(&self.home, settings)
            .context("无法保存外观设置")
    }

    fn request(&mut self, action: Request) -> Result<Option<Work>> {
        self.discovered.clear();
        self.files = Default::default();
        match action {
            Request::Ready => return Ok(None),
            Request::Dismiss if self.error.is_some() => {
                self.error = None;
                return Ok(None);
            }
            _ => self.error = None,
        }
        match action {
            Request::New => self.reset(),
            Request::Help if self.sheet.is_none() => self.sheet = Some(Sheet::Help),
            Request::Temporary if self.library.project.is_none() && self.messages.is_empty() => {
                self.chat.temporary = !self.chat.temporary;
            }
            Request::Demo if self.messages.is_empty() => self.sheet = Some(Sheet::Demo),
            Request::RunDemo if matches!(self.sheet, Some(Sheet::Demo)) => {
                let dir = tempfile::tempdir()?;
                let project = flash::project::Project {
                    root: dir.path().join("example"),
                    store: flash::workspace::Store(dir.path().join("state")),
                };
                std::fs::create_dir(&project.root)?;
                std::fs::create_dir_all(project.store.0.join("runs"))?;
                self.reset();
                self.example = Some((dir, project.clone()));
                self.messages.push(Message::Note(
                    "离线示例 · 固定修复步骤，真实运行 Rust 测试".into(),
                ));
                self.messages.push(Message::User(
                    "每页显示 10 条，21 条记录却只有 2 页。请修复分页计算。".into(),
                ));
                return Ok(Some(Work::Run(Box::new(Job::Demo(project)), String::new())));
            }
            Request::Folder(path) => self.open(Some(&path))?,
            Request::Leave => self.open(None)?,
            Request::Recent(key) => {
                let path = self
                    .library
                    .recent
                    .get(key.parse::<usize>()?)
                    .cloned()
                    .context("项目不在列表中")?;
                self.open(Some(&path))?;
            }
            Request::Search => self.search()?,
            Request::Restore(id) => self.restore(&id)?,
            Request::Resume => return self.resume(),
            Request::Restart => return self.restart().map(Some),
            Request::Mode => {
                self.check = None;
                self.mode = if self.mode == Mode::Ask {
                    Mode::Propose
                } else {
                    Mode::Ask
                }
            }
            Request::Diff => self.show_diff = self.proposal.is_some() && !self.show_diff,
            Request::Review => self.confirm_change()?,
            Request::Publish => self.publish()?,
            Request::Check => self.edit_check(false)?,
            Request::Verify => self.edit_check(true)?,
            Request::ShowCommand(command) => self.show_command(command)?,
            Request::Approve => return self.approve(),
            Request::ClearCheck => {
                self.check = None;
                self.sheet = None;
            }
            Request::Settings => self.sheet = Some(Sheet::Settings),
            Request::Api => self.sheet = Some(Sheet::Api),
            Request::Connect(form) => self.activate(self.connection(form, false)?)?,
            Request::Discover(form) => {
                return Ok(Some(Work::Discover(self.connection(form, true)?)));
            }
            Request::Dismiss => self.sheet = None,
            Request::Login => {
                let account = Codex::new(&self.home)?;
                self.sheet = Some(Sheet::Login);
                return Ok(Some(Work::Login(account)));
            }
            Request::Efforts => {
                ensure!(
                    self.profile
                        .as_ref()
                        .is_some_and(|p| p.auth() == Auth::ChatGpt),
                    "请先使用 ChatGPT 登录"
                );
                if let Some(index) = self.active_model_index() {
                    self.sheet = Some(Sheet::Effort(index));
                } else {
                    let account = Codex::new(&self.home)?;
                    self.sheet = Some(Sheet::LoadingEfforts);
                    return Ok(Some(Work::FetchEfforts(account)));
                }
            }
            Request::Select(model) => {
                ensure!(
                    matches!(self.sheet, Some(Sheet::Models)),
                    "请从列表中选择模型"
                );
                let index = self
                    .catalog
                    .iter()
                    .position(|m| m.id == model)
                    .context("请从列表中选择模型")?;
                if self.catalog[index].efforts.is_empty() {
                    self.activate(Profile::chatgpt(model)?)?;
                } else {
                    self.sheet = Some(Sheet::Effort(index));
                }
            }
            Request::BackToModels if matches!(self.sheet, Some(Sheet::Effort(_))) => {
                self.sheet = Some(Sheet::Models);
            }
            Request::ChooseEffort(value) => {
                let Some(Sheet::Effort(index)) = self.sheet else {
                    anyhow::bail!("请先选择模型");
                };
                let model = self.catalog.get(index).context("请重新选择模型")?;
                let effort = (!value.is_empty()).then_some(value.as_str());
                self.activate(Profile::chatgpt_choice(model, effort)?)?;
            }
            Request::Logout => self.sheet = Some(Sheet::Logout),
            Request::ConfirmLogout if matches!(self.sheet, Some(Sheet::Logout)) => {
                return Ok(Some(Work::Logout(Codex::new(&self.home)?)));
            }
            Request::Send(text) if self.sheet.is_none() && self.example.is_none() => {
                let goal = text.trim().to_owned();
                ensure!(!goal.is_empty(), "请输入问题");
                let profile = self.profile.as_ref().context("请先连接模型")?;
                if let Some(origin) = &self.library.origin {
                    ensure!(
                        origin.endpoint()? == profile.config().endpoint()?,
                        "历史会话使用不同服务，请新建对话或切回原服务"
                    );
                }
                let client = profile.connect(&self.home)?;
                let history = self.dialogue.clone();
                self.library.origin = Some(profile.config().clone());
                let job = if let Some(project) = self.library.project.clone() {
                    Job::Task {
                        project,
                        client,
                        spec: NewTurn {
                            goal: goal.clone(),
                            config: profile.config().clone(),
                            history,
                            draft: self.proposal.as_ref().and_then(review::Proposal::draft),
                            mode: self.mode,
                            check: if self.mode == Mode::Propose {
                                self.check.take().map(flash::project::TurnCheck::Verify)
                            } else {
                                None
                            },
                        },
                    }
                } else {
                    Job::Talk {
                        client,
                        history,
                        goal: goal.clone(),
                    }
                };
                self.messages.push(Message::User(goal.clone()));
                return Ok(Some(Work::Run(Box::new(job), goal)));
            }
            _ => {}
        }
        Ok(None)
    }

    fn finish(&mut self, result: Completion) -> Result<()> {
        match result {
            Completion::Catalog(Some(list)) => {
                self.catalog = list;
                if matches!(self.sheet, Some(Sheet::LoadingEfforts)) {
                    if let Some(index) = self.active_model_index() {
                        self.sheet = Some(Sheet::Effort(index));
                    } else {
                        self.sheet = Some(Sheet::Models);
                        self.error = Some("当前模型已不在账号列表中，请重新选择".into());
                    }
                } else {
                    self.sheet = Some(Sheet::Models);
                }
            }
            Completion::Catalog(None) => self.sheet = None,
            Completion::Discovered(list) => self.discovered = list,
            Completion::LoggedOut => {
                self.catalog.clear();
                Profile::forget_chatgpt(&self.home)?;
                if self
                    .profile
                    .as_ref()
                    .is_some_and(|p| p.auth() == Auth::ChatGpt)
                {
                    self.profile = None;
                    self.reset();
                }
                self.sheet = None;
            }
            Completion::Answer(Outcome::Text(answer), text) => {
                self.remember_chat(text, answer)?;
            }
            Completion::Answer(Outcome::Cancelled, _) => self
                .messages
                .push(Message::Note("已停止，本轮未加入上下文".into())),
            Completion::Answer(Outcome::Recorded(run), _) => self.record(*run)?,
        }
        Ok(())
    }

    fn update(&mut self, msg: Update, send: &impl Fn(String)) {
        match msg {
            Update::Partial(delta) => send(json!({"delta":delta}).to_string()),
            Update::Status(status) => {
                send(json!({"status":status}).to_string());
                self.status = Some(status);
            }
            Update::Row(row) => {
                // Keep reading position and selection stable during long tool runs.
                let fragment = view::row(&row).into_string();
                self.messages.push(row);
                send(json!({"row":fragment}).to_string());
            }
        }
    }

    async fn drive(
        &mut self,
        job: Work,
        events: &mut mpsc::UnboundedReceiver<Request>,
        send: &impl Fn(String),
    ) -> bool {
        self.status = Some(job.label().into());
        send(self.frame());
        let (tx, mut updates) = mpsc::unbounded_channel();
        let (stop, cancel) = oneshot::channel();
        let mut stop = Some(stop);
        let mut quit = false;
        let catalog = matches!(job, Work::Login(_) | Work::FetchEfforts(_));
        let work = job.execute(tx, cancel);
        tokio::pin!(work);
        let result = loop {
            tokio::select! {
                Some(update) = updates.recv() => self.update(update, send),
                event = events.recv(), if !quit => {
                    match event {
                        Some(Request::Appearance(settings)) => {
                            if let Err(err) = self.appearance(settings) {
                                self.error = Some(format!("{err:#}"));
                            }
                            continue;
                        }
                        Some(Request::Stop) => {}
                        Some(Request::Quit) | None => quit = true,
                        _ => continue,
                    }
                    if let Some(stop) = stop.take() {
                        let _ = stop.send(());
                        self.update(Update::Status("正在停止".into()), send);
                    }
                }
                result = &mut work => break result,
            }
        };
        while let Ok(msg) = updates.try_recv() {
            self.update(msg, send);
        }
        self.status = None;
        if catalog && stop.is_none() {
            self.sheet = None;
        } else if let Err(e) = result.and_then(|done| self.finish(done)) {
            // Refresh choices next time if the account or its capabilities changed.
            self.catalog.clear();
            if catalog {
                self.sheet = Some(Sheet::Settings);
            }
            self.error = Some(format!("{e:#}"));
        }
        quit
    }
}

async fn controller(
    home: PathBuf,
    dir: Option<PathBuf>,
    mut events: mpsc::UnboundedReceiver<Request>,
    send: impl Fn(String),
) {
    let mut app = Desktop::new(home);
    if app.error.is_none()
        && let Err(err) = app.startup(dir)
    {
        app.error = Some(format!("{err:#}"));
    }
    while let Some(event) = events.recv().await {
        if matches!(event, Request::Quit) {
            break;
        }
        if let Request::Appearance(settings) = event {
            if let Err(err) = app.appearance(settings) {
                app.error = Some(format!("{err:#}"));
                send(app.frame());
            }
            continue;
        }
        if let Request::Files { query, ticket } = event {
            if let Some(project) = &app.library.project {
                let draft = app.proposal.as_ref().and_then(review::Proposal::draft);
                let message = match app.files.search(&query, project, draft.as_deref()) {
                    Ok(()) => json!({"ticket":ticket,"paths":app.files.matches}),
                    Err(_) => {
                        json!({"ticket":ticket,"paths":[],"error":"无法获取文件列表，请检查 Git 项目"})
                    }
                };
                send(message.to_string());
            }
            continue;
        }
        match app.request(event) {
            Ok(Some(job)) => {
                if app.drive(job, &mut events, &send).await {
                    break;
                }
            }
            Err(err) => app.error = Some(format!("{err:#}")),
            Ok(None) => {}
        }
        send(app.frame());
    }
}

#[cfg(test)]
mod tests;
