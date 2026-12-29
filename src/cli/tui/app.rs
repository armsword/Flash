use super::{
    editor::Editor,
    review,
    screen::Screen,
    setup,
    worker::{Job, Message, NewTurn, Outcome, Update},
};
use anyhow::{Context, Result, bail, ensure};
use crossterm::event::{Event, KeyCode as K, KeyModifiers as M};
use flash::{
    model::Config,
    profile::Profile,
    project::{Project, TurnCheck},
    review::Summary,
    run::{Dialogue, Direction, Mode, State},
};
use std::{
    env,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};

pub struct Busy {
    pub label: String,
    pub start: Instant,
    pub partial: String,
}

pub struct App {
    pub project: Option<Project>,
    pub profile: Option<Profile>,
    pub mode: Mode,
    pub editor: Editor,
    pub files: super::files::Files,
    pub rows: Vec<Message>,
    pub rendered: super::transcript::Layout,
    pub busy: Option<Busy>,
    pub scroll: usize,
    pub hint: String,
    pub history: Dialogue,
    pub draft: Option<String>,
    pub check: Option<String>,
    pub latest: Option<String>,
    applied: Vec<String>,
    origin: Option<Config>,
    pub choice: usize,
    pub starter_index: usize,
    pub input_width: u16,
    pub page: usize,
    previous: Vec<String>,
    recall: Option<usize>,
    saved_input: String,
    quit: Option<Instant>,
    home: PathBuf,
}

pub const COMMANDS: &[(&str, &str)] = &[
    ("/model", "配置模型和密钥"),
    ("/resume", "从暂停处继续"),
    ("/history", "查找本地任务    Ctrl+R"),
    ("/new", "开始新对话，历史任务保留"),
    ("/mode", "切换编程和只读模式"),
    ("/fix", "先复现，再修复到检查通过"),
    ("/check", "设置检查命令并验证补丁"),
    ("/verify", "重新验证补丁"),
    ("/details", "查看工具输出    Ctrl+O"),
    ("/diff", "查看补丁    Ctrl+G"),
    ("/apply", "审阅并写入项目"),
    ("/undo", "撤销上次应用"),
    ("/open", "打开 Git 项目"),
    ("/demo", "离线体验一次修复"),
    ("/help", "查看操作说明"),
    ("/exit", "退出 Flash"),
];

enum Intent {
    Wait,
    Send(String),
    Quit,
    Stop,
}

impl App {
    pub fn new(dir: &Path, home: PathBuf) -> Result<Self> {
        let path = dir.canonicalize().context("找不到启动目录")?;
        let project = if path.ancestors().any(|p| p.join(".git").exists()) {
            Some(Project::open(&path, &home)?)
        } else {
            None
        };
        Ok(Self {
            project,
            home,
            profile: None,
            mode: Mode::Propose,
            editor: Editor::default(),
            files: Default::default(),
            rows: vec![],
            rendered: Default::default(),
            busy: None,
            scroll: 0,
            hint: String::new(),
            history: Dialogue::default(),
            draft: None,
            check: None,
            latest: None,
            applied: vec![],
            origin: None,
            choice: 0,
            starter_index: 0,
            input_width: 72,
            page: 10,
            previous: vec![],
            recall: None,
            saved_input: String::new(),
            quit: None,
        })
    }

    fn reset(&mut self) {
        self.history = Dialogue::default();
        self.check = None;
        self.draft = None;
        self.latest = None;
        self.applied.clear();
        self.origin = None;
        self.rows.clear();
        self.starter_index = 0;
        self.files = Default::default();
        self.rendered = Default::default();
        self.previous.clear();
        self.recall = None;
        self.saved_input.clear();
        self.hint.clear();
        self.scroll = 0;
    }

