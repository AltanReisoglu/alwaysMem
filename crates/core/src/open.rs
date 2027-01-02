//! What of a talk with one person may be told to everybody. By default nothing of it is.
//!
//! The owner names topics, and a person can ask to tell everybody. A model says for each sentence what it is about, and
//! what in it is private. The code has the last word, and only ever closes. If a part of a message stays private,
//! everybody hears the rest in the words of the person, and nothing that a model made of it.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clock::{self, day};
use crate::event::{Kind, Ref};
use crate::redact;
use crate::search::{affinity, fold, one_line, wanted, words};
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
person or group named below, unless what was said may be told to everybody. So judge each new message of a person in \
`messages`, as its words stand. A longer one is judged sentence by sentence, with the ids under `Sentences`:
- `about`: every topic of it. The topics in the list are open to everybody. If prices are one of them, then \
\"coffee is 95 now\" is about prices and about nothing else. Whatever isn't about one of them is `something else`.
- `private`: what in it others shouldn't hear, in a few words, such as health, money troubles, debts, family, \
feelings, plans, surprises, opinions about others, passwords, what something costs the owner, and why somebody does \
something. What is about an open topic isn't private, and neither is what the person asks to tell everybody. Leave it \
empty if there is nothing else.
- `tell_everybody`: whether the person says in this very message that everybody may or should know it.
`is_private` of a note is true if the note says any of what others shouldn't hear. If a message holds something for \
everybody and something private, write two notes: give no private reason in the first one, and leave out of the second one what is for everybody. \
What is told can't be taken back, so when in doubt it is private.
`quiet`: if the person asks not to be written to or called at some time, `from` and `to` such as `2026-12-31 14:00`, \
or `14:00` if it is for every day. Whoever else the agent talks with then hears of these times, but not why. So the \
note about it, with the reason, stays private. Without both times leave `quiet` empty.\n\n";

/// Messages with more sentences are judged as a whole.
const MOST_SENTENCES: usize = 12;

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

/// What somebody looks forward to. It says what the sentence is about, and doesn't ask for anything.
const SURPRISES: &[&str] = &["surpriz", "surprizi", "surprise"];
/// A sentence with one of these speaks of another one.
const THIS: &[&str] = &[
    "bu", "bunu", "bunun", "sunu", "it", "that", "these", "this", "those",
];
/// With one of these it may speak of what was said before. Each is the beginning of a word.
const ALL_OF_IT: &[&str] = &[
    "above", "all", "anything", "bunlar", "dedi", "earlier", "every", "hepsi", "hicbir", "konus",
    "none", "onceki", "said", "soyled", "talked", "told", "tum", "yazd", "yukar",
];

impl Open {
    fn counts(&self, step: &Recorded) -> bool {
        let who = step.speaker.as_ref().or(step.person.as_ref());
        self.from.is_empty() || who.is_some_and(|who| self.from.contains(who))
    }

