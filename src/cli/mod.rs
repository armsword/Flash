mod demo;
mod task;
mod terminal;
mod web;

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand};
use flash::{
    model::Model,
    project::Project,
    review::Summary,
    run::{Direction, Driver, Log, Mode, State},
};
use std::{env, path::PathBuf};
pub use terminal::clean;

#[derive(Parser)]
#[command(
    name = "flash",
    version,
    about = "Run a coding agent. Review the evidence. Keep your checkout.",
    arg_required_else_help = true
)]
struct Cli {
    /// Select a Git checkout
    #[arg(short = 'C', global = true, default_value = ".")]
    directory: PathBuf,
    #[command(flatten)]
    output: terminal::Progress,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Propose a change in a private snapshot
    Run {
        #[command(flatten)]
        task: task::Task,
        /// Limit proposal changes to this file or directory (repeatable)
        #[arg(long, value_name = "PATH")]
        allow_write: Vec<String>,
        /// Run this shell command on model-edited code with your OS privileges
        #[arg(long)]
        check: Option<String>,
        /// Limit each check in seconds
        #[arg(long, default_value_t = 120)]
        check_timeout: u64,
        /// Check each edited batch and stop at the first passing proposal
        #[arg(long, requires = "check")]
        stop_on_pass: bool,
    },
    /// Inspect the repository with read-only tools
    Ask(task::Task),
    /// Repair a Rust example offline using real checks
    Demo,
    /// Continue a paused or interrupted run
    Resume {
        id: String,
        /// Increase the existing request budget
        #[arg(long, default_value_t = 0)]
        extra_requests: usize,
        /// Explicitly repeat a check whose outcome was lost
        #[arg(long)]
        retry_check: bool,
    },
    /// Start a new task from a saved proposal, keeping the original base
    Fork {
        id: String,
        /// New instructions, or "-" for stdin
        goal: String,
        /// Start immediately after this event
        #[arg(long)]
        at: Option<usize>,
    },
    /// Serve a private read-only review on 127.0.0.1
    Web {
        /// Port number, or 0 to choose an available port
        #[arg(long, default_value_t = 0)]
        port: u16,
    },
    /// Check a saved revision offline and record an independent verdict
    Verify {
        id: String,
        /// Select a historical event, including one from a paused run
        #[arg(long)]
        at: Option<usize>,
        /// Override the original shell command (runs with your OS privileges)
        #[arg(long)]
        check: Option<String>,
    },
    /// List runs for this checkout, most recently updated first
    Runs,
    /// Inspect a run and its tool output
    Show(Select),
    /// Print a Git patch without changing the checkout
    Diff(Select),
    /// Accept a completed proposal if affected files are unchanged
    Apply { id: String },
    /// Reverse an applied proposal without touching unrelated files
    Undo { id: String },
}

#[derive(Args)]
struct Select {
    /// Run ID or unique prefix (defaults to most recently updated)
    id: Option<String>,
    /// Review the state immediately after an event
    #[arg(long)]
    at: Option<usize>,
}

fn home() -> Result<PathBuf> {
    if let Some(dir) = env::var_os("FLASH_HOME") {
        return Ok(dir.into());
    }
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .context("set FLASH_HOME to an absolute directory outside the checkout")?;
    Ok(base.join("flash"))
}

fn print_json(value: &impl serde::Serialize) -> Result<()> {
    println!("{}", serde_json::to_string(value)?);
    Ok(())
}

async fn execute(
    project: &Project,
    id: String,
    mut log: Log,
    mut model: impl Model,
    mut output: terminal::Progress,
) -> Result<u8> {
    output.start(&Summary::new(&id, log.records())?);
    let mut driver = Driver {
        store: &project.store,
        log: &mut log,
        observer: &mut output,
    };
    let mut interrupted = false;
    tokio::select! {
        result=driver.drive(&mut model)=>{
            if let Err(err)=result{driver.pause(format!("{err:#}"))?;}
        }
        _=tokio::signal::ctrl_c()=>{
            interrupted=true;
            driver.pause("interrupted")?;
        }
    }
    let summary = Summary::new(&id, log.records())?;
    output.end(&summary);
    if output.json {
        print_json(&summary)?;
    }
    Ok(if interrupted {
        130
    } else if State::from(log.records())?.done {
        0
    } else {
        2
    })
}

