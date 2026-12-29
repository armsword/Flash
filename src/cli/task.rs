use anyhow::{Context, Result, ensure};
use clap::Args;
use flash::{
    model::{Chat, Config},
    profile::{DEEPSEEK, OPENAI},
    project::Project,
    run::{Mode, Spec},
    tools::Focus,
    workspace::Scope,
};
use std::{
    env,
    io::{self, Read},
};

#[derive(Args)]
pub struct Task {
    /// Goal or "-" to read from stdin
    goal: String,
    /// Tool-capable Chat Completions model
    #[arg(long, env = "FLASH_MODEL")]
    model: String,
    /// API base, including /v1 when required
    #[arg(long, env = "FLASH_BASE_URL")]
    base_url: Option<String>,
    /// Use a JSON Schema action per turn for servers without native tool calls
    #[arg(long, env = "FLASH_STRUCTURED")]
    structured: bool,
    /// Send these snapshot lines up front. Counts as a read, up to 200 lines and 8 KiB
    #[arg(long, value_name = "FILE:START-END")]
    focus: Option<Focus>,
    /// Omit a repository-relative file or directory before reading it (repeatable)
    #[arg(long, value_name = "PATH")]
    exclude: Vec<String>,
    /// Maximum model requests, including retries
    #[arg(long, default_value_t = 30)]
    max_requests: usize,
    /// Pause if a model response takes longer than this many seconds
    #[arg(long, default_value_t = flash::model::default_request_timeout())]
    request_timeout: u64,
    /// Ask the provider to cap generated tokens per response
    #[arg(long, env = "FLASH_MAX_OUTPUT_TOKENS")]
    max_output_tokens: Option<std::num::NonZeroU32>,
    /// Maximum serialized message history in KiB
    #[arg(long, default_value_t = 96)]
    context_kib: usize,
}

pub fn goal(value: String) -> Result<String> {
    if value != "-" {
        return Ok(value);
    }
    let mut s = String::new();
    io::stdin().take(16_385).read_to_string(&mut s)?;
    Ok(s)
}

#[derive(Args, Default)]
pub struct Coding {
    /// Limit proposal changes to this file or directory (repeatable)
    #[arg(long, value_name = "PATH")]
    allow_write: Vec<String>,
    /// Run this shell command on model-edited code with your OS privileges
    #[arg(long)]
    check: Option<String>,
    /// Limit each check in seconds (default 120)
    #[arg(long)]
    check_timeout: Option<u64>,
    /// Check the starting revision and skip model calls if it passes
    #[arg(long, requires = "check")]
    check_first: bool,
    /// Check each edited batch and stop at the first passing proposal
    #[arg(long, requires = "check")]
    stop_on_pass: bool,
}

impl Task {
    pub fn prepare(self, project: &Project, coding: Option<Coding>) -> Result<(Spec, Chat)> {
        let mode = if coding.is_some() {
            Mode::Propose
        } else {
            Mode::Ask
        };
        let coding = coding.unwrap_or_default();
        let default = if env::var_os("DEEPSEEK_API_KEY").is_some()
            && env::var_os("OPENAI_API_KEY").is_none()
        {
            DEEPSEEK
        } else {
            OPENAI
        };
        let provider = Config {
            structured: self.structured,
            reasoning_effort: None,
            max_output_tokens: self.max_output_tokens,
            request_timeout: self.request_timeout,
            base_url: self.base_url.unwrap_or_else(|| default.into()),
            model: self.model,
        };
        let mut spec = Spec {
            dialogue: None,
            mode,
            provider,
            goal: goal(self.goal)?,
            check: coding.check,
            check_secs: coding.check_timeout.unwrap_or(120),
            check_first: coding.check_first,
            stop_on_pass: coding.stop_on_pass,
            max_requests: self.max_requests,
            context_bytes: self.context_kib.saturating_mul(1024),
            base: String::new(),
            start: String::new(),
            skipped: 0,
            focus: self.focus,
            scope: Scope {
                exclude: self.exclude,
                allow_write: coding.allow_write,
            },
            parent: None,
        };
        spec.validate()?;
        let model = client(&spec.provider)?;
        let (tree, skipped) = project.store.capture_in(&project.root, &spec.scope)?;
        spec.base = project.store.save(&tree)?;
        spec.start = spec.base.clone();
        spec.skipped = skipped;
        Ok((spec, model))
    }
}

pub fn client(config: &Config) -> Result<Chat> {
    if config.base_url == flash::model::codex::ENDPOINT {
        return Chat::managed(&super::home()?, config);
    }
    // Never implicitly forward a vendor credential to another origin.
    let url = config.endpoint()?;
    let key = env::var("FLASH_API_KEY").ok().filter(|k| !k.is_empty());
    let vendor = match url.origin().ascii_serialization().as_str() {
        "https://api.openai.com" => Some("OPENAI_API_KEY"),
        DEEPSEEK => Some("DEEPSEEK_API_KEY"),
        _ => None,
    };
    let key = if let (None, Some(var)) = (&key, vendor) {
        Some(env::var(var).with_context(|| format!("set {var} or FLASH_API_KEY"))?)
    } else {
        key
    };
    ensure!(
        key.as_ref()
            .is_none_or(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_graphic())),
        "invalid API key"
    );
    Chat::new(config.clone(), key)
}

/// No HTTP client or credentials are initialized for offline verification.
pub struct VerifyOnly;
impl flash::model::Model for VerifyOnly {
    async fn complete(
        &mut self,
        _: &[serde_json::Value],
        _: flash::tools::Policy,
        _: &mut dyn FnMut(&str),
    ) -> Result<flash::model::Response> {
        anyhow::bail!("model requests are disabled during offline verification")
    }
}
