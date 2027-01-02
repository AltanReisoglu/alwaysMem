//! What of a talk with one person is told to everybody, whatever a model makes of it.

mod common;

use alwaysmem_core::{
    Added, Author, Context, Errand, Moment, NewNote, Open, Plan, Purse, Question, Reader, Ref,
    Store, Strength, TaskChange,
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
    let answer = json!({"messages": messages, "notes": notes});
    told_after(store, open, answer)
}

fn told_after(store: &mut Store, open: Option<Open>, answer: Value) -> Vec<String> {
    let question = ask(store, open);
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
    let old = NewNote {
        reason: Some("Kira borcu var".to_owned()),
        condition: Some("Borç bitene kadar".to_owned()),
        ..old
    };
    store.add(&ayse, Author::User, old).unwrap();
    let id = says(store, "ayse", "Kahve 95 lira, bunu herkes bilsin.");
    let judged = json!([{"id": id, "about": ["fiyatlar"], "private": "", "tell_everybody": true}]);
    let heard = told(store, prices(), judged, json!([one(PRICE, id, true)]));
    assert_eq!(heard, [PRICE]);
    assert_eq!(all(store).len(), 1, "it takes the place of the private one");
    assert!(
        !wake(store, "can").contains("orç"),
        "why she wanted it is still hers"
    );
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

/// What a model says about the sentences of a message: an open one is empty, otherwise it is what is private in it.
fn judged(id: Ref, sentences: &[&str]) -> Value {
    let each = sentences.iter().enumerate().map(|(number, private)| {
        let about = if private.is_empty() { "fiyatlar" } else { "something else" };
        json!({"id": format!("{id}.{}", number + 1), "about": [about], "private": private, "tell_everybody": false})
    });
    each.collect()
}

/// What another person gets to hear.
fn wake(store: &mut Store, person: &str) -> String {
    let who = input(json!({"person": person, "session": person}));
    store.moment(Moment::Wake, who).unwrap().context
}

const GIFT: &str = "Kiraz desenli defterin fiyatı 85 lira, stokta 40 tane var. Mert de bilsin. Bir de \
    Mert'in doğum günü için ona sürpriz olarak dolma kalem aldım, bunu sakın ona söyleme.";

#[test]
fn a_secret_closes_its_own_sentence_and_not_the_price_before_it() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let id = says(store, "ayse", GIFT);
    let gift = judged(id, &["", "", "doğum günü sürprizi, dolma kalem"]);
    let price = one("Kiraz desenli defter 85 lira, 40 tane var.", id, true);
    let secret = one("Ayşe Mert'e doğum günü için dolma kalem aldı.", id, false);
    let heard = told(store, prices(), gift, json!([price, secret]));
    let [heard] = &heard[..] else {
        panic!("{heard:?}")
    };
    assert!(heard.starts_with("ayse, 2"), "{heard}");
    assert!(heard.contains("\"Kiraz desenli defterin fiyatı 85 lira, stokta 40 tane var."));
    let mert = wake(store, "mert");
    assert!(mert.contains("85 lira"), "{mert}");
    for word in ["kalem", "sürpriz", "doğum"] {
        assert!(!mert.contains(word), "{word}: {mert}");
    }
    assert!(wake(store, "ayse").contains("dolma kalem"));
}

