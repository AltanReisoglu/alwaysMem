//! What one line of the log says.
//!
//! A line is only an envelope: numbers, kinds and links. Every text that somebody wrote is in a content file
//! of its own, so that erasing it never has to touch the log.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ontology::LinkKind;
use crate::preferences::fnv;
use crate::redact;
use crate::reflex::Hint;
use crate::store::shorten;
use crate::watch::Look;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The agent woke up, or its context was cut.
    Wake,
    /// Somebody wrote to the agent.
    Message,
    /// The agent is about to do something.
    Before,
    /// What came of it.
    After,
    /// The agent ended its turn.
    End,
    Note,
    Forget,
    /// The agent says that a note is wrong, or that something is missing.
    Report,
    Task,
    Obligation,
    /// A step in the life of a job with a key.
    Job,
    /// Times of a schedule that passed while nobody was there, and were told to the agent.
    Missed,
    /// The user changed the preferences file.
    Preferences,
    /// The agent would like a change to the preferences.
    Suggestion,
    /// The second agent read what the first one did.
    Look,
    /// A line about a stretch of the life of the agent.
    Life,
    Erase,
    Import,
}

impl Kind {
    /// The steps of an agent, as opposed to what is known because of them.
    pub fn is_step(self) -> bool {
        matches!(
            self,
            Kind::Wake | Kind::Message | Kind::Before | Kind::After | Kind::End
        )
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Wake => "wake",
            Kind::Message => "message",
            Kind::Before => "before",
            Kind::After => "after",
            Kind::End => "end",
            Kind::Note => "note",
            Kind::Forget => "forget",
            Kind::Report => "report",
            Kind::Task => "task",
            Kind::Obligation => "obligation",
            Kind::Job => "job",
            Kind::Missed => "missed",
            Kind::Preferences => "preferences",
            Kind::Suggestion => "suggestion",
            Kind::Look => "look",
            Kind::Life => "life",
            Kind::Erase => "erase",
            Kind::Import => "import",
        }
    }
}

/// Who wrote it. This decides how far to trust it, so the code sets it and never a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Author {
    User,
    Agent,
    /// The output of a tool.
    Tool,
    /// The second agent, which reads along.
    Watcher,
    /// alwaysMem itself.
    Code,
}

impl Author {
    pub fn name(self) -> &'static str {
        match self {
            Author::User => "user",
            Author::Agent => "agent",
            Author::Tool => "tool",
            Author::Watcher => "watcher",
            Author::Code => "code",
        }
    }
}

/// The number of something in memory, such as `n-12`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ref {
    Event(u64),
    Note(u64),
    Task(u64),
    Obligation(u64),
}

impl fmt::Display for Ref {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ref::Event(number) => write!(f, "k-{number}"),
            Ref::Note(number) => write!(f, "n-{number}"),
            Ref::Task(number) => write!(f, "g-{number}"),
            Ref::Obligation(number) => write!(f, "y-{number}"),
        }
    }
}

impl FromStr for Ref {
    type Err = String;

    /// Also reads `m12`, as the first version wrote its notes.
    fn from_str(text: &str) -> Result<Ref, String> {
        let wrong = || format!("{text:?} is no number. They look like n-12, k-12, g-12 or y-12");
        let text = text.trim();
        let kind = text.chars().next().ok_or_else(wrong)?;
        let rest = &text[kind.len_utf8()..];
        let digits = rest.strip_prefix('-').unwrap_or(rest);
        if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(wrong());
        }
        let number = digits.parse().map_err(|_| wrong())?;
        match kind {
            'k' => Ok(Ref::Event(number)),
            'n' | 'm' => Ok(Ref::Note(number)),
            'g' => Ok(Ref::Task(number)),
            'y' => Ok(Ref::Obligation(number)),
            _ => Err(wrong()),
        }
    }
}

