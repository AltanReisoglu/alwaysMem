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
use crate::life;
use crate::open::Open;
use crate::people::Listener;
use crate::reflex::{self, Rule};
use crate::speak::{self, Said};
use crate::store::{Store, Writer};
use crate::trace::Step;
use crate::write;

/// After a failure it waits this long, in milliseconds, and five times longer after each one that follows.
const FIRST_WAIT: u64 = 60_000;
const LONGEST_WAIT: u64 = 3_600_000;
/// In milliseconds. Whatever comes of a look after this comes too late to help.
const STALE: u64 = 2 * 60_000;
/// One poll doesn't look at more runs than this.
const MOST_RUNS: usize = 20;
/// After so many steps it reads them, even if the turn goes on.
const MANY_STEPS: usize = 40;
/// So many times it tries to read the same steps.
const MOST_TRIES: usize = 3;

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
    /// The small model has found something that may be worth saying.
    Hunch,
    /// The agent is about to do something that others will notice.
    Job,
    /// The agent has ended its turn.
    End,
    /// The context of the agent is about to be cut.
    Cut,
    /// A long turn that goes on.
    Many,
    /// A stretch of the life so far needs a line.
    Life,
}

/// The two things that it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Errand {
    /// It tells the first agent what that one overlooks. This has to be quick.
    Speak,
    /// It writes down what will be needed later.
    Write,
}