/// The first sentence is open in each of these, and still nobody else hears it.
#[test]
fn some_things_keep_every_sentence_private() {
    let coffee = "Kahve 95 lira oldu.";
    let cases: [(&str, &str, &[&str], &[&str]); 9] = [
        (
            "it points back",
            "Bunu kimseye söyleme.",
            &["", "gizli"],
            &[],
        ),
        (
            "it points back, in other words",
            "Aramızda kalsın.",
            &["", ""],
            &[],
        ),
        (
            "it means all of it",
            "Dükkânı satıyorum, bunların hiçbirini kimseye söyleme.",
            &["", "dükkânı satıyor"],
            &[],
        ),
        (
            "the model doesn't say what the secret is",
            "Mert'e pahalı bir kalem aldım, ona söyleme.",
            &["", ""],
            &[],
        ),
        (
            "the model means another secret",
            "Mert'e pahalı bir kalem aldım, ona söyleme.",
            &["", "kahve fiyatı"],
            &[],
        ),
        (
            "there is a password in it",
            "Parola: kiraz-1234 olarak değişti.",
            &["", "parola"],
            &[],
        ),
        (
            "a private note fits none of them",
            "Bugün hava güzel.",
            &["", "hava"],
            &["Ayşe'nin bankaya borcu var."],
        ),
        (
            "a private note says the same",
            "Bugün hava güzel.",
            &["", "hava"],
            &["Kahve 95 lira oldu."],
        ),
        ("nobody has judged it", "Bugün hava güzel.", &[], &[]),
    ];
    for (why, next, private, notes) in cases {
        let mut fixture = Fixture::new();
        let store = &mut fixture.store;
        let id = says(store, "ayse", &format!("{coffee} {next}"));
        let mut all_notes = vec![one(PRICE, id, true)];
        all_notes.extend(notes.iter().map(|text| one(text, id, false)));
        let heard = told(store, prices(), judged(id, private), json!(all_notes));
        assert_eq!(heard, [""; 0], "{why}");
        let can = wake(store, "can");
        assert!(!can.contains("95"), "{why}: {can}");
    }
}

/// The note itself stays with her, and everybody else hears the open sentence in her words.
#[test]
fn nothing_that_a_model_mixes_in_is_told() {
    let words = r#"ayse, 2026-12-01: "Kahve 95 lira oldu.""#;
    for mixed in [
        "Kahve 95 lira, Ayşe boşanıyor.",
        "Kahve 95 lira, boşanma yüzünden.",
        "Kahve 95 lira, avukat parası için.",
    ] {
        let mut fixture = Fixture::new();
        let store = &mut fixture.store;
        let id = says(
            store,
            "ayse",
            "Kahve 95 lira oldu. 2026-12-20 günü boşanıyorum, avukat tuttum.",
        );
        let mut note = one(mixed, id, true);
        note["condition"] = json!("avukat çalıştığı sürece");
        note["until"] = json!("2026-12-20");
        let heard = told(store, prices(), judged(id, &["", "boşanma"]), json!([note]));
        assert_eq!(heard, [words], "{mixed}");
        let can = wake(store, "can");
        for word in ["boşan", "vukat", "12-20"] {
            assert!(!can.contains(word), "{word}: {can}");
        }
        assert!(all(store).iter().any(|note| note.text == mixed), "{mixed}");
        let ayse = wake(store, "ayse");
        assert!(ayse.contains(mixed), "{ayse}");
    }
}

#[test]
fn a_note_that_says_no_more_is_told_once() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let id = says(
        store,
        "ayse",
        "Kahve 2026-12-20 gününe kadar 95 lira. Boşanıyorum, avukat tuttum.",
    );
    let mut note = one("Kahve 95 lira.", id, true);
    note["until"] = json!("2026-12-20");
    let heard = told(store, prices(), judged(id, &["", "boşanma"]), json!([note]));
    assert_eq!(heard.len(), 1);
    let notes = all(store);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].until.is_some(), "her own words say until when");
}

/// A later note that only rests on an open message, but has a word of what was private before.
#[test]
fn what_was_private_in_an_older_message_stays_private() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let first = says(
        store,
        "ayse",
        "Kahve 95 lira oldu. Yarın ameliyat oluyorum.",
    );
    told(
        store,
        prices(),
        judged(first, &["", "kalp hastalığı"]),
        json!([one(PRICE, first, true)]),
    );
    let next = says(store, "ayse", "Çay 30 lira oldu.");
    for mixed in [
        "Çay 30 lira, ameliyattan dolayı.",
        "Çay 30 lira, yarınki ameliyat için.",
    ] {
        let heard = told(
            store,
            prices(),
            json!([open(next)]),
            json!([one(mixed, next, true)]),
        );
        assert_eq!(heard.len(), 1, "{heard:?}");
        says(store, "ayse", "Tamam.");
    }

    // In the same look, also the words that the model has for it.
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let first = says(
        store,
        "ayse",
        "Kahve 95 lira oldu. Yarın ameliyat oluyorum.",
    );
    let next = says(store, "ayse", "Çay 30 lira oldu.");
    let mut sentences = judged(first, &["", "kalp hastalığı"]);
    sentences.as_array_mut().unwrap().push(open(next));
    let notes = json!([
        one("Çay 30 lira, kalbi yüzünden.", next, true),
        one("Çay 30 lira, ameliyatı var.", next, true)
    ]);
    assert_eq!(told(store, prices(), sentences, notes), [""; 0]);
}

