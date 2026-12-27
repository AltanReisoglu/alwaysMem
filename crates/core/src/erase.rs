//! Erasing for good. Only the user can do this, and gets to see first what will be gone.
//!
//! The envelope stays, so that everybody can see that something was there. Its text is destroyed,
//! together with every copy in our folder. Copies elsewhere are out of our reach.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use crate::content::sync_folder;
use crate::error::{Error, Result};
use crate::event::{Author, Draft, Kind, Ref};
use crate::notes::LEAST_TELLING;
use crate::search::fold;
use crate::store::Store;
use crate::trace::{brief, repeats};
use crate::{import, render};

/// A shorter text would match nearly everything.
const LEAST_MATCH: usize = 4;

#[derive(Clone, Debug, Default)]
pub struct EraseRequest {
    pub what: Vec<Ref>,
    /// Everything that has this text in it.
    pub matching: Option<String>,
    /// All notes that were forgotten or replaced.
    pub forgotten: bool,
}

#[derive(Debug, Default)]
pub struct ErasePlan {
    /// Each event with a line about it.
    pub events: BTreeMap<u64, String>,
    /// Notes that rest on nothing else. They stay on disk, but the agent won't get them any more.
    pub withdrawn: Vec<Ref>,
    /// Notes in use that repeat the text, and are kept.
    pub kept: Vec<Ref>,
    /// Keys of jobs that could run once more, since nothing will remember them.
    pub keys: Vec<String>,
    texts: HashSet<String>,
}

impl Store {
    pub fn plan_erase(&mut self, request: &EraseRequest) -> Result<ErasePlan> {
        let (mut targets, notes, rows) = self.read(|db| {
            let mut targets = BTreeSet::new();
            let mut notes = BTreeSet::new();
            for what in &request.what {
                match what {
                    Ref::Note(id) => notes.extend(versions(db, *id)?),
                    Ref::Event(id) => {
                        targets.insert(*id);
                    }
                    other => targets.extend(events_about(db, *other)?),
                }
            }
            if request.forgotten {
                let mut statement =
                    db.prepare("SELECT id FROM note WHERE state IN ('forgotten', 'replaced')")?;
                let rows = statement.query_map([], |row| row.get(0))?;
                notes.extend(rows.collect::<rusqlite::Result<Vec<u64>>>()?);
            }
            for id in &notes {
                targets.extend(events_about(db, Ref::Note(*id))?);
            }
            let mut statement = db.prepare(
                "SELECT event.id, event.kind, event.content, note.id, event.subject FROM event
                 LEFT JOIN note ON note.event = event.id AND note.state = 'active'
                 WHERE event.content IS NOT NULL ORDER BY event.id",
            )?;
            let rows = statement.query_map([], |row| {
                Ok(Row {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    content: row.get(2)?,
                    note: row.get(3)?,
                    subject: row.get(4)?,
                })
            })?;
            Ok((targets, notes, rows.collect::<rusqlite::Result<Vec<_>>>()?))
        })?;
        for id in &targets {
            if !rows.iter().any(|row| row.id == *id) {
                return Err(Error::NotFound(Ref::Event(*id)));
            }
        }

        let mut plan = ErasePlan::default();
        let mut looks = HashSet::new();
        let mut wanted = HashSet::new();
        if let Some(text) = &request.matching {
            let text = fold(text.trim());
            if text.chars().count() < LEAST_MATCH {
                return Error::invalid(format!(
                    "the text to look for needs {LEAST_MATCH} characters or more"
                ));
            }
            wanted.insert(text);
        }
        for row in rows.iter().filter(|row| targets.contains(&row.id)) {
            if let Some(body) = self.body(Some(&row.content))?
                && row.kind == "note"
                && let Some(text) = body.data["text"].as_str()
            {
                let text = fold(text);
                if text.chars().count() >= LEAST_TELLING {
                    plan.texts.insert(text);
                }
            }
        }
        for row in &rows {
            let Some(body) = self.body(Some(&row.content))? else {
                continue;
            };
            if repeats(&body.data, &wanted) {
                targets.insert(row.id);
            } else if !targets.contains(&row.id) && repeats(&body.data, &plan.texts) {
                match row.note {
                    Some(note) if !notes.contains(&note) => plan.kept.push(Ref::Note(note)),
                    _ => {
                        targets.insert(row.id);
                    }
                }
            }
            if targets.contains(&row.id) {
                let line = format!("{} {}", row.kind, brief(&body.data, 100));
                plan.events.insert(row.id, line);
                for field in ["key", "job"] {
                    if let Some(key) = body.data[field].as_str()
                        && !plan.keys.iter().any(|known| known == key)
                    {
                        plan.keys.push(key.to_owned());
                    }
                }
            }
        }
        // The second agent may have put it into words of its own, wherever it got to read it.
        let mut gone: HashSet<String> = targets
            .iter()
            .map(|id| Ref::Event(*id))
            .chain(notes.iter().map(|id| Ref::Note(*id)))
            .chain(request.what.iter().copied())
            .map(|what| what.to_string())
            .collect();
        // The lines that one look wrote about the life of the agent are written anew together.
        let is_line = |row: &&Row| row.kind == "life";
        for row in rows.iter().filter(is_line) {
            if let (true, Some(look)) = (targets.contains(&row.id), &row.subject) {
                looks.insert(look.clone());
            }
        }
        for row in rows.iter().filter(|row| row.kind == "look" || is_line(row)) {
            let began = row.subject.clone().unwrap_or(format!("k-{}", row.id));
            let Some(body) = self.body(Some(&row.content))? else {
                continue;
            };
            let read = [&body.data["read"], &body.data["from"]];
            let mut read = read.into_iter().filter_map(Value::as_array).flatten();
            if read.any(|what| what.as_str().is_some_and(|what| gone.contains(what))) {
                looks.insert(began.clone());
            }
            let follows = row.subject.is_some() || is_line(&row);
            if follows && looks.contains(&began) {
                if targets.insert(row.id) {
                    let line = format!("{} {}", row.kind, brief(&body.data, 100));
                    plan.events.insert(row.id, line);
                }
                // A coarser line that was made of this one comes later.
                if is_line(&row) {
                    gone.insert(Ref::Event(row.id).to_string());
                }
            }
        }
        plan.texts.extend(wanted);
        if plan.events.is_empty() {
            return Error::invalid("there is nothing to erase");
        }
        plan.withdrawn = self.read(|db| resting_on(db, &targets))?;
        Ok(plan)
    }