impl Serialize for Ref {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Ref {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Ref, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

impl schemars::JsonSchema for Ref {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Ref".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({"type": "string", "pattern": "^[kngym]-?[0-9]+$"})
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub link: LinkKind,
    pub to: Ref,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Envelope {
    pub id: u64,
    /// In milliseconds since 1970.
    pub at: u64,
    pub kind: Kind,
    pub by: Author,
    /// What the event creates or changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<Ref>,
    /// Whether the step went well, if somebody could tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    /// What the agent got to see with this step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown: Vec<Ref>,
    /// What would have fitted too, but had no room.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<Ref>,
    /// The events whose texts are to be gone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub erased: Vec<Ref>,
    /// Why the agent was told something that it didn't ask for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<Hint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Look>,
    /// The version of the memory that the agent worked with, `s-1` and up. Only the gate will raise it.
    pub version: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// The name of the content file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

/// Where something happened. An agent that doesn't say gets by without.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    /// The folder of the project, or any other name for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The name of the agent, when several share a project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// Who the agent is talking with, when there are several people: a name or a number that stays the same. It can
    /// also stand for a group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// Who of the group has written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
}

impl Context {
    /// What keeps the steps of one run apart from those of others.
    pub(crate) fn run(&self) -> String {
        let part = |part: &Option<String>| part.clone().unwrap_or_default();
        let mut run = format!(
            "{}\n{}\n{}",
            part(&self.project),
            part(&self.session),
            part(&self.agent)
        );
        if let Some(person) = &self.person {
            run.push('\n');
            run.push_str(person);
        }
        run
    }

    /// The same, in less room.
    pub(crate) fn run_number(&self) -> i64 {
        fnv(&self.run()).cast_signed()
    }
}

/// What a content file holds.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Body {
    #[serde(flatten)]
    pub context: Context,
    pub data: Value,
}

/// An event before it has a number and a time.
pub(crate) struct Draft {
    pub kind: Kind,
    pub by: Author,
    pub subject: Option<Ref>,
    pub ok: Option<bool>,
    pub links: Vec<Link>,
    pub shown: Vec<Ref>,
    pub held: Vec<Ref>,
    pub erased: Vec<Ref>,
    pub hint: Option<Hint>,
    pub look: Option<Look>,
    pub private: bool,
    pub body: Option<Body>,
    /// Whether a secret was taken out of the text, once somebody has looked.
    pub redacted: Option<bool>,
}

impl Draft {
    pub fn new(kind: Kind, by: Author) -> Draft {
        Draft {
            kind,
            by,
            subject: None,
            ok: None,
            links: Vec::new(),
            shown: Vec::new(),
            held: Vec::new(),
            erased: Vec::new(),
            hint: None,
            look: None,
            private: false,
            body: None,
            redacted: None,
        }
    }

    pub fn about(mut self, subject: Ref) -> Draft {
        self.subject = Some(subject);
        self
    }

    pub fn body(mut self, context: &Context, data: &impl Serialize) -> Draft {
        let data = serde_json::to_value(data).expect("the data is strings, numbers and lists");
        self.body = Some(Body {
            context: context.clone(),
            data,
        });
        self
    }

    /// Makes the data what it will be on the disk, and gives it.
    pub fn clean(&mut self) -> &Value {
        static NOTHING: Value = Value::Null;
        let Some(body) = &mut self.body else {
            self.redacted = Some(false);
            return &NOTHING;
        };
        if self.redacted.is_none() {
            self.redacted = Some(redact::value(&mut body.data));
            shorten(&mut body.data);
        }
        &body.data
    }

    pub fn links(mut self, link: LinkKind, to: impl IntoIterator<Item = Ref>) -> Draft {
        for to in to {
            let new = Link { link, to };
            if !self.links.contains(&new) {
                self.links.push(new);
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        for (text, wanted) in [
            ("k-1", Ref::Event(1)),
            ("n-12", Ref::Note(12)),
            ("m12", Ref::Note(12)),
            ("g7", Ref::Task(7)),
            (" y-3 ", Ref::Obligation(3)),
        ] {
            let read: Ref = text.parse().unwrap();
            assert_eq!(read, wanted);
            assert_eq!(read.to_string().parse(), Ok(wanted));
        }
        for text in ["", "n", "n-", "x-1", "n--1", "n-+1", "12", "ş-1"] {
            assert!(text.parse::<Ref>().is_err(), "{text}");
        }
    }
}
