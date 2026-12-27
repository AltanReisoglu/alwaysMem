//! Runs the second agent: which model it asks, how much that may cost, and the process that it lives in.
//!
//! The hooks start that process when there is none, and it ends on its own once nothing has happened for a while. So
//! nobody has to install a service, and nothing runs while no agent does.

use std::env;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use alwaysmem_core::{
    Began, Context, Errand, Open, Plan, Problem, Purse, Question, Reader, Store, Strength, Why,
    clock,
};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::model::{Model, millionths};
use crate::{Result, show};

/// The settings, in the folder of the memory.
const FILE: &str = "watcher.json";
/// Held by the process, so that there is only one.
const LOCK: &str = "watcher.lock";
/// How often the process looks for something new.
const PAUSE: Duration = Duration::from_millis(200);
/// It looks closer after this time, even if nothing seems new: money for a new day, or the end of a rest.
const LONG_PAUSE: Duration = Duration::from_secs(20);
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
        /// Also read what happened before it was turned on, bit by bit and within the same limit
        #[arg(long)]
        past: bool,
        /// What it may tell everybody of a talk with one person, such as "prices, opening hours". An empty text
        /// opens only what a person asks to tell everybody. Without this it opens nothing
        #[arg(long)]
        open: Option<String>,
        /// Whose word counts for everybody then, as their names stand in `--person`. By default everybody's
        #[arg(long, requires = "open")]
        open_from: Option<String>,
    },
    /// Stop it. What it wrote stays
    Off,
    /// Show what it does and what it has spent today
    Status,
    /// Show the latest looks and what came of them
    Log {
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
    },
    /// Ask both models one small question, to see whether they answer and what that costs
    Check,
    /// Read what there is to read, here and now, and end
    Now,
    /// Read along until nothing has happened for a while. The hooks start this on their own
    Run,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub on: bool,
    pub daily_usd: f64,
    #[serde(default = "most_looks")]
    pub daily_looks: u64,
    /// Nothing that happened up to this event is read. It is the last one from when this was turned on.
    #[serde(default)]
    pub since: u64,
    /// Whether it tells an agent what that one overlooks.
    #[serde(default = "yes")]
    pub hints: bool,
    /// Whether it writes down what will be needed later.
    #[serde(default = "yes")]
    pub notes: bool,
    /// Which model does that.
    #[serde(default)]
    pub writer: Writer,
    /// What of a talk with one person it may tell everybody. Without it, nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<Open>,
    /// How long the first agent waits before work that others will notice.
    #[serde(default = "patience")]
    pub patience_seconds: f64,
    /// The process ends once nothing has happened for this long.
    #[serde(default = "idle_minutes")]
    pub idle_minutes: f64,
    /// Reads along and decides whether something is worth a second look.
    pub small: Model,
    /// Writes what the first agent gets to read. It should be as strong as that one.
    pub strong: Model,
}

