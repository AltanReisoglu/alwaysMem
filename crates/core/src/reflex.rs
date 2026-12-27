//! Notices that an agent goes round in circles: the same step, the same error, the same result.
//!
//! It asks no model, it only counts. What it counts comes from the log, so neither a cut of the context nor a
//! restart makes it forget. It never stops anything.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::command;
use crate::error::Result;
use crate::event::{Author, Body, Envelope, Kind, Ref};
use crate::preferences::fnv;
use crate::rules::ASKED;
use crate::speak::Said;
use crate::trace::collect;

/// How many steps it looks back.
const WINDOW: usize = 100;
/// The same for the rule about cuts, which are far apart.
const LONG_WINDOW: usize = 2_000;
/// The longest circle, in steps.
const LONGEST_LAP: usize = 4;
/// A result shorter than this is nothing new.
const LEAST_NEW: usize = 64;
/// An error line shorter than this says too little to tell errors apart.
const LEAST_ERROR: usize = 15;
/// A longer one is a text about errors.
const MOST_ERROR: usize = 500;
const MOST_ERRORS: usize = 20;

/// Why the agent is told something that it didn't ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    /// The same step failed in the same way, and nothing has changed in between.
    SameStep,
    /// The same steps go on giving the same results.
    SameResult,
    /// Different steps end in the same error.
    SameError,
    /// A step or a program that never worked in this project.
    NeverWorked,
    /// The context was cut again and again without anything new.
    NoProgress,
    /// Not something that was counted, but a rule of the user or a constraint that goes with a step.
    Constraint,
    /// Something that the second agent noticed.
    Watcher,
}

impl Rule {
    pub const ALL: [Rule; 7] = [
        Rule::SameStep,
        Rule::SameResult,
        Rule::SameError,
        Rule::NeverWorked,
        Rule::NoProgress,
        Rule::Constraint,
        Rule::Watcher,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Rule::SameStep => "same_step",
            Rule::SameResult => "same_result",
            Rule::SameError => "same_error",
            Rule::NeverWorked => "never_worked",
            Rule::NoProgress => "no_progress",
            Rule::Constraint => "constraint",
            Rule::Watcher => "watcher",
        }
    }

    pub(crate) fn key(self, about: impl std::fmt::Display) -> String {
        format!("{}:{about}", self.name())
    }

    /// How often it has to happen before there is anything to say.
    fn least(self) -> usize {
        match self {
            Rule::SameStep => 2,
            Rule::SameResult | Rule::SameError | Rule::NoProgress => 3,
            Rule::NeverWorked | Rule::Constraint | Rule::Watcher => 1,
        }
    }
}

impl FromStr for Rule {
    type Err = String;

    fn from_str(text: &str) -> std::result::Result<Rule, String> {
        Rule::ALL
            .into_iter()
            .find(|rule| rule.name() == text.trim())
            .ok_or_else(|| {
                let names = Rule::ALL.map(Rule::name).join(", ");
                format!("{text:?} is no rule. They are {names}")
            })
    }
}

/// What the log says about something that the agent was told without asking.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hint {
    pub rule: Rule,
    /// How often it had happened by then.
    pub times: usize,
    /// The steps that it goes by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub about: Vec<Ref>,
    /// It was kept from the agent, to see how things go without it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// The look that it comes from, if the second agent noticed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Ref>,
}

/// Something that could be said.
#[derive(Debug, PartialEq)]
pub(crate) struct Finding {
    pub rule: Rule,
    /// What it is about, so that the same isn't said twice. They are made from texts, so they stay with them.
    pub keys: Vec<String>,
    pub times: usize,
    /// The steps that it goes by, oldest first.
    pub steps: Vec<u64>,
    /// The error, or the program that is missing.
    pub detail: String,
    /// The number of steps in a circle.
    pub lap: usize,
    /// What was tried in between, oldest first.
    pub tried: Vec<u64>,
    /// What the second agent says.
    pub said: Option<Said>,
}

impl Finding {
    pub fn new(
        rule: Rule,
        about: impl std::fmt::Display,
        times: usize,
        steps: Vec<u64>,
    ) -> Finding {
        Finding {
            rule,
            keys: vec![rule.key(about)],
            times,
            steps,
            detail: String::new(),
            lap: 0,
            tried: Vec::new(),
            said: None,
        }
    }
}