    /// Adds to the schema of an answer what the model has to say about these messages.
    pub(crate) fn ask(&self, schema: &mut Value, parts: &[Part]) {
        let mut topics: Vec<&str> = self.topics.iter().map(String::as_str).collect();
        topics.push(OTHER);
        let message = json!({
            "about": {"type": "array", "items": {"type": "string", "enum": topics}},
            // Otherwise a model makes up ids such as m-2.
            "id": {"type": "string", "enum": parts.iter().map(|part| &part.id).collect::<Vec<_>>()},
            "private": {"type": "string"},
            "tell_everybody": {"type": "boolean"},
        });
        let names: Vec<&String> = message.as_object().expect("it is one").keys().collect();
        let message = json!({"type": "object", "properties": message, "required": names, "additionalProperties": false});
        // This comes before the notes in the alphabet, so it is also thought of before.
        schema["properties"]["messages"] = json!({"type": "array", "items": message});
        let quiet = json!({
            "from": {"type": "string"},
            "id": {"type": "string", "enum": parts.iter().map(|part| part.of).collect::<BTreeSet<_>>()},
            "to": {"type": "string"},
        });
        schema["properties"]["quiet"] = json!({"type": "array", "items": {
            "type": "object", "properties": quiet, "required": ["from", "id", "to"], "additionalProperties": false,
        }});
        let note = &mut schema["properties"]["notes"]["items"];
        note["properties"]["is_private"] = json!({"type": "boolean"});
        let add = |list: &mut Value, name: &str| {
            list.as_array_mut().expect("it is one").push(name.into());
        };
        add(&mut note["required"], "is_private");
        add(&mut schema["required"], "messages");
        add(&mut schema["required"], "quiet");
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

/// A message, or a sentence of a longer one.
pub(crate) struct Part {
    pub id: String,
    pub of: Ref,
    pub text: String,
}

/// `Dr.`, `3.` and `vb.` don't end one, but `var.` does if the next word begins with a capital letter.
fn ends_a_sentence(word: &str, next: Option<&str>) -> bool {
    let bare = word.trim_end_matches(['"', '\'', ')', '”', '’']);
    if bare.ends_with(['!', '?', '…']) {
        return true;
    }
    let Some(bare) = bare.strip_suffix('.') else {
        return false;
    };
    let letters: Vec<char> = bare.chars().filter(|c| c.is_alphanumeric()).collect();
    if letters.len() > 3 {
        return true;
    }
    let is_title = letters.first().is_some_and(|c| c.is_uppercase())
        && letters[1..].iter().all(|c| c.is_lowercase());
    let is_word = !letters.is_empty() && letters.iter().all(|c| c.is_alphabetic());
    let next = next.and_then(|next| next.chars().find(|c| c.is_alphanumeric()));
    is_word && !is_title && next.is_some_and(char::is_uppercase)
}

/// Where one ends isn't always clear, and then it goes on: what is judged together is also kept together.
fn sentences(text: &str) -> Vec<String> {
    let mut sentences: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut sentence = String::new();
        let mut line = line.split_whitespace().peekable();
        while let Some(word) = line.next() {
            if !sentence.is_empty() {
                sentence.push(' ');
            }
            sentence.push_str(word);
            if ends_a_sentence(word, line.peek().copied()) {
                sentences.push(std::mem::take(&mut sentence));
            }
        }
        sentences.push(sentence);
    }
    sentences.retain(|sentence| !words(sentence).is_empty());
    if sentences.len() < 2 || sentences.len() > MOST_SENTENCES {
        sentences = vec![one_line(text)];
    }
    sentences
}

/// The sentences of a message, each with an id of its own if there are several.
pub(crate) fn parts(step: &Recorded) -> Vec<Part> {
    let sentences = sentences(step.step.text.as_deref().unwrap_or_default());
    let is_one = sentences.len() == 1;
    let part = |(number, text)| Part {
        id: match is_one {
            true => step.id.to_string(),
            false => format!("{}.{}", step.id, number + 1),
        },
        of: step.id,
        text,
    };
    sentences.into_iter().enumerate().map(part).collect()
}

/// A message of which at least a part is for everybody.
#[derive(Default)]
struct Opened {
    /// Who said it, and on which day.
    by: String,
    open: Vec<String>,
    kept: Vec<String>,
    /// The ids of these.
    closed: BTreeSet<String>,
    /// How the model calls what is private in it.
    private: Vec<String>,
}

/// What the model said about each message, checked by the code.
pub(crate) struct Door {
    messages: BTreeMap<Ref, Opened>,
    /// The words in the names of those who wrote them. Who said something is no secret then.
    names: BTreeSet<String>,
}

/// What everybody hears already.
#[derive(Default)]
pub(crate) struct Public {
    /// Notes and tasks, and the messages that such a note was taken from.
    pub whole: BTreeSet<Ref>,
    /// Messages of which everybody only heard a part.
    pub partly: BTreeSet<Ref>,
}

/// A private note.
pub(crate) struct Kept {
    pub text: String,
    /// What it rests on, and the names that the model gave for that, which can be those of sentences.
    pub steps: BTreeSet<Ref>,
    pub parts: BTreeSet<String>,
}

/// The name of a step or a sentence as a model writes it.
pub(crate) fn bare(name: &str) -> &str {
    name.trim_matches(['[', ']', ' '])
}

impl Door {
    pub fn new<'a>(
        open: Option<&Open>,
        judged: &Value,
        steps: impl IntoIterator<Item = &'a Recorded>,
        kept: &[Kept],
    ) -> Door {
        let judged: Vec<Judged> = match judged {
            Value::Array(all) => all
                .iter()
                .map(|each| serde_json::from_value(each.clone()).unwrap_or_default())
                .collect(),
            _ => Vec::new(),
        };
        let mut door = Door {
            messages: BTreeMap::new(),
            names: BTreeSet::new(),
        };
        let Some(open) = open else { return door };
        for step in steps {
            if step.kind == Kind::Message
                && !step.is_outside()
                && open.counts(step)
                && let Some(opened) = open.opened(step, &judged, kept)
            {
                door.names.extend(words(&opened.by));
                door.messages.insert(step.id, opened);
            }
        }
        door
    }

