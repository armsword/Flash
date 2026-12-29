mod view;

use super::{editor::Editor, screen::Screen, style::single};
use crate::cli::providers::{PROVIDERS, connection, effort_index, provider};
use anyhow::Result;
use crossterm::event::{Event, KeyCode as K, KeyEvent, KeyModifiers as M};
use flash::{
    model::{Config, codex::ModelOption},
    profile::{self, Auth, Profile},
};
use std::{env, path::Path};

#[derive(PartialEq, Eq, Clone, Copy)]
enum Field {
    Url,
    Key,
    Model,
    Format,
    Storage,
    Submit,
}

struct Form {
    url: Editor,
    model: Editor,
    key: Editor,
    fields: Vec<Field>,
    selected: usize,
    replace: bool,
    structured: bool,
    temporary: bool,
    reuse: bool,
}

impl Form {
    fn new(index: usize, current: Option<&Profile>, standalone: bool) -> Self {
        let preset = &PROVIDERS[index];
        let mut url = preset.url.to_string();
        let mut model = preset.model.to_string();
        let mut structured = false;
        let mut reuse = false;
        if let Some(old) =
            current.filter(|p| p.auth() != Auth::ChatGpt && provider(&p.config().base_url) == index)
        {
            url.clone_from(&old.config().base_url);
            model.clone_from(&old.config().model);
            structured = old.config().structured;
            reuse = old.auth() != Auth::None;
        } else if current.is_none() {
            let base = env::var("FLASH_BASE_URL").ok();
            if base.as_ref().is_none_or(|s| provider(s) == index) {
                if let Some(base) = base.filter(|s| index >= 2 && !s.contains(['@', '?', '#'])) {
                    url = base;
                }
                if let Ok(id) = env::var("FLASH_MODEL") {
                    model = id;
                }
                structured = matches!(env::var("FLASH_STRUCTURED").as_deref(), Ok("true" | "1"));
            }
        }
        let mut fields = vec![];
        if index >= 2 {
            fields.push(Field::Url);
        }
        if index != 2 {
            fields.push(Field::Key);
        }
        fields.push(Field::Model);
        if index == 2 {
            fields.push(Field::Key);
        }
        fields.push(Field::Format);
        if !standalone {
            fields.push(Field::Storage);
        }
        fields.push(Field::Submit);
        Self {
            url: Editor::new(&url),
            model: Editor::new(&model),
            key: Editor::default(),
            fields,
            selected: 0,
            replace: true,
            structured,
            temporary: !standalone && reuse && current.is_some_and(|p| p.auth() == Auth::Session),
            reuse,
        }
    }
    fn focus(&self) -> Field {
        self.fields[self.selected]
    }
    fn select(&mut self, field: Field) {
        if let Some(i) = self.fields.iter().position(|f| *f == field) {
            self.selected = i;
            self.replace = true;
        }
    }
    fn config(&self, discovery: bool) -> Config {
        Config {
            base_url: self.url.text().trim().trim_end_matches('/').to_owned(),
            model: if discovery {
                "_".into()
            } else {
                self.model.text().trim().to_owned()
            },
            structured: self.structured,
            request_timeout: flash::model::default_request_timeout(),
            reasoning_effort: None,
            max_output_tokens: env::var("FLASH_MAX_OUTPUT_TOKENS")
                .ok()
                .and_then(|s| s.parse().ok()),
        }
    }
    fn connection(&self, old: Option<&Profile>, discovery: bool) -> Result<Profile> {
        let config = self.config(discovery);
        connection(config, old, self.reuse, self.key.text(), self.temporary)
    }