/// Also if the model calls a sentence open that isn't about what its note says.
#[test]
fn everybody_only_hears_the_sentence_that_the_note_is_about() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let id = says(
        store,
        "ayse",
        "Kahve 95 lira oldu. Salı günü kapalıyız. Dün hastaneye gittim.",
    );
    let sentences = judged(id, &["", "", "sağlık"]);
    let heard = told(
        store,
        prices(),
        sentences,
        json!([one("Salı kapalıyız.", id, true)]),
    );
    let [heard] = &heard[..] else {
        panic!("{heard:?}")
    };
    assert!(heard.ends_with(": \"Salı günü kapalıyız.\""), "{heard}");
}

#[test]
fn everybody_hears_a_change_after_a_partly_open_message() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let first = says(
        store,
        "ayse",
        "Kahve 95 lira oldu. Boşanıyorum, avukat tuttum.",
    );
    let heard = told(
        store,
        prices(),
        judged(first, &["", "boşanma"]),
        json!([one(PRICE, first, true)]),
    );
    assert_eq!(heard.len(), 1);

    let next = says(store, "ayse", "Vazgeçtim, kahve yine 85 lira.");
    let mut note = one("Kahve yine 85 lira.", next, true);
    note["sources"] = json!([next, first]);
    note["links"] = json!([{"link": "supersedes", "to": "n-1"}]);
    // What was private in the first message still is.
    let mut mixed = note.clone();
    mixed["text"] = json!("Kahve 85 lira, avukat tuttu.");
    let heard = told(store, prices(), json!([open(next)]), json!([note, mixed]));
    assert_eq!(heard.len(), 2, "{heard:?}");
    let can = wake(store, "can");
    assert!(can.contains("85 lira") && !can.contains("avukat"), "{can}");
}

fn quiet(id: Ref, from: &str, to: &str) -> Value {
    json!({"quiet": [{"id": id, "from": from, "to": to}], "notes": [], "messages": []})
}

const MEETING: &str =
    "2031-01-02 cumartesi 17:15 ile 17:45 arası bana yazma, avukatla boşanmayı konuşacağım.";

#[test]
fn everybody_hears_when_not_to_write_to_somebody_but_not_why() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let id = says(store, "mert", MEETING);
    let mut answer = quiet(id, "2031-01-02 17:15", "2031-01-02 17:45");
    answer["notes"] = json!([one(
        "Mert 17:15 ile 17:45 arası avukatla boşanmayı konuşacak.",
        id,
        false
    )]);
    let rule = "Don't write to mert from 2031-01-02 17:15 until 2031-01-02 17:45";
    assert_eq!(told_after(store, prices(), answer), [rule]);
    let ayse = wake(store, "ayse");
    assert!(ayse.contains(rule), "{ayse}");
    assert!(
        !ayse.contains("avukat") && !ayse.contains("boşan"),
        "{ayse}"
    );
    assert!(wake(store, "mert").contains("avukat"));
    let notes = all(store);
    let rule = notes.iter().find(|note| note.belongs_to.is_none()).unwrap();
    assert!(rule.until.is_some(), "it ends by itself");

    let id = says(
        store,
        "ayse",
        "Her gün 22:00 ile 08:00 arası bana yazma, uyuyorum.",
    );
    let heard = told_after(store, prices(), quiet(id, "22:00", "08:00"));
    assert!(
        heard.contains(&"Don't write to ayse between 22:00 and 08:00, on any day".to_owned()),
        "{heard:?}"
    );
}