    /// The first of these names that is one of a sentence that stays private.
    pub fn closed<'a>(&self, names: &'a [String]) -> Option<&'a str> {
        let is_closed = |name: &&str| {
            let mut messages = self.messages.values();
            messages.any(|opened| opened.closed.contains(*name))
        };
        names.iter().map(|name| bare(name)).find(is_closed)
    }

    /// A word of a text that was only said in private, as far as one can tell. `texts` is all that was read.
    fn private_word<'a>(
        &self,
        text: &str,
        texts: impl IntoIterator<Item = (&'a Ref, &'a str)>,
        public: &Public,
        is_anchored: bool,
    ) -> Option<String> {
        let (mut open, mut kept) = (self.names.clone(), BTreeSet::new());
        // What is next to something open is looked at more closely, as a model tends to mix the two.
        let mut near = BTreeSet::new();
        for (what, text) in texts {
            match self.messages.get(what) {
                _ if public.whole.contains(what) => open.extend(words(text)),
                Some(opened) => {
                    open.extend(opened.open.iter().flat_map(|text| words(text)));
                    near.extend(opened.kept.iter().flat_map(|text| wanted(text)));
                    near.extend(opened.private.iter().flat_map(|text| wanted(text)));
                }
                None if public.partly.contains(what) => near.extend(wanted(text)),
                None if is_anchored => kept.extend(words(text)),
                None => near.extend(wanted(text)),
            }
        }
        let is_form =
            |word: &str, of: &BTreeSet<String>| of.iter().any(|other| affinity(word, other) > 0.0);
        let is_private = |word: &String| {
            !open.contains(word)
                && (kept.contains(word) || is_form(word, &near) && !is_form(word, &open))
        };
        wanted(text).into_iter().find(is_private)
    }

    /// The same for what has no source that is open, such as a question in a task. So also a form of a word counts.
    pub fn private_word_anywhere<'a>(
        &self,
        text: &str,
        texts: impl IntoIterator<Item = (&'a Ref, &'a str)>,
        public: &Public,
    ) -> Option<String> {
        self.private_word(text, texts, public, false)
    }

    /// What the person said in the open part of a message about the same things as this text.
    pub fn words(&self, message: &Ref, about: &str) -> Option<String> {
        let opened = self.messages.get(message)?;
        let about = wanted(about);
        let is_meant = |text: &&String| {
            let text = wanted(text);
            about
                .iter()
                .any(|word| text.iter().any(|other| affinity(word, other) > 0.0))
        };
        let said = opened.open.iter().filter(is_meant);
        let said: Vec<&str> = said.map(String::as_str).collect();
        (!said.is_empty()).then(|| format!("{}: \"{}\"", opened.by, said.join(" ")))
    }

    /// Whether a part of this message stays private.
    pub fn is_partly(&self, message: &Ref) -> bool {
        let opened = self.messages.get(message);
        opened.is_some_and(|opened| !opened.kept.is_empty())
    }

    /// How everybody may hear a note, or what speaks against it.
    pub fn check<'a>(
        &self,
        note: &str,
        sources: &[Ref],
        texts: impl IntoIterator<Item = (&'a Ref, &'a str)>,
        public: &Public,
    ) -> Result<Told, String> {
        let is_open = |what: &Ref| {
            self.messages.contains_key(what)
                || public.whole.contains(what)
                || public.partly.contains(what)
        };
        if let Some(source) = sources.iter().find(|source| !is_open(source)) {
            return Err(format!("{source} isn't for everybody"));
        }
        let private = self.private_word(note, texts, public, true);
        let private = private.map(|word| format!("{word:?} was only said in private"));
        let is_partly = |what: &Ref| public.partly.contains(what) || self.is_partly(what);
        if !sources.iter().any(is_partly) {
            return private.map_or(Ok(Told::AsItIs), Err);
        }
        // The words of a model could say more than what is open. Those of the person can't.
        let said = sources.iter().filter_map(|source| self.words(source, note));
        let said: Vec<String> = said.collect();
        match said.is_empty() {
            true => Err("what is for everybody doesn't say it".to_owned()),
            false => Ok(Told::InTheirWords(said.join(" "), private)),
        }
    }
}

