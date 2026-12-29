use super::{Call, Response, Transient, Usage};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
pub(super) struct Decoder {
    visible: Visible,
    line: Vec<u8>,
    event: Vec<u8>,
    response: Response,
    calls: BTreeMap<u64, Call>,
    reason: Option<String>,
    pub done: bool,
}

// Some local completions put a leading thinking block (or just its
// closing tag) in content, even when separate reasoning is requested.
// Withhold ambiguous prefixes across chunks. Never parse tags inside prose.
#[derive(Default)]
enum Visible {
    #[default]
    Start,
    Prefix(String),
    Hidden(String),
    Body,
}

impl Visible {
    fn push(&mut self, text: &str, done: bool, mut emit: impl FnMut(&str)) {
        const OPEN: &str = "<think>";
        const CLOSE: &str = "</think>";
        match self {
            Self::Body => emit(text),
            Self::Start | Self::Prefix(_) => {
                let mut value = match std::mem::take(self) {
                    Self::Prefix(s) => s,
                    _ => String::new(),
                };
                value.push_str(text);
                let head = value.trim_start();
                if let Some(body) = head.strip_prefix(OPEN) {
                    *self = Self::Hidden(String::new());
                    self.push(body, done, emit);
                } else if let Some(body) = head.strip_prefix(CLOSE) {
                    *self = Self::Body;
                    emit(body);
                } else if !done
                    && value.len() < 128
                    && (OPEN.starts_with(head) || CLOSE.starts_with(head))
                {
                    *self = Self::Prefix(value);
                } else {
                    *self = Self::Body;
                    emit(&value);
                }
            }
            Self::Hidden(tail) => {
                tail.push_str(text);
                if let Some((_, body)) = tail.split_once(CLOSE) {
                    emit(body);
                    *self = Self::Body;
                } else {
                    // Keep at most the suffix that could start a closing tag.
                    if let Some(i) = tail.rfind('<').filter(|i| CLOSE.starts_with(&tail[*i..])) {
                        tail.drain(..i);
                    } else {
                        tail.clear();
                    }
                }
            }
        }
    }
}

impl Decoder {
    pub fn push(&mut self, chunk: &[u8], delta: &mut dyn FnMut(&str)) -> Result<()> {
        for part in chunk.split_inclusive(|&b| b == b'\n') {
            self.line.extend_from_slice(part);
            if !part.ends_with(b"\n") {
                continue;
            }
            self.line.pop();
            if self.line.last() == Some(&b'\r') {
                self.line.pop();
            }
            if self.line.is_empty() && !self.event.is_empty() {
                self.event.pop();
                let data = std::mem::take(&mut self.event);
                if data == b"[DONE]" {
                    self.done = true;
                    break;
                }
                self.json(&data, delta)?;
            } else if let Some(data) = self.line.strip_prefix(b"data:") {
                self.event
                    .extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
                self.event.push(b'\n');
            }
            self.line.clear();
        }
        Ok(())
    }

    pub fn json(&mut self, bytes: &[u8], delta: &mut dyn FnMut(&str)) -> Result<()> {
        let frame: Value = serde_json::from_slice(bytes).context("invalid model frame")?;
        ensure!(frame["error"].is_null(), "model reported a stream error");
        let usage = &frame["usage"];
        if usage.is_object() {
            self.response.usage = Some(Usage {
                prompt_tokens: usage["prompt_tokens"].as_u64().unwrap_or(0),
                completion_tokens: usage["completion_tokens"].as_u64().unwrap_or(0),
                cached_tokens: usage["prompt_tokens_details"]["cached_tokens"]
                    .as_u64()
                    .or_else(|| usage["prompt_cache_hit_tokens"].as_u64())
                    .unwrap_or(0),
            });
        }
        let choices = frame["choices"].as_array().context("missing choices")?;
        if choices.is_empty() {
            return Ok(());
        }
        ensure!(
            choices.len() == 1 && self.reason.is_none(),
            "unexpected model choice"
        );
        let choice = &choices[0];
        let piece = choice
            .get("delta")
            .or_else(|| choice.get("message"))
            .context("missing message")?;
        let finished = choice["finish_reason"].is_string();
        self.visible.push(
            piece["content"].as_str().unwrap_or_default(),
            finished,
            |text| {
                if !text.is_empty() {
                    self.response.text.push_str(text);
                    delta(text);
                }
            },
        );
        if let Some(data) = piece["reasoning_content"].as_str() {
            self.response.continuation.push_str(data);
        }
        if let Some(items) = piece["tool_calls"].as_array() {
            for (i, item) in items.iter().enumerate() {
                let index = item["index"].as_u64().unwrap_or(i as u64);
                ensure!(index < 16, "too many tool calls in one step");
                let call = self.calls.entry(index).or_insert_with(|| Call {
                    id: String::new(),
                    name: String::new(),
                    arguments: String::new(),
                });
                if let Some(id) = item["id"].as_str().filter(|id| !id.is_empty()) {
                    ensure!(call.id.is_empty() || call.id == id, "tool call id changed");
                    call.id = id.into();
                }
                let f = &item["function"];
                if let Some(name) = f["name"].as_str() {
                    call.name.push_str(name);
                }
                if let Some(args) = f["arguments"].as_str() {
                    call.arguments.push_str(args);
                }
            }
        }
        self.reason = choice["finish_reason"].as_str().map(str::to_owned);
        Ok(())
    }

    pub fn finish(mut self, stream: bool) -> Result<Response> {
        if stream && !self.done {
            return Err(Transient("model stream ended before [DONE]".into()).into());
        }
        match self.reason.as_deref() {
            Some("stop") if self.calls.is_empty() => ensure!(
                !self.response.text.trim().is_empty(),
                "empty model response"
            ),
            Some("tool_calls" | "stop") if !self.calls.is_empty() => {}
            Some("length") => bail!("model output truncated; discarded all calls"),
            _ => bail!("model did not complete the response"),
        }
        ensure!(
            !matches!(self.visible, Visible::Hidden(_)),
            "unfinished thinking block; discarded all calls"
        );
        let mut ids = HashSet::new();
        for (i, (index, call)) in self.calls.into_iter().enumerate() {
            ensure!(
                index == i as u64
                    && !call.name.is_empty()
                    && !call.id.is_empty()
                    && ids.insert(call.id.clone()),
                "incomplete or duplicate tool call"
            );
            let args: Value = serde_json::from_str(&call.arguments)
                .context("incomplete tool arguments; no calls executed")?;
            ensure!(args.is_object(), "tool arguments must be an object");
            self.response.calls.push(call);
        }
        Ok(self.response)
    }
}
