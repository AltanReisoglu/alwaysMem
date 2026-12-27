//! How things look at a terminal and to a model.

use alwaysmem_core::{Due, Note, Obligation, StoredTask, clock, describe_task};

pub fn notes(notes: &[Note]) -> String {
    if notes.is_empty() {
        return "no notes found".to_owned();
    }
    let show_one = |note: &Note| {
        let project = note.project.as_deref().unwrap_or("global");
        let tags: String = note.tags.iter().map(|tag| format!(" #{tag}")).collect();
        let mut text = format!(
            "[{}] {} {} {project}{tags}\n{}",
            note.id,
            clock::day(note.updated_at),
            note.kind.name(),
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
        if !note.sources.is_empty() {
            let sources: Vec<String> = note.sources.iter().map(|id| id.to_string()).collect();
            text.push_str(&format!("\nsource: {}", sources.join(", ")));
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

pub fn tasks(tasks: &[StoredTask]) -> String {
    if tasks.is_empty() {
        return "no open tasks".to_owned();
    }
    let show_one = |task: &StoredTask| describe_task(task).join("\n");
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
    format!(
        "{state} since {}: {id}{}{key}",
        clock::local(due.since),
        due.what
    )
}

pub fn obligations(due_now: &[Due], open: &[Obligation]) -> String {
    let mut lines: Vec<String> = due_now.iter().map(due).collect();
    lines.extend(open.iter().map(|each| {
        let what = &each.what;
        let mut line = format!("{} {}: {}", each.id, what.kind.name(), what.what);
        for (name, value) in [
            ("for", &what.person),
            ("due", &what.due),
            ("key", &what.key),
        ] {
            if let Some(value) = value {
                line.push_str(&format!(", {name} {value}"));
            }
        }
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