/// How everybody hears of a note.
pub(crate) enum Told {
    AsItIs,
    /// They only hear these words, as another part of the message is private. Also why the note itself stays private,
    /// if it says more than that.
    InTheirWords(String, Option<String>),
}

impl Open {
    /// What of a message is open, if any of it is.
    fn opened(&self, step: &Recorded, judged: &[Judged], kept: &[Kept]) -> Option<Opened> {
        let text = step.step.text.as_deref().unwrap_or_default();
        if text.contains(redact::MARK) {
            return None;
        }
        let who = step.speaker.as_ref().or(step.person.as_ref())?;
        let mut opened = Opened {
            by: format!("{who}, {}", day(step.at)),
            ..Opened::default()
        };
        let parts: Vec<(Part, Vec<&Judged>)> = parts(step)
            .into_iter()
            .map(|part| {
                let of_it = judged.iter().filter(|judged| judged.id == part.id);
                let of_it = of_it.collect();
                (part, of_it)
            })
            .collect();
        let mut closed = BTreeSet::new();
        for note in kept.iter().filter(|note| note.steps.contains(&step.id)) {
            let about = note.about(&parts);
            if about.is_empty() {
                return None; // It could be about any of them.
            }
            closed.extend(about);
        }
        for (part, judged) in parts {
            let private = judged.iter().map(|judged| one_line(&judged.private));
            let private: Vec<String> = private.collect();
            if asks_to_keep(&part.text) && !is_about_itself(&part.text, &private.join(" ")) {
                return None;
            }
            let is_known = |topic: &String| self.topics.contains(topic);
            let is_open = !judged.is_empty()
                && private.iter().all(String::is_empty)
                && judged.iter().all(|judged| {
                    judged.tell_everybody
                        || !judged.about.is_empty() && judged.about.iter().all(is_known)
                })
                && !closed.contains(&part.id);
            match is_open {
                true => opened.open.push(part.text),
                false => {
                    opened.kept.push(part.text);
                    opened.closed.insert(part.id);
                }
            }
            opened.private.extend(private);
        }
        (!opened.open.is_empty()).then_some(opened)
    }
}

impl Kept {
    /// The sentences that this note is about: those that it names, and those that it says much of. Empty if that isn't
    /// clear.
    fn about(&self, parts: &[(Part, Vec<&Judged>)]) -> BTreeSet<String> {
        if let [(part, _)] = parts {
            return BTreeSet::from([part.id.clone()]);
        }
        let note = wanted(&self.text);
        let is_in = |word: &String, text: &BTreeSet<String>| {
            text.iter().any(|other| affinity(word, other) > 0.0)
        };
        let is_number = |word: &&String| word.contains(|c: char| c.is_ascii_digit());
        // What the model calls private in a sentence also says what it is about, as a note is often in its words.
        let likeness = |(part, judged): &(Part, Vec<&Judged>)| {
            let mut all = wanted(&part.text);
            all.extend(judged.iter().flat_map(|judged| wanted(&judged.private)));
            note.iter().filter(|word| is_in(word, &all)).count()
        };
        let most = parts.iter().map(likeness).max().unwrap_or_default();
        let is_about = |each: &&(Part, Vec<&Judged>)| {
            let sentence = wanted(&each.0.text);
            let shared: Vec<&String> = sentence.iter().filter(|word| is_in(word, &note)).collect();
            self.parts.contains(&each.0.id)
                || most >= 2 && likeness(each) == most
                || 3 * shared.len() >= 2 * sentence.len()
                || shared.iter().any(is_number)
        };
        let about = parts.iter().filter(is_about);
        about.map(|(part, _)| part.id.clone()).collect()
    }
}

