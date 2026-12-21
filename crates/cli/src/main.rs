//! `alwaysmem`: memory that outlives a session, for people at a terminal and for agents over MCP.

mod hook;
mod mcp;

use std::env;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

use alwaysmem_core::{Added, Memory, Scope, Store};
use clap::{Parser, Subcommand};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Parser)]
#[command(
    version,
    about = "Memory that outlives a session, for you and for your agents"
)]
struct Arguments {
    /// The folder that holds the memories [default: $XDG_DATA_HOME/alwaysmem or ~/.local/share/alwaysmem]
    #[arg(long, env = "ALWAYSMEM_DIR", global = true)]
    dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Save a memory for this project
    Add {
        text: String,
        /// A word to find it by. Repeat it for more
        #[arg(short, long = "tag")]
        tags: Vec<String>,
        /// Save it for every project
        #[arg(short, long)]
        global: bool,
    },
    /// Find memories of this project and global ones
    Search {
        query: String,
        #[arg(short, long, default_value_t = 8)]
        limit: usize,
        /// Look in every project
        #[arg(short, long)]
        all: bool,
    },
    /// Show the latest memories
    List {
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
        /// Look in every project
        #[arg(short, long)]
        all: bool,
    },
    /// Replace a memory's text
    Update {
        #[arg(value_parser = parse_id)]
        id: u64,
        text: String,
    },
    /// Hide a memory. Its text stays on disk until `compact`
    Forget {
        #[arg(value_parser = parse_id)]
        id: u64,
    },
    /// Erase forgotten and replaced text from the file
    Compact,
    /// Serve the memories to an agent over MCP, on standard input and output
    Serve,
    /// Answer a SessionStart or UserPromptSubmit hook of Claude Code with memories
    Hook,
}

fn main() -> ExitCode {
    match run(Arguments::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("alwaysmem: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: Arguments) -> Result<()> {
    let directory = match arguments.dir {
        Some(directory) => directory,
        None => default_directory()?,
    };
    let mut store = Store::open(directory)?;
    if !store.damaged().is_empty() {
        eprintln!(
            "alwaysmem: skipping lines of {} that can't be read: {:?}",
            store.path().display(),
            store.damaged()
        );
    }
    let project = project();
    let scope = |all| {
        if all {
            Scope::Everything
        } else {
            Scope::Project(project.as_deref())
        }
    };
    match arguments.command {
        Command::Add { text, tags, global } => {
            let project = if global { None } else { project.as_deref() };
            println!("{}", describe_added(store.add(&text, &tags, project)?));
        }
        Command::Search { query, limit, all } => {
            println!("{}", show(&store.search(&query, scope(all), limit)?))
        }
        Command::List { limit, all } => println!("{}", show(&store.recent(scope(all), limit)?)),
        Command::Update { id, text } => {
            store.update(id, &text)?;
            println!("updated m{id}");
        }
        Command::Forget { id } => {
            store.forget(id)?;
            println!("forgot m{id}");
        }
        Command::Compact => {
            store.compact()?;
            println!("compacted {}", store.path().display());
        }
        Command::Hook => {
            if let Some(answer) = hook::answer(&mut store, scope(false), io::stdin())? {
                println!("{answer}");
            }
        }
        Command::Serve => mcp::serve(store, project)?,
    }
    Ok(())
}

fn default_directory() -> Result<PathBuf> {
    let absolute = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let data = absolute("XDG_DATA_HOME").or_else(|| Some(absolute("HOME")?.join(".local/share")));
    Ok(data
        .ok_or("set ALWAYSMEM_DIR, since HOME isn't set")?
        .join("alwaysmem"))
}

/// The root of the Git repository that we are in, or else the current folder.
fn project() -> Option<String> {
    let start = env::var_os("CLAUDE_PROJECT_DIR")
        .map(PathBuf::from)
        .or_else(|| env::current_dir().ok())?;
    let start = start.canonicalize().ok()?;
    let root = start
        .ancestors()
        .find(|folder| folder.join(".git").exists())
        .unwrap_or(&start);
    Some(root.to_string_lossy().into_owned())
}

/// Reads `m12`, or just `12`.
fn parse_id(text: &str) -> std::result::Result<u64, String> {
    text.strip_prefix('m')
        .unwrap_or(text)
        .parse()
        .map_err(|_| format!("{text:?} is no id. Ids look like m12"))
}

fn describe_added(added: Added) -> String {
    match added {
        Added::New(id) => format!("saved as m{id}"),
        Added::Existing(id) => format!("already saved as m{id}"),
    }
}

fn show(memories: &[Memory]) -> String {
    if memories.is_empty() {
        return "no memories found".to_owned();
    }
    let show_one = |memory: &Memory| {
        let project = memory.project.as_deref().unwrap_or("global");
        let tags: String = memory.tags.iter().map(|tag| format!(" #{tag}")).collect();
        format!(
            "[m{}] {} {project}{tags}\n{}",
            memory.id,
            date(memory.updated_at),
            memory.text
        )
    };
    memories
        .iter()
        .map(show_one)
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The UTC date, by Howard Hinnant's `civil_from_days`.
fn date(milliseconds: u64) -> String {
    let days = milliseconds / 86_400_000 + 719_468; // Since March 1 of year 0.
    let (era, day_of_era) = (days / 146_097, days % 146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    let year = era * 400 + year_of_era + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        for (seconds, wanted) in [
            (0, "1970-01-01"),
            (951_782_399, "2000-02-28"),
            (951_782_400, "2000-02-29"),
            (951_868_800, "2000-03-01"),
            (1_735_689_599, "2024-12-31"),
            (1_735_689_600, "2025-01-01"),
        ] {
            assert_eq!(date(seconds * 1000), wanted);
        }
    }

    #[test]
    fn ids() {
        assert_eq!((parse_id("m12"), parse_id("12")), (Ok(12), Ok(12)));
        assert!(parse_id("x12").is_err() && parse_id("m").is_err() && parse_id("-1").is_err());
    }
}
