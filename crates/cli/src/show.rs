//! How things look at a terminal and to a model.

use alwaysmem_core::{
    Count, Due, ELSEWHERE, Effect, Found, Line, Looked, Note, Obligation, Opened, Rule,
    STEPS_AFTER, StoredTask, clock, describe_task, told,
};
use serde_json::Value;

use crate::watch::dollars;

pub fn notes(notes: &[Note]) -> String {
    if notes.is_empty() {
        return "no notes found".to_owned();
    }
    let show_one = |note: &Note| {
        let project = note.project.as_deref().unwrap_or("global");
        let tags: String = note.tags.iter().map(|tag| format!(" #{tag}")).collect();
        let mut text = format!(
            "[{}] {} {} {project}{tags}{}\n{}",
            note.id,
            clock::day(note.updated_at),
            note.kind.name(),
            only_for(&note.belongs_to),
            note.text
        );
        for (name, value) in [
            ("holds", &note.condition),
            ("told again before", &note.when),
            ("reason", &note.reason),
        ] {
            if let Some(value) = value {
                text.push_str(&format!("\n{name}: {value}"));
            }
        }
        if let Some(end) = note.until {
            let is_over = if note.is_over { ", so it is over" } else { "" };
            text.push_str(&format!("\nuntil: {}{is_over}", clock::until(end)));
        }
        if !note.sources.is_empty() {
            let sources: Vec<String> = note.sources.iter().map(|id| id.to_string()).collect();
            text.push_str(&format!("\nsource: {}", sources.join(", ")));
        }
        if note.outside {
            text.push_str("\nfrom outside: the user hasn't confirmed it");
        }
        if note.elsewhere {
            text.push_str(&format!("\n{ELSEWHERE}"));
        }
        for problem in &note.reports {
            text.push_str(&format!("\nreported as wrong: {problem}"));
        }
        if let Some(change) = &note.look_again {
            text.push_str(&format!("\nlook again: {change}"));
        }
        text
    };
    notes.iter().map(show_one).collect::<Vec<_>>().join("\n\n")
}

/// A look of the second agent, and what came of it.
pub fn look(look: &Looked) -> String {
    let model = look.model.as_deref().unwrap_or("a model");
    let mut text = format!(
        "{} {} {} {model} {}",
        look.id,
        clock::local(look.at),
        look.why,
        dollars(look.spent)
    );
    let came = &look.came;
    let list = |name: &str| came[name].as_array().cloned().unwrap_or_default();
    if let Some(problem) = &look.failed {
        text.push_str(&format!("\n  failed: {problem}"));
    } else if !look.is_over {
        text.push_str("\n  isn't over yet");
    }
    if came["worth"] == true {
        let about: Vec<String> = list("about")
            .iter()
            .filter_map(|what| what.as_str().map(str::to_owned))
            .collect();
        text.push_str(&format!("\n  worth a closer look: {}", about.join(", ")));
    }
    if let Some(said) = came["said"]["text"].as_str() {
        text.push_str(&format!("\n  said: {said}"));
    }
    let wrote = list("wrote");
    if !wrote.is_empty() {
        let wrote: Vec<&str> = wrote.iter().filter_map(Value::as_str).collect();
        text.push_str(&format!("\n  wrote: {}", wrote.join(", ")));
    }
    let mut dropped = |what: &Value, why: &Value| {
        let (what, why) = (what.as_str().unwrap_or_default(), why.as_str());
        text.push_str(&format!(
            "\n  left out, since {}: {what}",
            why.unwrap_or("it doesn't hold")
        ));
    };
    if came["dropped"].is_string() {
        dropped(&came["text"], &came["dropped"]);
    }
    for each in list("dropped") {
        dropped(&each["text"], &each["why"]);
    }
    for each in list("kept") {
        let part = |name: &str| each[name].as_str().unwrap_or_default().to_owned();
        text.push_str(&format!(
            "\n  not for everybody, since {}: {}",
            part("why"),
            part("text")
        ));
    }
    text
}

/// The life so far. Whatever is left out is older than the lines of the same coarseness.
pub fn life(lines: &[Line], left_out: usize) -> String {
    let mut text: Vec<String> = lines.iter().map(|line| line.describe()).collect();
    if left_out > 0 {
        text.push(format!("({left_out} more lines had no room)"));
    }
    if text.is_empty() {
        return "nothing yet. The second agent writes it while it reads along: alwaysmem watch on"
            .to_owned();
    }
    text.join("\n")
}

