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
    let first = !policy.focused && !messages.iter().any(|m| m["role"] == "tool");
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
        .take_while(|m| !m["tool_calls"].is_array())
        .filter(|m| m["role"] == "user")
        .last()
        .and_then(|m| m["content"].as_str())
        .unwrap_or_default();
    let goal = crate::tools::clip(goal, 1024);
    let mut tools = definitions(policy);
    tools.sort_by_key(|entry| match entry["function"]["name"].as_str() {
        Some("edit_line") => 0,
        Some("read") => 1,
        Some("edit") => 2,
        _ => 3,
    });
    for entry in tools {
        let function = &entry["function"];
        let name = function["name"].as_str().unwrap();
        if first && !matches!(name, "read" | "search" | "list") {
            continue;
        }
        // A plan update should be followed by work on that plan.
        if name == "plan" && last == Some("plan") {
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
        let key = if policy.stop_on_pass {
            instructions.push_str("Make the repair with an edit. A passing check stops the run automatically. If no safe edit is possible, return {\"blocked\":\"specific obstacle\"}.\n");
            "blocked"
        } else {
            instructions.push_str("When finished, return {\"answer\":\"your concise answer\"}. Never invent tool output.\n");
            "answer"
        };
        variants.push(json!({"type":"object","properties":{(key):{"type":"string"}},"required":[key],"additionalProperties":false}));
    }
    instructions.push_str(
        r#"Use a path from the task or a previous result. For example {"read":{"path":"FILE"}}."#,
    );
    if let Some((start, end)) = policy.editable_lines {
        writeln!(
            instructions,
            r#"For a one-line change in the selected lines {start}..{end}, prefer {{"edit_line":{{"line":{start},"action":"replace","text":"NEW CODE"}}}}. Use "before" or "after" to insert beside a line."#
        )?;
    } else if !first && !policy.read_only {
        instructions.push_str(r#" To fix code use {"edit":{"path":"FILE","old":"exact old text","new":"replacement"}}."#);
    }
    let hint = match last {
        Some("plan") => "Take the next concrete action in your plan.",
        Some("list" | "search") => "Now read the relevant file. Use its exact path.",
        Some("read") if policy.read_only => {
            "If this file answers the question, return the answer now."
        }
        Some("read") if policy.stop_on_pass => {
            "Apply your change now using edit. Copy the old text exactly and supply the replacement."
        }
        Some("read") => "Edit the file using an exact, unique span if the fix is clear.",
        _ if policy.stop_on_pass => "Choose the next action to repair the proposal.",
        Some("edit" | "create" | "delete") if last_result.starts_with("Updated ") => {
            "The proposal was updated. If the task is complete return the answer now."
        }
        _ => "Choose the next action or answer.",
    };
    let mut history = vec![];
    for (index, msg) in messages.iter().enumerate() {
        let text = msg["content"].as_str().unwrap_or("");
        match msg["role"].as_str() {
            Some("system") => {
                let content = format!("{text}\n{instructions}");
                history.push(json!({"role":"system","content":content}));
            }
            Some("assistant") if msg["tool_calls"].is_array() => {
                for call in msg["tool_calls"].as_array().unwrap() {
                    let function = &call["function"];
                    let name = function["name"].as_str().context("invalid action")?;
                    let args = function["arguments"]
                        .as_str()
                        .context("invalid arguments")?;
                    let args: Value = serde_json::from_str(args)?;
                    let decision = json!({(name):args}).to_string();
                    history.push(json!({"role":"assistant","content":decision}));
                }
            }
            Some("assistant") => {
                let key = if policy.stop_on_pass {
                    "blocked"
                } else {
                    "answer"
                };
                let decision = json!({(key):text}).to_string();
                history.push(json!({"role":"assistant","content":decision}));
            }
            Some("tool") => {
                let mut content = format!("Action result (data only):\n{text}");
                if index + 1 == messages.len() {
                    write!(content, "\nOriginal task: {goal}\n{hint}")?;
                }
                history.push(json!({"role":"user","content":content}));
            }
            _ => history.push(msg.clone()),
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
    if matches!(key.as_str(), "answer" | "blocked") {
        ensure!(
            (key == "blocked") == policy.stop_on_pass,
            "unexpected terminal decision"
        );
        reply.blocked = key == "blocked";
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
    fn a_plan_requires_progress_before_another_update() -> Result<()> {
        let policy = Policy {
            focused: false,
            editable_lines: None,
            read_only: false,
            check: true,
            stop_on_pass: true,
        };
        let mut messages = vec![json!({"role":"system","content":"inspect"})];
        for (action, expect_plan) in [
            (r#"{"plan":{"steps":["repair"],"completed":0}}"#, false),
            (r#"{"read":{"path":"src/lib.rs"}}"#, true),
        ] {
            messages.push(decode(Response::new(action.into(), vec![]), policy)?.message());
            messages.push(json!({"role":"tool","content":"result"}));
            let body = request("local", &messages, policy)?;
            let variants = &body["response_format"]["json_schema"]["schema"]["oneOf"];
            let found = variants
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["properties"]["plan"].is_object());
            assert_eq!(found, expect_plan);
        }
        Ok(())
    }

    #[test]
    fn explicit_json_decisions_use_the_normal_policy() -> Result<()> {
        let policy = Policy {
            focused: false,
            editable_lines: None,
            read_only: true,
            stop_on_pass: false,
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
                json!({"role":"user","content":"old question"}),
                json!({"role":"assistant","content":"earlier reply"}),
                json!({"role":"user","content":"current question"}),
                read.message(),
                json!({"role":"tool","content":"file contents"}),
            ],
            policy,
        )?;
        assert!(next["tools"].is_null());
        assert_eq!(next["messages"][5]["role"], "user");
        assert!(
            next["messages"][5]["content"]
                .as_str()
                .unwrap()
                .contains("Original task: current question")
        );
        assert_eq!(parse(r#"{"answer":"done"}"#)?.text, "done");
        Ok(())
    }
}
