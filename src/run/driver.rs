use super::{Action, Event, Item, Log, Output, State, build_prompt};
use crate::{
    check,
    model::{Model, Transient},
    tools::{Session, Tool, clip},
    workspace::Store,
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

pub trait Observer {
    /// Deliver the last record of a verified prefix. Live execution and
    /// replay share the association between a call and its durable result.
    fn observe(&mut self, history: &[Item]) {
        let Some(item) = history.last() else { return };
        let call = match &item.event {
            Event::Result { output } => history
                .iter()
                .rev()
                .find_map(|r| match &r.event {
                    Event::Assistant { reply, .. } => Some(&reply.calls),
                    _ => None,
                })
                .and_then(|calls| calls.iter().find(|c| Some(&c.id) == output.id.as_ref())),
            _ => None,
        };
        self.committed(item, call);
    }

    fn committed(&mut self, _: &Item, _: Option<&crate::tools::Call>) {}
    fn delta(&mut self, _: &str) {}
}
impl Observer for () {}

pub struct Driver<'a> {
    pub log: &'a mut Log,
    pub store: &'a Store,
    pub observer: &'a mut dyn Observer,
}

// Reading a file grants edit access only within the same run. Restore that
// capability from successful receipts, never from the model's intentions.
fn observed(log: &Log) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut calls = &[][..];
    for item in log.records() {
        match &item.event {
            Event::Assistant { reply, .. } => calls = &reply.calls,
            Event::Result { output } if output.ok => {
                if let Some(call) = calls
                    .iter()
                    .find(|call| Some(&call.id) == output.id.as_ref())
                    && matches!(call.name.as_str(), "read" | "create")
                    && let Ok(args) = serde_json::from_str::<serde_json::Value>(&call.arguments)
                    && let Some(path) = args["path"].as_str()
                {
                    seen.insert(path.into());
                }
            }
            _ => {}
        }
    }
    seen
}

