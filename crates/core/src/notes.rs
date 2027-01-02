//! Notes: one claim each, that makes sense on its own. A correction is a new note, and the old one stays behind it.

use std::collections::{BTreeMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{Error, Result};
use crate::event::{Author, Body, Context, Draft, Envelope, Kind, Ref};
use crate::ontology::LinkKind;
use crate::origin::{self, Origin};
use crate::people::Listener;
use crate::search::{self, Posting, Postings, fold, words};
use crate::store::{Store, Writer};
use crate::{clock, doubts, obligations, rules, view};

/// So many of the messages behind the versions of a note are told with it.
const MOST_MESSAGES: usize = 3;

/// A note is a fact or a decision, and not a document.
pub const MAX_TEXT_BYTES: usize = 16 * 1024;

/// A shorter text turns up by accident too, so it can't be told from a copy of the note.
pub(crate) const LEAST_TELLING: usize = 12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    #[default]
    Fact,
    Decision,
    Constraint,
}

impl NoteKind {
    pub fn name(self) -> &'static str {
        match self {
            NoteKind::Fact => "fact",
            NoteKind::Decision => "decision",
            NoteKind::Constraint => "constraint",
        }
    }
}

/// A link that nobody has confirmed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub link: LinkKind,
    /// Such as `n-12` or `file:/full/path`.
    pub to: String,
}

impl Proposal {
    /// The name of the link in the view, which tells it from one that is known to hold.
    pub(crate) fn name(link: LinkKind) -> String {
        format!("{}?", link.name())
    }
}

/// What the writer of a note gives.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NewNote {
    pub text: String,
    pub kind: NoteKind,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Why it was decided.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When or where it holds, if not always.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// A piece of a command, such as `git push`. A constraint is told again right before a step that does it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// The steps that show it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Ref>,
    /// How it goes together with other things, as far as a model can tell.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub proposes: Vec<Proposal>,
    /// Keep it out of the files that are made for reading.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Tell it to everybody, and not just to the person who the agent is talking with.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub share: bool,
    /// Only somebody else says so, such as a web page or a mail, and the user hasn't confirmed it. The code finds this out.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub outside: bool,
    /// Everybody only hears a part of what its sources say. The code finds this out too.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub partly: bool,
    /// The last moment at which it holds, in milliseconds since 1970, if that is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
    /// For a note that is older than its place here. By default both are now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: Ref,
    pub kind: NoteKind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The project that it belongs to, or `None` if it holds everywhere.
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// The last moment at which it holds. From then on it is only found by a search.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
    /// Whether that has passed. This is found out each time that the note is told.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_over: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Ref>,
    pub by: Author,
    /// In milliseconds since 1970.
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<Ref>,
    /// What agents said is wrong with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reports: Vec<String>,
    /// How a file that it rests on has changed since. This is found out each time that the note is told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look_again: Option<String>,
    /// It is for everybody, but the talk that it is from isn't for whoever is listening. Found out each time too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub elsewhere: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Only somebody else says so, such as a web page or a mail, and the user hasn't confirmed it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside: bool,
    /// Everybody only hears a part of what its sources say.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partly: bool,
    /// The only person who gets to hear it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub belongs_to: Option<String>,
}

impl NewNote {
    /// All that it says.
    fn everything(&self) -> String {
        let more = [&self.reason, &self.condition, &self.when];
        let more = more.into_iter().flatten().map(String::as_str);
        let all: Vec<&str> = [self.text.as_str()].into_iter().chain(more).collect();
        all.join(". ")
    }

    /// What it leaves empty stays as it was. The end only does if the text is the same and it hasn't passed: a note
    /// that is told for too long does less harm than one that is gone too early.
    fn or(mut self, before: Note, now: u64) -> NewNote {
        if self.text.trim() == before.text && !before.ended(now) {
            self.until = self.until.or(before.until);
        }
        if self.kind == NoteKind::Fact {
            self.kind = before.kind;
        }
        if self.tags.is_empty() {
            self.tags = before.tags;
        }
        // What was added when only one person heard it isn't told to everybody along with the rest.
        if !self.share || before.belongs_to.is_none() {
            self.reason = self.reason.or(before.reason);
            self.condition = self.condition.or(before.condition);
        }
        self.when = self.when.or(before.when);
        self.private |= before.private;
        self.created_at = Some(before.created_at);
        self
    }
}

