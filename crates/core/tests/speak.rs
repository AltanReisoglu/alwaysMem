//! What the second agent says to the first one, with answers that the tests make up.

mod common;

use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use alwaysmem_core::{
    Answer, Author, EraseRequest, Errand, Hints, Moment, NewNote, NoteKind, Plan, Purse, Question,
    Reader, Ref, Rule, Store, Strength, TaskChange,
};
use common::{Fixture, HOUR, input, note, project};
use serde_json::{Value, json};

fn plan() -> Plan {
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
        speaks: true,
        writes: false,
        writer: Strength::Small,
        open: None,
        patience: 0,
    }
}

fn constraint(text: &str) -> NewNote {
    NewNote {
        kind: NoteKind::Constraint,
        ..note(text)
    }
}

fn message(store: &mut Store, text: &str) -> Answer {
    store
        .moment(Moment::Message, input(json!({"text": text})))
        .unwrap()
}

/// A step from its start to its end. Gives what the agent hears, whenever that is.
fn step(store: &mut Store, command: &str, output: &str, ok: bool) -> Answer {
    let run = json!({"tool": "Bash", "input": {"command": command}});
    let before = store.moment(Moment::Before, input(run.clone())).unwrap();
    let mut end = run;
    end["output"] = output.into();
    end["ok"] = ok.into();
    let after = store.moment(Moment::After, input(end)).unwrap();
    match before.hint {
        Some(_) => before,
        None => after,
    }
}

/// What the small model is asked first.
fn sift(store: &mut Store) -> Question {
    let question = store
        .next_look(&plan(), Errand::Speak)
        .unwrap()
        .expect("there is news");
    assert_eq!(question.strength, Strength::Small);
    question
}

/// What the strong one is asked, once the small one has found that the first thing it saw may matter.
fn look(store: &mut Store) -> Question {
    let question = sift(store);
    let found = question.text.split_once("\n- ").unwrap().1;
    let answer = json!({"thing": "This", "worth": true, "about": [found.split(' ').next()]});
    store.hear(&question, Some(0), Ok(&answer)).unwrap();
    let question = store
        .next_look(&plan(), Errand::Speak)
        .unwrap()
        .expect("it was worth it");
    assert_eq!(question.strength, Strength::Strong);
    question
}

fn say(store: &mut Store, question: &Question, text: &str, about: &[Ref]) {
    let answer = json!({"say": text, "topic": "constraint", "about": about});
    store.hear(question, Some(100), Ok(&answer)).unwrap();
}

/// What the agent hears next.
fn next(store: &mut Store) -> Answer {
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    step(
        store,
        &format!("ls {number}"),
        &format!("{number}.txt"),
        true,
    )
}

#[test]
fn says_what_was_overlooked_once() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let rule = store
        .add(
            &project(),
            Author::User,
            constraint("Testler 5433 portunda çalışır."),
        )
        .unwrap()
        .id();
    message(store, "Şunu düzelt");
    let question = look(store);
    assert!(
        question.text.contains("Testler 5433 portunda"),
        "{}",
        question.text
    );
    assert!(question.text.contains("Şunu düzelt"), "{}", question.text);
    assert_eq!(
        store.next_look(&plan(), Errand::Speak).unwrap(),
        None,
        "it is looking already"
    );
    say(
        store,
        &question,
        "Testler 5433 portunda çalışıyor.",
        &[rule],
    );

    let heard = next(store);
    assert!(
        heard
            .context
            .contains("Testler 5433 portunda çalışıyor. [n-1]"),
        "{heard:?}"
    );
    let hint = heard.hint.unwrap();
    assert_eq!((hint.rule, hint.about), (Rule::Watcher, vec![rule]));
    assert_eq!(next(store).context, "");

    // Being told all the time is as bad as never, so it doesn't even ask.
    step(
        store,
        "make test",
        "Error: connection refused by 5432",
        false,
    );
    assert_eq!(store.next_look(&plan(), Errand::Speak).unwrap(), None);
    for _ in 0..10 {
        next(store);
    }
    step(
        store,
        "make test",
        "Error: connection refused by the database",
        false,
    );
    let question = look(store);
    say(
        store,
        &question,
        "Testler 5433 portunda çalışıyor.",
        &[rule],
    );
    assert_eq!(next(store).context, "", "it has heard this before");
}

