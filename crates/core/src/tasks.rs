//! Where the work stands, apart from any summary of a conversation.
//!
//! The agent sends what changed, and the code keeps the whole. It also keeps the agent honest:
//! an item only counts as verified with a step that went well behind it.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::event::{Author, Body, Context, Draft, Envelope, Kind, Ref};
use crate::notes::Scope;
use crate::ontology::LinkKind;
use crate::store::{Store, Writer};
use crate::{people, view};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Somebody saw that it is so.
    Seen,
    /// The agent says that it did it.
    #[default]
    Done,
    /// A step that went well shows it.
    Verified,
    /// Nobody has checked it. It is only for this task.
    Assumed,
}

impl Status {
    pub fn name(self) -> &'static str {
        match self {
            Status::Seen => "seen",
            Status::Done => "done",
            Status::Verified => "verified",
            Status::Assumed => "assumed",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Item {
    pub what: String,
    #[serde(default)]
    pub status: Status,
    /// The step that shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Ref>,
}

/// How sure it is that a way doesn't work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// It didn't work this time.
    #[default]
    Failed,
    /// It can't work.
    Impossible,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Attempt {
    pub what: String,
    pub why: String,
    #[serde(default)]
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Ref>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Closed {
    Done,
    Dropped,
}

/// What changed. Lists are added to, and the rest is replaced.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct TaskChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    /// Why somebody wants it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    /// The very next step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Item>,
    /// What somebody asked for, and not what you decided yourself.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requirements: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub proposals: Vec<String>,
    /// Open questions. One that `answered` names is taken off.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub answered: Vec<String>,
    /// Ways that were tried and didn't work.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tried: Vec<Attempt>,
    /// Values that the work depends on, such as a port.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed: Option<Closed>,
    /// True to tell the task to everybody. By default only the person you are talking with hears of it, if there are several.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub share: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    pub goal: String,
    pub purpose: String,
    pub next: String,
    pub items: Vec<Item>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requirements: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub proposals: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tried: Vec<Attempt>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed: Option<Closed>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StoredTask {
    pub id: Ref,
    pub project: Option<String>,
    pub updated_at: u64,
    /// The last event that the agent took into account here.
    #[serde(skip)]
    pub last_event: u64,
    #[serde(skip)]
    pub private: bool,
    /// The only person who gets to hear of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub belongs_to: Option<String>,
    #[serde(flatten)]
    pub task: Task,
}

impl Task {
    fn change(&mut self, change: TaskChange) {
        for (field, new) in [
            (&mut self.goal, change.goal),
            (&mut self.purpose, change.purpose),
            (&mut self.next, change.next),
        ] {
            if let Some(new) = new {
                *field = new;
            }
        }
        for item in change.items {
            // The same item again is news about it.
            match self.items.iter_mut().find(|old| old.what == item.what) {
                Some(old) => *old = item,
                None => self.items.push(item),
            }
        }
        for (list, new) in [
            (&mut self.requirements, change.requirements),
            (&mut self.proposals, change.proposals),
            (&mut self.questions, change.questions),
        ] {
            for text in new {
                if !list.contains(&text) {
                    list.push(text);
                }
            }
        }
        self.questions
            .retain(|question| !change.answered.contains(question));
        for attempt in change.tried {
            match self.tried.iter_mut().find(|old| old.what == attempt.what) {
                Some(old) => *old = attempt,
                None => self.tried.push(attempt),
            }
        }
        self.settings.extend(change.settings);
        self.closed = change.closed.or(self.closed);
    }

    fn missing(&self) -> Option<&'static str> {
        let empty = |text: &str| text.trim().is_empty();
        if empty(&self.goal) {
            Some("a task needs a `goal`: what should be true at the end")
        } else if empty(&self.purpose) {
            Some("a task needs a `purpose`: why somebody wants it")
        } else if empty(&self.next) && self.closed.is_none() {
            Some("an open task needs `next`: the very next step")
        } else {
            None
        }
    }
}

impl Store {
    /// Begins a task, or changes the one that `task` names.
    pub fn change_task(
        &mut self,
        context: &Context,
        task: Option<Ref>,
        change: TaskChange,
    ) -> Result<StoredTask> {
        self.change_task_by(Author::Agent, context, task, change)
    }

    pub(crate) fn change_task_by(
        &mut self,
        by: Author,
        context: &Context,
        task: Option<Ref>,
        change: TaskChange,
    ) -> Result<StoredTask> {
        let mut writer = self.write()?;
        let (id, mut now, context) = match task {
            Some(id) => {
                let old = heard(writer.db(), id)?;
                // It stays where it began, even if the agent works on it from elsewhere.
                let context = Context {
                    project: old.project.clone(),
                    person: old.belongs_to.clone().or_else(|| context.person.clone()),
                    ..context.clone()
                };
                (id, old.task, context)
            }
            None => (
                Ref::Task(view::next_number(writer.db(), "last_g")?),
                Task::default(),
                context.clone(),
            ),
        };
        check_sources(&writer, &change)?;
        now.change(change.clone());
        if let Some(problem) = now.missing() {
            return Error::invalid(problem);
        }
        let sources = change
            .items
            .iter()
            .filter_map(|item| item.source)
            .chain(change.tried.iter().filter_map(|attempt| attempt.source));
        let draft = Draft::new(Kind::Task, by)
            .about(id)
            .links(LinkKind::Source, sources)
            .body(&context, &change);
        writer.append(draft)?;
        stored(writer.db(), id)
    }

    pub fn task(&mut self, id: Ref) -> Result<StoredTask> {
        self.read(|db| heard(db, id))
    }

    /// Those that aren't closed, the latest changed first.
    pub fn open_tasks(&mut self, scope: Scope) -> Result<Vec<StoredTask>> {
        self.read(|db| open(db, scope))
    }
}

fn check_sources(writer: &Writer, change: &TaskChange) -> Result<()> {
    for attempt in &change.tried {
        if attempt.why.trim().is_empty() {
            return Error::invalid("say in `why` what went wrong with what was tried");
        }
        if let Some(source) = attempt.source {
            writer.known_event(source)?;
        }
    }
    for item in &change.items {
        let shown = match item.source {
            Some(source) => {
                let number = writer.known_event(source)?;
                writer.db().query_row(
                    "SELECT kind = 'after' AND ok IS 1 FROM event WHERE id = ?1",
                    [number],
                    |row| row.get(0),
                )?
            }
            None => false,
        };
        if item.status == Status::Verified && !shown {
            return Error::invalid(format!(
                "{:?} can't be verified yet: give as `source` the number of a step that went well and shows it. \
                 Look for it in the history, or use the status `done`",
                item.what
            ));
        }
    }
    Ok(())
}

pub(crate) fn open(db: &Connection, scope: Scope) -> Result<Vec<StoredTask>> {
    let (all, project) = scope.parts();
    let mut statement = db.prepare_cached(
        "SELECT id, project, updated_at, last_event, private, task, person FROM heard_task
         WHERE open AND (?1 OR project IS NULL OR project IS ?2) ORDER BY last_event DESC",
    )?;
    let rows = statement.query_map(params![all, project], read_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The task, if whoever is listening may hear of it.
pub(crate) fn heard(db: &Connection, id: Ref) -> Result<StoredTask> {
    if people::is_kept(db, id)? {
        return Err(Error::NotFound(id));
    }
    stored(db, id)
}

fn stored(db: &Connection, id: Ref) -> Result<StoredTask> {
    let Ref::Task(number) = id else {
        return Error::invalid(format!("{id} is no task. Tasks look like g-12"));
    };
    db.prepare_cached(
        "SELECT id, project, updated_at, last_event, private, task, person FROM task WHERE id = ?1",
    )?
    .query_row([number], read_row)
    .optional()?
    .ok_or(Error::NotFound(id))
}

fn read_row(row: &rusqlite::Row) -> rusqlite::Result<StoredTask> {
    let json: String = row.get(5)?;
    Ok(StoredTask {
        id: Ref::Task(row.get(0)?),
        project: row.get(1)?,
        updated_at: row.get(2)?,
        last_event: row.get(3)?,
        private: row.get(4)?,
        belongs_to: row.get(6)?,
        task: serde_json::from_str(&json).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                5,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
    })
}

pub(crate) fn apply(db: &Connection, event: &Envelope, body: &Body) -> Result<()> {
    let (Some(what @ Ref::Task(id)), Ok(change)) = (
        event.subject,
        serde_json::from_value::<TaskChange>(body.data.clone()),
    ) else {
        return view::damaged(db, &format!("the text of k-{}", event.id));
    };
    // What is written into a task that everybody hears of is for everybody.
    let (mut task, person) = match stored(db, what) {
        Ok(old) => (old.task, old.belongs_to),
        Err(Error::NotFound(_)) => (Task::default(), body.context.person.clone()),
        Err(error) => return Err(error),
    };
    let person = person.filter(|_| !change.share);
    task.change(change);
    db.prepare_cached("INSERT OR REPLACE INTO task VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")?
        .execute(params![
            id,
            body.context.project,
            task.closed.is_none(),
            event.private,
            event.at,
            event.id,
            serde_json::to_string(&task).expect("a task is strings and lists"),
            person,
        ])?;
    // The steps of this run belong to it from now on.
    let run = format!("task\n{}", body.context.run());
    if task.closed.is_none() {
        view::set_meta(db, &run, what.to_string())
    } else {
        view::drop_meta(db, &run)
    }
}