    pub fn starter(&self) -> &'static str {
        let starters = match (self.profile.is_some(), self.project.is_some()) {
            (false, true) => ["/model", "/demo", "/history"],
            (false, false) => ["/model", "/open ", "/help"],
            (true, false) => ["/open ", "聊聊一个技术方案的取舍", "/model"],
            (true, true) => [
                "从入口开始，带我读懂这个项目。",
                "找出一个缺少测试的边界条件。",
                "帮我给核心逻辑补一个回归测试。",
            ],
        };
        starters[self.starter_index]
    }

    pub fn menu(&self) -> Vec<(&'static str, &'static str)> {
        let query = self.editor.text();
        if self.busy.is_some() || !query.starts_with('/') || query.contains(char::is_whitespace) {
            return vec![];
        }
        COMMANDS
            .iter()
            .copied()
            .filter(|(cmd, description)| {
                cmd.starts_with(query) || (!query.is_ascii() && description.contains(&query[1..]))
            })
            .collect()
    }

    fn toggle(&mut self) {
        if self.project.is_none() {
            self.hint = "先用 /open 路径 打开 Git 项目".into();
            return;
        }
        self.mode = if self.mode == Mode::Ask {
            Mode::Propose
        } else {
            Mode::Ask
        };
        self.hint = if self.mode == Mode::Ask {
            "只读 · 仅允许查看项目"
        } else {
            "编程 · 编辑在独立快照中进行"
        }
        .into();
    }

    fn history_key(&mut self, down: bool) {
        if self.recall.is_none() && self.editor.vertical(down, self.input_width) {
            return;
        }
        if self.previous.is_empty() {
            return;
        }
        match (self.recall, down) {
            (None, false) => {
                self.saved_input = self.editor.text().to_owned();
                self.recall = Some(self.previous.len() - 1);
            }
            (Some(i), false) => self.recall = Some(i.saturating_sub(1)),
            (Some(i), true) => self.recall = (i + 1 < self.previous.len()).then_some(i + 1),
            (None, true) => return,
        }
        self.editor = Editor::new(self.recall.map_or(&self.saved_input, |i| &self.previous[i]));
    }

    fn type_text(&mut self, text: &str) {
        if self.editor.text().len() + text.len() > 16384 {
            self.hint = "消息超过 16 KiB，请缩短后重试".into();
            return;
        }
        self.editor.insert(text);
        self.recall = None;
        self.choice = 0;
    }

    fn input(&mut self, event: Event) -> Intent {
        let key = match event {
            Event::Paste(s) => {
                let clean = super::super::clean(&s.replace("\r\n", "\n").replace('\r', "\n"))
                    .replace('\t', "    ");
                self.type_text(&clean);
                return Intent::Wait;
            }
            Event::Key(key) => key,
            _ => return Intent::Wait,
        };
        let ctrl = key.modifiers.contains(M::CONTROL);
        let menu = self.menu();
        let busy = self.busy.is_some();
        let starter = !busy && self.rows.is_empty() && self.editor.text().is_empty();
        self.hint.clear();
        if !(ctrl && key.code == K::Char('c')) {
            self.quit = None;
        }
        match key.code {
            K::Left | K::Right if starter => {
                self.starter_index =
                    (self.starter_index + if key.code == K::Left { 2 } else { 1 }) % 3
            }
            K::Tab if starter => self.editor = Editor::new(self.starter()),
            K::Esc if busy => return Intent::Stop,
            K::Esc if !menu.is_empty() => {
                self.editor = Editor::default();
                self.choice = 0;
            }
            K::Esc => self.scroll = 0,
            K::Char('c') if ctrl => {
                if busy {
                    return Intent::Stop;
                }
                if !self.editor.text().is_empty() {
                    self.editor = Editor::default();
                    self.recall = None;
                } else if self
                    .quit
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
                {
                    return Intent::Quit;
                } else {
                    self.quit = Some(Instant::now());
                    self.hint = "再按一次 Ctrl+C 退出".into();
                }
            }
            K::Char('d') if ctrl && !busy && self.editor.text().is_empty() => return Intent::Quit,
            K::Char('r') if ctrl && !busy => return Intent::Send("/history".into()),
            K::Char('o') if ctrl && !busy => return Intent::Send("/details".into()),
            K::Char('g') if ctrl && !busy => return Intent::Send("/diff".into()),
            K::BackTab if !busy => self.toggle(),
            K::Home if ctrl => self.scroll = usize::MAX,
            K::End if ctrl => self.scroll = 0,
            K::Up if key.modifiers.contains(M::SHIFT) => {
                self.scroll = self.scroll.saturating_add(1)
            }
            K::Down if key.modifiers.contains(M::SHIFT) => {
                self.scroll = self.scroll.saturating_sub(1)
            }
            K::PageUp => self.scroll = self.scroll.saturating_add(self.page.max(1)),
            K::PageDown => self.scroll = self.scroll.saturating_sub(self.page.max(1)),
            K::Up | K::Down if !menu.is_empty() => {
                self.choice =
                    (self.choice + if key.code == K::Up { menu.len() - 1 } else { 1 }) % menu.len();
            }
            K::Up | K::Down => {
                self.history_key(key.code == K::Down);
                self.choice = 0;
            }
            K::Tab if !menu.is_empty() => self.complete(menu[self.choice % menu.len()].0),
            K::Char('j') if ctrl => self.type_text("\n"),
            K::Enter if key.modifiers.intersects(M::ALT | M::SHIFT) => self.type_text("\n"),
            K::Enter if busy => self.hint = "草稿已保留，任务结束后按 Enter 发送".into(),
            K::Enter => {
                let input = if let Some(&(cmd, _)) = menu.get(self.choice % menu.len().max(1)) {
                    if matches!(cmd, "/open" | "/fix") {
                        self.complete(cmd);
                        return Intent::Wait;
                    }
                    cmd.to_string()
                } else {
                    self.editor.text().trim().to_owned()
                };
                if input.is_empty() {
                    return Intent::Wait;
                }
                self.choice = 0;
                self.editor = Editor::default();
                self.recall = None;
                self.scroll = 0;
                return Intent::Send(input);
            }
            _ => {
                self.choice = 0;
                self.recall = None;
                self.editor.key(key);
            }
        }
        Intent::Wait
    }

    fn complete(&mut self, cmd: &str) {
        self.editor = Editor::new(&format!("{cmd} "));
        self.choice = 0;
        self.hint = if cmd == "/fix" {
            "描述要修复的问题 · 先检查当前版本"
        } else if cmd == "/open" {
            "输入 Git 项目的路径"
        } else {
            "Enter 执行"
        }
        .into();
    }

    pub async fn interact(&mut self, screen: &mut Screen) -> Result<()> {
        match Profile::load(&self.home) {
            Ok(Some(profile)) => self.profile = Some(profile),
            result => {
                let error = result.err().map_or_else(String::new, |e| format!("{e:#}"));
                match setup::configure(screen, &self.home, None, error, false).await? {
                    setup::Choice::Selected(profile) => self.profile = Some(profile),
                    setup::Choice::Later => {}
                    setup::Choice::Cancelled => return Ok(()),
                }
            }
        }
        loop {
            screen.draw(|f| self.draw(f))?;
            let event = screen.next().await?;
            if let Event::Key(k) = event
                && self.files.key(&mut self.editor, k)
            {
                continue;
            }
            let intent = self.input(event);
            if let Some(project) = &self.project
                && let Err(err) = self
                    .files
                    .refresh(&self.editor, project, self.draft.as_deref())
            {
                self.hint = format!("文件列表不可用 · {err}");
            }
            match intent {
                Intent::Quit => break,
                Intent::Send(input) => {
                    if matches!(input.as_str(), "/exit" | "/quit") {
                        break;
                    }
                    if let Err(e) = self.submit(screen, &input).await {
                        if screen.closed() {
                            return Err(e);
                        }
                        self.rows.push(Message::Problem(format!("{e:#}")));
                        if self.editor.text().is_empty()
                            && (!input.starts_with('/') || input.starts_with("/fix "))
                        {
                            self.editor = Editor::new(&input);
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    async fn configure(&mut self, screen: &mut Screen) -> Result<()> {
        if let setup::Choice::Selected(profile) = setup::configure(
            screen,
            &self.home,
            self.profile.as_ref(),
            String::new(),
            false,
        )
        .await?
        {
            if self
                .profile
                .as_ref()
                .is_some_and(|p| p.config().endpoint().ok() != profile.config().endpoint().ok())
            {
                self.reset();
                self.hint = "已切换服务，开始新的对话".into();
            } else {
                self.hint = "模型已就绪".into();
            }
            self.profile = Some(profile);
        }
        Ok(())
    }

    async fn submit(&mut self, screen: &mut Screen, input: &str) -> Result<()> {
        let repair = input.strip_prefix("/fix ").map(str::trim);
        if let Some(command) = input.strip_prefix('/')
            && repair.is_none()
        {
            let (name, args) = command
                .split_once(char::is_whitespace)
                .unwrap_or((command, ""));
            match name {
                "fix" => self.complete("/fix"),
                "new" | "clear" => self.reset(),
                "mode" => self.toggle(),
                "model" => self.configure(screen).await?,
                "check" | "verify" => {
                    if name == "check" && args.trim() == "off" {
                        self.check = None;
                        self.hint = "已关闭自动检查".into();
                        return Ok(());
                    }
                    let project = self.repo()?.clone();
                    let id = self.draft.clone();
                    let command = if name == "verify" {
                        ensure!(id.is_some(), "没有待验证的补丁");
                        self.check.clone().context("请用 /check 设置检查命令")?
                    } else {
                        let Some(command) = super::check::select(
                            screen,
                            &project.root,
                            self.check.as_deref(),
                            args.trim(),
                            id.is_some(),
                        )
                        .await?
                        else {
                            return Ok(());
                        };
                        self.check = Some(command.clone());
                        command
                    };
                    self.rows
                        .push(Message::Note(format!("检查命令 · {command}")));
                    if let Some(id) = id {
                        self.execute(
                            screen,
                            Job::Verify {
                                project,
                                id,
                                command,
                                history: self.history.clone(),
                            },
                            "",
                        )
                        .await?;
                    }
                }
                "resume" => self.resume(screen).await?,
                "history" => {
                    let project = self.repo()?;
                    let selected = if !args.is_empty() {
                        Some(project.resolve(Some(args.trim()))?)
                    } else {
                        super::history::select(screen, project).await?
                    };
                    if let Some(id) = selected {
                        self.restore(&id)?;
                    }
                }
                "details" => {
                    let id = self.latest.as_deref().context("当前对话还没有任务")?;
                    review::details(screen, self.repo()?, id).await?;
                }
                "diff" => self.review(screen, None).await?,
                "apply" => self.review(screen, Some(Direction::Apply)).await?,
                "undo" => self.review(screen, Some(Direction::Undo)).await?,
                "open" => {
                    let path = args.trim();
                    ensure!(!path.is_empty(), "用 /open 路径 打开 Git 项目");
                    let dir = if let Some(s) = path.strip_prefix("~/") {
                        PathBuf::from(env::var_os("HOME").context("HOME 未设置")?).join(s)
                    } else {
                        PathBuf::from(path)
                    };
                    self.project = Some(Project::open(&dir, &self.home)?);
                    self.reset();
                    self.hint = "项目已打开".into();
                }
                "demo" => {
                    let project = self.repo()?.clone();
                    self.rows.push(Message::Note(
                        "离线演示 · 固定脚本修复分页错误，实际运行 Rust 测试".into(),
                    ));
                    self.execute(screen, Job::Demo(project), "").await?;
                }
                "help" => {
                    let mut text="Enter 发送   Ctrl+J 换行   Shift+Tab 切换模式\n↑↓ 历史输入   Esc 中断   Ctrl+D 退出\nShift+↑↓ 逐行滚动   PgUp / PgDn 翻页   Ctrl+Home / End 首尾\n".to_string();
                    for &(key, hint) in COMMANDS {
                        text.push_str(&format!("\n{key:<10} {hint}"));
                    }
                    self.rows.push(Message::Note(text));
                }
                _ => bail!("未知命令 /{name}，输入 / 查看命令"),
            }
            return Ok(());
        }
        if self.profile.is_none() {
            self.configure(screen).await?;
            self.editor = Editor::new(input);
            self.hint = "消息尚未发送，按 Enter 继续".into();
            return Ok(());
        }
        if let Some(goal) = repair {
            ensure!(!goal.is_empty(), "请在 /fix 后填写需要修复的问题");
            ensure!(
                self.mode == Mode::Propose,
                "请按 Shift+Tab 切换到编程模式再修复"
            );
            let root = &self.repo()?.root;
            if self.check.is_none() {
                let Some(command) = super::check::select(screen, root, None, "", false).await?
                else {
                    self.editor = Editor::new(input);
                    return Ok(());
                };
                self.check = Some(command);
            }
        }
        let profile = self.profile.as_ref().unwrap();
        if let Some(origin) = &self.origin {
            ensure!(
                origin.endpoint()? == profile.config().endpoint()?,
                "历史任务使用不同服务。为避免转发记录，请用 /new 开始新对话"
            );
        }
        let client = profile.connect(&self.home)?;
        let history = self.history.clone();
        let goal = repair.unwrap_or(input).to_owned();
        let job = if let Some(project) = self.project.clone() {
            Job::Task {
                project,
                client,
                spec: NewTurn {
                    goal,
                    config: profile.config().clone(),
                    history,
                    draft: self.draft.clone(),
                    mode: self.mode,
                    check: if self.mode == Mode::Ask {
                        None
                    } else {
                        self.check.clone().map(|cmd| {
                            if repair.is_some() {
                                TurnCheck::Repair(cmd)
                            } else {
                                TurnCheck::Verify(cmd)
                            }
                        })
                    },
                },
            }
        } else {
            Job::Talk {
                client,
                history,
                goal,
            }
        };
        self.rows.push(Message::User(input.into()));
        if repair.is_some() {
            self.rows.push(Message::Note(format!(
                "先复现，检查通过后停止 · {}",
                self.check.as_deref().unwrap()
            )));
        }
        if self.previous.last().is_none_or(|v| v != input) {
            self.previous.push(input.into());
        }
        self.execute(screen, job, input).await
    }

    async fn resume(&mut self, screen: &mut Screen) -> Result<()> {
        use flash::run::Driver;
        let id = self.latest.clone().context("请用 /history 选择任务")?;
        let project = self.repo()?.clone();
        let mut log = project.writer(&id)?;
        let state = State::from(log.records())?;
        if let Some(direction) = state.publishing {
            // The model is done. Reopen the exact interrupted operation for
            // review and release the writer before publish reacquires it.
            drop(log);
            return self.review_at(screen, id, Some(direction)).await;
        }
        ensure!(!state.done, "这次任务已完成。直接输入消息即可继续对话");
        let model = match state.spec.mode {
            Mode::Propose | Mode::Ask => {
                let profile = self
                    .profile
                    .as_ref()
                    .context("请先用 /model 连接原来的模型")?;
                let config = &state.spec.provider;
                ensure!(
                    config.model == profile.config().model
                        && config.structured == profile.config().structured,
                    "恢复需要原模型 {} 和工具模式。用 /model 切换，或按 ↑ 重新发送",
                    config.model
                );
                Some(profile.with_model(config.clone())?.connect(&self.home)?)
            }
            Mode::Verify | Mode::Demo => None,
        };
        if let Some(command) = &state.spec.check {
            let message = if state.uncertain {
                "上次检查结果未知。允许重新执行此命令？"
            } else {
                "此任务可在临时副本中执行以下命令"
            };
            if !super::check::confirm(screen, command, message).await? {
                return Ok(());
            }
        }
        let retry = state.uncertain;
        let extra = if state.requests >= state.budget {
            30.min(1000usize.saturating_sub(state.budget))
        } else {
            0
        };
        if extra > 0 {
            ensure!(state.budget < 1000, "已达到单个任务的请求上限");
            if !super::check::allow_more(screen, extra).await? {
                return Ok(());
            }
        }
        Driver {
            log: &mut log,
            store: &project.store,
            observer: &mut (),
        }
        .resume(extra, retry)?;
        self.rows.push(Message::Note("从上次保存的位置继续".into()));
        self.execute(
            screen,
            Job::Resume {
                project,
                id,
                log,
                model,
            },
            "",
        )
        .await
    }

    fn restore(&mut self, id: &str) -> Result<()> {
        let project = self.repo()?;
        let items = project.read(id, None)?;
        let state = State::from(&items)?;
        let spec = state.spec;
        let summary = Summary::new(id, &items)?;
        let inherited = if spec.mode == Mode::Ask
            && spec.base != state.tree
            && let Some(parent) = &spec.parent
        {
            project
                .summary(&parent.id)
                .ok()
                .filter(|parent| parent.tree == state.tree && parent.status != "applied")
                .map(|s| s.id)
        } else {
            None
        };
        self.reset();
        self.editor = Editor::default();
        self.draft = inherited;
        self.origin = (spec.mode != Mode::Demo).then(|| spec.provider.clone());
        self.mode = if spec.mode == Mode::Ask {
            Mode::Ask
        } else {
            Mode::Propose
        };
        self.history = spec.dialogue.clone().unwrap_or_default();
        for (question, answer) in self.history.pairs() {
            self.previous.push(question.into());
            self.rows.push(Message::User(question.into()));
            self.rows.push(Message::Answer(answer.into()));
        }
        match spec.mode {
            Mode::Demo => self.rows.push(Message::Note("离线演示 · 固定脚本".into())),
            Mode::Verify if spec.dialogue.is_some() => {
                self.rows
                    .push(Message::Note(format!("复验补丁 · {}", spec.goal)));
            }
            _ => {
                self.previous.push(spec.goal.clone());
                self.rows.push(Message::User(spec.goal.clone()));
            }
        }
        self.rows.extend(super::worker::replay(&items));
        self.finish(summary);
        if state.publishing == Some(Direction::Undo) {
            self.draft = None;
            self.applied.push(id.into());
        }
        self.hint = "已打开本地记录 · Ctrl+O 查看详情".into();
        Ok(())
    }

    async fn review(&mut self, screen: &mut Screen, requested: Option<Direction>) -> Result<()> {
        let id = match requested {
            Some(Direction::Undo) => self.applied.last().context("当前对话没有可撤销的补丁")?,
            Some(Direction::Apply) => self.draft.as_ref().context("没有待应用的补丁")?,
            None => self
                .draft
                .as_ref()
                .or(self.latest.as_ref())
                .context("没有可查看的补丁")?,
        }
        .clone();
        self.review_at(screen, id, requested).await
    }

    async fn review_at(
        &mut self,
        screen: &mut Screen,
        id: String,
        requested: Option<Direction>,
    ) -> Result<()> {
        if let Some(direction) = review::review(screen, self.repo()?, &id, requested).await? {
            let text = match direction {
                Direction::Apply => {
                    self.applied.push(id);
                    self.draft = None;
                    "已应用补丁 · 用 /undo 撤销"
                }
                Direction::Undo => {
                    self.applied.retain(|applied| applied != &id);
                    "已撤销补丁 · 保留其他文件改动"
                }
            };
            self.rows.push(Message::Note(text.into()));
            self.scroll = 0;
        }
        Ok(())
    }

    fn repo(&self) -> Result<&Project> {
        self.project
            .as_ref()
            .context("请先用 /open 路径 打开 Git 项目")
    }

    fn drain(&mut self, rx: &mut mpsc::UnboundedReceiver<Update>) {
        let busy = self.busy.as_mut().unwrap();
        while let Ok(update) = rx.try_recv() {
            match update {
                Update::Partial(text) => busy.partial.push_str(&text),
                Update::Status(text) => {
                    busy.label = text;
                    busy.partial.clear();
                }
                Update::Row(Message::Answer(text)) => {
                    busy.partial.clear();
                    if !text.trim().is_empty() {
                        self.rows.push(Message::Answer(text));
                    }
                }
                Update::Row(msg) => self.rows.push(msg),
            }
        }
    }

    async fn execute(&mut self, screen: &mut Screen, job: Job, input: &str) -> Result<()> {
        self.busy = Some(Busy {
            label: "准备快照".into(),
            start: Instant::now(),
            partial: String::new(),
        });
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (stop, cancel) = oneshot::channel();
        let mut stop = Some(stop);
        let future = job.run(tx, cancel);
        tokio::pin!(future);
        let mut clock = tokio::time::interval(Duration::from_millis(66));
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let result = loop {
            self.drain(&mut rx);
            screen.draw(|f| self.draw(f))?;
            tokio::select! {
                result=&mut future => break result,
                event=screen.next()=>{
                    let event=match event {
                        Ok(event)=>event,
                        Err(e)=>{
                            // Let the driver record the pause and terminate any
                            // running check before leaving the alternate screen.
                            drop(stop.take());
                            let _=future.await;
                            return Err(e);
                        }
                    };
                    if matches!(self.input(event),Intent::Stop) && let Some(tx)=stop.take() {
                        let _=tx.send(());
                        self.hint="正在停止任务…".into();
                    }
                }
                _=clock.tick()=>{}
            }
        };
        self.drain(&mut rx);
        self.busy = None;
        self.hint.clear();
        match result? {
            Outcome::Text(answer) => {
                self.history.remember(input, &answer);
                self.rows.push(Message::Answer(answer));
            }
            Outcome::Recorded(run) => self.finish(*run),
            Outcome::Cancelled => self
                .rows
                .push(Message::Note("已中断，本轮未加入模型上下文".into())),
        }
        Ok(())
    }

    fn finish(&mut self, run: Summary) {
        self.latest = Some(run.id.clone());
        if run.mode != Mode::Demo
            && let Some(text) = &run.answer
        {
            self.history.remember(&run.goal, text);
        } else if run.mode == Mode::Propose && run.passed == Some(true) && run.paused.is_none() {
            let note = if run.initial_passed == Some(true) {
                "初始检查已通过，未调用模型。"
            } else {
                "修复后的检查已通过。"
            };
            self.history.remember(&run.goal, note);
        }
        if matches!(run.mode, Mode::Propose | Mode::Verify) {
            self.draft = (run.tree != run.base).then(|| run.id.clone());
        }
        if run.status == "applied" {
            self.draft = None;
            self.applied.push(run.id);
            self.rows
                .push(Message::Note("已应用补丁 · 用 /undo 撤销".into()));
        } else if run.status == "publishing" {
            self.rows.push(Message::Problem(
                "补丁操作中断 · 用 /resume 重新审阅并确认".into(),
            ));
        } else if matches!(run.status, "open" | "check_pending") {
            self.rows.push(Message::Problem(format!(
                "任务未结束 · {} · /resume 继续 · Ctrl+O 查看详情",
                run.id
            )));
        } else if run.mode == Mode::Verify {
            let status = match run.passed {
                Some(true) if run.tree == run.base => {
                    Message::Note("检查通过 · 没有文件改动".into())
                }
                Some(true) => Message::Note("检查通过 · Ctrl+G 审阅当前补丁".into()),
                Some(false) if self.check.is_none() => Message::Problem(
                    "检查失败 · 可继续描述如何修复，或用 /check 重新设置检查".into(),
                ),
                Some(false) => {
                    Message::Problem("检查失败 · 可继续描述如何修复，或用 /verify 重试".into())
                }
                None => Message::Problem("检查中断 · 结果未知，请先检查执行记录".into()),
            };
            self.rows.push(status);
        } else if let Some(reason) = &run.paused {
            let hint = if reason.contains("401")
                || reason.contains("403")
                || reason.contains("HTTP 404")
            {
                "/model 检查服务地址、模型和密钥"
            } else {
                "/resume 继续 · Ctrl+O 查看工具记录"
            };
            self.rows.push(Message::Problem(format!(
                "{reason}\n任务 {} 已暂停 · {hint}",
                run.id
            )));
        } else if run.mode == Mode::Demo {
            self.rows.push(Message::Note(
                "离线演示完成 · Ctrl+G 查看修复 · 此补丁不会写入项目".into(),
            ));
        } else if run.initial_passed == Some(true) {
            self.rows
                .push(Message::Note("初始检查已通过 · 未调用模型".into()));
        } else if run.mode == Mode::Propose {
            let effect = if run.tree == run.start {
                "本轮没有文件改动"
            } else if run.tree == run.base {
                "补丁已还原"
            } else {
                "已生成补丁"
            };
            let check = match run.passed {
                Some(true) => "检查通过",
                Some(false) => "检查失败",
                None if run.tree != run.base => "尚未验证",
                None => "未执行检查",
            };
            self.rows.push(Message::Note(format!("{effect} · {check}")));
        } else if run.status == "uninspected" {
            self.rows.push(Message::Note("本轮未读取项目文件".into()));
        }
    }
}

#[cfg(test)]
mod tests;