    /// Destroys the texts. Gives the files that still have one of them, which the user has to change.
    pub fn erase(&mut self, plan: &ErasePlan) -> Result<Vec<String>> {
        let mut draft = Draft::new(Kind::Erase, Author::User);
        draft.erased = plan.events.keys().map(|id| Ref::Event(*id)).collect();
        let writer = {
            let mut writer = self.write()?;
            writer.append(draft)?;
            writer.erase_strays()?;
            writer
        };
        drop(writer);
        self.erase_from_first_version(&plan.texts)?;
        let mut left = self.refresh()?;
        for path in render::files_of_the_user(self)? {
            let text = fold(&String::from_utf8_lossy(&fs::read(&path)?));
            if plan.texts.iter().any(|gone| text.contains(gone)) {
                left.push(format!(
                    "{} still has the text. It is your file, so change it yourself",
                    path.display()
                ));
            }
        }
        Ok(left)
    }

    /// The file of the first version was taken in long ago, and is only a copy now.
    fn erase_from_first_version(&self, texts: &HashSet<String>) -> Result<()> {
        let path = self.directory.join(import::FILE);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let kept: Vec<&[u8]> = bytes
            .split_inclusive(|&byte| byte == b'\n')
            .filter(|line| match serde_json::from_slice::<Value>(line) {
                Ok(value) => !repeats(&value, texts),
                Err(_) => {
                    let line = fold(&String::from_utf8_lossy(line));
                    !texts.iter().any(|text| line.contains(text))
                }
            })
            .collect();
        let kept = kept.concat();
        if kept.len() == bytes.len() {
            return Ok(());
        }
        let new = self.directory.join("memories.jsonl.new");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&new)?;
        file.write_all(&kept)?;
        file.sync_all()?;
        fs::rename(&new, &path)?;
        sync_folder(&self.directory)?;
        Ok(())
    }
}

struct Row {
    id: u64,
    kind: String,
    content: String,
    /// The note in use that it made.
    note: Option<u64>,
    subject: Option<String>,
}

/// The note with those before and after it, which say much the same.
fn versions(db: &Connection, id: u64) -> Result<BTreeSet<u64>> {
    let mut found = BTreeSet::new();
    let mut next = vec![id];
    while let Some(id) = next.pop() {
        if !found.insert(id) {
            continue;
        }
        let there: bool = db
            .prepare_cached("SELECT count(*) FROM note WHERE id = ?1")?
            .query_row([id], |row| row.get(0))?;
        if !there {
            return Err(Error::NotFound(Ref::Note(id)));
        }
        let this = Ref::Note(id).to_string();
        for sql in [
            "SELECT target FROM link WHERE origin = ?1 AND kind = 'supersedes'",
            "SELECT origin FROM link WHERE target = ?1 AND kind = 'supersedes'",
        ] {
            let other: Option<String> = db
                .prepare_cached(sql)?
                .query_row([&this], |row| row.get(0))
                .optional()?;
            if let Some(Ok(Ref::Note(other))) = other.map(|other| other.parse()) {
                let known: bool = db
                    .prepare_cached("SELECT count(*) FROM note WHERE id = ?1")?
                    .query_row([other], |row| row.get(0))?;
                if known {
                    next.push(other);
                }
            }
        }
    }
    Ok(found)
}

fn events_about(db: &Connection, what: Ref) -> Result<Vec<u64>> {
    let mut statement = db.prepare_cached(
        "SELECT id FROM event WHERE subject = ?1 AND content IS NOT NULL AND kind <> 'import'
         AND id NOT IN erased",
    )?;
    let rows = statement.query_map([what.to_string()], |row| row.get(0))?;
    let found: Vec<u64> = rows.collect::<rusqlite::Result<_>>()?;
    if found.is_empty() {
        return Err(Error::NotFound(what));
    }
    Ok(found)
}

/// Notes in use whose sources are all among `targets` or gone already.
fn resting_on(db: &Connection, targets: &BTreeSet<u64>) -> Result<Vec<Ref>> {
    let gone = crate::view::erased(db)?;
    let mut statement = db.prepare(
        "SELECT note.id, note.event, link.target FROM note
         JOIN link ON link.origin = 'n-' || note.id AND link.kind = 'source'
         WHERE note.state = 'active' ORDER BY note.id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get::<_, String>(2)?))
    })?;
    let mut rests: BTreeMap<u64, bool> = BTreeMap::new();
    for row in rows {
        let (note, event, source): (u64, u64, String) = row?;
        if targets.contains(&event) {
            continue;
        }
        let lost = matches!(source.parse(), Ok(Ref::Event(id)) if targets.contains(&id) || gone.contains(&id));
        let all = rests.entry(note).or_insert(true);
        *all &= lost;
    }
    Ok(rests
        .into_iter()
        .filter_map(|(note, all)| all.then_some(Ref::Note(note)))
        .collect())
}
