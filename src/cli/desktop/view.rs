mod api;
mod changes;
mod code;
mod effort;
use super::{Desktop, Message, Sheet, library::name};
use flash::profile::Auth;
use maud::{DOCTYPE, Markup, PreEscaped, html};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use serde_json::json;

fn icon(name: &str) -> Markup {
    let path = match name {
        "terminal" => {
            "M4 5h16a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1Zm3 4 3 3-3 3m6 0h4"
        }
        "play" => "M7 4l13 8-13 8V4Z",
        "attach" => "M20 11 11 20a6 6 0 0 1-8-8l9-9a4 4 0 1 1 5.6 5.6l-9 9a2 2 0 1 1-2.8-2.8l8-8",
        "history" => "M3 10a9 9 0 1 1 1.5 7M3 4v6h6m3-3v5l3 2",
        "key" => "M13 13a6 6 0 1 0-2-2l-8 8v3h4v-3h3v-3h2Zm3-6h.1",
        "diff" => {
            "M14 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9l-6-6ZM14 3v6h6M8 10h4m-2-2v4m-2 4h6"
        }
        "code" => "m7 6-5 6 5 6m10-12 5 6-5 6M14 4l-4 16",
        "folder" => {
            "M5 5h5l2 2h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2ZM3 10h18"
        }
        "open" => "M3 17V6a2 2 0 0 1 2-2h5l2 2h6a2 2 0 0 1 2 2M3 19l3-9h16l-3 9H3Z",
        "search" => "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0Zm-2 5 6 6",
        "eye" => "M2 12s3-7 10-7 10 7 10 7-3 7-10 7S2 12 2 12Zm13 0a3 3 0 1 1-6 0 3 3 0 1 1 6 0",
        "panel" => {
            "M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2Z M9 4v16"
        }
        "new" => {
            "M12 5H6a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2v-6 M10 11l8-8 3 3-8 8-4 1 1-4Z"
        }
        "chat" => {
            "M20.5 11.5c0 4.6-3.8 8.1-8.6 8.1a9 9 0 0 1-4.1-1l-4.3 1.6 1.2-4.4A7.3 7.3 0 0 1 3.4 11.5 8.2 8.2 0 0 1 12 3.4c4.7 0 8.5 3.6 8.5 8.1Z"
        }
        "settings" => {
            "M3 7h3m4 0h11M3 17h11m4 0h3 M6 7a2 2 0 1 0 4 0 2 2 0 1 0-4 0 M14 17a2 2 0 1 0 4 0 2 2 0 1 0-4 0"
        }
        "down" => "m7 10 5 5 5-5",
        "back" => "m10 6-6 6 6 6 M4 12h16",
        "right" => "m9 6 6 6-6 6",
        "arrow" => "M4 12h16m-6-6 6 6-6 6",
        "up" => "M12 20V4m-7 7 7-7 7 7",
        "close" => "m6 6 12 12M18 6 6 18",
        "check" => "m4 12 5 5L20 6",
        "external" => {
            "M13 4h7v7M20 4 10 14 M10 5H6a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2v-4"
        }
        "model" => "m12 3 9 5-9 5-9-5 9-5Zm-9 9 9 5 9-5M3 16l9 5 9-5",
        "copy" => "M5 14H4V4h10v1 M9 9h11v11H9z",
        "help" => {
            "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M9 9a3 3 0 1 1 5 2.24c-1.2 1-2 1.3-2 2.76m0 3h.01"
        }
        "team" => {
            "M13 8a4 4 0 1 1-8 0 4 4 0 1 1 8 0M2 20a7 6 0 0 1 14 0m0-16a4 4 0 0 1 0 8m2 3a5 5 0 0 1 4 5"
        }
        "gauge" => "M3 18a10 10 0 1 1 18 0M12 15l5-6m-4 7a1.5 1.5 0 1 1-3 0 1.5 1.5 0 1 1 3 0Z",
        "sun" => {
            "M16 12a4 4 0 1 1-8 0 4 4 0 1 1 8 0M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.4 1.4M17.6 17.6 19 19m0-14-1.4 1.4M6.4 17.6 5 19"
        }
        "browser" => "M3 6q0-2 2-2h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2ZM3 9h18M6.5 6.5h.1m2.6 0h.1",
        _ => "",
    };
    html! {svg class="icon" viewBox="0 0 24 24" aria-hidden="true" {path d=(path){}}}
}

