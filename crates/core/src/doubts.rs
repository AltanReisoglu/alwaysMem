//! What speaks against a note: somebody said that it is wrong, or a file that it rests on has changed since.
//! Such a note is still told, together with the doubt.

use std::fs;
use std::io;
use std::path::Path;
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, OptionalExtension, params};

use crate::clock::{local, until};
use crate::error::Result;
use crate::event::Ref;
use crate::notes::Note;
use crate::trace::cut;

/// An agent that looks for the source and finds nothing takes a true note for made up, unless it knows why.
pub const ELSEWHERE: &str = "learned while talking with somebody else: you can't look up that talk, and this is no \
reason to doubt it";

/// In milliseconds. The clock of a file and ours can differ by a bit.
const TOLERANCE: u64 = 2_000;

pub(crate) fn doubts(note: &Note) -> String {
    let mut text = String::new();
    match note.until {
        Some(end) if note.is_over => {
            text.push_str(&format!(" (over: it held until {})", until(end)));
        }
        Some(end) => text.push_str(&format!(" (until {})", until(end))),
        None => {}
    }
    if note.outside {
        text.push_str(" (from outside, the user hasn't confirmed it)");
    }
    if note.elsewhere {
        text.push_str(&format!(" ({ELSEWHERE})"));
    }
    if let Some(problem) = note.reports.last() {
        text.push_str(&format!(" (reported as wrong: {})", cut(problem, 150)));
    }
    if let Some(change) = &note.look_again {
        text.push_str(&format!(" (look again: {change})"));
    }
    text
}

/// Marks the notes that are over or whose files have changed, and those that are from a talk with somebody else.
pub(crate) fn mark(db: &Connection, now: u64, notes: &mut [Note]) -> Result<()> {
    let mut is_elsewhere = db.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM note WHERE id = ?1 AND event NOT IN (SELECT id FROM heard_event WHERE id = event))",
    )?;
    for note in notes {
        note.is_over = note.ended(now);
        if let Ref::Note(id) = note.id {
            note.elsewhere = is_elsewhere.query_row([id], |row| row.get(0))?;
        }
        note.look_again = match newer(db, note)? {
            Some(newer) => Some(newer),
            None => change(db, note)?,
        };
    }
    Ok(())
}

/// What the second agent wrote later on, and holds against this note.
fn newer(db: &Connection, note: &Note) -> Result<Option<String>> {
    let row: Option<(u64, String, bool)> = db
        .prepare_cached(
            "SELECT note.id, link.kind, EXISTS (SELECT 1 FROM heard_note WHERE heard_note.id = note.id)
             FROM link JOIN note ON 'n-' || note.id = link.origin
             WHERE link.target = ?1 AND link.kind IN ('supersedes?', 'contradicts?') AND note.state = 'active'
             ORDER BY note.id DESC LIMIT 1",
        )?
        .query_row([note.id.to_string()], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?;
    Ok(row.map(|(id, kind, is_heard)| match kind.as_str() {
        // It is better to know that something is out of date than to go on telling it.
        _ if !is_heard => "something newer is known that isn't for everybody".to_owned(),
        "supersedes?" => format!("n-{id} is newer and may have taken its place"),
        _ => format!("n-{id} says otherwise"),
    }))
}

/// The first change of a file that the note rests on.
fn change(db: &Connection, note: &Note) -> Result<Option<String>> {
    let Ref::Note(id) = note.id else {
        return Ok(None);
    };
    for source in &note.sources {
        let mut statement = db.prepare_cached(
            "SELECT target FROM link WHERE origin = ?1 AND kind IN ('read', 'wrote')",
        )?;
        let files = statement.query_map([source.to_string()], |row| row.get(0))?;
        let files: Vec<String> = files.collect::<rusqlite::Result<_>>()?;
        for file in files {
            let path = file.strip_prefix("file:").unwrap_or(&file);
            if let Some(change) = change_of(db, id, *source, &file, path)? {
                return Ok(Some(format!("{path} {change}")));
            }
        }
    }
    Ok(None)
}

fn change_of(
    db: &Connection,
    note: u64,
    source: Ref,
    file: &str,
    path: &str,
) -> Result<Option<String>> {
    let Ref::Event(source) = source else {
        return Ok(None);
    };
    // Whoever saw the source also knows what they did to the file until they wrote the note.
    let (seen, at): (u64, u64) = db
        .prepare_cached(
            "SELECT event.id, event.at FROM link
             JOIN event ON event.id = CAST(substr(link.origin, 3) AS INTEGER)
             JOIN event AS source ON source.id = ?1
             WHERE link.target = ?2 AND link.kind IN ('read', 'wrote') AND event.ok IS NOT 0
             AND event.session IS source.session AND event.agent IS source.agent
             AND event.id >= source.id AND event.id <= (SELECT event FROM note WHERE id = ?3)
             UNION SELECT id, at FROM event WHERE id = ?1
             ORDER BY 1 DESC LIMIT 1",
        )?
        .query_row(params![source, file, note], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    let later: Option<u64> = db
        .prepare_cached(
            "SELECT max(event.id) FROM link JOIN event ON event.id = CAST(substr(link.origin, 3) AS INTEGER)
             WHERE link.target = ?1 AND link.kind = 'wrote' AND event.ok IS NOT 0 AND event.id > ?2",
        )?
        .query_row(params![file, seen], |row| row.get(0))?;
    if let Some(later) = later {
        return Ok(Some(format!("was changed since, in k-{later}")));
    }
    // Somebody else can have changed it too, such as the user in an editor.
    let path = Path::new(path);
    if !path.is_absolute() {
        return Ok(None);
    }
    match fs::metadata(path) {
        Ok(found) if found.is_file() => {
            let changed = found.modified().ok();
            let changed = changed.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
            let changed = changed.map_or(0, |time| time.as_millis() as u64);
            Ok((changed > at + TOLERANCE)
                .then(|| format!("was changed since, on {}", local(changed))))
        }
        // On another computer even the folder is missing, and that says nothing.
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                && path.parent().is_some_and(Path::is_dir) =>
        {
            Ok(Some("is gone".to_owned()))
        }
        _ => Ok(None),
    }
}
