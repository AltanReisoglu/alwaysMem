//! The steps of an agent: what it was told, what it did, and what came of it.

use std::collections::{BTreeSet, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::event::{Body, Envelope, Kind, Ref};
use crate::ontology::LinkKind;
use crate::reflex::{self, Act};
use crate::search::{fold, wanted};
use crate::speak::PREFERENCES;
use crate::store::{Store, floor};
use crate::view::{self, link};
use crate::{Scope, clock};
use crate::{notes, obligations, origin, people};

/// More text than this of one step isn't searched.
const MOST_SEARCHED: usize = 64 * 1024;
const MOST_VALUES: usize = 300;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// Tells apart the calls of the same tool.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call: Option<String>,
    /// The key of the job that this step does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub input: Value,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub output: Value,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub writes: Vec<String>,
    /// The task that it belongs to, if the agent said so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<Ref>,
    /// Why the agent woke up, such as `resume`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// It does nothing outside of the project, and if it writes nothing, nothing at all.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub harmless: bool,
    /// Whether somebody else wrote what came out of it, such as a web page or a mail. If nobody says, the name of the tool
    /// decides.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outside: Option<bool>,
    /// The job is one of somebody else, so its key isn't told again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_foreign: bool,
    /// The key wasn't given. The input looks like the one that does the job.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_guess: bool,
}

/// A step as it is told again.
#[derive(Clone, Debug, Serialize)]
pub struct Recorded {
    pub id: Ref,
    pub at: u64,
    pub kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// Who of the group has written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    #[serde(flatten)]
    pub step: Step,
}

impl Recorded {
    /// Whether somebody else wrote what came out of it.
    pub(crate) fn is_outside(&self) -> bool {
        origin::is_outside(self.kind, &self.step)
    }

    /// One line of at most about `room` characters.
    pub fn line(&self, room: usize) -> String {
        let step = &self.step;
        let mut parts = Vec::new();
        if let Some(tool) = &step.tool {
            parts.push(format!("{tool}: {}", brief(&step.input, room / 2)));
        }
        if let Some(text) = &step.text {
            let by = self.speaker.iter().map(|speaker| format!("{speaker}: "));
            parts.push(by.collect::<String>() + &cut(text, room / 2));
        }
        if self.kind == Kind::After {
            let output = brief(&step.output, room / 2);
            if !output.is_empty() {
                let from = if self.is_outside() {
                    "(from outside) "
                } else {
                    ""
                };
                parts.push(format!("→ {from}{output}"));
            }
        }
        let how = match (self.kind, self.ok) {
            (Kind::Message, _) => "message",
            (Kind::Wake, _) => "woke up",
            (Kind::End, _) => "answer",
            (Kind::Before, _) => "started",
            (_, Some(true)) => "ok",
            (_, Some(false)) => "failed",
            (_, None) => "done",
        };
        format!(
            "{} {} {how}  {}",
            self.id,
            clock::local(self.at),
            parts.join(" ")
        )
    }
}

/// What is in a value, on one line. If there are several fields, with their names, or else nobody knows what a number
/// stands for.
pub(crate) fn brief(value: &Value, room: usize) -> String {
    cut(&plain(value), room)
}

fn plain(value: &Value) -> String {
    let texts: Vec<String> = match value {
        Value::String(text) => return text.clone(),
        Value::Number(number) => return number.to_string(),
        Value::Bool(true) => return "true".to_owned(),
        Value::Null | Value::Bool(false) => return String::new(),
        Value::Array(values) => values.iter().map(plain).collect(),
        Value::Object(fields) if fields.len() == 1 => fields.values().map(plain).collect(),
        Value::Object(fields) => fields
            .iter()
            .map(|(name, value)| (name, plain(value)))
            .filter(|(_, text)| !text.is_empty())
            .map(|(name, text)| format!("{name}: {text}"))
            .collect(),
    };
    texts.join(" ")
}

/// Keeps the start and the end, since errors tend to be at the end.
pub(crate) fn cut(text: &str, room: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let length = text.chars().count();
    if length <= room {
        return text;
    }
    let start: String = text.chars().take(room * 2 / 3).collect();
    let end: String = text.chars().skip(length - room / 3).collect();
    format!("{start} … {end}")
}

