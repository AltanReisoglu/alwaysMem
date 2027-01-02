//! `alwaysmem`: memory that outlives a session, for people at a terminal and for any agent.

mod exam;
mod hook;
mod http;
mod mcp;
mod model;
mod once;
mod replay;
mod show;
mod tools;
mod watch;

use std::env;
use std::io::{self, Read, Write};
use std::net::IpAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use alwaysmem_core::{
    Author, Context, EraseRequest, Hints, Input, JobState, Listener, Moment, NewNote, NoteKind,
    Ref, Rule, Scope, Store, clock, ontology,
};
use clap::{Parser, Subcommand, ValueEnum};
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Parser)]
#[command(
    version,
    about = "Memory that outlives a session, for you and for your agents"
)]
struct Arguments {
    /// The folder that holds the memory [default: $XDG_DATA_HOME/alwaysmem or ~/.local/share/alwaysmem]
    #[arg(long, env = "ALWAYSMEM_DIR", global = true)]
    dir: Option<PathBuf>,
    /// The project [default: the Git repository or folder that we are in]
    #[arg(long, env = "ALWAYSMEM_PROJECT", global = true)]
    project: Option<String>,
    /// Who an agent is talking with, if it talks with several people. Without it, agents only hear what is for
    /// everybody, and you see everything
    #[arg(long, env = "ALWAYSMEM_PERSON", global = true)]
    person: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Save a note for this project
    Add {
        text: String,
        #[arg(short, long, value_enum, default_value_t = KindArgument::Fact)]
        kind: KindArgument,
        /// Why it was decided
        #[arg(short, long)]
        reason: Option<String>,
        /// Tell a constraint again right before a step that does this, such as "git push"
        #[arg(short, long)]
        when: Option<String>,
        /// The last day on which it holds, such as 2026-12-31, or a time, such as "2026-12-31 18:00"
        #[arg(short, long)]
        until: Option<String>,
        /// A word to find it by. Repeat it for more
        #[arg(short, long = "tag")]
        tags: Vec<String>,
        /// Save it for every project
        #[arg(short, long)]
        global: bool,
        /// Keep it out of the files that are made for reading
        #[arg(long)]
        private: bool,
        /// Tell it to everybody, and not just to `--person`
        #[arg(long)]
        share: bool,
    },
    /// Find notes of this project and global ones
    Search {
        query: String,
        #[arg(short, long, default_value_t = 8)]
        limit: usize,
        /// Look in every project
        #[arg(short, long)]
        all: bool,
    },
    /// Show the latest notes
    List {
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
        /// Look in every project
        #[arg(short, long)]
        all: bool,
    },
    /// Correct a note. The old text stays behind the new one
    Update {
        id: Ref,
        text: String,
        /// The last day on which the new text holds, such as 2026-12-31
        #[arg(short, long)]
        until: Option<String>,
    },
    /// Say that a note is true although it came from outside, such as from a web page or a mail
    Confirm { id: Ref },
    /// Hide a note. Its text stays on disk until `erase`
    Forget { id: Ref },
    /// Search the raw record of what agents did
    History {
        #[arg(default_value = "")]
        query: String,
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
        /// Look in every project
        #[arg(short, long)]
        all: bool,
    },
    /// Show what happened so far, the older the coarser, or what one of these lines stands for
    Life {
        /// Such as k-12
        id: Option<Ref>,
        /// Look in every project
        #[arg(short, long)]
        all: bool,
    },
    /// Show where the open tasks stand
    Tasks,
    /// Show what is due, and end with status 0 if something is, or 1 if nothing is
    Due {
        /// Also show what isn't due yet
        #[arg(short, long)]
        all: bool,
        /// Print JSON, with the time to look again in `next`
        #[arg(long)]
        json: bool,
    },
    /// Run a command that must not run twice, such as `alwaysmem once report/2026-12 -- ./send.sh`
    Once {
        key: String,
        /// Run it even if it was done before
        #[arg(long)]
        again: bool,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Say what came of a job with a key
    Job { key: String, state: StateArgument },
    /// Show what something is linked to, such as n-12 or file:/full/path
    Links { what: String },
    /// Answer one of five questions about how things go together, without a model
    Graph {
        question: tools::Question,
        /// What it is about, such as n-12, k-12 or the path of a file. The last two questions don't need it
        what: Option<String>,
    },
    /// Destroy texts for good, after showing what will be gone
    Erase {
        /// Such as n-12, k-12, g-12 or y-12
        what: Vec<Ref>,
        /// Everything that has this text in it
        #[arg(short, long)]
        matching: Option<String>,
        /// All notes that were forgotten or replaced
        #[arg(short, long)]
        forgotten: bool,
        /// Don't ask
        #[arg(short, long)]
        yes: bool,
    },
    /// Show where the memory is, what it couldn't read, and what waits for you
    Status,
    /// Show the kinds of things and links that the memory knows
    Ontology,
    /// Show how often the memory spoke up on its own, and what came of it
    Hints,
    /// A second agent that reads along: turn it on or off, or see what it does
    Watch {
        #[command(subcommand)]
        command: watch::WatchCommand,
    },
    /// Show where the memory would have spoken up in a recorded run. It changes no memory
    Replay(replay::Replay),
    /// See how much of recorded runs can still be answered from the notes that a model took. It asks models, and that
    /// costs money
    Exam(exam::Exam),
    /// Tell the memory about a moment in an agent's life. Takes JSON on standard input, and answers with JSON
    Agent { moment: MomentArgument },
    /// Run one of the tools for agents. Takes its input as JSON, here or on standard input, and answers with JSON
    Tool { name: String, input: Option<String> },
    /// List the tools for agents as JSON, in the form that model APIs take
    Tools,
    /// Serve the tools over MCP, on standard input and output
    Serve,
    /// Serve `agent` and `tool` over HTTP, for agents that can't start a program. Whoever asks needs the key in the
    /// folder of the memory
    Http {
        #[arg(long, default_value_t = 7077)]
        port: u16,
        /// By default only this computer can ask. A container needs another address, such as 0.0.0.0
        #[arg(long, default_value = "127.0.0.1")]
        address: IpAddr,
    },
    /// Answer a hook of Claude Code
    Hook,
}

#[derive(Clone, Copy, ValueEnum)]
enum KindArgument {
    Fact,
    Decision,
    Constraint,
}

#[derive(Clone, Copy, ValueEnum)]
enum StateArgument {
    Done,
    NotDone,
    Unknown,
}

#[derive(Clone, Copy, ValueEnum)]
enum MomentArgument {
    /// The agent starts, or its context was cut
    Wake,
    /// Somebody wrote to the agent
    Message,
    /// The agent is about to use a tool
    Before,
    /// The tool has ended
    After,
    /// The agent has answered
    End,
}

fn main() -> ExitCode {
    let arguments = Arguments::parse();
    let is_due = matches!(arguments.command, Command::Due { .. });
    match run(arguments) {
        Ok(status) => status,
        Err(error) => {
            eprintln!("alwaysmem: {error}");
            ExitCode::from(if is_due { 2 } else { 1 })
        }
    }
}

fn run(arguments: Arguments) -> Result<ExitCode> {
    // The second agent may ask an agent that has hooks of ours itself. What goes on there is none of our business.
    if env::var_os(model::ASKING).is_some() {
        match arguments.command {
            Command::Hook => return Ok(ExitCode::SUCCESS),
            Command::Agent { .. } => {
                println!("{}", json!({"context": "", "allow": true}));
                return Ok(ExitCode::SUCCESS);
            }
            _ => {}
        }
    }
    let directory = arguments.dir;
    if let Command::Exam(exam) = &arguments.command {
        let directory = directory.map_or_else(default_directory, Ok)?;
        exam::run(&watch::Settings::read(&directory)?, exam)?;
        return Ok(ExitCode::SUCCESS);
    }
    if let Command::Replay(asked) = &arguments.command {
        let settings = match asked.watch {
            true => Some(watch::Settings::read(
                &directory.map_or_else(default_directory, Ok)?,
            )?),
            false => None,
        };
        replay::run(asked, settings.as_ref(), hints()?)?;
        return Ok(ExitCode::SUCCESS);
    }
    let open = || open(directory);
    // The hooks and `agent` answer even if the memory can't be opened.
    if matches!(arguments.command, Command::Hook) {
        if let Some(answer) = hook::answer(
            open,
            arguments.project,
            arguments.person,
            &standard_input()?,
        ) {
            println!("{answer}");
        }
        return Ok(ExitCode::SUCCESS);
    }
    let project = arguments.project.or_else(|| project_at(None));
    match arguments.command {
        Command::Agent { moment } => {
            let moment = match moment {
                MomentArgument::Wake => Moment::Wake,
                MomentArgument::Message => Moment::Message,
                MomentArgument::Before => Moment::Before,
                MomentArgument::After => Moment::After,
                MomentArgument::End => Moment::End,
            };
            let text = standard_input()?;
            let (answer, error) = answer(open, project, arguments.person, moment, &text);
            println!("{answer}");
            return error.map_or(Ok(ExitCode::SUCCESS), Err);
        }
        Command::Http { port, address } => {
            // Whoever asks is served from the same folder, whatever happens to the variables in the meantime.
            let directory = open()?.directory().to_owned();
            http::serve(&directory, address, port)?;
            return Ok(ExitCode::SUCCESS);
        }
        Command::Tools => {
            println!("{}", serde_json::to_string_pretty(&mcp::describe())?);
            return Ok(ExitCode::SUCCESS);
        }
        Command::Ontology => {
            print!("{}", ontology::markdown());
            return Ok(ExitCode::SUCCESS);
        }
        _ => {}
    }

    let mut store = open()?;
    for place in store.damaged()? {
        eprintln!("alwaysmem: skipping what can't be read: {place}");
    }
    let context = Context {
        project,
        person: arguments
            .person
            .filter(|person| !person.trim().is_empty())
            .map(|person| person.trim().to_owned()),
        ..Context::default()
    };
    let is_agent = matches!(arguments.command, Command::Tool { .. } | Command::Serve);
    if is_agent || context.person.is_some() {
        store.set_listener(Listener::Person(context.person.clone()));
    }
    let scope = |all| {
        if all {
            Scope::Everything
        } else {
            Scope::Project(context.project.as_deref())
        }
    };
    let mut status = ExitCode::SUCCESS;
    match arguments.command {
        Command::Add {
            text,
            kind,
            reason,
            when,
            until,
            tags,
            global,
            private,
            share,
        } => {
            let note = NewNote {
                text,
                kind: match kind {
                    KindArgument::Fact => NoteKind::Fact,
                    KindArgument::Decision => NoteKind::Decision,
                    KindArgument::Constraint => NoteKind::Constraint,
                },
                reason,
                when,
                until: until.map(|text| clock::end(&text)).transpose()?,
                tags,
                private,
                share,
                ..NewNote::default()
            };
            let mut context = context;
            if global {
                context.project = None;
            }
            let person = context.person.as_deref().filter(|_| !share);
            let added = store.add(&context, Author::User, note)?;
            println!("{}", tools::added(added, person)?.text);
        }
        Command::Search { query, limit, all } => {
            println!("{}", show::notes(&store.search(&query, scope(all), limit)?));
        }
        Command::List { limit, all } => {
            println!("{}", show::notes(&store.recent(scope(all), limit)?));
        }
        Command::Update { id, text, until } => {
            let note = NewNote {
                text,
                until: until.map(|text| clock::end(&text)).transpose()?,
                ..NewNote::default()
            };
            let new = store.update(id, Author::User, note)?.id();
            println!("{new} takes the place of {id}");
        }
        Command::Confirm { id } => {
            let new = store.confirm(id)?;
            println!("{new} takes the place of {id}, as something that you say");
        }
        Command::Forget { id } => {
            store.forget(id, Author::User)?;
            println!("forgot {id}");
        }
        Command::History { query, limit, all } => {
            let steps = store.history(&query, scope(all), limit)?;
            for step in &steps {
                println!("{}", step.line(400));
            }
            if steps.is_empty() {
                println!("no steps found");
            }
        }
        Command::Life { id: Some(id), .. } => println!("{}", show::opened(&store.open_line(id)?)),
        Command::Life { id: None, all } => {
            let (lines, left_out) = store.life(scope(all), usize::MAX)?;
            println!("{}", show::life(&lines, left_out));
        }
        Command::Tasks => println!("{}", show::tasks(&store.open_tasks(scope(false))?)),
        Command::Due { all, json } => {
            let (due, next) = store.due(scope(false))?;
            let open = if all {
                store.open_obligations(scope(false))?
            } else {
                Vec::new()
            };
            if json {
                println!("{}", json!({"due": due, "open": open, "next": next}));
            } else if !due.is_empty() || !open.is_empty() {
                println!("{}", show::obligations(&due, &open));
            }
            if due.is_empty() {
                status = ExitCode::from(1);
            }
        }
        Command::Once {
            key,
            again,
            command,
        } => status = once::run(&mut store, &context, &key, again, &command)?,
        Command::Job { key, state } => {
            let state = match state {
                StateArgument::Done => JobState::Done,
                StateArgument::NotDone => JobState::NotDone,
                StateArgument::Unknown => JobState::Unknown,
            };
            let job = store.finish(&context, Author::User, &key, state, None)?;
            println!("{:?} is {}", job.key, job.state.name());
        }
        Command::Links { what } => {
            for (origin, kind, target) in store.links(&what)? {
                println!("{origin} {kind} {target}");
            }
        }
        Command::Graph { question, what } => {
            let found = store.ask(&context, question.into(), what.as_deref())?;
            println!("{}", show::found(&found));
        }
        Command::Erase {
            what,
            matching,
            forgotten,
            yes,
        } => {
            let request = EraseRequest {
                what,
                matching,
                forgotten,
            };
            return erase(&mut store, &request, yes);
        }
        Command::Status => show_status(&mut store)?,
        Command::Hints => println!("{}", show::effects(&store.effects()?)),
        Command::Watch { command } => watch::run(&mut store, &command)?,
        Command::Tool { name, input } => {
            let input = match input {
                Some(input) => input,
                None => standard_input()?,
            };
            let reply = tools::call(&mut store, &context, &name, read_json(&input)?)?;
            println!("{}", reply.data);
        }
        Command::Serve => {
            mcp::serve(store, context)?;
            return Ok(status);
        }
        Command::Hook
        | Command::Http { .. }
        | Command::Agent { .. }
        | Command::Replay(_)
        | Command::Exam(_)
        | Command::Tools
        | Command::Ontology => {
            unreachable!("they were handled above")
        }
    }
    for told in store.refresh()? {
        eprintln!("alwaysmem: {told}");
    }
    Ok(status)
}

/// Answers an agent. It always gets JSON, and it may always go on, unless we can't tell whether a job with a key was
/// done before. If something went wrong, that comes with it.
fn answer(
    open: impl FnOnce() -> Result<Store>,
    project: Option<String>,
    person: Option<String>,
    moment: Moment,
    text: &str,
) -> (Value, Option<Box<dyn std::error::Error>>) {
    let answer = || -> Result<Value> {
        let mut input: Input = serde_json::from_value(read_json(text)?)?;
        input.project = input.project.or(project);
        input.person = input.person.or(person);
        let mut store = open()?;
        let trouble = watch::attend(&mut store).err();
        let mut answer = serde_json::to_value(store.moment(moment, input)?)?;
        if matches!(moment, Moment::Wake | Moment::End) {
            let mut told = store.refresh()?;
            told.extend(trouble.map(|error| format!("the second agent isn't there: {error}")));
            if !told.is_empty() {
                answer["told"] = json!(told);
            }
        }
        Ok(answer)
    };
    match answer() {
        Ok(answer) => (answer, None),
        Err(error) => {
            let has_key = moment == Moment::Before && text.contains("\"key\"");
            let mut answer = json!({"context": "", "allow": !has_key, "error": error.to_string()});
            if has_key {
                answer["reason"] =
                    "the memory can't tell whether this job was done before, so don't do it now"
                        .into();
            }
            (answer, Some(error))
        }
    }
}

fn erase(store: &mut Store, request: &EraseRequest, yes: bool) -> Result<ExitCode> {
    let plan = store.plan_erase(request)?;
    println!("These texts will be destroyed, and nothing can bring them back:");
    for (id, line) in &plan.events {
        println!("  k-{id} {line}");
    }
    let list = |refs: &[Ref]| {
        refs.iter()
            .map(Ref::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    if !plan.withdrawn.is_empty() {
        println!(
            "Nothing else shows these notes to be true, so agents won't get them any more: {}",
            list(&plan.withdrawn)
        );
    }
    if !plan.kept.is_empty() {
        println!(
            "These notes in use say the same and stay. Name them too to erase them: {}",
            list(&plan.kept)
        );
    }
    if !plan.keys.is_empty() {
        println!(
            "Nobody will remember these jobs, so they could be done once more: {}",
            plan.keys.join(", ")
        );
    }
    println!(
        "Copies outside of {} stay: the agent's own transcripts, backups, and what was sent to a model.",
        store.directory().display()
    );
    if !yes {
        print!("Erase? [y/N] ");
        io::stdout().flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        if !["y", "yes", "e", "evet"].contains(&answer.trim().to_lowercase().as_str()) {
            println!("nothing was erased");
            return Ok(ExitCode::from(1));
        }
    }
    for left in store.erase(&plan)? {
        eprintln!("alwaysmem: {left}");
    }
    println!("erased {} texts", plan.events.len());
    Ok(ExitCode::SUCCESS)
}

fn show_status(store: &mut Store) -> Result<()> {
    println!("memory: {}", store.directory().display());
    println!(
        "notes: {}",
        store.recent(Scope::Everything, usize::MAX)?.len()
    );
    println!("open tasks: {}", store.open_tasks(Scope::Everything)?.len());
    println!("due: {}", store.due(Scope::Everything)?.0.len());
    println!("preferences: {}", store.preferences_path().display());
    for rule in store.preferences_with_steps() {
        match rule.problem {
            None => println!("told again before `{}`: {}", rule.when, rule.text),
            Some(problem) => println!("never told again: {}, because {problem}", rule.text),
        }
    }
    for (id, text) in store.suggestions()? {
        println!("an agent suggests ({id}): {text}");
    }
    for note in store.withdrawn()? {
        println!(
            "withdrawn, since its sources were erased: {} {}",
            note.id, note.text
        );
    }
    Ok(())
}

fn open(directory: Option<PathBuf>) -> Result<Store> {
    let directory = match directory {
        Some(directory) => directory,
        None => default_directory()?,
    };
    // Lets a test live through a month in a minute. With a `+` the clock goes on, so far ahead of the real one.
    let clock: clock::Clock = match env::var("ALWAYSMEM_NOW") {
        Ok(now) => {
            let time: u64 = now
                .parse()
                .map_err(|_| "ALWAYSMEM_NOW has to be in milliseconds since 1970")?;
            let system = clock::system();
            match now.starts_with('+') {
                true => Box::new(move || system() + time),
                false => Box::new(move || time),
            }
        }
        Err(_) => clock::system(),
    };
    let mut store = Store::open_with(directory, clock)?;
    store.set_hints(hints()?);
    Ok(store)
}

/// Some agents notice a part of this on their own, and comparing needs runs without hints.
fn hints() -> Result<Hints> {
    let mut hints = Hints::default();
    if let Ok(number) = env::var("ALWAYSMEM_HIDE_ONE_IN") {
        hints.hide_one_in = number
            .parse()
            .map_err(|_| "ALWAYSMEM_HIDE_ONE_IN has to be a number, and 0 hides nothing")?;
    }
    if let Ok(rules) = env::var("ALWAYSMEM_SKIP_HINTS") {
        hints.skip = match rules.trim() {
            "" => Vec::new(),
            "all" => Rule::ALL.to_vec(),
            rules => rules
                .split(',')
                .map(str::parse)
                .collect::<std::result::Result<_, _>>()
                .map_err(|error| format!("ALWAYSMEM_SKIP_HINTS: {error}"))?,
        };
    }
    Ok(hints)
}

fn standard_input() -> Result<String> {
    let mut text = String::new();
    io::stdin().read_to_string(&mut text)?;
    Ok(text)
}

/// Nothing at all is as good as `{}`.
fn read_json(text: &str) -> Result<Value> {
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(text).map_err(|error| format!("the input is no JSON: {error}").into())
}

fn default_directory() -> Result<PathBuf> {
    let absolute = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let data = absolute("XDG_DATA_HOME").or_else(|| Some(absolute("HOME")?.join(".local/share")));
    Ok(data
        .ok_or("set ALWAYSMEM_DIR, since HOME isn't set")?
        .join("alwaysmem"))
}

/// The root of the Git repository around a folder, or else the folder itself.
fn project_at(folder: Option<PathBuf>) -> Option<String> {
    let start = env::var_os("CLAUDE_PROJECT_DIR")
        .map(PathBuf::from)
        .or(folder)
        .or_else(|| env::current_dir().ok())?;
    let start = start.canonicalize().ok()?;
    let root = start
        .ancestors()
        .find(|folder| folder.join(".git").exists())
        .unwrap_or(&start);
    Some(root.to_string_lossy().into_owned())
}
