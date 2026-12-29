use super::{Desktop, Sheet};
use crate::cli::providers;
use anyhow::{Result, ensure};
use flash::{
    model::{self, Config, codex},
    profile::Profile,
};
use serde::Deserialize;

// Input-only. Never echo this structure into a frame, log or error.
#[derive(Deserialize)]
pub(super) struct ApiForm {
    address: String,
    model: String,
    key: String,
    structured: bool,
    temporary: bool,
    reuse: bool,
}

impl Desktop {
    pub(super) fn connection(&self, form: ApiForm, discover: bool) -> Result<Profile> {
        ensure!(matches!(self.sheet, Some(Sheet::Api)), "请从模型设置中连接");
        let config = Config {
            base_url: form.address.trim().trim_end_matches('/').into(),
            model: if discover {
                "_".into()
            } else {
                form.model.trim().into()
            },
            structured: form.structured,
            request_timeout: model::default_request_timeout(),
            reasoning_effort: None,
            max_output_tokens: None,
        };
        ensure!(config.base_url != codex::ENDPOINT, "请使用 ChatGPT 登录");
        providers::connection(
            config,
            self.profile.as_ref(),
            form.reuse && form.key.trim().is_empty(),
            &form.key,
            form.temporary,
        )
    }
}