    fn input(&mut self, event: Event) {
        let field = self.focus();
        let editor = match field {
            Field::Key => &mut self.key,
            Field::Url => &mut self.url,
            Field::Model => &mut self.model,
            _ => return,
        };
        let overwrite = matches!(&event, Event::Paste(_))
            || matches!(&event, Event::Key(k) if matches!(k.code,K::Char(_)) && !k.modifiers.intersects(M::CONTROL|M::ALT));
        let change = overwrite
            || matches!(&event, Event::Key(k) if matches!(k.code,K::Delete|K::Backspace|K::Char('u'|'k'|'w')));
        if change && field == Field::Key {
            self.reuse = false;
        }
        if self.replace && overwrite {
            *editor = Editor::default();
        }
        self.replace = false;
        let before = (field == Field::Url).then(|| editor.text().to_owned());
        match event {
            Event::Paste(text) if text.len() <= 8192 => editor.insert(&single(text.trim())),
            Event::Key(k) => editor.key(k),
            _ => {}
        }
        if before.is_some_and(|s| s != editor.text()) {
            self.key = Editor::default();
            self.reuse = false;
        }
    }
}

#[derive(Default)]
struct Models {
    items: Vec<ModelOption>,
    query: String,
    selected: usize,
    effort: Option<usize>,
}
impl Models {
    fn api(ids: Vec<String>) -> Self {
        Self {
            items: ids
                .into_iter()
                .map(|id| ModelOption {
                    id,
                    efforts: vec![],
                    default_effort: None,
                })
                .collect(),
            ..Self::default()
        }
    }

    fn account(items: Vec<ModelOption>, current: Option<&Profile>) -> Self {
        let selected = current
            .filter(|p| p.auth() == Auth::ChatGpt)
            .and_then(|p| items.iter().position(|m| m.id == p.config().model))
            .unwrap_or(0);
        Self {
            items,
            selected,
            ..Self::default()
        }
    }

    fn matches(&self) -> Vec<&ModelOption> {
        let q = self.query.to_lowercase();
        self.items
            .iter()
            .filter(|m| m.id.to_lowercase().contains(&q))
            .collect()
    }

