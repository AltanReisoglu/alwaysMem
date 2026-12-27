//! What of a talk with one person may be told to everybody. By default nothing of it is.
//!
//! The owner names topics, and a person can ask to tell everybody. A model says for each message what it is about, and
//! what in it is private. The code has the last word, and only ever closes: a message with one private thing in it
//! stays private as a whole, and so does everything that rests on it.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::event::{Kind, Ref};
use crate::redact;
use crate::search::{one_line, wanted, words};
use crate::trace::Recorded;

/// What the owner has opened.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Open {
    /// Such as `prices`. Without any, only what a person asks to tell everybody is told.
    pub topics: Vec<String>,
    /// Whose word counts for everybody. Empty means everybody's, which lets a stranger change a price.
    pub from: Vec<String>,
}

const OTHER: &str = "something else";

pub(crate) const SYSTEM: &str = "Who hears it. The agent talks with several people. What you write is told only to the \
person or group named below, unless a message may be told to everybody. So judge each new message of a person in \
`messages`, as its words stand:
- `about`: every topic of the message. The topics in the list are open to everybody. If prices are one of them, then \
\"coffee is 95 now\" is about prices and about nothing else. Whatever isn't about one of them is `something else`.
- `private`: what in the message others shouldn't hear, in a few words, such as health, money troubles, debts, family, \
feelings, plans, surprises, opinions about others, passwords, what something costs the owner, and why somebody does \
something. What is about an open topic isn't private, and neither is what the person asks to tell everybody. Leave it \
empty if there is nothing else.
- `tell_everybody`: whether the person says in this very message that everybody may or should know it.
`is_private` of a note is true if the note says any of what others shouldn't hear. If a message holds something for \
everybody and something private, write two notes, and give no private reason in the first one. What is told can't be \
taken back, so when in doubt it is private.\n\n";

/// Whoever says one of these doesn't want it told, whatever a model makes of it. Folded, and each one whole.
const HUSH: &[&str] = &[
    "anlatma",
    "anlatmayin",
    "aramizda",
    "bahsetme",
    "bahsetmeyin",
    "belli etme",
    "bilmesin",
    "bilmemeli",
    "duymasin",
    "duymamali",
    "gizli",
    "gizlice",
    "kimse",
    "kimseye",
    "mahrem",
    "ozel olarak",
    "sakli",
    "sir",
    "sirri",
    "sirrim",
    "soyleme",
    "soylemeyin",
    "surpriz",
    "surprizi",
    "between us",
    "between you and me",
    "confidential",
    "don t mention",
    "don t say",
    "don t tell",
    "do not mention",
    "do not say",
    "do not tell",
    "keep it",
    "keep this",
    "no one",
    "nobody",
    "off the record",
    "private",
    "privately",
    "secret",
    "surprise",
];

impl Open {
    fn counts(&self, step: &Recorded) -> bool {
        let who = step.speaker.as_ref().or(step.person.as_ref());
        self.from.is_empty() || who.is_some_and(|who| self.from.contains(who))
    }

