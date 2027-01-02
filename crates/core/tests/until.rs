//! Notes and rules that only hold until a day, or until a time on it.

mod common;

use alwaysmem_core::{
    Author, Errand, Error, Moment, NewNote, NoteKind, Plan, Purse, Question, Reader, Ref, Rule,
    Scope, Strength, clock,
};
use common::*;
use serde_json::{Value, json};

const DAY: u64 = 24 * HOUR;
const FREEZE: &str = "Pazartesiden önce yayına çıkılmaz.";

fn until(text: &str, day: &str) -> NewNote {
    NewNote {
        until: Some(clock::end(day).unwrap()),
        ..note(text)
    }
}

fn freeze(day: &str) -> NewNote {
    NewNote {
        kind: NoteKind::Constraint,
        when: Some("./yayinla".to_owned()),
        ..until(FREEZE, day)
    }
}

impl Fixture {
    fn put(&mut self, note: NewNote) -> Ref {
        let added = self.store.add(&project(), Author::User, note);
        added.unwrap().id()
    }

    fn wake(&mut self, session: &str) -> String {
        let answer = self
            .store
            .moment(Moment::Wake, input(json!({"session": session})));
        answer.unwrap().context
    }

    fn message(&mut self, session: &str, text: &str) -> String {
        let message = input(json!({"session": session, "text": text}));
        let answer = self.store.moment(Moment::Message, message).unwrap();
        answer.context
    }

    /// Why the step was stopped, if it was.
    fn publish(&mut self, session: &str) -> Option<String> {
        let step =
            json!({"session": session, "tool": "Bash", "input": {"command": "./yayinla --hepsi"}});
        let answer = self.store.moment(Moment::Before, input(step)).unwrap();
        assert_eq!(
            answer.allow,
            answer.hint.is_none_or(|hint| hint.rule != Rule::Constraint)
        );
        answer.reason
    }

    fn found(&mut self, query: &str) -> Vec<Ref> {
        let found = self.store.search(query, Scope::Everything, 8).unwrap();
        found.iter().map(|note| note.id).collect()
    }
}

#[test]
fn a_rule_is_over_when_its_day_is() {
    let mut it = Fixture::new();
    // The fixture begins on Tuesday, 2026-12-01, at 06:00 UTC.
    let id = it.put(freeze("2026-12-06"));
    let packet = it.wake("a");
    let line = format!("- {id} {FREEZE} (goes with `./yayinla`) (until 2026-12-06)");
    assert!(packet.contains(&line), "{packet}");
    let reason = it.publish("b").unwrap();
    assert!(reason.contains("(until 2026-12-06)"), "{reason}");

    // All of the last day counts.
    it.now.store(
        clock::end("2026-12-06").unwrap(),
        std::sync::atomic::Ordering::SeqCst,
    );
    assert!(it.publish("c").is_some());
    it.pass(1);
    assert_eq!(it.publish("d"), None);

    // Whoever waited for it gets to hear that it is over, for a while.
    let packet = it.wake("e");
    assert!(
        packet.contains("(over: it held until 2026-12-06)"),
        "{packet}"
    );
    it.pass(3 * DAY + HOUR);
    let packet = it.wake("f");
    assert!(!packet.contains(FREEZE), "{packet}");

    // It is still there for whoever asks, and the log has it all.
    it.reopen();
    assert_eq!(it.found("yayına çıkılmaz"), [id]);
    assert!(it.store.note(id).unwrap().is_over);
    assert!(all(&mut it.store).is_empty());
}

#[test]
fn what_is_over_does_not_come_up_on_its_own() {
    let mut it = Fixture::new();
    it.put(until(
        "Ayşe izinde, yerine Mert bakıyor.",
        "2026-12-03 18:00",
    ));
    let question = "Ayşe izinde mi?";
    let told = it.message("a", question);
    assert!(told.contains("(until 2026-12-03 18:00)"), "{told}");
    it.pass(3 * DAY);
    assert!(!it.message("b", question).contains("Mert"));
    assert!(!it.wake("c").contains("Mert"));

    // What holds comes before it, even if it matches a little less.
    let now = it.put(note("Ayşe çalışıyor, izinde olan şimdi Can."));
    assert_eq!(it.found("Ayşe izinde")[0], now);
}

