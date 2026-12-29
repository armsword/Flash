//! A deterministic model substitute. All tool calls, file changes and checks
//! still run through the real driver and private object store.
use anyhow::{Result, bail};
use flash::{
    model::{Config, Model, Response},
    run::{Mode, Spec},
    tools::{Call, Policy},
    workspace::{Store, Tree},
};
use serde_json::{Value, json};

const SOURCE: &str = r#"/// Number of pages needed for a non-zero page size.
pub fn page_count(items: usize, page_size: usize) -> usize {
    items / page_size
}

#[test]
fn exact_page() {
    assert_eq!(page_count(20, 10), 2);
}

#[test]
fn partial_page() {
    assert_eq!(page_count(21, 10), 3);
}
"#;
pub(super) const CHECK: &str = r#"rustc --test src/lib.rs -o "$TMPDIR/pages" && "$TMPDIR/pages""#;

pub fn spec(store: &Store) -> Result<Spec> {
    let tree = Tree::from([("src/lib.rs".into(), store.entry(SOURCE.as_bytes(), 0o644)?)]);
    let base = store.save(&tree)?;
    Ok(Spec {
        dialogue: None,
        mode: Mode::Demo,
        goal: "Fix the missing last page when the item count is not a multiple of the page size."
            .into(),
        provider: Config {
            structured: false,
            reasoning_effort: None,
            max_output_tokens: None,
            request_timeout: flash::model::default_request_timeout(),
            model: "offline demo".into(),
            base_url: String::new(),
        },
        start: base.clone(),
        base,
        skipped: 0,
        scope: Default::default(),
        focus: None,
        parent: None,
        check: Some(CHECK.into()),
        check_secs: 30,
        stop_on_pass: false,
        check_first: false,
        max_requests: 6,
        context_bytes: 65536,
    })
}

pub struct Demo;

fn call(id: &str, name: &str, args: Value) -> Call {
    Call {
        id: id.into(),
        name: name.into(),
        arguments: args.to_string(),
    }
}

impl Model for Demo {
    async fn complete(
        &mut self,
        messages: &[Value],
        _: Policy,
        _: &mut dyn FnMut(&str),
    ) -> Result<Response> {
        let last = messages.last().unwrap();
        let plan = |n| {
            call(
                &format!("plan{n}"),
                "plan",
                json!({"steps":["Reproduce the failing case","Fix rounding","Verify both cases"],"completed":n}),
            )
        };
        let calls = match last["tool_call_id"].as_str() {
            None => vec![
                plan(0),
                call("read", "read", json!({"path":"src/lib.rs"})),
                call("baseline", "check", json!({})),
            ],
            Some("baseline")
                if last["content"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("partial_page ... FAILED") =>
            {
                vec![
                    plan(1),
                    call(
                        "round",
                        "edit",
                        json!({"path":"src/lib.rs","old":"items / page_size","new":"items.div_ceil(page_size)"}),
                    ),
                    plan(2),
                    call("verify", "check", json!({})),
                ]
            }
            Some("verify")
                if last["content"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("2 passed") =>
            {
                vec![plan(3)]
            }
            Some("plan3") => {
                return Ok(Response::new(
                    "Fixed pagination with usize::div_ceil. Both exact and partial pages pass."
                        .into(),
                    vec![],
                ));
            }
            _ => bail!(
                "demo check did not produce the expected Rust test output. Inspect the check with flash show. Is rustc installed?"
            ),
        };
        Ok(Response::new(String::new(), calls))
    }
}