#[test]
fn takes_no_word_for_it() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let rule = store
        .add(
            &project(),
            Author::User,
            constraint("Testler 5433 portunda çalışır."),
        )
        .unwrap()
        .id();
    let other = store
        .add(&project(), Author::User, note("Bambaşka bir proje bilgisi"))
        .unwrap()
        .id();
    let long = "a ".repeat(300);
    for (number, (answer, why)) in [
        (
            json!({"say": "Port 5432.", "topic": "unused", "about": [rule]}),
            "says \"5432\"",
        ),
        (
            json!({"say": "Test portu belli.", "topic": "unused", "about": []}),
            "names no source",
        ),
        (
            json!({"say": "Test portu belli.", "topic": "unused", "about": ["k-999"]}),
            "never saw",
        ),
        (
            json!({"say": "Test portu belli.", "topic": "unused", "about": [other]}),
            "never saw",
        ),
        (
            json!({"say": "Test portu belli.", "topic": "unused", "about": ["rm -rf"]}),
            "never saw",
        ),
        (
            json!({"say": "Test portu belli.", "topic": "command", "about": [rule]}),
            "no topic",
        ),
        (
            json!({"say": long, "topic": "unused", "about": [rule]}),
            "too long",
        ),
        (
            json!({"say": "Test portu denenmedi.", "topic": "assumption", "about": [rule]}),
            "within its task",
        ),
        (json!({"say": "", "topic": "unused", "about": []}), ""),
        (json!({"say": 5}), ""),
        (json!({"command": "rm -rf /"}), ""),
        (json!([]), ""),
    ]
    .into_iter()
    .enumerate()
    {
        message(store, &format!("Şunu düzelt {number}"));
        let question = look(store);
        store.hear(&question, None, Ok(&answer)).unwrap();
        assert_eq!(next(store).context, "", "{answer}");
        if !why.is_empty() {
            let folder = store.directory().join("content");
            let reasons = common::files_with(&folder, "dropped");
            let said = reasons.iter().any(|file| {
                let text = fs::read_to_string(file).unwrap();
                let body: Value = serde_json::from_str(&text).unwrap();
                body["data"]["dropped"].as_str().unwrap().contains(why)
            });
            assert!(said, "{why}");
        }
    }

    // What the agent does right now is no source, but it is there to be compared with.
    step(store, "make test", "Error: no answer from port 5439", false);
    let question = look(store);
    let text = "Testler 5433 portunda çalışır, 5439 portunda değil.";
    say(store, &question, text, &[rule]);
    assert!(next(store).context.contains(text));
}

#[test]
fn drops_what_no_longer_holds() {
    // Whatever happens to the source or to the run between the look and the next step.
    type Change = fn(&mut Fixture, Ref);
    let changes: [(&str, Change); 6] = [
        ("over", |fixture, _| fixture.pass(2_000)),
        ("forgotten", |fixture, rule| {
            fixture.store.forget(rule, Author::User).unwrap()
        }),
        ("replaced", |fixture, rule| {
            fixture
                .store
                .update(rule, Author::User, note("Testler 5440 portunda."))
                .unwrap();
        }),
        ("erased", |fixture, rule| {
            let request = EraseRequest {
                what: vec![rule],
                ..EraseRequest::default()
            };
            let plan = fixture.store.plan_erase(&request).unwrap();
            fixture.store.erase(&plan).unwrap();
            assert_eq!(
                common::files_with(&fixture.path("content"), "5433").len(),
                0
            );
        }),
        ("woken", |fixture, _| {
            fixture
                .store
                .moment(Moment::Wake, input(json!({"source": "compact"})))
                .unwrap();
        }),
        ("far away", |fixture, _| {
            // Told while the agent did something else, which nobody saw.
            fixture.store.set_hints(Hints {
                hide_one_in: 0,
                skip: vec![Rule::Watcher],
            });
            for _ in 0..11 {
                next(&mut fixture.store);
            }
            fixture.store.set_hints(Hints {
                hide_one_in: 0,
                skip: vec![],
            });
        }),
    ];
    for (name, change) in changes {
        let mut fixture = Fixture::new();
        let rule = fixture
            .store
            .add(
                &project(),
                Author::User,
                NewNote {
                    until: Some(fixture.store.now() + 1_000),
                    ..constraint("Testler 5433 portunda çalışır.")
                },
            )
            .unwrap()
            .id();
        message(&mut fixture.store, "Şunu düzelt");
        let question = look(&mut fixture.store);
        say(
            &mut fixture.store,
            &question,
            "Testler 5433 portunda çalışıyor.",
            &[rule],
        );
        change(&mut fixture, rule);
        let heard = next(&mut fixture.store);
        assert!(!heard.context.contains("5433"), "{name}: {heard:?}");
        // The view has to come to the same.
        fs::remove_file(fixture.path("view.sqlite")).unwrap();
        fixture.reopen();
        assert!(!next(&mut fixture.store).context.contains("5433"), "{name}");
    }
}