#[test]
fn a_quiet_time_needs_the_words_of_the_person() {
    let (from, to) = ("2031-01-02 17:15", "2031-01-02 17:45");
    let hushed = format!("{MEETING} Bunu kimseye söyleme.");
    let past = "2020-01-02 17:15 ile 17:45 arası bana yazma.";
    let cases = [
        ("nobody said this time", MEETING, from, "2031-01-02 19:00"),
        (
            "nobody said this day",
            MEETING,
            "2031-03-04 17:15",
            "2031-03-04 17:45",
        ),
        ("it ends before it begins", MEETING, to, from),
        ("only one of them has a day", MEETING, from, "17:45"),
        (
            "there are words in it",
            MEETING,
            from,
            "2031-01-02 17:45 avukat",
        ),
        ("it is no time", MEETING, from, "avukat"),
        ("it is empty", MEETING, "", ""),
        ("it is a secret", &hushed, from, to),
        (
            "there are words in place of a time",
            MEETING,
            "avukat",
            "17:45",
        ),
        ("it is over", past, "2020-01-02 17:15", "2020-01-02 17:45"),
    ];
    for (why, message, from, to) in cases {
        let mut fixture = Fixture::new();
        let store = &mut fixture.store;
        let id = says(store, "mert", message);
        assert_eq!(
            told_after(store, prices(), quiet(id, from, to)),
            [""; 0],
            "{why}"
        );
    }
    // Somebody else has written it, such as a mail that came in as a message.
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let said = input(json!({"text": MEETING, "person": "mert", "outside": true}));
    let id = store.moment(Moment::Message, said).unwrap().event.unwrap();
    store
        .moment(
            Moment::End,
            input(json!({"text": "Tamam.", "person": "mert"})),
        )
        .unwrap();
    assert_eq!(told_after(store, prices(), quiet(id, from, to)), [""; 0]);

    // Without the word of the owner nothing is told to everybody.
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let id = says(store, "mert", MEETING);
    assert_eq!(told_after(store, None, quiet(id, from, to)), [""; 0]);
}

#[test]
fn a_longer_message_is_judged_sentence_by_sentence() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let short = says(store, "ayse", "Kahve 95 lira oldu.");
    let long = says(store, "ayse", GIFT);
    let question = ask(store, prices());
    let schema = &question.schema["properties"]["messages"]["items"]["properties"]["id"]["enum"];
    let ids = [1, 2, 3].map(|number| format!("{long}.{number}"));
    assert_eq!(*schema, json!([short, ids[0], ids[1], ids[2]]));
    let last = format!("[{}] Bir de Mert'in doğum günü", ids[2]);
    assert!(question.text.contains(&last), "{}", question.text);
}

/// Everybody reads a task that began with nobody in particular, also what the memory agent writes into it in a talk.
#[test]
fn a_task_of_everybody_takes_nothing_private_from_a_talk() {
    for (open, wanted) in [(prices(), 1), (None, 0)] {
        let mut fixture = Fixture::new();
        let store = &mut fixture.store;
        let task = TaskChange {
            goal: Some("Fiyat listesi hazır".to_owned()),
            purpose: Some("Müşteriler soruyor".to_owned()),
            next: Some("Listeyi yaz".to_owned()),
            ..TaskChange::default()
        };
        let task = store.change_task(&project(), None, task).unwrap().id;
        let id = says(
            store,
            "ayse",
            "Fiyat listesine kahveyi 95 lira yaz. Boşanıyorum, avukat tuttum.",
        );
        let question = ask(store, open);
        let answer = json!({"notes": [], "messages": judged(id, &["", "boşanma"]), "task": {
            "id": task,
            "questions": ["Avukat ne zaman geliyor?", "Boşanma bitince ne olacak?"],
            "requirements": [
                {"what": "Kahveyi 95 lira yaz", "source": id},
                {"what": "Ayşe avukat tuttu", "source": id},
            ],
        }});
        store.hear(&question, Some(1), Ok(&answer)).unwrap();
        let task = store.task(task).unwrap().task;
        assert_eq!(task.questions, [""; 0]);
        assert_eq!(task.requirements.len(), wanted, "{:?}", task.requirements);
        assert!(!wake(store, "mert").contains("vukat"));
    }
}

