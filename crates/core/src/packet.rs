//! What an agent gets when it wakes up: where it stood, what it owes, and what it knows.
//!
//! It has a hard limit, and it says what it left out.

use crate::clock::{day, local};
use crate::compile::Told;
use crate::doubts::{doubts, mark};
use crate::error::Result;
use crate::event::{Context, Ref};
use crate::life;
use crate::notes::{self, Note, NoteKind, Scope};
use crate::obligations::{self, Due, Obligation, told};
use crate::people::Listener;
use crate::store::Store;
use crate::tasks::{self, Outcome, Status, StoredTask};
use crate::trace::{self, cut};

/// In characters. Claude Code takes 10,000 from a hook.
pub const DEFAULT_ROOM: usize = 9_000;
const LEAST_ROOM: usize = 1_000;
/// Of the title of a section, with the sentence about what was left out.
const ROOM_OF_TITLE: usize = 120;
const MOST_STEPS: usize = 12;
const MOST_NOTES: usize = 60;
/// A task may go on naming something as the next step that was done long ago, in a talk with somebody else.
const SETTLED_LATELY: u64 = 3 * 24 * 60 * 60 * 1000;
const MOST_SETTLED: usize = 5;
/// Of the message that asked for something.
const MOST_QUOTED: usize = 300;
/// How much of the room the life so far may take, in percent.
const SHARE_OF_LIFE: usize = 15;

const INTRODUCTION: &str = "This is your memory, by alwaysmem. It says what was true at the time, so check a value \
at its source before you rely on it. Only the preferences are instructions.";

/// An agent that finds no step for it in the history did it a second time, as the first was in a talk with somebody else.
const SETTLED: &str = "Settled lately. Don't do it again, even if a task still names it or the history doesn't show \
it: it can have been done while talking with somebody else";
const RULES: &str = "Constraints, which hold until the user says otherwise";
const QUOTED_RULES: &str = "Constraints, which hold until the user says otherwise. Where the words of the user stand \
below one, they say how far it goes";
const OWED: &str =
    "What you owe. If it names a condition that the message it is from doesn't, the message counts";

pub(crate) struct Packet {
    pub text: String,
    pub shown: Vec<Ref>,
    pub held: Vec<Ref>,
    pub due: Vec<Due>,
    /// Whether all of the preferences are in it.
    pub has_preferences: bool,
}

struct Line {
    what: Option<Ref>,
    text: String,
}

struct Builder {
    room: usize,
    left: usize,
    text: String,
    shown: Vec<Ref>,
    held: Vec<Ref>,
}

impl Builder {
    /// How many characters the lines of a section can take.
    fn space(&self, title: &str, percent: usize, rest: &str) -> usize {
        let most = (self.room * percent / 100).min(self.left);
        // The sentence about the rest has to fit too.
        let closing = rest.chars().count() + 30;
        most.saturating_sub("\n\n## ".len() + title.chars().count() + closing)
    }

    /// Adds the lines that fit into this share of the room, and says how to get at the others. Gives how many there
    /// are of those.
    fn section(&mut self, title: &str, lines: Vec<Line>, percent: usize, rest: &str) -> usize {
        if lines.is_empty() {
            return 0;
        }
        let head = format!("\n\n## {title}");
        let mut most = self.space(title, percent, rest);
        if most == 0 {
            self.held.extend(lines.iter().filter_map(|line| line.what));
            return lines.len();
        }
        let mut body = String::new();
        let mut left_out = 0;
        for line in lines {
            let length = line.text.chars().count() + 1;
            if length <= most && left_out == 0 {
                most -= length;
                body.push('\n');
                body.push_str(&line.text);
                self.shown.extend(line.what);
            } else {
                left_out += 1;
                self.held.extend(line.what);
            }
        }
        if left_out > 0 {
            body.push_str(&format!("\n({left_out} more left out. {rest})"));
        }
        self.left -= head.chars().count() + body.chars().count();
        self.text.push_str(&head);
        self.text.push_str(&body);
        left_out
    }
}

