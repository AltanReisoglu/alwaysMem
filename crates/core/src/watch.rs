//! The second agent. It reads what the first one did, writes down what is worth keeping, and speaks up when the first
//! one overlooks something.
//!
//! It asks a model, and that costs money. So each look goes into the log before the model is asked, with the most that
//! it can cost, and once more when the answer is there. Neither a crash nor a restart makes it forget what it spent.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clock::midnight;
use crate::error::{Error, Result};
use crate::event::{Author, Body, Context, Draft, Envelope, Kind, Ref};
use crate::store::{Store, Writer};

/// After a failure it waits this long, in milliseconds, and five times longer after each one that follows.
const FIRST_WAIT: u64 = 60_000;
const LONGEST_WAIT: u64 = 3_600_000;

/// Why it looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The user wants to know whether the model answers.
    Check,
}

impl Why {
    pub fn name(self) -> &'static str {
        match self {
            Why::Check => "check",
        }
    }
}

/// How far a look has come. Whatever a crash leaves behind shows in this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// The model is being asked.
    Began,
    /// The answer is in the log, but what follows from it may not be yet.
    Answered,
    /// Everything that follows from it is in the log.
    Done,
}

impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Stage::Began => "began",
            Stage::Answered => "answered",
            Stage::Done => "done",
        }
    }
}

/// What the log says about a look.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub stage: Stage,
    pub why: Why,
    /// In millionths of a dollar. Until there is an answer, it is the most that we expect.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub spent: u64,
}

fn is_zero(number: &u64) -> bool {
    *number == 0
}

/// How much the second agent may spend from midnight to midnight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Purse {
    /// In millionths of a dollar.
    pub money: u64,
    /// For models that don't say what they cost.
    pub looks: u64,
}

/// Whether the model may be asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Began {
    Go(Ref),
    /// Not before tomorrow.
    Spent,
    /// The model failed lately, so not before this time.
    Resting(u64),
}

/// What it has spent since midnight.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spending {
    /// In millionths of a dollar.
    pub money: u64,
    pub looks: u64,
    pub failed: u64,
    /// What went wrong the last time, if the last time went wrong.
    pub problem: Option<String>,
    /// When it will ask again, if it is resting.
    pub resting: Option<u64>,
}

impl Store {
    /// Notes that a model is about to be asked, if there is money left for it. `most` is what that can cost.
    pub fn begin_look(
        &mut self,
        context: &Context,
        why: Why,
        model: &str,
        most: u64,
        purse: &Purse,
    ) -> Result<Began> {
        let mut writer = self.write()?;
        let now = writer.now();
        let spending = spending(writer.db(), now)?;
        if let Some(until) = spending.resting {
            return Ok(Began::Resting(until));
        }
        if spending.money + most > purse.money || spending.looks >= purse.looks {
            return Ok(Began::Spent);
        }
        let look = Look {
            stage: Stage::Began,
            why,
            spent: most,
        };
        let mut draft =
            Draft::new(Kind::Look, Author::Code).body(context, &json!({"model": model}));
        draft.look = Some(look);
        Ok(Began::Go(Ref::Event(writer.append(draft)?.id)))
    }

    /// Notes what the model answered, or what went wrong, and what it really cost.
    pub fn end_look(
        &mut self,
        began: Ref,
        spent: Option<u64>,
        answer: std::result::Result<&Value, &str>,
    ) -> Result<()> {
        let mut writer = self.write()?;
        let (why, most) = open_look(writer.db(), began)?;
        let context = context_of(&writer, began)?;
        let (stage, data) = match answer {
            Ok(answer) => (Stage::Answered, json!({"answer": answer})),
            // Nothing will follow from it.
            Err(problem) => (Stage::Done, json!({"failed": problem})),
        };
        let mut draft = Draft::new(Kind::Look, Author::Code)
            .about(began)
            .body(&context, &data);
        draft.ok = Some(answer.is_ok());
        draft.look = Some(Look {
            stage,
            why,
            spent: spent.unwrap_or(most),
        });
        writer.append(draft)?;
        Ok(())
    }