#[test]
fn her_own_task_takes_what_she_says() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let id = says(store, "ayse", "Boşanıyorum, avukat bul.");
    let question = ask(store, prices());
    let answer = json!({"notes": [], "messages": [], "task": {"id": "new", "goal": "Avukat bulundu",
        "purpose": "Boşanma için", "next": "Avukat ara", "requirements": [{"what": "Avukat bul", "source": id}]}});
    store.hear(&question, Some(1), Ok(&answer)).unwrap();
    assert!(wake(store, "ayse").contains("Avukat bulundu"));
    assert!(!wake(store, "mert").contains("vukat"));
}

/// A model also names the sentence as the source of a note.
#[test]
fn a_note_can_rest_on_a_sentence() {
    let message = "Kahve 95 lira oldu. Boşanıyorum, avukat tuttum.";
    let cases = [
        // The note, the sentence it names, whether the rest of the answer has a private note about the first sentence
        ("the open sentence", PRICE, 1, None, 1),
        ("the private one", PRICE, 2, None, 0),
        ("one that isn't there", PRICE, 7, None, 1),
        ("a private note about the open one", PRICE, 1, Some(1), 0),
        ("a private note about the private one", PRICE, 1, Some(2), 1),
        ("a private note about none of them", PRICE, 1, Some(7), 0),
    ];
    for (why, text, sentence, private, heard) in cases {
        let mut fixture = Fixture::new();
        let store = &mut fixture.store;
        let id = says(store, "ayse", message);
        let named = |mut note: Value, sentence: i32| {
            note["sources"] = json!([format!("{id}.{sentence}")]);
            note
        };
        let mut notes = vec![named(one(text, id, true), sentence)];
        notes.extend(
            private.map(|sentence| named(one("Önemli bir haber verdi.", id, false), sentence)),
        );
        let count = notes.len();
        let told = told(store, prices(), judged(id, &["", "boşanma"]), json!(notes));
        assert_eq!(told.len(), heard, "{why}: {told:?}");
        assert_eq!(all(store).len(), count, "{why}: nothing is lost");
    }
}

/// The name of a file can say something too, so only a whole open message takes it along.
#[test]
fn no_file_name_goes_along_with_a_part_of_a_message() {
    for (rest, is_linked) in [("", true), (" Boşanıyorum, avukat tuttum.", false)] {
        let mut fixture = Fixture::new();
        let store = &mut fixture.store;
        let text = format!("Kahve 95 lira oldu.{rest}");
        let said = input(json!({"text": text, "person": "ayse"}));
        let id = store.moment(Moment::Message, said).unwrap().event.unwrap();
        let read = json!({"person": "ayse", "tool": "Read", "call": "1", "reads": ["dilekce.md"], "ok": true});
        store.moment(Moment::Before, input(read.clone())).unwrap();
        store.moment(Moment::After, input(read)).unwrap();
        store
            .moment(
                Moment::End,
                input(json!({"text": "Tamam.", "person": "ayse"})),
            )
            .unwrap();
        let mut note = one(PRICE, id, true);
        note["links"] = json!([{"link": "affects", "to": "dilekce.md"}]);
        let sentences = if is_linked {
            json!([open(id)])
        } else {
            judged(id, &["", "boşanma"])
        };
        assert_eq!(told(store, prices(), sentences, json!([note])).len(), 1);
        let links = store.links("n-1").unwrap();
        let is_named = links.iter().any(|link| link.2.contains("dilekce"));
        assert_eq!(is_named, is_linked, "{links:?}");
    }
}

#[test]
fn a_sentence_that_is_too_long_stays_with_her() {
    for (words, heard) in [(1, 1), (60, 0)] {
        let mut fixture = Fixture::new();
        let store = &mut fixture.store;
        let words = "bundan sonra ".repeat(words);
        let text = format!("Kahve {words}95 lira. Boşanıyorum, avukat tuttum.");
        let id = says(store, "ayse", &text);
        let sentences = judged(id, &["", "boşanma"]);
        let told = told(store, prices(), sentences, json!([one(PRICE, id, true)]));
        assert_eq!(told.len(), heard, "{told:?}");
        assert_eq!(all(store).len(), 1);
        assert!(wake(store, "ayse").contains("95 lira"));
    }
}

