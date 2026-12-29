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
