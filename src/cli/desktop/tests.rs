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
