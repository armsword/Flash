use super::*;
use serde_json::Value;
use std::process::Command;
use tempfile::tempdir;

fn part(app: &Desktop, key: &str) -> String {
    let data: Value = serde_json::from_str(&app.frame()).unwrap();
    data["parts"][key].as_str().unwrap().to_owned()
}

fn account_model(id: &str, levels: &[&str]) -> ModelOption {
    use flash::model::codex::ReasoningEffort;

    let efforts: Vec<_> = levels
        .iter()
        .map(|level| ReasoningEffort::try_from((*level).to_owned()).unwrap())
        .collect();
    ModelOption {
        id: id.to_owned(),
        default_effort: efforts
            .iter()
            .find(|level| level.as_str() == "medium")
            .cloned(),
        efforts,
    }
}

fn available_models() -> Vec<ModelOption> {
    vec![
        account_model(
            "sample-model",
            &["low", "medium", "high", "xhigh", "max", "ultra"],
        ),
        account_model("sample-mini", &["low", "medium", "high"]),
    ]
}

#[test]
fn effort_selection_is_bound_to_a_model_and_only_committed_after_confirmation() -> Result<()> {
    let home = tempdir()?;
    let mut app = Desktop::new(home.path().into());
    app.finish(Completion::Catalog(Some(available_models())))?;
    app.request(Request::Select("sample-model".into()))?;
    let modal = part(&app, "modal");
    assert!(modal.contains("极高") && modal.contains("Max") && modal.contains("Ultra"));
    assert!(modal.contains("当前为中"));
    assert!(modal.contains("可自动委派子任务"));
    assert_eq!(modal.matches(r#"class="bars""#).count(), 5);
    assert!(Profile::load(home.path())?.is_none());
    app.request(Request::BackToModels)?;
    app.request(Request::Select("sample-mini".into()))?;
    assert!(!part(&app, "modal").contains("Max"));
    assert!(app.request(Request::ChooseEffort("max".into())).is_err());
    assert!(Profile::load(home.path())?.is_none());
    app.request(Request::BackToModels)?;
    app.request(Request::Select("sample-model".into()))?;
    app.request(Request::ChooseEffort("xhigh".into()))?;
    let mut reopened = Desktop::new(home.path().into());
    assert!(part(&reopened, "rail").contains("极高"));
    assert!(
        reopened
            .request(Request::ChooseEffort("max".into()))
            .is_err()
    );
    reopened.finish(Completion::Catalog(Some(available_models())))?;
    reopened.request(Request::Select("sample-mini".into()))?;
    reopened.request(Request::Dismiss)?;
    assert_eq!(
        reopened.profile.as_ref().unwrap().config().model,
        "sample-model"
    );
    assert!(part(&reopened, "rail").contains("极高"));
    reopened.finish(Completion::Catalog(Some(available_models())))?;
    reopened.request(Request::Select("sample-model".into()))?;
    reopened.request(Request::ChooseEffort(String::new()))?;
    assert!(
        Profile::load(home.path())?
            .unwrap()
            .config()
            .reasoning_effort
            .is_none()
    );
    Ok(())
}

#[test]
fn active_model_effort_can_change_without_losing_the_conversation_or_reauthenticating() -> Result<()>
{
    let home = tempdir()?;
    let mut app = Desktop::new(home.path().into());
    assert!(!part(&app, "tools").contains("efforts"));
    assert!(app.request(Request::Efforts).is_err());
    app.activate(Profile::chatgpt("sample-model".into())?)?;
    app.messages.push(Message::User("正在讨论的问题".into()));
    let generation = app.generation;
    assert!(part(&app, "tools").contains("推理强度 · 默认"));
    // Simulate the response after a restart. This test needs no Codex installation.
    app.sheet = Some(Sheet::LoadingEfforts);
    app.finish(Completion::Catalog(Some(available_models())))?;
    assert!(part(&app, "modal").contains("Ultra"));
    app.request(Request::ChooseEffort("max".into()))?;
    assert!(part(&app, "tools").contains("推理强度 · Max"));
    app.request(Request::Settings)?;
    assert!(part(&app, "modal").contains("Max"));
    assert!(app.request(Request::Efforts)?.is_none());
    assert!(part(&app, "modal").contains(r#"data-value="max" title="max" aria-pressed="true""#));
    app.request(Request::ChooseEffort("high".into()))?;
    assert_eq!(app.generation, generation);
    assert!(part(&app, "transcript").contains("正在讨论的问题"));
    assert!(part(&Desktop::new(home.path().into()), "tools").contains("推理强度 · 高"));
    app.sheet = Some(Sheet::LoadingEfforts);
    app.finish(Completion::Catalog(Some(vec![account_model(
        "other",
        &["max"],
    )])))?;
    assert!(matches!(app.sheet, Some(Sheet::Models)));
    assert!(part(&app, "notice").contains("当前模型"));
    assert!(app.request(Request::ChooseEffort("max".into())).is_err());
    Ok(())
}

#[test]
fn choose_only_from_account_and_restore_selection() -> Result<()> {
    let home = tempdir()?;
    let mut app = Desktop::new(home.path().to_owned());
    assert!(part(&app, "greeting").contains("使用 ChatGPT 登录"));
    app.sheet = Some(Sheet::Login);
    app.finish(Completion::Catalog(None))?;
    assert!(app.sheet.is_none());
    assert!(app.request(Request::Select("invented".into())).is_err());
    app.finish(Completion::Catalog(Some(vec![account_model(
        "from-account",
        &[],
    )])))?;
    assert!(app.request(Request::Select("invented".into())).is_err());
    app.request(Request::Select("from-account".into()))?;
    let mut reopened = Desktop::new(home.path().to_owned());
    assert!(part(&reopened, "rail").contains("from-account"));
    assert!(!reopened.frame().contains("codex://"));
    reopened.finish(Completion::LoggedOut)?;
    assert!(Profile::load(home.path())?.is_none());
    Ok(())
}

#[test]
fn text_cannot_navigate_or_create_operator_controls() {
    let home = tempdir().unwrap();
    let mut app = Desktop::new(home.path().to_owned());
    app.messages
        .push(Message::User("<script>untrusted()</script>".into()));
    app.messages.push(Message::Answer(
        "**ok** [link](javascript:alert) ![image](https://example.com/pixel)\n\n<button data-do=\"login\">click</button>".into()));
    let html = part(&app, "transcript");
    assert!(html.contains("<strong>ok</strong>"));
    assert!(!html.contains("<script") && !html.contains("<img") && !html.contains("href="));
    assert!(!html.contains("<button data-do=\"login\""));
    assert!(!html.contains("example.com"));
    assert!(serde_json::from_str::<Request>(r#"{"action":"quit"}"#).is_err());
}

#[test]
fn quick_start_does_not_replace_a_confirmation_or_reset_an_active_conversation() -> Result<()> {
    let home = tempdir()?;
    let mut app = Desktop::new(home.path().into());
    app.request(Request::Help)?;
    assert!(part(&app, "modal").contains("离线示例"));
    app.request(Request::Demo)?;
    app.request(Request::Help)?;
    assert!(matches!(app.sheet, Some(Sheet::Demo)));
    app.request(Request::Dismiss)?;
    app.messages.push(Message::User("keep".into()));
    app.request(Request::Help)?;
    assert!(!part(&app, "modal").contains("离线示例"));
    app.request(Request::Dismiss)?;
    assert!(part(&app, "transcript").contains("keep"));
    Ok(())
}

#[test]
fn live_tool_output_does_not_retransmit_the_conversation() -> Result<()> {
    let home = tempdir()?;
    let mut app = Desktop::new(home.path().into());
    app.messages.push(Message::User("x".repeat(1024 * 1024)));
    let tool = Message::Tool {
        name: "read".into(),
        target: "src/main.rs".into(),
        ok: true,
        detail: "<button data-do='publish'>go</button>".into(),
    };
    let expected = view::row(&tool).into_string();
    app.update(Update::Row(tool), &|payload| {
        assert!(payload.len() < 2048);
        let frame: Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(frame["row"], expected);
        assert!(expected.contains("读取") && !expected.contains("<button"));
    });
    assert_eq!(app.messages.len(), 2);
    Ok(())
}

#[tokio::test]
#[ignore = "write isolated view fixtures for visual checks"]
async fn desktop_previews() -> Result<()> {
    let dir = PathBuf::from("target/desktop-qa");
    std::fs::create_dir_all(&dir)?;
    let home = tempdir()?;
    let mut app = Desktop::new(home.path().to_owned());
    let save =
        |name: &str, app: &Desktop| std::fs::write(dir.join(format!("{name}.json")), app.frame());
    std::fs::write(dir.join("index.html"), view::page())?;
    save("welcome", &app)?;
    app.request(Request::Help)?;
    save("help", &app)?;
    app.request(Request::Settings)?;
    save("settings", &app)?;
    app.request(Request::Api)?;
    save("api", &app)?;
    app.sheet = Some(Sheet::Login);
    app.status = Some("等待登录".into());
    save("signing", &app)?;
    app.status = None;
    app.finish(Completion::Catalog(Some(available_models())))?;
    save("catalog", &app)?;
    app.request(Request::Select("sample-model".into()))?;
    save("effort", &app)?;
    app.request(Request::ChooseEffort("xhigh".into()))?;
    save("empty", &app)?;
    app.request(Request::Efforts)?;
    save("chosen", &app)?;
    app.request(Request::Dismiss)?;
    app.request(Request::Settings)?;
    save("managed", &app)?;
    app.request(Request::Dismiss)?;
    app.messages.push(Message::User(
        "怎样用 Rust 定义一个矩形，并计算它的面积？".into(),
    ));
    let answer = "把长和宽放在同一个结构体里。把面积计算定义为方法，调用时只需写 `rect.area()`。\n\n```rust\nstruct Rect { width: u32, height: u32 }\n\nimpl Rect {\n    fn area(&self) -> u64 {\n        u64::from(self.width) * u64::from(self.height)\n    }\n}\n```\n\n先转为 **u64** 再相乘，避免两个较大的 u32 相乘时发生溢出。";
    app.messages.push(Message::Answer(answer.into()));
    save("chat", &app)?;
    let root = repository()?;
    app.open(Some(root.path()))?;
    proposal(&mut app)?;
    save("diff", &app)?;
    app.request(Request::Review)?;
    save("confirm", &app)?;
    let empty = tempdir()?;
    let mut demo = Desktop::new(empty.path().into());
    demo.request(Request::Demo)?;
    let job = demo.request(Request::RunDemo)?.unwrap();
    let (_tx, mut rx) = mpsc::unbounded_channel();
    assert!(!demo.drive(job, &mut rx, &|_| {}).await);
    assert!(demo.proposal.is_some(), "{:?}", demo.error);
    save("demo", &demo)?;
    Ok(())
}

fn repository() -> Result<tempfile::TempDir> {
    let repo = tempdir()?;
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(repo.path())
            .status()?
            .success()
    );
    std::fs::write(repo.path().join("main.rs"), "fn main() {}\n")?;
    Ok(repo)
}

#[test]
fn appearance_survives_restart_without_overwriting_another_windows_project() -> Result<()> {
    let home = tempdir()?;
    let mut first = Desktop::new(home.path().into());
    first.startup(None)?;
    assert_eq!(
        serde_json::from_str::<Value>(&first.frame())?["appearance"]["theme"],
        "system"
    );
    let repo = repository()?;
    let mut second = Desktop::new(home.path().into());
    second.open(Some(repo.path()))?;
    let action = r#"{"action":"appearance","value":{"theme":"dark","collapsed":true}}"#;
    let Request::Appearance(settings) = serde_json::from_str(action)? else {
        unreachable!()
    };
    first.appearance(settings)?;
    let mut next = Desktop::new(home.path().into());
    next.startup(None)?;
    assert_eq!(next.project()?.root, repo.path().canonicalize()?);
    assert_eq!(
        serde_json::from_str::<Value>(&next.frame())?["appearance"],
        json!({"theme":"dark","collapsed":true})
    );
    assert!(serde_json::from_str::<Request>(&action.replace("dark", "unknown")).is_err());
    Ok(())
}

#[test]
fn project_history_opens_offline_without_sending_data_or_resuming() -> Result<()> {
    let home = tempdir()?;
    let repo = repository()?;
    let mut app = Desktop::new(home.path().into());
    assert!(serde_json::from_str::<Request>(r#"{"action":"folder","value":"/"}"#).is_err());
    app.request(Request::Folder(repo.path().into()))?;
    let project = app.library.project.as_ref().unwrap();
    let config = Profile::chatgpt("test-model".into())?.config().clone();
    let (id, log) = project.turn(
        "看看 @main.rs".into(),
        config,
        Dialogue::default(),
        None,
        Mode::Ask,
        None,
    )?;
    drop(log);
    let mut reopened = Desktop::new(home.path().into());
    reopened.startup(None)?;
    assert!(part(&reopened, "rail").contains("看看 @main.rs"));
    reopened.request(Request::Search)?;
    assert!(part(&reopened, "modal").contains("test-model"));
    assert!(reopened.request(Request::Restore(id.clone()))?.is_none());
    assert_eq!(reopened.library.latest.as_ref().unwrap().id, id);
    assert_eq!(project.read(&id, None)?.len(), 1);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("main.rs"))?,
        "fn main() {}\n"
    );
    reopened.request(Request::Leave)?;
    assert!(reopened.messages.is_empty());
    assert!(reopened.library.latest.is_none());
    let mut closed = Desktop::new(home.path().into());
    closed.startup(None)?;
    assert!(closed.library.project.is_none());
    closed.request(Request::Recent("0".into()))?;
    assert_eq!(closed.library.project.unwrap().root, project.root);
    Ok(())
}

fn proposal(app: &mut Desktop) -> Result<String> {
    use flash::{model::Response, run::Event};
    let project = app.project()?;
    let store = &project.store;
    let mut spec = crate::cli::demo::spec(store)?;
    spec.mode = Mode::Propose;
    spec.check = None;
    spec.provider = Profile::chatgpt("sample-model".into())?.config().clone();
    spec.goal = "在入口打印一行欢迎语".into();
    let (mut tree, _) = store.capture(&project.root)?;
    spec.base = store.save(&tree)?;
    tree.insert(
        "main.rs".into(),
        store.entry(b"fn main() {\n    println!(\"Hello, Flash!\");\n}\n", 0o644)?,
    );
    spec.start = store.save(&tree)?;
    let (id, mut log) = project.create(spec)?;
    log.append(Event::Assistant {
        reply: Response::new(
            "已在 `main.rs` 的入口加入欢迎语。可以在右侧检查改动。".into(),
            vec![],
        ),
        elapsed_ms: 2,
    })?;
    log.append(Event::Done)?;
    drop(log);
    app.restore(&id)?;
    Ok(id)
}

#[test]
fn confirmation_is_bound_to_review_and_checks_for_late_edits() -> Result<()> {
    let home = tempdir()?;
    let repo = repository()?;
    let mut app = Desktop::new(home.path().into());
    app.request(Request::Folder(repo.path().into()))?;
    let id = proposal(&mut app)?;
    let main = repo.path().join("main.rs");
    assert!(part(&app, "inspector").contains("Hello, Flash!"));
    assert!(app.request(Request::Publish).is_err());
    app.request(Request::Review)?;
    assert!(part(&app, "modal").contains("确认写入"));
    std::fs::write(&main, "user edit")?;
    app.request(Request::Publish)?;
    assert!(part(&app, "modal").contains("冲突"));
    assert_eq!(std::fs::read_to_string(&main)?, "user edit");
    std::fs::write(&main, "fn main() {}\n")?;
    app.request(Request::Review)?;
    app.request(Request::Publish)?;
    assert!(std::fs::read_to_string(&main)?.contains("Hello, Flash!"));
    assert!(app.proposal.as_ref().unwrap().draft().is_none());
    app.request(Request::New)?;
    app.request(Request::Restore(id))?;
    app.request(Request::Review)?;
    assert!(part(&app, "modal").contains("确认撤销"));
    app.request(Request::Publish)?;
    assert_eq!(std::fs::read_to_string(&main)?, "fn main() {}\n");
    Ok(())
}

#[test]
fn api_form_keeps_secrets_local_and_cannot_retarget_a_saved_key() -> Result<()> {
    let home = tempdir()?;
    let mut app = Desktop::new(home.path().into());
    let api = |url: &str, key: &str| {
        serde_json::from_value::<Request>(json!({
        "action":"connect",
        "value":{"address":url,"model":"test","key":key,"structured":true,"temporary":true,"reuse":key.is_empty()}
    })).unwrap()
    };
    app.request(Request::Api)?;
    app.request(api("https://example.org/v1", "session-secret"))?;
    assert!(app.profile.as_ref().unwrap().auth() == Auth::Session);
    assert!(Profile::load(home.path())?.is_none());
    app.request(Request::Api)?;
    assert!(!app.frame().contains("session-secret"));
    assert!(
        app.request(api("https://other.example.org/v1", ""))
            .is_err()
    );
    assert!(app.request(api("codex://chatgpt", "x")).is_err());
    assert!(app.request(api("http://example.org/v1", "x")).is_err());
    app.request(api("https://example.org/v1", ""))?;
    app.messages
        .push(Message::User("private conversation".into()));
    app.request(Request::Api)?;
    app.request(api("https://other.example.org/v1", "new-secret"))?;
    assert!(app.messages.is_empty());
    assert!(!app.frame().contains("new-secret"));
    Ok(())
}

#[tokio::test]
async fn verifies_the_proposal_only_after_explicit_approval() -> Result<()> {
    let home = tempdir()?;
    let repo = repository()?;
    let mut app = Desktop::new(home.path().into());
    app.open(Some(repo.path()))?;
    let id = proposal(&mut app)?;
    app.request(Request::Verify)?;
    assert!(
        app.request(Request::ShowCommand("false\nexit 0".into()))
            .is_err()
    );
    app.request(Request::ShowCommand(
        "grep -q 'Hello, Flash!' main.rs".into(),
    ))?;
    assert!(part(&app, "modal").contains("grep -q"));
    app.request(Request::Dismiss)?;
    assert!(app.request(Request::Approve).is_err());
    assert_eq!(app.project()?.ids()?, std::slice::from_ref(&id));
    app.request(Request::Verify)?;
    app.request(Request::ShowCommand(
        "grep -q 'Hello, Flash!' main.rs".into(),
    ))?;
    let job = app.request(Request::Approve)?.unwrap();
    let (_tx, mut rx) = mpsc::unbounded_channel();
    assert!(!app.drive(job, &mut rx, &|_| {}).await);
    let run = app.library.latest.as_ref().unwrap();
    assert_ne!(run.id, id);
    assert_eq!(run.passed, Some(true));
    assert_eq!(
        std::fs::read_to_string(repo.path().join("main.rs"))?,
        "fn main() {}\n"
    );
    app.request(Request::Check)?;
    app.request(Request::ShowCommand("false".into()))?;
    assert!(app.request(Request::Approve)?.is_none());
    assert_eq!(app.check.as_deref(), Some("false"));
    app.request(Request::New)?;
    assert!(app.check.is_none());
    Ok(())
}

#[tokio::test]
async fn interrupted_verification_requires_fresh_approval_for_the_same_revision() -> Result<()> {
    use flash::run::{Event, State};
    let repo = repository()?;
    let home = tempdir()?;
    let mut app = Desktop::new(home.path().into());
    app.open(Some(repo.path()))?;
    let draft = proposal(&mut app)?;
    let (id, mut log) =
        app.project()?
            .verify_turn(&draft, "grep -q Hello main.rs".into(), app.dialogue.clone())?;
    let tree = State::from(log.records())?.tree.to_owned();
    log.append(Event::CheckStarted { tree })?;
    drop(log);
    app.restore(&id)?;
    assert!(app.request(Request::Resume)?.is_none());
    assert!(part(&app, "modal").contains("上次检查结果未知"));
    assert!(part(&app, "modal").contains("grep -q Hello main.rs"));
    let mut log = app.project()?.writer(&id)?;
    log.append(Event::Paused {
        reason: "updated elsewhere".into(),
    })?;
    drop(log);
    assert!(app.request(Request::Restart).is_err());
    app.restore(&id)?;
    assert!(app.request(Request::Resume)?.is_none());
    let job = app.request(Request::Restart)?.unwrap();
    let (_tx, mut rx) = mpsc::unbounded_channel();
    app.drive(job, &mut rx, &|_| {}).await;
    assert_eq!(app.library.latest.as_ref().unwrap().passed, Some(true));
    assert!(app.request(Request::Restart).is_err());
    Ok(())
}

#[tokio::test]
async fn offline_example_requires_confirmation_and_cannot_publish() -> Result<()> {
    let home = tempdir()?;
    let repo = repository()?;
    let mut app = Desktop::new(home.path().into());
    app.open(Some(repo.path()))?;
    assert!(app.request(Request::RunDemo)?.is_none());
    app.request(Request::Demo)?;
    assert!(part(&app, "modal").contains("rustc --test"));
    let job = app.request(Request::RunDemo)?.unwrap();
    let tmp = app.project()?.root.clone();
    let (_tx, mut rx) = mpsc::unbounded_channel();
    app.drive(job, &mut rx, &|_| {}).await;
    assert_eq!(app.library.latest.as_ref().unwrap().passed, Some(true));
    assert!(part(&app, "inspector").contains("div_ceil"));
    assert!(app.request(Request::Review).is_err());
    app.request(Request::New)?;
    assert!(!tmp.exists());
    assert!(app.project()?.ids()?.is_empty());
    assert!(!repo.path().join("src/lib.rs").exists());
    Ok(())
}

#[test]
fn local_chats_restore_complete_pairs_and_keep_temporary_answers_off_disk() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let home = tempdir()?;
    let mut app = Desktop::new(home.path().into());
    app.startup(None)?;
    app.activate(Profile::chatgpt("sample".into())?)?;
    let reply = |app: &mut Desktop, q: &str, a: &str| {
        app.messages.push(Message::User(q.into()));
        app.finish(Completion::Answer(Outcome::Text(a.into()), q.into()))
    };
    reply(&mut app, "one", "first")?;
    reply(&mut app, "two", "second")?;
    let id = app.chat.id.as_ref().unwrap().clone();
    let path = home.path().join("chats").join(&id);
    assert_eq!(std::fs::metadata(&path)?.permissions().mode() & 0o077, 0);
    let mut second = Desktop::new(home.path().into());
    second.startup(None)?;
    assert_eq!(second.library.entries.len(), 1);
    second.request(Request::Restore(id.clone()))?;
    assert_eq!(
        second.dialogue.pairs().collect::<Vec<_>>(),
        vec![("one", "first"), ("two", "second")]
    );
    reply(&mut second, "three", "third")?;
    assert!(reply(&mut app, "stale", "not persisted").is_err());
    assert!(!std::fs::read_to_string(&path)?.contains("not persisted"));
    app.request(Request::New)?;
    app.request(Request::Temporary)?;
    reply(&mut app, "private", "temporary")?;
    assert_eq!(std::fs::read_dir(home.path().join("chats"))?.count(), 1);
    assert!(!std::fs::read_to_string(&path)?.contains("temporary"));
    assert!(
        app.request(Request::Restore("../settings/model.json".into()))
            .is_err()
    );
    app.request(Request::Restore(id))?;
    assert_eq!(app.dialogue.pairs().count(), 3);
    app.profile = Some(Profile::new(
        flash::model::Config {
            base_url: "http://127.0.0.1:12345/v1".into(),
            ..app.profile.unwrap().config().clone()
        },
        Auth::None,
        None,
    )?);
    assert!(app.request(Request::Send("never forward".into())).is_err());
    Ok(())
}
