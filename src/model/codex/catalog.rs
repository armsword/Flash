//! Advertised ChatGPT model capabilities. Retain only selectable identifiers.
use super::Rpc;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// App Server supplies an extensible identifier, not a fixed set of levels.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(try_from = "String")]
pub struct ReasoningEffort(String);

impl TryFrom<String> for ReasoningEffort {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if !(1..=64).contains(&value.len())
            || !value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
        {
            return Err("无效的推理强度");
        }
        Ok(Self(value))
    }
}

impl ReasoningEffort {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelOption {
    pub id: String,
    pub efforts: Vec<ReasoningEffort>,
    pub default_effort: Option<ReasoningEffort>,
}

impl ModelOption {
    fn parse(entry: &Value) -> Option<Self> {
        let id = entry["model"].as_str()?;
        if entry["hidden"] == true
            || id.trim().is_empty()
            || id.len() > 512
            || id.chars().any(char::is_control)
        {
            return None;
        }
        let mut efforts = Vec::new();
        for option in entry["supportedReasoningEfforts"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(raw) = option["reasoningEffort"].as_str()
                && let Ok(effort) = ReasoningEffort::try_from(raw.to_owned())
                && !efforts.contains(&effort)
            {
                efforts.push(effort);
            }
        }
        let default_effort = entry["defaultReasoningEffort"]
            .as_str()
            .and_then(|id| efforts.iter().find(|e| e.as_str() == id))
            .cloned();
        Some(Self {
            id: id.to_owned(),
            efforts,
            default_effort,
        })
    }

    /// An absent override means the provider remains free to change its default.
    pub fn effort(&self, id: Option<&str>) -> Result<Option<ReasoningEffort>> {
        id.map(|name| {
            self.efforts
                .iter()
                .find(|e| e.as_str() == name)
                .cloned()
                .context("请从当前模型支持的推理强度中选择")
        })
        .transpose()
    }
}

pub(super) async fn read(rpc: &mut Rpc) -> Result<Vec<ModelOption>> {
    let mut models: Vec<ModelOption> = vec![];
    let mut cursor = Value::Null;
    for _ in 0..10 {
        let result = rpc
            .call(
                "model/list",
                json!({"limit":100, "includeHidden":false, "cursor":cursor}),
            )
            .await?;
        for entry in result["data"].as_array().context("缺少模型列表")? {
            if let Some(model) = ModelOption::parse(entry)
                && !models.iter().any(|m| m.id == model.id)
            {
                if entry["isDefault"] == true {
                    models.insert(0, model);
                } else {
                    models.push(model);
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
