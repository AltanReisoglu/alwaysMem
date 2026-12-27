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
use crate::people::Listener;
use crate::reflex::{self, Rule};
use crate::speak::{self, Said};
use crate::store::{Store, Writer};
use crate::trace::Step;

/// After a failure it waits this long, in milliseconds, and five times longer after each one that follows.
const FIRST_WAIT: u64 = 60_000;
const LONGEST_WAIT: u64 = 3_600_000;
/// In milliseconds. Whatever comes of a look after this comes too late to help.
const STALE: u64 = 2 * 60_000;
/// One poll doesn't look at more runs than this.
const MOST_RUNS: usize = 20;

/// Why it looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The user wants to know whether the model answers.
    Check,
    /// Somebody wrote to the agent.
    Message,
    /// A step failed.
    Error,
    /// The agent goes round in circles, and was told so.
    Circle,
    /// The agent is about to do something that others will notice.
    Job,
}

impl Why {
    pub fn name(self) -> &'static str {
        match self {
            Why::Check => "check",
            Why::Message => "message",
            Why::Error => "error",
            Why::Circle => "circle",
            Why::Job => "job",
        }
    }
}

/// How far a look has come. Whatever a crash leaves behind shows in this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// The first agent waits for a look.
    Wanted,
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
            Stage::Wanted => "wanted",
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
    /// The last event that it has read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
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

/// Which model to ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strength {
    Small,
    Strong,
}

/// What the store has to know of a model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reader {
    pub name: String,
    /// The most that a call can cost, in millionths of a dollar.
    pub most: u64,
}

/// How the second agent works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// Only what happened after this event is read.
    pub since: u64,
    pub purse: Purse,
    pub small: Reader,
    pub strong: Reader,
    /// Whether it tells the first agent what that one overlooks.
    pub speaks: bool,
    /// How long the first agent waits for it before work that others will notice, in milliseconds.
    pub patience: u64,
}

impl Plan {
    pub(crate) fn reader(&self, strength: Strength) -> &Reader {
        match strength {
            Strength::Small => &self.small,
            Strength::Strong => &self.strong,
        }
    }
}

