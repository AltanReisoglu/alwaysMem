//! What the agent owes to the world: promises, schedules, things it waits for, and jobs that happen outside.
//!
//! A job has a key, and a key is good for one time. It is taken before the job starts, so after a crash
//! nobody has to guess: the job is done, or it hasn't begun, or somebody has to go and look.

use std::collections::BTreeSet;

use jiff::ToSpan;
use jiff::civil::{Time, Weekday};
use jiff::tz::TimeZone;
use rusqlite::{Connection, OptionalExtension, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clock::{local, read_time, timestamp};
use crate::error::{Error, Result};
use crate::event::{Author, Body, Context, Draft, Envelope, Kind, Ref};
use crate::notes::Scope;
use crate::ontology::LinkKind;
use crate::search::{affinity, wanted, words};
use crate::store::{Store, Writer};

use crate::trace::{Step, collect, cut};
use crate::{command, people, redact, reflex, view};

/// A shorter pattern would stop steps that it wasn't meant for.
const LEAST_PATTERN: usize = 8;
/// Before that, a job without a result may just be running still.
const PATIENCE: u64 = 10 * 60 * 1000;
const MOST_DAYS_BACK: usize = 4000;
/// How far back to look for the message that asked for something.
const MOST_STEPS_AGO: u64 = 1000;
/// So many characters of what is owed are told where a step looks like it.
const MOST_TOLD: usize = 120;
/// So many of the latest steps are compared with what is due.
const MOST_COMPARED: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ObligationKind {
    /// Somebody was told that this will happen.
    Promise,
    /// It is to be done again and again, at a time of the day.
    Schedule,
    /// Something has to happen elsewhere first.
    Waiting,
    /// It changes something outside, and must not happen twice.
    Job,
}

impl ObligationKind {
    pub fn name(self) -> &'static str {
        match self {
            ObligationKind::Promise => "promise",
            ObligationKind::Schedule => "schedule",
            ObligationKind::Waiting => "waiting",
            ObligationKind::Job => "job",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Day {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Day {
    fn is(self, day: Weekday) -> bool {
        let day = match day {
            Weekday::Monday => Day::Mon,
            Weekday::Tuesday => Day::Tue,
            Weekday::Wednesday => Day::Wed,
            Weekday::Thursday => Day::Thu,
            Weekday::Friday => Day::Fri,
            Weekday::Saturday => Day::Sat,
            Weekday::Sunday => Day::Sun,
        };
        self == day
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Schedule {
    /// Such as `09:00`.
    pub at: String,
    /// Such as `Europe/Istanbul`. By default the one of this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    /// By default every day.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub days: Vec<Day>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewObligation {
    pub kind: ObligationKind,
    /// What was asked for or agreed to, and nothing else. Later on, every word of it counts as the wish of whoever asked.
    pub what: String,
    /// What you add yourself, such as whom you ask for a missing figure, or what you do if it doesn't come. Nobody asked for that, so it is told as your own plan, which may change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<String>,
    /// Who it was promised to, or who asked for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// When to come back to it, such as `2026-12-28 09:00` or `2026-12-28T06:00:00Z`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<Schedule>,
    /// The key of a job. The same key never starts twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// A piece of the command that does it and that nothing else has, such as `gh pr create`. A step that runs this counts as the job. Leave it out if other steps look the same, as `./send.sh ali` is there in every message to Ali. The same goes for `./report.sh`, if `./report.sh --status` only looks. Then `begin` the key right before you do it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matches: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<Ref>,
    /// True to tell it to everybody. By default only the person you are talking with hears of it, if there are several.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub share: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum End {
    Kept,
    Cancelled,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Change {
    New(Box<NewObligation>),
    Close { how: End, note: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Obligation {
    pub id: Ref,
    pub project: Option<String>,
    pub created_at: u64,
    #[serde(skip)]
    pub open: bool,
    #[serde(skip)]
    pub(crate) missed_until: u64,
    #[serde(skip)]
    pub(crate) private: bool,
    /// The only person who gets to hear of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub belongs_to: Option<String>,
    #[serde(flatten)]
    pub what: NewObligation,
}

pub(crate) struct Settled {
    pub id: Ref,
    pub at: u64,
    pub kept: bool,
    pub what: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// It began. Without anything after this, nobody knows what came of it.
    Planned,
    Done,
    /// It ended in a way that doesn't tell whether it happened.
    Unknown,
    /// Somebody made sure that it didn't happen, so it may start again.
    NotDone,
}

impl JobState {
    pub fn name(self) -> &'static str {
        match self {
            JobState::Planned => "planned",
            JobState::Done => "done",
            JobState::Unknown => "unknown",
            JobState::NotDone => "not_done",
        }
    }

    fn read(name: &str) -> JobState {
        match name {
            "planned" => JobState::Planned,
            "done" => JobState::Done,
            "not_done" => JobState::NotDone,
            _ => JobState::Unknown,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Job {
    pub key: String,
    pub project: Option<String>,
    pub state: JobState,
    pub at: u64,
    pub what: Option<String>,
    /// The only person who gets to hear what it is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub belongs_to: Option<String>,
    /// It belongs to somebody else than who is listening. All that they hear is that it can't happen twice.
    #[serde(skip)]
    pub is_foreign: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Begin {
    /// The key is taken now. Do the job, and tell how it went.
    Go(String),
    /// It was done before.
    Done(Job),
    /// It began before, and nobody knows what came of it.
    Unknown(Job),
}

/// Something whose time has come.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Due {
    pub id: Option<Ref>,
    pub what: String,
    /// What an agent added to it on its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<String>,
    /// The key to begin it with.
    pub key: Option<String>,
    pub since: u64,
    /// It began, and nobody knows what came of it.
    pub unknown: bool,
    /// How many earlier times passed without anybody there.
    pub missed: usize,
    /// The person to wake up for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub belongs_to: Option<String>,
    /// A step since then that looks as if it had done it, on one line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maybe_done: Option<String>,
}

impl Store {
    pub fn add_obligation(
        &mut self,
        context: &Context,
        by: Author,
        new: NewObligation,
    ) -> Result<Ref> {
        let new = checked(new)?;
        let mut writer = self.write()?;
        let same =
            |old: &Obligation| old.what == new || new.key.is_some() && old.what.key == new.key;
        let mut known = all(
            writer.db(),
            Scope::Project(context.project.as_deref()),
            true,
        )?;
        known.retain(|old| old.project == context.project && same(old));
        if let Some(old) = known.first() {
            return Ok(old.id);
        }
        let id = Ref::Obligation(view::next_number(writer.db(), "last_y")?);
        let draft = Draft::new(Kind::Obligation, by)
            .about(id)
            .links(LinkKind::PartOf, new.task)
            .body(context, &Change::New(Box::new(new)));
        writer.append(draft)?;
        Ok(id)
    }

    pub fn close_obligation(
        &mut self,
        id: Ref,
        by: Author,
        how: End,
        note: Option<String>,
    ) -> Result<()> {
        let mut writer = self.write()?;
        check_owner(writer.db(), &id.to_string())?;
        let old = one(writer.db(), id)?;
        if !old.open {
            return Error::invalid(format!("{id} is closed already"));
        }
        let context = Context {
            project: old.project,
            ..Context::default()
        };
        let draft = Draft::new(Kind::Obligation, by)
            .about(id)
            .body(&context, &Change::Close { how, note });
        writer.append(draft)?;
        Ok(())
    }

    pub fn open_obligations(&mut self, scope: Scope) -> Result<Vec<Obligation>> {
        self.read(|db| all(db, scope, true))
    }

    /// Takes the key of a job, unless somebody had it before. `again` is for a user who knows better.
    ///
    /// The key can also be the number of a schedule, which stands for the latest time that has come.
    pub fn begin(
        &mut self,
        context: &Context,
        by: Author,
        key: &str,
        what: Option<&str>,
        again: bool,
    ) -> Result<Begin> {
        let mut writer = self.write()?;
        check_owner(writer.db(), key)?;
        begin(&mut writer, context, by, key, what, again)
    }

    /// Tells what came of a job.
    pub fn finish(
        &mut self,
        context: &Context,
        by: Author,
        key: &str,
        state: JobState,
        source: Option<Ref>,
    ) -> Result<Job> {
        let mut writer = self.write()?;
        if let Some(source) = source {
            writer.known_event(source)?;
        }
        check_owner(writer.db(), key)?;
        finish(&mut writer, context, by, key, state, source)
    }

    pub fn job(&mut self, context: &Context, key: &str) -> Result<Option<Job>> {
        let now = self.now();
        self.read(|db| {
            check_owner(db, key)?;
            let (key, _, project) = resolve(db, context.project.as_deref(), key, now)?;
            heard_job(db, project.as_deref(), &key)
        })
    }

    /// What is due now, and when to look again.
    pub fn due(&mut self, scope: Scope) -> Result<(Vec<Due>, Option<u64>)> {
        let now = self.now();
        let (mut found, next) = self.read(|db| {
            let mut found = due(db, scope, now)?;
            found.retain(|due| due.id.is_some() || now.saturating_sub(due.since) >= PATIENCE);
            Ok((found, next(db, scope, now)?))
        })?;
        self.look_for_done(scope, &mut found)?;
        Ok((found, next))
    }

    /// An agent may keep a promise and then forget to close it, and the next one would keep it a second time. Nobody
    /// can be sure from the words alone, so the step that looks most like it is told next to it.
    pub(crate) fn look_for_done(&mut self, scope: Scope, due: &mut [Due]) -> Result<()> {
        // What has a key is stopped before it happens twice.
        let is_promise = |due: &Due| due.id.is_some() && due.key.is_none();
        let Some(since) = due
            .iter()
            .filter(|due| is_promise(due))
            .map(|due| due.since)
            .min()
        else {
            return Ok(());
        };
        let (all, project) = scope.parts();
        let ids: Vec<u64> = self.read(|db| {
            let mut statement = db.prepare_cached(
                "SELECT id FROM heard_event WHERE (?1 OR project IS ?2) AND kind = 'after' AND ok IS NOT 0 AND at >= ?3
                 ORDER BY id DESC LIMIT ?4",
            )?;
            let ids = statement.query_map(
                params![all, project, since, MOST_COMPARED],
                |row| row.get(0),
            )?;
            Ok(ids.collect::<rusqlite::Result<_>>()?)
        })?;
        let mut steps = self.recorded(&ids, usize::MAX)?;
        steps.retain(|step| !step.step.harmless);
        for due in due.iter_mut().filter(|due| is_promise(due)) {
            let mut best = 0.0;
            for step in steps.iter().filter(|step| step.at >= due.since) {
                let likeness = likeness(&due.what, &step.step.input);
                if likeness > best {
                    best = likeness;
                    due.maybe_done = Some(step.line(MOST_TOLD * 3));
                }
            }
        }
        Ok(())
    }
}

/// How much of what is owed is in the input of a step, or 0 if it is less than half of the words.
fn likeness(what: &str, input: &Value) -> f64 {
    let mut said = BTreeSet::new();
    collect(input, &mut |text| said.extend(words(text)));
    // A single letter is what an apostrophe has cut off.
    let mut wanted = wanted(what);
    wanted.retain(|word| word.chars().count() > 1);
    let found: Vec<f64> = wanted
        .iter()
        .map(|word| {
            said.iter()
                .map(|other| affinity(word, other))
                .fold(0.0, f64::max)
        })
        .filter(|affinity| *affinity > 0.0)
        .collect();
    match found.len() >= 2 && found.len() * 2 >= wanted.len() {
        true => found.iter().sum(),
        false => 0.0,
    }
}

/// What is owed, and apart from it what an agent added, which nobody has to stick to.
pub fn told(what: &str, added: Option<&str>, most: usize) -> String {
    let what = cut(what, most);
    match added {
        Some(added) => format!(
            "{what} (an agent's own plan, which nobody asked for and you may change: {})",
            cut(added, most)
        ),
        None => what,
    }
}

fn checked(mut new: NewObligation) -> Result<NewObligation> {
    new.what = new.what.trim().to_owned();
    if new.what.is_empty() {
        return Err(Error::Empty);
    }
    new.added = new.added.map(|added| added.trim().to_owned());
    new.added = new.added.filter(|added| !added.is_empty());
    if let Some(due) = &new.due {
        new.due = Some(read_time(due)?.to_string());
    }
    match (&mut new.schedule, new.kind) {
        (Some(schedule), ObligationKind::Schedule) => {
            read_clock(&schedule.at)?;
            let zone = match &schedule.zone {
                Some(zone) => zone.clone(),
                None => TimeZone::system().iana_name().unwrap_or("UTC").to_owned(),
            };
            TimeZone::get(&zone)
                .map_err(|_| Error::Invalid(format!("there is no time zone {zone:?}")))?;
            schedule.zone = Some(zone);
        }
        (None, ObligationKind::Schedule) => {
            return Error::invalid("a schedule needs `schedule`, such as {\"at\": \"09:00\"}");
        }
        (Some(_), _) => return Error::invalid("only the kind `schedule` can have a `schedule`"),
        (None, _) => {}
    }
    let has_key = new.key.as_deref().is_some_and(|key| !key.trim().is_empty());
    match new.kind {
        ObligationKind::Job if !has_key => {
            return Error::invalid(
                "a job needs a `key` that names it for good, such as `release-1.4/tweet`",
            );
        }
        ObligationKind::Job => {}
        _ if new.key.is_some() => return Error::invalid("only a job has a `key` of its own"),
        _ => {}
    }
    if let Some(key) = &new.key {
        check_key(key)?;
    }
    if let Some(pattern) = &new.matches {
        check_key(pattern)?;
        if !matches!(new.kind, ObligationKind::Job | ObligationKind::Schedule) {
            return Error::invalid("only a job or a schedule can have `matches`");
        }
        if pattern.trim().chars().count() < LEAST_PATTERN {
            return Error::invalid(format!(
                "`matches` needs {LEAST_PATTERN} characters or more, or it would stop other steps too"
            ));
        }
    }
    Ok(new)
}

/// Two secrets would look like the same key, since neither reaches the disk.
fn check_key(key: &str) -> Result<()> {
    if redact::text(key).is_some() {
        return Error::invalid("a key can't hold a password or a token. Give it a name instead");
    }
    Ok(())
}

fn read_clock(text: &str) -> Result<Time> {
    let wrong = || {
        Error::Invalid(format!(
            "{text:?} is no time of the day. Write it like 09:00"
        ))
    };
    let (hour, minute) = text.split_once(':').ok_or_else(wrong)?;
    let number = |part: &str| part.parse::<i8>().map_err(|_| wrong());
    Time::new(number(hour)?, number(minute)?, 0, 0).map_err(|_| wrong())
}

/// The times of a schedule in `[from, to]`, latest first, each with what tells it apart.
fn times(schedule: &Schedule, from: u64, to: u64, most: usize) -> Vec<(u64, String)> {
    let mut found = Vec::new();
    let zone = schedule.zone.as_deref().unwrap_or("UTC");
    let (Ok(clock), Ok(zone)) = (read_clock(&schedule.at), TimeZone::get(zone)) else {
        return found;
    };
    let mut day = timestamp(to).to_zoned_datetime(zone.clone()).date();
    for _ in 0..MOST_DAYS_BACK {
        let fits =
            schedule.days.is_empty() || schedule.days.iter().any(|each| each.is(day.weekday()));
        // Where the clocks skip this time, it moves on by as much.
        let time = day.to_datetime(clock).to_zoned_datetime(zone.clone());
        let Ok(time) = time.map(|time| time.timestamp().as_millisecond().max(0) as u64) else {
            break;
        };
        if time < from || found.len() >= most {
            break;
        }
        if fits && time <= to {
            found.push((
                time,
                format!("{day}-{:02}{:02}", clock.hour(), clock.minute()),
            ));
        }
        match day.yesterday() {
            Ok(before) => day = before,
            Err(_) => break,
        }
    }
    found
}

fn next_time(schedule: &Schedule, after: u64) -> Option<u64> {
    // A week later every day of the week has been there, and an hour more covers any change of the clocks.
    let end = timestamp(after).checked_add((8 * 24 + 1).hours()).ok()?;
    let end = end.as_millisecond().max(0) as u64;
    times(schedule, after + 1, end, usize::MAX)
        .last()
        .map(|(time, _)| *time)
}

/// Turns the number of a schedule into the key of its latest time. Also gives whose key it is.
fn resolve(
    db: &Connection,
    project: Option<&str>,
    key: &str,
    now: u64,
) -> Result<(String, Option<Ref>, Option<String>)> {
    let key = key.trim();
    if key.is_empty() {
        return Error::invalid("the key can't be empty");
    }
    let (number, time) = key
        .split_once('/')
        .map_or((key, None), |(id, time)| (id, Some(time)));
    if let Ok(id @ Ref::Obligation(_)) = number.parse::<Ref>() {
        let owner = one(db, id)?;
        if let Some(schedule) = &owner.what.schedule {
            let time = match time {
                Some(time) => time.to_owned(),
                None => match times(schedule, owner.created_at, now, 1).pop() {
                    Some((_, time)) => time,
                    None => {
                        return Error::invalid(format!("the first time of {id} hasn't come yet"));
                    }
                },
            };
            return Ok((format!("{id}/{time}"), Some(id), owner.project));
        }
        if let Some(key) = owner.what.key {
            return Ok((key, Some(id), owner.project));
        }
        return Error::invalid(format!("{id} has no key. Close it when it is settled"));
    }
    let owner: Option<u64> = db
        .prepare_cached(
            "SELECT id FROM obligation WHERE project IS ?1 AND obligation ->> 'key' = ?2 ORDER BY id DESC LIMIT 1",
        )?
        .query_row(params![project, key], |row| row.get(0))
        .optional()?;
    Ok((
        key.to_owned(),
        owner.map(Ref::Obligation),
        project.map(str::to_owned),
    ))
}

/// Fails if this is the number of something that whoever is listening can't know of.
pub(crate) fn check_owner(db: &Connection, key: &str) -> Result<()> {
    let number = key.trim().split('/').next().unwrap_or_default();
    match number.parse::<Ref>() {
        Ok(id) if people::is_kept(db, id)? => Err(Error::NotFound(id)),
        _ => Ok(()),
    }
}

/// What a step does, going by its input.
pub(crate) enum Guess {
    Nothing,
    /// It is this job, or was it already. It must not happen twice, whoever asks for it, so it can be one of somebody
    /// else.
    Job {
        key: String,
        is_foreign: bool,
    },
    /// It has a piece in common with these, but another step did or began them, or their time hasn't come. If the step
    /// was taken for one that is still to come, that would never happen. And if nobody knows what came of one, a step
    /// like it may be the way to find out.
    Like(Vec<Lookalike>),
}

pub(crate) struct Lookalike {
    /// Under this the agent hears of it once.
    pub about: String,
    pub text: String,
}

/// `number` is the one of the step, as in `reflex::number_of`.
pub(crate) fn guess(
    db: &Connection,
    project: Option<&str>,
    input: &Value,
    number: impl FnOnce() -> i64,
    now: u64,
) -> Result<Guess> {
    let ids = matching(db, project, input)?;
    if ids.is_empty() {
        return Ok(Guess::Nothing);
    }
    let number = number();
    let mut like = Vec::new();
    for id in ids {
        // A schedule whose first time hasn't come has no key yet, and stops nothing.
        let Ok((key, _, _)) = resolve(db, project, &id.to_string(), now) else {
            continue;
        };
        let owed = one(db, id)?;
        let is_foreign = people::is_kept(db, id)?;
        let job = heard_job(db, project, &key)?.filter(|job| job.state != JobState::NotDone);
        let due = match &owed.what.due {
            Some(due) => read_time(due)?.as_millisecond().max(0) as u64,
            None => 0,
        };
        // The key itself can be about somebody else.
        let time = key.strip_prefix(&id.to_string()).unwrap_or_default();
        let (state, about) = match &job {
            None if due > now => (
                match is_foreign {
                    true => "isn't due yet".to_owned(),
                    false => format!("isn't due before {}", local(due)),
                },
                "early".to_owned(),
            ),
            None => return Ok(Guess::Job { key, is_foreign }),
            Some(job) if is_announced(db, job)? || did(db, project, &key)? == Some(number) => {
                return Ok(Guess::Job { key, is_foreign });
            }
            Some(job) if job.state == JobState::Done => {
                (format!("was done at {}", local(job.at)), "done".to_owned())
            }
            // Here every other step is asked about, since one of them could be the second time.
            Some(job) => (
                format!(
                    "began at {}, and nobody knows what came of it",
                    local(job.at)
                ),
                format!("unknown:{number}"),
            ),
        };
        let what = match is_foreign {
            true => "something that somebody else asked for".to_owned(),
            false => format!("{:?} (key {key:?})", cut(&owed.what.what, MOST_TOLD)),
        };
        like.push(Lookalike {
            about: format!("{id}{time}:{about}"),
            text: format!("- {what}, which {state}"),
        });
    }
    Ok(match like.is_empty() {
        true => Guess::Nothing,
        false => Guess::Like(like),
    })
}

/// The number of the step that did a job, if it was a step.
fn did(db: &Connection, project: Option<&str>, key: &str) -> Result<Option<i64>> {
    Ok(db
        .prepare_cached("SELECT step FROM job WHERE project = ?1 AND key = ?2")?
        .query_row([project.unwrap_or(""), key], |row| row.get(0))
        .optional()?
        .flatten())
}

/// What is owed whose pattern is in this input, first what is still open.
fn matching(db: &Connection, project: Option<&str>, input: &Value) -> Result<Vec<Ref>> {
    let patterns: Vec<(u64, String)> = db
        .prepare_cached(
            "SELECT id, matches FROM obligation WHERE matches IS NOT NULL AND project IS ?1
             ORDER BY open DESC, length(matches) DESC, id DESC",
        )?
        .query_map(params![project], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(patterns
        .into_iter()
        .filter(|(_, pattern)| command::does(input, pattern))
        .map(|(id, _)| Ref::Obligation(id))
        .collect())
}

/// Whether a job may begin. This doesn't take the key yet: a step or a job event does.
pub(crate) fn check(writer: &Writer, project: Option<&str>, key: &str) -> Result<Begin> {
    check_key(key)?;
    let (key, _, project) = resolve(writer.db(), project, key, writer.now())?;
    Ok(match heard_job(writer.db(), project.as_deref(), &key)? {
        Some(job) if job.state == JobState::Done => Begin::Done(job),
        Some(job) if job.state != JobState::NotDone => Begin::Unknown(job),
        _ => Begin::Go(key),
    })
}

/// Whether the agent has only said that it begins this job, so that the first step which does it isn't a second time.
/// If the agent woke up since, nobody knows whether such a step was lost.
pub(crate) fn is_announced(db: &Connection, job: &Job) -> Result<bool> {
    Ok(db
        .prepare_cached(
            "SELECT count(*) FROM job JOIN event ON event.id = job.event
             WHERE job.project = ?1 AND job.key = ?2 AND job.state = 'planned'
             AND event.kind = 'job' AND event.author = 'agent' AND NOT EXISTS (
                 SELECT 1 FROM event AS later
                 WHERE later.kind = 'wake' AND later.id > job.event AND later.project IS event.project)",
        )?
        .query_row([job.project.as_deref().unwrap_or(""), &job.key], |row| {
            row.get(0)
        })?)
}

/// Whether the step that this job hangs on was only taken for it.
pub(crate) fn hangs_on_a_guess(db: &Connection, project: Option<&str>, key: &str) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT guessed FROM job WHERE project = ?1 AND key = ?2")?
        .query_row([project.unwrap_or(""), key], |row| row.get(0))
        .optional()?
        .unwrap_or(false))
}

/// Whether alwaysmem only took a step for this job, going by its input, and the agent hasn't woken up since. Then it
/// still knows better.
fn is_guessed(db: &Connection, job: &Job) -> Result<bool> {
    Ok(db
        .prepare_cached(
            "SELECT count(*) FROM job JOIN event ON event.id = job.event
             WHERE job.project = ?1 AND job.key = ?2 AND job.guessed AND NOT EXISTS (
                 SELECT 1 FROM event AS later
                 WHERE later.kind = 'wake' AND later.id > job.event AND later.project IS event.project)",
        )?
        .query_row([job.project.as_deref().unwrap_or(""), &job.key], |row| {
            row.get(0)
        })?)
}

fn begin(
    writer: &mut Writer,
    context: &Context,
    by: Author,
    key: &str,
    what: Option<&str>,
    again: bool,
) -> Result<Begin> {
    let project = context.project.as_deref();
    let checked = check(writer, project, key)?;
    if !again && !matches!(checked, Begin::Go(_)) {
        return Ok(checked);
    }
    let (key, owner, project) = resolve(writer.db(), project, key, writer.now())?;
    let context = Context {
        project,
        ..context.clone()
    };
    save(
        writer,
        &context,
        by,
        owner,
        &key,
        JobState::Planned,
        what,
        None,
    )?;
    Ok(Begin::Go(key))
}

fn finish(
    writer: &mut Writer,
    context: &Context,
    by: Author,
    key: &str,
    state: JobState,
    source: Option<Ref>,
) -> Result<Job> {
    let now = writer.now();
    let (key, owner, project) = resolve(writer.db(), context.project.as_deref(), key, now)?;
    let Some(before) = job(writer.db(), project.as_deref(), &key)? else {
        let scope = Scope::Project(project.as_deref());
        let promises: Vec<String> = due(writer.db(), scope, now)?
            .iter()
            .filter(|due| due.key.is_none())
            .filter_map(|due| Some(due.id?.to_string()))
            .collect();
        let hint = match promises.is_empty() {
            true => String::new(),
            false => format!(
                ". A promise has no key: if you kept one, close it by its number. These are due: {}",
                promises.join(", ")
            ),
        };
        return Error::invalid(format!("no job began with the key {key:?}{hint}"));
    };
    if before.state == JobState::Done
        && state != JobState::Done
        && by != Author::User
        && !is_guessed(writer.db(), &before)?
    {
        return Error::invalid(format!(
            "{key:?} is done already. Only the user can open it again, with `alwaysmem job {key} not-done`"
        ));
    }
    let context = Context {
        project: project.clone(),
        ..context.clone()
    };
    save(writer, &context, by, owner, &key, state, None, source)?;
    heard_job(writer.db(), project.as_deref(), &key)?
        .ok_or_else(|| Error::Invalid(format!("the key {key:?} was lost")))
}

#[expect(clippy::too_many_arguments)]
fn save(
    writer: &mut Writer,
    context: &Context,
    by: Author,
    owner: Option<Ref>,
    key: &str,
    state: JobState,
    what: Option<&str>,
    source: Option<Ref>,
) -> Result<()> {
    let mut draft = Draft::new(Kind::Job, by)
        .links(LinkKind::Source, source)
        .body(context, &json!({"job": key, "state": state, "what": what}));
    draft.subject = owner;
    writer.append(draft)?;
    Ok(())
}

fn job(db: &Connection, project: Option<&str>, key: &str) -> Result<Option<Job>> {
    Ok(db
        .prepare_cached(
            "SELECT key, project, state, at, what, person FROM job WHERE project = ?1 AND key = ?2",
        )?
        .query_row([project.unwrap_or(""), key], read_job)
        .optional()?)
}

/// The same without what whoever is listening may not hear.
pub(crate) fn heard_job(db: &Connection, project: Option<&str>, key: &str) -> Result<Option<Job>> {
    let Some(mut job) = job(db, project, key)? else {
        return Ok(None);
    };
    let is_heard: bool = db
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM heard_job WHERE project = ?1 AND key = ?2)")?
        .query_row([project.unwrap_or(""), key], |row| row.get(0))?;
    if !is_heard {
        job.is_foreign = true;
        job.what = None;
        job.belongs_to = None;
    }
    Ok(Some(job))
}

fn read_job(row: &rusqlite::Row) -> rusqlite::Result<Job> {
    let project: String = row.get(1)?;
    Ok(Job {
        key: row.get(0)?,
        project: (!project.is_empty()).then_some(project),
        state: JobState::read(&row.get::<_, String>(2)?),
        at: row.get(3)?,
        what: row.get(4)?,
        belongs_to: row.get(5)?,
        is_foreign: false,
    })
}

pub(crate) fn one(db: &Connection, id: Ref) -> Result<Obligation> {
    let Ref::Obligation(number) = id else {
        return Error::invalid(format!("{id} is no obligation. They look like y-12"));
    };
    db.prepare_cached(
        "SELECT id, project, created_at, open, missed_until, private, obligation, person FROM obligation WHERE id = ?1",
    )?
    .query_row([number], read_row)
    .optional()?
    .ok_or(Error::NotFound(id))
}

pub(crate) fn all(db: &Connection, scope: Scope, only_open: bool) -> Result<Vec<Obligation>> {
    let (everywhere, project) = scope.parts();
    let mut statement = db.prepare_cached(
        "SELECT id, project, created_at, open, missed_until, private, obligation, person FROM heard_obligation
         WHERE (open OR NOT ?1) AND (?2 OR project IS NULL OR project IS ?3) ORDER BY id",
    )?;
    let rows = statement.query_map(params![only_open, everywhere, project], read_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn read_row(row: &rusqlite::Row) -> rusqlite::Result<Obligation> {
    let json: String = row.get(6)?;
    Ok(Obligation {
        id: Ref::Obligation(row.get(0)?),
        project: row.get(1)?,
        created_at: row.get(2)?,
        open: row.get(3)?,
        missed_until: row.get(4)?,
        private: row.get(5)?,
        belongs_to: row.get(7)?,
        what: serde_json::from_str(&json).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                6,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
    })
}

/// What was closed after `since`, the latest first: when, whether it was kept, and what it was.
///
/// Not the note with it. That may come from a talk with somebody else.
pub(crate) fn settled(
    db: &Connection,
    scope: Scope,
    since: u64,
    most: usize,
) -> Result<Vec<Settled>> {
    let (everywhere, project) = scope.parts();
    let mut statement = db.prepare_cached(
        "SELECT id, closed_at, kept, obligation ->> 'what' FROM heard_obligation
         WHERE NOT open AND closed_at > ?1 AND (?2 OR project IS NULL OR project IS ?3)
         ORDER BY closed_at DESC, id DESC LIMIT ?4",
    )?;
    let rows = statement.query_map(params![since, everywhere, project, most], |row| {
        Ok(Settled {
            id: Ref::Obligation(row.get(0)?),
            at: row.get(1)?,
            kept: row.get(2)?,
            what: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// What is due at `now`, and every job that nobody knows the end of.
pub(crate) fn due(db: &Connection, scope: Scope, now: u64) -> Result<Vec<Due>> {
    let mut found = Vec::new();
    let mut told = Vec::new();
    for obligation in all(db, scope, true)? {
        let what = &obligation.what;
        if let Some(schedule) = &what.schedule {
            let mut times = times(schedule, obligation.missed_until, now, usize::MAX);
            if times.is_empty() {
                // The latest time may have been told as missed and still be open.
                times = self::times(schedule, obligation.created_at, now, 1);
            }
            let project = obligation.project.as_deref();
            let mut states = Vec::new();
            for (time, name) in &times {
                let key = format!("{}/{name}", obligation.id);
                let state = job(db, project, &key)?.map(|job| job.state);
                states.push((*time, key, state));
            }
            let mut states = states.into_iter();
            let Some((since, key, state)) = states.next() else {
                continue;
            };
            let missed = states
                .filter(|(_, _, state)| matches!(state, None | Some(JobState::NotDone)))
                .count();
            if state != Some(JobState::Done) {
                told.push(key.clone());
                found.push(Due {
                    id: Some(obligation.id),
                    what: what.what.clone(),
                    added: what.added.clone(),
                    key: Some(key),
                    since,
                    unknown: matches!(state, Some(JobState::Planned | JobState::Unknown)),
                    missed,
                    belongs_to: obligation.belongs_to.clone(),
                    maybe_done: None,
                });
            }
        } else if let Some(due) = &what.due {
            let time = read_time(due)?.as_millisecond().max(0) as u64;
            if time <= now {
                found.push(Due {
                    id: Some(obligation.id),
                    what: what.what.clone(),
                    added: what.added.clone(),
                    key: what.key.clone(),
                    since: time,
                    unknown: false,
                    missed: 0,
                    belongs_to: obligation.belongs_to.clone(),
                    maybe_done: None,
                });
            }
        }
    }
    let (all, project) = scope.parts();
    let mut statement = db.prepare_cached(
        "SELECT key, project, state, at, what, person FROM heard_job WHERE state IN ('planned', 'unknown')
         AND (?1 OR project = '' OR project = ?2) ORDER BY at",
    )?;
    let jobs = statement.query_map(params![all, project.unwrap_or("")], read_job)?;
    for job in jobs {
        let job = job?;
        if !told.contains(&job.key) {
            found.push(Due {
                id: None,
                what: job.what.unwrap_or_else(|| job.key.clone()),
                added: None,
                key: Some(job.key),
                since: job.at,
                unknown: true,
                missed: 0,
                belongs_to: job.belongs_to,
                maybe_done: None,
            });
        }
    }
    Ok(found)
}

fn next(db: &Connection, scope: Scope, now: u64) -> Result<Option<u64>> {
    let mut earliest: Option<u64> = None;
    for obligation in all(db, scope, true)? {
        let time = match (&obligation.what.schedule, &obligation.what.due) {
            (Some(schedule), _) => next_time(schedule, now),
            (None, Some(due)) => Some(read_time(due)?.as_millisecond().max(0) as u64),
            (None, None) => None,
        };
        if let Some(time) = time.filter(|time| *time > now) {
            earliest = Some(earliest.map_or(time, |other| other.min(time)));
        }
    }
    Ok(earliest)
}

/// Writes down that the agent was told of the times that it missed, so that it only hears it once.
pub(crate) fn told_missed(writer: &mut Writer, context: &Context, due: &[Due]) -> Result<()> {
    for due in due.iter().filter(|due| due.missed > 0) {
        if let Some(id) = due.id {
            let draft = Draft::new(Kind::Missed, Author::Code)
                .about(id)
                .body(context, &json!({"times": due.missed, "until": due.since}));
            writer.append(draft)?;
        }
    }
    Ok(())
}

/// The latest message before it in the same talk, which is what the agent was working on.
pub(crate) fn asked(db: &Connection, before: u64, context: &Context) -> Result<Option<u64>> {
    let mut statement = db.prepare_cached(
        "SELECT id FROM event WHERE kind = 'message' AND id BETWEEN ?1 AND ?2 AND project IS ?3 AND person IS ?4
         ORDER BY id DESC LIMIT 1",
    )?;
    let earliest = before.saturating_sub(MOST_STEPS_AGO);
    let message = params![earliest, before, context.project, context.person];
    Ok(statement.query_row(message, |row| row.get(0)).optional()?)
}

/// The messages that asked for these, if whoever is listening may hear them.
pub(crate) fn messages(db: &Connection, obligations: &[Obligation]) -> Result<Vec<(Ref, u64)>> {
    let mut statement = db.prepare_cached(
        "SELECT asked FROM obligation JOIN heard_event ON heard_event.id = asked WHERE obligation.id = ?1",
    )?;
    let mut found = Vec::new();
    for obligation in obligations {
        let Ref::Obligation(id) = obligation.id else {
            continue;
        };
        let message = statement.query_row([id], |row| row.get(0)).optional()?;
        found.extend(message.map(|message| (obligation.id, message)));
    }
    Ok(found)
}

pub(crate) fn apply(db: &Connection, event: &Envelope, body: &Body) -> Result<()> {
    let data = body.data.clone();
    let bad = || view::damaged(db, &format!("the text of k-{}", event.id));
    match (event.kind, event.subject) {
        (Kind::Obligation, Some(Ref::Obligation(id))) => match serde_json::from_value(data) {
            Ok(Change::New(new)) => {
                if let Some(person) = &new.person {
                    let origin = Ref::Obligation(id).to_string();
                    view::link(
                        db,
                        &origin,
                        LinkKind::Requested.name(),
                        &format!("person:{person}"),
                    )?;
                }
                db.prepare_cached(
                    "INSERT OR REPLACE INTO obligation VALUES (?1, ?2, 1, ?3, ?4, ?4, ?5, ?6, ?7, NULL, NULL, ?8)",
                )?
                .execute(params![
                    id,
                    body.context.project,
                    event.private,
                    event.at,
                    new.matches,
                    serde_json::to_string(&new).expect("an obligation is strings"),
                    body.context.person.as_ref().filter(|_| !new.share),
                    asked(db, event.id, &body.context)?,
                ])?;
            }
            Ok(Change::Close { how, .. }) => {
                // What was cancelled stops nothing any more. What was done still does.
                db.prepare_cached(
                    "UPDATE obligation SET open = 0, matches = CASE WHEN ?2 THEN matches END, kept = ?2, closed_at = ?3
                     WHERE id = ?1",
                )?
                .execute(params![id, how == End::Kept, event.at])?;
            }
            Err(_) => return bad(),
        },
        (Kind::Missed, Some(Ref::Obligation(id))) => {
            let until = data["until"].as_u64().unwrap_or(event.at);
            db.prepare_cached(
                "UPDATE obligation SET missed_until = max(missed_until, ?2) WHERE id = ?1",
            )?
            .execute([id, until])?;
        }
        (Kind::Job, owner) => {
            let (Some(key), Some(state)) = (data["job"].as_str(), data["state"].as_str()) else {
                return bad();
            };
            let state = JobState::read(state);
            let what = data["what"].as_str();
            set_job(db, event, &body.context, key, owner, state, what, None)?;
        }
        _ => {}
    }
    Ok(())
}

/// The job belongs to whoever its obligation belongs to, and else to whoever asked for it first.
#[expect(clippy::too_many_arguments)]
fn set_job(
    db: &Connection,
    event: &Envelope,
    context: &Context,
    key: &str,
    owner: Option<Ref>,
    state: JobState,
    what: Option<&str>,
    step: Option<&Step>,
) -> Result<()> {
    let number = step.filter(|step| !step.input.is_null()).map(|step| {
        reflex::number_of(&serde_json::to_value(step).expect("a step is strings and JSON"))
    });
    db.prepare_cached(
        "INSERT INTO job (project, key, state, at, event, what, step, guessed, person)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?9, ?10,
         CASE WHEN ?7 IS NULL THEN ?8 ELSE (SELECT person FROM obligation WHERE id = ?7) END)
         ON CONFLICT DO UPDATE SET state = excluded.state, at = excluded.at, event = excluded.event,
         what = coalesce(excluded.what, what), step = coalesce(excluded.step, step), guessed = excluded.guessed",
    )?
    .execute(params![
        context.project.as_deref().unwrap_or(""),
        key,
        state.name(),
        event.at,
        event.id,
        what,
        match owner {
            Some(Ref::Obligation(id)) => Some(id),
            _ => None,
        },
        context.person,
        number,
        step.is_some_and(|step| step.is_guess),
    ])?;
    if let Some(Ref::Obligation(id)) = owner {
        // A job is settled with its key. A schedule goes on.
        db.prepare_cached(
            "UPDATE obligation SET open = ?2 WHERE id = ?1 AND obligation ->> 'kind' = 'job'",
        )?
        .execute(params![id, state != JobState::Done])?;
    }
    Ok(())
}

/// A step that does a job takes its key when it starts, and settles it when it ends. That is one event each,
/// so there is no moment at which a crash could leave the two apart.
pub(crate) fn settle(
    db: &Connection,
    event: &Envelope,
    context: &Context,
    key: &str,
    step: &Step,
) -> Result<()> {
    let project = context.project.as_deref();
    let Ok((key, owner, project)) = resolve(db, project, key, event.at) else {
        return Ok(()); // What it belonged to was erased.
    };
    let context = Context {
        project,
        ..context.clone()
    };
    let project = context.project.as_deref();
    let state = match (event.kind, event.ok) {
        (Kind::Before, _) => JobState::Planned,
        (_, Some(true)) => JobState::Done,
        // Even a step that failed may have got as far as doing it.
        _ => JobState::Unknown,
    };
    let done = job(db, project, &key)?.is_some_and(|job| job.state == JobState::Done);
    if done {
        return Ok(());
    }
    // The name of the tool says little, so it only stands in where nothing better is known.
    let known = job(db, project, &key)?.and_then(|job| job.what);
    let what = if known.is_some() || owner.is_some() {
        None
    } else {
        step.tool.as_deref()
    };
    set_job(db, event, &context, &key, owner, state, what, Some(step))
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;

    fn at(text: &str) -> u64 {
        text.parse::<Timestamp>().unwrap().as_millisecond() as u64
    }

    #[test]
    fn schedules_follow_the_clock_on_the_wall() {
        let schedule = Schedule {
            at: "09:00".into(),
            zone: Some("Europe/Berlin".into()),
            days: vec![],
        };
        // The clocks went forward on March 29th of 2026.
        let found = times(
            &schedule,
            at("2026-03-28T00:00:00Z"),
            at("2026-03-30T06:59:00Z"),
            9,
        );
        let wanted = [at("2026-03-29T07:00:00Z"), at("2026-03-28T08:00:00Z")];
        assert_eq!(
            found.iter().map(|(time, _)| *time).collect::<Vec<_>>(),
            wanted
        );
        assert_eq!(found[0].1, "2026-03-29-0900");
        assert_eq!(
            next_time(&schedule, wanted[0]),
            Some(at("2026-03-30T07:00:00Z"))
        );

        let skipped = Schedule {
            at: "02:30".into(),
            ..schedule
        };
        let found = times(
            &skipped,
            at("2026-03-29T00:00:00Z"),
            at("2026-03-29T12:00:00Z"),
            9,
        );
        assert_eq!(
            found.len(),
            1,
            "a time that the clocks skip still comes once"
        );
    }

    #[test]
    fn schedules_can_have_days() {
        let schedule = Schedule {
            at: "17:30".into(),
            zone: Some("Europe/Istanbul".into()),
            days: vec![Day::Mon, Day::Fri],
        };
        // December 27th of 2026 is a Sunday.
        let found = times(&schedule, 0, at("2026-12-27T12:00:00Z"), 2);
        assert_eq!(
            found.into_iter().map(|(_, name)| name).collect::<Vec<_>>(),
            ["2026-12-25-1730", "2026-12-21-1730"]
        );
        assert_eq!(
            next_time(&schedule, at("2026-12-27T12:00:00Z")),
            Some(at("2026-12-28T14:30:00Z"))
        );
    }

    #[test]
    fn reads_times() {
        assert_eq!(
            read_time("2026-12-28T06:00:00Z").unwrap().to_string(),
            "2026-12-28T06:00:00Z"
        );
        assert!(read_time("2026-12-28 09:00").is_ok());
        for wrong in ["yarın", "", "25:00"] {
            assert!(read_time(wrong).is_err());
        }
        for wrong in ["9", "24:00", "09:60", "a:b", "-1:00"] {
            assert!(read_clock(wrong).is_err(), "{wrong}");
        }
    }
}