// Ignore transport-specific call IDs. Only repeated batches against the same
// tree count. An explicit resume starts a new observation window.
fn stalled(records: &[Item], tree: &str) -> bool {
    let mut previous = None;
    let mut count = 0;
    for item in records.iter().rev() {
        match &item.event {
            Event::Resumed { .. } => break,
            Event::Result { output } if output.tree != tree => break,
            Event::Assistant { reply, .. } => {
                if reply.calls.is_empty() {
                    break;
                }
                let calls = reply
                    .calls
                    .iter()
                    .map(|call| {
                        (
                            &call.name,
                            serde_json::from_str::<serde_json::Value>(&call.arguments)
                                .unwrap_or_default(),
                        )
                    })
                    .collect::<Vec<_>>();
                if previous.as_ref().is_some_and(|p| p != &calls) {
                    break;
                }
                previous = Some(calls);
                count += 1;
                if count == 3 {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

impl Driver<'_> {
    pub fn commit(&mut self, event: Event) -> Result<()> {
        self.log.append(event)?;
        self.observer.observe(self.log.records());
        Ok(())
    }

    pub fn resume(&mut self, extra_requests: usize, retry_check: bool) -> Result<()> {
        self.resume_with_note(extra_requests, retry_check, None)
    }

    pub fn resume_with_note(
        &mut self,
        extra_requests: usize,
        retry_check: bool,
        note: Option<String>,
    ) -> Result<()> {
        let state = State::from(self.log.records())?;
        ensure!(!state.done, "run is complete; fork it for further work");
        ensure!(
            state.spec.mode != super::Mode::Verify
                || state.last_check.is_none_or(check::Check::passed),
            "verification failed; fork to repair, or verify another revision"
        );
        ensure!(
            state.uncertain == retry_check,
            "use --retry-check only to explicitly repeat an interrupted check"
        );
        ensure!(
            extra_requests <= 500 && state.budget + extra_requests <= 1000,
            "request limit exceeded"
        );
        if let Some(text) = &note {
            ensure!(
                !text.trim().is_empty() && text.len() <= 4096,
                "note must be 1..4096 bytes"
            );
            // Guidance cannot change a tool call the model already issued.
            ensure!(
                matches!(state.spec.mode, super::Mode::Ask | super::Mode::Propose)
                    && !state.uncertain
                    && matches!(state.next(), Action::Request | Action::Pause(_)),
                "cannot add a note before pending work completes; fork to change course"
            );
            ensure!(
                state.requests < state.budget + extra_requests,
                "use --extra-requests to send the note"
            );
        }
        self.commit(Event::Resumed {
            extra_requests,
            retry_check,
            note,
        })
    }

    pub fn pause(&mut self, reason: impl Into<String>) -> Result<()> {
        self.commit(Event::Paused {
            reason: reason.into(),
        })
    }

    /// Run until a durable pause or completion. Dropping the future cancels
    /// active I/O. A missing check receipt remains visible on the next open.
    pub async fn drive(&mut self, model: &mut impl Model) -> Result<()> {
        let state = State::from(self.log.records())?;
        ensure!(
            !state.done && state.paused.is_none(),
            "run must be new or explicitly resumed"
        );
        let spec = state.spec.clone();
        let base = self.store.load(&spec.base)?;
        let mut tree = self.store.load(state.tree)?;
        let mut seen = observed(self.log);
        if let Some(focus) = &spec.focus {
            seen.insert(focus.path.clone());
        }
        let mut retries = 0;
        loop {
            let state = State::from(self.log.records())?;
            let action = state.next();
            match action {
                Action::Pause(reason) => return self.pause(reason.to_owned()),
                Action::Finish => return self.commit(Event::Done),
                Action::Request => {
                    if stalled(self.log.records(), state.tree) {
                        return self.pause("three identical tool batches on the same revision; review or fork this run");
                    }
                    let prompt = build_prompt(self.store, &base, &tree, self.log.records())?;
                    self.commit(Event::Request {
                        input_bytes: prompt.input_bytes,
                        omitted: prompt.omitted,
                    })?;
                    let start = Instant::now();
                    let result = model
                        .complete(&prompt.messages, spec.policy_at(&base, &tree), &mut |s| {
                            self.observer.delta(s)
                        })
                        .await;
                    match result {
                        Ok(reply) => {
                            retries = 0;
                            self.commit(Event::Assistant {
                                reply,
                                elapsed_ms: start.elapsed().as_millis() as u64,
                            })?;
                        }
                        Err(err) => {
                            let transient = err.is::<Transient>();
                            let message = format!("{err:#}");
                            self.commit(Event::RequestFailed {
                                message: message.clone(),
                                transient,
                            })?;
                            if !transient || retries >= 2 {
                                return self.pause(message);
                            }
                            retries += 1;
                            tokio::time::sleep(Duration::from_millis(250 * retries)).await;
                        }
                    }
                }
                Action::Tool(_) | Action::Verify => {
                    let (id, tool) = match action {
                        Action::Tool(call) => (
                            Some(call.id.clone()),
                            call.parse(spec.policy_at(&base, &tree)),
                        ),
                        _ => (None, Ok(Tool::Check {})),
                    };
                    let revision = state.tree.to_owned();
                    let output = if matches!(tool, Ok(Tool::Check {})) {
                        let command = spec.check.as_deref().context("no check selected")?;
                        self.commit(Event::CheckStarted {
                            tree: revision.clone(),
                        })?;
                        let check = check::run(
                            self.store,
                            &tree,
                            command,
                            Duration::from_secs(spec.check_secs),
                        )
                        .await?;
                        let status = if check.timed_out {
                            "timed out".into()
                        } else if let Some(code) = check.code {
                            format!("exit {code}")
                        } else {
                            "terminated by signal".into()
                        };
                        let text = format!("Check {status}\n{}", clip(&check.output, 14 * 1024));
                        Output {
                            id,
                            ok: check.passed(),
                            text,
                            tree: revision,
                            check: Some(check),
                        }
                    } else {
                        let mut session = Session {
                            focus: spec.focus.as_ref(),
                            scope: &spec.scope,
                            store: self.store,
                            base: &base,
                            tree: &mut tree,
                            seen: &mut seen,
                        };
                        let mut edited = false;
                        let result = tool.and_then(|tool| {
                            edited = matches!(
                                tool,
                                Tool::Edit { .. }
                                    | Tool::EditLine(_)
                                    | Tool::Create { .. }
                                    | Tool::Delete { .. }
                            );
                            session.execute(tool)
                        });
                        let ok = result.is_ok();
                        let text = result.unwrap_or_else(|e| format!("Tool rejected: {e:#}"));
                        let tree = if edited && ok {
                            self.store.save(&tree)?
                        } else {
                            revision
                        };
                        Output {
                            id,
                            ok,
                            text,
                            tree,
                            check: None,
                        }
                    };
                    self.commit(Event::Result { output })?;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::Response,
        run::{Spec, fixture},
        tools::{Call, Policy},
        workspace::Tree,
    };
    use serde_json::{Value, json};
    use tempfile::TempDir;

    #[derive(Default)]
    struct Script {
        replies: std::collections::VecDeque<Result<Response>>,
        prompts: Vec<Vec<Value>>,
    }

    impl Model for Script {
        async fn complete(
            &mut self,
            messages: &[Value],
            _: Policy,
            _: &mut dyn FnMut(&str),
        ) -> Result<Response> {
            self.prompts.push(messages.to_vec());
            self.replies.pop_front().expect("unexpected request")
        }
    }

    fn setup(check: &str) -> Result<(TempDir, Store, Log, Spec)> {
        let tmp = TempDir::new()?;
        let store = Store(tmp.path().into());
        let tree = Tree::from([("number".into(), store.entry(b"1", 0o644)?)]);
        let mut spec = fixture();
        spec.check = Some(check.into());
        spec.base = store.save(&tree)?;
        spec.start = spec.base.clone();
        let mut log = Log::open(&tmp.path().join("log"), true)?;
        log.append(Event::Started {
            spec: Box::new(spec.clone()),
        })?;
        Ok((tmp, store, log, spec))
    }

    fn edit() -> Response {
        Response::new(
            "repair".into(),
            vec![
                Call {
                    id: "r".into(),
                    name: "read".into(),
                    arguments: json!({"path":"number"}).to_string(),
                },
                Call {
                    id: "e".into(),
                    name: "edit".into(),
                    arguments: json!({"path":"number","old":"1","new":"2"}).to_string(),
                },
            ],
        )
    }
    fn answer() -> Response {
        Response::new("finished".into(), vec![])
    }

    #[tokio::test]
    async fn a_selected_source_is_read_before_the_first_turn_and_expires_on_edit() -> Result<()> {
        let (tmp, store, _, mut spec) = setup(r#"test "$(cat number)" = 2"#)?;
        spec.focus = Some("number:1".parse()?);
        let mut log = Log::open(&tmp.path().join("focused"), true)?;
        log.append(Event::Started {
            spec: Box::new(spec),
        })?;
        let mut direct = edit();
        direct.calls.remove(0);
        let mut script = Script::default();
        script.replies.extend([Ok(direct), Ok(answer())]);
        Driver {
            log: &mut log,
            store: &store,
            observer: &mut (),
        }
        .drive(&mut script)
        .await?;
        let state = State::from(log.records())?;
        assert_eq!(state.status(), "verified");
        assert!(state.inspected);
        let goal = |i: usize| script.prompts[i][1]["content"].as_str().unwrap();
        assert!(goal(0).contains("number:1"));
        assert!(goal(0).contains("\n1|1\n[End of selected source]"));
        assert!(!goal(1).contains("[End of selected source]"));
        assert!(goal(1).contains("has changed"));
        Ok(())
    }

    #[tokio::test]
    async fn failed_auto_check_returns_to_model_then_rechecks_the_edit() -> Result<()> {
        let (_tmp, store, mut log, spec) =
            setup("test \"$(cat number)\" = 2 || { echo 'wrong number'; exit 1; }")?;
        let mut script = Script::default();
        script
            .replies
            .extend([Ok(answer()), Ok(edit()), Ok(answer())]);
        Driver {
            log: &mut log,
            store: &store,
            observer: &mut (),
        }
        .drive(&mut script)
        .await?;
        let state = State::from(log.records())?;
        assert_eq!(state.status(), "verified");
        assert_eq!(state.requests, 3);
        assert!(
            script.prompts[1].last().unwrap()["content"]
                .as_str()
                .unwrap()
                .contains("wrong number")
        );
        assert_eq!(store.get(&store.load(state.tree)?["number"].id)?, b"2");
        assert_eq!(store.get(&store.load(&spec.base)?["number"].id)?, b"1");
        Ok(())
    }

    #[tokio::test]
    async fn resume_after_a_failed_explicit_check_continues_repair() -> Result<()> {
        let (tmp, store, mut log, _) = setup(r#"test "$(cat number)" = 2"#)?;
        let mut script = Script::default();
        let check = Call {
            id: "test".into(),
            name: "check".into(),
            arguments: "{}".into(),
        };
        script.replies.extend([
            Ok(Response::new(String::new(), vec![check])),
            Ok(answer()),
            Ok(edit()),
            Ok(answer()),
        ]);
        Driver {
            log: &mut log,
            store: &store,
            observer: &mut (),
        }
        .drive(&mut script)
        .await?;
        assert_eq!(State::from(log.records())?.status(), "paused");
        drop(log);
        let mut log = Log::open(&tmp.path().join("log"), false)?;
        let mut driver = Driver {
            log: &mut log,
            store: &store,
            observer: &mut (),
        };
        driver.resume(0, false)?;
        driver.drive(&mut script).await?;
        let last = script.prompts[2].last().unwrap();
        assert_eq!(last["role"], "user");
        assert!(last["content"].as_str().unwrap().contains("failed check"));
        assert_eq!(State::from(log.records())?.status(), "verified");
        assert_eq!(
            log.records()
                .iter()
                .filter(|item| { matches!(item.event, Event::CheckStarted { .. }) })
                .count(),
            2
        );
        Ok(())
    }

    #[tokio::test]
    async fn reopen_between_calls_preserves_read_grants_and_avoids_replay() -> Result<()> {
        let (tmp, store, mut log, spec) = setup("true")?;
        log.append(Event::Assistant {
            reply: edit(),
            elapsed_ms: 1,
        })?;
        log.append(Event::Result {
            output: Output {
                id: Some("r".into()),
                ok: true,
                tree: spec.base,
                text: "1".into(),
                check: None,
            },
        })?;
        drop(log);
        let mut log = Log::open(&tmp.path().join("log"), false)?;
        let mut script = Script::default();
        script.replies.push_back(Ok(answer()));
        let mut driver = Driver {
            log: &mut log,
            store: &store,
            observer: &mut (),
        };
        assert!(
            driver
                .resume_with_note(0, false, Some("change direction".into()))
                .is_err()
        );
        driver.resume(0, false)?;
        driver.drive(&mut script).await?;
        assert_eq!(
            script.prompts[0]
                .iter()
                .filter(|m| m["tool_call_id"] == "r")
                .count(),
            1
        );
        let state = State::from(log.records())?;
        assert_eq!(store.get(&store.load(state.tree)?["number"].id)?, b"2");
        Ok(())
    }

    #[tokio::test]
    async fn no_silent_replay_after_lost_receipt() -> Result<()> {
        let (tmp, store, mut log, spec) = setup("true")?;
        log.append(Event::Assistant {
            reply: answer(),
            elapsed_ms: 1,
        })?;
        log.append(Event::CheckStarted { tree: spec.base })?;
        drop(log);
        let mut log = Log::open(&tmp.path().join("log"), false)?;
        let mut driver = Driver {
            log: &mut log,
            store: &store,
            observer: &mut (),
        };
        assert!(driver.resume(0, false).is_err());
        assert!(
            driver
                .resume_with_note(0, true, Some("retry".into()))
                .is_err()
        );
        driver.resume(0, true)?;
        driver.drive(&mut Script::default()).await?;
        let state = State::from(log.records())?;
        assert_eq!(state.status(), "no_changes");
        assert!(state.last_check.is_some_and(check::Check::passed));
        Ok(())
    }

    #[tokio::test]
    async fn changing_transport_ids_cannot_hide_a_stalled_loop() -> Result<()> {
        let (_tmp, store, mut log, _) = setup("true")?;
        let mut model = Script::default();
        for n in 0..3 {
            model.replies.push_back(Ok(Response::new(
                "".into(),
                vec![Call {
                    name: "list".into(),
                    id: n.to_string(),
                    arguments: "{}".into(),
                }],
            )));
        }
        let mut driver = Driver {
            log: &mut log,
            store: &store,
            observer: &mut (),
        };
        driver.drive(&mut model).await?;
        assert!(
            State::from(driver.log.records())?
                .paused
                .unwrap()
                .contains("identical")
        );
        driver.resume(0, false)?;
        model.replies.push_back(Ok(answer()));
        driver.drive(&mut model).await?;
        assert!(State::from(driver.log.records())?.done);
        Ok(())
    }

    #[tokio::test]
    async fn transport_retries_are_charged_and_capped() -> Result<()> {
        let (_tmp, store, mut log, _) = setup("true")?;
        let mut script = Script::default();
        for _ in 0..3 {
            script
                .replies
                .push_back(Err(Transient("busy".into()).into()));
        }
        Driver {
            log: &mut log,
            store: &store,
            observer: &mut (),
        }
        .drive(&mut script)
        .await?;
        let state = State::from(log.records())?;
        assert_eq!(state.paused, Some("busy"));
        assert_eq!(state.requests, 3);
        assert_eq!(script.prompts[0], script.prompts[2]);
        Ok(())
    }
}
