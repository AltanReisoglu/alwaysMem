//! What the links between things are good for: five questions, answered without a model and in two steps at most.
//!
//! For anything else the search is just as good. A link that a model has only proposed says so, and what isn't there
//! isn't guessed.

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::doubts::{doubts, mark};
use crate::error::{Error, Result};
use crate::event::{Context, Ref};
use crate::notes::{self, Note, NoteKind, Scope};
use crate::people;
use crate::rules::fits_path;
use crate::store::Store;
use crate::tasks;
use crate::trace::{cut, file};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    /// Why it was decided, and what that rests on.
    Why,
    /// What was concluded from a step, a file or a note.
    RestsOn,
    /// The constraints and decisions that matter for a file.
    About,
    /// Every constraint that holds.
    Constraints,
    /// The decisions that nobody gave a reason for.
    Unexplained,
}

/// Something that belongs to the answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Found {
    /// Such as `n-12`, `k-12` or `file:/full/path`.
    pub what: String,
    pub text: String,
    /// How it goes together with what was asked about.
    pub how: String,
}

impl Store {
    /// `what` is a number such as n-12, or for some questions the path of a file. The answer is all that there is.
    pub fn ask(&mut self, context: &Context, ask: Ask, what: Option<&str>) -> Result<Vec<Found>> {
        let project = context.project.as_deref();
        let scope = Scope::Project(project);
        let now = self.now();
        let what = what.map(str::trim).filter(|what| !what.is_empty());
        let need = |example: &str| {
            what.ok_or_else(|| {
                Error::Invalid(format!("say in `what` about what, such as {example}"))
            })
        };
        match ask {
            Ask::Why => {
                let what = need("n-12")?;
                self.why(what)
            }
            Ask::RestsOn => {
                let what = need("k-12, n-12 or src/main.rs")?;
                self.read(|db| resting_on(db, now, what, project))
            }
            Ask::About => {
                let what = need("src/main.rs")?;
                let preferences = self.preferences_with_steps();
                let mut found = self.read(|db| about(db, now, what, scope, project))?;
                for rule in preferences {
                    if rule.problem.is_none() && fits_path(what, &rule.when) {
                        found.push(Found {
                            what: "preferences".to_owned(),
                            text: rule.text,
                            how: format!("the user wants it with `{}`", rule.when),
                        });
                    }
                }
                Ok(found)
            }
            Ask::Constraints => self.read(|db| {
                let mut notes = notes::of_kind(db, scope, NoteKind::Constraint, now, usize::MAX)?;
                mark(db, now, &mut notes)?;
                Ok(notes.iter().map(|note| tell(note, by(note))).collect())
            }),
            Ask::Unexplained => self.read(|db| {
                let mut notes = notes::of_kind(db, scope, NoteKind::Decision, now, usize::MAX)?;
                notes.retain(|note| note.reason.is_none());
                mark(db, now, &mut notes)?;
                Ok(notes.iter().map(|note| tell(note, by(note))).collect())
            }),
        }
    }

