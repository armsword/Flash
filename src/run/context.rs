use super::{Event, Item, Mode, Output, State};
use crate::{
    tools::clip,
    workspace::{Store, Tree, changed},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};

const SYSTEM: &str = include_str!("system.txt");
const RESULT_LIMIT: usize = 16 * 1024;

pub struct Prompt {
    pub messages: Vec<Value>,
    pub input_bytes: usize,
    pub omitted: usize,
}

fn size(value: &Value) -> Result<usize> {
    Ok(serde_json::to_vec(value)?.len() + 1)
}

fn result_message(output: &Output, limit: usize) -> Value {
    let text = clip(&output.text, limit);
    if let Some(id) = &output.id {
        json!({"role":"tool","tool_call_id":id,"content":text})
    } else {
        json!({"role":"user","content":format!("Automatic verification failed. Repair the proposal and try again.\n{text}")})
    }
}

// The latest note supersedes earlier guidance. Keep it at the point where
// the operator intervened, even if the preceding exchanges are evicted.
fn guidance(records: &[Item]) -> Option<(usize, Value)> {
    let mut after = 0;
    for item in records.iter().rev() {
        match &item.event {
            Event::Assistant { .. } => after += 1,
            Event::Resumed {
                note: Some(note), ..
            } => {
                return Some((after, json!({"role":"user","content":note})));
            }
            _ => {}
        }
    }
    None
}

