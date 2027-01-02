//! What the log says so far, in SQLite. It is only a view: delete it, and the log builds the same one again.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;
use crate::event::{Body, Envelope, Kind};
use crate::log::Position;
use crate::{life, notes, obligations, people, tasks, trace, watch};

/// Raise it with every change to the tables or to what goes into them.
const SCHEMA_VERSION: i64 = 14;

/// Every process reads this much before anything else, so it is a trade between that and tidying up often.
const MOST_BYTES_OF_WAL: u64 = 2 * 1024 * 1024;

const SCHEMA: &str = "
CREATE TABLE meta (key TEXT PRIMARY KEY, value) WITHOUT ROWID;
CREATE TABLE damaged (place TEXT);
CREATE TABLE erased (event INTEGER PRIMARY KEY);
CREATE TABLE event (
    id INTEGER PRIMARY KEY, at INTEGER NOT NULL, kind TEXT NOT NULL, author TEXT NOT NULL, subject TEXT,
    ok INTEGER, private INTEGER NOT NULL, project TEXT, session TEXT, agent TEXT, content TEXT, person TEXT,
    run INTEGER
);
CREATE INDEX event_subject ON event (subject) WHERE subject IS NOT NULL;
CREATE INDEX event_project ON event (project, id);
CREATE INDEX event_kind ON event (kind, id);
CREATE INDEX event_run ON event (run, id) WHERE run IS NOT NULL;
CREATE TABLE member (person TEXT, place TEXT, PRIMARY KEY (person, place)) WITHOUT ROWID;
CREATE TABLE link (origin TEXT, kind TEXT, target TEXT, PRIMARY KEY (origin, kind, target)) WITHOUT ROWID;
CREATE INDEX link_target ON link (target);
CREATE VIRTUAL TABLE trace USING fts5(text);
CREATE TABLE seen_value (run TEXT, value TEXT, event INTEGER, PRIMARY KEY (run, value)) WITHOUT ROWID;
CREATE TABLE open_step (event INTEGER PRIMARY KEY, run TEXT, call TEXT, tool TEXT, project TEXT, job TEXT, act TEXT);
CREATE TABLE shown (run TEXT, what TEXT, event INTEGER, PRIMARY KEY (run, what)) WITHOUT ROWID;
CREATE TABLE timeline (
    event INTEGER PRIMARY KEY, run INTEGER NOT NULL, project TEXT, kind INTEGER NOT NULL, step INTEGER NOT NULL,
    ok INTEGER, result INTEGER, size INTEGER NOT NULL, errors TEXT NOT NULL, waits INTEGER NOT NULL,
    changed INTEGER NOT NULL
);
CREATE INDEX timeline_run ON timeline (run, event);
CREATE INDEX timeline_step ON timeline (project, step, event);
CREATE INDEX timeline_changed ON timeline (project, event) WHERE changed;
CREATE TABLE missing (
    project TEXT NOT NULL, program TEXT, run INTEGER, event INTEGER, times INTEGER, PRIMARY KEY (project, program)
) WITHOUT ROWID;
CREATE TABLE woken (run INTEGER PRIMARY KEY, event INTEGER NOT NULL);
CREATE TABLE hinted (run INTEGER, key TEXT, event INTEGER, times INTEGER, PRIMARY KEY (run, key)) WITHOUT ROWID;
CREATE TABLE hint (
    event INTEGER PRIMARY KEY, run INTEGER NOT NULL, rule TEXT NOT NULL, held INTEGER NOT NULL, step INTEGER NOT NULL,
    keys TEXT NOT NULL
);
CREATE TABLE note (
    id INTEGER PRIMARY KEY, event INTEGER NOT NULL, state TEXT NOT NULL, project TEXT, private INTEGER NOT NULL,
    text TEXT NOT NULL, length INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
    replaced_by INTEGER, note TEXT NOT NULL, goes_with TEXT, person TEXT,
    until INTEGER
);
CREATE INDEX note_goes_with ON note (id) WHERE goes_with IS NOT NULL;
CREATE INDEX note_state ON note (state, updated_at);
CREATE INDEX note_until ON note (until) WHERE until IS NOT NULL;
CREATE TABLE posting (word TEXT, note INTEGER, times INTEGER, PRIMARY KEY (word, note)) WITHOUT ROWID;
CREATE INDEX posting_note ON posting (note);
CREATE TABLE task (
    id INTEGER PRIMARY KEY, project TEXT, open INTEGER NOT NULL, private INTEGER NOT NULL,
    updated_at INTEGER NOT NULL, last_event INTEGER NOT NULL, task TEXT NOT NULL, person TEXT
);
CREATE TABLE obligation (
    id INTEGER PRIMARY KEY, project TEXT, open INTEGER NOT NULL, private INTEGER NOT NULL,
    created_at INTEGER NOT NULL, missed_until INTEGER NOT NULL, matches TEXT, obligation TEXT NOT NULL, person TEXT,
    closed_at INTEGER, kept INTEGER, asked INTEGER
);
CREATE TABLE job (
    project TEXT, key TEXT, state TEXT NOT NULL, at INTEGER NOT NULL, event INTEGER NOT NULL,
    what TEXT, step INTEGER, guessed INTEGER NOT NULL, person TEXT, PRIMARY KEY (project, key)
) WITHOUT ROWID;
CREATE TABLE look (
    began INTEGER PRIMARY KEY, at INTEGER NOT NULL, stage TEXT NOT NULL, why TEXT NOT NULL, spent INTEGER NOT NULL,
    model TEXT, answer INTEGER, failed TEXT, run INTEGER, until INTEGER
);
CREATE INDEX look_at ON look (at);
CREATE INDEX look_run ON look (run, until);
CREATE INDEX look_answered ON look (began) WHERE stage = 'answered';
CREATE TABLE news (
    run INTEGER, why TEXT, event INTEGER NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (run, why)
) WITHOUT ROWID;
CREATE INDEX news_event ON news (event);
CREATE TABLE watched (
    run INTEGER PRIMARY KEY, is_small INTEGER NOT NULL DEFAULT 0, asked INTEGER, asked_at INTEGER,
    wrote INTEGER NOT NULL DEFAULT 0, steps INTEGER NOT NULL DEFAULT 0, tries INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE box (
    run INTEGER PRIMARY KEY, look INTEGER NOT NULL, why TEXT NOT NULL, until INTEGER NOT NULL, said TEXT NOT NULL
);
CREATE TABLE life (
    id INTEGER PRIMARY KEY, level INTEGER NOT NULL, thread INTEGER NOT NULL, project TEXT, person TEXT, run INTEGER,
    look INTEGER, first INTEGER NOT NULL, last INTEGER NOT NULL, steps INTEGER NOT NULL, since INTEGER NOT NULL,
    until INTEGER NOT NULL, talk INTEGER NOT NULL, text TEXT NOT NULL, part_of INTEGER, asked INTEGER,
    tries INTEGER NOT NULL
);
CREATE INDEX life_open ON life (thread, last) WHERE part_of IS NULL;
CREATE INDEX life_part_of ON life (part_of);
CREATE INDEX life_look ON life (look);
CREATE TABLE again (
    look INTEGER PRIMARY KEY, asked INTEGER, tries INTEGER NOT NULL, is_done INTEGER NOT NULL
);
";

pub(crate) struct View {
    path: PathBuf,
    pub db: Connection,
    /// Tells whether another process has put a new view in its place.
    inode: (u64, u64),
}

impl View {
    /// Opens the view, or makes an empty one if there is none that we can use.
    pub fn open(path: PathBuf) -> Result<View> {
        if path.exists()
            && let Ok(view) = View::connect(&path)
            && view
                .version()
                .is_ok_and(|version| version == SCHEMA_VERSION)
        {
            return Ok(view);
        }
        View::create(path)
    }

    /// Makes an empty view in the place of any other. The caller holds the lock.
    pub fn create(path: PathBuf) -> Result<View> {
        for end in ["", "-wal", "-shm"] {
            let mut name = path.clone().into_os_string();
            name.push(end);
            match fs::remove_file(PathBuf::from(name)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
                _ => {}
            }
        }
        // SQLite would let others read it.
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?
            .set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        let view = View::connect(&path)?;
        view.db.pragma_update(None, "journal_mode", "WAL")?;
        view.db.execute_batch(&format!("BEGIN;{SCHEMA};COMMIT;"))?;
        view.db
            .pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(view)
    }

    fn connect(path: &Path) -> Result<View> {
        let db = Connection::open(path)?;
        // The log is what has to survive a power cut. In WAL mode this keeps the view whole, if a bit behind.
        db.pragma_update(None, "synchronous", "NORMAL")?;
        // Every hook is a process of its own, and shouldn't tidy up each time that it ends. Nor can SQLite do it
        // on its own now and then: what it knows about the WAL is lost with the process, so that would never
        // get shorter. `tidy` does it.
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        db.pragma_update(None, "wal_autocheckpoint", 0)?;
        db.set_prepared_statement_cache_capacity(64);
        people::prepare(&db)?;
        Ok(View {
            path: path.to_owned(),
            db,
            inode: inode(path)?,
        })
    }

    fn version(&self) -> Result<i64> {
        Ok(self
            .db
            .pragma_query_value(None, "user_version", |row| row.get(0))?)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Empties the WAL once it is long. The caller holds the lock, so nobody is reading it.
    pub fn tidy(&self) -> Result<()> {
        let mut wal = self.path.clone().into_os_string();
        wal.push("-wal");
        if fs::metadata(PathBuf::from(wal)).is_ok_and(|wal| wal.len() > MOST_BYTES_OF_WAL) {
            self.db
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        }
        Ok(())
    }

    pub fn is_current(&self) -> bool {
        inode(&self.path).is_ok_and(|inode| inode == self.inode)
    }

    /// Which log it was built from, and up to where.
    pub fn progress(&self) -> Result<(Option<String>, Position)> {
        let log = meta(&self.db, "log")?;
        let (segment, offset) = (
            meta(&self.db, "segment")?.unwrap_or(1),
            meta(&self.db, "offset")?.unwrap_or(0),
        );
        Ok((log, Position { segment, offset }))
    }
}

fn inode(path: &Path) -> io::Result<(u64, u64)> {
    let file = fs::metadata(path)?;
    Ok((file.dev(), file.ino()))
}

pub(crate) fn meta<T: rusqlite::types::FromSql>(db: &Connection, key: &str) -> Result<Option<T>> {
    Ok(db
        .prepare_cached("SELECT value FROM meta WHERE key = ?1")?
        .query_row([key], |row| row.get(0))
        .optional()?)
}

pub(crate) fn set_meta(db: &Connection, key: &str, value: impl rusqlite::ToSql) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO meta VALUES (?1, ?2)")?
        .execute(params![key, value])?;
    Ok(())
}

pub(crate) fn drop_meta(db: &Connection, key: &str) -> Result<()> {
    db.prepare_cached("DELETE FROM meta WHERE key = ?1")?
        .execute([key])?;
    Ok(())
}

pub(crate) fn set_progress(db: &Connection, log: &str, position: Position) -> Result<()> {
    set_meta(db, "log", log)?;
    set_meta(db, "segment", position.segment)?;
    set_meta(db, "offset", position.offset)
}

pub(crate) fn damaged(db: &Connection, place: &str) -> Result<()> {
    db.execute("INSERT INTO damaged VALUES (?1)", [place])?;
    Ok(())
}

pub(crate) fn last_event(db: &Connection) -> Result<u64> {
    Ok(db
        .prepare_cached("SELECT coalesce(max(id), 0) FROM event")?
        .query_row([], |row| row.get(0))?)
}

pub(crate) fn link(db: &Connection, origin: &str, kind: &str, target: &str) -> Result<()> {
    db.prepare_cached("INSERT OR IGNORE INTO link VALUES (?1, ?2, ?3)")?
        .execute([origin, kind, target])?;
    Ok(())
}

pub(crate) fn erased(db: &Connection) -> Result<HashSet<u64>> {
    let mut statement = db.prepare_cached("SELECT event FROM erased")?;
    let rows = statement.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Takes in one event. `body` is missing if it was erased.
pub(crate) fn apply(db: &Connection, event: &Envelope, body: Option<&Body>) -> Result<()> {
    let nowhere = Default::default();
    let context = body.map_or(&nowhere, |body| &body.context);
    let subject = event.subject.map(|subject| subject.to_string());
    db.prepare_cached(
        "INSERT INTO event VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )?
    .execute(params![
        event.id,
        event.at,
        event.kind.name(),
        event.by.name(),
        subject,
        event.ok,
        event.private,
        context.project,
        context.session,
        context.agent,
        event.content,
        context.person,
        body.filter(|_| event.kind.is_step())
            .map(|body| body.context.run_number()),
    ])?;
    let origin = subject.unwrap_or_else(|| format!("k-{}", event.id));
    for each in &event.links {
        link(db, &origin, each.link.name(), &each.to.to_string())?;
    }
    if let Some(subject) = event.subject {
        // Numbers are never used again, not even after what they stood for was erased.
        let (key, number) = match subject {
            crate::Ref::Event(number) => ("last_k", number),
            crate::Ref::Note(number) => ("last_n", number),
            crate::Ref::Task(number) => ("last_g", number),
            crate::Ref::Obligation(number) => ("last_y", number),
        };
        if meta::<u64>(db, key)?.unwrap_or(0) < number {
            set_meta(db, key, number)?;
        }
    }
    if let Some(look) = &event.look {
        watch::apply(db, event, look, body)?;
    }
    if event.kind == Kind::Life {
        life::apply(db, event, body)?;
    }
    let Some(body) = body else { return Ok(()) };
    match event.kind {
        Kind::Wake | Kind::Message | Kind::Before | Kind::After | Kind::End => {
            if event.kind == Kind::Message {
                people::apply(db, &body.context)?;
            }
            trace::apply(db, event, body)?;
            watch::notice(db, event, body)
        }
        Kind::Note | Kind::Forget | Kind::Report => notes::apply(db, event, body),
        Kind::Task => tasks::apply(db, event, body),
        Kind::Obligation | Kind::Job | Kind::Missed => obligations::apply(db, event, body),
        Kind::Preferences => set_meta(db, "preferences", body.data["hash"].as_str()),
        Kind::Suggestion | Kind::Look | Kind::Life | Kind::Erase | Kind::Import => Ok(()),
    }
}

pub(crate) fn next_number(db: &Connection, key: &str) -> Result<u64> {
    Ok(meta::<u64>(db, key)?.unwrap_or(0) + 1)
}