#[test]
fn an_end_can_move_but_not_into_the_past() {
    let mut it = Fixture::new();
    let text = "Depo kapalı.";
    let first = it.put(until(text, "2026-12-05"));
    assert_eq!(it.put(until(text, "2026-12-05")), first);
    assert_eq!(it.put(note(text)), first, "nothing was said about the end");

    let longer = it.put(until(text, "2026-12-09"));
    assert_ne!(longer, first);
    let end = |it: &mut Fixture, id| it.store.note(id).unwrap().until.map(clock::until);
    assert_eq!(end(&mut it, longer).as_deref(), Some("2026-12-09"));
    assert!(matches!(it.store.note(first), Err(Error::Replaced(..))));

    // The end belonged to the old text. Nobody knows whether it goes for the new one.
    let other = it.store.update(longer, Author::User, note("Depo taşındı."));
    let other = other.unwrap().id();
    assert_eq!(end(&mut it, other), None);

    let late = it
        .store
        .add(&project(), Author::Agent, until("Geçti.", "2026-11-30"));
    assert!(matches!(late, Err(Error::Invalid(_))));
    for wrong in ["", "yarın", "2026-13-01", "2026-12"] {
        assert!(clock::end(wrong).is_err(), "{wrong}");
    }

    // Once it is over, the same words say something new.
    let closed = it.put(until("Kasa bozuk.", "2026-12-02"));
    it.pass(4 * DAY);
    let again = it.put(note("Kasa bozuk."));
    assert_ne!(again, closed);
    assert_eq!(end(&mut it, again), None);
    assert!(it.wake("a").contains("Kasa bozuk."));
}

fn plan() -> Plan {
    let reader = || Reader {
        name: "model".to_owned(),
        most: 1_000,
    };
    Plan {
        since: 0,
        purse: Purse {
            money: 1_000_000,
            looks: 100,
        },
        small: reader(),
        strong: reader(),
        speaks: false,
        writes: true,
        writer: Strength::Small,
        open: None,
        patience: 0,
    }
}

/// What the second agent makes of a message, with an answer that the test makes up.
fn written(it: &mut Fixture, text: &str, answer: impl Fn(Ref) -> Value) {
    let said = it
        .store
        .moment(Moment::Message, input(json!({"text": text})));
    let said = said.unwrap().event.unwrap();
    let done = input(json!({"text": "Tamam."}));
    it.store.moment(Moment::End, done).unwrap();
    let question: Option<Question> = it.store.next_look(&plan(), Errand::Write).unwrap();
    let answer = json!({"notes": answer(said), "task": {"id": ""}});
    it.store
        .hear(&question.unwrap(), Some(100), Ok(&answer))
        .unwrap();
}

#[test]
fn the_second_agent_only_gives_an_end_that_somebody_named() {
    let mut it = Fixture::new();
    let one = |kind: &str, text: &str, until: &str, source: Ref| {
        json!({"text": text, "kind": kind, "reason": "", "condition": "", "until": until,
            "sources": [source], "links": []})
    };
    written(
        &mut it,
        "1 Şubat'tan önce yayına çıkmayın. Ayşe yarın 18:00'e kadar izinde. Kafe bahçesi kapalı.",
        |said| {
            json!([
                // The day before the one that was named.
                one(
                    "constraint",
                    "1 Şubat'tan önce yayına çıkılmaz.",
                    "2027-01-31",
                    said
                ),
                one("fact", "Ayşe izinde.", "2026-12-02 18:00", said),
                one(
                    "fact",
                    "Ayşe'nin yerine kimse bakmıyor.",
                    "2026-12-02 19:30",
                    said
                ),
                one("fact", "Kafenin bahçesi kapalı.", "2027-04-01", said),
                one("fact", "Yayın henüz yapılmadı.", "2026-11-30", said),
                one(
                    "fact",
                    "Bahçe ne zaman açılır, bilinmiyor.",
                    "bahara kadar",
                    said
                ),
            ])
        },
    );
    let ends: Vec<Option<String>> = all(&mut it.store)
        .iter()
        .map(|note| note.until.map(clock::until))
        .collect();
    let some = |end: &str| Some(end.to_owned());
    assert_eq!(
        ends,
        [
            some("2027-01-31"),
            some("2026-12-02 18:00"),
            None,
            None,
            None,
            None
        ]
    );

    // Said again with another end, it isn't the same.
    written(&mut it, "Ayşe 9 Aralık'a kadar izinde kalacak.", |said| {
        json!([one("fact", "Ayşe izinde.", "2026-12-09", said)])
    });
    let notes = all(&mut it.store);
    let away: Vec<_> = notes
        .iter()
        .filter(|note| note.text == "Ayşe izinde.")
        .collect();
    assert_eq!(away.len(), 1);
    assert_eq!(away[0].until.map(clock::until), some("2026-12-09"));
}