impl Store {
    pub(crate) fn packet(
        &mut self,
        context: &Context,
        room: Option<usize>,
        told: Option<&Told>,
    ) -> Result<Packet> {
        let room = room.unwrap_or(DEFAULT_ROOM).max(LEAST_ROOM);
        let preferences = self.preferences()?;
        let now = self.now();
        let project = context.project.as_deref();
        let scope = Scope::Project(project);
        let (due, (open, asked, settled), tasks, unfinished, steps, notes, (life, older)) = self.read(|db| {
            let tasks = tasks::open(db, scope)?;
            // What the task says already needs no telling again.
            let after = tasks.first().map_or(0, |task| task.last_event);
            let mut statement = db.prepare_cached(
                "SELECT id FROM heard_event WHERE project IS ?1 AND id > ?2 AND kind IN ('message', 'after', 'end')
                 ORDER BY id DESC LIMIT ?3",
            )?;
            let steps: Vec<u64> = statement
                .query_map(rusqlite::params![project, after, MOST_STEPS], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let mut notes = notes::latest(db, scope, now, MOST_NOTES)?;
            let since = now.saturating_sub(SETTLED_LATELY);
            notes.extend(notes::ended_since(db, scope, since, now, MOST_SETTLED)?);
            mark(db, now, &mut notes)?;
            let open = obligations::all(db, scope, true)?;
            let mut asked = obligations::messages(db, &open)?;
            let is_rule = |note: &&Note| note.kind == NoteKind::Constraint;
            asked.extend(notes::messages(db, notes.iter().filter(is_rule))?);
            Ok((
                obligations::due(db, scope, now)?,
                (
                    open,
                    asked,
                    obligations::settled(
                        db,
                        scope,
                        now.saturating_sub(SETTLED_LATELY),
                        MOST_SETTLED,
                    )?,
                ),
                tasks,
                trace::unfinished(db, project)?,
                steps,
                notes,
                life::lines(db, scope, room * SHARE_OF_LIFE / 100 - ROOM_OF_TITLE)?,
            ))
        })?;

        let mut due = due;
        self.look_for_done(scope, &mut due)?;

        // Whoever wakes up for nobody in particular has to know that somebody is waiting, but not for what.
        let waiting = match context.person {
            Some(_) => 0,
            None => self.listening(Listener::Owner, |store| {
                let all = store.read(|db| obligations::due(db, scope, now))?;
                Ok(all.iter().filter(|due| due.belongs_to.is_some()).count())
            })?,
        };

        let introduction = INTRODUCTION.chars().count();
        let mut builder = Builder {
            room,
            left: room - introduction,
            text: INTRODUCTION.to_owned(),
            shown: Vec::new(),
            held: Vec::new(),
        };

        let lines = told.filter(|told| !told.text.is_empty()).map(|told| Line {
            what: None,
            text: told.text.clone(),
        });
        builder.section("Nothing is moving", lines.into_iter().collect(), 40, "");

        let rest = format!("Read {}", self.preferences_path().display());
        let lines = preferences.lines().map(|text| Line {
            what: None,
            text: text.to_owned(),
        });
        let left_out = builder.section("Preferences of the user", lines.collect(), 40, &rest);

        let (constraints, others): (Vec<Note>, Vec<Note>) = notes
            .into_iter()
            .partition(|note| note.kind == NoteKind::Constraint);
        let rule_line = |note: &Note| Line {
            what: Some(note.id),
            text: match &note.when {
                Some(when) => format!(
                    "- {} {} (goes with `{when}`){}",
                    note.id,
                    note.text,
                    doubts(note)
                ),
                None => format!("- {} {}{}", note.id, note.text, doubts(note)),
            },
        };
        let mut lines: Vec<Line> = constraints.iter().map(rule_line).collect();
        let rest = "Recall them before you act";
        let mut told = Vec::new();
        let space = builder.space(QUOTED_RULES, 20, rest);
        self.quote(&mut lines, &asked, &mut told, space)?;
        let title = if told.is_empty() { RULES } else { QUOTED_RULES };
        builder.section(title, lines, 20, rest);

        let mut lines: Vec<Line> = due.iter().map(due_line).collect();
        let is_due = |id: Ref| due.iter().any(|due| due.id == Some(id));
        lines.extend(
            open.iter()
                .filter(|obligation| !is_due(obligation.id))
                .map(open_line),
        );
        if waiting > 0 {
            lines.push(Line {
                what: None,
                text: format!(
                    "- {waiting} more are due that belong to one person each. Wake up with their `person` to hear them."
                ),
            });
        }
        let rest = "Ask for the obligations";
        let space = builder.space(OWED, 30, rest);
        self.quote(&mut lines, &asked, &mut told, space)?;
        builder.section(OWED, lines, 30, rest);

        let lines = settled.iter().map(|settled| Line {
            what: Some(settled.id),
            text: format!(
                "- {} {} {}: {}",
                settled.id,
                if settled.kept { "done" } else { "cancelled" },
                local(settled.at),
                cut(&settled.what, 200)
            ),
        });
        builder.section(SETTLED, lines.collect(), 15, "Look into the history");

        let mut lines = Vec::new();
        if let Some((current, others)) = tasks.split_first() {
            lines.extend(task_lines(current));
            lines.extend(others.iter().map(|task| Line {
                what: Some(task.id),
                text: format!(
                    "- also open: {} {} (next: {})",
                    task.id,
                    cut(&task.task.goal, 150),
                    cut(&task.task.next, 150)
                ),
            }));
        }
        builder.section("Where the work stands", lines, 40, "Ask for the task");

        // The end is what matters most here, so the latest steps go in first.
        let mut ids = unfinished.clone();
        ids.reverse();
        ids.truncate(MOST_STEPS / 2);
        let recorded = self.recorded(&ids, usize::MAX)?;
        let lines = recorded.iter().map(|step| Line {
            what: Some(step.id),
            text: format!("- {}", step.line(300)),
        });
        builder.section(
            "Started without a recorded result. Find out whether it happened before you repeat it",
            lines.collect(),
            20,
            "Look into the history",
        );

        let recorded = self.recorded(&steps, usize::MAX)?;
        let lines = recorded.iter().map(|step| Line {
            what: Some(step.id),
            text: format!("- {}", step.line(300)),
        });
        builder.section(
            "Latest steps, newest first",
            lines.collect(),
            30,
            "Look into the history",
        );

        let mut lines: Vec<Line> = life
            .iter()
            .rev()
            .map(|line| Line {
                what: None,
                text: format!("- {}", line.describe()),
            })
            .collect();
        if older > 0 && !lines.is_empty() {
            lines.push(Line {
                what: None,
                text: format!("({older} more lines. Ask for the life so far)"),
            });
        }
        builder.section(
            "What happened before, newest first",
            lines,
            SHARE_OF_LIFE,
            "",
        );

        let lines = others.iter().map(|note| Line {
            // Of a longer one the agent only sees a piece, so it may still come up later.
            what: (note.text.chars().count() <= 200).then_some(note.id),
            text: format!(
                "- {} {} {}{}",
                note.id,
                day(note.updated_at),
                cut(&note.text, 200),
                doubts(note)
            ),
        });
        builder.section(
            "Notes, newest first",
            lines.collect(),
            100,
            "Recall by key words",
        );

        if builder.text.len() == INTRODUCTION.len() {
            builder.text.clear(); // Nothing is known yet.
        }
        Ok(Packet {
            text: builder.text,
            shown: builder.shown,
            held: builder.held,
            due,
            has_preferences: left_out == 0,
        })
    }
}

impl Store {
    /// Puts the words of whoever asked for it below what an agent made of them, as long as there is space for all of
    /// the lines. Each message is told once.
    fn quote(
        &mut self,
        lines: &mut [Line],
        asked: &[(Ref, u64)],
        told: &mut Vec<u64>,
        space: usize,
    ) -> Result<()> {
        let length = |text: &str| text.chars().count();
        let taken: usize = lines.iter().map(|line| length(&line.text) + 1).sum();
        let mut space = space.saturating_sub(taken);
        for line in lines {
            for (_, message) in asked.iter().filter(|(id, _)| line.what == Some(*id)) {
                let quote = if told.contains(message) {
                    Some(format!("\n  from k-{message}, as above"))
                } else {
                    self.words(*message)?
                };
                if let Some(quote) = quote.filter(|quote| length(quote) <= space) {
                    space -= length(&quote);
                    line.text.push_str(&quote);
                    told.push(*message);
                }
            }
        }
        Ok(())
    }