    fn chosen(&self) -> Option<&ModelOption> {
        self.matches().get(self.selected).copied()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenAi {
    Login,
    Key,
}

struct Setup<'a> {
    openai: Option<OpenAi>,
    current: Option<&'a Profile>,
    standalone: bool,
    index: usize,
    form: Option<Form>,
    models: Option<Models>,
    error: String,
}

pub enum Choice {
    Selected(Profile),
    Later,
    Cancelled,
}

enum Action {
    Login,
    Wait,
    Back,
    Cancel,
    Save(Profile),
    Discover(Profile),
}

impl Setup<'_> {
    fn input(&mut self, event: Event) -> Result<Action> {
        if let Event::Paste(text) = event {
            if let Some(models) = &mut self.models {
                if models.effort.is_some() {
                    return Ok(Action::Wait);
                }
                let query = text.trim();
                if models.query.len() + query.len() <= 512 {
                    models.query.push_str(&single(query));
                    models.selected = 0;
                }
            } else if let Some(form) = &mut self.form {
                form.input(Event::Paste(text));
                self.error.clear();
            }
            return Ok(Action::Wait);
        }
        let Event::Key(key) = event else {
            return Ok(Action::Wait);
        };
        self.error.clear();
        let ctrl = key.modifiers.contains(M::CONTROL);
        if ctrl && matches!(key.code, K::Char('c' | 'd')) {
            return Ok(Action::Cancel);
        }
        if let Some(models) = &mut self.models {
            if let Some(index) = models.effort
                && let Some(model) = models.chosen()
            {
                models.effort = match key.code {
                    K::Esc => None,
                    K::Up => Some(index.saturating_sub(1)),
                    K::Down => Some((index + 1).min(model.efforts.len())),
                    K::Home => Some(0),
                    K::End => Some(model.efforts.len()),
                    K::Enter => {
                        let value = index.checked_sub(1).map(|i| model.efforts[i].as_str());
                        return Ok(Action::Save(Profile::chatgpt_choice(model, value)?));
                    }
                    _ => Some(index),
                };
                return Ok(Action::Wait);
            }
            match key.code {
                K::Esc => self.models = None,
                K::Home => models.selected = 0,
                K::End => models.selected = models.matches().len().saturating_sub(1),
                K::Char('u') if ctrl => {
                    models.query.clear();
                    models.selected = 0;
                }
                K::Up => models.selected = models.selected.saturating_sub(1),
                K::Down => {
                    models.selected =
                        (models.selected + 1).min(models.matches().len().saturating_sub(1))
                }
                K::Enter => {
                    if let Some(model) = models.chosen() {
                        let Some(form) = self.form.as_mut() else {
                            if model.efforts.is_empty() {
                                return Ok(Action::Save(Profile::chatgpt(model.id.clone())?));
                            }
                            models.effort = Some(effort_index(model, self.current));
                            return Ok(Action::Wait);
                        };
                        form.model = Editor::new(&model.id);
                        form.select(Field::Submit);
                        self.models = None;
                    }
                }
                K::Backspace => {
                    models.query.pop();
                    models.selected = 0;
                }
                K::Char(c) if !ctrl && models.query.len() + c.len_utf8() <= 512 => {
                    models.query.push(c);
                    models.selected = 0;
                }
                _ => {}
            }
        } else if let Some(form) = &mut self.form {
            let len = form.fields.len();
            let field = form.focus();
            match key.code {
                K::Esc => self.form = None,
                K::Up | K::BackTab => {
                    form.selected = (form.selected + len - 1) % len;
                    form.replace = true;
                }
                K::Down | K::Tab => {
                    form.selected = (form.selected + 1) % len;
                    form.replace = true;
                }
                K::Char('l') if ctrl => {
                    return Ok(Action::Discover(form.connection(self.current, true)?));
                }
                K::Char('s') if ctrl => {
                    return Ok(Action::Save(form.connection(self.current, false)?));
                }
                K::Left | K::Right | K::Char(' ') if field == Field::Format => {
                    form.structured = !form.structured
                }
                K::Left | K::Right | K::Char(' ') if field == Field::Storage => {
                    form.temporary = !form.temporary;
                    if form.reuse
                        && self
                            .current
                            .is_some_and(|p| matches!(p.auth(), Auth::Session | Auth::Saved))
                    {
                        form.reuse = false;
                        self.error = "已切换保存方式，请重新输入密钥".into();
                    }
                }
                K::Enter => match field {
                    Field::Submit => {
                        return Ok(Action::Save(form.connection(self.current, false)?));
                    }
                    Field::Model if form.model.text().trim().is_empty() => {
                        return Ok(Action::Discover(form.connection(self.current, true)?));
                    }
                    Field::Model | Field::Format | Field::Storage => form.select(Field::Submit),
                    _ => {
                        if field == Field::Key {
                            form.connection(self.current, true)?;
                        }
                        form.selected = (form.selected + 1) % len;
                        form.replace = true;
                    }
                },
                _ => form.input(Event::Key(key)),
            }
        } else if let Some(selected) = self.openai {
            match key.code {
                K::Esc => self.openai = None,
                K::Up | K::Down | K::Tab | K::BackTab | K::Char('j' | 'k') => {
                    self.openai = Some(if selected == OpenAi::Login {
                        OpenAi::Key
                    } else {
                        OpenAi::Login
                    })
                }
                K::Char('1') => return Ok(Action::Login),
                K::Enter if selected == OpenAi::Login => return Ok(Action::Login),
                K::Enter | K::Char('2') => {
                    self.form = Some(Form::new(self.index, self.current, self.standalone));
                }
                _ => {}
            }
        } else {
            match key.code {
                K::Esc => return Ok(Action::Back),
                K::Up | K::BackTab | K::Char('k') => self.index = (self.index + 3) % 4,
                K::Down | K::Tab | K::Char('j') => self.index = (self.index + 1) % 4,
                K::Enter | K::Char('1'..='4') => {
                    if let K::Char(c) = key.code {
                        self.index = (c as u8 - b'1') as usize;
                    }
                    if self.index == 1 {
                        let use_key = self.current.is_some_and(|p| {
                            p.auth() != Auth::ChatGpt && provider(&p.config().base_url) == 1
                        });
                        self.openai = Some(if use_key { OpenAi::Key } else { OpenAi::Login });
                    } else {
                        self.form = Some(Form::new(self.index, self.current, self.standalone));
                    }
                }
                _ => {}
            }
        }
        Ok(Action::Wait)
    }
}

