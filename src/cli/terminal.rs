use flash::{
    diff::FileDiff,
    project::Preview,
    review::{Comparison, Review, Summary, target},
    run::{Event, Item, Mode, Observer},
    tools::{Call, clip},
    workspace::Outcome,
};
use serde_json::json;
use std::{
    env,
    io::{self, IsTerminal},
};

pub fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| {
            matches!(c, '\n' | '\t')
                || !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .collect()
}

fn color(s: &str, ansi: &str, tty: bool) -> String {
    if tty && env::var_os("NO_COLOR").is_none() {
        format!("\x1b[{ansi}m{s}\x1b[0m")
    } else {
        s.into()
    }
}

fn accent(s: &str) -> String {
    color(s, "1;36", io::stderr().is_terminal())
}

pub fn header(s: &Summary) {
    eprintln!("\n  {}  {}  ·  {}", accent("Flash"), s.id, clean(&s.model));
    if let Some(note) = recapture(s) {
        eprintln!("  {note}");
    }
    eprintln!("  {}\n", clean(&s.goal));
    if let Some(focus) = &s.focus {
        eprintln!("  Selected source: {}", clean(focus));
    }
    if !s.allow_write.is_empty() {
        eprintln!("  Writable paths: {}", clean(&s.allow_write.join(", ")));
    }
    if s.skipped != 0 {
        eprintln!("  {} excluded or unavailable paths", s.skipped);
    }
}

#[derive(Clone, Copy, clap::Args)]
pub struct Progress {
    /// Write the final machine-readable result to stdout
    #[arg(long, global = true)]
    pub json: bool,
    /// Stream task events to stderr as JSON Lines
    #[arg(long, global = true)]
    pub(super) events: bool,
}

impl Progress {
    pub fn start(&self, s: &Summary) {
        if self.events {
            eprintln!(
                "{}",
                json!({"type":"run","id":s.id,"mode":s.mode,"through":s.seq,"tree":s.tree})
            );
        } else if !self.json {
            header(s);
        }
    }

    pub fn end(&self, s: &Summary) {
        if self.events {
            eprintln!(
                "{}",
                json!({"type":"end","id":s.id,"through":s.seq,"status":s.status,"tree":s.tree,"passed":s.passed})
            );
        } else if !self.json {
            finish(s);
        }
        if !self.json
            && let Some(answer) = &s.answer
        {
            println!("{}", clean(answer));
        }
    }
}

// Unlike transient deltas, every record has a durable sequence number.
// Project each event explicitly so new provider metadata stays private.
fn event(item: &Item) -> serde_json::Value {
    let mut data = match &item.event {
        Event::Request {
            input_bytes,
            omitted,
        } => json!({"type":"request","input_bytes":input_bytes,"omitted":omitted}),
        Event::Assistant { reply, elapsed_ms } => {
            json!({"type":"assistant","elapsed_ms":elapsed_ms,"text":reply.text,"usage":reply.usage,"blocked":reply.blocked,
            "calls":reply.calls.iter().map(|c|json!({"id":c.id,"name":c.name,"target":target(c)})).collect::<Vec<_>>() })
        }
        Event::RequestFailed { message, transient } => {
            json!({"type":"request_failed","message":message,"transient":transient})
        }
        Event::Result { output } => {
            json!({"type":"result","id":output.id,"ok":output.ok,"tree":output.tree,"text":output.text,
            "check":output.check.as_ref().map(|c|json!({"code":c.code,"timed_out":c.timed_out,"elapsed_ms":c.elapsed_ms}))})
        }
        Event::CheckStarted { tree } => json!({"type":"check_started","tree":tree}),
        Event::Paused { reason } => json!({"type":"paused","reason":reason}),
        Event::Resumed {
            extra_requests,
            retry_check,
            note,
        } => json!({
            "type":"resumed","extra_requests":extra_requests,"retry_check":retry_check,"has_note":note.is_some()
        }),
        Event::Done => json!({"type":"done"}),
        Event::Publishing { direction } => json!({"type":"publishing","direction":direction}),
        Event::Published { direction } => json!({"type":"published","direction":direction}),
        Event::Started { .. } => json!({"type":"state"}),
    };
    data["seq"] = json!(item.seq);
    data["at_ms"] = json!(item.at_ms);
    data
}

impl Observer for Progress {
    fn delta(&mut self, text: &str) {
        if self.events && !text.is_empty() {
            eprintln!("{}", json!({"type":"delta","text":text}));
        }
    }