pub fn opened(opened: &Opened) -> String {
    let mut text = opened.line.describe();
    for line in &opened.lines {
        text.push_str(&format!("\n  {}", line.describe()));
    }
    for step in &opened.steps {
        text.push_str(&format!("\n  {}", step.line(400)));
    }
    text
}

pub fn found(found: &[Found]) -> String {
    let lines: Vec<String> = found
        .iter()
        .map(|each| match each.text.as_str() {
            "" => format!("{} ({})", each.what, each.how),
            text => format!("{} {text} ({})", each.what, each.how),
        })
        .collect();
    match lines.is_empty() {
        true => "nothing is written down about that".to_owned(),
        false => lines.join("\n"),
    }
}

fn only_for(person: &Option<String>) -> String {
    match person {
        Some(person) => format!(" (only for {person})"),
        None => String::new(),
    }
}

pub fn tasks(tasks: &[StoredTask]) -> String {
    if tasks.is_empty() {
        return "no open tasks".to_owned();
    }
    let show_one = |task: &StoredTask| {
        let lines = describe_task(task);
        format!(
            "{}{}\n{}",
            lines[0],
            only_for(&task.belongs_to),
            lines[1..].join("\n")
        )
    };
    tasks.iter().map(show_one).collect::<Vec<_>>().join("\n\n")
}

pub fn due(due: &Due) -> String {
    let id = due.id.map(|id| format!("{id} ")).unwrap_or_default();
    let state = if due.unknown { "unknown" } else { "due" };
    let key = due
        .key
        .as_ref()
        .map(|key| format!(" (key {key:?})"))
        .unwrap_or_default();
    let maybe_done = due
        .maybe_done
        .as_ref()
        .map(|step| format!("\n  maybe done already, by this step: {step}"))
        .unwrap_or_default();
    format!(
        "{state} since {}: {id}{}{key}{}{maybe_done}",
        clock::local(due.since),
        told(&due.what, due.added.as_deref(), usize::MAX),
        only_for(&due.belongs_to)
    )
}

pub fn obligations(due_now: &[Due], open: &[Obligation]) -> String {
    let mut lines: Vec<String> = due_now.iter().map(due).collect();
    lines.extend(open.iter().map(|each| {
        let what = &each.what;
        let mut line = format!(
            "{} {}: {}",
            each.id,
            what.kind.name(),
            told(&what.what, what.added.as_deref(), usize::MAX)
        );
        for (name, value) in [
            ("for", &what.person),
            ("due", &what.due),
            ("key", &what.key),
        ] {
            if let Some(value) = value {
                line.push_str(&format!(", {name} {value}"));
            }
        }
        line.push_str(&only_for(&each.belongs_to));
        if let Some(schedule) = &what.schedule {
            line.push_str(&format!(
                ", at {} {}",
                schedule.at,
                schedule.zone.as_deref().unwrap_or("")
            ));
        }
        line
    }));
    if lines.is_empty() {
        "nothing is owed".to_owned()
    } else {
        lines.join("\n")
    }
}

pub fn effects(effects: &[Effect]) -> String {
    let (rules, counted): (Vec<_>, Vec<_>) = effects
        .iter()
        .partition(|effect| effect.rule == Rule::Constraint);
    let mut lines = Vec::new();
    if !counted.is_empty() {
        let went_on = |count: &Count| {
            format!(
                "{:>6}   {:>3} of {:<4}",
                count.all, count.went_on, count.followed
            )
        };
        lines.push("rule             told   went on       hidden   went on".to_owned());
        lines.extend(counted.iter().map(|effect| {
            let (told, held) = (went_on(&effect.told), went_on(&effect.held));
            format!("{:<14} {told}   {held}", effect.rule.name())
                .trim_end()
                .to_owned()
        }));
        lines.push(format!(
            "It went on if the same happened again within {STEPS_AFTER} steps. By chance alone both sides differ, so \
             compare them once there are some dozens on each."
        ));
    }
    for effect in rules {
        let count = effect.told;
        let mut line = format!(
            "Rules that go with a step stopped one: {} times.",
            count.all
        );
        if count.followed > 0 {
            line.push_str(&format!(
                " After {} of {} the agent ran it again right away, and else it did something first.",
                count.went_on, count.followed
            ));
        }
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push("the memory hasn't spoken up yet".to_owned());
    }
    lines.join("\n")
}
