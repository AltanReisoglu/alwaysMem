//! What of a talk with one person is told to everybody, whatever a model makes of it.

mod common;

use alwaysmem_core::{
    Author, Context, Errand, Moment, NewNote, Open, Plan, Purse, Question, Reader, Ref, Store,
    Strength,
};
use common::{Fixture, all, input, note, project};
use serde_json::{Value, json};

fn plan(open: Option<Open>) -> Plan {
    let reader = |name: &str| Reader {
        name: name.to_owned(),
        most: 1_000,
    };
    Plan {
        since: 0,
        purse: Purse {
            money: 1_000_000,
            looks: 100,
        },
        small: reader("small"),
        strong: reader("strong"),
        speaks: false,
        writes: true,
        writer: Strength::Small,
        open,
        patience: 0,
    }
}

fn prices() -> Option<Open> {
    Some(Open {
        topics: vec!["fiyatlar".to_owned()],
        from: Vec::new(),
    })
}

fn says(store: &mut Store, person: &str, text: &str) -> Ref {
    let said = input(json!({"text": text, "person": person}));
    let id = store.moment(Moment::Message, said).unwrap().event.unwrap();
    let end = input(json!({"text": "Tamam.", "person": person}));
    store.moment(Moment::End, end).unwrap();
    id
}

fn ask(store: &mut Store, open: Option<Open>) -> Question {
    store
        .next_look(&plan(open), Errand::Write)
        .unwrap()
        .unwrap()
}

/// What a model says about a message that it takes for an open one.
fn open(id: Ref) -> Value {
    json!({"id": id, "about": ["fiyatlar"], "private": "", "tell_everybody": false})
}

fn one(text: &str, source: Ref, for_everybody: bool) -> Value {
    json!({"text": text, "kind": "fact", "reason": "Ayşe'nin borcu var", "condition": "", "sources": [source],
        "links": [], "is_private": !for_everybody})
}

/// The texts that everybody hears after this answer.
fn told(store: &mut Store, open: Option<Open>, messages: Value, notes: Value) -> Vec<String> {
    let question = ask(store, open);
    let answer =
        json!({"messages": messages, "notes": notes, "task": {"id": ""}, "what_happened": []});
    store.hear(&question, Some(1), Ok(&answer)).unwrap();
    let notes = all(store);
    let shared = notes.iter().filter(|note| note.belongs_to.is_none());
    shared.map(|note| note.everything_said()).collect()
}

trait Everything {
    fn everything_said(&self) -> String;
}

impl Everything for alwaysmem_core::Note {
    fn everything_said(&self) -> String {
        format!(
            "{}{}",
            self.text,
            self.reason.as_deref().unwrap_or_default()
        )
    }
}

const PRICE: &str = "Kahve 95 lira.";

#[test]
fn tells_everybody_what_is_on_the_list_and_nothing_else() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let id = says(store, "ayse", "Kahve 95 lira oldu.");
    // The reason isn't told along with it.
    let heard = told(
        store,
        prices(),
        json!([open(id)]),
        json!([one(PRICE, id, true)]),
    );
    assert_eq!(heard, [PRICE]);

    let id = says(store, "ayse", "Mert'in doğum günü salı.");
    let judged =
        json!([{"id": id, "about": ["something else"], "private": "", "tell_everybody": false}]);
    let birthday = one("Mert'in doğum günü salı.", id, true);
    assert_eq!(told(store, prices(), judged, json!([birthday])), [PRICE]);
}

#[test]
fn asks_nothing_and_tells_nothing_without_the_word_of_the_owner() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let id = says(store, "ayse", "Kahve 95 lira oldu, herkese söyle.");
    let question = ask(store, None);
    assert!(!question.schema.to_string().contains("is_private"));
    assert!(!question.system.contains("is_private"));
    let answer = json!({"messages": [open(id)], "notes": [one(PRICE, id, true)]});
    store.hear(&question, Some(1), Ok(&answer)).unwrap();
    assert_eq!(all(store)[0].belongs_to.as_deref(), Some("ayse"));
}

#[test]
fn a_person_can_open_what_they_said_themselves() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let id = says(store, "ayse", "Cuma kapalıyız, herkese söyleyebilirsin.");
    let judged =
        json!([{"id": id, "about": ["something else"], "private": "", "tell_everybody": true}]);
    let text = "Cuma kapalı.";
    let open = Some(Open::default());
    assert_eq!(
        told(store, open, judged, json!([one(text, id, true)])),
        [text]
    );
}

/// Why, what the person says, and what the model answers about it: the messages and the notes.
type Case = (&'static str, &'static str, fn(Ref) -> (Value, Value));

