//! Presentation types form an allowlist, shared by JSON, terminal and web
//! clients. Do not forward raw model responses or persisted provider state.
use crate::{
    diff::{self, FileDiff},
    model::Usage,
    project::Project,
    run::{Direction, Event, Item, Mode, Parent, State},
    tools::Call,
};
use anyhow::{Result, ensure};
use serde::Serialize;

#[derive(Serialize)]
pub struct Summary {
    pub id: String,
    pub mode: Mode,
    pub goal: String,
    pub model: String,
    pub status: &'static str,
    pub parent: Option<Parent>,
    pub seq: usize,
    pub started_ms: u64,
    pub updated_ms: u64,
    pub requests: usize,
    pub budget: usize,
    pub usage: Usage,
    pub reported: usize,
    pub tools: usize,
    pub inspected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
    pub skipped: usize,
    pub allow_write: Vec<String>,
    pub check: Option<String>,
    pub initial_passed: Option<bool>,
    pub passed: Option<bool>,
    pub paused: Option<String>,
    pub base: String,
    pub start: String,
    pub tree: String,
    pub answer: Option<String>,
    pub plan: Option<String>,
}

impl Summary {
    pub fn new(id: &str, items: &[Item]) -> Result<Self> {
        let state = State::from(items)?;
        let spec = state.spec;
        Ok(Self {
            id: id.to_owned(),
            mode: spec.mode,
            goal: spec.goal.clone(),
            model: if spec.mode == Mode::Verify {
                "offline".into()
            } else {
                spec.provider.model.clone()
            },
            status: state.status(),
            parent: spec.parent.clone(),
            seq: items.len(),
            started_ms: items[0].at_ms,
            updated_ms: items.last().unwrap().at_ms,
            requests: state.requests,
            budget: state.budget,
            reported: state.reported,
            usage: state.usage,
            inspected: state.inspected,
            focus: spec.focus.as_ref().map(ToString::to_string),
            tools: items
                .iter()
                .filter(|item| matches!(&item.event,Event::Result{output} if output.id.is_some()))
                .count(),
            skipped: spec.skipped,
            allow_write: spec.scope.allow_write.clone(),
            check: spec.check.clone(),
            initial_passed: state.initial_check.map(|receipt| receipt.ok),
            passed: state.last_check.map(|c| c.passed()),
            paused: state.paused.map(str::to_owned),
            base: spec.base.clone(),
            start: spec.start.clone(),
            tree: state.tree.into(),
            answer: state
                .reply
                .filter(|r| state.done && r.calls.is_empty())
                .map(|r| r.text.clone()),
            plan: state.plan.map(str::to_owned),
        })
    }
}

#[derive(Default, Serialize)]
pub struct Step {
    pub seq: usize,
    pub at_ms: u64,
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub ok: Option<bool>,
    pub elapsed_ms: Option<u64>,
    pub tree: Option<String>,
}

pub fn target(call: &Call) -> String {
    let args: serde_json::Value = serde_json::from_str(&call.arguments).unwrap_or_default();
    if call.name == "edit_line"
        && let Some(line) = args["line"].as_u64()
    {
        return format!("line {line}");
    }
    ["path", "query", "prefix"]
        .iter()
        .find_map(|key| args[*key].as_str())
        .unwrap_or_default()
        .to_owned()
}

