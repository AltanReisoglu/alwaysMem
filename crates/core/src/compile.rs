//! The one gate for what goes into an agent's context without anyone asking for it.
//!
//! It keeps back what was forgotten, what this run has in its context already, and most of what could be said:
//! an agent that is talked to all the time does no better than one that is left alone.

use std::hash::{BuildHasher, Hasher, RandomState};

use rusqlite::{Connection, OptionalExtension, params};

use crate::clock::local;
use crate::doubts::{doubts, mark};
use crate::error::Result;
use crate::event::{Context, Draft, Ref};
use crate::notes::{self, Note, Over, Scope};
use crate::reflex::{self, Finding, Hint, Rule};
use crate::speak;
use crate::store::{Store, Writer};
use crate::tasks;
use crate::trace::{Recorded, brief, cut};

pub(crate) const MOST_NOTES: usize = 5;
/// Longer notes are cut here.
const MOST_CHARACTERS: usize = 600;
const MOST_STEPS_NAMED: usize = 5;
/// The log names no more steps than this for one hint.
const MOST_STEPS_LOGGED: usize = 10;

/// Which hints the agent gets.
#[derive(Clone, Debug)]
pub struct Hints {
    /// One in so many is kept from the agent, by chance, to see how things go without it. 0 keeps none.
    pub hide_one_in: u64,
    pub skip: Vec<Rule>,
}

impl Default for Hints {
    fn default() -> Hints {
        Hints {
            hide_one_in: 5,
            skip: Vec::new(),
        }
    }
}

/// A hint, with its words. They are empty if it is kept from the agent.
pub(crate) struct Told {
    pub text: String,
    pub hint: Hint,
    pub keys: Vec<String>,
}

impl Draft {
    /// Notes in the log what the agent is told with this event.
    pub fn telling(&mut self, told: Told) -> Hint {
        self.hint = Some(told.hint.clone());
        if let Some(body) = &mut self.body {
            // They are made from the texts, so they have to go when those do.
            body.data["hint_keys"] = told.keys.into();
        }
        told.hint
    }
}

impl Store {
    pub fn set_hints(&mut self, hints: Hints) {
        self.hints = hints;
    }

    /// Notes that match, without those that this run has in its context already. Only the first ones will be told.
    pub(crate) fn unseen(&mut self, context: &Context, query: &str) -> Result<Vec<Note>> {
        let run = context.run();
        let now = self.now();
        self.read(|db| {
            let scope = Scope::Project(context.project.as_deref());
            let found = notes::search_notes(db, query, scope, now, Over::LeftOut, 4 * MOST_NOTES)?;
            let mut kept = Vec::new();
            for note in found {
                if !is_shown(db, &run, note.id)? {
                    kept.push(note);
                }
            }
            let told = kept.len().min(MOST_NOTES);
            mark(db, now, &mut kept[..told])?;
            Ok(kept)
        })
    }
}

fn is_shown(db: &Connection, run: &str, what: Ref) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM shown WHERE run = ?1 AND what = ?2)")?
        .query_row([run, &what.to_string()], |row| row.get(0))?)
}

/// Whether the agent has read this only a few steps ago, or has done or said what it comes from.
pub(crate) fn is_fresh(db: &Connection, context: &Context, what: &str) -> Result<bool> {
    let run = context.run_number();
    let shown: Option<u64> = db
        .prepare_cached("SELECT event FROM shown WHERE run = ?1 AND what = ?2")?
        .query_row([&context.run(), what], |row| row.get(0))
        .optional()?;
    let own: Option<u64> = db
        .prepare_cached(
            "SELECT max(id) FROM (
                SELECT id FROM event WHERE id = CAST(substr(?1, 3) AS INTEGER) AND ?1 GLOB 'k-*' AND run = ?2
                UNION ALL SELECT id FROM event WHERE subject = ?1 AND run = ?2 AND author = 'agent'
                UNION ALL SELECT event.id FROM link JOIN event ON event.id = CAST(substr(target, 3) AS INTEGER)
                WHERE origin = ?1 AND link.kind = 'source' AND target GLOB 'k-*' AND run = ?2)",
        )?
        .query_row(params![what, run], |row| row.get(0))?;
    match shown.max(own) {
        Some(event) => Ok(reflex::steps_since(db, run, event)? < reflex::STEPS_BETWEEN),
        None => Ok(false),
    }
}

/// A note in the middle of the work.
pub(crate) fn show(note: &Note) -> String {
    let mut text = note.text.clone();
    if let Some((end, _)) = text.char_indices().nth(MOST_CHARACTERS) {
        text.truncate(end);
        text.push_str("… (recall it for the rest)");
    }
    format!(
        "\n[{}] {} {}{}",
        note.id,
        crate::clock::day(note.updated_at),
        text,
        doubts(note)
    )
}