    /// Notes that everything that follows from the answer is in the log.
    pub fn finish_look(&mut self, began: Ref) -> Result<()> {
        let mut writer = self.write()?;
        let (why, _) = open_look(writer.db(), began)?;
        let mut draft = Draft::new(Kind::Look, Author::Code).about(began);
        draft.look = Some(Look {
            stage: Stage::Done,
            why,
            spent: 0,
        });
        writer.append(draft)?;
        Ok(())
    }

    /// What the second agent has spent since midnight.
    pub fn spending(&mut self) -> Result<Spending> {
        let now = self.now();
        self.read(|db| spending(db, now))
    }
}

fn open_look(db: &Connection, began: Ref) -> Result<(Why, u64)> {
    let Ref::Event(number) = began else {
        return Err(Error::NotFound(began));
    };
    let row: Option<(String, u64)> = db
        .prepare_cached("SELECT why, spent FROM look WHERE began = ?1 AND stage <> 'done'")?
        .query_row([number], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let (why, spent) = row.ok_or(Error::NotFound(began))?;
    let why = serde_json::from_value(Value::from(why)).map_err(|_| Error::NotFound(began))?;
    Ok((why, spent))
}

fn context_of(writer: &Writer, event: Ref) -> Result<Context> {
    let Ref::Event(number) = event else {
        return Err(Error::NotFound(event));
    };
    let content: Option<String> = writer
        .db()
        .prepare_cached("SELECT content FROM event WHERE id = ?1")?
        .query_row([number], |row| row.get(0))
        .optional()?
        .flatten();
    let body = writer.store().body(content.as_deref())?;
    Ok(body.map(|body| body.context).unwrap_or_default())
}

fn spending(db: &Connection, now: u64) -> Result<Spending> {
    let mut spending: Spending = db
        .prepare_cached(
            "SELECT coalesce(sum(spent), 0), count(*), count(failed) FROM look WHERE at >= ?1",
        )?
        .query_row([midnight(now)], |row| {
            Ok(Spending {
                money: row.get(0)?,
                looks: row.get(1)?,
                failed: row.get(2)?,
                ..Spending::default()
            })
        })?;
    let mut statement = db.prepare_cached(
        "SELECT at, failed FROM look WHERE stage <> 'began' ORDER BY began DESC LIMIT 5",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, u64>(0)?, row.get::<_, Option<String>>(1)?))
    })?;
    let mut wait = 0;
    let mut last = 0;
    for row in rows {
        let (at, Some(problem)) = row? else { break };
        last = last.max(at);
        wait = if wait == 0 { FIRST_WAIT } else { wait * 5 };
        spending.problem.get_or_insert(problem);
    }
    let until = last + wait.min(LONGEST_WAIT);
    spending.resting = (wait > 0 && until > now).then_some(until);
    Ok(spending)
}

pub(crate) fn apply(
    db: &Connection,
    event: &Envelope,
    look: &Look,
    body: Option<&Body>,
) -> Result<()> {
    let text = |name: &str| body.and_then(|body| body.data[name].as_str());
    match (look.stage, event.subject) {
        (Stage::Began, _) => {
            db.prepare_cached("INSERT INTO look VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL)")?
                .execute(params![
                    event.id,
                    event.at,
                    look.stage.name(),
                    look.why.name(),
                    look.spent,
                    text("model"),
                ])?;
        }
        (_, Some(Ref::Event(began))) if event.ok.is_some() => {
            let failed = (event.ok == Some(false))
                .then(|| text("failed").unwrap_or("nobody knows why any more"));
            db.prepare_cached(
                "UPDATE look SET at = ?2, stage = ?3, spent = ?4, answer = ?5, failed = ?6 WHERE began = ?1",
            )?
            .execute(params![
                began,
                event.at,
                look.stage.name(),
                look.spent,
                event.id,
                failed
            ])?;
        }
        (_, Some(Ref::Event(began))) => {
            db.prepare_cached("UPDATE look SET stage = ?2 WHERE began = ?1")?
                .execute(params![began, look.stage.name()])?;
        }
        _ => {}
    }
    Ok(())
}
