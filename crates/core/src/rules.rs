//! Rules that go with a step, such as "run the tests first" with `git push`. They are told again right before it,
//! since what was read a hundred steps ago is easily lost.
//!
//! An agent like Claude Code hears what a hook says only once the step has run. So the step is stopped, one time,
//! and goes through when the agent tries again.

use std::fs;

use rusqlite::{Connection, OptionalExtension, params};

use crate::command;
use crate::compile::Told;
use crate::doubts::{doubts, mark};
use crate::error::{Error, Result};
use crate::event::{Author, Context, Ref};
use crate::notes::{self, Note};
use crate::obligations::Lookalike;
use crate::preferences::hash;
use crate::redact;
use crate::reflex::{Hint, Rule, STEPS_BETWEEN, steps_since};
use crate::speak::PREFERENCES;
use crate::store::{Store, Writer};
use crate::trace::Step;

/// A shorter pattern would stop steps that it wasn't meant for.
const LEAST_PATTERN: usize = 5;
/// So many steps later, the agent hears the rule again.
const STEPS_UNTIL_AGAIN: usize = 30;
/// In milliseconds. Steps that begin at the same time as the one that was stopped come from an agent that hasn't
/// read why.
const TIME_TO_READ: u64 = 1_000;
const MOST_RULES: usize = 5;
/// Longer rules are cut here.
const MOST_CHARACTERS: usize = 2_000;

/// A line of the preferences that ends in `[when: git push]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preference {
    /// Without the pattern.
    pub text: String,
    pub when: String,
    /// Why it can't be used.
    pub problem: Option<String>,
}

struct Reminder {
    key: String,
    note: Option<Ref>,
    text: String,
}

/// Fails if the pattern would never match, or would match too much.
pub(crate) fn check(when: &str) -> Result<()> {
    if when.chars().count() < LEAST_PATTERN {
        return Error::invalid(format!(
            "`when` needs {LEAST_PATTERN} characters or more, or it would stop other steps too"
        ));
    }
    if redact::text(when).is_some() {
        return Error::invalid(
            "`when` can't hold a password or a token, since they never reach the disk",
        );
    }
    Ok(())
}

/// The lines of the preferences that go with a step.
fn read(preferences: &str) -> Vec<Preference> {
    let read_line = |line: &str| {
        let (text, when) = line
            .trim()
            .strip_suffix(']')?
            .rsplit_once("[when:")
            .map(|(text, when)| (text.trim(), command::squeeze(when)))?;
        let text = text.trim_start_matches(['-', '*', ' ']).to_owned();
        let problem = check(&when).err().map(|error| error.to_string());
        Some(Preference {
            text,
            when,
            problem,
        })
    };
    preferences.lines().filter_map(read_line).collect()
}

/// Whether the step does what the pattern says. The pattern is a piece of a command, or of the name of a tool, or
/// of the path of a file that the step writes.
/// Whether a rule goes with writing to this file.
pub(crate) fn fits_path(path: &str, when: &str) -> bool {
    path.contains(when)
}

fn fits(step: &Step, when: &str) -> bool {
    step.tool.as_deref().is_some_and(|tool| tool.contains(when))
        || step.writes.iter().any(|path| fits_path(path, when))
        || !step.harmless && command::does(&command::without_once(&step.input), when)
}