/// Something to ask a model. What it answers goes to `Store::hear`.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub began: Ref,
    pub strength: Strength,
    pub system: &'static str,
    /// The JSON schema of the answer.
    pub schema: Value,
    pub text: String,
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
        begin(&mut writer, context, why, model, most, purse, None, &[])
    }

    /// Whether the agent has something in front of it that the second one should see. `None` if not, or if no model
    /// may be asked now.
    pub fn next_look(&mut self, plan: &Plan) -> Result<Option<Question>> {
        if !plan.speaks {
            return Ok(None);
        }
        let now = self.now();
        for (why, event, context) in self.read(|db| news(db, plan.since, now))? {
            let run = context.run_number();
            if self.passed.get(&run).is_some_and(|passed| *passed >= event) {
                continue;
            }
            let person = Listener::Person(context.person.clone());
            let question = self.listening(person, |store| {
                speak::question(&mut store.write()?, plan, &context, why, event)
            })?;
            if question.is_some() {
                return Ok(question);
            }
            // There is nothing to say about it, and there won't be later.
            self.passed.insert(run, event);
        }
        Ok(None)
    }

    /// Takes in what the model answered, with what it cost in millionths of a dollar if anybody knows.
    pub fn hear(
        &mut self,
        question: &Question,
        spent: Option<u64>,
        answer: std::result::Result<&Value, &str>,
    ) -> Result<()> {
        self.end_look(question.began, spent, answer)?;
        if answer.is_ok() {
            self.settle(question.began)?;
        }
        Ok(())
    }

    /// Finishes what a crash has left: answers that are in the log, but not what follows from them. Whoever asks the
    /// models has to call it once before anything else.
    pub fn settle_looks(&mut self) -> Result<()> {
        let left: Vec<u64> = self.read(|db| {
            let mut statement = db.prepare_cached(
                "SELECT began FROM look WHERE stage = 'answered' AND why <> 'check' ORDER BY began",
            )?;
            let rows = statement.query_map([], |row| row.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        for began in left {
            self.settle(Ref::Event(began))?;
        }
        Ok(())
    }

    /// Does what follows from an answer, on behalf of the person that the agent was talking with.
    fn settle(&mut self, began: Ref) -> Result<()> {
        // If it is gone, it was erased, and nothing may follow from it any more.
        let asked = body_of(&self.write()?, began)?;
        let context = asked.as_ref().map(|body| body.context.clone());
        let context = context.unwrap_or_default();
        self.listening(Listener::Person(context.person.clone()), |store| {
            let mut writer = store.write()?;
            let (why, _) = open_look(writer.db(), began)?;
            let answer: Option<u64> = writer
                .db()
                .prepare_cached("SELECT answer FROM look WHERE 'k-' || began = ?1")?
                .query_row([began.to_string()], |row| row.get(0))?;
            let answered = match answer {
                Some(answer) => body_of(&writer, Ref::Event(answer))?,
                None => None,
            };
            let data = match (asked, answered) {
                (Some(asked), Some(answered)) => {
                    let read = serde_json::from_value::<Vec<Ref>>(asked.data["read"].clone());
                    speak::check(&writer, &answered.data["answer"], &read.unwrap_or_default())?
                }
                _ => json!({}),
            };
            let mut draft = Draft::new(Kind::Look, Author::Code)
                .about(began)
                .body(&context, &data);
            draft.look = Some(Look {
                stage: Stage::Done,
                why,
                spent: 0,
                until: None,
            });
            writer.append(draft)?;
            Ok(())
        })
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
        let context = body_of(&writer, began)?
            .map(|body| body.context)
            .unwrap_or_default();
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
            until: None,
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
            until: None,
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

pub(crate) fn body_of(writer: &Writer, event: Ref) -> Result<Option<Body>> {
    let Ref::Event(number) = event else {
        return Err(Error::NotFound(event));
    };
    let content: Option<String> = writer
        .db()
        .prepare_cached("SELECT content FROM event WHERE id = ?1")?
        .query_row([number], |row| row.get(0))
        .optional()?
        .flatten();
    writer.store().body(content.as_deref())
}

/// Writes down that a model is about to be asked, if there is money for it. `read` is what it gets to see.
#[expect(clippy::too_many_arguments)]
pub(crate) fn begin(
    writer: &mut Writer,
    context: &Context,
    why: Why,
    model: &str,
    most: u64,
    purse: &Purse,
    until: Option<u64>,
    read: &[Ref],
) -> Result<Began> {
    if let Some(kept) = kept_from(writer.db(), writer.now(), most, purse)? {
        return Ok(kept);
    }
    let mut data = json!({"model": model});
    if !read.is_empty() {
        data["read"] = json!(read);
    }
    let mut draft = Draft::new(Kind::Look, Author::Code).body(context, &data);
    draft.look = Some(Look {
        stage: Stage::Began,
        why,
        spent: most,
        until,
    });
    Ok(Began::Go(Ref::Event(writer.append(draft)?.id)))
}

/// Why no model may be asked now, if none may.
fn kept_from(db: &Connection, now: u64, most: u64, purse: &Purse) -> Result<Option<Began>> {
    let spending = spending(db, now)?;
    if let Some(until) = spending.resting {
        return Ok(Some(Began::Resting(until)));
    }
    let is_spent = spending.money + most > purse.money || spending.looks >= purse.looks;
    Ok(is_spent.then_some(Began::Spent))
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

/// What nobody has looked at yet: why, the event, and where it happened. The most urgent first.
fn news(db: &Connection, since: u64, now: u64) -> Result<Vec<(Why, u64, Context)>> {
    let mut statement = db.prepare_cached(
        "SELECT news.run, why, news.event, project, session, agent, person FROM news JOIN event ON event.id = news.event
         WHERE news.event > ?1 AND news.at >= ?2 ORDER BY why = 'job' DESC, news.event DESC LIMIT ?3",
    )?;
    let rows = statement.query_map(
        params![since, now.saturating_sub(STALE), MOST_RUNS],
        |row| {
            let context = Context {
                project: row.get(3)?,
                session: row.get(4)?,
                agent: row.get(5)?,
                person: row.get(6)?,
            };
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get(2)?,
                context,
            ))
        },
    )?;
    let mut found = Vec::new();
    for row in rows {
        let (run, why, event, context) = row?;
        let Ok(why) = serde_json::from_value(Value::from(why)) else {
            continue;
        };
        // It could say nothing now, so there is no need to ask.
        if why != Why::Job && (is_waiting(db, run)? || !reflex::may_speak(db, run)?) {
            continue;
        }
        found.push((why, event, context));
    }
    Ok(found)
}

fn is_waiting(db: &Connection, run: i64) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM box WHERE run = ?1)")?
        .query_row([run], |row| row.get(0))?)
}

impl Writer<'_> {
    /// Asks for a look before a step that others will notice. Gives the number to wait for, or `None` if there is
    /// nothing to wait for.
    pub fn want_look(
        &mut self,
        plan: &Plan,
        context: &Context,
        step: &Step,
    ) -> Result<Option<u64>> {
        let run = context.run_number();
        let mut draft = Draft::new(Kind::Look, Author::Code).body(context, step);
        let act = reflex::number_of(draft.clean());
        if let (Some(before), Some(at)) = asked(self.db(), run)?
            && before == act
            && reflex::steps_since(self.db(), run, at)? < reflex::STEPS_BETWEEN
        {
            return Ok(None); // It is about to do what it was stopped at a moment ago.
        }
        let most = plan.reader(speak::BEFORE_A_JOB).most;
        if kept_from(self.db(), self.now(), most, &plan.purse)?.is_some()
            || speak::material(self, context, Why::Job, u64::MAX)?.is_none()
        {
            return Ok(None);
        }
        draft.look = Some(Look {
            stage: Stage::Wanted,
            why: Why::Job,
            spent: 0,
            until: None,
        });
        Ok(Some(self.append(draft)?.id))
    }
}

