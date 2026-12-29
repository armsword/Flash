//! Connection presets and credential rules shared by terminal and desktop.
use anyhow::{Context, Result, ensure};
use flash::{
    model::{Config, codex},
    profile::{self, Auth, DEEPSEEK, OPENAI, Profile},
};
const LOCAL: &str = "http://127.0.0.1:11434/v1";

pub struct Provider {
    pub title: &'static str,
    pub hint: &'static str,
    pub url: &'static str,
    pub model: &'static str,
}

pub const PROVIDERS: [Provider; 4] = [
    Provider {
        title: "DeepSeek",
        hint: "api.deepseek.com",
        url: DEEPSEEK,
        model: "deepseek-flash",
    },
    Provider {
        title: "OpenAI",
        hint: "api.openai.com",
        url: OPENAI,
        model: "gpt-5.4-mini",
    },
    Provider {
        title: "本地模型",
        hint: "Ollama · LM Studio",
        url: LOCAL,
        model: "",
    },
    Provider {
        title: "自定义服务",
        hint: "OpenAI 兼容接口",
        url: "",
        model: "",
    },
];

/// Only presentation is localized. Preserve every advertised wire identifier.
pub fn effort_label(effort: &codex::ReasoningEffort) -> &str {
    match effort.as_str() {
        "none" => "关闭",
        "minimal" => "最低",
        "low" => "低",
        "medium" => "中",
        "high" => "高",
        "xhigh" => "极高",
        "max" => "Max",
        "ultra" => "Ultra",
        other => other,
    }
}

/// Ultra is a delegation mode. Its underlying model effort is client-specific.
pub fn effort_note(effort: &codex::ReasoningEffort) -> Option<&'static str> {
    (effort.as_str() == "ultra").then_some("可自动委派子任务")
}

/// The first row always follows the service default, even when it changes.
pub fn effort_index(model: &codex::ModelOption, current: Option<&Profile>) -> usize {
    current
        .filter(|p| p.auth() == Auth::ChatGpt && p.config().model == model.id)
        .and_then(|p| p.config().reasoning_effort.as_ref())
        .and_then(|choice| model.efforts.iter().position(|e| e == choice))
        .map_or(0, |index| index + 1)
}

pub fn provider(url: &str) -> usize {
    match url.trim_end_matches('/') {
        DEEPSEEK => 0,
        OPENAI | codex::ENDPOINT => 1,
        s if s.starts_with("http://localhost:")
            || s.starts_with("http://127.0.0.1:")
            || s.starts_with("http://[::1]:") =>
        {
            2
        }
        _ => 3,
    }
}

pub fn connection(
    config: Config,
    old: Option<&Profile>,
    reuse: bool,
    key: &str,
    temporary: bool,
) -> Result<Profile> {
    ensure!(!config.base_url.is_empty(), "请先填写 API 地址");
    ensure!(!config.model.is_empty(), "请输入模型 ID，或获取模型列表");
    ensure!(
        !config.base_url.ends_with("/chat/completions"),
        "地址只需填到 /v1 或服务根地址"
    );
    if reuse {
        return old.context("请重新填写密钥")?.with_model(config);
    }
    let key = key.trim();
    if !key.is_empty() {
        return Profile::new(
            config,
            if temporary {
                Auth::Session
            } else {
                Auth::Saved
            },
            Some(key.into()),
        );
    }
    let auth = if profile::environment(&config).is_some() {
        Auth::Environment
    } else {
        Auth::None
    };
    Profile::new(config, auth, None)
}

/// Called only with a URL already validated by the account adapter.
pub fn open_login(url: &reqwest::Url) -> Result<()> {
    use std::process::{Command, Stdio};
    let opener = if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "xdg-open"
    };
    let status = Command::new(opener)
        .arg(url.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    ensure!(status.success(), "请检查系统默认浏览器");
    Ok(())
}