fn bolt() -> Markup {
    html! {
        svg class="bolt" viewBox="0 0 32 32" aria-hidden="true" {
            path d="M15.1 2h12L16.6 13.3h9.6L9.1 30l3.6-12H4.5Z" fill="currentColor" {}
            path d="m4.5 18 12.1-4.7 9.6 0-13.5 4.7Z" fill="#000" opacity=".14" {}
        }
    }
}

fn control(action: &str, name: &str, label: &str) -> Markup {
    html! {button.bare data-do=(action) aria-label=(label) title=(label) {(icon(name))}}
}

pub(super) fn page() -> String {
    html! {
        (DOCTYPE)
        html lang="zh-CN" {
            head {
                meta charset="utf-8";
                meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";
                title {"Flash"}
                style {(PreEscaped(include_str!("screen.css")))}
            }
            body {
                aside #side {
                    .traffic data-drag { (control("collapse","panel","收起侧栏  ⌘B")) }
                    nav #rail {}
                }
                main {
                    header data-drag {
                        (control("collapse","panel","展开侧栏  ⌘B"))
                        #top {}
                        #change {}
                        (control("help","help","快速上手与快捷键  ⌘/"))
                        label.appearance.bare title="外观" {
                            (icon("sun"))
                            select #theme aria-label="外观" {
                                option value="system" {"跟随系统"}
                                option value="light" {"浅色"}
                                option value="dark" {"深色"}
                            }
                        }
                    }
                    .workspace {
                    section #scroll {
                        #welcome {
                            (PreEscaped(include_str!("landscape.svg")))
                            #greeting {}
                        }
                        #stream {
                            #transcript {}
                            #receipt {}
                            #activity aria-live="polite" {
                                #partial {}
                                .pending { .spinner {} span #status {} button.secondary.stop-example data-do="stop" {"停止"} }
                            }
                        }
                        #dock {
                            #picker role="listbox" aria-label="引用文件" hidden {}
                            #editor {
                                textarea #prompt rows="2" aria-label="对话" placeholder="想一起做点什么？" spellcheck="false" autocomplete="off" {}
                                #tools {}
                            }
                            #suggestions {}
                        }
                    }
                    aside #inspector {}
                    }
                }
                #modal {}
                #notice role="alert" {}
            }
        }
    }.into_string()
}

fn markdown(text: &str) -> Markup {
    // The model controls only text and built-in formatting. Disallow raw
    // HTML, links, image loading and attributes, including in nested blocks.
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let mut block = None::<(String, String)>;
    let events = Parser::new_ext(text, options).filter_map(|event| match event {
        Event::Start(Tag::CodeBlock(kind)) => {
            let language = match kind {
                CodeBlockKind::Fenced(info) => info.into_string(),
                CodeBlockKind::Indented => String::new(),
            };
            block = Some((language, String::new()));
            None
        }
        Event::Text(part) if block.is_some() => {
            block.as_mut()?.1.push_str(&part);
            None
        }
        Event::End(TagEnd::CodeBlock) => {
            let (language, text) = block.take()?;
            Some(Event::Html(
                code::block(&language, &text).into_string().into(),
            ))
        }
        Event::Html(s) | Event::InlineHtml(s) => Some(Event::Text(s)),
        Event::Start(Tag::Link { .. } | Tag::Image { .. })
        | Event::End(TagEnd::Image | TagEnd::Link) => None,
        other => Some(other),
    });
    let mut out = String::new();
    pulldown_cmark::html::push_html(&mut out, events);
    PreEscaped(out)
}

fn tool_label(name: &str, ok: bool) -> &str {
    match name {
        "list" => "浏览目录",
        "search" => "搜索",
        "read" => "读取",
        "plan" => "计划",
        "edit_line" | "edit" => "编辑",
        "diff" => "查看改动",
        "create" => "创建",
        "delete" => "删除",
        "check" if ok => "检查通过",
        "check" => "检查未通过",
        _ => name,
    }
}

