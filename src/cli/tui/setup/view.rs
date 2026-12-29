use super::{Field, Form, OpenAi, PROVIDERS, Setup, profile};
use crate::cli::{
    providers::{effort_label, effort_note},
    tui::style::*,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
};
use unicode_width::UnicodeWidthStr;

fn field_name(field: Field) -> &'static str {
    match field {
        Field::Url => "API 地址",
        Field::Model => "模型 ID",
        Field::Key => "API Key",
        Field::Format => "工具调用",
        Field::Storage => "保存方式",
        Field::Submit => "",
    }
}

fn secret_hint(form: &Form, index: usize) -> String {
    if form.reuse {
        return "保留当前密钥 · 输入可替换".into();
    }
    if let Some(name) = profile::environment(&form.config(true)) {
        return format!("使用 {name}");
    }
    if index >= 2 {
        "可选 · 无需密钥可留空"
    } else {
        "粘贴密钥 · 输入已隐藏"
    }
    .into()
}

impl Setup<'_> {
    pub(super) fn draw(&self, f: &mut Frame<'_>, loading: bool) {
        if small(f, 14) {
            return;
        }
        let area = f.area();
        let w = (area.width - 4).min(66);
        let x = (area.width - w) / 2;
        let compact = area.height < 23;
        let top = (area.height.saturating_sub(if compact { 14 } else { 22 })) / 2;
        if let Some(models) = &self.models {
            let filtered = models.matches();
            if let Some(index) = models.effort
                && let Some(model) = filtered.get(models.selected)
            {
                let height = (area.height - top - 7).min(14) as usize;
                let count = (model.efforts.len() + 1).min(height);
                let start = index.saturating_sub(count - 1);
                put(f, x, top, w, "推理强度", bold(TEXT));
                put(f, x + 11, top, w - 11, &model.id, SOFT);
                for i in start..start + count {
                    let y = top + 3 + (i - start) as u16;
                    let label = if i == 0 {
                        model.default_effort.as_ref().map_or_else(
                            || "模型默认".to_string(),
                            |e| format!("模型默认  ·  当前为{}", effort_label(e)),
                        )
                    } else {
                        let effort = &model.efforts[i - 1];
                        let label = effort_label(effort);
                        match effort_note(effort) {
                            Some(note) => format!("{label}  ·  {note}"),
                            None => label.to_owned(),
                        }
                    };
                    if i == index {
                        fill(f, Rect::new(x, y, w, 1), ACTIVE);
                        put(f, x + 1, y, 2, "›", bold(MINT));
                    }
                    put(
                        f,
                        x + 4,
                        y,
                        w - 5,
                        &label,
                        if i == index { MINT } else { TEXT },
                    );
                }
                let footer = top + count as u16 + 4;
                put(f, x, footer, w, "↑↓ 选择   Enter 保存   Esc 返回", SOFT);
                put(f, x, footer + 1, w, &self.error, RED);
                return;
            }
            put(f, x, top, w, "选择模型", bold(TEXT));
            let position = format!(
                "{:02} / {:02}",
                (models.selected + 1).min(filtered.len()),
                filtered.len()
            );
            put(f, x + w - position.len() as u16, top, w, &position, MINT);
            fill(f, Rect::new(x, top + 2, w, 1), PANEL);
            put(f, x + 1, top + 2, 2, "/", MINT);
            let (query, cursor) = super::Editor::new(&models.query).field(w - 5, false);
            let prompt = if query.is_empty() {
                "输入或粘贴模型 ID 来筛选"
            } else {
                &query
            };
            put(
                f,
                x + 4,
                top + 2,
                w - 5,
                prompt,
                if query.is_empty() { MUTED } else { TEXT },
            );
            f.set_cursor_position((x + 4 + cursor, top + 2));
            let count = (area.height - top - 8).min(14) as usize;
            let start = models.selected.saturating_sub(count - 1);
            for (i, model) in filtered.iter().enumerate().skip(start).take(count) {
                let y = top + 4 + (i - start) as u16;
                let active = i == models.selected;
                if active {
                    fill(f, Rect::new(x, y, w, 1), ACTIVE);
                    put(f, x + 1, y, 2, "›", bold(MINT));
                }
                put(
                    f,
                    x + 4,
                    y,
                    w - 5,
                    &model.id,
                    if active { MINT } else { SOFT },
                );
            }
            if filtered.is_empty() {
                put(f, x + 1, top + 4, w - 1, "没有匹配的模型", MUTED);
            }
            put(
                f,
                x,
                top + count as u16 + 5,
                w,
                if models.chosen().is_some_and(|m| !m.efforts.is_empty()) {
                    "↑↓ 选择   Enter 设置推理强度   Esc 返回"
                } else if w >= 46 {
                    "↑↓ 选择   Enter 使用   Ctrl+U 清空   Esc 返回"
                } else {
                    "↑↓ 选择   Enter 使用   Esc 返回"
                },
                SOFT,
            );
        } else if let Some(form) = &self.form {
            let step = if compact { 1 } else { 2 };
            let top = area.height.saturating_sub(if compact {
                12
            } else {
                form.fields.len() as u16 * 2 + 7
            }) / 2;
            let y = top + if compact { 3 } else { 4 };
            let name = PROVIDERS[self.index].title;
            put(f, x, top, w, &format!("配置 {name}"), bold(TEXT));
            if w >= 45 {
                put(f, x + w - 7, top, 7, "02 / 02", MINT);
            }
            let label = if self.index < 2 {
                form.url.text()
            } else {
                "OpenAI Chat Completions"
            };
            put(f, x, top + 1, w, label, MUTED);
            for (i, &field) in form.fields.iter().enumerate() {
                let row = y + i as u16 * step;
                let focus = field == form.focus() && !loading;
                let fg = if focus { MINT } else { SOFT };
                if focus {
                    fill(f, Rect::new(x, row, w, 1), ACTIVE);
                    put(f, x + 1, row, 1, "›", bold(MINT));
                }
                if field == Field::Submit {
                    let label = if self.standalone {
                        "保存设置"
                    } else if form.temporary {
                        "开始对话"
                    } else {
                        "保存并开始"
                    };
                    put(
                        f,
                        x + 4,
                        row,
                        w - 4,
                        &format!("{label}  →"),
                        bold(if focus { MINT } else { TEXT }),
                    );
                    continue;
                }
                put(
                    f,
                    x + if w < 46 { 2 } else { 4 },
                    row,
                    9,
                    field_name(field),
                    fg,
                );
                let indent = if w < 46 { 11 } else { 15 };
                let left = x + indent;
                let len = w - indent - u16::from(w >= 46);
                let editor = match field {
                    Field::Model => Some(&form.model),
                    Field::Key => Some(&form.key),
                    Field::Url => Some(&form.url),
                    _ => None,
                };
                if let Some(input) = editor {
                    let (mut value, pos) = if (!focus || form.replace) && field != Field::Key {
                        (
                            input.text().to_owned(),
                            (input.text().width() as u16).min(len - 1),
                        )
                    } else {
                        input.field(len, field == Field::Key)
                    };
                    let empty = value.is_empty();
                    if empty {
                        value = match field {
                            Field::Key => secret_hint(form, self.index),
                            Field::Model => "输入 ID 或按 Ctrl+L".into(),
                            Field::Url => "https://…/v1".into(),
                            _ => String::new(),
                        };
                    }
                    let ink = if empty { MUTED } else { TEXT };
                    let style = if focus && form.replace && !empty {
                        Style::new().fg(BG).bg(MINT)
                    } else {
                        Style::new().fg(ink)
                    };
                    put(f, left, row, len, &value, style);
                    if focus {
                        f.set_cursor_position((left + pos, row));
                    }
                } else {
                    let value = if field == Field::Format {
                        if form.structured {
                            "JSON Schema"
                        } else {
                            "原生工具"
                        }
                    } else if form.temporary {
                        "仅本次使用"
                    } else if cfg!(target_os = "macos") {
                        "macOS 钥匙串"
                    } else {
                        "本机明文文件 · 0600"
                    };
                    let text = if focus {
                        format!("‹ {value} ›")
                    } else {
                        value.into()
                    };
                    put(f, left, row, len, &text, TEXT);
                }
            }
            let note = if loading {
                "正在获取可用模型…   Esc 取消"
            } else if !self.error.is_empty() {
                &self.error
            } else {
                match form.focus() {
                    Field::Key if self.standalone && cfg!(target_os = "macos") => {
                        "输入的密钥将存入 macOS 钥匙串。"
                    }
                    Field::Key if self.standalone => "输入的密钥会以明文存入权限为 0600 的文件。",
                    Field::Key => "环境变量不会写入配置。手动输入可选仅本次使用。",
                    Field::Url => "只填基础地址，如 https://…/v1",
                    Field::Format => "← → 切换。仅在模型不支持原生工具时选择 JSON。",
                    Field::Storage => "← → 切换。仅本次使用不会覆盖已有配置。",
                    Field::Model => "Ctrl+L 获取列表。输入会替换选中的内容。",
                    Field::Submit => "发送消息时才会调用模型。",
                }
            };
            let bottom = y + form.fields.len() as u16 * step;
            put(
                f,
                x,
                bottom,
                w,
                note,
                if self.error.is_empty() { PEACH } else { RED },
            );
            let hint = if w < 62 {
                "↑↓ 移动   Enter 确认   Esc 返回"
            } else {
                "↑↓ 切换   Enter 继续   Ctrl+L 模型列表   Ctrl+S 完成   Esc 返回"
            };
            put(f, x, bottom + 2, w, hint, SOFT);
        } else if let Some(auth) = self.openai {
            let y = area.height.saturating_sub(11) / 2;
            put(f, x, y, w, "连接 OpenAI", bold(TEXT));
            for (index, (mode, title, hint)) in [
                (
                    OpenAi::Login,
                    "使用 ChatGPT 登录",
                    "在系统浏览器中授权，返回后选择模型",
                ),
                (OpenAi::Key, "使用 API Key", "连接 api.openai.com"),
            ]
            .into_iter()
            .enumerate()
            {
                let row = y + 2 + index as u16 * 3;
                let active = auth == mode;
                if active {
                    fill(f, Rect::new(x, row, w, 1), ACTIVE);
                }
                let label = format!(
                    " {}  {}   {title}",
                    if active { "›" } else { " " },
                    index + 1
                );
                put(f, x, row, w, &label, bold(if active { MINT } else { TEXT }));
                put(f, x + 7, row + 1, w - 7, hint, MUTED);
            }
            if !self.error.is_empty() {
                put(f, x, y + 8, w, &self.error, RED);
            }
            if loading {
                put(
                    f,
                    x,
                    y + 10,
                    w,
                    "等待浏览器授权与模型列表…  Esc 取消",
                    PEACH,
                );
            } else {
                put(f, x, y + 10, w, "↑↓ 选择   Enter 继续   Esc 返回", SOFT);
            }
        } else {
            let show_logo = !compact && w >= BRAND_WIDTH;
            if show_logo {
                brand(f, x, top);
            } else {
                put(f, x, top, w, "ϟ  FLASH", bold(MINT));
            }
            let y = top + if show_logo { 7 } else { 2 };
            let heading = if self.current.is_some() {
                "切换模型服务"
            } else {
                "选择模型服务"
            };
            put(f, x, y, w, heading, bold(TEXT));
            put(f, x + w - 7, y, 7, "01 / 02", MINT);
            if !compact {
                put(f, x, y + 1, w, "连接后即可提问、修改代码和运行测试。", SOFT);
            }
            let y = y + if compact { 2 } else { 4 };
            let step = if area.height < 16 { 1 } else { 2 };
            for (i, p) in PROVIDERS.iter().enumerate() {
                let row = y + i as u16 * step;
                let active = i == self.index;
                if active {
                    fill(f, Rect::new(x, row, w, 1), ACTIVE);
                }
                let line = Line::from(vec![
                    Span::styled(if active { " ›  " } else { "    " }, bold(MINT)),
                    Span::styled(
                        format!("{}   ", i + 1),
                        Style::new().fg(if active { MINT } else { MUTED }),
                    ),
                    Span::styled(p.title, bold(if active { MINT } else { TEXT })),
                ]);
                rich(f, x, row, w, &line);
                if w > 40 {
                    let hint = if i == 1 {
                        "ChatGPT 登录 · API Key"
                    } else {
                        p.hint
                    };
                    put(
                        f,
                        x + w - 2 - hint.width() as u16,
                        row,
                        hint.width() as u16,
                        hint,
                        if active { TEXT } else { MUTED },
                    );
                }
            }
            let hints = if self.standalone {
                "↑↓ 选择   Enter 继续   Esc 退出"
            } else if self.current.is_some() {
                "↑↓ 选择   Enter 继续   Esc 返回对话"
            } else {
                "↑↓ 选择   Enter 继续   Esc 稍后配置"
            };
            put(f, x, y + 4 * step, w, hints, SOFT);
            if !self.error.is_empty() {
                put(f, x, y + 4 * step + 1, w, &self.error, RED);
            }
        }
    }
}