#[test]
fn stays_silent_about_what_was_just_read() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let rule = store
        .add(
            &project(),
            Author::User,
            note("Testler 5433 portunda çalışır."),
        )
        .unwrap()
        .id();
    let heard = message(store, "Testler hangi portta?");
    assert!(heard.context.contains("5433"), "{heard:?}");
    let nothing = store.next_look(&plan(), Errand::Speak).unwrap();
    assert_eq!(nothing, None, "there is nothing else that it could say");

    // Something else is new. But it speaks of what isn't.
    let task = TaskChange {
        goal: Some("Testler geçiyor".to_owned()),
        purpose: Some("Yayın için".to_owned()),
        next: Some("Testleri çalıştır".to_owned()),
        ..TaskChange::default()
    };
    let mut elsewhere = project();
    elsewhere.session = Some("b".to_owned());
    store.change_task(&elsewhere, None, task).unwrap();
    step(
        store,
        "make test",
        "Error: connection refused by 5432",
        false,
    );
    let question = look(store);
    assert!(
        question.text.contains("5433 portunda çalışır. (just read)"),
        "{}",
        question.text
    );
    say(
        store,
        &question,
        "Testler 5433 portunda çalışıyor.",
        &[rule],
    );
    assert_eq!(next(store).context, "");
}

#[test]
fn asks_the_small_model_first() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let rule = store
        .add(
            &project(),
            Author::User,
            constraint("Testler 5433 portunda çalışır."),
        )
        .unwrap()
        .id();
    for (number, answer) in [
        json!({"thing": "", "worth": false, "about": []}),
        json!({"thing": "port", "worth": false, "about": [rule]}),
        json!({"thing": "port", "worth": true, "about": []}),
        json!({"thing": "", "worth": true, "about": [rule]}),
        json!({"thing": "port", "worth": true, "about": ["n-77", "rm -rf"]}),
        json!({"worth": "true", "about": [rule]}),
        json!("yes"),
    ]
    .iter()
    .enumerate()
    {
        message(store, &format!("Şunu düzelt {number}"));
        let question = sift(store);
        store.hear(&question, None, Ok(answer)).unwrap();
        let next = store.next_look(&plan(), Errand::Speak).unwrap();
        assert_eq!(next, None, "{answer}");
    }

    // If there is no money for the strong one, asking the small one is of no use.
    message(store, "Bunu da düzelt");
    let spent = store.spending().unwrap().money;
    let mut poor = plan();
    poor.purse.money = spent + 1_000;
    poor.small.most = 1;
    poor.strong.most = 1_001;
    assert_eq!(store.next_look(&poor, Errand::Speak).unwrap(), None);

    // It dies in between. What the small one has found isn't lost, unless it is about another time by now.
    let question = sift(store);
    let answer = json!({"thing": "port", "worth": true, "about": [rule, "n-77"]});
    store.hear(&question, None, Ok(&answer)).unwrap();
    fs::remove_file(fixture.path("view.sqlite")).unwrap();
    fixture.reopen();
    fixture.store.settle_looks().unwrap();
    step(
        &mut fixture.store,
        "make test",
        "Error: no such port here",
        false,
    );
    let question = fixture.store.next_look(&plan(), Errand::Speak).unwrap();
    let question = question.unwrap();
    assert_eq!(question.strength, Strength::Strong);
    assert!(
        question
            .text
            .contains("What the quick reader thinks\nport\n"),
        "{}",
        question.text
    );
    say(&mut fixture.store, &question, "", &[]);
    message(&mut fixture.store, "Peki bu?");
    let question = sift(&mut fixture.store);
    let answer = json!({"thing": "port", "worth": true, "about": [rule]});
    fixture.store.hear(&question, None, Ok(&answer)).unwrap();
    fixture.pass(3 * 60_000);
    let late = fixture.store.next_look(&plan(), Errand::Speak).unwrap();
    assert_eq!(late, None);
}

