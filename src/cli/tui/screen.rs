use anyhow::{Result, bail, ensure};
use crossterm::{
    cursor::{SetCursorStyle, Show},
    event::{DisableBracketedPaste, EnableBracketedPaste, Event, EventStream, KeyEventKind},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use futures_util::StreamExt;
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    style::{Color, Modifier},
};
use std::{
    env,
    io::{self, IsTerminal, Stdout},
    panic,
};
use tokio::signal::unix::{Signal, SignalKind, signal};

use super::style;

pub struct Screen {
    terminal: Terminal<CrosstermBackend<Stdout>>,
    input: EventStream,
    interrupt: Signal,
    terminate: Signal,
    hangup: Signal,
    closed: bool,
    mono: bool,
    rgb: bool,
}

fn restore() {
    let _ = execute!(
        io::stdout(),
        DisableBracketedPaste,
        SetCursorStyle::DefaultUserShape,
        Show,
        LeaveAlternateScreen
    );
    let _ = disable_raw_mode();
}

impl Drop for Screen {
    fn drop(&mut self) {
        restore();
    }
}

impl Screen {
    pub fn open() -> Result<Self> {
        ensure!(
            io::stdin().is_terminal() && io::stdout().is_terminal(),
            "请在交互式终端运行 flash"
        );
        let interrupt = signal(SignalKind::interrupt())?;
        let terminate = signal(SignalKind::terminate())?;
        let hangup = signal(SignalKind::hangup())?;
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            restore();
            previous(info);
        }));
        enable_raw_mode()?;
        let mut out = io::stdout();
        let terminal = execute!(
            out,
            EnterAlternateScreen,
            EnableBracketedPaste,
            SetCursorStyle::SteadyBar
        )
        .and_then(|_| Terminal::new(CrosstermBackend::new(out)))
        .inspect_err(|_| restore())?;
        Ok(Self {
            terminal,
            input: EventStream::new(),
            interrupt,
            terminate,
            hangup,
            closed: false,
            mono: env::var_os("NO_COLOR").is_some(),
            rgb: matches!(env::var("COLORTERM").as_deref(), Ok("truecolor" | "24bit")),
        })
    }

    pub fn draw(&mut self, draw: impl FnOnce(&mut Frame<'_>)) -> Result<()> {
        self.terminal
            .draw(|f| {
                let area = f.area();
                f.buffer_mut().set_style(
                    area,
                    ratatui::style::Style::new().bg(style::BG).fg(style::TEXT),
                );
                draw(f);
                if !self.rgb || self.mono {
                    for cell in &mut f.buffer_mut().content {
                        if self.mono {
                            if cell.bg == style::ACTIVE {
                                cell.modifier.insert(Modifier::REVERSED);
                            }
                            cell.fg = Color::Reset;
                            cell.bg = Color::Reset;
                        } else {
                            cell.fg = style::indexed(cell.fg);
                            cell.bg = style::indexed(cell.bg);
                        }
                    }
                }
            })
            .inspect_err(|_| self.closed = true)?;
        Ok(())
    }

    pub fn closed(&self) -> bool {
        self.closed
    }

    pub async fn next(&mut self) -> Result<Event> {
        self.receive().await.inspect_err(|_| self.closed = true)
    }

    async fn receive(&mut self) -> Result<Event> {
        loop {
            tokio::select! {
                event = self.input.next() => match event.transpose()? {
                    Some(Event::Key(key)) if key.kind == KeyEventKind::Release => continue,
                    Some(event) => return Ok(event),
                    None => bail!("终端已关闭"),
                },
                _ = self.interrupt.recv() => bail!("收到中断信号"),
                _ = self.terminate.recv() => bail!("终端已停止"),
                _ = self.hangup.recv() => bail!("终端连接已关闭"),
            }
        }
    }
}