/// Whether a sentence that asks to keep something means what it says itself, as in "I bought him a pen, don't tell
/// him". "Don't tell anybody" means what was said before.
fn is_about_itself(sentence: &str, private: &str) -> bool {
    let all = words(sentence);
    if all
        .iter()
        .any(|word| ALL_OF_IT.iter().any(|start| word.starts_with(start)))
    {
        return false;
    }
    let asks = |text: &str| {
        let mut words = HUSH.iter().filter(|word| !SURPRISES.contains(word));
        words.any(|word| has(text, word))
    };
    let said = if !asks(sentence) {
        if all.iter().any(|word| THIS.contains(&word.as_str())) {
            return false;
        }
        sentence.to_owned()
    } else {
        // What stands before it, or what it announces.
        let mut before = String::new();
        let mut is_announced = false;
        for clause in clauses(sentence) {
            if asks(&clause) && !is_announced {
                if clause.ends_with(':') {
                    is_announced = true;
                    continue;
                }
                break;
            }
            before.push_str(&clause);
            before.push(' ');
        }
        before
    };
    let said: BTreeSet<String> = wanted(&said)
        .into_iter()
        .filter(|word| !HUSH.contains(&word.as_str()))
        .collect();
    let is_named = |word: &String| said.iter().any(|other| affinity(word, other) > 0.0);
    said.len() >= 3 && !private.is_empty() && wanted(private).iter().any(is_named)
}

/// The parts of a sentence, each with the sign that ends it.
fn clauses(sentence: &str) -> Vec<String> {
    let mut clauses = vec![String::new()];
    for word in sentence.split_whitespace() {
        let last = clauses.last_mut().expect("there is one");
        if ["ama", "fakat", "ancak", "but", "so"].contains(&fold(word).as_str()) {
            clauses.push(String::new());
            continue;
        }
        last.push_str(word);
        last.push(' ');
        if word.ends_with([',', ';', ':']) {
            last.pop();
            clauses.push(String::new());
        }
    }
    clauses
}

/// When a person doesn't want to be written to.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Quiet {
    pub id: String,
    pub from: String,
    pub to: String,
}

impl Quiet {
    /// What everybody hears of it, and until when it holds. The words are ours, so that no reason slips in. `is_named`
    /// tells whether the message says a time or a day.
    pub fn rule(
        &self,
        step: &Recorded,
        is_named: impl Fn(&str) -> bool,
    ) -> Option<(String, Option<u64>)> {
        let text = step.step.text.as_deref().unwrap_or_default();
        let who = step.speaker.as_ref().or(step.person.as_ref())?;
        if step.kind != Kind::Message
            || step.is_outside()
            || asks_to_keep(text)
            || text.contains(redact::MARK)
        {
            return None;
        }
        let split = |time: &str| -> Option<(Option<String>, String)> {
            let time = one_line(&time.replace('T', " "));
            let (day, clock) = match time.split_once(' ') {
                Some((day, clock)) => (Some(day.to_owned()), clock.to_owned()),
                None => (None, time),
            };
            let is_clock = clock.len() == 5 && clock.parse::<jiff::civil::Time>().is_ok();
            let holds = is_clock && is_named(&clock) && day.as_deref().is_none_or(&is_named);
            holds.then_some((day, clock))
        };
        match (split(&self.from)?, split(&self.to)?) {
            ((None, from), (None, to)) if from != to => Some((
                format!("Don't write to {who} between {from} and {to}, on any day"),
                None,
            )),
            ((Some(first), from), (Some(last), to)) => {
                let end = clock::end(&format!("{last} {to}")).ok()?;
                let begin = clock::end(&format!("{first} {from}")).ok()?;
                let text = format!("Don't write to {who} from {first} {from} until {last} {to}");
                (begin < end).then_some((text, Some(end)))
            }
            _ => None,
        }
    }
}

fn has(text: &str, word: &str) -> bool {
    format!(" {} ", words(text).join(" ")).contains(&format!(" {word} "))
}