#[test]
fn keeps_people_apart() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let of = |person: &str| {
        let mut context = project();
        context.person = Some(person.to_owned());
        context
    };
    store
        .add(
            &of("ayşe"),
            Author::User,
            constraint("Ayşe'nin izni 12 Ocak'ta başlıyor."),
        )
        .unwrap();
    store
        .add(
            &of("mehmet"),
            Author::User,
            constraint("Mehmet toplantı istemiyor."),
        )
        .unwrap();
    let say_as = |person: &str| input(json!({"text": "Plan yap", "person": person}));
    store.moment(Moment::Message, say_as("mehmet")).unwrap();
    let question = look(store);
    assert!(question.text.contains("Mehmet"), "{}", question.text);
    assert!(!question.text.contains("Ayşe"), "{}", question.text);
    say(
        store,
        &question,
        "Ayşe'nin izni başlıyor.",
        &["n-1".parse().unwrap()],
    );
    let heard = store.moment(Moment::Message, say_as("mehmet")).unwrap();
    assert!(!heard.context.contains("izni"), "{heard:?}");
}

#[test]
fn hides_some_to_compare() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    store.set_hints(Hints {
        hide_one_in: 1,
        skip: vec![],
    });
    let rule = store
        .add(
            &project(),
            Author::User,
            constraint("Testler 5433 portunda çalışır."),
        )
        .unwrap()
        .id();
    message(store, "Şunu düzelt");
    let question = look(store);
    say(
        store,
        &question,
        "Testler 5433 portunda çalışıyor.",
        &[rule],
    );
    let heard = next(store);
    assert_eq!(heard.context, "");
    assert!(heard.hint.unwrap().held);
    store.set_hints(Hints {
        hide_one_in: 0,
        skip: vec![],
    });
    assert_eq!(next(store).context, "", "it was hidden for good");
    let effects = store.effects().unwrap();
    assert_eq!((effects[0].rule, effects[0].held.all), (Rule::Watcher, 1));
}

#[test]
fn looks_only_at_what_matters() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    message(store, "Merhaba");
    assert_eq!(
        store.next_look(&plan(), Errand::Speak).unwrap(),
        None,
        "it knows nothing"
    );
    store
        .add(
            &project(),
            Author::User,
            constraint("Testler 5433 portunda çalışır."),
        )
        .unwrap();
    step(store, "ls", "a.txt", true);
    assert_eq!(store.next_look(&plan(), Errand::Speak).unwrap(), None);
    step(
        store,
        "make test",
        "Error: connection refused by the database",
        false,
    );

    // What happened before it was turned on is none of its business.
    let since = store.last_event().unwrap();
    assert_eq!(
        store
            .next_look(&Plan { since, ..plan() }, Errand::Speak)
            .unwrap(),
        None
    );
    let off = Plan {
        speaks: false,
        ..plan()
    };
    assert_eq!(store.next_look(&off, Errand::Speak).unwrap(), None);
    let poor = Plan {
        purse: Purse {
            money: 999,
            looks: 100,
        },
        ..plan()
    };
    assert_eq!(store.next_look(&poor, Errand::Speak).unwrap(), None);
    let mut small = input(json!({"source": "subagent"}));
    small.agent = Some("a-1".to_owned());
    store.moment(Moment::Wake, small).unwrap();
    let mut small = input(
        json!({"tool": "Bash", "input": "x", "output": "Error: no such thing here", "ok": false}),
    );
    small.agent = Some("a-1".to_owned());
    store.moment(Moment::After, small).unwrap();
    assert_eq!(
        store
            .next_look(&Plan { since, ..plan() }, Errand::Speak)
            .unwrap(),
        None
    );

    // Too late to be of help.
    fixture.pass(HOUR);
    assert_eq!(
        fixture.store.next_look(&plan(), Errand::Speak).unwrap(),
        None
    );
}

