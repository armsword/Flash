use super::Policy;
use serde_json::{Value, json};

pub fn definitions(policy: Policy) -> Vec<Value> {
    let mut tools = vec![];
    let mut add = |name: &str, description: &str, properties: Value, required: &[&str]| {
        tools.push(json!({"type":"function","function":{
            "name":name,"description":description,
            "parameters":{"type":"object","properties":properties,"required":required,"additionalProperties":false}
        }}));
    };
    let string = json!({"type":"string"});
    let start = json!({"type":"integer","minimum":1});
    add(
        "list",
        "List snapshot paths. Optional literal path prefix. Page by one-based result number.",
        json!({"prefix":string,"start":start}),
        &[],
    );
    add(
        "search",
        "Find a literal substring in text lines. Optional path prefix. Page by one-based match number.",
        json!({"query":string,"prefix":string,"start":start}),
        &["query"],
    );
    add(
        "read",
        "Read UTF-8 text, starting at a one-based line. Default 200 lines.",
        json!({"path":string,"start":start,"lines":{"type":"integer","minimum":1,"maximum":500}}),
        &["path"],
    );
    add(
        "plan",
        "Record or update a short ordered plan. completed counts finished steps from the start.",
        json!({"steps":{"type":"array","items":string,"minItems":1,"maxItems":12},"completed":{"type":"integer","minimum":0}}),
        &["steps", "completed"],
    );
    if !policy.read_only {
        if let Some((start, end)) = policy.editable_lines {
            add(
                "edit_line",
                "Change one line in the selected source. Use the absolute line number. Supply one line of code without indentation or a newline. Flash preserves the target indentation.",
                json!({
                    "line":{"type":"integer","minimum":start,"maximum":end},
                    "action":{"type":"string","enum":["before","after","replace"]},
                    "text":{"type":"string","minLength":1}
                }),
                &["line", "action", "text"],
            );
        }
        add(
            "diff",
            "Review proposal changes against the original checkout.",
            json!({}),
            &[],
        );
        add(
            "edit",
            "After read, replace exactly one occurrence of old with new. Match whitespace. Use empty old only for an empty file.",
            json!({"path":string,"old":string,"new":string}),
            &["path", "old", "new"],
        );
        add(
            "create",
            "Create a new UTF-8 text file.",
            json!({"path":string,"content":string}),
            &["path", "content"],
        );
        add(
            "delete",
            "Remove an existing text file after reading it.",
            json!({"path":string}),
            &["path"],
        );
        if policy.check {
            add(
                "check",
                "Run the operator's fixed verification command on this proposal.",
                json!({}),
                &[],
            );
        }
    }
    tools
}