pub async fn run() -> Result<u8> {
    let cli = Cli::parse();
    let project = Project::open(&cli.directory, &home()?)?;
    match cli.command {
        Command::Run {
            task,
            allow_write,
            check,
            check_timeout,
            stop_on_pass,
        } => {
            let (spec, model) = task.prepare(
                &project,
                Mode::Propose,
                check,
                check_timeout,
                stop_on_pass,
                allow_write,
            )?;
            let (id, log) = project.create(spec)?;
            return execute(&project, id, log, model, cli.output).await;
        }
        Command::Ask(task) => {
            let (spec, model) = task.prepare(&project, Mode::Ask, None, 120, false, Vec::new())?;
            let (id, log) = project.create(spec)?;
            return execute(&project, id, log, model, cli.output).await;
        }
        Command::Apply { ref id } | Command::Undo { ref id } => {
            let id = project.resolve(Some(id))?;
            let apply = matches!(cli.command, Command::Apply { .. });
            let direction = if apply {
                Direction::Apply
            } else {
                Direction::Undo
            };
            project.publish(&id, direction)?;
            let summary = project.summary(&id)?;
            if cli.output.json {
                print_json(&summary)?;
            } else {
                let message = if apply { "Applied" } else { "Reversed" };
                println!("{message} {id}. Git index unchanged.");
                if apply {
                    println!("Undo with flash undo {id}");
                }
            }
        }
        Command::Demo => {
            let (id, log) = project.create(demo::spec(&project.store)?)?;
            return execute(&project, id, log, demo::Demo, cli.output).await;
        }
        Command::Verify { id, at, check } => {
            let id = project.resolve(Some(&id))?;
            let (next, log) = project.verification(&id, at, check)?;
            return execute(&project, next, log, task::VerifyOnly, cli.output).await;
        }
        Command::Resume {
            id,
            extra_requests,
            retry_check,
        } => {
            let id = project.resolve(Some(&id))?;
            let mut log = project.writer(&id)?;
            let spec = State::from(log.records())?.spec;
            let verify = spec.mode == Mode::Verify;
            let chat = if spec.mode == Mode::Demo || verify {
                None
            } else {
                Some(task::client(&spec.provider)?)
            };
            Driver {
                log: &mut log,
                store: &project.store,
                observer: &mut (),
            }
            .resume(extra_requests, retry_check)?;
            return match chat {
                Some(model) => execute(&project, id, log, model, cli.output).await,
                None if verify => execute(&project, id, log, task::VerifyOnly, cli.output).await,
                None => execute(&project, id, log, demo::Demo, cli.output).await,
            };
        }
        Command::Fork { id, at, goal } => {
            let id = project.resolve(Some(&id))?;
            let items = project.read(&id, at)?;
            let spec = State::from(&items)?.spec;
            anyhow::ensure!(spec.mode != Mode::Demo, "demo proposals are self-contained");
            let model = task::client(&spec.provider)?;
            let (next, log) = project.fork(&id, Some(items.len()), task::goal(goal)?)?;
            return execute(&project, next, log, model, cli.output).await;
        }
        Command::Web { port } => web::start(project, port, cli.output.json).await?,
        Command::Runs => {
            let mut runs = vec![];
            for id in project.ids()? {
                match project.summary(&id) {
                    Ok(summary) => runs.push(summary),
                    Err(err) => eprintln!("flash: cannot read {id}: {}", clean(&err.to_string())),
                }
            }
            if cli.output.json {
                print_json(&runs)?
            } else {
                terminal::list(&runs);
            }
        }
        Command::Show(select) => {
            let id = project.resolve(select.id.as_deref())?;
            let review = project.review(&id, select.at)?;
            if cli.output.json {
                print_json(&review)?
            } else {
                terminal::review(&review);
            }
        }
        Command::Diff(select) => {
            let id = project.resolve(select.id.as_deref())?;
            let review = project.review(&id, select.at)?;
            if cli.output.json {
                print_json(&review.files)?
            } else {
                terminal::patch(&review.files);
            }
        }
    }
    Ok(0)
}