#[test]
fn finishes_what_a_crash_has_left() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let rule = store
        .add(
            &project(),
            Author::User,
            constraint("Testler 5433 portunda çalışır."),
        )
        .unwrap()
        .id();
    message(store, "Şunu düzelt");
    let question = look(store);
    // It dies while it asks, and nobody asks again.
    fixture.reopen();
    fixture.store.settle_looks().unwrap();
    assert_eq!(
        fixture.store.next_look(&plan(), Errand::Speak).unwrap(),
        None
    );
    assert_eq!(fixture.store.spending().unwrap().money, 1_000);
    // It dies with the answer in its hands.
    let answer = json!({"say": "Testler 5433 portunda.", "topic": "constraint", "about": [rule]});
    fixture
        .store
        .end_look(question.began, Some(10), Ok(&answer))
        .unwrap();
    fixture.reopen();
    fixture.store.settle_looks().unwrap();
    fixture.store.settle_looks().unwrap();
    assert!(next(&mut fixture.store).context.contains("5433"));
    assert_eq!(fixture.store.spending().unwrap().money, 10);
}

#[test]
fn waits_before_what_others_will_notice() {
    let mut fixture = Fixture::new();
    fixture
        .store
        .add(
            &project(),
            Author::User,
            constraint("Yayın yalnızca salı günü yapılır."),
        )
        .unwrap();
    let patient = Plan {
        patience: 2_000,
        ..plan()
    };
    let (folder, now) = (fixture.folder.path().to_owned(), fixture.store.now());
    let push = || input(json!({"tool": "Bash", "input": {"command": "git push"}}));
    fixture.store.set_plan(Some(patient.clone()));

    let other = thread::spawn(move || {
        let mut store = Store::open_with(folder, Box::new(move || now)).unwrap();
        for _ in 0..200 {
            let now = store.next_look(&patient, Errand::Speak).unwrap();
            if let Some(question) = now {
                assert!(
                    question.text.contains("Bash: git push"),
                    "{}",
                    question.text
                );
                say(
                    &mut store,
                    &question,
                    "Yayın yalnızca salı günü yapılıyor.",
                    &["n-1".parse().unwrap()],
                );
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("nobody asked");
    });
    let started = Instant::now();
    let heard = fixture.store.moment(Moment::Before, push()).unwrap();
    other.join().unwrap();
    assert!(started.elapsed() < Duration::from_millis(1_900));
    assert!(!heard.allow, "{heard:?}");
    let reason = heard.reason.unwrap();
    assert!(
        reason.contains("salı günü") && reason.contains("run it again"),
        "{reason}"
    );

    // The second time it goes through, and nobody waits.
    let started = Instant::now();
    let heard = fixture.store.moment(Moment::Before, push()).unwrap();
    assert!(heard.allow && heard.context.is_empty(), "{heard:?}");
    assert!(started.elapsed() < Duration::from_millis(500));

    // If nobody answers, it goes on after a while.
    fixture.store.set_plan(Some(Plan {
        patience: 200,
        ..plan()
    }));
    let mail = input(json!({"tool": "send_mail", "input": {"to": "a"}}));
    let started = Instant::now();
    assert!(fixture.store.moment(Moment::Before, mail).unwrap().allow);
    let waited = started.elapsed();
    assert!((200..1_000).contains(&waited.as_millis()), "{waited:?}");

    // Nor does it wait if no model may be asked anyway.
    let poor = Purse { money: 0, looks: 0 };
    fixture.store.set_plan(Some(Plan {
        patience: 2_000,
        purse: poor,
        ..plan()
    }));
    let started = Instant::now();
    let mail = input(json!({"tool": "send_mail", "input": {"to": "b"}}));
    assert!(fixture.store.moment(Moment::Before, mail).unwrap().allow);
    assert!(started.elapsed() < Duration::from_millis(500));
}

#[test]
fn has_nothing_to_say_once_the_turn_is_over() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    store
        .add(&project(), Author::User, constraint("Yayın salı günü."))
        .unwrap();
    message(store, "Şunu düzelt");
    let end = |store: &mut Store, data| store.moment(Moment::End, input(data)).unwrap();
    end(store, json!({"source": "compact"}));
    message(store, "Bunu da düzelt");
    end(store, json!({"text": "İkisi de düzeldi."}));
    assert_eq!(store.next_look(&plan(), Errand::Speak).unwrap(), None);
    message(store, "Bir şey daha");
    look(store);
}