/// What a step does, whatever comes of it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Act {
    /// The same for the same tool with the same input.
    step: i64,
    /// How many of its parts may leave something different behind.
    changes: usize,
    waits: bool,
    installs: bool,
    programs: Vec<String>,
}

impl Act {
    /// From the text of a step, as it is on the disk.
    pub fn of(step: &Value) -> Act {
        let tool = step["tool"].as_str().unwrap_or_default();
        let mut input = step["input"].clone();
        if let Value::Object(fields) = &mut input {
            // These say something about the step and don't change it.
            fields.retain(|name, _| !["description", "timeout"].contains(&name.as_str()));
        }
        // Some tools have a `command` that is no shell command, such as `view`.
        let command = command::text(&input).filter(|_| step["harmless"] != true);
        let mut act = Act {
            step: number(&format!("{tool}\n{}", squeezed(&input))),
            waits: ["poll", "wait", "sleep"]
                .iter()
                .any(|word| tool.to_lowercase().contains(word)),
            ..Act::default()
        };
        if let Some(command) = command {
            act.changes = command::changes(command);
            act.waits |= command::waits(command);
            act.installs = command::installs(command);
            act.programs = command::programs(command);
        } else {
            act.changes = usize::from(step["harmless"] != true);
        }
        if step["writes"]
            .as_array()
            .is_some_and(|paths| !paths.is_empty())
        {
            act.changes = act.changes.max(1);
        }
        act
    }

    /// Once the step has ended. Some agents only say at the start what the input is.
    pub fn ended(step: &Value, started: Option<Act>) -> Act {
        let act = Act::of(step);
        match started {
            Some(started) if step["input"].is_null() => {
                let wrote = step["writes"]
                    .as_array()
                    .is_some_and(|paths| !paths.is_empty());
                Act {
                    changes: started.changes.max(usize::from(wrote)),
                    ..started
                }
            }
            _ => act,
        }
    }
}

fn squeezed(value: &Value) -> String {
    match value {
        Value::String(text) => command::squeeze(text),
        Value::Object(fields) => {
            let mut fields: Vec<_> = fields.iter().collect();
            fields.sort_by_key(|(name, _)| *name);
            fields
                .into_iter()
                .map(|(name, value)| format!("{name}={}\n", squeezed(value)))
                .collect()
        }
        other => other.to_string(),
    }
}

fn number(text: &str) -> i64 {
    fnv(text).cast_signed()
}

#[derive(Clone, Debug)]
struct ErrorLine {
    hash: i64,
    /// Empty if no line stands out, and the whole output is meant.
    text: String,
    /// It names an error, and doesn't just sound like one.
    is_clear: bool,
}

/// What came of a step.
#[derive(Clone, Debug, Default)]
pub(crate) struct Outcome {
    ok: Option<bool>,
    /// The same for the same result. `None` if nobody said what came of it.
    result: Option<i64>,
    /// How many characters it has.
    size: usize,
    /// The lines that tell what went wrong. Only of a step that failed.
    errors: Vec<ErrorLine>,
    /// A program of the step that isn't there.
    missing: Option<String>,
}

impl Outcome {
    pub fn of(act: &Act, step: &Value, ok: Option<bool>) -> Outcome {
        let mut text = String::new();
        collect(&step["output"], &mut |part| {
            text.push_str(part);
            text.push('\n');
        });
        let failed = ok == Some(false);
        let same = if failed {
            // How long it took is no news.
            DIGITS
                .replace_all(&command::squeeze(&text), "#")
                .into_owned()
        } else {
            text.clone()
        };
        let result = number(&same);
        let mut errors = if failed { errors(&text) } else { Vec::new() };
        if failed && errors.is_empty() && text.trim().len() >= LEAST_ERROR {
            // Of the whole output it says little that another step gave the same.
            let whole = PASSING
                .replace_all(&command::squeeze(&text), "#")
                .into_owned();
            errors.push(ErrorLine {
                hash: number(&format!("{}\n{whole}", act.step)),
                text: String::new(),
                is_clear: true,
            });
        }
        Outcome {
            ok,
            result: (ok.is_some() || !step["output"].is_null()).then_some(result),
            size: text.trim().chars().count(),
            errors,
            missing: missing(&text, &act.programs),
        }
    }
}

