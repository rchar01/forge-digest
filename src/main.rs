mod activity;
mod config;
mod credential;
mod digest;
mod http;
mod poll;
mod providers;
mod state;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use serde_json::json;

use crate::config::{Config, GroupBy, xdg};
use crate::state::Store;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Settings file (default: $XDG_CONFIG_HOME/forge-digest/config.toml)
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// Private directory for the local inbox and checkpoints
    #[arg(long, global = true)]
    state_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check once and show new activity. The first check establishes a baseline.
    Check {
        /// Save activity without sending desktop notifications
        #[arg(long)]
        no_notify: bool,
    },
    /// Check periodically until stopped
    Watch {
        /// Save activity without sending desktop notifications
        #[arg(long)]
        no_notify: bool,
    },
    /// List local unread items and their browser links
    List {
        #[arg(long)]
        json: bool,
    },
    /// Show the local unread count and grouped summary
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Clear the local inbox without marking anything read on a forge
    Clear,
    /// Preview a sample digest without network, credentials or state
    Demo {
        /// Also send the sample to the desktop
        #[arg(long)]
        notify: bool,
    },
}

fn check(store: &Store, config: &Config, send: bool, print: bool) -> Result<bool> {
    let report = store.update(|state| poll::poll(config, state))?;
    let by = config.notifications.group_by;
    if print {
        for error in &report.errors {
            eprintln!("forge-digest: {error}");
        }
        if !report.items.is_empty() {
            println!("{}", digest::summary(&report.items, by));
        } else if report.errors.is_empty() {
            println!("No new activity.");
        }
    } else if !report.errors.is_empty() {
        eprintln!("forge-digest: polling failed for one or more sources; run check for details");
    }
    if send {
        let popup = config.popup_items(report.items);
        digest::notify(&popup, by).context("activity saved locally; use list to read it")?;
    }
    Ok(report.errors.is_empty())
}

fn run(cli: Cli) -> Result<bool> {
    if let Command::Demo { notify } = cli.command {
        let sample = digest::demo();
        println!("{}", digest::summary(&sample, GroupBy::Repository));
        if notify {
            digest::notify(&sample, GroupBy::Repository)?;
        }
        return Ok(true);
    }
    let store = Store(match cli.state_dir {
        Some(path) => path,
        None => xdg("XDG_STATE_HOME", ".local/state")?,
    });
    match cli.command {
        Command::Check { no_notify } => {
            return check(
                &store,
                &Config::load(cli.config.as_deref())?,
                !no_notify,
                true,
            );
        }
        Command::Watch { no_notify } => {
            let config = Config::load(cli.config.as_deref())?;
            loop {
                if let Err(error) = check(&store, &config, !no_notify, false) {
                    eprintln!("forge-digest: {error:#}");
                }
                std::thread::sleep(Duration::from_secs(config.interval));
            }
        }
        Command::List { json } => {
            let state = store.load()?;
            if json {
                println!("{}", serde_json::to_string(&state.unread)?);
            } else {
                println!("{}", digest::list(&state.unread, state.group_by));
            }
        }
        Command::Status { json } => {
            let state = store.load()?;
            let unread = state.unread.len();
            let summary = digest::summary(&state.unread, state.group_by);
            if json {
                println!("{}", json!({ "unread": unread, "summary": summary }));
            } else {
                println!("{unread} unread");
                if unread > 0 {
                    println!("{summary}");
                }
            }
        }
        Command::Clear => {
            let count = store.update(|state| {
                let count = state.unread.len();
                state.unread.clear();
                count
            })?;
            let noun = if count == 1 { "item" } else { "items" };
            println!("Cleared {count} local {noun}.");
        }
        Command::Demo { .. } => unreachable!(),
    }
    Ok(true)
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("forge-digest: {error:#}");
            ExitCode::FAILURE
        }
    }
}
