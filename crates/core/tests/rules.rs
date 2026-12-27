//! Rules that are told again right before the step that they go with.

mod common;

use std::fs;

use alwaysmem_core::{
    Added, Answer, Author, Error, Hints, Moment, NewNote, NoteKind, Ref, Rule, Scope,
};
use common::*;
use serde_json::{Value, json};

impl Fixture {
    fn before(&mut self, session: &str, command: &str) -> Answer {
        let step = json!({"session": session, "tool": "Bash", "input": {"command": command}});
        self.store.moment(Moment::Before, input(step)).unwrap()
    }

    /// Runs a command that has to go through.
    fn run(&mut self, session: &str, command: &str) {
        let answer = self.before(session, command);
        assert!(answer.allow, "{answer:?}");
        let step = json!({"session": session, "tool": "Bash", "input": {"command": command}, "ok": true,
            "output": command});
        self.store.moment(Moment::After, input(step)).unwrap();
        self.pass(2_000);
    }

    fn constraint(&mut self, text: &str, when: &str) -> Ref {
        self.store
            .add(&project(), Author::User, rule(text, when))
            .unwrap()
            .id()
    }
}

fn rule(text: &str, when: &str) -> NewNote {
    NewNote {
        kind: NoteKind::Constraint,
        when: Some(when.to_owned()),
        ..note(text)
    }
}

const TESTS_FIRST: &str = "Push etmeden önce testleri çalıştır.";

#[test]
fn a_rule_comes_right_before_its_step() {
    let mut it = Fixture::new();
    let id = it.constraint(TESTS_FIRST, "git push");
    it.run("a", "git status");
    it.run("a", "grep 'git push' README.md");

    let stopped = it.before("a", "cd /proje && git push origin main");
    let reason = stopped.reason.unwrap();
    assert!(!stopped.allow && reason.contains(TESTS_FIRST), "{reason}");
    assert!(reason.contains(&format!("[{id}, by the user]")), "{reason}");
    let hint = stopped.hint.unwrap();
    assert_eq!((hint.rule, hint.about), (Rule::Constraint, vec![id]));

    // The agent does what it says, and the counting goes on in the next process.
    it.pass(2_000);
    it.reopen();
    it.run("a", "cargo test");
    it.run("a", "git push origin main");
    it.run("a", "git push origin main");
    // Another session hasn't heard it.
    assert!(!it.before("b", "git push").allow);
}

#[test]
fn it_is_told_again_when_it_may_be_lost() {
    let mut it = Fixture::new();
    it.constraint(TESTS_FIRST, "git push");
    assert!(!it.before("a", "git push").allow);
    // A step that began at the same time comes from an agent that hasn't read why.
    assert!(!it.before("a", "git push --tags").allow);
    it.pass(2_000);
    it.run("a", "git push");

    // It is in the memory that the agent has only just got.
    let wake = json!({"session": "a", "source": "compact"});
    it.store.moment(Moment::Wake, input(wake)).unwrap();
    it.run("a", "git push");
    for number in 0..9 {
        it.run("a", &format!("cat {number}.txt"));
    }
    assert!(!it.before("a", "git push").allow);
    it.pass(2_000);

    for number in 0..29 {
        it.run("a", &format!("cat {number}.txt"));
    }
    it.run("a", "git push");
    assert!(!it.before("a", "git push").allow);
}

#[test]
fn several_rules_come_together() {
    let mut it = Fixture::new();
    let first = it.constraint(TESTS_FIRST, "git push");
    let everywhere = rule("Ana dala push etme.", "git push origin main");
    it.store
        .add(&Default::default(), Author::Agent, everywhere)
        .unwrap();
    let elsewhere = alwaysmem_core::Context {
        project: Some("/baska".into()),
        ..Default::default()
    };
    let foreign = rule("Başka projenin kuralı.", "git push");
    it.store.add(&elsewhere, Author::User, foreign).unwrap();
    fs::write(
        it.path("preferences.md"),
        "- Türkçe yaz.\n- Cuma günleri yayımlama. [when: git push]\n",
    )
    .unwrap();

    let reason = it.before("a", "git push origin main").reason.unwrap();
    for text in [
        TESTS_FIRST,
        "[the user's preferences] Cuma günleri yayımlama.\n",
        "by an agent] Ana dala push etme.",
    ] {
        assert!(reason.contains(text), "{reason}");
    }
    assert!(
        !reason.contains("Türkçe") && !reason.contains("Başka"),
        "{reason}"
    );
    it.pass(2_000);
    assert!(it.before("a", "git push origin main").allow);

    // An agent that has only just got them isn't stopped.
    let wake = json!({"session": "c"});
    it.store.moment(Moment::Wake, input(wake)).unwrap();
    it.run("c", "git push");
    for number in 0..9 {
        it.run("c", &format!("cat {number}.txt"));
    }
    assert!(!it.before("c", "git push").allow);

    // What is forgotten or changed isn't told as it was.
    it.store.forget(first, Author::User).unwrap();
    fs::write(it.path("preferences.md"), "").unwrap();
    let reason = it.before("b", "git push origin main").reason.unwrap();
    assert!(
        reason.contains("Ana dala") && !reason.contains(TESTS_FIRST) && !reason.contains("Cuma"),
        "{reason}"
    );
}

