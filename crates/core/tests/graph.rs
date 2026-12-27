//! The five questions about how things go together.

mod common;

use alwaysmem_core::{
    Ask, Author, Context, Errand, Found, Listener, Moment, NewNote, NoteKind, Plan, Purse, Reader,
    Ref, Store, Strength, TaskChange,
};
use common::{Fixture, input, note, project};
use serde_json::json;

fn step(store: &mut Store, tool: &str, reads: &[&str], writes: &[&str]) -> Ref {
    let step = json!({"tool": tool, "input": {"command": tool}, "output": "ok", "ok": true, "reads": reads,
        "writes": writes});
    let answer = store.moment(Moment::After, input(step));
    answer.unwrap().event.unwrap()
}

fn add(store: &mut Store, kind: NoteKind, text: &str, more: NewNote) -> Ref {
    let new = NewNote {
        kind,
        text: text.to_owned(),
        ..more
    };
    store.add(&project(), Author::User, new).unwrap().id()
}

fn ask(store: &mut Store, ask: Ask, what: impl ToString) -> Vec<Found> {
    let what = what.to_string();
    store.ask(&project(), ask, Some(&what)).unwrap()
}

fn names(found: &[Found]) -> Vec<&str> {
    found.iter().map(|found| found.what.as_str()).collect()
}

fn from(sources: &[Ref]) -> NewNote {
    NewNote {
        sources: sources.to_vec(),
        ..NewNote::default()
    }
}

#[test]
fn says_why_and_what_rests_on_it() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let change = TaskChange {
        goal: Some("Ödeme sayfasını taşı".to_owned()),
        purpose: Some("Eski sunucu kapanıyor".to_owned()),
        next: Some("Bak".to_owned()),
        ..TaskChange::default()
    };
    let task = store.change_task(&project(), None, change).unwrap().id;
    let read = step(store, "cat ayar.toml", &["ayar.toml"], &[]);
    let other = step(store, "ls", &[], &[]);
    let decision = add(
        store,
        NoteKind::Decision,
        "Stripe yerine Iyzico kullanılacak",
        NewNote {
            reason: Some("Komisyonu daha düşük".to_owned()),
            sources: vec![read],
            ..NewNote::default()
        },
    );
    let why = ask(store, Ask::Why, decision);
    let read = read.to_string();
    let (decision, task) = (decision.to_string(), task.to_string());
    assert_eq!(names(&why), [&decision, &decision, &read, &task]);
    assert_eq!(
        (why[1].text.as_str(), why[1].how.as_str()),
        ("Komisyonu daha düşük", "the reason")
    );
    assert!(why[3].text.contains("Eski sunucu kapanıyor"), "{why:?}");
    let of_the_task = ask(store, Ask::Why, &task);
    assert!(
        of_the_task
            .iter()
            .any(|found| found.text == "Eski sunucu kapanıyor")
    );

    // From the step, from the file by either name, and from nothing.
    assert_eq!(names(&ask(store, Ask::RestsOn, &read)), [&decision]);
    let found = ask(store, Ask::RestsOn, "ayar.toml");
    assert_eq!(names(&found), [&decision]);
    assert!(found[0].how.contains(&read) && found[0].how.contains("read"));
    assert_eq!(ask(store, Ask::RestsOn, "file:/proje/ayar.toml"), found);
    assert_eq!(ask(store, Ask::RestsOn, "/başka/ayar.toml"), []);
    assert_eq!(ask(store, Ask::RestsOn, other), []);

    // What no longer holds isn't told, and what it became is.
    let new = store
        .update(
            decision.parse().unwrap(),
            Author::User,
            note("PayTR kullanılacak"),
        )
        .unwrap()
        .id();
    let why = ask(store, Ask::Why, new);
    assert!(why[0].text.contains("PayTR"), "{why:?}");
    assert!(
        !why.iter().any(|found| found.text.contains("Stripe")),
        "{why:?}"
    );
    assert!(store.ask(&project(), Ask::Why, Some("n-99")).is_err());
    assert!(store.ask(&project(), Ask::Why, Some("bu neden")).is_err());
    assert!(store.ask(&project(), Ask::Why, None).is_err());
}