    fn committed(&mut self, item: &Item, call: Option<&Call>) {
        if self.events {
            eprintln!("{}", event(item));
            return;
        }
        if self.json {
            return;
        }
        match &item.event {
            Event::RequestFailed { message, .. } => {
                eprintln!("  {:>3}  {}", item.seq, clean(message))
            }
            Event::Result { output } => {
                if let Some(check) = &output.check {
                    let result = if check.passed() {
                        "passed"
                    } else if check.timed_out {
                        "timed out"
                    } else {
                        "failed"
                    };
                    let status = color(
                        result,
                        if check.passed() { "32" } else { "33" },
                        io::stderr().is_terminal(),
                    );
                    eprintln!(
                        "  {:>3}  check     {status}  ·  {} ms",
                        item.seq, check.elapsed_ms
                    );
                    if !check.passed() {
                        eprintln!(
                            "       {}",
                            clean(&clip(check.output.trim(), 1024)).replace('\n', "\n       ")
                        );
                    }
                } else if output.ok
                    && let Some(call) = call
                    && call.name != "plan"
                {
                    eprintln!(
                        "  {:>3}  {:<9} {}",
                        item.seq,
                        clean(&call.name),
                        clean(&target(call))
                    );
                } else if !output.ok {
                    eprintln!("  {:>3}  {}", item.seq, clean(&output.text));
                }
            }
            _ => {}
        }
    }
}

pub fn finish(s: &Summary) {
    match s.status {
        "uninspected" => {
            eprintln!("  No successful repository read. Treat this answer as unverified.")
        }
        "no_changes" if s.initial_passed == Some(true) => {
            eprintln!("  The initial check passed. No model request was needed.")
        }
        "no_changes" => eprintln!("  The proposal contains no changes."),
        _ => {}
    }
    if let Some(reason) = &s.paused {
        eprintln!("  {}", clean(reason));
    }
    eprintln!(
        "\n  {}  ·  {} {}  ·  {} tool calls",
        accent(s.status),
        s.requests,
        if s.mode == Mode::Demo {
            "scripted turns"
        } else {
            "model requests"
        },
        s.tools
    );
    eprintln!("  flash show {}", s.id);
    if s.tree != s.base {
        eprintln!("  flash diff {}", s.id);
    }
    eprintln!();
}

pub fn list(runs: &[Summary]) {
    if runs.is_empty() {
        println!("No runs yet. Try flash demo.");
    }
    for s in runs {
        println!(
            "{}  {:<14}  {}",
            s.id,
            s.status,
            clean(
                &s.goal
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(80)
                    .collect::<String>()
            )
        );
    }
}

fn recapture(s: &Summary) -> Option<String> {
    let parent = s.parent.as_ref().filter(|p| p.recaptured)?;
    Some(format!(
        "Patch from {} at #{} on fresh snapshot {:.12}",
        clean(&parent.id),
        parent.seq,
        clean(&s.base)
    ))
}

pub fn review(review: &Review) {
    let s = &review.run;
    println!(
        "{}  {}  ·  {}\n{}\n",
        s.id,
        s.status,
        clean(&s.model),
        clean(&s.goal)
    );
    if let Some(note) = recapture(s) {
        println!("{note}\n");
    }
    for step in &review.steps {
        println!(
            "{:>4}  {:<12}  {}",
            step.seq,
            clean(&step.kind),
            clean(&step.title)
        );
        if !step.detail.is_empty() {
            println!(
                "      {}",
                clean(step.detail.trim()).replace('\n', "\n      ")
            );
        }
    }
    for f in &review.files {
        println!("  +{} -{}  {}", f.added, f.removed, clean(&f.path));
    }
}

pub fn comparison(result: &Comparison) {
    for (side, run) in [("From", &result.left), ("To", &result.right)] {
        let check = match run.passed {
            Some(true) => "passed",
            Some(false) => "failed",
            None => "no result",
        };
        println!(
            "{side:<4}  {}  {}  ·  {}  ·  check {check}  ·  {} requests",
            run.id,
            clean(&run.model),
            run.status,
            run.requests,
        );
    }
    if !result.same_check_command {
        println!("The runs have no shared check command.");
    }
    if result.files.is_empty() {
        println!("The snapshots are identical.");
    } else {
        println!();
        patch(&result.files);
    }
}

pub fn preview(plan: &Preview) {
    println!("{:?} {}  ·  dry run", plan.direction, plan.id);
    for file in &plan.files {
        let status = match &file.outcome {
            Outcome::Ready => "ready".into(),
            Outcome::AlreadyWritten => "already written".into(),
            Outcome::Conflict(reason) => format!("conflict · {}", clean(reason)),
        };
        println!("  {:<7} {}  ·  {status}", file.action, clean(&file.path));
    }
    println!("No files written.");
}

pub fn patch(files: &[FileDiff]) {
    let tty = io::stdout().is_terminal();
    for file in files {
        if !tty {
            print!("{}", file.patch);
            continue;
        }
        for line in file.patch.lines() {
            let style = match line.as_bytes().first() {
                Some(b'+') => "32",
                Some(b'-') => "31",
                Some(b'@') => "36",
                _ => "0",
            };
            println!("{}", color(&clean(line), style, tty));
        }
    }
}
