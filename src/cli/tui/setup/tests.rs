use super::*;
use ratatui::{Terminal, backend::TestBackend};

fn wizard() -> Setup<'static> {
    Setup {
        openai: None,
        current: None,
        standalone: false,
        index: 0,
        form: None,
        models: None,
        error: String::new(),
    }
}
fn key(code: K) -> Event {
    Event::Key(KeyEvent::new(code, M::NONE))
}

fn screen(state: &Setup<'_>, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| state.draw(f, false)).unwrap();
    term.backend()
        .buffer()
        .content()
        .chunks(w as usize)
        .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn mask_all_frames_and_forget_key_on_address_change() -> Result<()> {
    let mut s = wizard();
    s.input(key(K::Char('4')))?;
    s.input(Event::Paste("http://127.0.0.1:9876/v1".into()))?;
    s.input(key(K::Enter))?;
    s.input(Event::Paste("secret-token".into()))?;
    for (w, h) in [(39, 13), (40, 14), (72, 23), (120, 50)] {
        let view = screen(&s, w, h);
        assert!(!view.contains("secret-token"));
        if w >= 40 {
            assert!(view.contains("••••"));
            assert!(view.contains("Esc"));
        }
    }
    s.input(key(K::Up))?;
    s.input(Event::Paste("https://example.org/v1".into()))?;
    assert!(s.form.as_ref().unwrap().key.text().is_empty());
    Ok(())
}

#[test]
fn choose_an_id_select_session_only_and_return_a_usable_connection() -> Result<()> {
    let mut s = wizard();
    s.input(key(K::Enter))?;
    s.input(Event::Paste("session-key".into()))?;
    s.input(key(K::Enter))?;
    s.models = Some(Models::api(vec!["test-a".into(), "test-b".into()]));
    s.input(key(K::Char('b')))?;
    s.input(key(K::Enter))?;
    s.input(key(K::Up))?;
    s.input(key(K::Right))?;
    s.input(key(K::Enter))?;
    let Action::Save(profile) = s.input(key(K::Enter))? else {
        panic!()
    };
    assert_eq!(profile.config().model, "test-b");
    assert!(profile.auth() == Auth::Session);
    Ok(())
}

#[test]
fn pasted_model_filter_is_editable_and_never_submits_the_form() -> Result<()> {
    let mut s = wizard();
    s.input(key(K::Char('3')))?;
    s.models = Some(Models::api(vec![
        "alpha".into(),
        "beta".into(),
        "gamma".into(),
    ]));
    s.input(key(K::End))?;
    assert!(screen(&s, 80, 24).contains("03 / 03"));
    assert!(matches!(
        s.input(Event::Paste(" BETA\n".into()))?,
        Action::Wait
    ));
    assert!(screen(&s, 40, 14).contains("01 / 01"));
    assert_eq!(s.models.as_ref().unwrap().chosen().unwrap().id, "beta");
    s.input(Event::Key(KeyEvent::new(K::Char('u'), M::CONTROL)))?;
    s.input(key(K::End))?;
    assert!(matches!(s.input(key(K::Enter))?, Action::Wait));
    assert_eq!(s.form.as_ref().unwrap().model.text(), "gamma");
    Ok(())
}

#[test]
fn openai_login_selects_a_managed_model_without_a_key_form() -> Result<()> {
    let mut s = wizard();
    s.input(key(K::Char('2')))?;
    assert!(
        screen(&s, 60, 18)
            .replace(' ', "")
            .contains("使用ChatGPT登录")
    );
    assert!(matches!(s.input(key(K::Enter))?, Action::Login));
    s.models = Some(Models::api(vec!["account-model".into()]));
    let Action::Save(profile) = s.input(key(K::Enter))? else {
        panic!()
    };
    assert!(profile.auth() == Auth::ChatGpt);
    assert_eq!(profile.config().model, "account-model");
    s.input(key(K::Esc))?;
    s.input(key(K::Down))?;
    s.input(key(K::Enter))?;
    assert!(s.form.is_some());
    assert!(screen(&s, 60, 24).contains("API Key"));
    Ok(())
}

#[test]
fn managed_reasoning_choices_preserve_filter_and_preselect_saved_effort() -> Result<()> {
    use flash::model::codex::ReasoningEffort;
    let model = ModelOption {
        id: "large".into(),
        efforts: ["low", "medium", "high", "xhigh", "max", "ultra"]
            .map(|s| ReasoningEffort::try_from(s.to_owned()).unwrap())
            .into(),
        default_effort: Some(ReasoningEffort::try_from("medium".to_string()).unwrap()),
    };
    let previous = Profile::chatgpt_choice(&model, Some("xhigh"))?;
    let mut small = model.clone();
    small.id = "small".into();
    small.efforts.truncate(2);
    let mut s = Setup {
        current: Some(&previous),
        models: Some(Models::account(vec![small, model], Some(&previous))),
        ..wizard()
    };
    assert_eq!(s.models.as_ref().unwrap().selected, 1);
    s.input(Event::Paste("larg".into()))?;
    assert!(matches!(s.input(key(K::Enter))?, Action::Wait));
    let compact = screen(&s, 40, 14).replace(' ', "");
    assert!(compact.contains("推理强度") && compact.contains("›极高") && compact.contains("Ultra"));
    assert!(compact.contains("可自动委派子任务"));
    s.input(Event::Paste("small".into()))?;
    s.input(key(K::Esc))?;
    assert_eq!(s.models.as_ref().unwrap().query, "larg");
    s.input(key(K::Enter))?;
    s.input(key(K::Down))?;
    let Action::Save(changed) = s.input(key(K::Enter))? else {
        panic!()
    };
    assert_eq!(
        changed.config().reasoning_effort.as_ref().unwrap().as_str(),
        "max"
    );
    s.input(key(K::Home))?;
    let Action::Save(default) = s.input(key(K::Enter))? else {
        panic!()
    };
    assert!(default.config().reasoning_effort.is_none());
    s.input(key(K::Esc))?;
    s.input(Event::Key(KeyEvent::new(K::Char('u'), M::CONTROL)))?;
    s.input(key(K::Enter))?;
    let small = screen(&s, 80, 24).replace(' ', "");
    assert!(small.contains("›模型默认") && !small.contains("Max"));
    Ok(())
}
