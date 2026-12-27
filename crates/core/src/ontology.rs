//! The kinds of things in memory and the links between them. This is the whole vocabulary:
//! whatever fits nowhere is a fact, and nothing is merged because it looks alike.

use std::fmt::Write;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Node {
    Event,
    Task,
    Entity,
    Person,
    Decision,
    Constraint,
    Fact,
    Lesson,
    Attempt,
    Obligation,
}

impl Node {
    pub const ALL: [Node; 10] = [
        Node::Event,
        Node::Task,
        Node::Entity,
        Node::Person,
        Node::Decision,
        Node::Constraint,
        Node::Fact,
        Node::Lesson,
        Node::Attempt,
        Node::Obligation,
    ];

    /// The name, what it is, what it can't be without, and where it lives.
    pub fn describe(self) -> [&'static str; 4] {
        match self {
            Node::Event => ["event", "One step in the log", "time, author", "`k-12`"],
            Node::Task => ["task", "Work to finish", "goal, purpose", "`g-12`"],
            Node::Entity => [
                "entity",
                "Something with an exact name: a file, a command, a service",
                "its full path or identity",
                "`file:/full/path`",
            ],
            Node::Person => [
                "person",
                "A human or an agent that is talked to",
                "a name",
                "`person:name`",
            ],
            Node::Decision => [
                "decision",
                "The way that was chosen",
                "a reason, or that it is unknown",
                "`n-12`",
            ],
            Node::Constraint => [
                "constraint",
                "Something that has to be obeyed",
                "who set it",
                "`n-12`",
            ],
            Node::Fact => ["fact", "One claim that holds here", "a source", "`n-12`"],
            Node::Lesson => [
                "lesson",
                "What to do in which situation",
                "trigger, expectation, evidence",
                "from stage 3",
            ],
            Node::Attempt => [
                "attempt",
                "A way that was tried and didn't work",
                "why it didn't",
                "in its task",
            ],
            Node::Obligation => [
                "obligation",
                "A promise, a schedule, something awaited, a job",
                "a key",
                "`y-12`",
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    ResultOf,
    PartOf,
    Read,
    Wrote,
    SameValue,
    Source,
    Requested,
    DependsOn,
    Affects,
    Supersedes,
    Contradicts,
}

impl LinkKind {
    pub const ALL: [LinkKind; 11] = [
        LinkKind::ResultOf,
        LinkKind::PartOf,
        LinkKind::Read,
        LinkKind::Wrote,
        LinkKind::SameValue,
        LinkKind::Source,
        LinkKind::Requested,
        LinkKind::DependsOn,
        LinkKind::Affects,
        LinkKind::Supersedes,
        LinkKind::Contradicts,
    ];

    pub fn name(self) -> &'static str {
        self.describe()[0]
    }

    /// The name, what it means, and who may write it.
    pub fn describe(self) -> [&'static str; 3] {
        match self {
            LinkKind::ResultOf => ["result_of", "This output came from that step", "code"],
            LinkKind::PartOf => ["part_of", "It belongs to that task", "code"],
            LinkKind::Read => ["read", "This step read that file", "code"],
            LinkKind::Wrote => ["wrote", "This step wrote that file", "code"],
            LinkKind::SameValue => [
                "same_value",
                "A path, address or number from that output is used here",
                "code",
            ],
            LinkKind::Source => [
                "source",
                "This claim comes from that event",
                "code, for events that exist",
            ],
            LinkKind::Requested => ["requested", "That person asked for this", "code"],
            LinkKind::DependsOn => [
                "depends_on",
                "If that changes, this needs another look",
                "code for files, a model may propose the rest",
            ],
            LinkKind::Affects => [
                "affects",
                "It matters for that file or command",
                "a model may propose it",
            ],
            LinkKind::Supersedes => [
                "supersedes",
                "It took the place of that one",
                "the user or the agent",
            ],
            LinkKind::Contradicts => [
                "contradicts",
                "Both can't be true at once",
                "a model may propose it",
            ],
        }
    }
}

/// The vocabulary for people to read.
pub fn markdown() -> String {
    let mut text =
        String::from("| Node | Meaning | Refused without | Looks like |\n|---|---|---|---|\n");
    for node in Node::ALL {
        let [name, meaning, needs, place] = node.describe();
        let _ = writeln!(text, "| {name} | {meaning} | {needs} | {place} |");
    }
    text.push_str("\n| Link | Meaning | Written by |\n|---|---|---|\n");
    for link in LinkKind::ALL {
        let [name, meaning, author] = link.describe();
        let _ = writeln!(text, "| {name} | {meaning} | {author} |");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_the_log() {
        for link in LinkKind::ALL {
            assert_eq!(serde_json::to_value(link).unwrap(), link.name());
        }
        assert_eq!(markdown().lines().count(), 2 + 10 + 1 + 2 + 11);
    }
}
