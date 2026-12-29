//! The state machine is a projection of immutable records. The driver and
//! read-only clients use the same rules for pending work and verification.
mod context;
mod dialogue;
mod driver;
use crate::{
    check::Check,
    journal::{Journal, Record},
    model::{Config, Response, Usage},
    tools::{Call, Focus, Policy},
    workspace::{Scope, Tree},
};
use anyhow::{Context, Result, ensure};
pub use context::{Prompt, build_prompt};
pub use dialogue::Dialogue;
pub use driver::{Driver, Observer};
use serde::{Deserialize, Serialize};

pub type Log = Journal<Event>;
pub type Item = Record<Event>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Ask,
    Verify,
    Propose,
    Demo,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Parent {
    pub id: String,
    pub seq: usize,
    /// Only the patch came from this parent. Other files came from a
    /// fresh capture of the checkout at verification time.
    #[serde(default)]
    pub recaptured: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Spec {
    pub goal: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialogue: Option<Dialogue>,
    pub mode: Mode,
    pub provider: Config,
    pub base: String,
    pub start: String,
    pub skipped: usize,
    #[serde(default)]
    pub scope: Scope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<Focus>,
    pub parent: Option<Parent>,
    pub check: Option<String>,
    pub check_secs: u64,
    #[serde(default)]
    pub stop_on_pass: bool,
    #[serde(default)]
    pub check_first: bool,
    pub max_requests: usize,
    pub context_bytes: usize,
}

impl Spec {
    pub fn policy(&self) -> Policy {
        Policy {
            focused: self.focus.is_some(),
            editable_lines: self
                .focus
                .as_ref()
                .filter(|f| {
                    self.mode == Mode::Propose
                        && self.base == self.start
                        && self.scope.writable(&f.path)
                })
                .map(|f| (f.start, f.end)),
            read_only: self.mode == Mode::Ask,
            stop_on_pass: self.stop_on_pass,
            check: self.check.is_some(),
        }
    }

    pub(super) fn policy_at(&self, base: &Tree, tree: &Tree) -> Policy {
        let mut policy = self.policy();
        if let Some(focus) = &self.focus
            && base.get(&focus.path) != tree.get(&focus.path)
        {
            policy.editable_lines = None;
        }
        policy
    }

    pub fn validate(&self) -> Result<()> {
        self.scope.validate()?;
        if let Some(focus) = &self.focus {
            focus.validate()?;
            ensure!(
                matches!(self.mode, Mode::Ask | Mode::Propose)
                    && (self.dialogue.is_some()
                        || (self.parent.is_none() && self.start == self.base)),
                "only a new task can select source"
            );
            ensure!(!self.scope.excludes(&focus.path), "focus path is excluded");
        }
        ensure!(
            !self.goal.trim().is_empty() && self.goal.len() <= 16_384,
            "goal must be 1..16384 bytes"
        );
        ensure!(
            (1..=500).contains(&self.max_requests),
            "request budget must be 1..500"
        );
        ensure!(
            (1..=3600).contains(&self.check_secs),
            "check timeout must be 1..3600 seconds"
        );
        ensure!(
            (32_768..=2_097_152).contains(&self.context_bytes),
            "context must be 32..2048 KiB"
        );
        if let Some(command) = &self.check {
            ensure!(
                self.mode != Mode::Ask && !command.trim().is_empty() && command.len() <= 4096,
                "invalid check"
            );
        }
        ensure!(
            !self.stop_on_pass || (self.mode == Mode::Propose && self.check.is_some()),
            "stop-on-pass needs a coding task with a check"
        );
        ensure!(
            !self.check_first || (self.mode == Mode::Propose && self.check.is_some()),
            "check-first needs a coding task with a check"
        );
        if self.mode == Mode::Verify {
            ensure!(self.check.is_some(), "verification needs a check command");
        }
        if self.mode != Mode::Demo {
            self.provider.endpoint()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Output {
    // None is an automatic check after a final answer.
    pub id: Option<String>,
    pub ok: bool,
    pub text: String,
    pub tree: String,
    pub check: Option<Check>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Apply,
    Undo,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Started {
        spec: Box<Spec>,
    },
    Request {
        input_bytes: usize,
        omitted: usize,
    },
    RequestFailed {
        message: String,
        transient: bool,
    },
    Assistant {
        reply: Response,
        elapsed_ms: u64,
    },
    CheckStarted {
        tree: String,
    },
    Result {
        output: Output,
    },
    Paused {
        reason: String,
    },
    Resumed {
        extra_requests: usize,
        retry_check: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    Done,
    Publishing {
        direction: Direction,
    },
    Published {
        direction: Direction,
    },
}

pub enum Action<'a> {
    Request,
    Tool(&'a Call),
    Verify,
    Finish,
    Pause(&'a str),
}

pub struct State<'a> {
    pub spec: &'a Spec,
    pub tree: &'a str,
    pub requests: usize,
    pub budget: usize,
    pub usage: Usage,
    pub reported: usize,
    pub initial_check: Option<&'a Output>,
    pub last_check: Option<&'a Check>,
    pub uncertain: bool,
    pub paused: Option<&'a str>,
    pub done: bool,
    pub publishing: Option<Direction>,
    pub applied: bool,
    pub inspected: bool,
    pub plan: Option<&'a str>,
    pub reply: Option<&'a Response>,
    answered: usize,
}

impl<'a> State<'a> {
    pub fn from(records: &'a [Item]) -> Result<Self> {
        let Some(Item {
            event: Event::Started { spec },
            ..
        }) = records.first()
        else {
            anyhow::bail!("missing run header")
        };
        spec.validate()?;
        let mut state = Self {
            spec,
            tree: &spec.start,
            requests: 0,
            budget: spec.max_requests,
            usage: Usage::default(),
            reported: 0,
            initial_check: None,
            last_check: None,
            uncertain: false,
            paused: None,
            done: false,
            publishing: None,
            applied: false,
            inspected: false,
            plan: None,
            reply: None,
            answered: 0,
        };
        for item in &records[1..] {
            state.observe(&item.event)?;
        }
        Ok(state)
    }

    fn observe(&mut self, event: &'a Event) -> Result<()> {
        match event {
            Event::Started { .. } => anyhow::bail!("duplicate run header"),
            Event::Request { .. } => {
                self.requests += 1;
                self.reply = None;
            }
            Event::RequestFailed { .. } => {}
            Event::Assistant { reply, .. } => {
                self.inspected |= self.spec.focus.is_some();
                self.reply = Some(reply);
                self.answered = 0;
                if let Some(usage) = &reply.usage {
                    self.reported += 1;
                    self.usage.prompt_tokens =
                        self.usage.prompt_tokens.saturating_add(usage.prompt_tokens);
                    self.usage.completion_tokens = self
                        .usage
                        .completion_tokens
                        .saturating_add(usage.completion_tokens);
                    self.usage.cached_tokens =
                        self.usage.cached_tokens.saturating_add(usage.cached_tokens);
                }
            }
            Event::CheckStarted { tree } => {
                ensure!(
                    self.spec.check.is_some() && self.tree == tree,
                    "unexpected check intent"
                );
                self.uncertain = true;
                self.last_check = None;
            }
            Event::Result { output } => {
                if output.tree != self.tree {
                    ensure!(
                        self.spec.mode != Mode::Ask && !self.uncertain,
                        "unexpected edit"
                    );
                    self.last_check = None;
                    self.tree = &output.tree;
                }
                if let Some(check) = &output.check {
                    ensure!(
                        self.uncertain && output.ok == check.passed(),
                        "unexpected check receipt"
                    );
                    if self.spec.check_first && self.requests == 0 {
                        self.initial_check = Some(output);
                    }
                    self.last_check = Some(check);
                    self.uncertain = false;
                }
                if let Some(id) = &output.id {
                    let call = self
                        .reply
                        .and_then(|r| r.calls.get(self.answered))
                        .context("orphan tool result")?;
                    ensure!(call.id == *id, "out-of-order tool result");
                    if output.ok && matches!(call.name.as_str(), "read" | "list" | "search") {
                        self.inspected = true;
                    }
                    if output.ok && call.name == "plan" {
                        self.plan = Some(&output.text);
                    }
                    self.answered += 1;
                } else {
                    ensure!(output.check.is_some(), "orphan automatic result");
                    if !output.ok {
                        self.reply = None;
                    }
                }
            }
            Event::Paused { reason } => self.paused = Some(reason),
            Event::Resumed {
                extra_requests,
                retry_check,
                ..
            } => {
                // After an explicit failed check the model may give up. The
                // operator can resume that proposal without rerunning a check
                // or losing the failed receipt.
                if self.reply.is_some_and(|reply| {
                    reply.blocked
                        || (reply.calls.is_empty()
                            && self.last_check.is_some_and(|check| !check.passed()))
                }) {
                    self.reply = None;
                }
                self.paused = None;
                self.budget += extra_requests;
                if *retry_check {
                    self.uncertain = false;
                }
            }
            Event::Done => {
                ensure!(matches!(self.next(), Action::Finish), "invalid completion");
                self.done = true;
            }
            Event::Publishing { direction } => {
                ensure!(
                    self.done && self.publishing.is_none(),
                    "unexpected publish intent"
                );
                self.publishing = Some(*direction);
            }
            Event::Published { direction } => {
                ensure!(
                    self.publishing == Some(*direction),
                    "unexpected publish receipt"
                );
                self.publishing = None;
                self.applied = *direction == Direction::Apply;
            }
        }
        Ok(())
    }

    pub fn next(&self) -> Action<'a> {
        if self.uncertain {
            return Action::Pause("check outcome unknown; inspect before retrying");
        }
        if self.spec.check_first {
            match self.initial_check {
                None => return Action::Verify,
                Some(output) if output.ok => return Action::Finish,
                _ => {}
            }
        }
        if self.spec.mode == Mode::Verify {
            return match self.last_check {
                Some(check) if check.passed() => Action::Finish,
                Some(_) => {
                    Action::Pause("verification failed; fork to repair, or verify another revision")
                }
                None => Action::Verify,
            };
        }
        if let Some(reply) = self.reply {
            if reply.blocked {
                return Action::Pause(&reply.text);
            }
            if let Some(call) = reply.calls.get(self.answered) {
                return Action::Tool(call);
            }
            // Finish the whole batch before checking its combined edits. A
            // passing check on an inherited tree cannot settle a new task.
            if self.spec.stop_on_pass && self.tree != self.spec.start && self.tree != self.spec.base
            {
                match self.last_check {
                    None => return Action::Verify,
                    Some(check) if check.passed() => return Action::Finish,
                    _ => {}
                }
            }
            if reply.calls.is_empty() {
                return match (self.spec.check.as_ref(), self.last_check) {
                    // Keep ordinary conversation free of automatic shell effects.
                    // The check tool itself still requires operator opt-in.
                    (Some(_), None)
                        if self.spec.dialogue.is_some() && self.tree == self.spec.base =>
                    {
                        Action::Finish
                    }
                    (Some(_), None) => Action::Verify,
                    (_, Some(check)) if !check.passed() => {
                        Action::Pause("the final proposal failed verification")
                    }
                    _ => Action::Finish,
                };
            }
        }
        if self.requests >= self.budget {
            return Action::Pause("model request budget reached");
        }
        Action::Request
    }

    pub fn status(&self) -> &'static str {
        if self.publishing.is_some() {
            return "publishing";
        }
        if self.uncertain {
            return "check_pending";
        }
        if self.applied {
            return "applied";
        }
        if self.done {
            return if self.spec.mode == Mode::Ask {
                if self.inspected {
                    "answered"
                } else {
                    "uninspected"
                }
            } else if self.tree == self.spec.base {
                "no_changes"
            } else if self.last_check.is_some_and(Check::passed) {
                "verified"
            } else {
                "unverified"
            };
        }
        if self.paused.is_some() {
            return "paused";
        }
        "open"
    }
}

#[cfg(test)]
pub(super) fn fixture() -> Spec {
    Spec {
        goal: "Repair the example".into(),
        dialogue: None,
        mode: Mode::Propose,
        provider: Config {
            structured: false,
            reasoning_effort: None,
            max_output_tokens: None,
            request_timeout: crate::model::default_request_timeout(),
            model: "unit".into(),
            base_url: "http://127.0.0.1".into(),
        },
        base: "tree-1".into(),
        start: "tree-1".into(),
        skipped: 0,
        scope: Default::default(),
        focus: None,
        parent: None,
        check: Some("true".into()),
        check_secs: 5,
        stop_on_pass: false,
        check_first: false,
        max_requests: 4,
        context_bytes: 32768,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn push(log: &mut Vec<Item>, event: Event) {
        log.push(Item {
            seq: log.len() + 1,
            at_ms: 0,
            event,
        })
    }
    fn assistant(calls: &[&str]) -> Event {
        let calls = calls
            .iter()
            .map(|name| Call {
                id: name.to_string(),
                name: name.to_string(),
                arguments: "{}".into(),
            })
            .collect();
        Event::Assistant {
            reply: Response::new("done".into(), calls),
            elapsed_ms: 50,
        }
    }

    #[test]
    fn receipts_belong_to_one_revision() -> Result<()> {
        let mut log = vec![];
        push(
            &mut log,
            Event::Started {
                spec: Box::new(fixture()),
            },
        );
        push(&mut log, assistant(&["check", "edit"]));
        push(
            &mut log,
            Event::CheckStarted {
                tree: "tree-1".into(),
            },
        );
        assert!(matches!(State::from(&log)?.next(), Action::Pause(_)));
        push(
            &mut log,
            Event::Result {
                output: Output {
                    id: Some("check".into()),
                    tree: "tree-1".into(),
                    ok: true,
                    text: "passed".into(),
                    check: Some(Check {
                        code: Some(0),
                        timed_out: false,
                        elapsed_ms: 5,
                        output: String::new(),
                        output_bytes: 0,
                    }),
                },
            },
        );
        assert!(matches!(State::from(&log)?.next(),Action::Tool(Call{name,..}) if name=="edit"));
        push(
            &mut log,
            Event::Result {
                output: Output {
                    id: Some("edit".into()),
                    tree: "tree-2".into(),
                    ok: true,
                    text: "changed".into(),
                    check: None,
                },
            },
        );
        assert!(matches!(State::from(&log)?.next(), Action::Request));
        push(&mut log, assistant(&[]));
        assert!(State::from(&log)?.last_check.is_none());
        assert!(matches!(State::from(&log)?.next(), Action::Verify));
        push(&mut log, Event::Done);
        assert!(State::from(&log).is_err());
        Ok(())
    }

    #[test]
    fn a_configured_check_only_auto_runs_on_changed_chat_snapshots() -> Result<()> {
        for (conversation, modified, verify) in [
            (true, false, false),
            (true, true, true),
            (false, false, true),
        ] {
            let mut spec = fixture();
            spec.dialogue = conversation.then(Dialogue::default);
            if modified {
                spec.start = "modified".into();
            }
            let mut log = vec![];
            push(
                &mut log,
                Event::Started {
                    spec: Box::new(spec),
                },
            );
            push(&mut log, assistant(&[]));
            assert_eq!(matches!(State::from(&log)?.next(), Action::Verify), verify);
        }
        Ok(())
    }

    #[test]
    fn no_change_is_explicit_and_budget_survives_restart() -> Result<()> {
        let mut spec = fixture();
        spec.max_requests = 1;
        spec.check = None;
        let mut log = vec![];
        push(
            &mut log,
            Event::Started {
                spec: Box::new(spec),
            },
        );
        push(
            &mut log,
            Event::Request {
                input_bytes: 30,
                omitted: 0,
            },
        );
        assert!(matches!(State::from(&log)?.next(), Action::Pause(_)));
        push(
            &mut log,
            Event::Resumed {
                extra_requests: 1,
                retry_check: false,
                note: None,
            },
        );
        assert!(matches!(State::from(&log)?.next(), Action::Request));
        push(&mut log, assistant(&[]));
        push(&mut log, Event::Done);
        assert_eq!(State::from(&log)?.status(), "no_changes");
        Ok(())
    }
}