impl Note {
    pub(crate) fn ended(&self, now: u64) -> bool {
        self.until.is_some_and(|until| until < now)
    }

    /// All that it says.
    pub(crate) fn everything(&self) -> String {
        let more = [&self.reason, &self.condition, &self.when];
        let more = more.into_iter().flatten().map(String::as_str);
        let all: Vec<&str> = [self.text.as_str()]
            .into_iter()
            .chain(self.tags.iter().map(String::as_str))
            .chain(more)
            .collect();
        all.join("\n")
    }

    /// What a search looks at.
    fn searchable(&self) -> String {
        let more = [&self.reason, &self.condition];
        let more = more.into_iter().flatten().map(String::as_str);
        let all: Vec<&str> = [self.text.as_str()]
            .into_iter()
            .chain(self.tags.iter().map(String::as_str))
            .chain(more)
            .collect();
        all.join(" ")
    }
}

/// Which notes a query sees.
#[derive(Clone, Copy, Debug)]
pub enum Scope<'a> {
    Everything,
    /// Those of this project, and those that hold everywhere. `None` leaves just the latter.
    Project(Option<&'a str>),
}

impl<'a> Scope<'a> {
    /// Whether to look everywhere, and else the project.
    pub(crate) fn parts(self) -> (bool, Option<&'a str>) {
        match self {
            Scope::Everything => (true, None),
            Scope::Project(project) => (false, project),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Added {
    New {
        id: Ref,
        /// Whether a secret was taken out of the text.
        redacted: bool,
    },
    /// The same text was already there, so nothing was written.
    Existing(Ref),
}

impl Added {
    pub fn id(&self) -> Ref {
        match self {
            Added::New { id, .. } | Added::Existing(id) => *id,
        }
    }
}

impl Store {
    /// The project of a note is the one in `context`. Leave it out for a note that holds everywhere.
    /// What only somebody else says, such as a web page, is marked with that, and is no decision and no rule.
    pub fn add(&mut self, context: &Context, by: Author, note: NewNote) -> Result<Added> {
        let origin = match by {
            Author::User => Origin::User,
            Author::Agent => {
                origin::of_latest(&self.write()?, context, &note.everything(), &note.sources)?
            }
            _ => Origin::Other,
        };
        self.add_from(context, by, note, origin)
    }

    pub(crate) fn add_from(
        &mut self,
        context: &Context,
        by: Author,
        mut note: NewNote,
        origin: Origin,
    ) -> Result<Added> {
        note.outside = origin == Origin::Outside;
        if note.outside {
            note.kind = NoteKind::Fact;
            note.when = None;
            note.share = false;
        }
        let note = checked(note)?;
        let mut writer = self.write()?;
        let now = writer.now();
        check_end(&note, now)?;
        let same: Option<u64> = writer
            .db()
            .query_row(
                "SELECT id FROM note WHERE state = 'active' AND text = ?1 AND project IS ?2
                 AND (person IS NULL OR person = ?3) ORDER BY person IS NOT NULL",
                params![note.text, context.project, context.person],
                |row| row.get(0),
            )
            .optional()?;
        let (note, replaces) = match same.map(Ref::Note) {
            None => (note, None),
            Some(old) => {
                let before = current(writer.db(), old)?;
                let is_tied = note.when.is_some() && note.when != before.when;
                let is_shared = note.share && before.belongs_to.is_some();
                let is_confirmed = before.outside && origin == Origin::User;
                let is_moved = note.until.is_some() && note.until != before.until;
                let is_back = before.ended(now);
                if !is_tied && !is_shared && !is_confirmed && !is_moved && !is_back {
                    return Ok(Added::Existing(old));
                }
                // The same text, but now it goes with a step, is for everybody, is the word of the user, or holds for
                // longer.
                (note.or(before, now), Some(old))
            }
        };
        let id = Ref::Note(view::next_number(writer.db(), "last_n")?);
        let redacted = save(&mut writer, context, by, id, note, replaces)?;
        Ok(Added::New { id, redacted })
    }

    /// Writes a new note that takes the place of `old`. What `note` leaves empty stays as it was, except for the
    /// sources: they show what the new text says. The same text with new ones says that it still holds.
    pub fn update(&mut self, old: Ref, by: Author, note: NewNote) -> Result<Added> {
        let mut writer = self.write()?;
        let before = current(writer.db(), old)?;
        if note.text.trim().is_empty() {
            return Err(Error::Empty);
        }
        let now = writer.now();
        check_end(&note, now)?;
        let is_known = |source| before.sources.contains(source);
        let is_same_end = note.until.is_none_or(|until| before.until == Some(until));
        if note.text.trim() == before.text
            && note.sources.iter().all(is_known)
            && is_same_end
            && !before.ended(now)
        {
            return Ok(Added::Existing(old));
        }
        let context = Context {
            project: before.project.clone(),
            person: before.belongs_to.clone(),
            ..Context::default()
        };
        let origin = match by {
            Author::User => Origin::User,
            _ => origin::of_latest(&writer, &context, &note.everything(), &note.sources)?,
        };
        let is_with_somebody = matches!(writer.store().listener, Listener::Person(Some(_)));
        if origin == Origin::Outside
            && (before.kind == NoteKind::Constraint
                || before.belongs_to.is_none() && is_with_somebody)
        {
            return Error::invalid(format!(
                "only somebody else says so, such as a web page or a mail, and that can't change {old}, which is a rule \
                 or is for everybody. Save it as a note of its own, or ask the user"
            ));
        }
        let was_outside = before.outside;
        let mut note = note.or(before, now);
        note.outside = match origin {
            Origin::User => false,
            Origin::Outside => true,
            Origin::Other => was_outside,
        };
        if note.outside {
            note.kind = NoteKind::Fact;
        }
        let note = checked(note)?;
        let id = Ref::Note(view::next_number(writer.db(), "last_n")?);
        let redacted = save(&mut writer, &context, by, id, note, Some(old))?;
        Ok(Added::New { id, redacted })
    }

    /// The user says that it is true, although it came from outside.
    pub fn confirm(&mut self, what: Ref) -> Result<Ref> {
        let mut writer = self.write()?;
        let before = current(writer.db(), what)?;
        if !before.outside {
            return Error::invalid(format!("{what} isn't marked as coming from outside"));
        }
        let context = Context {
            project: before.project.clone(),
            person: before.belongs_to.clone(),
            ..Context::default()
        };
        let note = NewNote {
            text: before.text.clone(),
            sources: before.sources.clone(),
            ..NewNote::default()
        };
        let id = Ref::Note(view::next_number(writer.db(), "last_n")?);
        let now = writer.now();
        let note = note.or(before, now);
        save(&mut writer, &context, Author::User, id, note, Some(what))?;
        Ok(id)
    }

    /// Hides a note, wherever its text turns up. The text stays on disk until it is erased.
    pub fn forget(&mut self, what: Ref, by: Author) -> Result<()> {
        let mut writer = self.write()?;
        let context = Context {
            project: current(writer.db(), what)?.project,
            ..Context::default()
        };
        let draft = Draft::new(Kind::Forget, by)
            .about(what)
            .body(&context, &json!({}));
        writer.append(draft)?;
        Ok(())
    }

    /// Notes that something is wrong with a note, without changing it.
    pub fn report(
        &mut self,
        context: &Context,
        what: Option<Ref>,
        problem: &str,
        sources: &[Ref],
    ) -> Result<Ref> {
        if problem.trim().is_empty() {
            return Err(Error::Empty);
        }
        let mut writer = self.write()?;
        for source in sources {
            writer.known_event(*source)?;
        }
        let mut context = context.clone();
        if let Some(what) = what {
            context.project = current(writer.db(), what)?.project;
        }
        let mut draft = Draft::new(Kind::Report, Author::Agent)
            .body(&context, &json!({"problem": problem.trim()}))
            .links(LinkKind::Source, sources.iter().copied());
        draft.subject = what;
        Ok(Ref::Event(writer.append(draft)?.id))
    }

    /// The best matches first, and the newer one first if two match as well. What is over has to match better.
    pub fn search(&mut self, query: &str, scope: Scope, limit: usize) -> Result<Vec<Note>> {
        let now = self.now();
        self.read(|db| {
            let found = search_notes(db, query, scope, now, Over::CountsHalf, limit)?;
            marked(db, now, found)
        })
    }

    /// The latest changes first, without those that are over.
    pub fn recent(&mut self, scope: Scope, limit: usize) -> Result<Vec<Note>> {
        let now = self.now();
        self.read(|db| marked(db, now, latest(db, scope, now, limit)?))
    }

    pub fn note(&mut self, what: Ref) -> Result<Note> {
        let now = self.now();
        self.read(|db| Ok(marked(db, now, vec![current(db, what)?])?.remove(0)))
    }

    /// Notes whose sources were all erased. The agent no longer gets them.
    pub fn withdrawn(&mut self) -> Result<Vec<Note>> {
        self.read(|db| {
            let mut statement =
                db.prepare("SELECT note FROM heard_note WHERE state = 'withdrawn' ORDER BY id")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            rows.map(|row| read_note(&row?)).collect()
        })
    }
}

fn marked(db: &Connection, now: u64, mut notes: Vec<Note>) -> Result<Vec<Note>> {
    doubts::mark(db, now, &mut notes)?;
    Ok(notes)
}

pub(crate) fn save(
    writer: &mut Writer,
    context: &Context,
    by: Author,
    id: Ref,
    note: NewNote,
    replaces: Option<Ref>,
) -> Result<bool> {
    for source in &note.sources {
        writer.known_event(*source)?;
    }
    let mut draft = Draft::new(Kind::Note, by)
        .about(id)
        .body(context, &note)
        .links(LinkKind::Source, note.sources.iter().copied())
        .links(LinkKind::Supersedes, replaces);
    draft.private = note.private;
    Ok(writer.append(draft)?.redacted)
}

/// What a search does with the notes that are over.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Over {
    LeftOut,
    CountsHalf,
}

pub(crate) fn search_notes(
    db: &Connection,
    query: &str,
    scope: Scope,
    now: u64,
    over: Over,
    limit: usize,
) -> Result<Vec<Note>> {
    let scores = search::search(&NotePostings(db), query)?;
    let mut scores: Vec<(u64, f64)> = scores.into_iter().collect();
    let mut statement = db.prepare_cached("SELECT id FROM note WHERE until < ?1")?;
    let ended = statement.query_map([now], |row| row.get(0))?;
    let ended: HashSet<u64> = ended.collect::<rusqlite::Result<_>>()?;
    match over {
        Over::LeftOut => scores.retain(|(id, _)| !ended.contains(id)),
        Over::CountsHalf => {
            let over = scores.iter_mut().filter(|(id, _)| ended.contains(id));
            over.for_each(|(_, score)| *score /= 2.0);
        }
    }
    scores.sort_by(|(x, a), (y, b)| b.total_cmp(a).then(y.cmp(x)));
    let (all, project) = scope.parts();
    let mut statement = db.prepare_cached(
        "SELECT note FROM heard_note WHERE id = ?1 AND state = 'active'
         AND (?2 OR project IS NULL OR project IS ?3)",
    )?;
    let mut found = Vec::new();
    for (id, _) in scores {
        if found.len() >= limit {
            break;
        }
        let row: Option<String> = statement
            .query_row(params![id, all, project], |row| row.get(0))
            .optional()?;
        if let Some(row) = row {
            found.push(read_note(&row)?);
        }
    }
    Ok(found)
}

/// The latest notes that hold now.
pub(crate) fn latest(db: &Connection, scope: Scope, now: u64, limit: usize) -> Result<Vec<Note>> {
    let (all, project) = scope.parts();
    let mut statement = db.prepare_cached(
        "SELECT note FROM heard_note WHERE state = 'active' AND (?1 OR project IS NULL OR project IS ?2)
         AND (until IS NULL OR until >= ?3) ORDER BY updated_at DESC, id DESC LIMIT ?4",
    )?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let rows = statement.query_map(params![all, project, now, limit], |row| {
        row.get::<_, String>(0)
    })?;
    rows.map(|row| read_note(&row?)).collect()
}

/// The latest notes of one kind that hold now.
pub(crate) fn of_kind(
    db: &Connection,
    scope: Scope,
    kind: NoteKind,
    now: u64,
    limit: usize,
) -> Result<Vec<Note>> {
    let (all, project) = scope.parts();
    let mut statement = db.prepare_cached(
        "SELECT note FROM heard_note WHERE state = 'active' AND (?1 OR project IS NULL OR project IS ?2)
         AND json_extract(note, '$.kind') = ?3 AND (until IS NULL OR until >= ?4)
         ORDER BY updated_at DESC, id DESC LIMIT ?5",
    )?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let rows = statement.query_map(params![all, project, kind.name(), now, limit], |row| {
        row.get::<_, String>(0)
    })?;
    rows.map(|row| read_note(&row?)).collect()
}

/// The constraints that ended a short while ago. Whoever waited for that has to hear it, and a wrong end comes to light.
pub(crate) fn ended_since(
    db: &Connection,
    scope: Scope,
    since: u64,
    now: u64,
    limit: usize,
) -> Result<Vec<Note>> {
    let (all, project) = scope.parts();
    let mut statement = db.prepare_cached(
        "SELECT note FROM heard_note WHERE state = 'active' AND (?1 OR project IS NULL OR project IS ?2)
         AND json_extract(note, '$.kind') = 'constraint' AND until >= ?3 AND until < ?4
         ORDER BY until DESC, id DESC LIMIT ?5",
    )?;
    let rows = statement.query_map(params![all, project, since, now, limit], |row| {
        row.get::<_, String>(0)
    })?;
    rows.map(|row| read_note(&row?)).collect()
}

/// The notes that are told again before a step.
pub(crate) fn with_steps(db: &Connection, project: Option<&str>, now: u64) -> Result<Vec<Note>> {
    let mut statement = db.prepare_cached(
        "SELECT note FROM heard_note WHERE goes_with IS NOT NULL AND state = 'active'
         AND (project IS NULL OR project IS ?1) AND (until IS NULL OR until >= ?2) ORDER BY id",
    )?;
    let rows = statement.query_map(params![project, now], |row| row.get::<_, String>(0))?;
    rows.map(|row| read_note(&row?)).collect()
}

/// Folded texts of forgotten notes, which must not come back out of old steps either.
pub(crate) fn hidden_texts(db: &Connection) -> Result<HashSet<String>> {
    let mut statement = db.prepare_cached("SELECT text FROM note WHERE state = 'forgotten'")?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    let mut hidden = HashSet::new();
    for text in rows {
        let text = fold(&text?);
        if text.chars().count() >= LEAST_TELLING {
            hidden.insert(text);
        }
    }
    Ok(hidden)
}

/// The messages that agents made these of. A note that was changed can have several, the oldest first. Whoever is
/// listening may not be allowed to hear them all.
pub(crate) fn messages<'a>(
    db: &Connection,
    notes: impl Iterator<Item = &'a Note>,
) -> Result<Vec<(Ref, u64)>> {
    let mut found = Vec::new();
    for note in notes.filter(|note| note.by != Author::User) {
        let mut messages = Vec::new();
        let mut version = Some(note.id);
        while let Some(Ref::Note(id)) = version.filter(|_| messages.len() < MOST_MESSAGES) {
            let row: Option<(u64, String)> = db
                .prepare_cached("SELECT event, note FROM note WHERE id = ?1")?
                .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?;
            let Some((event, text)) = row else { break };
            let text = read_note(&text)?;
            messages.extend(message(db, event, &text)?.map(|message| (note.id, message)));
            version = text.replaces;
        }
        found.extend(messages.into_iter().rev());
    }
    Ok(found)
}

/// What an agent has written down for this person alone, from this step on, and when.
pub(crate) fn written_for(db: &Connection, person: &str, first: u64) -> Result<Vec<(Ref, Note)>> {
    let mut statement = db.prepare_cached(
        "SELECT event, note FROM note WHERE state = 'active' AND person = ?1 AND event >= ?2 ORDER BY id",
    )?;
    let rows = statement.query_map(params![person, first], |row| {
        Ok((row.get(0)?, row.get::<_, String>(1)?))
    })?;
    let mut found = Vec::new();
    for row in rows {
        let (event, note) = row?;
        found.push((Ref::Event(event), read_note(&note)?));
    }
    found.retain(|(_, note)| note.by == Author::Agent && !note.outside);
    Ok(found)
}

/// The notes for everybody that the memory agent took from these messages.
pub(crate) fn shared_from(db: &Connection, messages: &[Ref]) -> Result<Vec<Ref>> {
    let mut statement = db.prepare_cached(
        "SELECT note FROM note WHERE state = 'active' AND person IS NULL AND id IN
         (SELECT CAST(substr(origin, 3) AS INTEGER) FROM link WHERE target = ?1 AND origin LIKE 'n-%')",
    )?;
    let mut found = Vec::new();
    for message in messages {
        let rows = statement.query_map([message.to_string()], |row| row.get::<_, String>(0))?;
        for row in rows {
            let note = read_note(&row?)?;
            if note.by == Author::Watcher && note.sources.contains(message) {
                found.push(note.id);
            }
        }
    }
    Ok(found)
}

/// What this version of a note is from: a message that it names, or else the latest one before it in the same talk.
fn message(db: &Connection, event: u64, note: &Note) -> Result<Option<u64>> {
    let context = db
        .prepare_cached("SELECT project, person FROM event WHERE id = ?1")?
        .query_row([event], |row| {
            Ok(Context {
                project: row.get(0)?,
                person: row.get(1)?,
                ..Context::default()
            })
        })?;
    let mut named = None;
    for source in &note.sources {
        if let (None, Ref::Event(source)) = (named, source) {
            // In a talk with somebody, a message of nobody is only what woke the agent up.
            named = db
                .prepare_cached(
                    "SELECT id FROM event WHERE id = ?1 AND kind = 'message'
                     AND (person IS NOT NULL OR ?2 IS NULL)",
                )?
                .query_row(params![source, context.person], |row| row.get(0))
                .optional()?;
        }
    }
    match named {
        Some(named) => Ok(Some(named)),
        // A change doesn't say in which talk it was made.
        None if note.replaces.is_some() => Ok(None),
        None => obligations::asked(db, event, &context),
    }
}

/// The note, if it still holds.
pub(crate) fn current(db: &Connection, what: Ref) -> Result<Note> {
    let Ref::Note(number) = what else {
        return Error::invalid(format!("{what} is no note. Notes look like n-12"));
    };
    let row: Option<(String, Option<u64>, String)> = db
        .prepare_cached("SELECT state, replaced_by, note FROM heard_note WHERE id = ?1")?
        .query_row([number], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .optional()?;
    match row {
        Some((state, _, note)) if state == "active" || state == "withdrawn" => read_note(&note),
        Some((_, Some(new), _)) => Err(Error::Replaced(what, Ref::Note(new))),
        _ => Err(Error::NotFound(what)),
    }
}

fn read_note(json: &str) -> Result<Note> {
    serde_json::from_str(json).map_err(|error| Error::Io(error.into()))
}

/// Nobody would ever be told it.
fn check_end(note: &NewNote, now: u64) -> Result<()> {
    match note.until {
        Some(until) if until < now => Error::invalid(format!(
            "`until` is the last day on which it holds, and {} is over already",
            clock::until(until)
        )),
        _ => Ok(()),
    }
}

fn checked(mut note: NewNote) -> Result<NewNote> {
    note.text = note.text.trim().to_owned();
    match note.text.len() {
        0 => return Err(Error::Empty),
        bytes if bytes > MAX_TEXT_BYTES => return Err(Error::TooLong(bytes)),
        _ => {}
    }
    let mut tags: Vec<String> = Vec::new();
    for tag in note.tags.iter().map(|tag| tag.trim()) {
        if !tag.is_empty() && !tags.iter().any(|other| other == tag) {
            tags.push(tag.to_owned());
        }
    }
    note.tags = tags;
    for field in [&mut note.reason, &mut note.condition, &mut note.when] {
        *field = field
            .take()
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty());
    }
    if let Some(when) = &note.when {
        if note.kind != NoteKind::Constraint {
            return Error::invalid("only a note of the kind `constraint` can have `when`");
        }
        rules::check(when)?;
    }
    Ok(note)
}

pub(crate) fn apply(db: &Connection, event: &Envelope, body: &Body) -> Result<()> {
    let Some(what @ Ref::Note(id)) = event.subject else {
        return Ok(()); // A report that something is missing.
    };
    match event.kind {
        Kind::Note => {
            let Ok(new) = serde_json::from_value::<NewNote>(body.data.clone()) else {
                return view::damaged(db, &format!("the text of k-{}", event.id));
            };
            let replaces = event
                .links
                .iter()
                .find(|link| link.link == LinkKind::Supersedes)
                .map(|link| link.to);
            let note = Note {
                id: what,
                kind: new.kind,
                text: new.text,
                tags: new.tags,
                project: body.context.project.clone(),
                reason: new.reason,
                condition: new.condition,
                when: new.when,
                until: new.until,
                is_over: false,
                sources: new.sources,
                by: event.by,
                created_at: new.created_at.unwrap_or(event.at),
                updated_at: new.updated_at.unwrap_or(event.at),
                replaces,
                reports: Vec::new(),
                look_again: None,
                elsewhere: false,
                private: event.private,
                outside: new.outside,
                partly: new.partly,
                belongs_to: body.context.person.clone().filter(|_| !new.share),
            };
            for each in &new.proposes {
                view::link(db, &what.to_string(), &Proposal::name(each.link), &each.to)?;
            }
            let erased = view::erased(db)?;
            let gone =
                |source: &Ref| matches!(source, Ref::Event(number) if erased.contains(number));
            let withdrawn = !note.sources.is_empty() && note.sources.iter().all(gone);
            insert(db, id, event.id, &note, withdrawn)?;
            if let Some(Ref::Note(old)) = replaces {
                db.prepare_cached(
                    "UPDATE note SET state = 'replaced', replaced_by = ?2 WHERE id = ?1",
                )?
                .execute([old, id])?;
                drop_words(db, old)?;
            }
        }
        Kind::Forget => {
            // The versions before it say much the same, so they are forgotten with it.
            let mut next = Some(id);
            while let Some(id) = next {
                db.prepare_cached(
                    "UPDATE note SET state = 'forgotten', replaced_by = NULL WHERE id = ?1",
                )?
                .execute([id])?;
                drop_words(db, id)?;
                next = db
                    .prepare_cached("SELECT id FROM note WHERE replaced_by = ?1")?
                    .query_row([id], |row| row.get(0))
                    .optional()?;
            }
        }
        _ => {
            let row: Option<String> = db
                .prepare_cached("SELECT note FROM note WHERE id = ?1")?
                .query_row([id], |row| row.get(0))
                .optional()?;
            if let Some(row) = row {
                let mut note = read_note(&row)?;
                note.reports
                    .extend(body.data["problem"].as_str().map(str::to_owned));
                db.prepare_cached("UPDATE note SET note = ?2 WHERE id = ?1")?
                    .execute(params![id, to_json(&note)])?;
            }
        }
    }
    Ok(())
}

fn insert(db: &Connection, id: u64, event: u64, note: &Note, withdrawn: bool) -> Result<()> {
    let words = words(&note.searchable());
    db.prepare_cached(
        "INSERT OR REPLACE INTO note VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10, ?11, ?12, ?13)",
    )?
    .execute(params![
        id,
        event,
        if withdrawn { "withdrawn" } else { "active" },
        note.project,
        note.private,
        note.text,
        words.len(),
        note.created_at,
        note.updated_at,
        to_json(note),
        note.when,
        note.belongs_to,
        note.until,
    ])?;
    if withdrawn {
        return Ok(());
    }
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    for word in words {
        *counts.entry(word).or_default() += 1;
    }
    let mut statement = db.prepare_cached("INSERT OR REPLACE INTO posting VALUES (?1, ?2, ?3)")?;
    for (word, times) in counts {
        statement.execute(params![word, id, times])?;
    }
    Ok(())
}

fn drop_words(db: &Connection, id: u64) -> Result<()> {
    db.prepare_cached("DELETE FROM posting WHERE note = ?1")?
        .execute([id])?;
    Ok(())
}

fn to_json(note: &Note) -> String {
    serde_json::to_string(note).expect("a note is strings and numbers")
}

struct NotePostings<'a>(&'a Connection);

impl Postings for NotePostings<'_> {
    fn totals(&self) -> Result<(u64, u64)> {
        Ok(self
            .0
            .prepare_cached(
                "SELECT count(*), coalesce(sum(length), 0) FROM note WHERE state = 'active'",
            )?
            .query_row([], |row| Ok((row.get(0)?, row.get(1)?)))?)
    }

    fn starting_with(&self, start: &str) -> Result<Vec<Posting>> {
        let mut statement = self.0.prepare_cached(
            "SELECT word, posting.note, length, times FROM posting JOIN note ON note.id = posting.note
             WHERE word >= ?1 AND word < ?2",
        )?;
        let end = format!("{start}\u{10ffff}");
        let rows = statement.query_map([start, &end], |row| {
            Ok(Posting {
                word: row.get(0)?,
                id: row.get(1)?,
                length: row.get(2)?,
                times: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