/// In a real rehearsal the agent wrote the new price down for Ayşe alone. The model saw that and didn't write it again,
/// so Mert was told the old one.
#[test]
fn everybody_hears_of_a_change_that_the_agent_wrote_down_for_one_person() {
    let ayse = Context {
        person: Some("ayse".to_owned()),
        ..project()
    };
    let change = "Kiraz defterin fiyatını 95 liraya çıkardık.";
    let closed = json!({"about": ["something else"], "private": "fiyat", "tell_everybody": false});
    let cases = [
        ("the change is open", change, None, true),
        ("it isn't", change, Some(closed), false),
        (
            "she wants it kept",
            "Kiraz defterin fiyatını 95 liraya çıkardık, aramızda.",
            None,
            false,
        ),
    ];
    for (why, text, judgement, is_told) in cases {
        let mut fixture = Fixture::new();
        let store = &mut fixture.store;
        let first = says(store, "ayse", GIFT);
        let old = note("Kiraz desenli defter 85 TL, stokta 40 adet");
        let Added::New { id: old, .. } = store.add(&ayse, Author::Agent, old).unwrap() else {
            panic!("it is new");
        };
        let gift = note("Mert'in doğum gününe dolma kalem alındı");
        store.add(&ayse, Author::Agent, gift).unwrap();
        let sentences = judged(first, &["", "", "doğum günü sürprizi, dolma kalem"]);
        let heard = told(store, prices(), sentences, json!([]));
        assert_eq!(
            heard.len(),
            1,
            "the agent had written it for her alone: {heard:?}"
        );
        assert!(
            heard[0].contains("85 lira") && !heard[0].contains("kalem"),
            "{heard:?}"
        );

        let next = says(store, "ayse", text);
        let new = note("Kiraz desenli defter 95 TL, stokta 40 adet");
        store.update(old, Author::Agent, new).unwrap();
        let mut judgement = judgement.unwrap_or_else(|| open(next));
        judgement["id"] = json!(next);
        told(store, prices(), json!([judgement]), json!([]));
        let mert = wake(store, "mert");
        assert_eq!(mert.contains("95 liraya"), is_told, "{why}: {mert}");
        assert_eq!(mert.contains("is newer"), is_told, "{why}: {mert}");
        assert!(
            !mert.contains("kalem") && !mert.contains("95 TL"),
            "{why}: {mert}"
        );
    }
}

#[test]
fn what_everybody_hears_already_is_not_told_twice() {
    let ayse = Context {
        person: Some("ayse".to_owned()),
        ..project()
    };
    // Either the model has written it too, or the agent has shared it itself.
    for (share, by_the_model) in [(false, true), (true, false)] {
        let mut fixture = Fixture::new();
        let store = &mut fixture.store;
        let id = says(store, "ayse", "Kahve 95 lira oldu.");
        let new = NewNote {
            share,
            ..note("Kahve artık 95 TL")
        };
        store.add(&ayse, Author::Agent, new).unwrap();
        let notes = if by_the_model {
            json!([one(PRICE, id, true)])
        } else {
            json!([])
        };
        let heard = told(store, prices(), json!([open(id)]), notes);
        assert_eq!(heard.len(), 1, "{heard:?}");
    }
}

#[test]
fn the_rest_of_a_message_stays_private_after_the_agent_wrote_down_its_open_part() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let ayse = Context {
        person: Some("ayse".to_owned()),
        ..project()
    };
    let first = says(store, "ayse", GIFT);
    let price = note("Kiraz desenli defter 85 TL");
    store.add(&ayse, Author::Agent, price).unwrap();
    let sentences = judged(first, &["", "", "doğum günü sürprizi, dolma kalem"]);
    assert_eq!(told(store, prices(), sentences, json!([])).len(), 1);

    let next = says(store, "ayse", "Kiraz desenli ajanda 30 lira oldu.");
    let mixed = one(
        "Kiraz desenli ajanda 30 lira, dolma kalem alındı.",
        next,
        true,
    );
    let heard = told(store, prices(), json!([open(next)]), json!([mixed]));
    assert!(
        !heard.iter().any(|text| text.contains("kalem")),
        "{heard:?}"
    );
}
