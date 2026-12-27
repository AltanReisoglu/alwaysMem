//! Ties the log, the texts and the view together.
//!
//! Every process takes the lock file for each call, and first takes in what the others have written.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::clock::{self, Clock};
use crate::compile::Hints;
use crate::content::{Contents, folder};
use crate::error::{Error, Result};
use crate::event::{Body, Draft, Envelope, Kind, Ref};
use crate::import;
use crate::log::{Line, Log, Position, lock};
use crate::people::{self, Listener};
use crate::trace::{self, Recorded};
use crate::view::{self, View};
use crate::watch::{Errand, Plan};

/// The memory itself has a version, which will rise with every lesson that the gate lets in.
pub const MEMORY_VERSION: &str = "s-1";

/// A text longer than this loses its middle.
const MOST_BYTES_OF_TEXT: usize = 64 * 1024;

/// How many events go into the view before that is saved. An agent may kill a hook that takes long, and the next
/// one has to get further than that.
const EVENTS_AT_ONCE: usize = if cfg!(test) { 3 } else { 5_000 };

pub struct Store {
    pub(crate) directory: PathBuf,
    pub(crate) contents: Contents,
    pub(crate) log: Log,
    view: View,
    clock: Clock,
    pub(crate) hints: Hints,
    pub(crate) listener: Listener,
    /// How the second agent works, if there is one.
    pub(crate) plan: Option<Plan>,
    /// Up to where there was nothing to do for each run.
    pub(crate) passed: HashMap<(Errand, i64), u64>,
}

impl Store {
    /// Opens the memory in `directory`, and creates it if it isn't there.
    pub fn open(directory: impl Into<PathBuf>) -> Result<Store> {
        Store::open_with(directory, clock::system())
    }

