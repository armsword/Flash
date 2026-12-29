use flash::{
    diff::FileDiff,
    review::{Review, Summary, target},
    run::{Event, Item, Mode, Observer},
    tools::clip,
};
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
    eprintln!("  {}\n", clean(&s.goal));
    if s.skipped != 0 {
        eprintln!("  {} excluded or unavailable paths", s.skipped);
    }
}

pub struct Progress {
    pub json: bool,
}

impl Observer for Progress {
    fn committed(&mut self, item: &Item) {
        if self.json {
            return;
        }
        match &item.event {
            Event::Assistant { reply, .. } => {
                for call in &reply.calls {
                    if call.name != "check" && call.name != "plan" {
                        eprintln!(
                            "  {:>3}  {:<9} {}",
                            item.seq,
                            clean(&call.name),
                            clean(&target(call))
                        );
                    }
                }
            }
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
        "no_changes" => eprintln!("  The proposal contains no changes."),
        _ => {}
    }
    if let Some(answer) = &s.answer {
        println!("{}", clean(answer));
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

pub fn review(review: &Review) {
    let s = &review.run;
    println!(
        "{}  {}  ·  {}\n{}\n",
        s.id,
        s.status,
        clean(&s.model),
        clean(&s.goal)
    );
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