    fn why(&mut self, name: &str) -> Result<Vec<Found>> {
        let what: Ref = name.parse().map_err(|_| {
            Error::Invalid(format!(
                "{name} is no note and no task. They look like n-12 and g-12"
            ))
        })?;
        let now = self.now();
        let (mut found, sources) = self.read(|db| match what {
            Ref::Task(_) => {
                let task = tasks::heard(db, what)?;
                let text = |how: &str, text: &str| Found {
                    what: what.to_string(),
                    text: text.to_owned(),
                    how: how.to_owned(),
                };
                let mut found = vec![
                    text("the goal", &task.task.goal),
                    text("the purpose", &task.task.purpose),
                ];
                let requirements = task.task.requirements.iter();
                found.extend(requirements.map(|each| text("a requirement", each)));
                Ok((found, sources_of(db, what)?))
            }
            _ => {
                let mut note = [notes::current(db, what)?];
                mark(db, now, &mut note)?;
                let [note] = note;
                let mut found = vec![tell(&note, by(&note))];
                let reason = match &note.reason {
                    Some(reason) => reason.clone(),
                    None if note.kind == NoteKind::Decision => {
                        "nobody has written down why".to_owned()
                    }
                    None => String::new(),
                };
                for (text, how) in [
                    (Some(reason).filter(|reason| !reason.is_empty()), "the reason"),
                    (note.condition.clone(), "it only holds under this condition"),
                ] {
                    found.extend(text.map(|text| Found {
                        what: what.to_string(),
                        text,
                        how: how.to_owned(),
                    }));
                }
                // What it depends on, and what it took the place of.
                let mut statement = db.prepare_cached(
                    "SELECT target, kind FROM link WHERE origin = ?1
                     AND kind IN ('depends_on?', 'affects?', 'supersedes', 'supersedes?', 'contradicts?')
                     ORDER BY kind, target",
                )?;
                let rows = statement.query_map([what.to_string()], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (target, kind) = row?;
                    let how = match kind.as_str() {
                        "depends_on?" => "a model thinks that it depends on this",
                        "affects?" => "a model thinks that it matters for this",
                        "supersedes" => "it took the place of this",
                        "supersedes?" => "a model thinks that it took the place of this",
                        _ => "a model thinks that both can't be true",
                    };
                    found.extend(name_it(db, now, &target, how)?);
                }
                Ok((found, note.sources))
            }
        })?;
        let numbers: Vec<u64> = sources
            .iter()
            .filter_map(|source| match source {
                Ref::Event(number) => Some(*number),
                _ => None,
            })
            .collect();
        for step in self.recorded(&numbers, usize::MAX)? {
            found.push(Found {
                what: step.id.to_string(),
                text: step.line(400),
                how: "a source".to_owned(),
            });
        }
        // A step was done for something, and that is often the real reason.
        let tasks = self.read(|db| {
            let mut tasks: Vec<Found> = Vec::new();
            for source in &sources {
                for task in targets(db, &source.to_string(), "part_of")? {
                    if task != name && !tasks.iter().any(|known| known.what == task) {
                        let how = format!("{source} was a part of it");
                        tasks.extend(name_it(db, now, &task, &how)?);
                    }
                }
            }
            Ok(tasks)
        })?;
        found.extend(tasks);
        Ok(found)
    }
}

fn by(note: &Note) -> String {
    match &note.when {
        Some(when) => format!("by the {}, and it goes with `{when}`", note.by.name()),
        None => format!("by the {}", note.by.name()),
    }
}

fn tell(note: &Note, how: String) -> Found {
    let condition = match &note.condition {
        Some(condition) => format!(" (holds: {condition})"),
        None => String::new(),
    };
    Found {
        what: note.id.to_string(),
        text: format!(
            "{}: {}{condition}{}",
            note.kind.name(),
            note.text,
            doubts(note)
        ),
        how,
    }
}

/// What this is, if whoever is listening may hear of it and it still holds. A file is its own name.
fn name_it(db: &Connection, now: u64, what: &str, how: &str) -> Result<Option<Found>> {
    let text = match what.parse::<Ref>() {
        Ok(id @ Ref::Note(_)) => {
            let note = match notes::current(db, id) {
                Ok(note) => note,
                Err(error) if error.is_refusal() => return Ok(None),
                Err(error) => return Err(error),
            };
            let mut note = [note];
            mark(db, now, &mut note)?;
            return Ok(Some(tell(&note[0], how.to_owned())));
        }
        Ok(id @ Ref::Task(_)) => match tasks::heard(db, id) {
            Ok(task) => format!(
                "task: {} (for: {})",
                cut(&task.task.goal, 300),
                cut(&task.task.purpose, 300)
            ),
            Err(error) if error.is_refusal() => return Ok(None),
            Err(error) => return Err(error),
        },
        Ok(id) if people::is_kept(db, id)? => return Ok(None),
        _ => String::new(),
    };
    Ok(Some(Found {
        what: what.to_owned(),
        text,
        how: how.to_owned(),
    }))
}