impl Why {
    pub fn name(self) -> &'static str {
        match self {
            Why::Check => "check",
            Why::Message => "message",
            Why::Error => "error",
            Why::Circle => "circle",
            Why::Hunch => "hunch",
            Why::Job => "job",
            Why::End => "end",
            Why::Cut => "cut",
            Why::Many => "many",
            Why::Life => "life",
        }
    }

    pub fn errand(self) -> Errand {
        match self {
            Why::End | Why::Cut | Why::Many | Why::Life => Errand::Write,
            _ => Errand::Speak,
        }
    }

    /// Whether the small model first decides if there is anything to say, since there mostly isn't. While the agent
    /// waits there is no time for that.
    pub fn is_sifted(self) -> bool {
        matches!(self, Why::Message | Why::Error | Why::Circle)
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
    /// Whether it writes down what will be needed later.
    pub writes: bool,
    /// Who does that.
    pub writer: Strength,
    /// What of a talk with one person may be told to everybody. `None` means nothing.
    pub open: Option<Open>,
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

/// Why there is no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub text: String,
    /// It isn't about this question: no login, no connection, or a limit that is reached.
    pub is_down: bool,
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

/// A look that is over, or not yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Looked {
    pub id: Ref,
    pub at: u64,
    pub why: String,
    pub is_over: bool,
    pub model: Option<String>,
    /// In millionths of a dollar.
    pub spent: u64,
    pub failed: Option<String>,
    /// `worth`, `said` or `wrote`, and `dropped` with the reasons.
    pub came: Value,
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
        let reader = Reader {
            name: model.to_owned(),
            most,
        };
        begin(&mut writer, context, why, &reader, purse, None, json!({}))
    }

    /// Whether there is something to look at. `None` if not, or if no model may be asked now.
    pub fn next_look(&mut self, plan: &Plan, errand: Errand) -> Result<Option<Question>> {
        let is_on = match errand {
            Errand::Speak => plan.speaks,
            Errand::Write => plan.writes,
        };
        if !is_on {
            return Ok(None);
        }
        let now = self.now();
        let found = self.read(|db| match errand {
            Errand::Speak => to_speak_of(db, plan.since, now),
            Errand::Write => to_write_down(db, plan.since),
        })?;
        for (why, event, context) in found {
            let key = (errand, context.run_number());
            if self.passed.get(&key).is_some_and(|passed| *passed >= event) {
                continue;
            }
            let person = Listener::Person(context.person.clone());
            let question = self.listening(person, |store| {
                let mut writer = store.write()?;
                match errand {
                    Errand::Speak => speak::question(&mut writer, plan, &context, why, event),
                    Errand::Write => write::question(&mut writer, plan, &context, why, event),
                }
            })?;
            match question {
                Asking::Go(question) => return Ok(Some(question)),
                Asking::Nothing => {
                    self.passed.insert(key, event);
                }
                Asking::NotNow => return Ok(None),
            }
        }
        match errand {
            Errand::Speak => Ok(None),
            Errand::Write => life::question(self, plan),
        }
    }

    /// Takes in what the model answered, with what it cost in millionths of a dollar if anybody knows.
    pub fn hear(
        &mut self,
        question: &Question,
        spent: Option<u64>,
        answer: std::result::Result<&Value, &Problem>,
    ) -> Result<()> {
        // Something that the model has read may have been erased since. Then its words must not stay either.
        let erased = Problem {
            text: "something was erased in the meantime".to_owned(),
            is_down: false,
        };
        let answer = match self.has_erased_since(question.began)? {
            true => Err(&erased),
            false => answer,
        };
        self.end_look(question.began, spent, answer)?;
        if answer.is_ok() {
            self.settle(question.began)?;
        }
        Ok(())
    }

    fn has_erased_since(&mut self, event: Ref) -> Result<bool> {
        let Ref::Event(number) = event else {
            return Err(Error::NotFound(event));
        };
        self.read(|db| {
            Ok(db
                .prepare_cached(
                    "SELECT EXISTS (SELECT 1 FROM event WHERE kind = 'erase' AND id > ?1)",
                )?
                .query_row([number], |row| row.get(0))?)
        })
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
            let writer = store.write()?;
            let (why, _) = open_look(writer.db(), began)?;
            let answer: Option<u64> = writer
                .db()
                .prepare_cached("SELECT answer FROM look WHERE 'k-' || began = ?1")?
                .query_row([began.to_string()], |row| row.get(0))?;
            let answered = match answer {
                Some(answer) => body_of(&writer, Ref::Event(answer))?,
                None => None,
            };
            drop(writer);
            let data = match (asked, answered) {
                (Some(asked), Some(answered)) if why == Why::Life => {
                    let answer = &answered.data["answer"];
                    life::take_in(&mut store.write()?, &asked, began, answer)?
                }
                (Some(asked), Some(answered)) => {
                    let (answer, read) = (&answered.data["answer"], read_by(&asked));
                    match why.errand() {
                        Errand::Speak if why.is_sifted() => speak::sifted(why, answer, &read),
                        Errand::Speak => speak::check(&store.write()?, answer, &read)?,
                        Errand::Write => write::take_in(store, &asked, began, answer)?,
                    }
                }
                _ => json!({}),
            };
            let mut writer = store.write()?;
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
        answer: std::result::Result<&Value, &Problem>,
    ) -> Result<()> {
        let mut writer = self.write()?;
        let (why, most) = open_look(writer.db(), began)?;
        let context = body_of(&writer, began)?
            .map(|body| body.context)
            .unwrap_or_default();
        let (stage, data) = match answer {
            Ok(answer) => (Stage::Answered, json!({"answer": answer})),
            // Nothing will follow from it.
            Err(problem) => (
                Stage::Done,
                json!({"failed": problem.text, "is_down": problem.is_down}),
            ),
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

    /// The latest looks, the newest first.
    pub fn looks(&mut self, limit: usize) -> Result<Vec<Looked>> {
        let writer = self.write()?;
        let mut statement = writer.db().prepare_cached(
            "SELECT began, look.at, why, stage, model, spent, failed,
             (SELECT content FROM event WHERE subject = 'k-' || began AND kind = 'look' ORDER BY id DESC LIMIT 1)
             FROM look ORDER BY began DESC LIMIT ?1",
        )?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = statement.query_map([limit], |row| {
            let looked = Looked {
                id: Ref::Event(row.get(0)?),
                at: row.get(1)?,
                why: row.get(2)?,
                is_over: row.get::<_, String>(3)? == Stage::Done.name(),
                model: row.get(4)?,
                spent: row.get(5)?,
                failed: row.get(6)?,
                came: Value::Null,
            };
            Ok((looked, row.get::<_, Option<String>>(7)?))
        })?;
        rows.map(|row| {
            let (mut looked, content) = row?;
            if looked.is_over
                && looked.failed.is_none()
                && let Some(body) = writer.store().body(content.as_deref())?
            {
                looked.came = body.data;
            }
            Ok(looked)
        })
        .collect()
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

/// What the model got to see.
pub(crate) fn read_by(asked: &Body) -> Vec<Ref> {
    serde_json::from_value(asked.data["read"].clone()).unwrap_or_default()
}

/// Writes down that a model is about to be asked, if there is money for it. `read` in `data` is what it gets to see.
pub(crate) fn begin(
    writer: &mut Writer,
    context: &Context,
    why: Why,
    reader: &Reader,
    purse: &Purse,
    until: Option<u64>,
    mut data: Value,
) -> Result<Began> {
    if let Some(kept) = kept_from(writer.db(), writer.now(), reader.most, purse)? {
        return Ok(kept);
    }
    data["model"] = reader.name.as_str().into();
    let mut draft = Draft::new(Kind::Look, Author::Code).body(context, &data);
    draft.look = Some(Look {
        stage: Stage::Began,
        why,
        spent: reader.most,
        until,
    });
    Ok(Began::Go(Ref::Event(writer.append(draft)?.id)))
}

/// Why no model may be asked now, if none may.
pub(crate) fn kept_from(
    db: &Connection,
    now: u64,
    most: u64,
    purse: &Purse,
) -> Result<Option<Began>> {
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

/// What came of trying to ask.
pub(crate) enum Asking {
    Go(Question),
    /// There is nothing to ask, and there won't be anything later.
    Nothing,
    /// No model may be asked now.
    NotNow,
}

type News = (Why, u64, Context);

const NEWS: &str = "SELECT why, news.event, project, session, agent, person FROM news
    JOIN event ON event.id = news.event";

fn read_news(row: &rusqlite::Row) -> rusqlite::Result<(String, u64, Context)> {
    let context = Context {
        project: row.get(2)?,
        session: row.get(3)?,
        agent: row.get(4)?,
        person: row.get(5)?,
        ..Context::default()
    };
    Ok((row.get(0)?, row.get(1)?, context))
}

fn known((why, event, context): (String, u64, Context)) -> Option<News> {
    let why = serde_json::from_value(Value::from(why)).ok()?;
    Some((why, event, context))
}

/// What the first agent has in front of it and nobody has looked at yet, the most urgent first.
fn to_speak_of(db: &Connection, since: u64, now: u64) -> Result<Vec<News>> {
    let mut statement = db.prepare_cached(&format!(
        "{NEWS} WHERE news.event > ?1 AND news.at >= ?2 AND why NOT IN ('end', 'cut', 'many')
         ORDER BY why = 'job' DESC, why = 'hunch' DESC, news.event DESC LIMIT ?3"
    ))?;
    let rows = statement.query_map(
        params![since, now.saturating_sub(STALE), MOST_RUNS],
        read_news,
    )?;
    let mut found = Vec::new();
    for row in rows {
        let Some(news) = known(row?) else { continue };
        let run = news.2.run_number();
        // It could say nothing now, so there is no need to ask.
        if news.0 == Why::Job || !is_waiting(db, run)? && reflex::may_speak(db, run)? {
            found.push(news);
        }
    }
    Ok(found)
}

/// Turns that nobody has read yet, the oldest first.
fn to_write_down(db: &Connection, since: u64) -> Result<Vec<News>> {
    let mut statement = db.prepare_cached(&format!(
        "{NEWS} LEFT JOIN watched ON watched.run = news.run
         WHERE news.event > max(?1, coalesce(wrote, 0)) AND why IN ('end', 'cut', 'many')
         AND coalesce(tries, 0) < ?2 ORDER BY news.event LIMIT ?3"
    ))?;
    let rows = statement.query_map(params![since, MOST_TRIES, MOST_RUNS], read_news)?;
    let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.into_iter().filter_map(known).collect())
}

/// Up to where the steps of a run were read to write something down.
pub(crate) fn written(db: &Connection, run: i64) -> Result<u64> {
    Ok(db
        .prepare_cached("SELECT wrote FROM watched WHERE run = ?1")?
        .query_row([run], |row| row.get(0))
        .optional()?
        .unwrap_or(0))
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
        let most = plan.reader(speak::SPEAKER).most;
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
        db.prepare_cached(
            "INSERT INTO watched (run, is_small) VALUES (?1, ?2)
             ON CONFLICT DO UPDATE SET is_small = excluded.is_small, asked = NULL, asked_at = NULL",
        )?
        .execute(params![run, is_small])?;
        // It was about what is no longer in the context.
        db.prepare_cached("DELETE FROM box WHERE run = ?1")?
            .execute([run])?;
    }
    if event.kind == Kind::End {
        let why = match body.data["source"].as_str() {
            Some("compact") => Why::Cut,
            _ => Why::End,
        };
        // What got in the way before may be gone.
        db.prepare_cached(
            "INSERT INTO watched (run) VALUES (?1) ON CONFLICT DO UPDATE SET tries = 0",
        )?
        .execute([run])?;
        if why == Why::End {
            // The agent is done with what somebody would have spoken up about.
            db.prepare_cached(
                "DELETE FROM news WHERE run = ?1 AND why NOT IN ('end', 'cut', 'many')",
            )?
            .execute([run])?;
        }
        return tell_news(db, run, why, event);
    }
    let is_step = event.kind == Kind::After && event.by != Author::Code;
    if is_step {
        let steps: usize = db
            .prepare_cached(
                "INSERT INTO watched (run, steps) VALUES (?1, 1)
                 ON CONFLICT DO UPDATE SET steps = steps + 1 RETURNING steps",
            )?
            .query_row([run], |row| row.get(0))?;
        if steps >= MANY_STEPS {
            tell_news(db, run, Why::Many, event)?;
        }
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
        Kind::After if is_step && event.ok == Some(false) => Why::Error,
        _ => return Ok(()),
    };
    tell_news(db, run, why, event)
}

fn tell_news(db: &Connection, run: i64, why: Why, event: &Envelope) -> Result<()> {
    tell_news_from(db, run, why, event, event.at)
}

/// `at` is the time of what it is about, since all of it gets too old to be of help.
fn tell_news_from(db: &Connection, run: i64, why: Why, event: &Envelope, at: u64) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO news VALUES (?1, ?2, ?3, ?4)")?
        .execute(params![run, why.name(), event.id, at])?;
    Ok(())
}

/// Notes up to where a run was read to write something down.
fn have_read(db: &Connection, began: u64, is_answered: bool, is_down: bool) -> Result<()> {
    let row: Option<(i64, u64, usize)> = db
        .prepare_cached(
            "SELECT look.run, until, tries FROM look JOIN watched ON watched.run = look.run WHERE began = ?1",
        )?
        .query_row([began], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .optional()?;
    let Some((run, until, tries)) = row else {
        return Ok(());
    };
    if is_down {
        // It says nothing about these steps, so it is no try.
        db.prepare_cached("UPDATE watched SET tries = max(tries - 1, 0) WHERE run = ?1")?
            .execute([run])?;
    } else if is_answered || tries >= MOST_TRIES {
        db.prepare_cached(
            "UPDATE watched SET wrote = max(wrote, ?2), tries = 0, steps = ?3 WHERE run = ?1",
        )?
        .execute(params![run, until, reflex::steps_since(db, run, until)?])?;
        db.prepare_cached(
            "DELETE FROM news WHERE run = ?1 AND event <= ?2 AND why IN ('end', 'cut', 'many')",
        )?
        .execute(params![run, until])?;
    }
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
    if let (Why::Life, Some(body)) = (look.why, body) {
        life::look(db, event, look, body)?;
    }
    match (look.stage, event.subject) {
        (Stage::Wanted, _) => {
            if let (Some(run), Some(body)) = (run, body) {
                tell_news(db, run, look.why, event)?;
                db.prepare_cached(
                    "INSERT INTO watched (run, asked, asked_at) VALUES (?1, ?2, ?3)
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
            match look.why.errand() {
                // Nobody will look a second time, not even if this look comes to nothing.
                Errand::Speak => db.prepare_cached(
                    "DELETE FROM news WHERE run = ?1 AND event <= ?2 AND why NOT IN ('end', 'cut', 'many')",
                )?
                .execute(params![run, look.until])?,
                Errand::Write if look.why == Why::Life => 0,
                // It counts as a try until there is an answer.
                Errand::Write => db
                    .prepare_cached("UPDATE watched SET tries = tries + 1 WHERE run = ?1")?
                    .execute([run])?,
            };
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
            if look.why.errand() == Errand::Write {
                let is_down = body.is_some_and(|body| body.data["is_down"] == true);
                have_read(db, began, failed.is_none(), is_down)?;
            }
        }
        (_, Some(Ref::Event(began))) => {
            db.prepare_cached("UPDATE look SET stage = ?2 WHERE began = ?1")?
                .execute(params![began, look.stage.name()])?;
            let is_worth = body.is_some_and(|body| body.data["worth"] == true);
            if let (true, Some(run)) = (is_worth, run) {
                let at: Option<u64> = db
                    .prepare_cached("SELECT at FROM event WHERE id = ?1")?
                    .query_row([began], |row| row.get(0))
                    .optional()?;
                tell_news_from(db, run, Why::Hunch, event, at.unwrap_or(event.at))?;
            }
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
