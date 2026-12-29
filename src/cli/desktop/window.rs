//! A local, non-navigable WebKit view. No listening socket or remote content.
use super::{Request, controller};
use anyhow::Result;
use muda::{
    Menu, MenuEvent, MenuItem, PredefinedMenuItem as Native, Submenu,
    accelerator::{Accelerator, Code, Modifiers},
};
use std::{env, path::PathBuf};
use tao::{
    dpi::{LogicalPosition, LogicalSize},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    platform::macos::WindowBuilderExtMacOS,
    window::WindowBuilder,
};
use tokio::sync::mpsc;
use wry::{NewWindowResponse, WebViewBuilder};

pub fn in_app_bundle() -> bool {
    env::current_exe().is_ok_and(|p| p.ends_with("Contents/MacOS/Flash"))
}

enum NativeEvent {
    Input(Request),
    Paint(String),
    Close,
}

fn menus(proxy: EventLoopProxy<NativeEvent>) -> Result<Menu> {
    let action = |id, label, key| {
        MenuItem::with_id(
            id,
            label,
            true,
            Some(Accelerator::new(Some(Modifiers::SUPER), key)),
        )
    };
    let app = Submenu::with_items(
        "Flash",
        true,
        &[
            &Native::about(Some("关于 Flash"), None),
            &Native::separator(),
            &action("settings", "设置…", Code::Comma),
            &Native::separator(),
            &Native::hide(Some("隐藏 Flash")),
            &Native::hide_others(Some("隐藏其他应用")),
            &Native::separator(),
            &action("quit", "退出 Flash", Code::KeyQ),
        ],
    )?;
    let file = Submenu::with_items(
        "文件",
        true,
        &[
            &action("new", "新对话", Code::KeyN),
            &action("open", "打开项目…", Code::KeyO),
            &action("search", "搜索会话…", Code::KeyK),
            &Native::separator(),
            &Native::close_window(Some("关闭窗口")),
        ],
    )?;
    let edit = Submenu::with_items(
        "编辑",
        true,
        &[
            &Native::undo(Some("撤销")),
            &Native::redo(Some("重做")),
            &Native::separator(),
            &Native::cut(Some("剪切")),
            &Native::copy(Some("复制")),
            &Native::paste(Some("粘贴")),
            &Native::select_all(Some("全选")),
        ],
    )?;
    let window = Submenu::with_items("窗口", true, &[&Native::minimize(Some("最小化"))])?;
    let help = Submenu::with_items(
        "帮助",
        true,
        &[&action("help", "快速上手与快捷键", Code::Slash)],
    )?;
    let menu = Menu::with_items(&[&app, &file, &edit, &window, &help])?;
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let command = match event.id().as_ref() {
            "help" => Request::Help,
            "new" => Request::New,
            "open" => Request::Open,
            "search" => Request::Search,
            "settings" => Request::Settings,
            "quit" => Request::Quit,
            _ => return,
        };
        let _ = proxy.send_event(NativeEvent::Input(command));
    }));
    menu.init_for_nsapp();
    help.set_as_help_menu_for_nsapp();
    Ok(menu)
}

pub fn start(home: PathBuf, dir: Option<PathBuf>) -> Result<u8> {
    // Finder launches a reopenable app. A foreground CLI invocation owns
    // one window and should return to its shell when that window closes.
    let reopenable = dir.is_none();
    let events = EventLoopBuilder::<NativeEvent>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title("Flash")
        .with_inner_size(LogicalSize::new(1200., 800.))
        .with_min_inner_size(LogicalSize::new(850., 565.))
        .with_titlebar_transparent(true)
        .with_title_hidden(true)
        .with_fullsize_content_view(true)
        .with_traffic_light_inset(LogicalPosition::new(18., 20.))
        .with_automatic_window_tabbing(false)
        .build(&events)?;
    let menu = menus(events.create_proxy())?;
    let proxy = events.create_proxy();
    let view = WebViewBuilder::new()
        .with_incognito(true)
        .with_devtools(false)
        .with_navigation_handler(|url| url == "about:blank")
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_ipc_handler(move |message| {
            if let Ok(request) = serde_json::from_str(message.body()) {
                let _ = proxy.send_event(NativeEvent::Input(request));
            }
        })
        .with_initialization_script(include_str!("bridge.js"))
        .with_html(super::view::page())
        .build(&window)?;

    let (tx, rx) = mpsc::unbounded_channel();
    let proxy = events.create_proxy();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    std::thread::Builder::new()
        .name("flash-workspace".into())
        .spawn(move || {
            runtime.block_on(controller(home, dir, rx, |message| {
                let _ = proxy.send_event(NativeEvent::Paint(message));
            }));
            let _ = proxy.send_event(NativeEvent::Close);
        })?;
    events.run(move |event, _, flow| {
        let _keep_menu_alive = &menu;
        *flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if reopenable {
                    window.set_visible(false);
                } else {
                    let _ = tx.send(Request::Quit);
                }
            }
            Event::Reopen { .. } => {
                window.set_visible(true);
                window.set_minimized(false);
                window.set_focus();
            }
            Event::UserEvent(NativeEvent::Input(Request::Drag)) => {
                let _ = window.drag_window();
            }
            Event::UserEvent(NativeEvent::Input(Request::Open)) => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("打开 Git 项目")
                    .set_parent(&window)
                    .pick_folder()
                {
                    let _ = tx.send(Request::Folder(path));
                }
            }
            Event::UserEvent(NativeEvent::Input(request)) => {
                let _ = tx.send(request);
            }
            Event::UserEvent(NativeEvent::Paint(json)) => {
                let _ = view.evaluate_script(&format!("window.flashRender({json})"));
            }
            Event::UserEvent(NativeEvent::Close) => *flow = ControlFlow::Exit,
            _ => {}
        }
    });
}