#[test]
fn a_rule_goes_with_tools_and_files_too() {
    let mut it = Fixture::new();
    it.constraint("Mesajları Türkçe yaz.", "slack__send");
    it.constraint("Eski göçleri değiştirme.", "migrations/");
    let mut step = |value: Value| it.store.moment(Moment::Before, input(value)).unwrap().allow;
    assert!(!step(
        json!({"tool": "mcp__slack__send_message", "input": {"text": "merhaba"}})
    ));
    let read = json!({"tool": "Read", "harmless": true, "reads": ["/proje/migrations/1.sql"]});
    assert!(step(read));
    let write = json!({"tool": "Edit", "harmless": true, "writes": ["/proje/migrations/1.sql"]});
    assert!(!step(write));
}

#[test]
fn a_stopped_step_does_no_job() {
    let mut it = Fixture::new();
    it.constraint(TESTS_FIRST, "./yayimla.sh");
    let job =
        json!({"kind": "job", "what": "yayımla", "key": "yayim-1", "matches": "./yayimla.sh"});
    it.store
        .add_obligation(
            &project(),
            Author::User,
            serde_json::from_value(job).unwrap(),
        )
        .unwrap();
    assert!(!it.before("a", "./yayimla.sh").allow);
    assert!(it.store.job(&project(), "yayim-1").unwrap().is_none());
    it.pass(2_000);
    it.run("a", "./yayimla.sh");
    // Now it is done, and that weighs more than any rule.
    let again = it.before("b", "./yayimla.sh");
    assert!(again.reason.unwrap().contains("done already") && again.hint.is_none());
}

#[test]
fn it_is_never_hidden_but_can_be_switched_off() {
    let mut it = Fixture::new();
    it.constraint(TESTS_FIRST, "git push");
    it.store.set_hints(Hints {
        hide_one_in: 1,
        ..Hints::default()
    });
    assert!(!it.before("a", "git push").allow);
    it.store.set_hints(Hints {
        skip: Rule::ALL.to_vec(),
        ..Hints::default()
    });
    assert!(it.before("b", "git push").allow);
}

#[test]
fn only_a_constraint_can_go_with_a_step() {
    let mut it = Fixture::new();
    for wrong in [
        NewNote {
            kind: NoteKind::Fact,
            ..rule("a", "git push")
        },
        rule("a", "git"),
        rule(
            "a",
            "deploy --token=ghp_0123456789abcdefghijklmnopqrstuvwxyz",
        ),
    ] {
        let added = it.store.add(&project(), Author::User, wrong);
        assert!(matches!(added, Err(Error::Invalid(_))), "{added:?}");
    }
    // A blank one is none.
    it.constraint(TESTS_FIRST, "  ");
    assert!(it.before("a", "git push").allow);

    // The same rule can be tied to a step later on, and stays tied when its text changes.
    let tied = it
        .store
        .add(&project(), Author::User, rule(TESTS_FIRST, "git push"))
        .unwrap();
    assert!(matches!(tied, Added::New { .. }), "{tied:?}");
    let again = it
        .store
        .add(&project(), Author::User, rule(TESTS_FIRST, "git push"))
        .unwrap();
    assert_eq!(again, Added::Existing(tied.id()));
    it.store
        .update(tied.id(), Author::User, note("Önce testler, sonra push."))
        .unwrap();
    let notes = it.store.recent(Scope::Everything, 9).unwrap();
    assert_eq!(texts(&notes), ["Önce testler, sonra push."]);
    let reason = it.before("a", "git push").reason.unwrap();
    assert!(reason.contains("Önce testler, sonra push."), "{reason}");
}