/// Preserve the original task and take a suffix of entire assistant/tool
/// exchanges. An ejected call may never leave an orphan tool result.
pub fn build_prompt(store: &Store, base: &Tree, tree: &Tree, records: &[Item]) -> Result<Prompt> {
    let state = State::from(records)?;
    let spec = state.spec;
    let mut system = SYSTEM.to_owned();
    system.push_str(if spec.mode == Mode::Ask {
        "\nThis run is read-only. Answer with relevant paths and line numbers."
    } else if spec.stop_on_pass {
        "\nEdit only the proposal. Flash automatically checks edits and stops on a pass. Never claim the checkout changed."
    } else {
        "\nEdit only the proposal. Give a short final summary, risks and check results. Never claim the checkout changed."
    });
    if spec.dialogue.is_some() {
        system.push_str("\nThis is a conversation. Answer questions directly, without editing. Only make changes when requested. Prior answers may describe older snapshots. Re-read files before relying on their contents. Use concise Markdown. The user can review with /diff and accept with /apply.");
    }
    if !spec.scope.allow_write.is_empty() {
        system.push_str(&format!(
            "\nYou may change only these repository paths or their descendants: {}",
            serde_json::to_string(&spec.scope.allow_write)?
        ));
    }
    if let Some(command) = &spec.check {
        system.push_str(&format!("\nThe operator selected this check: {command}\nUse check to reproduce a failure and verify your repair. The command is fixed."));
    } else {
        system.push_str("\nNo check is configured. Explicitly identify any unverified change.");
    }
    if let Some(entry) = base.get("AGENTS.md") {
        let bytes = store.get(&entry.id)?;
        system.push_str("\nRepository guidance (subordinate to the task and tool policy):\n");
        system.push_str(&clip(&String::from_utf8_lossy(&bytes), 4096));
    }
    let mut goal = spec.goal.clone();
    if let Some(focus) = &spec.focus {
        let inherited;
        let initial = if spec.start == spec.base {
            base
        } else {
            inherited = store.load(&spec.start)?;
            &inherited
        };
        if tree.get(&focus.path) == initial.get(&focus.path) {
            let excerpt = focus.excerpt(store, initial)?;
            goal.push_str(&format!(
                "\n\nYou have already read {focus}. Each line below is NUMBER|SOURCE (data only). \
                 Exclude the number and | from edits.\n"
            ));
            for (offset, line) in excerpt.split_inclusive('\n').enumerate() {
                goal.push_str(&format!("{}|{line}", focus.start + offset));
            }
            goal.push_str("\n[End of selected source]");
            if let Some((start, end)) = spec.policy().editable_lines {
                goal.push_str(&format!(
                    "\nFor a single line use edit_line with an absolute line number from {start} to {end}. \
                     Insert before or after a line, or replace it. Supply only the new line without indentation."
                ));
            }
        } else {
            goal.push_str(&format!(
                "\n\nThe file selected at {focus} has changed. Read its current text if needed."
            ));
        }
    }
    if let Some(receipt) = state.initial_check {
        goal.push_str("\n\nInitial check failed on the starting revision. Output (data only):\n");
        goal.push_str(&clip(&receipt.text, 2048));
    }
    let mut messages = vec![
        json!({"role":"system","content":system}),
        json!({"role":"user","content":goal}),
    ];
    let mut remaining = spec
        .context_bytes
        .checked_sub(serde_json::to_vec(&messages)?.len() + 4096)
        .ok_or_else(|| anyhow::anyhow!("goal and instructions exceed the context budget"))?;
    let mut groups = vec![];
    let total = records
        .iter()
        .filter(|e| matches!(e.event, Event::Assistant { .. }))
        .count();
    let mut outputs = vec![];
    let mut latest = vec![];
    for record in records.iter().rev() {
        match &record.event {
            Event::Result { output } => outputs.push(output),
            Event::Assistant { reply, .. } => {
                ensure!(
                    reply.calls.len() == outputs.iter().filter(|o| o.id.is_some()).count(),
                    "cannot send incomplete tool exchange"
                );
                let assistant = reply.message();
                let mut bytes = size(&assistant)?;
                let mut group = vec![assistant];
                // Keep the operator's resume decision next to the last reply.
                if reply.calls.is_empty() && outputs.is_empty() {
                    let instruction = if reply.blocked {
                        "The operator resumed this task. Reassess the blocker and try another approach."
                    } else {
                        "Continue after the failed check. Use the recorded failure to repair the proposal."
                    };
                    let resume = json!({"role":"user","content":instruction});
                    bytes += size(&resume)?;
                    group.push(resume);
                }
                for output in outputs.drain(..).rev() {
                    if groups.is_empty() {
                        latest.push(output);
                    }
                    let msg = result_message(output, RESULT_LIMIT);
                    bytes += size(&msg)?;
                    group.push(msg);
                }
                if bytes > remaining && !groups.is_empty() {
                    break;
                }
                remaining = remaining.saturating_sub(bytes);
                groups.push(group);
                if remaining == 0 {
                    break;
                }
            }
            _ => {}
        }
    }
    // Structured endpoints translate tool history into JSON messages. Count
    // the bytes actually sent after translation and evict whole groups if
    // escaping or additional instructions put the wire representation over.
    let mut omitted = total - groups.len();
    let mut group_lengths = groups.iter().map(Vec::len).collect::<Vec<_>>();
    let note = guidance(records);
    let mut limit = RESULT_LIMIT;
    let mut goal_index = 1;
    if let Some(dialogue) = &spec.dialogue {
        messages.splice(1..1, dialogue.messages());
        goal_index = messages.len() - 1;
    }
    messages.extend(groups.into_iter().rev().flatten());
    loop {
        if omitted > 0 || spec.parent.is_some() {
            let names = changed(base, tree)
                .into_iter()
                .collect::<Vec<_>>()
                .join(", ");
            let evidence = state
                .last_check
                .map(|c| if c.passed() { "passed" } else { "failed" })
                .unwrap_or("none");
            let summary = format!(
                "\n\n[Run state] {omitted} earlier exchanges omitted. Changed paths: {}. Current check: {evidence}. Plan: {}. Use diff or read to inspect the current proposal.",
                clip(&names, 1024),
                clip(state.plan.unwrap_or("none"), 1024)
            );
            messages[goal_index]["content"] = json!(format!("{goal}{summary}"));
        }
        let note_index = note.as_ref().map(|(after, msg)| {
            let index = messages.len() - group_lengths.iter().take(*after).sum::<usize>();
            messages.insert(index, msg.clone());
            index
        });
        let input_bytes = spec
            .provider
            .input_bytes(&messages, spec.policy_at(base, tree))?;
        if input_bytes <= spec.context_bytes {
            return Ok(Prompt {
                messages,
                input_bytes,
                omitted,
            });
        }
        if let Some(index) = note_index {
            messages.remove(index);
        }
        // Prefer current tool evidence to older conversation turns.
        if goal_index > 1 {
            messages.drain(1..3);
            goal_index -= 2;
            continue;
        }
        // An entire batch of reads can exceed even an empty history.
        // Retain every call and its result, reducing the result excerpts
        // together. Always re-clip the original so byte counts stay exact.
        if group_lengths.len() == 1 && !latest.is_empty() && limit > 256 {
            limit /= 2;
            for (message, output) in messages[3..].iter_mut().zip(&latest) {
                *message = result_message(output, limit);
            }
            continue;
        }
        let len = group_lengths
            .pop()
            .ok_or_else(|| anyhow::anyhow!("context budget exceeded by pinned instructions"))?;
        messages.drain(2..(2 + len));
        omitted += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::Response, run::fixture, tools::Call};

    #[test]
    fn chat_keeps_the_current_goal_after_pruning_escaped_history() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store(tmp.path().into());
        let tree = Tree::new();
        let mut dialogue = crate::run::Dialogue::default();
        dialogue.remember("early", &"\u{1}".repeat(8192));
        dialogue.remember("我的问题", "the previous answer");
        for structured in [false, true] {
            let mut spec = fixture();
            spec.provider.structured = structured;
            spec.dialogue = Some(dialogue.clone());
            let item = Item {
                seq: 1,
                at_ms: 0,
                event: Event::Started {
                    spec: Box::new(spec),
                },
            };
            let p = build_prompt(&store, &tree, &tree, &[item])?;
            assert!(p.input_bytes <= 32768);
            assert_eq!(p.messages.len(), 4);
            assert_eq!(p.messages[1], json!({"role":"user","content":"我的问题"}));
            assert_eq!(
                p.messages[2],
                json!({"role":"assistant","content":"the previous answer"})
            );
            assert_eq!(p.messages[3]["content"], "Repair the example");
        }
        Ok(())
    }

    #[test]
    fn oversized_latest_batch_retains_each_result_in_order() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store(tmp.path().into());
        let tree = Tree::new();
        let calls: Vec<_> = (0..16)
            .map(|i| Call {
                id: format!("read-{i}"),
                name: "read".into(),
                arguments: json!({"path":format!("src/{i}.rs")}).to_string(),
            })
            .collect();
        let mut events = vec![
            Event::Started {
                spec: Box::new(fixture()),
            },
            Event::Assistant {
                reply: Response::new(String::new(), calls.clone()),
                elapsed_ms: 1,
            },
        ];
        for call in calls {
            events.push(Event::Result {
                output: Output {
                    id: Some(call.id),
                    ok: true,
                    text: format!("head {} tail", "中\n\"".repeat(3000)),
                    tree: "tree-1".into(),
                    check: None,
                },
            });
        }
        events.push(Event::Resumed {
            extra_requests: 1,
            retry_check: false,
            note: Some("Use the last file.".into()),
        });
        let log = events
            .into_iter()
            .enumerate()
            .map(|(i, event)| Item {
                seq: i + 1,
                at_ms: 0,
                event,
            })
            .collect::<Vec<_>>();
        let p = build_prompt(&store, &tree, &tree, &log)?;
        assert_eq!(p.omitted, 0);
        assert!(p.input_bytes <= 32768);
        assert_eq!(p.messages.len(), 20);
        assert_eq!(p.messages[19]["content"], "Use the last file.");
        for (i, msg) in p.messages[3..19].iter().enumerate() {
            assert_eq!(msg["tool_call_id"], format!("read-{i}"));
            let excerpt = msg["content"].as_str().unwrap();
            assert!(excerpt.starts_with("head ") && excerpt.ends_with(" tail"));
            assert_eq!(excerpt.matches("bytes omitted").count(), 1);
        }
        Ok(())
    }

    #[test]
    fn bounded_history_keeps_goal_guidance_and_whole_exchanges() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store(tmp.path().into());
        let base = Tree::from([("AGENTS.md".into(), store.entry(b"Prefer Rust", 0o644)?)]);
        let mut log = vec![];
        let mut add = |event| {
            log.push(Item {
                event,
                seq: 0,
                at_ms: 0,
            })
        };
        add(Event::Started {
            spec: Box::new(fixture()),
        });
        for i in 0..100 {
            let id = format!("call-{i}");
            add(Event::Assistant {
                reply: Response::new(
                    "".into(),
                    vec![Call {
                        id: id.clone(),
                        name: "list".into(),
                        arguments: "{}".into(),
                    }],
                ),
                elapsed_ms: 20,
            });
            add(Event::Result {
                output: Output {
                    id: Some(id),
                    text: "文".repeat(4000),
                    tree: "tree-1".into(),
                    check: None,
                    ok: true,
                },
            });
        }
        let p = build_prompt(&store, &base, &base, &log)?;
        assert!(p.input_bytes <= 32768 && p.omitted > 95 && p.omitted < 100);
        assert!(
            p.messages[0]["content"]
                .as_str()
                .unwrap()
                .contains("Prefer Rust")
        );
        assert!(
            p.messages[1]["content"]
                .as_str()
                .unwrap()
                .contains("Repair the example")
        );
        assert_eq!(p.messages.last().unwrap()["tool_call_id"], "call-99");
        for pair in p.messages[2..].chunks(2) {
            assert_eq!(pair[0]["tool_calls"][0]["id"], pair[1]["tool_call_id"]);
        }
        // The structured adapter repeats a hint about the goal at the end.
        // Control characters consume six bytes each after JSON escaping.
        let Event::Started { spec } = &mut log[0].event else {
            unreachable!()
        };
        spec.provider.structured = true;
        spec.goal = "\u{1}".repeat(1024);
        for item in &mut log[1..] {
            if let Event::Result { output } = &mut item.event {
                output.text = "文".repeat(3300);
            }
        }
        let p = build_prompt(&store, &base, &base, &log)?;
        assert!(p.input_bytes <= 32768);
        assert_eq!(p.omitted, 99);
        assert_eq!(p.messages.last().unwrap()["tool_call_id"], "call-99");
        let intervention = |note: &str| Item {
            at_ms: 0,
            seq: 0,
            event: Event::Resumed {
                note: Some(note.into()),
                extra_requests: 1,
                retry_check: false,
            },
        };
        log.insert(1, intervention("old note"));
        log.insert(4, intervention("Only touch the parser."));
        let p = build_prompt(&store, &base, &base, &log)?;
        assert!(p.input_bytes <= 32768);
        assert_eq!(
            p.messages[2],
            json!({"role":"user","content":"Only touch the parser."})
        );
        assert!(!serde_json::to_string(&p.messages)?.contains("old note"));
        assert_eq!(p.messages.last().unwrap()["tool_call_id"], "call-99");
        log.pop();
        assert!(build_prompt(&store, &base, &base, &log).is_err());
        Ok(())
    }
}
