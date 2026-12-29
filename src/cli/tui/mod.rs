mod app;
pub(super) mod check;
mod editor;
pub(super) mod files;
mod history;
mod markdown;
mod review;
mod screen;
mod setup;
mod style;
mod transcript;
mod view;
pub(super) mod worker;

use anyhow::Result;
use flash::profile::Profile;
use std::path::Path;

pub async fn start(dir: &Path, home: std::path::PathBuf) -> Result<u8> {
    let mut app = app::App::new(dir, home)?;
    let mut screen = screen::Screen::open()?;
    app.interact(&mut screen).await?;
    Ok(0)
}

pub async fn setup(home: &Path) -> Result<u8> {
    let mut screen = screen::Screen::open()?;
    let (current, error) = match Profile::load(home) {
        Ok(profile) => (profile, String::new()),
        Err(e) => (None, format!("{e:#}")),
    };
    let configured = setup::configure(&mut screen, home, current.as_ref(), error, true).await?;
    drop(screen);
    if let setup::Choice::Selected(profile) = configured {
        let config = profile.config();
        let level = config
            .reasoning_effort
            .as_ref()
            .map(|e| format!(" · {}", super::providers::effort_label(e)))
            .unwrap_or_default();
        println!("模型设置已保存 · {}{level}", super::clean(&config.model));
    }
    Ok(0)
}
