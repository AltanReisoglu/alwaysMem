//! Who is listening. What was learned while talking with one person is told to nobody else, unless it is shared.
//!
//! This is done in one place, for every query: those that end up in front of an agent read from `heard_note` and
//! the like, which only have what the listener may hear. Taking in the log has to read the tables themselves, since
//! what is known can't depend on who asks.
//!
//! A group is a listener of its own. It hears what was said in the group, and so does everybody who has written there,
//! also when they talk with the agent alone. The other way round nothing gets out.
//!
//! It keeps an agent from mixing people up. It is no lock: whoever can read the folder can read everything.

use rusqlite::{Connection, params};

use crate::error::Result;
use crate::event::{Context, Ref};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Listener {
    /// Whoever the memory belongs to. They get to see all of it.
    #[default]
    Owner,
    /// An agent that is talking with this person or group, or with nobody in particular.
    Person(Option<String>),
}

/// The tables with a `person` that alone may hear what is in the row.
const TABLES: [&str; 6] = ["event", "note", "task", "obligation", "job", "life"];

/// Until somebody says who is listening, nobody in particular is.
pub(crate) fn prepare(db: &Connection) -> Result<()> {
    db.pragma_update(None, "temp_store", "MEMORY")?;
    let mut all = "CREATE TEMP TABLE listener (is_owner INTEGER, name TEXT);
        INSERT INTO listener VALUES (0, NULL);"
        .to_owned();
    for table in TABLES {
        all.push_str(&format!(
            "CREATE TEMP VIEW heard_{table} AS SELECT * FROM main.{table} WHERE person IS NULL
             OR EXISTS (SELECT 1 FROM temp.listener WHERE is_owner OR name = person);"
        ));
    }
    Ok(db.execute_batch(&all)?)
}

pub(crate) fn listen(db: &Connection, listener: &Listener) -> Result<()> {
    let (is_owner, name) = match listener {
        Listener::Owner => (true, None),
        Listener::Person(name) => (false, name.as_deref()),
    };
    db.prepare_cached("DELETE FROM temp.listener")?
        .execute([])?;
    db.prepare_cached(
        "INSERT INTO temp.listener SELECT ?1, ?2 UNION SELECT 0, place FROM main.member WHERE person = ?2",
    )?
    .execute(params![is_owner, name])?;
    Ok(())
}

/// Whoever writes in a group is one of those who hear what is said there.
pub(crate) fn apply(db: &Connection, context: &Context) -> Result<()> {
    if let (Some(place), Some(person)) = (&context.person, &context.speaker)
        && place != person
    {
        db.prepare_cached("INSERT OR IGNORE INTO member VALUES (?1, ?2)")?
            .execute([person, place])?;
    }
    Ok(())
}

/// Whether whoever is listening can't look everything up, since somebody else was talked with too.
pub(crate) fn is_partial(db: &Connection) -> Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM main.event WHERE person IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM temp.listener WHERE is_owner OR name = person))";
    Ok(db.prepare_cached(sql)?.query_row([], |row| row.get(0))?)
}

/// Whether everybody may hear of this note, task or obligation.
pub(crate) fn is_for_everybody(db: &Connection, what: Ref) -> Result<bool> {
    let (table, number) = match what {
        Ref::Note(number) => ("note", number),
        Ref::Task(number) => ("task", number),
        Ref::Obligation(number) => ("obligation", number),
        _ => return Ok(false),
    };
    let sql =
        format!("SELECT EXISTS (SELECT 1 FROM main.{table} WHERE id = ?1 AND person IS NULL)");
    Ok(db
        .prepare_cached(&sql)?
        .query_row([number], |row| row.get(0))?)
}

/// Whether this is there, but not for whoever is listening.
pub(crate) fn is_kept(db: &Connection, what: Ref) -> Result<bool> {
    let (table, id) = match what {
        Ref::Event(id) => ("event", id),
        Ref::Note(id) => ("note", id),
        Ref::Task(id) => ("task", id),
        Ref::Obligation(id) => ("obligation", id),
    };
    Ok(db
        .prepare_cached(&format!(
            "SELECT EXISTS (SELECT 1 FROM {table} WHERE id = ?1)
             AND NOT EXISTS (SELECT 1 FROM heard_{table} WHERE id = ?1)"
        ))?
        .query_row([id], |row| row.get(0))?)
}

/// A blank name is no name.
pub(crate) fn name(person: Option<String>) -> Option<String> {
    person
        .map(|person| person.trim().to_owned())
        .filter(|person| !person.is_empty())
}