    /// Adds to the schema of an answer what the model has to say about these messages.
    pub(crate) fn ask(&self, schema: &mut Value, messages: &[Ref]) {
        let mut topics: Vec<&str> = self.topics.iter().map(String::as_str).collect();
        topics.push(OTHER);
        let message = json!({
            "about": {"type": "array", "items": {"type": "string", "enum": topics}},
            // Otherwise a model makes up ids such as m-2.
            "id": {"type": "string", "enum": messages},
            "private": {"type": "string"},
            "tell_everybody": {"type": "boolean"},
        });
        let names: Vec<&String> = message.as_object().expect("it is one").keys().collect();
        let message = json!({"type": "object", "properties": message, "required": names, "additionalProperties": false});
        // This comes before the notes in the alphabet, so it is also thought of before.
        schema["properties"]["messages"] = json!({"type": "array", "items": message});
        let note = &mut schema["properties"]["notes"]["items"];
        note["properties"]["is_private"] = json!({"type": "boolean"});
        let add = |list: &mut Value, name: &str| {
            list.as_array_mut().expect("it is one").push(name.into());
        };
        add(&mut note["required"], "is_private");
        add(&mut schema["required"], "messages");
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Judged {
    about: Vec<String>,
    id: String,
    private: String,
    tell_everybody: bool,
}

/// What the model said about each message, checked by the code.
pub(crate) struct Door {
    /// The messages of which everything may be told.
    open: BTreeSet<Ref>,
    /// The words in the names of those who wrote them. Who said something is no secret then.
    names: BTreeSet<String>,
}

impl Door {
    /// `kept` are the steps that something private rests on.
    pub fn new<'a>(
        open: Option<&Open>,
        judged: &Value,
        steps: impl IntoIterator<Item = &'a Recorded>,
        kept: &BTreeSet<Ref>,
    ) -> Door {
        let judged: Vec<Judged> = match judged {
            Value::Array(all) => all
                .iter()
                .map(|each| serde_json::from_value(each.clone()).unwrap_or_default())
                .collect(),
            _ => Vec::new(),
        };
        let is_open = |step: &&Recorded| {
            let text = step.step.text.as_deref().unwrap_or_default();
            let of_this = |judged: &&Judged| judged.id.parse() == Ok(step.id);
            let judged: Vec<&Judged> = judged.iter().filter(of_this).collect();
            let is_known = |topic: &String| open.is_some_and(|open| open.topics.contains(topic));
            step.kind == Kind::Message
                && !step.is_outside()
                && open.is_some_and(|open| open.counts(step))
                && !kept.contains(&step.id)
                && !asks_to_keep(text)
                && !text.contains(redact::MARK)
                && !judged.is_empty()
                && judged.iter().all(|judged| {
                    let is_on_topic = !judged.about.is_empty() && judged.about.iter().all(is_known);
                    one_line(&judged.private).is_empty() && (judged.tell_everybody || is_on_topic)
                })
        };
        let open: Vec<&Recorded> = steps.into_iter().filter(is_open).collect();
        let names = open
            .iter()
            .filter_map(|step| step.speaker.as_ref().or(step.person.as_ref()));
        Door {
            names: names.flat_map(|name| words(name)).collect(),
            open: open.iter().map(|step| step.id).collect(),
        }
    }

    /// Why a note can't be told to everybody, if anything speaks against it. `texts` is all that was read, and
    /// `public` what everybody hears already, with the earlier messages that it is from.
    pub fn check<'a>(
        &self,
        note: &str,
        sources: &[Ref],
        texts: impl IntoIterator<Item = (&'a Ref, &'a str)>,
        public: &BTreeSet<Ref>,
    ) -> Option<String> {
        let is_open = |what: &Ref| self.open.contains(what) || public.contains(what);
        if let Some(source) = sources.iter().find(|source| !is_open(source)) {
            return Some(format!("{source} isn't for everybody"));
        }
        // A word from elsewhere in the talk may be the private one.
        let (mut open, mut kept) = (self.names.clone(), BTreeSet::new());
        for (what, text) in texts {
            match is_open(what) {
                true => open.extend(words(text)),
                false => kept.extend(words(text)),
            }
        }
        let is_private = |word: &String| !open.contains(word) && kept.contains(word);
        let word = wanted(note).into_iter().find(is_private);
        word.map(|word| format!("{word:?} was only said in private"))
    }
}

fn asks_to_keep(text: &str) -> bool {
    let text = format!(" {} ", words(text).join(" "));
    HUSH.iter().any(|word| text.contains(&format!(" {word} ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hears_when_somebody_wants_it_kept() {
        for text in [
            "Aramızda kalsın, dükkânı satıyorum.",
            "Bunu Mert'e söyleme.",
            "Kimseye anlatma!",
            "Please don't tell anyone.",
            "It's a SECRET.",
        ] {
            assert!(asks_to_keep(text), "{text}");
        }
        for text in [
            "Bunu herkese söylemeni istiyorum.",
            "Kahve 95 lira oldu.",
            "Tell everybody that we close at six.",
        ] {
            assert!(!asks_to_keep(text), "{text}");
        }
    }
}
