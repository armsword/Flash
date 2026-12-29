//! The model boundary is a complete assistant message. Partial text is for
//! display only. No credentials or network clients are serialized.
mod chat;
pub mod codex;
pub use chat::Chat;
mod structured;
mod wire;
use crate::tools::{Call, Policy, definitions};
use anyhow::{Context, Result, bail, ensure};
use reqwest::{Client, Url, redirect};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fmt, time::Duration};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Config {
    #[serde(default)]
    pub structured: bool,
    #[serde(default)]
    pub max_output_tokens: Option<std::num::NonZeroU32>,
    #[serde(default = "default_request_timeout")]
    pub request_timeout: u64,
    pub base_url: String,
    pub model: String,
    /// ChatGPT App Server override. Absent for legacy logs and API connections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<codex::ReasoningEffort>,
}

pub const fn default_request_timeout() -> u64 {
    300
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cached_tokens: u64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Response {
    pub text: String,
    #[serde(default)]
    pub blocked: bool,
    pub calls: Vec<Call>,
    pub usage: Option<Usage>,
    // Opaque provider state needed for multi-turn tool use. Never include
    // this field in review data, progress, diagnostic messages, or Debug.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    continuation: String,
}

impl Response {
    pub fn new(text: String, calls: Vec<Call>) -> Self {
        Self {
            text,
            calls,
            ..Self::default()
        }
    }

    pub fn message(&self) -> Value {
        let mut msg = json!({"role":"assistant","content":self.text});
        if !self.calls.is_empty() {
            msg["tool_calls"]=Value::Array(self.calls.iter().map(|call|json!({
                "id":call.id,"type":"function","function":{"name":call.name,"arguments":call.arguments}
            })).collect());
        }
        if !self.continuation.is_empty() {
            msg["reasoning_content"] = json!(self.continuation);
        }
        msg
    }
}

pub trait Model {
    fn complete(
        &mut self,
        messages: &[Value],
        policy: Policy,
        delta: &mut dyn FnMut(&str),
    ) -> impl Future<Output = Result<Response>>;
}

#[derive(Debug)]
pub struct Transient(pub String);
impl fmt::Display for Transient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Transient {}

struct Http {
    client: Client,
    config: Config,
    url: Url,
    key: Option<String>,
}

impl Config {
    pub(crate) fn input_bytes(&self, messages: &[Value], policy: Policy) -> Result<usize> {
        if self.structured {
            let body = structured::request(&self.model, messages, policy)?;
            Ok(serde_json::to_vec(&body["messages"])?.len())
        } else {
            Ok(serde_json::to_vec(messages)?.len())
        }
    }

    fn set_output_limit(&self, endpoint: &Url, body: &mut Value) {
        if let Some(limit) = self.max_output_tokens {
            let key = match endpoint.host_str() {
                Some("api.openai.com") => "max_completion_tokens",
                _ => "max_tokens",
            };
            body[key] = json!(limit);
        }
    }

    pub fn endpoint(&self) -> Result<Url> {
        ensure!(!self.model.trim().is_empty(), "model is required");
        ensure!(
            (1..=3600).contains(&self.request_timeout),
            "request timeout must be 1..3600 seconds"
        );
        if self.base_url == codex::ENDPOINT {
            return Ok(Url::parse(codex::ENDPOINT)?);
        }
        ensure!(
            self.reasoning_effort.is_none(),
            "ChatGPT 推理强度不能用于其他服务"
        );
        let mut url = Url::parse(&self.base_url).context("invalid model base URL")?;
        ensure!(
            url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "keep credentials, query and fragment out of the base URL"
        );
        let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        ensure!(
            url.scheme() == "https" || (url.scheme() == "http" && local),
            "use HTTPS or a loopback HTTP endpoint"
        );
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("invalid endpoint"))?
            .pop_if_empty()
            .push("chat")
            .push("completions");
        Ok(url)
    }
}

impl Http {
    pub fn new(config: Config, key: Option<String>) -> Result<Self> {
        let url = config.endpoint()?;
        let client = Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .retry(reqwest::retry::never())
            .build()?;
        Ok(Self {
            client,
            config,
            url,
            key,
        })
    }
}

fn network(err: reqwest::Error) -> anyhow::Error {
    if err.is_timeout() {
        anyhow::anyhow!("model connection timed out")
    } else if err.is_connect() || err.is_body() || err.is_request() {
        Transient(format!("model connection failed: {}", err.without_url())).into()
    } else {
        err.without_url().into()
    }
}