pub async fn configure(
    screen: &mut Screen,
    home: &Path,
    current: Option<&Profile>,
    error: String,
    standalone: bool,
) -> Result<Choice> {
    let index = current
        .map(|c| provider(&c.config().base_url))
        .or_else(|| env::var("FLASH_BASE_URL").ok().as_deref().map(provider))
        .unwrap_or_else(|| {
            usize::from(
                env::var_os("OPENAI_API_KEY").is_some()
                    && env::var_os("DEEPSEEK_API_KEY").is_none(),
            )
        });
    let mut state = Setup {
        openai: None,
        current,
        index,
        standalone,
        form: None,
        models: None,
        error,
    };
    loop {
        screen.draw(|f| state.draw(f, false))?;
        let action = state.input(screen.next().await?);
        match action {
            Ok(Action::Wait) => {}
            Ok(Action::Back) => return Ok(Choice::Later),
            Ok(Action::Cancel) => return Ok(Choice::Cancelled),
            Ok(Action::Save(profile)) => {
                // Storage applies to the whole configuration, including keyless local models.
                if state.form.as_ref().is_some_and(|form| form.temporary) {
                    return Ok(Choice::Selected(profile));
                }
                match profile.save(home) {
                    Ok(()) => return Ok(Choice::Selected(profile)),
                    Err(error) => state.error = format!("{error:#}"),
                }
            }
            Ok(Action::Login) => match login(screen, home, &state).await {
                Ok(Some(items)) => state.models = Some(Models::account(items, state.current)),
                Ok(None) => {}
                Err(error) => state.error = format!("{error:#}"),
            },
            Ok(Action::Discover(profile)) => {
                let client = profile.connect(home)?;
                let request = client.models();
                tokio::pin!(request);
                loop {
                    screen.draw(|f| state.draw(f, true))?;
                    tokio::select! {
                        result = &mut request => {
                            match result {
                                Ok(ids) => state.models=Some(Models::api(ids)),
                                Err(error) => state.error=format!("{error:#}"),
                            }
                            break;
                        }
                        event = screen.next() => {
                            if matches!(event?, Event::Key(KeyEvent { code: K::Esc, .. })
                                | Event::Key(KeyEvent { code: K::Char('c'), modifiers: M::CONTROL, .. })) {
                                break;
                            }
                        }
                    }
                }
            }
            Err(error) => state.error = format!("{error:#}"),
        }
    }
}

async fn login(
    screen: &mut Screen,
    home: &Path,
    state: &Setup<'_>,
) -> Result<Option<Vec<ModelOption>>> {
    let account = flash::model::codex::Codex::new(home)?;
    let (cancel, stop) = tokio::sync::oneshot::channel();
    let login = account.login_catalog(crate::cli::providers::open_login, stop);
    tokio::pin!(login);
    loop {
        screen.draw(|f| state.draw(f, true))?;
        tokio::select! {
            result=&mut login=>return result,
            event=screen.next()=>{
                if matches!(event?, Event::Key(KeyEvent{code:K::Esc,..})
                    | Event::Key(KeyEvent{code:K::Char('c'),modifiers:M::CONTROL,..})) {
                    let _=cancel.send(());
                    let _=tokio::time::timeout(std::time::Duration::from_secs(2),login).await;
                    return Ok(None)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