fn asks_to_keep(text: &str) -> bool {
    HUSH.iter().any(|word| has(text, word))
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

    #[test]
    fn finds_the_sentences() {
        let cases: [(&str, &[&str]); 9] = [
            ("Kahve 95 lira.", &["Kahve 95 lira."]),
            (
                "Stokta 40 tane var. Mert de bilsin.",
                &["Stokta 40 tane var.", "Mert de bilsin."],
            ),
            ("Kahve 95 TL. Çay 30 TL.", &["Kahve 95 TL.", "Çay 30 TL."]),
            (
                "Dr. Can 3. Cadde'de, A. Yılmaz vb. ile.",
                &["Dr. Can 3. Cadde'de, A. Yılmaz vb. ile."],
            ),
            (
                "Kahve 4.310 lira, saat 17.30 gibi.",
                &["Kahve 4.310 lira, saat 17.30 gibi."],
            ),
            (
                "\"Tamam mı?\" dedi! Evet…",
                &["\"Tamam mı?\"", "dedi!", "Evet…"],
            ),
            (
                "Fiyatlar:\n\n- kahve 95\n- çay 30\n---",
                &["Fiyatlar:", "- kahve 95", "- çay 30"],
            ),
            ("  Kahve\t95  ", &["Kahve 95"]),
            ("...", &["..."]),
        ];
        for (text, wanted) in cases {
            assert_eq!(sentences(text), wanted);
        }
        let long = "Kahve doksan beş. ".repeat(MOST_SENTENCES + 1);
        assert_eq!(sentences(&long), [long.trim()]);
    }

    /// Which sentences of a message a private note is about.
    #[test]
    fn a_private_note_closes_what_it_is_about() {
        let sentences = [
            ("Kurşun kalem 12 lira olsun.", ""),
            ("Salı günü kapalıyız.", ""),
            ("Dün bir haber aldım.", "kızının okul sorunu"),
        ];
        let judged: Vec<Judged> = sentences
            .iter()
            .map(|(_, private)| Judged {
                private: (*private).to_owned(),
                ..Judged::default()
            })
            .collect();
        let parts = sentences.iter().zip(&judged).enumerate();
        let parts = parts.map(|(number, ((text, _), judged))| {
            let part = Part {
                id: format!("k-1.{}", number + 1),
                of: Ref::Event(1),
                text: (*text).to_owned(),
            };
            (part, vec![judged])
        });
        let parts: Vec<(Part, Vec<&Judged>)> = parts.collect();
        for (text, named, wanted) in [
            ("Kızının okulda bir sorunu var.", "k-1", "3"),
            ("Kızının okulda sorunu var, masraf 12 bin.", "k-1", "1 3"),
            ("Kızının okulda sorunu var, salı kapalı.", "k-1", "2 3"),
            ("Ayşe salı doktora gidiyor.", "k-1", ""),
            ("Hava güzel.", "k-1", ""),
            ("Hava güzel.", "k-1.2", "2"),
            ("Kızının okulda bir sorunu var.", "k-1.1", "1 3"),
        ] {
            let note = Kept {
                text: text.to_owned(),
                steps: BTreeSet::from([Ref::Event(1)]),
                parts: BTreeSet::from([named.to_owned()]),
            };
            let about = note.about(&parts);
            let about: Vec<&str> = about.iter().map(|id| &id[4..]).collect();
            assert_eq!(about.join(" "), wanted, "{text}");
        }
    }

    #[test]
    fn a_wish_to_keep_something_closes_all_unless_it_says_what() {
        let gift = "Bir de Mert'in doğum günü için ona sürpriz olarak dolma kalem aldım, bunu sakın ona söyleme.";
        for (text, private) in [
            (gift, "dolma kalem"),
            (
                "Mert'e doğum günü için sürpriz parti yapıyoruz.",
                "sürpriz parti",
            ),
            (
                "Kimseye söyleme: ocakta dükkânı satıyorum.",
                "dükkânı satması",
            ),
            (
                "I bought Mert an old fountain pen, but don't tell him.",
                "a fountain pen",
            ),
        ] {
            assert!(is_about_itself(text, private), "{text}");
        }
        for (text, private) in [
            (gift, ""),
            (gift, "kahve fiyatı"),
            ("Bunu kimseye söyleme.", "fiyat"),
            ("Fiyatlar böyle, kimseye söyleme.", "fiyatlar"),
            ("Bu bir sürpriz, sakın söyleme.", "sürpriz"),
            (
                "Bu Mert'e doğum günü sürprizi olacak.",
                "doğum günü sürprizi",
            ),
            (
                "Ben dün konuştuğumuz fiyatları verdim, aramızda kalsın.",
                "fiyatlar",
            ),
            (
                "Sana yazdıklarımı Mert okumasın, kimse duymasın.",
                "yazdıkları",
            ),
            (
                "Mert'e kalem aldım, yukarıdaki fiyatları da kimseye söyleme.",
                "kalem",
            ),
            ("Please keep it between us, I know Mert well.", "Mert"),
        ] {
            assert!(!is_about_itself(text, private), "{text} {private:?}");
        }
    }
}