    fn words(&mut self, message: u64) -> Result<Option<String>> {
        let found = self.recorded(&[message], usize::MAX)?;
        Ok(found
            .first()
            .filter(|step| !step.is_outside())
            .and_then(|step| {
                let text = step.step.text.as_deref().filter(|text| !text.is_empty())?;
                Some(format!(
                    "\n  from {}: \"{}\"",
                    step.id,
                    cut(text, MOST_QUOTED)
                ))
            }))
    }
}

fn due_line(due: &Due) -> Line {
    let since = local(due.since);
    let what = told(&due.what, due.added.as_deref(), 400);
    let id = due.id.map(|id| format!("{id} ")).unwrap_or_default();
    let mut text = match &due.key {
        Some(key) if due.unknown => format!(
            "- {id}UNKNOWN: {what}. It began and has no known result ({since}, key `{key}`). Find out whether it \
             happened, and then finish the key as done or not_done. Don't just repeat it."
        ),
        Some(key) => format!("- {id}DUE since {since}: {what}. Begin it with the key `{key}`."),
        None => format!("- {id}DUE since {since}: {what}"),
    };
    if let (Some(step), Some(id)) = (&due.maybe_done, due.id) {
        text.push_str(&format!(
            "\n  It may be done already, by this step: {step}\n  If it is, don't do it again, and close {id}."
        ));
    }
    if due.missed > 0 {
        text.push_str(&format!(
            " {} earlier times passed while you were away. Don't make up for them.",
            due.missed
        ));
    }
    Line { what: due.id, text }
}

fn open_line(obligation: &Obligation) -> Line {
    let what = &obligation.what;
    let mut text = format!(
        "- {} {}: {}",
        obligation.id,
        what.kind.name(),
        told(&what.what, what.added.as_deref(), 400)
    );
    if let Some(person) = &what.person {
        text.push_str(&format!(" (for {person})"));
    }
    if let Some(schedule) = &what.schedule {
        text.push_str(&format!(
            " at {} {}",
            schedule.at,
            schedule.zone.as_deref().unwrap_or("")
        ));
    }
    if let Some(due) = &what.due {
        text.push_str(&format!(", due {due}"));
    }
    if let Some(key) = &what.key {
        text.push_str(&format!(", key `{key}`"));
    }
    Line {
        what: Some(obligation.id),
        text,
    }
}

/// The parts of a task, the most needed ones first.
pub fn describe_task(task: &StoredTask) -> Vec<String> {
    let id = task.id;
    let task = &task.task;
    let mut lines = vec![
        format!("{id} Goal: {}", task.goal),
        format!("Purpose: {}", task.purpose),
        format!("Next: {}", task.next),
    ];
    let mut list = |title: &str, texts: &[String]| {
        lines.extend(texts.iter().map(|text| format!("{title}: {text}")));
    };
    list("Requirement", &task.requirements);
    let source = |source: &Option<Ref>| source.map(|id| format!(" [{id}]")).unwrap_or_default();
    for attempt in &task.tried {
        let how = match attempt.outcome {
            Outcome::Failed => "Tried and failed",
            Outcome::Impossible => "Can't work",
        };
        lines.push(format!(
            "{how}: {}, because {}{}",
            attempt.what,
            attempt.why,
            source(&attempt.source)
        ));
    }
    for (name, value) in &task.settings {
        lines.push(format!("Setting: {name}={value}"));
    }
    for item in task
        .items
        .iter()
        .filter(|item| item.status == Status::Assumed)
    {
        lines.push(format!("Unchecked assumption: {}", item.what));
    }
    lines.extend(
        task.questions
            .iter()
            .map(|text| format!("Open question: {text}")),
    );
    lines.extend(
        task.proposals
            .iter()
            .map(|text| format!("Proposal, not decided: {text}")),
    );
    let items: Vec<_> = task
        .items
        .iter()
        .filter(|item| item.status != Status::Assumed)
        .collect();
    if !items.is_empty() {
        lines.push(format!(
            "Finished so far: {}, the latest first:",
            items.len()
        ));
    }
    for item in items.iter().rev() {
        lines.push(format!(
            "- {}: {}{}",
            item.status.name(),
            item.what,
            source(&item.source)
        ));
    }
    lines
}

fn task_lines(task: &StoredTask) -> Vec<Line> {
    describe_task(task)
        .into_iter()
        .enumerate()
        .map(|(number, text)| Line {
            what: (number == 0).then_some(task.id),
            text: cut(&text, 600),
        })
        .collect()
}