pub fn steps(items: &[Item]) -> Vec<Step> {
    let mut steps = vec![];
    let mut calls = &[][..];
    let mut command = "";
    for item in items {
        let mut row = Step {
            seq: item.seq,
            at_ms: item.at_ms,
            ..Step::default()
        };
        let (kind, title) = match &item.event {
            Event::Started { spec } => {
                command = spec.check.as_deref().unwrap_or_default();
                row.tree = Some(spec.start.clone());
                if let Some(focus) = &spec.focus {
                    row.detail = format!("Selected source: {focus}\nSnapshot {}", spec.start);
                }
                ("start", spec.goal.clone())
            }
            Event::Request {
                input_bytes,
                omitted,
            } => {
                row.detail = format!("{input_bytes} input bytes · {omitted} exchanges omitted");
                ("request", "Model request".into())
            }
            Event::RequestFailed { message, .. } => {
                row.ok = Some(false);
                ("error", message.clone())
            }
            Event::Assistant { reply, elapsed_ms } => {
                calls = &reply.calls;
                row.elapsed_ms = Some(*elapsed_ms);
                row.detail = reply.text.clone();
                for call in calls {
                    row.detail
                        .push_str(&format!("\n{} {}", call.name, target(call)));
                }
                (
                    "assistant",
                    if reply.blocked {
                        "Blocked".into()
                    } else if calls.is_empty() {
                        "Response".into()
                    } else {
                        format!("{} tool calls", calls.len())
                    },
                )
            }
            Event::CheckStarted { tree } => {
                row.tree = Some(tree.clone());
                ("checking", command.into())
            }
            Event::Result { output } => {
                row.ok = Some(output.ok);
                row.tree = Some(output.tree.clone());
                if let Some(check) = &output.check {
                    row.elapsed_ms = Some(check.elapsed_ms);
                    let exit = if check.timed_out {
                        "Timed out".into()
                    } else if let Some(code) = check.code {
                        format!("Exit {code}")
                    } else {
                        "Terminated by signal".into()
                    };
                    row.detail = format!("{exit} · {} bytes\n{}", check.output_bytes, check.output);
                    ("check", command.into())
                } else {
                    row.detail = output.text.clone();
                    match calls.iter().find(|c| Some(&c.id) == output.id.as_ref()) {
                        Some(call) => (call.name.as_str(), target(call)),
                        None => ("tool", String::new()),
                    }
                }
            }
            Event::Paused { reason } => ("paused", reason.clone()),
            Event::Resumed { note, .. } => {
                if let Some(text) = note {
                    row.detail = text.clone();
                    ("resumed", "Operator guidance".into())
                } else {
                    ("resumed", "Continued run".into())
                }
            }
            Event::Done => ("done", "Run completed".into()),
            Event::Publishing { direction } => ("publishing", format!("{direction:?}")),
            Event::Published { direction } => (
                "published",
                match direction {
                    Direction::Apply => "Applied".into(),
                    Direction::Undo => "Undone".into(),
                },
            ),
        };
        row.kind = kind.to_owned();
        row.title = title;
        steps.push(row);
    }
    steps
}

#[derive(Serialize)]
pub struct Review {
    pub run: Summary,
    pub steps: Vec<Step>,
    pub files: Vec<FileDiff>,
}

#[derive(Serialize)]
pub struct Comparison {
    pub left: Summary,
    pub right: Summary,
    pub same_check_command: bool,
    pub files: Vec<FileDiff>,
}

impl Project {
    pub fn summary(&self, id: &str) -> Result<Summary> {
        Summary::new(id, &self.read(id, None)?)
    }

    pub fn review(&self, id: &str, at: Option<usize>) -> Result<Review> {
        self.compare(id, None, at)
    }

    /// Compare the proposals themselves. Loading both frozen revisions
    /// keeps local work since capture out of the comparison.
    pub fn compare_runs(&self, left: &str, right: &str) -> Result<Comparison> {
        let left = self.summary(left)?;
        let right = self.summary(right)?;
        ensure!(
            left.base == right.base,
            "different starting snapshots; compare proposals with the same base"
        );
        let files = diff::between(
            &self.store,
            &self.store.load(&left.tree)?,
            &self.store.load(&right.tree)?,
        )?;
        Ok(Comparison {
            same_check_command: left.check.is_some() && left.check == right.check,
            left,
            right,
            files,
        })
    }

    /// The optional starting event affects the displayed patch only. Keep
    /// the actual proposal base unchanged for review and publication.
    pub fn compare(&self, id: &str, from: Option<usize>, at: Option<usize>) -> Result<Review> {
        let items = self.read(id, at)?;
        let run = Summary::new(id, &items)?;
        let left = match from {
            Some(seq) => {
                ensure!(
                    (1..=items.len()).contains(&seq),
                    "start event must be in 1..={}",
                    items.len()
                );
                State::from(&items[..seq])?.tree
            }
            None => &run.base,
        };
        let files = diff::between(
            &self.store,
            &self.store.load(left)?,
            &self.store.load(&run.tree)?,
        )?;
        Ok(Review {
            run,
            files,
            steps: steps(&items),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::fixture;
    use serde_json::json;

    #[test]
    fn provider_state_does_not_cross_the_review_boundary() -> Result<()> {
        let reply = serde_json::from_value(
            json!({"text":"summary","calls":[],"continuation":"private-input"}),
        )?;
        let items = [
            Item {
                seq: 1,
                at_ms: 0,
                event: Event::Started {
                    spec: Box::new(fixture()),
                },
            },
            Item {
                seq: 2,
                at_ms: 1,
                event: Event::Assistant {
                    reply,
                    elapsed_ms: 1,
                },
            },
        ];
        let s = serde_json::to_string(&Review {
            run: Summary::new("abc", &items)?,
            steps: steps(&items),
            files: vec![],
        })?;
        assert!(s.contains("summary") && !s.contains("private-input") && !s.contains("127.0.0.1"));
        Ok(())
    }
}