/// The last step that the agent waited with, and when.
pub(crate) fn asked(db: &Connection, run: i64) -> Result<(Option<i64>, Option<u64>)> {
    Ok(db
        .prepare_cached("SELECT asked, asked_at FROM watched WHERE run = ?1")?
        .query_row([run], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?
        .unwrap_or_default())
}

/// Whether the look that somebody waits for is over, however it went.
pub(crate) fn is_over(db: &Connection, run: i64, wanted: u64) -> Result<bool> {
    Ok(db
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM look WHERE run = ?1 AND until >= ?2 AND stage = 'done')",
        )?
        .query_row(params![run, wanted], |row| row.get(0))?)
}

/// What waits in the box for this run, with why it was looked for and up to where it had read.
pub(crate) fn in_the_box(db: &Connection, run: i64) -> Result<Option<(Why, u64, Said)>> {
    let row: Option<(String, u64, String)> = db
        .prepare_cached("SELECT why, until, said FROM box WHERE run = ?1")?
        .query_row([run], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .optional()?;
    let Some((why, until, said)) = row else {
        return Ok(None);
    };
    let why = serde_json::from_value(Value::from(why));
    Ok(match (why, serde_json::from_str(&said)) {
        (Ok(why), Ok(said)) => Some((why, until, said)),
        _ => None,
    })
}

/// Takes in a step: is there something to look at?
pub(crate) fn notice(db: &Connection, event: &Envelope, body: &Body) -> Result<()> {
    let run = body.context.run_number();
    if event.kind == Kind::Wake {
        let is_small = body.data["source"] == "subagent";
        db.prepare_cached("INSERT OR REPLACE INTO watched VALUES (?1, ?2, NULL, NULL)")?
            .execute(params![run, is_small])?;
        // It was about what is no longer in the context.
        db.prepare_cached("DELETE FROM box WHERE run = ?1")?
            .execute([run])?;
    }
    let is_small: bool = db
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM watched WHERE run = ?1 AND is_small)")?
        .query_row([run], |row| row.get(0))?;
    if is_small {
        return Ok(()); // A subagent has a small job, and is gone before anybody could help.
    }
    let circles = event
        .hint
        .as_ref()
        .is_some_and(|hint| !hint.held && ![Rule::Watcher, Rule::Constraint].contains(&hint.rule));
    let has_text = || {
        body.data["text"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty())
    };
    let why = match event.kind {
        _ if circles => Why::Circle,
        Kind::Message if has_text() => Why::Message,
        Kind::After if event.ok == Some(false) && event.by != Author::Code => Why::Error,
        _ => return Ok(()),
    };
    tell_news(db, run, why, event)
}

fn tell_news(db: &Connection, run: i64, why: Why, event: &Envelope) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO news VALUES (?1, ?2, ?3, ?4)")?
        .execute(params![run, why.name(), event.id, event.at])?;
    Ok(())
}

pub(crate) fn apply(
    db: &Connection,
    event: &Envelope,
    look: &Look,
    body: Option<&Body>,
) -> Result<()> {
    let text = |name: &str| body.and_then(|body| body.data[name].as_str());
    let run = body.map(|body| body.context.run_number());
    match (look.stage, event.subject) {
        (Stage::Wanted, _) => {
            if let (Some(run), Some(body)) = (run, body) {
                tell_news(db, run, look.why, event)?;
                db.prepare_cached(
                    "INSERT INTO watched VALUES (?1, FALSE, ?2, ?3)
                     ON CONFLICT DO UPDATE SET asked = excluded.asked, asked_at = excluded.asked_at",
                )?
                .execute(params![run, reflex::number_of(&body.data), event.id])?;
            }
        }
        (Stage::Began, _) => {
            db.prepare_cached(
                "INSERT INTO look VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL, ?7, ?8)",
            )?
            .execute(params![
                event.id,
                event.at,
                look.stage.name(),
                look.why.name(),
                look.spent,
                text("model"),
                run.filter(|_| look.until.is_some()),
                look.until,
            ])?;
            // Nobody will look a second time, not even if this look comes to nothing.
            db.prepare_cached("DELETE FROM news WHERE run = ?1 AND event <= ?2")?
                .execute(params![run, look.until])?;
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
            if let Some(said) = body.and_then(|body| body.data.get("said")) {
                let mut said = said.clone();
                said["look"] = Ref::Event(began).to_string().into();
                db.prepare_cached(
                    "INSERT OR REPLACE INTO box SELECT run, began, why, until, ?2 FROM look
                     WHERE began = ?1 AND run IS NOT NULL",
                )?
                .execute(params![began, said.to_string()])?;
            }
        }
        _ => {}
    }
    Ok(())
}