/// Each of these is enough to keep the note, even if the model wants it told.
#[test]
fn one_private_thing_keeps_all_of_it_private() {
    let mixed = "Kahve 95 lira oldu, ama hamileyim.";
    let cases: Vec<Case> = vec![
        ("the model names something private", mixed, |id| {
            let judged = json!([{"id": id, "about": ["fiyatlar"], "private": "hamilelik", "tell_everybody": false}]);
            (judged, json!([one(PRICE, id, true)]))
        }),
        ("the message is about more", mixed, |id| {
            let judged = json!([{"id": id, "about": ["fiyatlar", "something else"], "private": "", "tell_everybody": false}]);
            (judged, json!([one(PRICE, id, true)]))
        }),
        ("another note of the message is private", mixed, |id| {
            let other = one("Ayşe hamile.", id, false);
            (json!([open(id)]), json!([one(PRICE, id, true), other]))
        }),
        (
            "the person asks to keep it",
            "Kahve 95 lira olacak, aramızda kalsın.",
            |id| (json!([open(id)]), json!([one(PRICE, id, true)])),
        ),
        (
            "there was a password in it",
            "Kahve 95 lira oldu. Parola: kiraz-1234",
            |id| (json!([open(id)]), json!([one(PRICE, id, true)])),
        ),
        (
            "nobody has judged the message",
            "Kahve 95 lira oldu.",
            |id| (json!([]), json!([one(PRICE, id, true)])),
        ),
        (
            "the model contradicts itself",
            "Kahve 95 lira oldu.",
            |id| {
                let other =
                    json!({"id": id, "about": [], "private": "bir sır", "tell_everybody": false});
                (json!([open(id), other]), json!([one(PRICE, id, true)]))
            },
        ),
        ("the answer is broken", "Kahve 95 lira oldu.", |id| {
            (
                json!([{"id": id, "about": "fiyatlar"}]),
                json!([one(PRICE, id, true)]),
            )
        }),
    ];
    for (why, message, answer) in cases {
        let mut fixture = Fixture::new();
        let store = &mut fixture.store;
        let id = says(store, "ayse", message);
        let (judged, notes) = answer(id);
        assert_eq!(told(store, prices(), judged, notes), [""; 0], "{why}");
        assert!(!all(store).is_empty(), "Ayşe still has it: {why}");
    }
}

#[test]
fn a_word_from_the_rest_of_the_talk_keeps_a_note_private() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    says(store, "ayse", "Ayşe yoruldu, Mert borcunu ödemedi.");
    let id = says(store, "ayse", "Kahve 95 lira oldu.");
    // Who said it is no secret, but the rest is.
    let named = "Ayşe kahveyi 95 lira yaptı.";
    let text = "Kahve 95 lira, Mert ödemedi diye.";
    let heard = told(
        store,
        prices(),
        json!([open(id)]),
        json!([one(text, id, true), one(named, id, true)]),
    );
    assert_eq!(heard, [named]);
}

#[test]
fn a_stranger_cannot_change_what_everybody_knows() {
    let open_to = |from: &str| {
        Some(Open {
            from: vec![from.to_owned()],
            ..prices().unwrap()
        })
    };
    for (from, wanted) in [("ayse", 0), ("can", 1)] {
        let mut fixture = Fixture::new();
        let store = &mut fixture.store;
        let id = says(store, "can", "Kahve 95 lira oldu, herkese söyle.");
        let judged =
            json!([{"id": id, "about": ["fiyatlar"], "private": "", "tell_everybody": true}]);
        let heard = told(store, open_to(from), judged, json!([one(PRICE, id, true)]));
        assert_eq!(heard.len(), wanted, "{from}");
    }
}

#[test]
fn what_was_private_can_be_opened_later() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let ayse = Context {
        person: Some("ayse".to_owned()),
        ..project()
    };
    let old: NewNote = note(PRICE);
    store.add(&ayse, Author::User, old).unwrap();
    let id = says(store, "ayse", "Kahve 95 lira, bunu herkes bilsin.");
    let judged = json!([{"id": id, "about": ["fiyatlar"], "private": "", "tell_everybody": true}]);
    let heard = told(store, prices(), judged, json!([one(PRICE, id, true)]));
    assert_eq!(heard, [PRICE]);
    assert_eq!(all(store).len(), 1, "it takes the place of the private one");
}

#[test]
fn everybody_hears_that_something_open_has_changed() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let first = says(store, "ayse", "Kahve 95 lira oldu.");
    let heard = told(
        store,
        prices(),
        json!([open(first)]),
        json!([one(PRICE, first, true)]),
    );
    assert_eq!(heard, [PRICE]);

    // The model also names the message that was open then.
    let next = says(store, "ayse", "Vazgeçtim, kahve yine 85 lira.");
    let mut note = one("Kahve yine 85 lira, 95 değil.", next, true);
    note["sources"] = json!([next, first]);
    note["links"] = json!([{"link": "supersedes", "to": "n-1"}]);
    let heard = told(store, prices(), json!([open(next)]), json!([note]));
    assert_eq!(heard.len(), 2, "{heard:?}");

    // If the change itself is private, everybody at least hears that there is one.
    let last = says(store, "ayse", "Mert\'e özel kahve 60 lira, aramızda.");
    let mut note = one("Kahve Mert\'e 60 lira.", last, false);
    note["links"] = json!([{"link": "supersedes", "to": "n-2"}]);
    let heard = told(store, prices(), json!([]), json!([note]));
    assert_eq!(heard.len(), 2, "{heard:?}");
    let veli = input(json!({"person": "veli", "session": "v"}));
    let wake = store.moment(Moment::Wake, veli).unwrap().context;
    assert!(wake.contains("something newer is known"), "{wake}");
    assert!(!wake.contains("60"), "{wake}");
}