    pub fn open_with(directory: impl Into<PathBuf>, clock: Clock) -> Result<Store> {
        let directory = directory.into();
        folder(&directory)?;
        let lock = lock(&directory)?;
        let mut store = Store {
            log: Log::open(directory.join("events"))?,
            contents: Contents::open(directory.join("content"))?,
            view: View::open(directory.join("view.sqlite"))?,
            directory,
            clock,
            hints: Hints::default(),
            listener: Listener::default(),
            plan: None,
            passed: HashMap::new(),
        };
        store.catch_up()?;
        drop(lock);
        import::first_version(&mut store)?;
        Ok(store)
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn now(&self) -> u64 {
        (self.clock)()
    }

    /// Everything that is asked from now on is asked by them. By default it is the owner, who may hear everything.
    pub fn set_listener(&mut self, listener: Listener) {
        self.listener = match listener {
            Listener::Person(person) => Listener::Person(people::name(person)),
            owner => owner,
        };
    }

    /// Somebody asks the models, and does it like this. The first agent waits for that before work that others notice.
    pub fn set_plan(&mut self, plan: Option<Plan>) {
        self.plan = plan;
    }

    /// Where the log ends. It is cheap to ask, and tells whether there is anything new.
    pub fn end_of_log(&self) -> Result<(u32, u64)> {
        let from = self.view.progress()?.1.segment;
        Ok(self.log.end(from))
    }

    /// The number of the last event.
    pub fn last_event(&mut self) -> Result<u64> {
        self.read(view::last_event)
    }

    /// Does something for somebody else in between.
    pub(crate) fn listening<T>(
        &mut self,
        listener: Listener,
        what: impl FnOnce(&mut Store) -> Result<T>,
    ) -> Result<T> {
        let before = std::mem::replace(&mut self.listener, listener);
        let done = what(self);
        self.listener = before;
        done
    }

    /// The places in the log that can't be read. They are skipped, and stay in the files.
    pub fn damaged(&mut self) -> Result<Vec<String>> {
        self.read(|db| {
            let mut statement = db.prepare("SELECT place FROM damaged")?;
            let rows = statement.query_map([], |row| row.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Runs a query on what is known by now.
    pub(crate) fn read<T>(&mut self, query: impl Fn(&Connection) -> Result<T>) -> Result<T> {
        let _lock = lock(&self.directory)?;
        self.catch_up()?;
        people::listen(&self.view.db, &self.listener)?;
        match query(&self.view.db) {
            Err(error) if error.is_broken_view() => {
                self.rebuild()?;
                people::listen(&self.view.db, &self.listener)?;
                query(&self.view.db)
            }
            other => other,
        }
    }

    /// Takes the lock for a change that depends on what is known by now.
    pub(crate) fn write(&mut self) -> Result<Writer<'_>> {
        let lock = lock(&self.directory)?;
        self.catch_up()?;
        self.log.repair(self.view.progress()?.1)?;
        self.catch_up()?;
        people::listen(&self.view.db, &self.listener)?;
        Ok(Writer {
            store: self,
            _lock: lock,
        })
    }

    pub(crate) fn body(&self, content: Option<&str>) -> Result<Option<Body>> {
        let Some(name) = content else { return Ok(None) };
        let Some(bytes) = self.contents.read(name)? else {
            return Ok(None);
        };
        Ok(serde_json::from_slice(&bytes).ok())
    }

    /// Reads steps again, without those that were erased or that repeat a forgotten note.
    pub(crate) fn recorded(&mut self, ids: &[u64], limit: usize) -> Result<Vec<Recorded>> {
        let found = self.read(|db| trace::find(db, ids))?;
        trace::tell(found, limit, |content| self.body(content))
    }

    /// Takes in what was written since the last call. The caller holds the lock.
    fn catch_up(&mut self) -> Result<()> {
        if !self.view.is_current() {
            self.view = View::open(self.view.path().to_owned())?;
        }
        let name = self.log.name()?;
        let (known, position) = match self.view.progress() {
            Err(error) if error.is_broken_view() => return self.rebuild(),
            other => other?,
        };
        // A view that knows no log yet has to hear first what was erased from this one.
        if known != name || !self.log.reaches(position) {
            return self.rebuild();
        }
        let Some(name) = name else { return Ok(()) };
        match self.take_in(&name, position, false) {
            Ok(true) => Ok(()),
            Ok(false) => self.rebuild(),
            Err(error) if error.is_broken_view() => self.rebuild(),
            Err(error) => Err(error),
        }
    }

    /// Builds the view from the start, and finishes erasing if a crash got in the way of that.
    /// The caller holds the lock.
    pub(crate) fn rebuild(&mut self) -> Result<()> {
        self.view = View::create(self.view.path().to_owned())?;
        let Some(name) = self.log.name()? else {
            return Ok(());
        };
        let mut erased = HashSet::new();
        self.log.read(Position::START, |line, _| {
            if let Line::Event(event) = line
                && event.kind == Kind::Erase
            {
                erased.extend(event.erased.iter().filter_map(|what| match what {
                    Ref::Event(number) => Some(*number),
                    _ => None,
                }));
            }
            Ok(())
        })?;
        if !erased.is_empty() {
            self.log.read(Position::START, |line, _| {
                if let Line::Event(event) = line
                    && erased.contains(&event.id)
                    && let Some(content) = &event.content
                {
                    self.contents.erase(content)?;
                }
                Ok(())
            })?;
            let transaction = self.view.db.unchecked_transaction()?;
            for event in erased {
                transaction.execute("INSERT INTO erased VALUES (?1)", [event])?;
            }
            transaction.commit()?;
        }
        self.take_in(&name, Position::START, true)?;
        Ok(())
    }

    /// `false` if something was erased, which only `rebuild` can do.
    fn take_in(&self, name: &str, from: Position, rebuilding: bool) -> Result<bool> {
        let transaction = self.view.db.unchecked_transaction()?;
        let mut end = from;
        let mut last = view::last_event(&transaction)?;
        let mut erasing = false;
        let mut unsaved = 0;
        let erased = view::erased(&transaction)?;
        self.log.read(from, |line, after| {
            if erasing {
                return Ok(());
            }
            let place = || {
                format!(
                    "{}, before byte {}",
                    self.log.segment(after.segment).display(),
                    after.offset
                )
            };
            end = after;
            match line {
                Line::Header => {}
                Line::Event(event) if event.id > last => {
                    let is_done =
                        |what: &Ref| matches!(what, Ref::Event(id) if erased.contains(id));
                    if event.kind == Kind::Erase && !event.erased.iter().all(is_done) {
                        erasing = true;
                        return Ok(());
                    }
                    last = event.id;
                    let body = self.body(event.content.as_deref())?;
                    if body.is_none() && event.content.is_some() && !erased.contains(&event.id) {
                        view::damaged(&transaction, &format!("the text of k-{}", event.id))?;
                    }
                    view::apply(&transaction, &event, body.as_ref())?;
                }
                _ => view::damaged(&transaction, &place())?,
            }
            unsaved += 1;
            if unsaved == EVENTS_AT_ONCE {
                unsaved = 0;
                view::set_progress(&transaction, name, after)?;
                transaction.execute_batch("COMMIT")?;
                self.view.tidy()?;
                transaction.execute_batch("BEGIN")?;
            }
            Ok(())
        })?;
        if erasing {
            return Ok(false);
        }
        if end != from || rebuilding {
            view::set_progress(&transaction, name, end)?;
            transaction.commit()?;
            self.view.tidy()?;
        }
        Ok(true)
    }
}

/// Changes the memory while nobody else can.
pub(crate) struct Writer<'a> {
    store: &'a mut Store,
    _lock: File,
}

pub(crate) struct Written {
    pub id: u64,
    /// Whether a secret was taken out of the text.
    pub redacted: bool,
}

impl Writer<'_> {
    pub fn db(&self) -> &Connection {
        &self.store.view.db
    }

    pub fn now(&self) -> u64 {
        self.store.now()
    }

    pub fn hints(&self) -> &Hints {
        &self.store.hints
    }

    pub fn store(&self) -> &Store {
        self.store
    }

    pub fn recorded(&self, ids: &[u64]) -> Result<Vec<Recorded>> {
        let found = trace::find(self.db(), ids)?;
        trace::tell(found, usize::MAX, |content| self.store.body(content))
    }

    /// Saves one event for good, and takes it in.
    pub fn append(&mut self, mut draft: Draft) -> Result<Written> {
        let store = &mut *self.store;
        let at = store.now();
        draft.clean();
        let content = match draft.body {
            Some(body) => {
                let bytes = serde_json::to_vec(&body).map_err(std::io::Error::from)?;
                let month = &clock::timestamp(at).to_string()[..7];
                Some(store.contents.write(month, &bytes)?)
            }
            None => None,
        };
        let id = view::last_event(&store.view.db)? + 1;
        let envelope = Envelope {
            id,
            at,
            kind: draft.kind,
            by: draft.by,
            subject: draft.subject,
            ok: draft.ok,
            links: draft.links,
            shown: draft.shown,
            held: draft.held,
            erased: draft.erased,
            hint: draft.hint,
            look: draft.look,
            version: MEMORY_VERSION.to_owned(),
            private: draft.private,
            content,
        };
        store.log.append(store.view.progress()?.1, &envelope)?;
        store.catch_up()?;
        Ok(Written {
            id,
            redacted: draft.redacted == Some(true),
        })
    }

    /// Clears away texts that belong to no event, as a crash can leave them behind.
    pub fn erase_strays(&self) -> Result<()> {
        let mut statement = self
            .db()
            .prepare("SELECT content FROM event WHERE content IS NOT NULL")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        let known = rows.collect::<rusqlite::Result<_>>()?;
        Ok(self.store.contents.erase_all_but(&known)?)
    }

    /// Fails unless the event is there.
    pub fn known_event(&self, what: Ref) -> Result<u64> {
        let Ref::Event(number) = what else {
            return Error::invalid(format!(
                "{what} is no event. A source is the number of a step, such as k-12"
            ));
        };
        let there: bool = self
            .db()
            .prepare_cached("SELECT count(*) FROM heard_event WHERE id = ?1 AND content IS NOT NULL AND id NOT IN erased")?
            .query_row([number], |row| row.get(0))?;
        if there {
            Ok(number)
        } else {
            Err(Error::NotFound(what))
        }
    }
}

/// The last place at or before `at` where the text can be cut.
pub(crate) fn floor(text: &str, at: usize) -> usize {
    (0..=at.min(text.len()))
        .rev()
        .find(|at| text.is_char_boundary(*at))
        .unwrap_or(0)
}

/// Cuts the middle out of texts that nobody will read whole.
pub(crate) fn shorten(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) if text.len() > MOST_BYTES_OF_TEXT => {
            let half = MOST_BYTES_OF_TEXT / 2;
            let start = floor(text, half);
            let end = floor(text, text.len() - half);
            *text = format!(
                "{}\n[{} bytes left out]\n{}",
                &text[..start],
                end - start,
                &text[end..]
            );
        }
        serde_json::Value::Array(values) => values.iter_mut().for_each(shorten),
        serde_json::Value::Object(fields) => fields.values_mut().for_each(shorten),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Author, Context};
    use crate::notes::{NewNote, Scope};