impl Writer<'_> {
    /// Picks what is worth saying now, if anything is.
    pub fn tell(
        &mut self,
        run: i64,
        context: &Context,
        mut found: Vec<Finding>,
    ) -> Result<Option<Told>> {
        let hints = self.hints().clone();
        found.retain(|finding| !hints.skip.contains(&finding.rule));
        let Some(finding) = reflex::choose(self.db(), run, found)? else {
            return Ok(None);
        };
        let held = hints.hide_one_in > 0 && chance().is_multiple_of(hints.hide_one_in);
        let text = if held {
            String::new()
        } else {
            match self.words(&finding, context)? {
                Some(text) => format!("[alwaysmem] {text}"),
                None => return Ok(None),
            }
        };
        let named = finding.steps.len().saturating_sub(MOST_STEPS_LOGGED);
        let about = match &finding.said {
            Some(said) => said.about.clone(),
            None => finding.steps[named..]
                .iter()
                .copied()
                .map(Ref::Event)
                .collect(),
        };
        Ok(Some(Told {
            text,
            hint: Hint {
                rule: finding.rule,
                times: finding.times,
                about,
                held,
                look: finding.said.as_ref().map(|said| said.look),
            },
            keys: finding.keys,
        }))
    }

    /// Says what happened, and leaves it to the agent what to make of it.
    fn words(&self, finding: &Finding, context: &Context) -> Result<Option<String>> {
        let times = finding.times;
        let steps = &finding.steps;
        let error = match finding.detail.as_str() {
            "" => String::new(),
            detail => format!(": {}", cut(detail, 200)),
        };
        Ok(Some(match finding.rule {
            Rule::Constraint => return Ok(None), // These are told by `remind`.
            Rule::Watcher => match &finding.said {
                Some(said) => speak::words(said),
                None => return Ok(None),
            },
            Rule::SameStep => format!(
                "This step has now failed {times} times in the same way{error}. No other step has changed anything in \
                 between ({}).",
                name(steps)
            ),
            Rule::SameResult if finding.lap == 1 => format!(
                "This step has now given the same result {times} times in a row ({}).",
                name(steps)
            ),
            Rule::SameResult => format!(
                "The last {} steps were the same {} steps {times} times over, with the same results each time (from {} on).",
                times * finding.lap,
                finding.lap,
                name(&steps[..1])
            ),
            Rule::SameError => {
                let mut text = format!(
                    "The same error has now come up {times} times{error}. It was first seen in {}.",
                    name(&steps[..1])
                );
                let latest = finding.tried.len().saturating_sub(MOST_STEPS_NAMED);
                let tried = self.recorded(&finding.tried[latest..])?;
                if !tried.is_empty() {
                    text.push_str(" Tried since then:");
                    text.extend(tried.iter().map(|step| format!("\n- {}", did(step))));
                }
                text
            }
            Rule::NeverWorked => {
                let latest: Vec<u64> = steps.last().copied().into_iter().collect();
                let Some(last) = self.recorded(&latest)?.pop() else {
                    return Ok(None); // It was forgotten.
                };
                let when = format!("{}, {}", last.id, local(last.at));
                if finding.detail.is_empty() {
                    format!(
                        "This step has failed all {times} times that it was tried in this project, and nothing has \
                         changed here since. The last time ({when}) it gave: {}",
                        brief(&last.step.output, 300)
                    )
                } else {
                    format!(
                        "`{}` was not found on this computer the last time that it was needed here ({when}), and \
                         nothing in memory says that it was installed since.",
                        finding.detail
                    )
                }
            }
            Rule::NoProgress => {
                let scope = Scope::Project(context.project.as_deref());
                let next = match tasks::open(self.db(), scope)?.first() {
                    Some(task) => format!(
                        " The next step that {} names is: {}",
                        task.id,
                        cut(&task.task.next, 300)
                    ),
                    None => String::new(),
                };
                format!(
                    "Your context has now been cut {times} times in a row without a new result, a new change or a new \
                     message in between (since {}).{next}",
                    name(steps)
                )
            }
        }))
    }
}

/// The latest of the steps.
fn name(steps: &[u64]) -> String {
    let latest = steps.len().saturating_sub(MOST_STEPS_NAMED);
    let names: Vec<String> = steps[latest..]
        .iter()
        .map(|step| format!("k-{step}"))
        .collect();
    let before = if latest > 0 { "…, " } else { "" };
    format!("{before}{}", names.join(", "))
}

fn did(step: &Recorded) -> String {
    let how = match step.ok {
        Some(false) => " (failed)",
        _ => "",
    };
    format!(
        "{} {}: {}{how}",
        step.id,
        step.step.tool.as_deref().unwrap_or("step"),
        brief(&step.step.input, 120)
    )
}

/// It decides what is hidden to measure, and what was hidden is in the log. So it need not be a good dice, only a
/// different one each time.
fn chance() -> u64 {
    RandomState::new().build_hasher().finish()
}
