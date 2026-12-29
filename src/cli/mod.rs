mod demo;
#[cfg(target_os = "macos")]
mod desktop;
mod providers;
mod task;
mod terminal;
mod tui;
mod web;

use anyhow::{Context, Result};
use clap::{Args, CommandFactory, Parser, Subcommand};
use flash::{
    model::Model,
    project::Project,
    review::Summary,
    run::{Direction, Driver, Log, Mode, Observer, State},
};
use std::{
    env,
    io::{self, IsTerminal},
    path::PathBuf,
};
pub use terminal::clean;

#[derive(Parser)]
#[command(
    name = "flash",
    version,
    about = "Start an interactive coding session, or run a single command."
)]
struct Cli {
    /// Select a Git checkout
    #[arg(short = 'C', global = true, default_value = ".")]
    directory: PathBuf,
    #[command(flatten)]
    output: terminal::Progress,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open the Flash desktop app
    #[cfg(target_os = "macos")]
    Desktop,
    /// Configure the interactive model and credentials
    Setup,
    /// Propose a change in a private snapshot
    Run {
        #[command(flatten)]
        task: task::Task,
        #[command(flatten)]
        coding: task::Coding,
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
        /// Guide the next model request. Replaces the prior note. Use "-" for stdin
        #[arg(long, conflicts_with = "retry_check")]
        note: Option<String>,
    },
    /// Start a new task from a saved proposal, keeping the original base
    Fork {
        id: String,
        /// New instructions, or "-" for stdin
        goal: String,
        /// Start immediately after this event
        #[arg(long)]
        at: Option<usize>,
        /// Use this model for the new run only
        #[arg(long)]
        model: Option<String>,
        /// Send the new task and requested file contents to this API base
        #[arg(long)]
        base_url: Option<String>,
        /// Use JSON Schema actions. Pass --structured=false for native tools
        #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true")]
        structured: Option<bool>,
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
        /// Test the patch with a fresh copy of the checkout. Refuse conflicting edits
        #[arg(long)]
        current: bool,
        /// Override the original shell command (runs with your OS privileges)
        #[arg(long)]
        check: Option<String>,
    },
    /// List runs for this checkout, most recently updated first
    Runs,
    /// Replay progress and follow the active writer until it exits
    Watch {
        /// Run ID or unique prefix (defaults to most recently updated)
        id: Option<String>,
        /// Emit records after this event number
        #[arg(long, default_value_t = 1)]
        after: usize,
    },
    /// Inspect a run and its tool output
    Show(Select),
    /// Compare results and changes from two runs with the same base
    Compare {
        /// Run to compare from
        left: String,
        /// Run to compare to
        right: String,
    },
    /// Print a Git patch without changing the checkout
    Diff {
        #[command(flatten)]
        select: Select,
        /// Compare against the revision after this event
        #[arg(long)]
        from: Option<usize>,
    },
    /// Accept a completed proposal if affected files are unchanged
    Apply(Publication),
    /// Reverse an applied proposal without touching unrelated files
    Undo(Publication),
}

