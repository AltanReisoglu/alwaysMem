//! Lives through a recorded run once more, to see where the memory would have spoken up. It changes no memory.
//!
//! It reads lines of `alwaysmem agent`, with the moment in `moment`, and the transcripts of Claude Code.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, process};

use alwaysmem_core::{Errand, Hints, Input, Moment, Plan, Purse, Store};
use clap::Args;
use serde_json::{Value, json};

use crate::hook::tool_step;
use crate::model::millionths;
use crate::watch::{Settings, dollars};
use crate::{Result, watch};

#[derive(Args)]
pub struct Replay {
    /// Lines of `alwaysmem agent` with the moment in `moment`, or a transcript of Claude Code
    file: PathBuf,
    /// Let the second agent read along too. It asks models, and that costs money
    #[arg(long)]
    pub watch: bool,
    /// The most that it may spend here, in dollars
    #[arg(long, default_value_t = 0.5, requires = "watch")]
    most: f64,
    /// Keep the memory that comes of it in this folder, which must not be there yet
    #[arg(long)]
    keep: Option<PathBuf>,
}

/// A memory that is gone when this ends.
pub struct Passing(pub PathBuf);

impl Passing {
    pub fn new(name: &str) -> Passing {
        Passing(env::temp_dir().join(format!("alwaysmem-{name}-{}", process::id())))
    }
}

impl Drop for Passing {
    fn drop(&mut self) {
        _ = fs::remove_dir_all(&self.0);
    }
}

/// `settings` are those of the second agent, if it reads along.
pub fn run(asked: &Replay, settings: Option<&Settings>, hints: Hints) -> Result<()> {
    let passing;
    let folder = match &asked.keep {
        Some(folder) if folder.exists() => {
            return Err(format!("{} is there already", folder.display()).into());
        }
        Some(folder) => folder,
        None => {
            passing = Passing::new("replay");
            &passing.0
        }
    };
    // Until a line says when it was, it is now.
    let now = Arc::new(AtomicU64::new(0));
    let time = now.clone();
    let clock = move || match time.load(Ordering::SeqCst) {
        0 => match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(since) => u64::try_from(since.as_millis()).unwrap_or(u64::MAX),
            Err(_) => 0,
        },
        at => at,
    };
    let mut store = Store::open_with(folder, Box::new(clock))?;
    let plan = settings.map(|settings| Plan {
        since: 0,
        purse: Purse {
            money: millionths(asked.most),
            looks: u64::MAX,
        },
        patience: 0,
        ..settings.plan_if_on()
    });
    store.set_hints(Hints {
        hide_one_in: 0,
        ..hints
    });
    let mut transcript = Transcript::default();
    let mut steps: HashMap<String, usize> = HashMap::new();
    let mut told: BTreeMap<&str, usize> = BTreeMap::new();
    let mut skipped = 0;
    for line in BufReader::new(File::open(&asked.file)?).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(mut line) = serde_json::from_str::<Value>(&line) else {
            skipped += 1;
            continue;
        };
        let at = line.as_object_mut().and_then(|line| line.remove("at"));
        if let Some(at) = at.and_then(|at| at.as_u64()) {
            now.store(at, Ordering::SeqCst);
        }
        let moments = match line.get("moment") {
            Some(_) => vec![read(line)?],
            None => transcript.read(&line),
        };
        for (moment, input) in moments {
            let session = input.session.clone().unwrap_or_default();
            let step = steps.entry(session.clone()).or_default();
            *step += usize::from(moment == Moment::After);
            let answer = store.moment(moment, input)?;
            if let Some(hint) = answer.hint {
                *told.entry(hint.rule.name()).or_default() += 1;
                let text = match moment {
                    // The rest of the packet has nothing to do with it.
                    Moment::Wake => answer
                        .context
                        .lines()
                        .find(|line| line.starts_with("[alwaysmem]")),
                    _ => Some(answer.context.as_str()),
                };
                println!(
                    "{session} step {step}: {} ({} times)\n  {}",
                    hint.rule.name(),
                    hint.times,
                    text.unwrap_or_default().replace('\n', "\n  ")
                );
            }
            // Here the agent waits for the second one, which it doesn't do in real life.
            if let (Some(plan), Some(settings)) = (&plan, settings) {
                for errand in [Errand::Write, Errand::Speak] {
                    while let Some(question) = store.next_look(plan, errand)? {
                        watch::ask(&mut store, settings, &question)?;
                    }
                }
            }
        }
    }
    let all: usize = steps.values().sum();
    println!(
        "{} runs with {all} steps, {skipped} lines skipped",
        steps.len()
    );
    for (rule, times) in &told {
        println!("{rule}: {times}");
    }
    let sum: usize = told.values().sum();
    println!("one hint in {:.0} steps", all as f64 / sum.max(1) as f64);
    if plan.is_some() {
        let looks = store.looks(usize::MAX)?;
        let spent = looks.iter().map(|look| look.spent).sum();
        println!(
            "the second agent looked {} times for {}",
            looks.len(),
            dollars(spent)
        );
    }
    Ok(())
}

