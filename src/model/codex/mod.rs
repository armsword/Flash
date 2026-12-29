//! Managed ChatGPT sign-in. Only the official CLI talks to the account
//! service. Flash receives an outcome and a list of selectable model IDs.
mod rpc;
mod turn;
pub use turn::Session;

use anyhow::{Context, Result, ensure};
use reqwest::Url;
use rpc::Rpc;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::oneshot;

/// A local provider identifier in run specs. This is never an HTTP URL.
pub const ENDPOINT: &str = "codex://chatgpt";

#[derive(Clone)]
pub struct Codex {
    home: PathBuf,
    executable: PathBuf,
}

impl Codex {
    pub fn new(home: &Path) -> Result<Self> {
        let executable = rpc::executable()
            .context("未找到官方 Codex CLI。请先安装 Codex，或使用 API Key 连接")?;
        Ok(Self {
            home: home.into(),
            executable,
        })
    }

    async fn rpc(&self) -> Result<Rpc> {
        Rpc::open(&self.executable, &self.home).await
    }

    pub async fn models(&self) -> Result<Vec<String>> {
        let mut rpc = self.rpc().await?;
        ensure!(signed_in(&mut rpc).await?, "请先使用 ChatGPT 登录");
        catalog(&mut rpc).await
    }

    /// If a previous login is still valid, return its catalog without
    /// launching the browser. An explicit cancellation never selects a model.
    pub async fn login(
        &self,
        open: impl FnOnce(&Url) -> Result<()>,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<Option<Vec<String>>> {
        let (mut rpc, start) = tokio::select! {
            biased;
            _ = &mut cancel => return Ok(None),
            result = self.begin_login() => result?,
        };
        if let Some(response) = start {
            let id = response["loginId"].as_str().context("缺少登录编号")?;
            let authorize = async {
                open(&login_url(&response)?).context("无法打开系统浏览器")?;
                loop {
                    let event = rpc.event().await?;
                    let params = &event["params"];
                    if event["method"] == "account/login/completed" && params["loginId"] == id {
                        ensure!(params["success"] == true, "ChatGPT 登录未完成，请重试");
                        ensure!(signed_in(&mut rpc).await?, "未能确认 ChatGPT 登录，请重试");
                        return Ok(true);
                    }
                }
            };
            let result = tokio::select! {
                biased;
                _ = &mut cancel => Ok(false),
                result = tokio::time::timeout(Duration::from_secs(300), authorize) => {
                    result.context("登录超时，请重新登录").and_then(|result| result)
                }
            };
            if !matches!(result, Ok(true)) {
                // The peer may be stuck too. Limit cleanup before dropping
                // the private app-server process and its callback listener.
                let _ = tokio::time::timeout(
                    Duration::from_secs(1),
                    rpc.call("account/login/cancel", json!({"loginId":id})),
                )
                .await;
                return result.map(|_| None);
            }
        }
        tokio::select! {
            biased;
            _ = cancel => Ok(None),
            result = catalog(&mut rpc) => result.map(Some),
        }
    }

    async fn begin_login(&self) -> Result<(Rpc, Option<Value>)> {
        let mut rpc = self.rpc().await?;
        let start = if signed_in(&mut rpc).await? {
            None
        } else {
            Some(
                rpc.call("account/login/start", json!({"type":"chatgpt"}))
                    .await?,
            )
        };
        Ok((rpc, start))
    }

    pub async fn logout(&self) -> Result<()> {
        let mut rpc = self.rpc().await?;
        rpc.call("account/logout", Value::Null).await?;
        ensure!(!signed_in(&mut rpc).await?, "退出未完成，请重试");
        Ok(())
    }
}

fn login_url(response: &Value) -> Result<Url> {
    ensure!(response["type"] == "chatgpt", "登录方式不匹配");
    let url = Url::parse(response["authUrl"].as_str().context("缺少登录地址")?)?;
    ensure!(
        url.scheme() == "https"
            && matches!(url.host_str(), Some("auth.openai.com" | "chatgpt.com"))
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none(),
        "拒绝非官方登录地址"
    );
    Ok(url)
}

async fn signed_in(rpc: &mut Rpc) -> Result<bool> {
    let info = rpc
        .call("account/read", json!({"refreshToken":false}))
        .await?;
    Ok(info["account"]["type"] == "chatgpt")
}

async fn catalog(rpc: &mut Rpc) -> Result<Vec<String>> {
    let mut models = vec![];
    let mut cursor = Value::Null;
    for _ in 0..10 {
        let result = rpc
            .call(
                "model/list",
                json!({"limit":100, "includeHidden":false, "cursor":cursor}),
            )
            .await?;
        for entry in result["data"].as_array().context("缺少模型列表")? {
            if entry["hidden"] == true {
                continue;
            }
            if let Some(name) = entry["model"].as_str()
                && (1..=512).contains(&name.len())
                && !name.chars().any(char::is_control)
                && !models.iter().any(|s| s == name)
            {
                if entry["isDefault"] == true {
                    models.insert(0, name.to_owned());
                } else {
                    models.push(name.to_owned());
                }
            }
        }
        cursor = result["nextCursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    ensure!(!models.is_empty(), "未找到可用的 ChatGPT 模型");
    Ok(models)
}

#[cfg(test)]
mod tests;