pub(super) fn row(msg: &Message) -> Markup {
    match msg {
        Message::User(text) => html! {.question {(text)}},
        Message::Answer(text) if !text.trim().is_empty() => html! {
            article {
                .byline {(bolt()) "Flash"}
                .answer {(markdown(text))}
                (control("copy","copy","复制回答"))
            }
        },
        Message::Tool {
            name,
            target,
            ok,
            detail,
        } => html! {
            details.tool.error[!*ok] {
                summary title=(format!("{name} {target}")) {
                    (icon(if *ok {"check"} else {"close"}))
                    (tool_label(name, *ok))
                    @if !ok && name != "check" { "失败" }
                    @if name == "plan" && *ok {
                        @let done = detail.lines().filter(|s| s.starts_with("[x] ")).count();
                        @let remaining = detail.lines().filter(|s| s.starts_with("[ ] ")).count();
                        span.cut {(done) " / " (done + remaining)}
                    } @else if !target.is_empty() {
                        span.cut {(target)}
                    }
                    (icon("right"))
                }
                pre {(detail)}
            }
        },
        Message::Note(s) => html! {.note {(s)}},
        Message::Problem(s) => html! {.note.error {(s)}},
        Message::Answer(_) => html! {},
    }
}

fn command_warning(command: &str) -> Markup {
    html! {
        p {"命令在临时副本中以你的系统权限运行，可以访问副本之外的文件和网络。"}
        pre.command {(command)}
    }
}

fn age(updated: u64) -> String {
    let seconds = flash::journal::now_ms().saturating_sub(updated) / 1000;
    match seconds {
        0..60 => "刚刚".into(),
        60..3600 => format!("{} 分钟前", seconds / 60),
        3600..86400 => format!("{} 小时前", seconds / 3600),
        _ => format!("{} 天前", seconds / 86400),
    }
}

fn login() -> Markup {
    html! {button.primary data-do="login" {"使用 ChatGPT 登录" (icon("arrow"))}}
}

impl Desktop {
    fn managed(&self) -> bool {
        self.profile
            .as_ref()
            .is_some_and(|p| p.auth() == Auth::ChatGpt)
    }

    pub(super) fn title(&self) -> &str {
        self.messages
            .iter()
            .find_map(|msg| match msg {
                Message::User(text) => text.lines().next(),
                _ => None,
            })
            .unwrap_or("新对话")
    }

    fn rail(&self) -> Markup {
        html! {
            .brand { (bolt()) "Flash" }
            button.item data-do="new" {(icon("new")) "新对话" kbd {"⌘ N"}}
            button.item data-do="open" {(icon("open")) "打开项目" kbd {"⌘ O"}}
            @if self.library.project.is_some() || self.profile.is_some() {
                button.item data-do="search" {(icon("search")) "搜索会话" kbd {"⌘ K"}}
            }
            .threads {
                @if !self.library.recent.is_empty() {
                    .group {"项目"}
                    @for (index, path) in self.library.recent.iter().enumerate() {
                        @let active = self.library.project.as_ref().is_some_and(|p|p.root == *path);
                        .project.current[active] {
                            button.item data-do=(if active {"focus"} else {"recent"}) data-value=(index) title=(path.display()) {
                                (icon("folder")) span.cut {(name(path))}
                            }
                            @if active {(control("leave","close","关闭项目，返回普通对话"))}
                        }
                    }
                }
                @if self.library.project.is_some() || self.profile.is_some() {
                    .group { @if self.library.project.is_some() {"最近任务"} @else {"最近会话"} }
                    @if self.library.project.is_none() && self.chat.id.is_none() && !self.messages.is_empty() {
                        button.item.current data-do="focus" {(icon("chat")) span.cut {(self.title())}}
                    }
                    @for entry in self.library.entries.iter().take(24) {
                        button.item.current[self.library.latest.as_ref().is_some_and(|r|r.id==entry.id) || self.chat.id.as_ref()==Some(&entry.id)] data-do="restore" data-value=(entry.id) title=(entry.label) {
                            (icon("chat")) span.cut {(entry.label)}
                            @if matches!(entry.status,"paused"|"open"|"check_pending") { i.dot title="已暂停" {} }
                        }
                    }
                    @if self.library.entries.is_empty() && self.messages.is_empty() {
                        .empty-list {
                            @if self.library.project.is_some() {"项目中的任务会保存在这里"}
                            @else if self.temporary() {"本次对话不会保存"}
                            @else {"Flash 会在本机保留对话记录"}
                        }
                    }
                } @else if !self.messages.is_empty() {
                    .group {"当前会话"}
                    button.item.current data-do="focus" {(icon("chat")) span.cut {(self.title())}}
                }
            }
            button.account data-do="settings" title="模型与账号  ⌘," {
                .avatar.live[self.profile.is_some()] {(icon("model"))}
                .cut { b {(self.model().unwrap_or("连接模型"))}
                    small.cut {
                        @if let Some(level) = self.selected_effort() { "ChatGPT · " (level) }
                        @else if self.managed() {"OpenAI · ChatGPT"}
                        @else if self.profile.is_some() {"模型设置"}
                        @else {"尚未配置"}
                    }
                }
                (icon("settings"))
            }
        }
    }