static DIGITS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\d+"));

/// What differs from time to time while the error is the same: places in a file, times, addresses in memory.
static PASSING: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"0x[0-9a-fA-F]+|:\d+(?::\d+)*|\bline \d+|\b\d+(?:\.\d+)? ?(?:ms|s|sec|seconds)\b")
});

/// Lines that name an error and say something about it, such as `ValueError: no such port`.
static CLEAR: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^(?:E\s+)?(?:[^\s:]+:(?:\d+:)*\s*)*(?:[\w.]*(?:Error|Exception)|(?i:error|fatal|fatal error))(?:\[\w+\])?:\s*\S|\bpanicked at\b",
    )
});

static FILES: LazyLock<Regex> = LazyLock::new(|| pattern(r"\S*[/\\]\S*|\S+::\S*"));

/// But the name of a test does.
static FILE_NAMES: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?:^|[\s\[(])[\w./-]+\.[a-z]{1,5}(?:[\s\]):,]|$)"));

static UNCLEAR: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)error|exception|fail|panic|not found|no such|denied|refused|cannot|can't|could not|unable|invalid|undefined|missing:? \S|time[ds]? ?out|fatal",
    )
});

/// Says that something went well, only warns, or complains in every run of a part of the tests.
static NO_ERROR: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)^(?:metadata|plugins|platform|rootdir): |warning\b|deprecated|\bcoverage\b|\b(?:0|no) (?:errors?|failures?|failed)\b|(?:errors?|failures?|failed)\b\D*(?:\d+: )?0$|(?:\bok|\bpassed|\bskipped|✓)\s*(?:\[.*\])?$|^\s*(?:✓|√|✅)",
    )
});

/// Words of lines that end every failed run, whatever went wrong.
const SAYS_NOTHING: &[&str] = &[
    "a",
    "aborting",
    "after",
    "an",
    "build",
    "by",
    "check",
    "code",
    "collection",
    "command",
    "could",
    "deselected",
    "due",
    "during",
    "error",
    "errors",
    "exit",
    "exited",
    "fail",
    "failed",
    "failing",
    "failure",
    "failures",
    "fatal",
    "found",
    "in",
    "interrupted",
    "is",
    "long",
    "make",
    "not",
    "of",
    "passed",
    "previous",
    "process",
    "rerun",
    "run",
    "s",
    "short",
    "skipped",
    "some",
    "status",
    "stopping",
    "summary",
    "test",
    "tests",
    "the",
    "to",
    "total",
    "traceback",
    "warning",
    "warnings",
    "was",
    "were",
    "with",
    "xfailed",
    "xpassed",
];

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("the patterns are tested")
}

fn errors(text: &str) -> Vec<ErrorLine> {
    let (mut clear, mut unclear) = (Vec::new(), Vec::new());
    let mut known = HashSet::new();
    for line in text.lines() {
        let line = command::squeeze(line);
        let is_clear = CLEAR.is_match(&line);
        // The name of a file says nothing about how it went.
        let without_files = FILES.replace_all(&line, "");
        if !(LEAST_ERROR..=MOST_ERROR).contains(&line.len())
            || !is_clear && !UNCLEAR.is_match(&without_files)
            || NO_ERROR.is_match(&line)
        {
            continue;
        }
        let telling = FILE_NAMES
            .replace_all(&line, "")
            .split(|c: char| !c.is_alphabetic())
            .filter(|word| {
                !word.is_empty() && !SAYS_NOTHING.contains(&word.to_lowercase().as_str())
            })
            .count();
        // A line such as `== a.sql FAIL ==` says that something failed, and not what.
        if telling < if is_clear { 1 } else { 3 } || line.starts_with("make: ***") {
            continue;
        }
        let hash = number(&PASSING.replace_all(&line, "#"));
        if known.insert(hash) {
            let lines = if is_clear { &mut clear } else { &mut unclear };
            lines.push(ErrorLine {
                hash,
                text: line,
                is_clear,
            });
        }
    }
    if clear.is_empty() { unclear } else { clear }
}