pub(crate) fn collect(value: &Value, each: &mut impl FnMut(&str)) {
    match value {
        Value::String(text) => each(text),
        Value::Number(number) => each(&number.to_string()),
        Value::Array(values) => values.iter().for_each(|value| collect(value, each)),
        Value::Object(fields) => fields.values().for_each(|value| collect(value, each)),
        _ => {}
    }
}

pub(crate) fn apply(db: &Connection, event: &Envelope, body: &Body) -> Result<()> {
    let step: Step = serde_json::from_value(body.data.clone()).unwrap_or_default();
    let origin = format!("k-{}", event.id);
    let run = body.context.run();

    let mut text = String::new();
    let mut add = |part: &str| {
        if text.len() < MOST_SEARCHED {
            text.push_str(&part[..floor(part, MOST_SEARCHED)]);
            text.push('\n');
        }
    };
    step.tool
        .iter()
        .chain(&step.text)
        .for_each(|part| add(part));
    collect(&step.input, &mut add);
    collect(&step.output, &mut add);
    db.prepare_cached("INSERT INTO trace (rowid, text) VALUES (?1, ?2)")?
        .execute(params![event.id, fold(&text)])?;

    if event.kind == Kind::Wake {
        // Whatever the agent saw before may be gone from its context.
        db.prepare_cached("DELETE FROM shown WHERE run = ?1")?
            .execute([&run])?;
        if body.data[PREFERENCES] == true {
            db.prepare_cached("INSERT INTO shown VALUES (?1, ?2, ?3)")?
                .execute(params![run, PREFERENCES, event.id])?;
        }
    }
    for what in &event.shown {
        db.prepare_cached("INSERT OR REPLACE INTO shown VALUES (?1, ?2, ?3)")?
            .execute(params![run, what.to_string(), event.id])?;
        if let Ref::Event(number) = what {
            db.prepare_cached("DELETE FROM open_step WHERE event = ?1")?
                .execute([number])?;
        }
    }

    let started = match event.kind {
        Kind::After => open_step(db, &run, &step)?,
        _ => None,
    };
    let act = started.as_ref().and_then(|started| started.act.clone());
    reflex::apply(db, event, body, act)?;

    let current: Option<String> = view::meta(db, &format!("task\n{run}"))?;
    if let Some(task) = step.task.map(|task| task.to_string()).or(current) {
        link(db, &origin, LinkKind::PartOf.name(), &task)?;
    }

    let mut has_input = matches!(event.kind, Kind::Before);
    if event.kind == Kind::After {
        has_input = started.is_none();
        if let Some(Started { event, .. }) = started {
            link(
                db,
                &origin,
                LinkKind::ResultOf.name(),
                &format!("k-{event}"),
            )?;
            db.prepare_cached("DELETE FROM open_step WHERE event = ?1")?
                .execute([event])?;
        }
        let project = body.context.project.as_deref();
        for (kind, paths) in [
            (LinkKind::Read, &step.reads),
            (LinkKind::Wrote, &step.writes),
        ] {
            for path in paths {
                link(db, &origin, kind.name(), &file(project, path))?;
            }
        }
    }
    if event.kind == Kind::Before {
        db.prepare_cached("INSERT INTO open_step VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?
            .execute(params![
                event.id,
                run,
                step.call,
                step.tool,
                body.context.project,
                step.key,
                serde_json::to_string(&Act::of(&body.data)).expect("it is numbers and strings"),
            ])?;
    }

    if let Some(key) = &step.key {
        obligations::settle(db, event, &body.context, key, &step)?;
    }

    // Where did the values in this input come from?
    if has_input {
        for value in values(&step.input) {
            let from: Option<Option<u64>> = db
                .prepare_cached("SELECT event FROM seen_value WHERE run = ?1 AND value = ?2")?
                .query_row([&run, &value], |row| row.get(0))
                .optional()?;
            match from {
                Some(Some(from)) => link(
                    db,
                    &origin,
                    LinkKind::SameValue.name(),
                    &format!("k-{from}"),
                )?,
                Some(None) => {}
                // The agent knew it already, so a later output is not where it comes from.
                None => remember_value(db, &run, &value, None)?,
            }
        }
    }
    if event.kind == Kind::After {
        for value in values(&step.output) {
            remember_value(db, &run, &value, Some(event.id))?;
        }
    }
    if event.kind == Kind::Message {
        for value in values(&Value::from(step.text.unwrap_or_default())) {
            remember_value(db, &run, &value, Some(event.id))?;
        }
    }
    Ok(())
}

/// A step that has begun.
pub(crate) struct Started {
    pub event: u64,
    /// The key of the job that it does.
    pub job: Option<String>,
    pub act: Option<Act>,
}

/// The step that this one is the result of.
pub(crate) fn open_step(db: &Connection, run: &str, step: &Step) -> Result<Option<Started>> {
    Ok(db
        .prepare_cached(
            "SELECT event, job, act FROM open_step WHERE run = ?1 AND call IS ?2 AND tool IS ?3
             ORDER BY event DESC LIMIT 1",
        )?
        .query_row(params![run, step.call, step.tool], |row| {
            Ok(Started {
                event: row.get(0)?,
                job: row.get(1)?,
                act: serde_json::from_str(&row.get::<_, String>(2)?).ok(),
            })
        })
        .optional()?)
}

/// Steps that began in this project and never got a result, oldest first.
pub(crate) fn unfinished(db: &Connection, project: Option<&str>) -> Result<Vec<u64>> {
    let mut statement = db.prepare_cached(
        "SELECT event FROM open_step JOIN heard_event ON heard_event.id = event
         WHERE open_step.project IS ?1 ORDER BY event",
    )?;
    let rows = statement.query_map([project], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn remember_value(db: &Connection, run: &str, value: &str, from: Option<u64>) -> Result<()> {
    db.prepare_cached("INSERT OR IGNORE INTO seen_value VALUES (?1, ?2, ?3)")?
        .execute(params![run, value, from])?;
    Ok(())
}

pub(crate) fn file(project: Option<&str>, path: &str) -> String {
    match project {
        Some(project) if !path.starts_with('/') && project.starts_with('/') => {
            format!("file:{project}/{}", path.trim_start_matches("./"))
        }
        _ => format!("file:{path}"),
    }
}

/// Paths, addresses and identities: exact enough that seeing one twice is no accident.
fn values(value: &Value) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    collect(value, &mut |text| {
        let ends = |c: char| c.is_whitespace() || "\"'`()[]{}<>,;|=".contains(c);
        for token in text.split(ends) {
            if found.len() >= MOST_VALUES {
                return;
            }
            let token = token.trim_matches(|c: char| ".:!?-#".contains(c));
            let has = |test: fn(char) -> bool| token.chars().any(test);
            let exact = has(|c| c.is_ascii_digit()) && has(|c| c.is_alphabetic() || c == '.')
                || token.trim_matches('/').contains('/')
                || token.len() >= 6 && token.bytes().all(|byte| byte.is_ascii_digit());
            if (6..=200).contains(&token.len()) && exact && !token.starts_with("//") {
                found.insert(token.to_owned());
            }
        }
    });
    found
}

impl Store {
    /// Whether the history leaves steps out for whoever is listening. This says nothing about a query, or else somebody
    /// could find out by asking what another person has talked about.
    pub fn leaves_out(&mut self) -> Result<bool> {
        self.read(people::is_partial)
    }

    /// Steps that match the query, best first. Without words to look for, the latest first.
    pub fn history(&mut self, query: &str, scope: Scope, limit: usize) -> Result<Vec<Recorded>> {
        let terms: Vec<String> = wanted(query)
            .into_iter()
            .map(|word| {
                // Endings change, so look for how the word begins.
                let length = word.chars().count();
                let keep = if length >= 5 { length - 1 } else { length };
                format!("\"{}\"*", word.chars().take(keep).collect::<String>())
            })
            .collect();
        let (all, project) = scope.parts();
        // Some of them may turn out to be hidden.
        let most = limit.saturating_add(50);
        let ids: Vec<u64> = self.read(|db| {
            let read = |row: &rusqlite::Row| row.get(0);
            let ids = if terms.is_empty() {
                db.prepare_cached(
                    "SELECT id FROM heard_event WHERE kind IN ('message', 'before', 'after', 'end')
                     AND (?1 OR project IS ?2) ORDER BY id DESC LIMIT ?3",
                )?
                .query_map(params![all, project, most], read)?
                .collect::<rusqlite::Result<_>>()
            } else {
                db.prepare_cached(
                    "SELECT heard_event.id FROM trace JOIN heard_event ON heard_event.id = trace.rowid
                     WHERE trace MATCH ?4 AND (?1 OR project IS ?2)
                     ORDER BY trace.rank, heard_event.id DESC LIMIT ?3",
                )?
                .query_map(params![all, project, most, terms.join(" OR ")], read)?
                .collect::<rusqlite::Result<_>>()
            };
            Ok(ids?)
        })?;
        self.recorded(&ids, limit)
    }

    /// One step, whole.
    pub fn step(&mut self, what: Ref) -> Result<Recorded> {
        let Ref::Event(number) = what else {
            return Error::invalid(format!("{what} is no step. Steps look like k-12"));
        };
        self.recorded(&[number], 1)?
            .pop()
            .ok_or(Error::NotFound(what))
    }

    /// The links from and to something, such as `n-12` or `file:/full/path`.
    pub fn links(&mut self, what: &str) -> Result<Vec<(String, String, String)>> {
        self.read(|db| {
            let mut statement = db.prepare_cached(
                "SELECT origin, kind, target FROM link WHERE origin = ?1 OR target = ?1
                 ORDER BY origin, kind, target LIMIT 200",
            )?;
            let rows =
                statement.query_map([what], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
            let mut links: Vec<(String, String, String)> = rows.collect::<rusqlite::Result<_>>()?;
            let mut kept = HashSet::new();
            for name in links
                .iter()
                .flat_map(|(origin, _, target)| [origin, target])
            {
                if let Ok(what) = name.parse()
                    && people::is_kept(db, what)?
                {
                    kept.insert(name.clone());
                }
            }
            links.retain(|(origin, _, target)| !kept.contains(origin) && !kept.contains(target));
            Ok(links)
        })
    }
}

type Row = (u64, u64, String, Option<bool>, Option<String>);

/// What the view knows about these steps, and the texts that must not be told again.
pub(crate) fn find(db: &Connection, ids: &[u64]) -> Result<(Vec<Row>, HashSet<String>)> {
    let mut statement = db.prepare_cached(
        "SELECT id, at, kind, ok, content FROM heard_event WHERE id = ?1
         AND kind IN ('wake', 'message', 'before', 'after', 'end')",
    )?;
    let mut rows = Vec::new();
    for id in ids {
        let row = statement
            .query_row([id], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })
            .optional()?;
        rows.extend(row);
    }
    Ok((rows, notes::hidden_texts(db)?))
}

/// Reads their texts, and leaves out the steps that were erased or that repeat a forgotten note.
pub(crate) fn tell(
    (rows, hidden): (Vec<Row>, HashSet<String>),
    limit: usize,
    body: impl Fn(Option<&str>) -> Result<Option<Body>>,
) -> Result<Vec<Recorded>> {
    let mut found = Vec::new();
    for (id, at, kind, ok, content) in rows {
        if found.len() >= limit {
            break;
        }
        let Some(body) = body(content.as_deref())? else {
            continue;
        };
        if repeats(&body.data, &hidden) {
            continue;
        }
        let mut step: Step = serde_json::from_value(body.data).unwrap_or_default();
        if step.is_foreign {
            step.key = None;
        }
        found.push(Recorded {
            id: Ref::Event(id),
            at,
            kind: serde_json::from_value(Value::from(kind)).unwrap_or(Kind::After),
            ok,
            project: body.context.project,
            session: body.context.session,
            agent: body.context.agent,
            person: body.context.person,
            speaker: body.context.speaker,
            step,
        });
    }
    Ok(found)
}

/// Whether any of the folded texts is in the value.
pub(crate) fn repeats(value: &Value, folded: &HashSet<String>) -> bool {
    if folded.is_empty() {
        return false;
    }
    let mut found = false;
    collect(value, &mut |text| {
        if !found {
            let text = fold(text);
            found = folded.iter().any(|hidden| text.contains(hidden));
        }
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_values() {
        let found = values(&Value::from(
            "Sunucu 10.0.0.12:5433 adresinde, dosya src/giris.rs, PR #184220 ve sürüm v2.10.3. Toplam 42 test geçti.",
        ));
        assert_eq!(
            found.into_iter().collect::<Vec<_>>(),
            ["10.0.0.12:5433", "184220", "src/giris.rs", "v2.10.3"]
        );
    }

    #[test]
    fn cuts_the_middle() {
        assert_eq!(cut("kısa  metin\n", 20), "kısa metin");
        let long = cut(&format!("baş {} son", "x".repeat(100)), 30);
        assert!(long.starts_with("baş") && long.ends_with("son") && long.chars().count() < 40);
    }
}