#[test]
fn finds_what_goes_with_a_file() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let wrote = step(store, "düzenle", &[], &["src/odeme.rs"]);
    let by_step = add(
        store,
        NoteKind::Constraint,
        "Tutarlar kuruş olarak tutulur",
        from(&[wrote]),
    );
    let by_rule = add(
        store,
        NoteKind::Constraint,
        "Önce Ayşe'ye sor",
        NewNote {
            when: Some("src/odeme".to_owned()),
            ..NewNote::default()
        },
    );
    let by_name = add(
        store,
        NoteKind::Decision,
        "odeme.rs tek dosya kalacak",
        NewNote::default(),
    );
    add(
        store,
        NoteKind::Constraint,
        "Türkçe yaz",
        NewNote::default(),
    );
    add(
        store,
        NoteKind::Fact,
        "odeme.rs 400 satır",
        NewNote::default(),
    );
    let found = ask(store, Ask::About, "src/odeme.rs");
    let wanted = [by_rule, by_name, by_step].map(|id| id.to_string());
    assert_eq!(names(&found), wanted);
    assert_eq!(
        names(&ask(store, Ask::About, "/proje/src/odeme.rs")),
        wanted
    );
    assert_eq!(ask(store, Ask::About, "src/baska.rs"), []);
}

#[test]
fn lists_all_of_them() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    for number in 0..120 {
        add(
            store,
            NoteKind::Constraint,
            &format!("Kural {number}"),
            NewNote::default(),
        );
    }
    let elsewhere = Context {
        project: Some("/başka".to_owned()),
        ..Context::default()
    };
    let new = |text: &str| NewNote {
        kind: NoteKind::Constraint,
        ..note(text)
    };
    store
        .add(&elsewhere, Author::User, new("Yalnızca orada"))
        .unwrap();
    store
        .add(&Context::default(), Author::User, new("Her yerde"))
        .unwrap();
    let gone = store
        .add(&project(), Author::User, new("Artık yok"))
        .unwrap()
        .id();
    store.forget(gone, Author::User).unwrap();
    let mehmet = Context {
        person: Some("Mehmet".to_owned()),
        ..project()
    };
    store
        .add(&mehmet, Author::User, new("Mehmet'in sırrı"))
        .unwrap();
    store.set_listener(Listener::Person(None));
    let found = store.ask(&project(), Ask::Constraints, None).unwrap();
    assert_eq!(found.len(), 121);
    assert!(found.iter().all(|found| !found.text.contains("Mehmet")));

    let bare = add(
        store,
        NoteKind::Decision,
        "Rust kullanılacak",
        NewNote::default(),
    );
    let reason = NewNote {
        reason: Some("hızlı".to_owned()),
        ..NewNote::default()
    };
    add(store, NoteKind::Decision, "SQLite kullanılacak", reason);
    let found = store.ask(&project(), Ask::Unexplained, None).unwrap();
    assert_eq!(names(&found), [bare.to_string()]);
}

#[test]
fn says_what_only_a_model_thinks() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let reader = |name: &str| Reader {
        name: name.to_owned(),
        most: 1,
    };
    let plan = Plan {
        since: 0,
        purse: Purse {
            money: 1_000,
            looks: 10,
        },
        small: reader("small"),
        strong: reader("strong"),
        speaks: false,
        writes: true,
        writer: Strength::Small,
        open: None,
        patience: 0,
    };
    let fact = add(
        store,
        NoteKind::Fact,
        "Banka kuruş bekliyor",
        NewNote::default(),
    );
    step(store, "düzenle", &[], &["src/odeme.rs"]);
    let asked = store
        .moment(
            Moment::Message,
            input(json!({"text": "Bankaya tutarı kuruş olarak yolla"})),
        )
        .unwrap()
        .event
        .unwrap();
    store
        .moment(Moment::End, input(json!({"text": "Tamam."})))
        .unwrap();
    let question = store.next_look(&plan, Errand::Write).unwrap().unwrap();
    let answer = json!({"notes": [{"text": "Bankaya tutar kuruş olarak yollanır.", "kind": "constraint",
    "sources": [asked], "links": [
        {"link": "depends_on", "to": fact},
        {"link": "affects", "to": "src/odeme.rs"},
        {"link": "affects", "to": "src/uydurma.rs"},
    ]}]});
    store.hear(&question, None, Ok(&answer)).unwrap();
    let rule = store
        .ask(&project(), Ask::Constraints, None)
        .unwrap()
        .remove(0);
    let about = ask(store, Ask::About, "src/odeme.rs");
    assert_eq!(names(&about), [&rule.what]);
    assert!(about[0].how.starts_with("a model thinks"), "{about:?}");
    assert_eq!(ask(store, Ask::About, "src/uydurma.rs"), []);
    let rests = ask(store, Ask::RestsOn, fact);
    assert_eq!(names(&rests), [&rule.what]);
    assert!(rests[0].how.starts_with("a model thinks"), "{rests:?}");
    let why = ask(store, Ask::Why, &rule.what);
    assert!(
        why.iter()
            .any(|found| found.what == fact.to_string() && found.text.contains("Banka"))
    );
    assert!(
        why.iter()
            .any(|found| found.what == "file:/proje/src/odeme.rs")
    );
}