#[derive(Args)]
struct Publication {
    /// Run ID or unique prefix
    id: String,
    /// List affected paths and conflicts without writing files
    #[arg(long)]
    dry_run: bool,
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

async fn watch(
    project: &Project,
    id: &str,
    after: usize,
    mut output: terminal::Progress,
) -> Result<u8> {
    let mut reader = project.reader(id)?;
    let mut through = after.max(1);
    let mut active = reader.refresh()?;
    anyhow::ensure!(through <= reader.records().len(), "no event {through}");
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    output.start(&Summary::new(id, &reader.records()[..through])?);
    loop {
        let records = reader.records();
        while through < records.len() {
            through += 1;
            output.observe(&records[..through]);
        }
        if !active {
            break;
        }
        tokio::select! {
            _ = interrupt.recv() => return Ok(130),
            _ = tokio::time::sleep(std::time::Duration::from_millis(200)) => {}
        }
        active = reader.refresh()?;
    }
    let summary = Summary::new(id, reader.records())?;
    output.end(&summary);
    if output.json {
        print_json(&summary)?;
    }
    let state = State::from(reader.records())?;
    Ok(if state.done && state.publishing.is_none() {
        0
    } else {
        2
    })
}

pub async fn run() -> Result<u8> {
    let cli = Cli::parse();
    #[cfg(target_os = "macos")]
    if matches!(cli.command, Some(Command::Desktop))
        || (cli.command.is_none() && desktop::in_app_bundle())
    {
        return desktop::start(home()?, cli.command.map(|_| cli.directory));
    }
    let Some(command) = cli.command else {
        if !io::stdin().is_terminal()
            || !io::stdout().is_terminal()
            || cli.output.json
            || cli.output.events
        {
            Cli::command().print_help()?;
            return Ok(0);
        }
        return tui::start(&cli.directory, home()?).await;
    };
    if matches!(command, Command::Setup) {
        return tui::setup(&home()?).await;
    }
    let project = Project::open(&cli.directory, &home()?)?;
    match command {
        #[cfg(target_os = "macos")]
        Command::Desktop => unreachable!(),
        Command::Setup => unreachable!(),
        Command::Run { task, coding } => {
            let (spec, model) = task.prepare(&project, Some(coding))?;
            let (id, log) = project.create(spec)?;
            return execute(&project, id, log, model, cli.output).await;
        }
        Command::Ask(task) => {
            let (spec, model) = task.prepare(&project, None)?;
            let (id, log) = project.create(spec)?;
            return execute(&project, id, log, model, cli.output).await;
        }
        Command::Apply(ref args) | Command::Undo(ref args) => {
            let id = project.resolve(Some(&args.id))?;
            let apply = matches!(command, Command::Apply(_));
            let direction = if apply {
                Direction::Apply
            } else {
                Direction::Undo
            };
            if args.dry_run {
                let preview = project.preview(&id, direction)?;
                if cli.output.json {
                    print_json(&preview)?;
                } else {
                    terminal::preview(&preview);
                }
                return Ok(if preview.ready { 0 } else { 2 });
            }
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
        Command::Verify {
            id,
            at,
            current,
            check,
        } => {
            let id = project.resolve(Some(&id))?;
            let (next, log) = if current {
                project.verification_on_current(&id, at, check)?
            } else {
                project.verification(&id, at, check)?
            };
            return execute(&project, next, log, task::VerifyOnly, cli.output).await;
        }
        Command::Resume {
            id,
            extra_requests,
            retry_check,
            note,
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
            .resume_with_note(
                extra_requests,
                retry_check,
                note.map(task::goal).transpose()?,
            )?;
            return match chat {
                Some(model) => execute(&project, id, log, model, cli.output).await,
                None if verify => execute(&project, id, log, task::VerifyOnly, cli.output).await,
                None => execute(&project, id, log, demo::Demo, cli.output).await,
            };
        }
        Command::Fork {
            id,
            at,
            goal,
            model,
            base_url,
            structured,
        } => {
            let id = project.resolve(Some(&id))?;
            let mut spec = project.fork_spec(&id, at, task::goal(goal)?)?;
            // A new model or provider can advertise a different set of efforts.
            if model.as_ref().is_some_and(|m| *m != spec.provider.model)
                || base_url
                    .as_ref()
                    .is_some_and(|url| *url != spec.provider.base_url)
            {
                spec.provider.reasoning_effort = None;
            }
            if let Some(model) = model {
                spec.provider.model = model;
            }
            if let Some(base_url) = base_url {
                spec.provider.base_url = base_url;
            }
            if let Some(structured) = structured {
                spec.provider.structured = structured;
            }
            let model = task::client(&spec.provider)?;
            let (next, log) = project.create(spec)?;
            return execute(&project, next, log, model, cli.output).await;
        }
        Command::Web { port } => web::start(project, port, cli.output.json).await?,
        Command::Watch { id, after } => {
            let id = project.resolve(id.as_deref())?;
            return watch(&project, &id, after, cli.output).await;
        }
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
        Command::Compare { left, right } => {
            let result = project.compare_runs(
                &project.resolve(Some(&left))?,
                &project.resolve(Some(&right))?,
            )?;
            if cli.output.json {
                print_json(&result)?;
            } else {
                terminal::comparison(&result);
            }
        }
        Command::Diff { select, from } => {
            let id = project.resolve(select.id.as_deref())?;
            let review = project.compare(&id, from, select.at)?;
            if cli.output.json {
                print_json(&review.files)?
            } else {
                terminal::patch(&review.files);
            }
        }
    }
    Ok(0)
}