/// A line of `alwaysmem agent` with the moment in `moment`.
pub fn read(mut line: Value) -> Result<(Moment, Input)> {
    let moment = line
        .as_object_mut()
        .and_then(|fields| fields.remove("moment"));
    let moment = match moment.as_ref().and_then(Value::as_str) {
        Some("wake") => Moment::Wake,
        Some("message") => Moment::Message,
        Some("before") => Moment::Before,
        Some("after") => Moment::After,
        Some("end") => Moment::End,
        _ => return Err("`moment` is wake, message, before, after or end".into()),
    };
    Ok((moment, serde_json::from_value(line)?))
}

/// What a transcript of Claude Code has told so far.
#[derive(Default)]
struct Transcript {
    /// The tool and the input of the calls that have no result yet.
    calls: HashMap<String, (String, Value)>,
}

impl Transcript {
    fn read(&mut self, line: &Value) -> Vec<(Moment, Input)> {
        let base = Input {
            project: line["cwd"].as_str().map(str::to_owned),
            session: line["sessionId"].as_str().map(str::to_owned),
            agent: line["agentId"].as_str().map(str::to_owned),
            ..Input::default()
        };
        if line["subtype"] == "compact_boundary" {
            let source = Some("compact".to_owned());
            return vec![(Moment::Wake, Input { source, ..base })];
        }
        let content = &line["message"]["content"];
        let is_user =
            line["type"] == "user" && line["isMeta"] != true && line["isCompactSummary"] != true;
        if let (true, Some(text)) = (is_user, content.as_str()) {
            let text = Some(text.to_owned());
            return vec![(Moment::Message, Input { text, ..base })];
        }
        let mut moments = Vec::new();
        for block in content.as_array().into_iter().flatten() {
            let text = |field: &str| block[field].as_str().unwrap_or_default().to_owned();
            let step = |tool: &str, input: &Value, is_over| Input {
                project: base.project.clone(),
                session: base.session.clone(),
                agent: base.agent.clone(),
                ..tool_step(tool, input, is_over)
            };
            if block["type"] == "tool_use" {
                let (tool, input) = (text("name"), block["input"].clone());
                if tool.contains("alwaysmem__") {
                    continue;
                }
                let mut before = step(&tool, &input, false);
                before.call = Some(text("id"));
                moments.push((Moment::Before, before));
                self.calls.insert(text("id"), (tool, input));
            } else if block["type"] == "tool_result"
                && let Some((tool, input)) = self.calls.remove(&text("tool_use_id"))
            {
                let mut after = step(&tool, &input, true);
                after.call = Some(text("tool_use_id"));
                after.ok = Some(block["is_error"] != true);
                after.output = block["content"].clone();
                moments.push((Moment::After, after));
            } else if block["type"] == "text" && is_user {
                let message = json!({"project": base.project, "session": base.session, "agent": base.agent,
                    "text": text("text")});
                moments.extend(
                    serde_json::from_value(message)
                        .ok()
                        .map(|input| (Moment::Message, input)),
                );
            }
        }
        moments
    }
}