    fn model(&self) -> Option<&str> {
        self.profile.as_ref().map(|p| p.config().model.as_str())
    }

    fn hero(&self) -> Markup {
        html! {
            @if self.profile.is_none() {
                h1 {"你好，我是 Flash"}
                p {"连接模型，开始对话。打开项目，一起写代码。"}
                .actions { (login()) button.secondary data-do="api" {(icon("key")) "API Key 或本地模型"} }
                button.try data-do="demo" {(icon("play")) "先体验一次离线修复"}
            } @else {
                h1 {"今天想做点什么？"}
            }
        }
    }

    fn tools(&self) -> Markup {
        html! {
            @if self.library.project.is_some() {
                (control("attach","attach","引用项目文件  @"))
                button.chip.mode data-do="mode" title="切换编程与只读模式" {
                    @if self.mode==flash::run::Mode::Ask { (icon("eye")) "只读" }
                    @else { (icon("code")) "编程" }
                    (icon("down"))
                }
            } @else {
                button.chip data-do="open" {(icon("folder")) "打开项目"}
            }
            button.chip data-do="settings" { (icon("model")) span.cut {(self.model().unwrap_or("选择模型"))} (icon("down")) }
            @if self.managed() {
                @let level = self.selected_effort().unwrap_or("默认");
                button.chip.effort data-do="efforts" title=(format!("推理强度 · {level}")) aria-label=(format!("推理强度 · {level}")) {
                    (icon("gauge")) span.caption {"推理"} span.cut {(level)} (icon("down"))
                }
            }
            .spacer {}
            @if self.library.project.is_some() && self.mode==flash::run::Mode::Propose {
                button.bare.check.active[self.check.is_some()] data-do="check" aria-label="设置检查命令" title=(self.check.as_deref().unwrap_or("给下一轮设置检查命令")) {
                    (icon("terminal"))
                }
            }
            @if self.status.is_some() {
                button.send data-do="stop" aria-label="停止" title="停止  Esc" { i {} }
            } @else {
                button.send data-do="send" aria-label="发送" title="发送  ↵" {(icon("up"))}
            }
        }
    }

    fn help(&self) -> Markup {
        let keys = [
            ("新对话", "⌘ N"),
            ("打开项目", "⌘ O"),
            ("搜索会话", "⌘ K"),
            ("模型与账号", "⌘ ,"),
            ("显示侧栏", "⌘ B"),
            ("换行", "⇧ ↵"),
            ("引用文件", "@  Tab"),
            ("停止或关闭", "Esc"),
        ];
        html! {
            h2 #dialog-title {"快速上手"}
            .guide {
                div {(icon("model")) span {"用 ChatGPT 登录，或连接 API 与本地模型。"}}
                div {(icon("folder")) span {"打开 Git 项目，输入 " b {"@"} " 选择文件。只想了解代码时，可切到「只读」。"}}
                div {(icon("diff")) span {"在「编程」模式下提出修改要求。审阅补丁，运行检查，确认后再写入项目。"}}
            }
            .shortcuts {
                @for (action, key) in keys {
                    div {(action) kbd {(key)}}
                }
            }
            .actions {
                @if self.messages.is_empty() { button.secondary data-do="demo" {(icon("play")) "离线示例"} }
                @if self.profile.is_none() {
                    button.primary data-do="settings" {"连接模型"}
                } @else {
                    button.primary data-do="dismiss" {"知道了"}
                }
            }
        }
    }

