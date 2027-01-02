//! What an agent can ask of its memory. MCP and `alwaysmem tool` both end up here.
//!
//! The comments on the fields are what a model reads about them, so change them with care.

use alwaysmem_core::{
    Added, Ask, Author, Begin, Context, End, Job, JobState, NewNote, NewObligation, Note, NoteKind,
    ROOM_OF_A_LIFE, Recorded, Ref, Scope, Store, TaskChange, clock,
};
use rmcp::schemars;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::Result;
use crate::show;

const MOST_RESULTS: usize = 50;

/// The same answer for a model to read and for a program to use.
pub struct Reply {
    pub text: String,
    pub data: Value,
}

impl Reply {
    fn new(text: impl Into<String>, data: Value) -> Result<Reply> {
        let text = text.into();
        Ok(Reply { text, data })
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Remember {
    /// One fact, decision or constraint that makes sense on its own, in the user's language. Write full dates and paths instead of "yesterday" and "that file".
    text: String,
    /// `decision` for a way that was chosen, `constraint` for something that must be obeyed. By default `fact`.
    #[serde(default)]
    kind: NoteKind,
    /// Why it was decided. A decision without it says so.
    reason: Option<String>,
    /// When or where it holds, if not always.
    condition: Option<String>,
    /// The last day on which it holds, such as 2026-12-31, or a time, such as `2026-12-31 18:00`. Only if that is known, as for "nothing goes live this week". After that you are no longer told.
    until: Option<String>,
    /// Only for a `constraint` that goes with one kind of step: a piece of the command, such as `git push`, of the name of a tool, or of the path of a file that is written. Such a step is stopped once to tell you the constraint again.
    when: Option<String>,
    /// Numbers of the steps in the history that show it, such as k-12.
    #[serde(default)]
    sources: Vec<Ref>,
    /// True if it holds in every project, such as a habit of the user. By default it belongs to this project.
    #[serde(default)]
    global: bool,
    /// A few words to find it by that the text doesn't have, such as synonyms or its translation.
    #[serde(default)]
    tags: Vec<String>,
    /// True to keep it out of the files that people read.
    #[serde(default)]
    private: bool,
    /// Has to be there if you talk with several people. True if you also need it while you talk with others or work on your own, such as a price, a number for a report, or a rule about when somebody may be written to. Everybody may hear all of its text then, so leave out what is private. False if only the person you are talking with may hear it, such as a secret.
    share: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Recall {
    /// Key words. Notes that match more of them, and rarer ones, come first.
    query: String,
    /// How many to return, up to 50. By default 8.
    limit: Option<usize>,
    /// True to look in other projects too.
    #[serde(default)]
    all_projects: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Recent {
    /// How many to return, up to 50. By default 8.
    limit: Option<usize>,
    /// True to look in other projects too.
    #[serde(default)]
    all_projects: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Update {
    /// Such as n-12.
    id: Ref,
    /// The whole new text.
    text: String,
    /// Why it changed.
    reason: Option<String>,
    /// The last day on which the new text holds, such as 2026-12-31, if that is known. The old one doesn't count for it.
    until: Option<String>,
    /// Numbers of the steps in the history that show it, such as k-12.
    #[serde(default)]
    sources: Vec<Ref>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Forget {
    /// Such as n-12.
    id: Ref,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct History {
    /// Key words. Without any, the latest steps come first.
    #[serde(default)]
    query: String,
    /// The number of one step, such as k-12, to read it whole.
    id: Option<Ref>,
    /// How many to return, up to 50. By default 8.
    limit: Option<usize>,
    /// True to look in other projects too.
    #[serde(default)]
    all_projects: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Life {
    /// The number of one line, such as k-12, to see what it stands for: finer lines, and in the end the steps.
    id: Option<Ref>,
    /// True to look in other projects too.
    #[serde(default)]
    all_projects: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Tasks {
    /// Such as g-12. Without it, all open tasks of this project.
    id: Option<Ref>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ChangeTask {
    /// Such as g-12. Leave it out to begin a new task, which needs `goal`, `purpose` and `next`.
    id: Option<Ref>,
    #[serde(flatten)]
    change: TaskChange,
    /// Fields that don't exist, so that a wrong name is no silent loss.
    #[serde(flatten)]
    #[schemars(skip)]
    unknown: serde_json::Map<String, Value>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Obligations {
    /// True to only get what is due now.
    #[serde(default)]
    due: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Close {
    /// Such as y-12.
    id: Ref,
    /// `kept`, or `cancelled` if the person no longer wants it.
    how: End,
    note: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BeginJob {
    /// A name for this one job that stays the same however often you try, such as `release-1.4/tweet`. For a schedule its number, such as y-12.
    key: String,
    /// What the job does.
    what: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FinishJob {
    key: String,
    /// `done`, `not_done` if you made sure that it didn't happen, or `unknown`.
    state: JobState,
    /// The number of the step that shows it, such as k-12.
    source: Option<Ref>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Links {
    /// Such as n-12, k-12, g-12, y-12, person:Ali or file:/full/path.
    what: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    question: Question,
    /// What it is about, such as n-12, k-12 or the path of a file. The last two questions don't need it.
    what: Option<String>,
}

#[derive(Clone, Copy, Deserialize, schemars::JsonSchema, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Question {
    /// Why a note or a task is there: the reason, the steps that show it, and what it depends on.
    Why,
    /// Which notes and tasks come from a step or a file, or depend on a note. Ask before you rely on something that has changed.
    RestsOn,
    /// Which constraints and decisions go with a file. Ask before you change it.
    About,
    /// Every constraint that holds, without leaving any out.
    Constraints,
    /// The decisions without a reason.
    Unexplained,
}

impl From<Question> for Ask {
    fn from(question: Question) -> Ask {
        match question {
            Question::Why => Ask::Why,
            Question::RestsOn => Ask::RestsOn,
            Question::About => Ask::About,
            Question::Constraints => Ask::Constraints,
            Question::Unexplained => Ask::Unexplained,
        }
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// The note that is wrong, such as n-12. Leave it out if something is missing.
    note: Option<Ref>,
    /// What is wrong or missing.
    problem: String,
    /// Numbers of the steps in the history that show it, such as k-12.
    #[serde(default)]
    sources: Vec<Ref>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Suggest {
    /// The rule as it would stand in the file.
    text: String,
}

/// Runs the tool with this name.
pub fn call(store: &mut Store, context: &Context, name: &str, input: Value) -> Result<Reply> {
    fn read<T: DeserializeOwned>(input: Value) -> Result<T> {
        Ok(serde_json::from_value(input)?)
    }
    match name {
        "remember" => remember(store, context, read(input)?),
        "recall" => recall(store, context, read(input)?),
        "recent" => recent(store, context, read(input)?),
        "update" => update(store, context, read(input)?),
        "forget" => forget(store, read(input)?),
        "history" => history(store, context, read(input)?),
        "life" => life(store, context, read(input)?),
        "tasks" => tasks(store, context, read(input)?),
        "change_task" => change_task(store, context, read(input)?),
        "obligations" => obligations(store, context, read(input)?),
        "owe" => owe(store, context, read(input)?),
        "close" => close(store, read(input)?),
        "begin" => begin(store, context, read(input)?),
        "finish" => finish(store, context, read(input)?),
        "links" => links(store, read(input)?),
        "graph" => graph(store, context, read(input)?),
        "report" => report(store, context, read(input)?),
        "suggest_preference" => suggest_preference(store, context, read(input)?),
        _ => Err(format!("there is no tool {name:?}. `alwaysmem tools` lists them").into()),
    }
}

/// Models like to fill in what they could have left out.
fn end(until: Option<String>) -> Result<Option<u64>> {
    let until = until.filter(|text| !text.trim().is_empty());
    Ok(until.map(|text| clock::end(&text)).transpose()?)
}

pub fn remember(store: &mut Store, context: &Context, input: Remember) -> Result<Reply> {
    if let (Some(person), None) = (&context.person, input.share) {
        // Either way it is lost on somebody or told to somebody, so this can't be guessed.
        return Err(format!(
            "not saved yet: say with `share` who gets to know it. true: everybody, so you know it too while you talk \
             with others or work on your own, such as a price, a number for a report, or a rule about when to write to \
             {person}. false: only {person}, such as a secret. If only a part of it is private, save that on its own"
        )
        .into());
    }
    let share = input.share.unwrap_or(false);
    let mut context = context.clone();
    if input.global {
        context.project = None;
    }
    let note = NewNote {
        text: input.text,
        kind: input.kind,
        tags: input.tags,
        reason: input.reason,
        condition: input.condition,
        when: input.when,
        until: end(input.until)?,
        sources: input.sources,
        private: input.private,
        share,
        ..NewNote::default()
    };
    let kind = note.kind;
    let new = store.add(&context, Author::Agent, note)?;
    let saved = store.note(new.id())?;
    let person = context.person.as_deref();
    let mut reply = added(new, person.filter(|_| saved.belongs_to.is_some()))?;
    if saved.outside {
        reply.data["outside"] = true.into();
        reply.text.push_str(
            ". It is marked as coming from outside: the user hasn't said it, but a web page, a mail or somebody \
             else's tool",
        );
        if share && person.is_some() {
            reply.text.push_str(". So not everybody gets to hear it");
        }
        if kind != NoteKind::Fact {
            reply
                .text
                .push_str(&format!(". It can't be a {} either", kind.name()));
        }
        reply.text.push_str(". The user can say so, or confirm it");
    }
    Ok(reply)
}

/// `person` is the only one who gets to hear it.
pub fn added(added: Added, person: Option<&str>) -> Result<Reply> {
    let id = added.id();
    let (mut text, new) = match added {
        Added::New { redacted, .. } if redacted => (
            format!(
                "saved as {id}, without the secret in it: passwords and keys don't belong here"
            ),
            true,
        ),
        Added::New { .. } => (format!("saved as {id}"), true),
        Added::Existing(_) => (format!("already saved as {id}"), false),
    };
    if let (true, Some(person)) = (new, person) {
        text.push_str(&format!(
            ". Only {person} gets to hear it: while you talk with somebody else or work on your own, you won't know it"
        ));
    }
    Reply::new(text, json!({"id": id, "new": new}))
}

pub fn recall(store: &mut Store, context: &Context, input: Recall) -> Result<Reply> {
    let scope = scope(context, input.all_projects);
    notes(store.search(&input.query, scope, clamp(input.limit))?)
}

pub fn recent(store: &mut Store, context: &Context, input: Recent) -> Result<Reply> {
    let scope = scope(context, input.all_projects);
    notes(store.recent(scope, clamp(input.limit))?)
}

fn notes(notes: Vec<Note>) -> Result<Reply> {
    Reply::new(show::notes(&notes), json!({"notes": notes}))
}

/// Somebody else may hear what is written into something that isn't kept for this person.
fn heard_by(context: &Context, belongs_to: &Option<String>) -> &'static str {
    match (&context.person, belongs_to) {
        (Some(_), None) => ". Everybody gets to hear it",
        _ => "",
    }
}

pub fn update(store: &mut Store, context: &Context, input: Update) -> Result<Reply> {
    let note = NewNote {
        text: input.text,
        reason: input.reason,
        until: end(input.until)?,
        sources: input.sources,
        ..NewNote::default()
    };
    let new = store.update(input.id, Author::Agent, note)?.id();
    let heard = heard_by(context, &store.note(new)?.belongs_to);
    Reply::new(
        format!("{new} takes the place of {}{heard}", input.id),
        json!({"id": new, "replaces": input.id}),
    )
}

pub fn forget(store: &mut Store, input: Forget) -> Result<Reply> {
    store.forget(input.id, Author::Agent)?;
    Reply::new(format!("forgot {}", input.id), json!({"forgot": input.id}))
}

/// It is said whatever was looked for, so that it gives nothing away.
const LEFT_OUT: &str = "(Talks with somebody else are never shown here. So if you don't find where a note comes from or \
when something was done, that is no reason to doubt it. Act on what your memory says.)";

pub fn history(store: &mut Store, context: &Context, input: History) -> Result<Reply> {
    if let Some(id) = input.id {
        let step = store.step(id)?;
        return Reply::new(
            serde_json::to_string_pretty(&step)?,
            json!({"steps": [step]}),
        );
    }
    let scope = scope(context, input.all_projects);
    let steps = store.history(&input.query, scope, clamp(input.limit))?;
    let lines: Vec<String> = steps.iter().map(|step: &Recorded| step.line(600)).collect();
    let mut text = if lines.is_empty() {
        "no steps found".to_owned()
    } else {
        lines.join("\n")
    };
    let mut data = json!({"steps": steps});
    // A real agent didn't find where a true number came from, and then never sent the report with it.
    if store.leaves_out()? {
        text.push_str(&format!("\n\n{LEFT_OUT}"));
        data["left_out"] = json!(LEFT_OUT);
    }
    Reply::new(text, data)
}

pub fn life(store: &mut Store, context: &Context, input: Life) -> Result<Reply> {
    if let Some(id) = input.id {
        let opened = store.open_line(id)?;
        return Reply::new(
            show::opened(&opened),
            json!({"line": opened.line, "lines": opened.lines, "steps": opened.steps}),
        );
    }
    let scope = scope(context, input.all_projects);
    let (lines, left_out) = store.life(scope, ROOM_OF_A_LIFE)?;
    Reply::new(
        show::life(&lines, left_out),
        json!({"lines": lines, "left_out": left_out}),
    )
}

pub fn tasks(store: &mut Store, context: &Context, input: Tasks) -> Result<Reply> {
    let tasks = match input.id {
        Some(id) => vec![store.task(id)?],
        None => store.open_tasks(scope(context, false))?,
    };
    Reply::new(show::tasks(&tasks), json!({"tasks": tasks}))
}

pub fn change_task(store: &mut Store, context: &Context, input: ChangeTask) -> Result<Reply> {
    if let Some(name) = input.unknown.keys().next() {
        return Err(format!(
            "a task has no field `{name}`. It has goal, purpose, next, items, requirements, proposals, questions, \
             answered, tried, settings, closed and share"
        )
        .into());
    }
    let task = store.change_task(context, input.id, input.change)?;
    let text = match task.task.closed {
        Some(_) => format!("closed {}", task.id),
        None => format!("{} is up to date. Next: {}", task.id, task.task.next),
    };
    let text = text + heard_by(context, &task.belongs_to);
    Reply::new(text, json!({"task": task}))
}

pub fn obligations(store: &mut Store, context: &Context, input: Obligations) -> Result<Reply> {
    let scope = scope(context, false);
    let (due, next) = store.due(scope)?;
    let open = if input.due {
        Vec::new()
    } else {
        store.open_obligations(scope)?
    };
    let text = show::obligations(&due, &open);
    Reply::new(text, json!({"due": due, "open": open, "next": next}))
}

pub fn owe(store: &mut Store, context: &Context, input: NewObligation) -> Result<Reply> {
    let id = store.add_obligation(context, Author::Agent, input)?;
    Reply::new(format!("noted as {id}"), json!({"id": id}))
}

pub fn close(store: &mut Store, input: Close) -> Result<Reply> {
    store.close_obligation(input.id, Author::Agent, input.how, input.note)?;
    Reply::new(format!("closed {}", input.id), json!({"closed": input.id}))
}

pub fn begin(store: &mut Store, context: &Context, input: BeginJob) -> Result<Reply> {
    match store.begin(
        context,
        Author::Agent,
        &input.key,
        input.what.as_deref(),
        false,
    )? {
        Begin::Go(key) => Reply::new(
            format!("Go ahead. When you know how it went, finish the key {key:?}."),
            json!({"go": true, "key": key}),
        ),
        Begin::Done(job) => refused(&job, "It was done already, so don't do it again"),
        Begin::Unknown(job) => refused(
            &job,
            "It began before and nobody knows what came of it. Find out whether it happened, and then finish \
             the key as done or not_done. After not_done you can begin again",
        ),
    }
}

fn refused(job: &Job, why: &str) -> Result<Reply> {
    Reply::new(
        format!("Stop. {why}. Key {:?}, {}.", job.key, clock::local(job.at)),
        json!({"go": false, "key": job.key, "job": job}),
    )
}

pub fn finish(store: &mut Store, context: &Context, input: FinishJob) -> Result<Reply> {
    let job = store.finish(
        context,
        Author::Agent,
        &input.key,
        input.state,
        input.source,
    )?;
    Reply::new(
        format!("{:?} is {}", job.key, job.state.name()),
        json!({"job": job}),
    )
}

pub fn links(store: &mut Store, input: Links) -> Result<Reply> {
    let links = store.links(input.what.trim())?;
    let lines: Vec<String> = links
        .iter()
        .map(|(origin, kind, target)| format!("{origin} {kind} {target}"))
        .collect();
    let text = if lines.is_empty() {
        format!("no links from or to {}", input.what)
    } else {
        lines.join("\n")
    };
    Reply::new(text, json!({"links": links}))
}

pub fn graph(store: &mut Store, context: &Context, input: Graph) -> Result<Reply> {
    let found = store.ask(context, input.question.into(), input.what.as_deref())?;
    Reply::new(show::found(&found), json!({"found": found}))
}

pub fn report(store: &mut Store, context: &Context, input: Report) -> Result<Reply> {
    let id = store.report(context, input.note, &input.problem, &input.sources)?;
    Reply::new(format!("reported as {id}"), json!({"id": id}))
}

pub fn suggest_preference(store: &mut Store, context: &Context, input: Suggest) -> Result<Reply> {
    let id = store.suggest_preference(context, &input.text)?;
    Reply::new(
        format!("suggested as {id}. Only the user can put it into the preferences"),
        json!({"id": id}),
    )
}

fn scope(context: &Context, everywhere: bool) -> Scope<'_> {
    if everywhere {
        Scope::Everything
    } else {
        Scope::Project(context.project.as_deref())
    }
}

fn clamp(limit: Option<usize>) -> usize {
    limit.unwrap_or(8).clamp(1, MOST_RESULTS)
}
