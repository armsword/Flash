use super::*;
use serde_json::Value;
use tempfile::tempdir;

fn part(app: &Desktop, key: &str) -> String {
    let data: Value = serde_json::from_str(&app.frame()).unwrap();
    data["parts"][key].as_str().unwrap().to_owned()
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
    app.finish(Completion::Catalog(Some(vec!["from-account".into()])))?;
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
#[ignore = "write isolated view fixtures for visual checks"]
fn desktop_previews() -> Result<()> {
    let dir = PathBuf::from("target/desktop-qa");
    std::fs::create_dir_all(&dir)?;
    let home = tempdir()?;
    let mut app = Desktop::new(home.path().to_owned());
    let save =
        |name: &str, app: &Desktop| std::fs::write(dir.join(format!("{name}.json")), app.frame());
    std::fs::write(dir.join("index.html"), view::page())?;
    save("welcome", &app)?;
    app.request(Request::Settings)?;
    save("settings", &app)?;
    app.sheet = Some(Sheet::Login);
    app.status = Some("等待登录".into());
    save("signing", &app)?;
    app.status = None;
    app.finish(Completion::Catalog(Some(vec![
        "sample-model".into(),
        "sample-mini".into(),
    ])))?;
    save("catalog", &app)?;
    app.request(Request::Select("sample-model".into()))?;
    save("empty", &app)?;
    app.messages.push(Message::User(
        "怎样用 Rust 定义一个矩形，并计算它的面积？".into(),
    ));
    let answer = "把长和宽放在同一个结构体里。把面积计算定义为方法，调用时只需写 `rect.area()`。\n\n```rust\nstruct Rect { width: u32, height: u32 }\n\nimpl Rect {\n    fn area(&self) -> u64 {\n        u64::from(self.width) * u64::from(self.height)\n    }\n}\n```\n\n先转为 **u64** 再相乘，避免两个较大的 u32 相乘时发生溢出。";
    app.messages.push(Message::Answer(answer.into()));
    save("chat", &app)?;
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