static MISSING: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?m)(?:^|\s)(?:command not found: (\S+)|(\S+): command not found|\d+: (\S+): not found)\s*$",
    )
});

/// The program that the shell didn't find. It has to be one of the step's own.
fn missing(text: &str, programs: &[String]) -> Option<String> {
    MISSING
        .captures_iter(text)
        .filter_map(|found| found.iter().skip(1).flatten().next())
        .map(|name| name.as_str())
        .find(|name| programs.iter().any(|program| program == name))
        .map(str::to_owned)
}

/// Something that happened in this run.
#[derive(Debug)]
pub(crate) struct Past {
    event: u64,
    kind: What,
    pub step: i64,
    pub ok: Option<bool>,
    pub result: Option<i64>,
    size: usize,
    /// The first ones.
    pub errors: Vec<i64>,
    waits: bool,
    pub changed: bool,
}

/// The columns come in the order of the fields.
pub(crate) fn read_past(row: &rusqlite::Row) -> rusqlite::Result<Past> {
    let errors: String = row.get(6)?;
    Ok(Past {
        event: row.get(0)?,
        kind: match row.get(1)? {
            1 => What::Message,
            2 => What::Cut,
            _ => What::Step,
        },
        step: row.get(2)?,
        ok: row.get(3)?,
        result: row.get(4)?,
        size: row.get(5)?,
        errors: errors
            .split(' ')
            .filter_map(|number| number.parse().ok())
            .collect(),
        waits: row.get(7)?,
        changed: row.get(8)?,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Step = 0,
    /// Something new was said to the agent. The same words again, as from a timer, aren't new.
    Message = 1,
    /// The context was cut.
    Cut = 2,
}

/// The newest first.
fn past(db: &Connection, run: i64, most: usize) -> Result<Vec<Past>> {
    let mut statement = db.prepare_cached(
        "SELECT event, kind, step, ok, result, size, errors, waits, changed FROM timeline
         WHERE run = ?1 ORDER BY event DESC LIMIT ?2",
    )?;
    let rows = statement.query_map(params![run, most], read_past)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// What there is to say once a step has ended, the most telling first.
pub(crate) fn after_step(
    db: &Connection,
    run: i64,
    act: &Act,
    outcome: &Outcome,
) -> Result<Vec<Finding>> {
    if act.waits {
        return Ok(Vec::new());
    }
    let past = past(db, run, WINDOW)?;
    let mut found = Vec::new();
    found.extend(same_step(&past, act, outcome));
    found.extend(same_result(&past, act, outcome));
    found.extend(same_error(&past, act, outcome));
    Ok(found)
}

fn same_step(past: &[Past], act: &Act, outcome: &Outcome) -> Option<Finding> {
    if outcome.ok != Some(false) {
        return None;
    }
    let mut steps = Vec::new();
    for before in past.iter().filter(|before| before.kind != What::Cut) {
        if before.kind == What::Message {
            break;
        }
        if before.step == act.step {
            if before.ok != Some(false) || before.result != outcome.result {
                break;
            }
            steps.push(before.event);
        } else if before.changed {
            break;
        }
    }
    steps.reverse();
    let mut found = Finding::new(Rule::SameStep, act.step, steps.len() + 1, steps);
    found.detail = outcome
        .errors
        .first()
        .map(|line| line.text.clone())
        .unwrap_or_default();
    Some(found)
}

fn same_result(past: &[Past], act: &Act, outcome: &Outcome) -> Option<Finding> {
    let result = outcome.result?;
    let mut all = vec![(act.step, result)];
    let mut events = Vec::new();
    for before in past.iter().filter(|before| before.kind != What::Cut) {
        let Some(result) = before
            .result
            .filter(|_| before.kind == What::Step && !before.waits)
        else {
            break;
        };
        all.push((before.step, result));
        events.push(before.event);
    }
    (1..=LONGEST_LAP).find_map(|lap| {
        let first = all.get(..lap)?;
        let laps = all
            .chunks_exact(lap)
            .take_while(|other| *other == first)
            .count();
        if laps < Rule::SameResult.least() {
            return None;
        }
        // The same circle, wherever it is entered.
        let mut members: Vec<_> = first.iter().map(|(step, _)| step.to_string()).collect();
        members.sort();
        let mut steps = events[..laps * lap - 1].to_vec();
        steps.reverse();
        let mut found = Finding::new(Rule::SameResult, number(&members.join(" ")), laps, steps);
        found.lap = lap;
        Some(found)
    })
}

fn same_error(past: &[Past], act: &Act, outcome: &Outcome) -> Option<Finding> {
    let now: HashSet<i64> = outcome.errors.iter().map(|error| error.hash).collect();
    // If any error of an earlier time is gone, something moves.
    let as_bad: Vec<&Past> = past
        .iter()
        .filter(|before| before.errors.iter().all(|hash| now.contains(hash)))
        .collect();
    let (error, mut steps) = outcome
        .errors
        .iter()
        .take(MOST_ERRORS)
        .map(|error| {
            let with = as_bad
                .iter()
                .filter(|before| before.errors.contains(&error.hash));
            (error, with.map(|before| before.event).collect::<Vec<_>>())
        })
        // Of those that came up as often, the first one.
        .rev()
        .max_by_key(|(_, steps)| steps.len())?;
    steps.reverse();
    let first = *steps.first()?;
    let mut others: Vec<&Past> = past
        .iter()
        .filter(|before| {
            before.event > first && before.kind == What::Step && before.step != act.step
        })
        .collect();
    others.reverse();
    if !error.is_clear {
        // Somebody who only looks at it from several sides isn't stuck.
        let ends = steps[1..].iter().copied().chain([u64::MAX]);
        let fixes = steps.iter().zip(ends).filter(|(start, end)| {
            let mut between = others.iter();
            between.any(|step| step.changed && (**start..*end).contains(&step.event))
        });
        if fixes.count() < 2 {
            return None;
        }
    }
    let mut found = Finding::new(Rule::SameError, error.hash, steps.len() + 1, steps);
    // Errors that come up together are one story, whichever of them is named.
    found.keys = outcome
        .errors
        .iter()
        .take(MOST_ERRORS)
        .map(|error| Rule::SameError.key(error.hash))
        .collect();
    found.detail = error.text.clone();
    found.tried = others
        .iter()
        .filter(|before| before.changed || found.steps.contains(&before.event))
        .map(|before| before.event)
        .collect();
    Some(found)
}

/// Whether this step, or a program in it, has only ever failed here, and nothing has changed since. What failed
/// since the agent woke up is still in its context.
pub(crate) fn before_step(
    db: &Connection,
    run: i64,
    project: Option<&str>,
    act: &Act,
) -> Result<Vec<Finding>> {
    let woke: u64 = db
        .prepare_cached("SELECT event FROM woken WHERE run = ?1")?
        .query_row([run], |row| row.get(0))
        .optional()?
        .unwrap_or(0);
    let mut found = Vec::new();
    for program in &act.programs {
        let row: Option<(u64, i64, usize)> = db
            .prepare_cached(
                "SELECT event, run, times FROM missing WHERE project = ?1 AND program = ?2",
            )?
            .query_row(params![project.unwrap_or_default(), program], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?;
        if let Some((event, its_run, times)) = row
            && (its_run != run || event < woke)
        {
            let mut finding = Finding::new(Rule::NeverWorked, program, times, vec![event]);
            finding.detail = program.clone();
            found.push(finding);
        }
    }
    let mut statement = db.prepare_cached(
        "SELECT event, run, ok FROM timeline WHERE project IS ?1 AND step = ?2 AND kind = 0 ORDER BY event",
    )?;
    let rows = statement.query_map(params![project, act.step], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })?;
    let rows: Vec<(u64, i64, Option<bool>)> = rows.collect::<rusqlite::Result<_>>()?;
    let Some((last, its_run, _)) = rows.last().copied() else {
        return Ok(found);
    };
    let is_told = its_run != run || last < woke;
    if act.waits || !is_told || rows.len() < 2 || rows.iter().any(|(_, _, ok)| *ok != Some(false)) {
        return Ok(found);
    }
    let changed: bool = db
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM timeline WHERE project IS ?1 AND changed AND event > ?2)",
        )?
        .query_row(params![project, last], |row| row.get(0))?;
    if !changed {
        let events = rows.iter().map(|(event, _, _)| *event).collect();
        found.push(Finding::new(
            Rule::NeverWorked,
            act.step,
            rows.len(),
            events,
        ));
    }
    Ok(found)
}

/// Whether the context is being cut for the third time in a row without anything new.
pub(crate) fn after_cut(db: &Connection, run: i64) -> Result<Option<Finding>> {
    let mut past = past(db, run, LONG_WINDOW)?;
    past.reverse();
    let mut stalled = 0;
    let (mut is_new, mut did_something) = (false, false);
    let (mut steps, mut results) = (HashSet::new(), HashSet::new());
    let mut since = past.first().map_or(0, |first| first.event);
    // The cut that is happening isn't in there yet.
    for event in past.iter().map(Some).chain([None]) {
        match event {
            Some(event) if event.kind == What::Message => is_new = true,
            Some(event) if event.kind == What::Step => {
                let new_step = steps.insert(event.step);
                let new_result = event.result.is_some_and(|result| results.insert(result));
                if !event.waits {
                    did_something = true;
                    is_new |= new_result && event.size >= LEAST_NEW
                        || new_step && event.changed && event.ok != Some(false);
                }
            }
            _ => {
                if is_new {
                    stalled = 0;
                    since = event.map_or(since, |event| event.event);
                } else if did_something {
                    stalled += 1;
                }
                (is_new, did_something) = (false, false);
            }
        }
    }
    let finding = Finding::new(Rule::NoProgress, "", stalled, vec![since]);
    Ok((stalled >= Rule::NoProgress.least()).then_some(finding))
}

/// How many steps have to pass before the agent hears something again.
pub(crate) const STEPS_BETWEEN: usize = 10;

/// How many steps of the run have ended after this event. It stops counting where nobody cares any more.
pub(crate) fn steps_since(db: &Connection, run: i64, event: u64) -> Result<usize> {
    Ok(db
        .prepare_cached(
            "SELECT count(*) FROM (SELECT kind FROM timeline WHERE run = ?1 AND event > ?2 LIMIT 100) WHERE kind = 0",
        )?
        .query_row(params![run, event], |row| row.get(0))?)
}

/// Whether enough steps have passed since the agent last heard something.
pub(crate) fn may_speak(db: &Connection, run: i64) -> Result<bool> {
    let last: Option<u64> = db
        .prepare_cached(
            "SELECT max(event) FROM hinted WHERE run = ?1 AND key NOT GLOB 'constraint:*'",
        )?
        .query_row([run], |row| row.get(0))?;
    Ok(match last {
        Some(last) => steps_since(db, run, last)? + 1 >= STEPS_BETWEEN,
        None => true,
    })
}

/// The same for the same tool with the same input.
pub(crate) fn number_of(step: &Value) -> i64 {
    Act::of(step).step
}

/// The first finding that is worth saying now. Being told all the time is as bad as never.
pub(crate) fn choose(db: &Connection, run: i64, found: Vec<Finding>) -> Result<Option<Finding>> {
    let found: Vec<Finding> = found
        .into_iter()
        .filter(|finding| finding.times >= finding.rule.least())
        .collect();
    if found.is_empty() {
        return Ok(None);
    }
    let mut statement = db.prepare_cached(
        "SELECT key, event, times FROM hinted WHERE run = ?1 AND key NOT GLOB 'constraint:*'",
    )?;
    let rows = statement.query_map([run], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?;
    let told: HashMap<String, (u64, usize)> = rows.collect::<rusqlite::Result<_>>()?;
    let may_speak = may_speak(db, run)?;
    let is_new = |finding: &Finding| {
        let mut known = finding.keys.iter().filter_map(|key| told.get(key));
        known.all(|(event, times)| {
            // What was said before all of these steps was about another time.
            finding.steps.first().is_some_and(|first| event < first)
                || finding.times >= 2 * times && finding.rule != Rule::NeverWorked
        })
    };
    // What others will notice can't wait.
    let is_urgent = |finding: &Finding| finding.said.as_ref().is_some_and(|said| said.is_urgent);
    Ok(found
        .into_iter()
        .find(|finding| (may_speak || is_urgent(finding)) && is_new(finding)))
}

/// Takes in one event. `started` is what the step said about itself when it began.
pub(crate) fn apply(
    db: &Connection,
    event: &Envelope,
    body: &Body,
    started: Option<Act>,
) -> Result<()> {
    let run = body.context.run_number();
    let project = body.context.project.as_deref();
    let data = &body.data;
    if let Some(hint) = &event.hint {
        if let Some(Ref::Event(look)) = hint.look {
            db.prepare_cached("DELETE FROM box WHERE look = ?1")?
                .execute([look])?;
        }
        let keys = data["hint_keys"].as_array().into_iter().flatten();
        let keys: Vec<&str> = keys.filter_map(Value::as_str).collect();
        for key in &keys {
            db.prepare_cached("INSERT OR REPLACE INTO hinted VALUES (?1, ?2, ?3, ?4)")?
                .execute(params![run, key, event.id, hint.times])?;
        }
        db.prepare_cached("INSERT INTO hint VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?
            .execute(params![
                event.id,
                run,
                hint.rule.name(),
                hint.held,
                Act::ended(data, started.clone()).step,
                keys.join(" "),
            ])?;
    }
    let asked = data[ASKED].as_array().into_iter().flatten();
    for key in asked.filter_map(Value::as_str) {
        db.prepare_cached("INSERT OR REPLACE INTO hinted VALUES (?1, ?2, ?3, 1)")?
            .execute(params![run, key, event.id])?;
    }
    let insert = "INSERT INTO timeline VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)";
    let plain = |kind: What, step: i64| -> Result<()> {
        db.prepare_cached(insert)?.execute(params![
            event.id,
            run,
            project,
            kind as i64,
            step,
            None::<bool>,
            None::<i64>,
            0,
            "",
            false,
            false
        ])?;
        Ok(())
    };
    match event.kind {
        Kind::Wake => {
            // What it was told before may be gone from its context.
            db.prepare_cached(
                "DELETE FROM hinted WHERE run = ?1 AND (key GLOB 'never_worked:*' OR key GLOB 'constraint:*' OR key GLOB 'watcher:*')",
            )?
            .execute([run])?;
            db.prepare_cached("INSERT OR REPLACE INTO woken VALUES (?1, ?2)")?
                .execute(params![run, event.id])?;
            if data["source"] == "compact" {
                plain(What::Cut, 0)?;
            }
        }
        Kind::Message => {
            let text = number(&format!("message\n{}", squeezed(&data["text"])));
            let known: bool = db
                .prepare_cached("SELECT EXISTS (SELECT 1 FROM timeline WHERE project IS ?1 AND step = ?2 AND kind = 1)")?
                .query_row(params![project, text], |row| row.get(0))?;
            if !known {
                plain(What::Message, text)?;
            }
        }
        // What alwaysMem stopped never ran.
        Kind::After if event.by != Author::Code => {
            let own = Act::ended(data, started);
            let outcome = Outcome::of(&own, data, event.ok);
            // A step that failed did nothing, unless it had several parts.
            let changed = own.changes > usize::from(event.ok == Some(false));
            let errors: Vec<String> = outcome
                .errors
                .iter()
                .take(MOST_ERRORS)
                .map(|error| error.hash.to_string())
                .collect();
            db.prepare_cached(insert)?.execute(params![
                event.id,
                run,
                project,
                What::Step as i64,
                own.step,
                event.ok,
                outcome.result,
                outcome.size,
                errors.join(" "),
                own.waits,
                changed,
            ])?;
            if let Some(program) = &outcome.missing {
                db.prepare_cached(
                    "INSERT INTO missing VALUES (?1, ?2, ?3, ?4, 1)
                     ON CONFLICT DO UPDATE SET run = excluded.run, event = excluded.event, times = times + 1",
                )?
                .execute(params![project.unwrap_or_default(), program, run, event.id])?;
            } else if event.ok != Some(false) {
                if own.installs {
                    db.prepare_cached("DELETE FROM missing WHERE project = ?1")?
                        .execute([project.unwrap_or_default()])?;
                }
                for program in &own.programs {
                    db.prepare_cached("DELETE FROM missing WHERE project = ?1 AND program = ?2")?
                        .execute(params![project.unwrap_or_default(), program])?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}