    #[test]
    fn building_the_view_goes_on_where_it_was_stopped() {
        let folder = tempfile::tempdir().unwrap();
        let mut store = Store::open(folder.path()).unwrap();
        let add = |store: &mut Store, text: String| {
            let note = NewNote {
                text,
                ..NewNote::default()
            };
            store.add(&Context::default(), Author::Agent, note).unwrap();
        };
        add(&mut store, "gizli".into());
        for number in 0..10 {
            add(&mut store, format!("bilgi {number}"));
        }
        let request = crate::EraseRequest {
            matching: Some("gizli".into()),
            ..crate::EraseRequest::default()
        };
        let plan = store.plan_erase(&request).unwrap();
        store.erase(&plan).unwrap();
        add(&mut store, "sonuncu".into());
        let content: String = store
            .read(|db| {
                Ok(
                    db.query_row("SELECT content FROM event WHERE id = 11", [], |row| {
                        row.get(0)
                    })?,
                )
            })
            .unwrap();
        let before = store.recent(Scope::Everything, 50).unwrap();
        drop(store);

        // Something gets in the way of the eleventh event.
        std::fs::remove_file(folder.path().join("view.sqlite")).unwrap();
        let text = folder.path().join("content").join(content);
        let aside = folder.path().join("aside");
        std::fs::rename(&text, &aside).unwrap();
        std::fs::create_dir(&text).unwrap();
        assert!(Store::open(folder.path()).is_err());
        let view = View::open(folder.path().join("view.sqlite")).unwrap();
        // The header of the log counts too.
        assert_eq!(view::last_event(&view.db).unwrap(), 8);
        view.db
            .execute("INSERT INTO damaged VALUES ('kept')", [])
            .unwrap();
        drop(view);

        std::fs::remove_dir(&text).unwrap();
        std::fs::rename(&aside, &text).unwrap();
        let mut store = Store::open(folder.path()).unwrap();
        assert_eq!(store.damaged().unwrap(), ["kept"], "it started over");
        let after = store.recent(Scope::Everything, 50).unwrap();
        assert_eq!(after.len(), 11);
        assert_eq!(
            serde_json::to_value(after).unwrap(),
            serde_json::to_value(before).unwrap()
        );
    }
}