    fn sheet(&self) -> Markup {
        let Some(sheet) = &self.sheet else {
            return html! {};
        };
        html! {
            .scrim {
                section.sheet role="dialog" aria-modal="true" aria-labelledby="dialog-title" {
                    @if self.status.is_none() || matches!(sheet,Sheet::Api) { (control("dismiss","close","关闭  Esc")) }
                    @match sheet {
                        Sheet::Help => {(self.help())}
                        Sheet::Demo => {
                            .seal {(icon("code"))}
                            h2 #dialog-title {"修复丢失的最后一页"}
                            p {"Flash 将在临时目录创建一份 Rust 示例。它按固定步骤复现问题、修复代码，再运行测试。无需账号，演示不会读写你的项目。"}
                            (command_warning(crate::cli::demo::CHECK))
                            .actions {
                                button.secondary data-do="dismiss" {"取消"}
                                button.primary data-do="runDemo" {"运行示例"}
                            }
                        }
                        Sheet::Api => {(self.api_form())}
                        Sheet::Restart(prompt) => {
                            h2 #dialog-title { @if prompt.retry {"重新执行中断的检查？"} @else {"继续上次的任务？"} }
                            @if prompt.retry { p.warning {"上次检查结果未知。重新执行可能重复命令的副作用。"} }
                            @if prompt.extra>0 {p {"将增加 " (prompt.extra) " 次模型请求额度。"} }
                            @if let Some(command)=&prompt.command { (command_warning(command)) }
                            .actions {
                                button.secondary data-do="dismiss" {"取消"}
                                button.primary data-do="restart" {"确认继续"}
                            }
                        }
                        Sheet::Check(form) => {
                            h2 #dialog-title { @if form.revision.is_some() {"检查当前补丁"} @else {"下一轮检查命令"} }
                            p {
                                @if form.revision.is_some() {"将在临时副本中验证这份补丁。"}
                                @else {"允许模型在下一轮编程时运行这条命令。"}
                            }
                            input #command type="text" autocomplete="off" value=(form.command) spellcheck="false" placeholder="例如 cargo test --locked";
                            .actions {
                                @if form.revision.is_none() && self.check.is_some() {
                                    button.secondary data-do="clearCheck" {"移除"}
                                } @else {
                                    button.secondary data-do="dismiss" {"取消"}
                                }
                                button.primary data-do="showCommand" {"下一步" (icon("arrow"))}
                            }
                        }
                        Sheet::Approval(check) => {
                            h2 #dialog-title {"允许执行这条命令？"}
                            (command_warning(&check.command))
                            .actions {
                                button.secondary data-do="dismiss" {"取消"}
                                button.primary data-do="approve" { @if check.revision.is_some() {"运行检查"} @else {"允许下一轮使用"} }
                            }
                        }
                        Sheet::Confirm(preview) => {(changes::confirm(self,preview))}
                        Sheet::Search => {
                            h2 #dialog-title {@if self.library.project.is_none() {"搜索本机对话"} @else {"搜索项目会话"}}
                            @if self.library.project.is_none() && self.profile.is_none() {
                                p {"先打开项目，即可查看本地记录。"}
                                button.primary data-do="open" {(icon("folder")) "打开项目"}
                            } @else {
                                input #search type="search" placeholder="搜索任务、模型或编号" autocomplete="off" spellcheck="false";
                                .options {
                                    @for entry in &self.library.entries {
                                        button.option data-do="restore" data-value=(entry.id) title=(entry.id) {
                                            (icon("chat"))
                                            .cut { b.cut {(entry.label)} small {(entry.model) " · " (age(entry.updated))} }
                                        }
                                    }
                                    .empty-list {"没有匹配的会话"}
                                }
                            }
                        }
                        Sheet::Settings => {
                            h2 #dialog-title {"模型与账号"}
                            @if let Some(name) = self.model() {
                                .setting { (icon("model")) b.cut {(name)} .spacer {} small {"当前模型"} }
                            }
                            @if self.managed() {
                                button.option data-do="login" {(icon("model")) "切换 ChatGPT 模型" (icon("right"))}
                                button.option data-do="efforts" {
                                    (icon("gauge")) "推理强度" small.cut {(self.selected_effort().unwrap_or("模型默认"))} (icon("right"))
                                }
                            } @else {
                                p {"在默认浏览器中登录 OpenAI。Flash 不会读取你的密码。"}
                                (login())
                            }
                            button.option.api-option data-do="api" {(icon("key")) "API Key 或本地模型" (icon("right"))}
                            @if self.managed() || self.home.join("openai/auth.json").is_file() {
                                button.option.danger data-do="logout" {"退出 ChatGPT 登录"}
                            }
                        }
                        Sheet::Login => {
                            .seal {(icon("browser"))}
                            h2 #dialog-title {"在浏览器中继续"}
                            p {"完成 ChatGPT 登录后，回到这里选择模型。"}
                            button.secondary data-do="stop" {"取消登录"}
                        }
                        Sheet::LoadingEfforts => {
                            h2 #dialog-title {"推理强度"}
                            .pending { .spinner {} "正在获取当前模型的可用等级" }
                            .actions { button.secondary data-do="stop" {"取消"} }
                        }
                        Sheet::Models => {(self.model_list())}
                        Sheet::Effort(index) => {(self.effort_picker(&self.catalog[*index]))}
                        Sheet::Logout => {
                            h2 #dialog-title {"退出 ChatGPT 登录？"}
                            p {"只退出 Flash 使用的账号。其他应用不受影响。"}
                            .actions {
                                button.secondary data-do="dismiss" {"取消"}
                                button.primary data-do="confirmLogout" {"退出登录"}
                            }
                        }
                    }
                }
            }
        }
    }

