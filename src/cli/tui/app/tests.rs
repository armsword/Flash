use super::*;
use crossterm::event::KeyEvent;
use ratatui::{Terminal, backend::TestBackend};

fn app(dir: &Path) -> Result<App> {
    App::new(dir, dir.join("state"))
}

fn key(code: K) -> Event {
    Event::Key(KeyEvent::new(code, M::NONE))
}

#[test]
fn paste_never_sends_and_drafts_survive_navigation_and_cancellation() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut app = app(tmp.path())?;
    app.previous.push("旧问题".into());
    assert!(matches!(
        app.input(Event::Paste("中文\r\n第二行\u{1b}".into())),
        Intent::Wait
    ));
    app.input(key(K::Up));
    assert_eq!(app.editor.text(), "中文\n第二行");
    app.input(key(K::Up));
    assert_eq!(app.editor.text(), "旧问题");
    app.input(key(K::Down));
    assert_eq!(app.editor.text(), "中文\n第二行");
    app.busy = Some(Busy {
        start: Instant::now(),
        partial: "discard me".into(),
        label: "waiting".into(),
    });
    assert!(matches!(app.input(key(K::Enter)), Intent::Wait));
    assert!(matches!(app.input(key(K::Esc)), Intent::Stop));
    assert_eq!(app.history.pairs().count(), 0);
    app.busy = None;
    assert!(matches!(app.input(key(K::Enter)),Intent::Send(s) if s=="中文\n第二行"));
    Ok(())
}

#[test]
fn command_selection_and_tiny_resizes_do_not_lose_input() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut app = app(tmp.path())?;
    app.input(Event::Paste("/mo".into()));
    assert_eq!(app.menu().len(), 2);
    app.input(key(K::Down));
    assert!(matches!(app.input(key(K::Enter)),Intent::Send(s) if s=="/mode"));
    app.rows.push(Message::Answer("long reply 中".repeat(30)));
    for text in ["/", "中文👩‍💻草稿\n\nline 2", "e\u{301}"] {
        app.editor = Editor::new(text);
        for (w, h) in [(1, 1), (39, 11), (40, 12), (80, 24), (160, 50)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h))?;
            terminal.draw(|f| app.draw(f))?;
            assert_eq!(app.editor.text(), text);
        }
    }
    Ok(())
}

#[test]
fn history_restores_visible_pairs_but_does_not_arm_prior_checks() -> Result<()> {
    use flash::{
        model::Response,
        run::{Dialogue, Event},
    };
    let tmp = tempfile::tempdir()?;
    let state = tempfile::tempdir()?;
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(tmp.path())
            .status()?
            .success()
    );
    let mut app = App::new(tmp.path(), state.path().to_owned())?;
    let mut history = Dialogue::default();
    history.remember("earlier", "original answer");
    let config = Config {
        base_url: "http://127.0.0.1:8888/v1".into(),
        model: "sample".into(),
        structured: false,
        request_timeout: 20,
        reasoning_effort: None,
        max_output_tokens: None,
    };
    let (id, mut log) = app.repo()?.turn(
        "new".into(),
        config,
        history,
        None,
        Mode::Propose,
        Some(flash::project::TurnCheck::Verify("true".into())),
    )?;
    log.append(Event::Assistant {
        reply: Response::new("latest answer".into(), vec![]),
        elapsed_ms: 1,
    })?;
    log.append(Event::Done)?;
    drop(log);
    app.check = Some("old-command".to_owned());
    app.restore(&id)?;
    assert_eq!(
        app.history.pairs().collect::<Vec<_>>(),
        [("earlier", "original answer"), ("new", "latest answer")]
    );
    assert!(app.check.is_none());
    assert!(
        matches!(app.rows.last(),Some(Message::Note(s)) if s.contains("本轮没有文件改动") && s.contains("未执行检查"))
    );
    assert_eq!(app.repo()?.read(&id, None)?.len(), 3);
    Ok(())
}

#[test]
#[ignore = "manual redraw benchmark"]
fn long_transcript() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut app = app(tmp.path())?;
    let mut term = Terminal::new(TestBackend::new(96, 30))?;
    for i in 0..80 {
        app.rows.push(Message::User(format!("Question {i}")));
        app.rows.push(Message::Answer(
            "## Review\n\n- Read **src/lib.rs**. 检查过程中注意这些边界条件。\n".repeat(12),
        ));
    }
    term.draw(|f| app.draw(f))?;
    let start = Instant::now();
    for _ in 0..16 {
        app.input(key(K::Char('中')));
        term.draw(|f| app.draw(f))?;
    }
    eprintln!(
        "96 × 30 · 80 turns · {} ms/frame",
        start.elapsed().as_secs_f64() * 1000.0 / 16.0
    );
    Ok(())
}

#[test]
fn a_starter_is_always_editable_before_sending() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut app = app(tmp.path())?;
    let first = app.starter();
    app.input(key(K::Right));
    assert_ne!(app.starter(), first);
    assert!(matches!(app.input(key(K::Tab)), Intent::Wait));
    assert_eq!(app.editor.text(), app.starter());
    assert!(app.rows.is_empty());
    Ok(())
}

#[test]
fn suggestions_follow_the_input_and_show_the_selected_position() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut app = app(tmp.path())?;
    let mut term = Terminal::new(TestBackend::new(80, 24))?;
    let mut render = |app: &mut App| -> Result<String> {
        term.draw(|f| app.draw(f))?;
        Ok(term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect())
    };
    assert!(render(&mut app)?.contains("Tab 填"));
    app.input(key(K::Char('你')));
    assert!(!render(&mut app)?.contains("Tab 填"));
    app.editor = Editor::new("/");
    app.input(key(K::Up));
    assert!(render(&mut app)?.contains(&format!("{0:02} / {0:02}", COMMANDS.len())));
    app.input(Event::Paste("密钥".into()));
    assert!(render(&mut app)?.contains("01 / 01"));
    assert!(matches!(app.input(key(K::Enter)),Intent::Send(s) if s=="/model"));
    Ok(())
}

#[test]
fn scroll_keys_leave_input_intact_and_follow_new_output_again_at_the_end() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut app = app(tmp.path())?;
    let mut term = Terminal::new(TestBackend::new(80, 24))?;
    app.input(key(K::PageUp));
    term.draw(|f| app.draw(f))?;
    assert_eq!(app.scroll, 0);
    app.editor = Editor::new("draft");
    app.rows.push(Message::Note("line\n".repeat(64)));
    term.draw(|f| app.draw(f))?;
    assert!(
        term.backend()
            .buffer()
            .content()
            .iter()
            .any(|c| c.symbol() == "▏")
    );
    app.input(Event::Key(KeyEvent::new(K::Up, M::SHIFT)));
    assert_eq!(app.scroll, 1);
    app.input(Event::Key(KeyEvent::new(K::Home, M::CONTROL)));
    term.draw(|f| app.draw(f))?;
    assert!(app.scroll > app.page);
    app.input(Event::Key(KeyEvent::new(K::End, M::CONTROL)));
    app.rows.push(Message::Note("new".into()));
    term.draw(|f| app.draw(f))?;
    assert_eq!(app.scroll, 0);
    assert_eq!(app.editor.text(), "draft");
    Ok(())
}
