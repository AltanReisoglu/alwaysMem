//! Runs the second agent: which model it asks, and how much that may cost.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use alwaysmem_core::{Began, Context, Purse, Store, Why, clock};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::Result;
use crate::model::{Model, millionths};

/// The settings, in the folder of the memory.
const FILE: &str = "watcher.json";
/// For models that don't say what they cost.
const MOST_LOOKS: u64 = 500;

#[derive(Subcommand)]
pub enum WatchCommand {
    /// Let a second agent read along, write down what is worth keeping, and speak up. It asks a model, and that costs
    /// money or a part of your plan
    On {
        /// The most that it may spend in a day, in dollars. With a subscription it is a part of your limits instead
        #[arg(long)]
        daily: Option<f64>,
    },
    /// Stop it. What it wrote stays
    Off,
    /// Show what it does and what it has spent today
    Status,
    /// Ask both models one small question, to see whether they answer and what that costs
    Check,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub on: bool,
    pub daily_usd: f64,
    #[serde(default = "most_looks")]
    pub daily_looks: u64,
    /// Reads along and decides whether something is worth a second look.
    pub small: Model,
    /// Writes what the first agent gets to read. It should be as strong as that one.
    pub strong: Model,
}

fn most_looks() -> u64 {
    MOST_LOOKS
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            on: false,
            daily_usd: 0.25,
            daily_looks: MOST_LOOKS,
            small: Model::claude("claude-haiku-5-5", 0.02),
            strong: Model::claude("claude-sonnet-5-6", 0.06),
        }
    }
}

impl Settings {
    fn path(directory: &Path) -> PathBuf {
        directory.join(FILE)
    }

    /// Without a file nobody has turned it on yet.
    pub fn read(directory: &Path) -> Result<Settings> {
        let path = Settings::path(directory);
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| format!("{}: {error}", path.display()).into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(error) => Err(error.into()),
        }
    }

    fn write(&self, directory: &Path) -> Result<()> {
        // Never half of it, since a hook can read it at any moment.
        let path = Settings::path(directory);
        let new = path.with_extension("json.new");
        fs::write(&new, serde_json::to_string_pretty(self)? + "\n")?;
        fs::rename(&new, &path)?;
        Ok(())
    }

    fn purse(&self) -> Purse {
        Purse {
            money: millionths(self.daily_usd),
            looks: self.daily_looks,
        }
    }
}

pub fn run(store: &mut Store, command: &WatchCommand) -> Result<()> {
    let directory = store.directory().to_owned();
    let mut settings = Settings::read(&directory)?;
    match command {
        WatchCommand::On { daily } => {
            if let Some(daily) = daily {
                if !daily.is_finite() || *daily < 0.0 {
                    return Err("--daily takes dollars, such as 0.25".into());
                }
                settings.daily_usd = *daily;
            }
            settings.on = true;
            settings.write(&directory)?;
            println!(
                "The second agent is on. It spends at most ${} a day, with {} and {}.\n\
                 What your agents do from now on goes to these models. To change them, edit {}.",
                settings.daily_usd,
                settings.small.name(),
                settings.strong.name(),
                Settings::path(&directory).display()
            );
        }
        WatchCommand::Off => {
            settings.on = false;
            settings.write(&directory)?;
            println!("The second agent is off.");
        }
        WatchCommand::Status => show(store, &settings)?,
        WatchCommand::Check => {
            for model in [&settings.small, &settings.strong] {
                println!("{}: {}", model.name(), check(store, &settings, model)?);
            }
        }
    }
    Ok(())
}

fn dollars(millionths: u64) -> String {
    format!("${:.4}", millionths as f64 / 1_000_000.0)
}

fn show(store: &mut Store, settings: &Settings) -> Result<()> {
    println!(
        "The second agent is {}.",
        if settings.on { "on" } else { "off" }
    );
    println!(
        "models: {}, {}",
        settings.small.name(),
        settings.strong.name()
    );
    let spending = store.spending()?;
    println!(
        "today: {} of ${} spent, in {} looks",
        dollars(spending.money),
        settings.daily_usd,
        spending.looks
    );
    if let Some(problem) = spending.problem {
        println!(
            "{} looks failed, the last one with: {problem}",
            spending.failed
        );
    }
    if let Some(until) = spending.resting {
        println!("It tries again at {}.", clock::local(until));
    }
    Ok(())
}

/// Works even while the second agent is off, but never spends more than it may.
fn check(store: &mut Store, settings: &Settings, model: &Model) -> Result<String> {
    let began = store.begin_look(
        &Context::default(),
        Why::Check,
        &model.name(),
        model.most(),
        &settings.purse(),
    )?;
    let began = match began {
        Began::Go(began) => began,
        Began::Spent => return Ok("not asked, since the limit for today is reached".to_owned()),
        Began::Resting(until) => {
            return Ok(format!(
                "not asked, since it failed lately. It may be asked again at {}",
                clock::local(until)
            ));
        }
    };
    let schema = json!({"type": "object", "properties": {"sum": {"type": "integer"}}, "required": ["sum"],
        "additionalProperties": false});
    let asked = model.ask(
        &folder(store.directory())?,
        "You add numbers.",
        &schema,
        "What is 17 + 25?",
    );
    let answer = asked
        .answer
        .and_then(|answer| match answer["sum"].as_i64() {
            Some(42) => Ok(answer),
            _ => Err(format!("it was asked for 17 + 25 and answered {answer}")),
        });
    store.end_look(began, asked.spent, answer.as_ref().map_err(String::as_str))?;
    let cost = match asked.spent {
        Some(spent) => dollars(spent),
        None => format!("at most {}, it doesn't say", dollars(model.most())),
    };
    Ok(match answer {
        Ok(_) => {
            store.finish_look(began)?;
            format!("works ({cost})")
        }
        Err(problem) => format!("doesn't work: {problem} ({cost})"),
    })
}

/// An empty place to ask from, so that a model with a mind of its own finds no project to look at.
fn folder(directory: &Path) -> Result<PathBuf> {
    let folder = directory.join("watcher");
    fs::create_dir_all(&folder)?;
    Ok(folder)
}