    fn receipt(&self) -> Markup {
        let Some(run) = self
            .library
            .latest
            .as_ref()
            .filter(|_| self.status.is_none())
        else {
            return html! {};
        };
        let failed = run.mode == flash::run::Mode::Verify && run.passed == Some(false);
        let tokens = run
            .usage
            .prompt_tokens
            .saturating_add(run.usage.completion_tokens);
        html! {
            .receipt {
                @if run.mode==flash::run::Mode::Demo {
                    button.secondary data-do="new" {"结束体验"}
                } @else if failed {
                    button.secondary data-do="verify" {"重新检查"}
                } @else if matches!(run.status,"paused"|"open"|"check_pending"|"publishing") {
                    button.secondary data-do="resume" { (icon("play"))
                        @if run.status=="publishing" {"继续审阅"} @else {"继续任务"}
                    }
                }
                span title=(run.id) { (run.model) }
                @if run.mode!=flash::run::Mode::Demo && run.requests>0 { span { (run.requests) " 次请求" } }
                @if run.tools>0 { span { (run.tools) " 次工具调用" } }
                @if run.reported>0 { span { (tokens) " tokens" } }
            }
        }
    }

    pub(super) fn frame(&self) -> String {
        let notice = html! {
            @if let Some(text) = &self.error { .toast { span {(text)} (control("dismiss","close","关闭提示")) } }
        };
        let suggestions = html! {
            @if self.library.project.is_some() {
                button.suggestion data-do="fill" {"梳理项目结构和入口"}
                button.suggestion data-do="fill" {"帮我找到测试命令"}
            } @else {
                button.suggestion data-do="fill" {"帮我设计一个 Rust 命令行工具"}
                button.suggestion data-do="fill" {"解释这段代码"}
                button.suggestion data-do="demo" {(icon("play")) "离线示例"}
            }
        };
        let header = html! {
            @if self.example.is_some() {span.cut {"离线示例"} (icon("right"))}
            @else if let Some(repo) = &self.library.project {
                button.crumb data-do="open" title=(repo.root.display()) { (icon("folder")) span.cut {(name(&repo.root))} }
                (icon("right"))
            }
            span.cut {(self.title())}
            @if self.library.project.is_none() && self.profile.is_some() && self.example.is_none() {
                .spacer {}
                @if self.messages.is_empty() && self.profile.as_ref().is_some_and(|p|p.auth()!=Auth::Session) {
                    button.privacy.active[self.temporary()] data-do="temporary" title="切换是否保存本次普通对话" {
                        (icon("history"))
                        @if self.temporary() {"临时对话"} @else {"本机保存"}
                    }
                } @else if self.temporary() { small {"临时对话"} }
            }
        };
        let rows = html! { @for msg in &self.messages { (row(msg)) } };
        json!({
            "parts":{
                "receipt":self.receipt().into_string(),
                "change":self.diff_toggle().into_string(), "inspector":self.diff().into_string(),
                "rail":self.rail().into_string(), "top":header.into_string(),
                "greeting":self.hero().into_string(), "tools":self.tools().into_string(),
                "transcript":rows.into_string(), "modal":self.sheet().into_string(),
                "suggestions":suggestions.into_string(), "notice":notice.into_string(),
            },
            "appearance":self.library.appearance,
            "models":self.discovered,
            "example":self.example.is_some(),
            "project":self.library.project.is_some(), "connected":self.profile.is_some(), "empty":self.messages.is_empty(),
            "generation":self.generation, "status":self.status,
        })
        .to_string()
    }
}
