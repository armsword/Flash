use super::{editor::Editor, review::Sheet, screen::Screen, style::*, transcript::body};
use anyhow::{Result, ensure};
use crossterm::event::{Event, KeyCode as K, KeyModifiers as M};
use ratatui::{layout::Rect, text::Line};
use std::path::Path;

pub(crate) fn suggestion(root: &Path) -> &'static str {
    for (file, command) in [
        ("Cargo.toml", "cargo test --locked"),
        ("go.mod", "go test ./..."),
        ("package.json", "npm test"),
        ("pyproject.toml", "python3 -m pytest"),
        ("Makefile", "make test"),
    ] {
        if root.join(file).is_file() {
            return command;
        }
    }
    ""
}

/// Always show the literal check and its authority. Keyboard confirmation
/// is separate from editing, so pasting a command cannot execute it.
pub async fn confirm(screen: &mut Screen, command: &str, purpose: &str) -> Result<bool> {
    ensure!(
        command.len() <= 4096 && !command.trim().is_empty(),
        "命令必须为 1 到 4096 字节"
    );
    ensure!(single(command) == command, "检查命令只能包含一行可见字符");
    let mut page = Sheet::new("允许执行检查命令？".into(), purpose.into());
    loop {
        let mut height = 0;
        screen.draw(|f|{
            let width=Sheet::width(f);
            if width<36 {small(f,12);return;}
            page.rows.clear();
            page.rows.push(Line::default());
            body(&mut page.rows,command,width,MINT);
            page.rows.push(Line::default());
            body(&mut page.rows,"命令将在临时副本中执行，可能运行模型修改的代码。它拥有你的系统权限，可访问网络和其他文件。只在信任项目和命令时允许。",width,PEACH);
            page.rows.push(Line::default());
            body(&mut page.rows,"检查命令和结果会写入任务记录。编程时模型也能看到它们。请勿填写密钥。",width,SOFT);
            height=page.draw(f,"Y 允许   N 取消",PEACH);
        })?;
        let Event::Key(key) = screen.next().await? else {
            continue;
        };
        match key.code {
            K::Esc | K::Char('n' | 'N' | 'q' | 'c') => return Ok(false),
            K::Char('y' | 'Y') if height > 0 && !key.modifiers.intersects(M::CONTROL | M::ALT) => {
                return Ok(true);
            }
            code => page.navigate(code, height),
        }
    }
}

pub async fn select(
    screen: &mut Screen,
    root: &Path,
    existing: Option<&str>,
    args: &str,
    pending: bool,
) -> Result<Option<String>> {
    let mut cmd = Editor::new(if args.is_empty() {
        existing.unwrap_or_else(|| suggestion(root))
    } else {
        args
    });
    if args.is_empty() {
        loop {
            let mut ready = false;
            screen.draw(|f| {
                if small(f, 12) {
                    return;
                }
                let area = f.area();
                let w = (area.width - 4).min(80);
                let x = (area.width - w) / 2;
                let y = (area.height - 10) / 2;
                put(f, x, y, w, "设置检查命令", bold(TEXT));
                put(f, x, y + 1, w, "仅用于本次对话。只读模式不会调用它。", SOFT);
                fill(f, Rect::new(x, y + 3, w, 3), PANEL);
                put(f, x + 2, y + 4, 2, "$", MINT);
                let (s, col) = cmd.field(w - 6, false);
                put(f, x + 4, y + 4, w - 6, &s, TEXT);
                f.set_cursor_position((x + 4 + col, y + 4));
                put(f, x, y + 7, w, "Enter 预览   Ctrl+U 清空   Esc 取消", SOFT);
                put(f, x, y + 8, w, "使用 /check off 关闭检查", MUTED);
                ready = true;
            })?;
            match screen.next().await? {
                Event::Key(k)
                    if k.code == K::Esc
                        || k.modifiers.contains(M::CONTROL)
                            && matches!(k.code, K::Char('c' | 'd')) =>
                {
                    return Ok(None);
                }
                Event::Key(k) if ready && k.code == K::Enter => break,
                Event::Key(k) => cmd.key(k),
                Event::Paste(s) if single(s.trim()) == s.trim() => cmd.insert(s.trim()),
                _ => {}
            }
        }
    }
    let purpose = if pending {
        "立即验证当前补丁，并用于本次对话的编程任务"
    } else {
        "仅用于本次对话的编程任务 · /check off 可关闭"
    };
    let command = cmd.text().trim();
    Ok(confirm(screen, command, purpose)
        .await?
        .then(|| command.to_string()))
}

pub async fn allow_more(screen: &mut Screen, extra: usize) -> Result<bool> {
    loop {
        let mut ready = false;
        screen.draw(|f| {
            if small(f, 8) {
                return;
            }
            let y = f.area().height / 2;
            center(f, y - 2, "本次任务的模型请求额度已用完", bold(TEXT));
            center(
                f,
                y,
                &format!("继续最多再请求 {extra} 次，可能产生费用。"),
                PEACH,
            );
            center(f, y + 2, "Y 继续   N 取消", MINT);
            ready = true;
        })?;
        if let Event::Key(key) = screen.next().await? {
            match key.code {
                K::Char('y' | 'Y') if ready => return Ok(true),
                K::Char('n' | 'N' | 'c') | K::Esc => return Ok(false),
                _ => {}
            }
        }
    }
}