fn targets(db: &Connection, origin: &str, kind: &str) -> Result<Vec<String>> {
    let mut statement = db.prepare_cached(
        "SELECT target FROM link WHERE origin = ?1 AND kind = ?2 ORDER BY target",
    )?;
    let rows = statement.query_map([origin, kind], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn sources_of(db: &Connection, what: Ref) -> Result<Vec<Ref>> {
    let sources = targets(db, &what.to_string(), "source")?;
    let mut sources: Vec<Ref> = sources
        .iter()
        .filter_map(|what| what.parse().ok())
        .collect();
    sources.sort();
    Ok(sources)
}

/// Every note, task or obligation that comes from this, or that would need another look if it changed.
fn resting_on(db: &Connection, now: u64, what: &str, project: Option<&str>) -> Result<Vec<Found>> {
    let (what, is_file) = match what.parse::<Ref>() {
        Ok(id) if people::is_kept(db, id)? => return Err(Error::NotFound(id)),
        Ok(id) => (id.to_string(), false),
        Err(_) => (path(what, project), true),
    };
    let mut found: Vec<Found> = Vec::new();
    let mut take = |origin: &str, how: String| -> Result<()> {
        if !found.iter().any(|known| known.what == origin) {
            found.extend(name_it(db, now, origin, &how)?);
        }
        Ok(())
    };
    let mut statement = db.prepare_cached(
        "SELECT origin, kind FROM link WHERE target = ?1 AND kind IN ('source', 'depends_on?') ORDER BY kind DESC, origin",
    )?;
    let rows = statement.query_map([&what], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (origin, kind) = row?;
        let how = match kind.as_str() {
            "source" => "this is its source",
            _ => "a model thinks that it depends on this",
        };
        take(&origin, how.to_owned())?;
    }
    if is_file {
        // Notes come from steps, and the steps know the files.
        let mut statement = db.prepare_cached(
            "SELECT DISTINCT note.origin, step.origin, step.kind FROM link AS step
             JOIN link AS note ON note.target = step.origin AND note.kind = 'source'
             JOIN heard_event ON step.origin = 'k-' || heard_event.id
             WHERE step.target = ?1 AND step.kind IN ('read', 'wrote') ORDER BY heard_event.id DESC, note.origin",
        )?;
        let rows = statement.query_map([&what], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (origin, step, kind) = row?;
            take(&origin, format!("it comes from {step}, which {kind} this"))?;
        }
    }
    Ok(found)
}

/// The constraints and decisions that go with a file, those that are surest first.
fn about(
    db: &Connection,
    now: u64,
    what: &str,
    scope: Scope,
    project: Option<&str>,
) -> Result<Vec<Found>> {
    let name = path(what, project);
    let full = name.strip_prefix("file:").unwrap_or(&name);
    let mut notes = notes::of_kind(db, scope, NoteKind::Constraint, now, usize::MAX)?;
    notes.extend(notes::of_kind(
        db,
        scope,
        NoteKind::Decision,
        now,
        usize::MAX,
    )?);
    mark(db, now, &mut notes)?;
    let short = full.rsplit('/').next().unwrap_or(full);
    let mut linked = db.prepare_cached(
        "SELECT kind FROM link WHERE origin = ?1 AND target = ?2 AND kind IN ('affects?', 'depends_on?')",
    )?;
    let mut from = db.prepare_cached(
        "SELECT step.origin FROM link AS note JOIN link AS step ON step.origin = note.target
         JOIN heard_event ON step.origin = 'k-' || heard_event.id
         WHERE note.origin = ?1 AND note.kind = 'source' AND step.target = ?2 AND step.kind IN ('read', 'wrote')
         LIMIT 1",
    )?;
    let mut found: Vec<(u8, Found)> = Vec::new();
    for note in &notes {
        let id = note.id.to_string();
        let says = |text: &str| {
            let ends = |c: char| c.is_whitespace() || "\"'`()[]{}<>,;:|=".contains(c);
            text.split(ends)
                .map(|word| word.trim_matches('.'))
                .any(|word| word == short || word.len() > short.len() && full.ends_with(word))
        };
        let how = if note
            .when
            .as_deref()
            .is_some_and(|when| fits_path(full, when))
        {
            (0, "it goes with writing this".to_owned())
        } else if says(&note.everything()) {
            (1, "it names this".to_owned())
        } else if linked.exists(params![id, name])? {
            (2, "a model thinks that it matters for this".to_owned())
        } else {
            let mut steps = from.query_map(params![id, name], |row| row.get::<_, String>(0))?;
            match steps.next().transpose()? {
                Some(step) => (
                    3,
                    format!("it comes from {step}, which had to do with this"),
                ),
                None => continue,
            }
        };
        found.push((how.0, tell(note, how.1)));
    }
    found.sort_by_key(|(order, _)| *order);
    Ok(found.into_iter().map(|(_, found)| found).collect())
}

fn path(what: &str, project: Option<&str>) -> String {
    match what.strip_prefix("file:") {
        Some(_) => what.to_owned(),
        None => file(project, what),
    }
}