/// Whether the agent has heard it a short while ago.
pub(crate) fn is_fresh(db: &Connection, run: i64, key: &str, now: u64) -> Result<bool> {
    let told: Option<(u64, u64)> = db
        .prepare_cached(
            "SELECT event, at FROM hinted JOIN event ON event.id = hinted.event WHERE hinted.run = ?1 AND key = ?2",
        )?
        .query_row(params![run, key], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((event, at)) = told else {
        return Ok(false);
    };
    let since: usize = db
        .prepare_cached(
            "SELECT count(*) FROM (SELECT kind FROM timeline WHERE run = ?1 AND event > ?2 LIMIT 1000) WHERE kind = 0",
        )?
        .query_row(params![run, event], |row| row.get(0))?;
    Ok(now.saturating_sub(at) >= TIME_TO_READ && since < STEPS_UNTIL_AGAIN)
}

fn from_note(note: &Note) -> Reminder {
    let by = match note.by {
        Author::User => "by the user",
        _ => "by an agent",
    };
    let condition = match &note.condition {
        Some(condition) => format!(" (holds: {condition})"),
        None => String::new(),
    };
    Reminder {
        key: note.id.to_string(),
        note: Some(note.id),
        text: format!(
            "- [{}, {by}] {}{condition}{}",
            note.id,
            whole(&note.text, "recall it"),
            doubts(note)
        ),
    }
}

fn from_preference(rule: &Preference) -> Reminder {
    Reminder {
        key: hash(&rule.text),
        note: None,
        text: format!(
            "- [the user's preferences] {}",
            whole(&rule.text, "read the file")
        ),
    }
}

fn whole(text: &str, how: &str) -> String {
    match text.char_indices().nth(MOST_CHARACTERS) {
        Some((end, _)) => format!("{}… ({how} for the rest)", &text[..end]),
        None => text.to_owned(),
    }
}

impl Store {
    /// The lines of the preferences that are told again before a step, and those that can't be.
    pub fn preferences_with_steps(&self) -> Vec<Preference> {
        // If the file can't be read, `wake` says so.
        read(&fs::read_to_string(self.preferences_path()).unwrap_or_default())
    }
}

/// Whether the agent has only just got it, with its memory or with a message. Then there is no need to stop it.
fn has_just_read(db: &Connection, context: &Context, rule: &Reminder) -> Result<bool> {
    let what = match rule.note {
        Some(note) => note.to_string(),
        None => PREFERENCES.to_owned(),
    };
    let event: Option<u64> = db
        .prepare_cached(
            "SELECT event.id FROM shown JOIN event ON event.id = shown.event
             WHERE shown.run = ?1 AND what = ?2 AND kind IN ('wake', 'message')",
        )?
        .query_row([context.run(), what], |row| row.get(0))
        .optional()?;
    match event {
        Some(event) => Ok(steps_since(db, context.run_number(), event)? < STEPS_BETWEEN),
        None => Ok(false),
    }
}

/// Where the text of a stopped step keeps what the agent was asked about.
pub(crate) const ASKED: &str = "asked_about";

/// Stops a step once that looks like jobs which it may not be. Gives what to say, and what it is about.
pub(crate) fn ask(
    writer: &Writer,
    run: i64,
    like: Vec<Lookalike>,
) -> Result<Option<(String, Vec<String>)>> {
    let mut texts = Vec::new();
    let mut asked = Vec::new();
    for Lookalike { about, text } in like {
        let key = format!("{}:{about}", Rule::Constraint.name());
        if texts.len() < MOST_RULES && !is_fresh(writer.db(), run, &key, writer.now())? {
            texts.push(text);
            asked.push(key);
        }
    }
    Ok((!texts.is_empty()).then(|| {
        let text = format!(
            "alwaysmem stopped this step once, because it looks like what does this:\n{}\nIf the step is something \
             else, such as a look at how that went, run it again as it is. It will go through and count for none of \
             them. What was done, or may have been, must not be done twice: find out, and finish its key as done or \
             not_done. To do now what isn't due yet, `begin` its key first.",
            texts.join("\n")
        );
        (text, asked)
    }))
}

impl Writer<'_> {
    /// The rules that go with this step, if the agent has to hear them now.
    pub fn remind(&self, context: &Context, step: &Step) -> Result<Option<Told>> {
        if self.hints().skip.contains(&Rule::Constraint) {
            return Ok(None);
        }
        let preferences = self.store().preferences_with_steps();
        let mut rules: Vec<Reminder> = preferences
            .iter()
            .filter(|rule| rule.problem.is_none() && fits(step, &rule.when))
            .map(from_preference)
            .collect();
        let mut notes = notes::with_steps(self.db(), context.project.as_deref(), self.now())?;
        notes.retain(|note| note.when.as_deref().is_some_and(|when| fits(step, when)));
        mark(self.db(), self.now(), &mut notes)?;
        rules.extend(notes.iter().map(from_note));
        let mut due = Vec::new();
        for mut rule in rules {
            rule.key = format!("{}:{}", Rule::Constraint.name(), rule.key);
            if due.len() < MOST_RULES
                && !has_just_read(self.db(), context, &rule)?
                && !is_fresh(self.db(), context.run_number(), &rule.key, self.now())?
            {
                due.push(rule);
            }
        }
        if due.is_empty() {
            return Ok(None);
        }
        let texts: Vec<&str> = due.iter().map(|rule| rule.text.as_str()).collect();
        Ok(Some(Told {
            text: format!(
                "alwaysmem stopped this step once, to repeat what goes with it:\n{}\nIf the step is in line with \
                 that, run it again and it will go through. If something has to happen first, do that.",
                texts.join("\n")
            ),
            hint: Hint {
                rule: Rule::Constraint,
                times: 1,
                about: due.iter().filter_map(|rule| rule.note).collect(),
                held: false,
                look: None,
            },
            keys: due.into_iter().map(|rule| rule.key).collect(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_preferences() {
        let read = read(
            "# Kurallar\n- Türkçe yaz.\n- Önce testleri çalıştır. [when: git  push]\n* Sor [when: rm]\n[when: x",
        );
        let short = |rule: &Preference| (rule.text.clone(), rule.when.clone());
        assert_eq!(
            read.iter().map(short).collect::<Vec<_>>(),
            [
                ("Önce testleri çalıştır.".to_owned(), "git push".to_owned()),
                ("Sor".to_owned(), "rm".to_owned())
            ]
        );
        assert!(read[0].problem.is_none() && read[1].problem.is_some());
    }

    #[test]
    fn knows_the_steps_of_a_rule() {
        let step = |tool: &str, input: serde_json::Value| Step {
            tool: Some(tool.to_owned()),
            input,
            ..Step::default()
        };
        let command = |text: &str| step("Bash", serde_json::json!({"command": text}));
        for (does, text) in [
            (true, "git push"),
            (true, "cd /a && git  push origin main"),
            (true, "sudo git push"),
            (true, "alwaysmem once release/1 -- git push"),
            (false, "grep 'git push' README.md"),
            (false, "echo git push"),
            (false, "git log"),
            (false, "alwaysmem history 'git push'"),
        ] {
            assert_eq!(fits(&command(text), "git push"), does, "{text}");
        }
        assert!(fits(
            &step("mcp__slack__send_message", serde_json::Value::Null),
            "slack__send"
        ));
        // What an edit is about is not what it does.
        let mut edit = step("Edit", serde_json::json!({"new_string": "git push"}));
        edit.harmless = true;
        edit.writes = vec!["/a/migrations/1.sql".to_owned()];
        assert!(fits(&edit, "migrations/") && !fits(&edit, "git push"));
    }
}
