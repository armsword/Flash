use super::{Config, Http, Model, Response, codex};
use crate::{run::Dialogue, tools::Policy};
use anyhow::{Result, ensure};
use serde_json::Value;
use std::path::Path;

pub struct Chat(Transport);

enum Transport {
    Completions(Http),
    Managed(codex::Session),
}

impl Chat {
    pub fn new(config: Config, key: Option<String>) -> Result<Self> {
        ensure!(
            config.base_url != codex::ENDPOINT,
            "ChatGPT 登录不能使用 API Key"
        );
        Ok(Self(Transport::Completions(Http::new(config, key)?)))
    }

    pub fn managed(home: &Path, config: &Config) -> Result<Self> {
        ensure!(
            config.base_url == codex::ENDPOINT,
            "禁止将 ChatGPT 账号用于其他服务"
        );
        let account = codex::Codex::new(home)?;
        Ok(Self(Transport::Managed(
            account
                .select(&config.model, config.request_timeout)?
                .with_effort(config.reasoning_effort.clone()),
        )))
    }

    pub async fn models(&self) -> Result<Vec<String>> {
        match &self.0 {
            Transport::Completions(http) => http.models().await,
            Transport::Managed(codex) => codex.models().await,
        }
    }

    pub async fn talk(
        &self,
        history: &Dialogue,
        message: &str,
        delta: &mut dyn FnMut(&str),
    ) -> Result<Response> {
        match &self.0 {
            Transport::Completions(http) => http.talk(history, message, delta).await,
            Transport::Managed(codex) => codex.talk(history, message, delta).await,
        }
    }
}

impl Model for Chat {
    async fn complete(
        &mut self,
        messages: &[Value],
        policy: Policy,
        delta: &mut dyn FnMut(&str),
    ) -> Result<Response> {
        match &mut self.0 {
            Transport::Completions(http) => http.complete(messages, policy, delta).await,
            Transport::Managed(codex) => codex.complete(messages, policy, delta).await,
        }
    }
}
