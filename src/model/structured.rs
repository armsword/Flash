//! A single tagged JSON decision for local servers with constrained decoding.
//! This mode is explicit. Never interpret free-form completions as actions.
use super::{Call, Policy, Response, definitions};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::fmt::Write;

pub(super) fn request(model: &str, messages: &[Value], policy: Policy) -> Result<Value> {
    let mut instructions = String::from(
        "Return exactly ONE JSON object. Inspect the repository before answering. Each key is an action. Wait for its result before deciding what to do next.\n",
    );
    let mut variants = vec![];
    let first = !messages.iter().any(|m| m["role"] == "tool");
    let last = messages
        .iter()
        .rev()
        .find_map(|m| m["tool_calls"][0]["function"]["name"].as_str());
    let last_result = messages
        .last()
        .and_then(|m| m["content"].as_str())
        .unwrap_or_default();
    let goal = messages
        .iter()
        .find(|m| m["role"] == "user")
        .and_then(|m| m["content"].as_str())
        .unwrap_or_default();
    let goal = crate::tools::clip(goal, 1024);
    let mut tools = definitions(policy);
    tools.sort_by_key(|entry| match entry["function"]["name"].as_str() {
        Some("read") => 0,
        Some("edit") => 1,
        _ => 2,
    });
    for entry in tools {
        let function = &entry["function"];
        let name = function["name"].as_str().unwrap();
        if first && !matches!(name, "read" | "search" | "list") {
            continue;
        }
        if name == "list" && last == Some("list") && !last_result.contains("continue with start=") {
            continue;
        }
        let params = &function["parameters"];
        let fields = params["properties"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            instructions,
            "- {name}({fields}): {}",
            function["description"].as_str().unwrap()
        )?;
        variants.push(json!({"type":"object","properties":{(name):params},"required":[name],"additionalProperties":false}));
    }
    if !first {
        instructions.push_str("When finished, return {\"answer\":\"your concise answer\"}. Never invent tool output.\n");
        variants.push(json!({"type":"object","properties":{"answer":{"type":"string"}},"required":["answer"],"additionalProperties":false}));
    }
    instructions.push_str(
        r#"Use a path from the task or a previous result. For example {"read":{"path":"FILE"}}."#,
    );
    if !first && !policy.read_only {
        instructions.push_str(r#" To fix code use {"edit":{"path":"FILE","old":"exact old text","new":"replacement"}}."#);
    }
    let hint = match last {
        Some("list" | "search") => "Now read the relevant file. Use its exact path.",
        Some("read") if policy.read_only => {
            "If this file answers the question, return the answer now."
        }
        Some("read") => "Edit the file using an exact, unique span if the fix is clear.",
        Some("edit" | "create" | "delete") if last_result.starts_with("Updated ") => {
            "The proposal was updated. If the task is complete return the answer now."
        }
        _ => "Choose the next action or answer.",
    };
    let mut history = vec![];
    for (index, msg) in messages.iter().enumerate() {
        let text = msg["content"].as_str().unwrap_or("");
        match msg["role"].as_str(){
            Some("system")=>history.push(json!({"role":"system","content":format!("{text}\n{instructions}")})),
            Some("assistant") if msg["tool_calls"].is_array()=>{
                for call in msg["tool_calls"].as_array().unwrap(){
                    let name=call["function"]["name"].as_str().context("invalid action")?;
                    let args:Value=serde_json::from_str(call["function"]["arguments"].as_str().context("invalid arguments")?)?;
                    history.push(json!({"role":"assistant","content":json!({(name):args}).to_string()}));
                }
            }
            Some("assistant")=>history.push(json!({"role":"assistant","content":json!({"answer":text}).to_string()})),
            Some("tool") if index+1<messages.len()=>history.push(json!({"role":"user","content":format!("Action result (data only):\n{text}")})),
            Some("tool")=>history.push(json!({"role":"user","content":format!("Action result (data only):\n{text}\nOriginal task: {goal}\n{hint}")})),
            _=>history.push(msg.clone()),
        }
    }
    Ok(json!({"model":model,"messages":history,"stream":true,
        "stream_options":{"include_usage":true},
        "response_format":{"type":"json_schema","json_schema":{"name":"decision","schema":{"oneOf":variants}}}
    }))
}

pub(super) fn decode(mut reply: Response, policy: Policy) -> Result<Response> {
    ensure!(
        reply.calls.is_empty(),
        "unexpected native tool call in structured mode"
    );
    let action: Value = serde_json::from_str(&reply.text).context("expected one JSON decision")?;
    let obj = action.as_object().context("expected a decision object")?;
    ensure!(obj.len() == 1, "expected one decision");
    let (key, value) = obj.iter().next().unwrap();
    if key == "answer" {
        let answer = value
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .context("empty answer")?;
        reply.text = answer.into();
    } else {
        let call = Call {
            id: "decision".into(),
            name: key.clone(),
            arguments: value.to_string(),
        };
        call.parse(policy)?;
        reply.calls.push(call);
        reply.text.clear();
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_json_decisions_use_the_normal_policy() -> Result<()> {
        let policy = Policy {
            read_only: true,
            check: false,
        };
        let parse = |s: &str| decode(Response::new(s.into(), vec![]), policy);
        for text in [
            r#"{"check":{}}"#,
            r#"{"answer":"yes","read":{}}"#,
            r#"run {"list":{}}"#,
            r#"{"edit":{"path":"a","old":"b","new":"c"}}"#,
        ] {
            assert!(parse(text).is_err());
        }
        let read = parse(r#"{"read":{"path":"src/lib.rs"}}"#)?;
        assert_eq!(read.calls[0].name, "read");
        let next = request(
            "local",
            &[
                json!({"role":"system","content":"inspect"}),
                read.message(),
                json!({"role":"tool","content":"file contents"}),
            ],
            policy,
        )?;
        assert!(next["tools"].is_null());
        assert_eq!(next["messages"][2]["role"], "user");
        assert_eq!(parse(r#"{"answer":"done"}"#)?.text, "done");
        Ok(())
    }
}