impl Model for Http {
    async fn complete(
        &mut self,
        messages: &[Value],
        policy: Policy,
        delta: &mut dyn FnMut(&str),
    ) -> Result<Response> {
        // Bound the entire turn, including an SSE stream that keeps producing
        // data. Repeating a long generation can spend the same budget again.
        let seconds = self.config.request_timeout;
        tokio::time::timeout(
            Duration::from_secs(seconds),
            self.generate(messages, policy, delta),
        )
        .await
        .map_err(|_| anyhow::anyhow!("model request timed out after {seconds}s; resume to retry"))?
    }
}

impl Http {
    async fn generate(
        &self,
        messages: &[Value],
        policy: Policy,
        delta: &mut dyn FnMut(&str),
    ) -> Result<Response> {
        let body = if self.config.structured {
            structured::request(&self.config.model, messages, policy)?
        } else {
            json!({"model":self.config.model,"stream":true,
            "stream_options":{"include_usage":true},"messages":messages,"tools":definitions(policy)})
        };
        if self.config.structured {
            let response = self.transmit(body, &mut |_| {}).await?;
            structured::decode(response, policy)
        } else {
            self.transmit(body, delta).await
        }
    }

    /// Query model IDs only when the user requests discovery. Never include
    /// repository data or echo response bodies in configuration errors.
    pub async fn models(&self) -> Result<Vec<String>> {
        let url = self.url.join("../models")?;
        let mut request = self.client.get(url).timeout(Duration::from_secs(10));
        if let Some(token) = &self.key {
            request = request.bearer_auth(token);
        }
        let mut reply = request.send().await.map_err(network)?;
        ensure!(
            reply.status().is_success(),
            "HTTP {} · 可手动输入模型 ID",
            reply.status()
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = reply.chunk().await.map_err(network)? {
            ensure!(
                bytes.len() + chunk.len() <= 2 * 1024 * 1024,
                "模型列表超过 2 MiB"
            );
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&bytes).context("无法解析模型列表")?;
        let mut ids = value["data"]
            .as_array()
            .context("缺少 data 数组")?
            .iter()
            .filter_map(|entry| entry["id"].as_str())
            .filter(|id| {
                !id.trim().is_empty() && id.len() <= 512 && !id.chars().any(char::is_control)
            })
            .map(str::to_owned)
            .collect::<Vec<_>>();
        ids.sort();
        ids.dedup();
        ensure!(!ids.is_empty(), "服务未列出可用模型");
        Ok(ids)
    }

    /// A conversation outside Git has no tools or repository context.
    pub async fn talk(
        &self,
        history: &crate::run::Dialogue,
        message: &str,
        delta: &mut dyn FnMut(&str),
    ) -> Result<Response> {
        ensure!(
            !message.trim().is_empty() && message.len() <= 16384,
            "message must be 1..16384 bytes"
        );
        let mut messages = vec![
            json!({"role":"system","content":"You are Flash. Reply in the user's language. No project is open. You cannot access files or tools. If needed, suggest /open followed by a Git checkout path."}),
        ];
        messages.extend(history.messages());
        messages.push(json!({"role":"user","content":message}));
        let body = json!({"model":self.config.model, "messages":messages,"stream":true});
        let reply = tokio::time::timeout(
            Duration::from_secs(self.config.request_timeout),
            self.transmit(body, delta),
        )
        .await
        .context("model request timed out")??;
        ensure!(
            reply.calls.is_empty(),
            "unexpected tool request outside a project"
        );
        Ok(reply)
    }

    async fn transmit(&self, mut body: Value, delta: &mut dyn FnMut(&str)) -> Result<Response> {
        self.config.set_output_limit(&self.url, &mut body);
        let mut request = self.client.post(self.url.clone()).json(&body);
        if let Some(token) = &self.key {
            request = request.bearer_auth(token);
        }
        let mut reply = request.send().await.map_err(network)?;
        let status = reply.status();
        if !status.is_success() {
            let msg = format!("model returned HTTP {status}");
            if matches!(status.as_u16(), 408 | 429 | 500 | 502 | 503 | 504) {
                return Err(Transient(msg).into());
            }
            bail!("{msg}; check the endpoint, model and credentials")
        }
        let is_stream = reply
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.starts_with("text/event-stream"));
        let mut wire = wire::Decoder::default();
        let mut total = 0;
        let mut json = vec![];
        while let Some(chunk) = reply.chunk().await.map_err(network)? {
            total += chunk.len();
            ensure!(total <= 4 * 1024 * 1024, "model response exceeds 4 MiB");
            if is_stream {
                wire.push(&chunk, delta)?;
                if wire.done {
                    break;
                }
            } else {
                json.extend_from_slice(&chunk);
            }
        }
        if !is_stream {
            wire.json(&json, delta)?;
        }
        wire.finish(is_stream)
    }
}

#[cfg(test)]
mod tests;
