//! Opening history only reads local journals. It never resumes a model,
//! runs a check or changes a checkout.
use super::{screen::Screen, style::*};
use anyhow::{Result, ensure};
use crossterm::event::{Event, KeyCode as K, KeyModifiers as M};
use flash::{journal::now_ms, project::Project, review::Summary};
use ratatui::{Frame, layout::Rect};

fn status(name: &str) -> &'static str {
    match name {
        "applied" => "已应用",
        "verified" => "已验证",
        "unverified" => "未验证",
        "paused" => "已暂停",
        "open" => "未结束",
        "check_pending" => "待确认",
        "no_changes" => "无改动",
        "answered" | "uninspected" => "已回答",
        "publishing" => "写入中",
        _ => "其他",
    }
}

struct Entry {
    id: String,
    label: String,
    model: String,
    ago: String,
    state: &'static str,
}
impl Entry {
    fn new(run: Summary) -> Self {
        let secs = now_ms().saturating_sub(run.updated_ms) / 1000;
        let ago = match secs {
            0..60 => "刚刚".into(),
            60..3600 => format!("{} 分钟前", secs / 60),
            3600..86400 => format!("{} 小时前", secs / 3600),
            _ => format!("{} 天前", secs / 86400),
        };
        Self {
            id: run.id,
            label: single(&run.goal),
            model: single(&run.model),
            ago,
            state: status(run.status),
        }
    }
}

#[derive(Default)]
struct Browser {
    entries: Vec<Entry>,
    query: String,
    index: usize,
    skipped: usize,
}
impl Browser {
    fn matches(&self) -> Vec<&Entry> {
        let needle = self.query.to_lowercase();
        self.entries
            .iter()
            .filter(|e| {
                e.label.to_lowercase().contains(&needle)
                    || e.id.contains(&needle)
                    || e.model.to_lowercase().contains(&needle)
            })
            .collect()
    }
    fn draw(&self, f: &mut Frame<'_>, entries: &[&Entry]) -> usize {
        if small(f, 12) {
            return 0;
        }
        let area = f.area();
        let w = (area.width - 4).min(96);
        let x = (area.width - w) / 2;
        let step = if area.height < 20 { 2 } else { 3 };
        let count = usize::from((area.height - 8) / step).max(1);
        let start = self.index.saturating_sub(count - 1);
        let title = format!("项目历史   {} / {}", entries.len(), self.entries.len());
        put(f, x, 1, w, &title, bold(TEXT));
        fill(f, Rect::new(x, 3, w, 1), PANEL);
        put(f, x + 1, 3, 2, "/", MINT);
        let hint = if self.query.is_empty() {
            "按任务、模型或编号搜索"
        } else {
            &self.query
        };
        put(
            f,
            x + 4,
            3,
            w - 5,
            hint,
            if self.query.is_empty() { MUTED } else { TEXT },
        );
        for (i, entry) in entries.iter().enumerate().skip(start).take(count) {
            let y = 5 + ((i - start) as u16) * step;
            let active = self.index == i;
            if active {
                fill(f, Rect::new(x, y, w, 2), ACTIVE);
                put(f, x + 1, y, 2, "›", MINT);
            }
            put(
                f,
                x + 4,
                y,
                w - 14,
                &entry.label,
                if active { bold(MINT) } else { bold(TEXT) },
            );
            put(
                f,
                x + w - 8,
                y,
                8,
                entry.state,
                if active { MINT } else { SOFT },
            );
            let meta = if w >= 55 {
                format!("{}   {}   {}", entry.ago, entry.id, entry.model)
            } else {
                format!("{}   {}", entry.ago, entry.model)
            };
            put(
                f,
                x + 4,
                y + 1,
                w - 5,
                &meta,
                if active { SOFT } else { MUTED },
            );
        }
        if entries.is_empty() {
            put(f, x, 5, w, "没有匹配的任务", MUTED);
        }
        if self.skipped > 0 {
            put(
                f,
                x,
                area.height - 3,
                w,
                &format!("{} 条记录无法读取", self.skipped),
                PEACH,
            );
        }
        put(
            f,
            x,
            area.height - 2,
            w,
            "↑↓ 选择   Enter 打开   Esc 返回",
            SOFT,
        );
        count
    }
}

pub async fn select(screen: &mut Screen, project: &Project) -> Result<Option<String>> {
    screen.draw(|f| center(f, f.area().height / 2, "正在读取本地任务…", MINT))?;
    let repo = project.clone();
    let mut list = tokio::task::spawn_blocking(move || -> Result<Browser> {
        let mut list = Browser::default();
        for id in repo.ids()? {
            match repo.summary(&id) {
                Ok(run) => list.entries.push(Entry::new(run)),
                Err(_) => list.skipped += 1,
            }
        }
        Ok(list)
    })
    .await??;
    ensure!(
        !list.entries.is_empty() || list.skipped != 0,
        "当前项目还没有任务"
    );
    loop {
        let entries = list.matches();
        let mut page = 0;
        screen.draw(|f| {
            page = list.draw(f, &entries);
        })?;
        let end = entries.len().saturating_sub(1);
        match screen.next().await? {
            Event::Key(key) => match key.code {
                K::Esc => return Ok(None),
                K::Char('c' | 'r') if key.modifiers.contains(M::CONTROL) => return Ok(None),
                K::Enter if page > 0 => {
                    if let Some(entry) = entries.get(list.index) {
                        return Ok(Some(entry.id.clone()));
                    }
                }
                K::Up => list.index = list.index.saturating_sub(1),
                K::Down => list.index = (list.index + 1).min(end),
                K::PageUp => list.index = list.index.saturating_sub(page),
                K::PageDown => list.index = (list.index + page).min(end),
                K::Backspace => {
                    list.query.pop();
                    list.index = 0;
                }
                K::Char(c) if !key.modifiers.contains(M::CONTROL) => {
                    list.query.push(c);
                    list.index = 0;
                }
                _ => {}
            },
            Event::Paste(s) => {
                list.query.push_str(&single(&s));
                list.index = 0;
            }
            _ => {}
        }
    }
}