fn most_looks() -> u64 {
    MOST_LOOKS
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Writer {
    #[default]
    Small,
    Strong,
}

fn yes() -> bool {
    true
}

fn patience() -> f64 {
    4.5
}

fn idle_minutes() -> f64 {
    10.0
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            on: false,
            daily_usd: 0.25,
            daily_looks: MOST_LOOKS,
            since: 0,
            hints: true,
            notes: true,
            writer: Writer::Small,
            open: None,
            patience_seconds: patience(),
            idle_minutes: idle_minutes(),
            small: Model::claude("claude-haiku-5-5", 0.02),
            strong: Model::claude("claude-sonnet-5-6", 0.1),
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

    /// What the store has to know, or `None` if the second agent is off.
    fn plan(&self) -> Option<Plan> {
        self.on.then(|| self.plan_if_on())
    }

    pub fn plan_if_on(&self) -> Plan {
        let reader = |model: &Model| Reader {
            name: model.name(),
            most: model.most(),
        };
        Plan {
            since: self.since,
            purse: self.purse(),
            small: reader(&self.small),
            strong: reader(&self.strong),
            speaks: self.hints,
            open: self.open.clone(),
            writes: self.notes,
            writer: match self.writer {
                Writer::Small => Strength::Small,
                Writer::Strong => Strength::Strong,
            },
            patience: (self.patience_seconds.max(0.0) * 1000.0) as u64,
        }
    }

    pub fn model(&self, strength: Strength) -> &Model {
        match strength {
            Strength::Small => &self.small,
            Strength::Strong => &self.strong,
        }
    }
}

/// Gets the second agent going before an agent has its say, if it is on and isn't there yet.
pub fn attend(store: &mut Store) -> Result<()> {
    let plan = Settings::read(store.directory())?.plan();
    if plan.is_some() && lock(store.directory())?.is_some() {
        start(store.directory())?;
    }
    store.set_plan(plan);
    Ok(())
}

/// `None` if the process is there already.
fn lock(directory: &Path) -> Result<Option<File>> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(directory.join(LOCK))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

fn start(directory: &Path) -> Result<()> {
    let mut child = Command::new(env::current_exe()?)
        .arg("--dir")
        .arg(directory)
        .args(["watch", "run"])
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Whoever ends the hook doesn't end this.
        .process_group(0)
        .spawn()?;
    // A server lives longer than it, and has to notice that it ended.
    thread::spawn(move || child.wait());
    Ok(())
}

pub fn run(store: &mut Store, command: &WatchCommand) -> Result<()> {
    let directory = store.directory().to_owned();
    let mut settings = Settings::read(&directory)?;
    match command {
        WatchCommand::On {
            daily,
            past,
            open,
            open_from,
        } => {
            if let Some(daily) = daily {
                if !daily.is_finite() || *daily < 0.0 {
                    return Err("--daily takes dollars, such as 0.25".into());
                }
                settings.daily_usd = *daily;
            }
            if !settings.on {
                settings.since = store.last_event()?;
            }
            if *past {
                settings.since = 0;
            }
            if let Some(topics) = open {
                settings.open = Some(Open {
                    topics: list(topics),
                    from: open_from.as_deref().map(list).unwrap_or_default(),
                });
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
        WatchCommand::Log { limit } => {
            for look in store.looks(*limit)?.iter().rev() {
                println!("{}", show::look(look));
            }
        }
        WatchCommand::Now => {
            if !settings.on {
                return Err("the second agent is off. Turn it on with: alwaysmem watch on".into());
            }
            let Some(_lock) = lock(&directory)? else {
                println!("It is reading along already.");
                return Ok(());
            };
            store.settle_looks()?;
            let mut looks = 0;
            for errand in [Errand::Write, Errand::Speak] {
                while look(store, &settings, errand)? {
                    looks += 1;
                }
            }
            println!("looked {looks} times");
        }
        WatchCommand::Run => live(store, &directory)?,
        WatchCommand::Check => {
            for model in [&settings.small, &settings.strong] {
                println!("{}: {}", model.name(), check(store, &settings, model)?);
            }
        }
    }
    Ok(())
}

/// Lives until it is turned off, nothing has happened for a while, or there is a new version of the program.
fn live(store: &mut Store, directory: &Path) -> Result<()> {
    let mut held = lock(directory)?;
    for _ in 0..10 {
        if held.is_none() {
            // A hook that looks whether somebody is here holds it for an instant.
            thread::sleep(Duration::from_millis(10));
            held = lock(directory)?;
        }
    }
    let Some(_lock) = held else {
        return Ok(());
    };
    let program = env::current_exe().and_then(|path| Ok((path.clone(), inode(&path)?)));
    let is_current = || match &program {
        Ok((path, known)) => inode(path).is_ok_and(|now| now == *known),
        Err(_) => true,
    };
    store.settle_looks()?;
    // What the agent has to hear at once doesn't wait until something else is written down.
    thread::scope(|scope| {
        let writing = scope.spawn(|| {
            let mut store =
                crate::open(Some(directory.to_owned())).map_err(|error| error.to_string())?;
            attend_to(&mut store, Errand::Write, is_current).map_err(|error| error.to_string())
        });
        attend_to(store, Errand::Speak, is_current)?;
        Ok(writing.join().map_err(|_| "it broke down")??)
    })
}

/// Does one of its two jobs until there has been nothing to do for a while.
fn attend_to(store: &mut Store, errand: Errand, is_current: impl Fn() -> bool) -> Result<()> {
    let directory = store.directory().to_owned();
    let mut seen = None;
    let (mut changed, mut looked) = (Instant::now(), Instant::now());
    let mut idle = Duration::MAX;
    loop {
        let end = store.end_of_log()?;
        let is_new = seen != Some(end);
        if is_new || looked.elapsed() > LONG_PAUSE {
            let settings = Settings::read(&directory)?;
            if !settings.on || !is_current() {
                return Ok(());
            }
            let minutes = settings.idle_minutes.clamp(0.001, 1_440.0);
            idle = Duration::from_secs_f64(minutes * 60.0);
            seen = Some(end);
            while look(store, &settings, errand)? {
                // What it writes itself is no news.
                seen = Some(store.end_of_log()?);
            }
            looked = Instant::now();
            if is_new {
                changed = looked;
            }
        } else if changed.elapsed() > idle {
            return Ok(());
        } else {
            thread::sleep(PAUSE);
        }
    }
}

fn inode(path: &Path) -> io::Result<(u64, u64)> {
    let file = fs::metadata(path)?;
    Ok((file.dev(), file.ino()))
}

/// Looks once, if there is something to look at.
fn look(store: &mut Store, settings: &Settings, errand: Errand) -> Result<bool> {
    let Some(plan) = settings.plan() else {
        return Ok(false);
    };
    let Some(question) = store.next_look(&plan, errand)? else {
        return Ok(false);
    };
    ask(store, settings, &question)?;
    Ok(true)
}

pub fn ask(store: &mut Store, settings: &Settings, question: &Question) -> Result<()> {
    let asked = settings.model(question.strength).ask(
        &folder(store.directory())?,
        question.system,
        &question.schema,
        &question.text,
    );
    store.hear(question, asked.spent, asked.answer.as_ref())?;
    Ok(())
}

pub fn dollars(millionths: u64) -> String {
    format!("${:.4}", millionths as f64 / 1_000_000.0)
}

fn show(store: &mut Store, settings: &Settings) -> Result<()> {
    let is_there = settings.on && lock(store.directory())?.is_none();
    println!(
        "The second agent is {}.",
        match (settings.on, is_there) {
            (false, _) => "off",
            (true, true) => "on, and reads along right now",
            (true, false) => "on, and starts with the next step of an agent",
        }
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
            _ => Err(Problem {
                text: format!("it was asked for 17 + 25 and answered {answer}"),
                is_down: false,
            }),
        });
    store.end_look(began, asked.spent, answer.as_ref())?;
    let cost = match asked.spent {
        Some(spent) => dollars(spent),
        None => format!("at most {}, it doesn't say", dollars(model.most())),
    };
    Ok(match answer {
        Ok(_) => {
            store.finish_look(began)?;
            format!("works ({cost})")
        }
        Err(problem) => format!("doesn't work: {} ({cost})", problem.text),
    })
}

/// An empty place to ask from, so that a model with a mind of its own finds no project to look at.
fn folder(directory: &Path) -> Result<PathBuf> {
    let folder = directory.join("watcher");
    fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// The parts between the commas.
fn list(text: &str) -> Vec<String> {
    let parts = text.split(',').map(str::trim);
    parts
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}
