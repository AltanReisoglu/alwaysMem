//! The life of an agent in a few lines, with answers that the tests make up.

mod common;

use std::fs;

use alwaysmem_core::{
    Author, EraseRequest, Errand, Line, Listener, Moment, Plan, Problem, Purse, Question, Reader,
    Ref, Scope, Store, Strength,
};
use common::{Fixture, HOUR, files_with, input, note, project};
use serde_json::{Value, json};

const ROOM: usize = alwaysmem_core::ROOM_OF_A_LIFE;

fn plan() -> Plan {
    let reader = |name: &str| Reader {
        name: name.to_owned(),
        most: 1,
    };
    Plan {
        since: 0,
        purse: Purse {
            money: 1_000_000,
            looks: 1_000_000,
        },
        small: reader("small"),
        strong: reader("strong"),
        speaks: false,
        writes: true,
        writer: Strength::Small,
        open: None,
        patience: 0,
    }
}

fn message(store: &mut Store, text: &str, person: Option<&str>) -> Ref {
    let message = json!({"text": text, "person": person});
    let answer = store.moment(Moment::Message, input(message));
    answer.unwrap().event.unwrap()
}

fn end(store: &mut Store, text: &str, person: Option<&str>) -> Ref {
    let answer = store.moment(Moment::End, input(json!({"text": text, "person": person})));
    answer.unwrap().event.unwrap()
}

fn next(store: &mut Store) -> Option<Question> {
    store.next_look(&plan(), Errand::Write).unwrap()
}

fn hear(store: &mut Store, question: &Question, answer: &Value) {
    store.hear(question, Some(1), Ok(answer)).unwrap();
}

/// Whether it is about lines that are to become one, or about steps whose line is gone.
fn is_for_a_line(question: &Question) -> bool {
    question.schema["properties"]["line"].is_object()
}

/// One turn with a line about it.
fn turn(store: &mut Store, what: &str, person: Option<&str>) {
    message(store, what, person);
    end(store, "Tamam.", person);
    let question = next(store).expect("the turn has to be read");
    assert!(!is_for_a_line(&question), "{}", question.text);
    let line = format!("{what} istendi ve yapıldı.");
    hear(
        store,
        &question,
        &json!({"what_happened": [{"text": line, "last": ""}]}),
    );
}

fn life(store: &mut Store) -> Vec<Line> {
    let (lines, left_out) = store.life(Scope::Everything, ROOM).unwrap();
    assert_eq!(left_out, 0);
    lines
}

fn texts(lines: &[Line]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

fn levels(lines: &[Line]) -> Vec<u32> {
    lines.iter().map(|line| line.level).collect()
}

/// Answers every question about lines with this, and gives how many there were.
fn fold(store: &mut Store, answer: &str) -> usize {
    let mut asked = 0;
    while let Some(question) = next(store) {
        assert!(is_for_a_line(&question), "{}", question.text);
        hear(store, &question, &json!({"line": answer}));
        asked += 1;
    }
    asked
}

#[test]
fn says_what_a_turn_was_about() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let asked = message(store, "Rezervasyonu 14:30'a al", None);
    let ran = store
        .moment(
            Moment::After,
            input(
                json!({"tool": "takvim", "input": {"saat": "14:30"}, "output": "ok", "ok": true}),
            ),
        )
        .unwrap()
        .event
        .unwrap();
    let done = end(store, "Aldım. Raporu da yazdım.", None);
    let question = next(store).unwrap();
    hear(
        store,
        &question,
        &json!({"what_happened": [
            {"text": "Rezervasyon 14:30'a alındı.", "last": ran},
            {"text": "Rapor yazıldı.", "last": "k-999"},
        ]}),
    );
    let lines = life(store);
    assert_eq!(
        texts(&lines),
        ["Rezervasyon 14:30'a alındı.", "Rapor yazıldı."]
    );
    assert_eq!(
        (lines[0].first, lines[0].last, lines[0].steps),
        (asked, ran, 2)
    );
    assert_eq!(
        (lines[1].first, lines[1].last, lines[1].steps),
        (done, done, 1)
    );

    // Down to the steps.
    let opened = store.open_line(lines[0].id).unwrap();
    let steps: Vec<Ref> = opened.steps.iter().map(|step| step.id).collect();
    assert_eq!((steps, opened.lines.len()), (vec![asked, ran], 0));
    assert!(store.open_line(asked).is_err());

    // Whoever wakes up hears of it.
    let packet = store.moment(Moment::Wake, input(json!({}))).unwrap();
    assert!(
        packet.context.contains("What happened before"),
        "{packet:?}"
    );
    assert!(packet.context.contains("Rapor yazıldı."), "{packet:?}");

    // Nobody has said that, so it isn't there.
    message(store, "Bir de listeye bak", None);
    end(store, "Baktım.", None);
    let question = next(store).unwrap();
    hear(
        store,
        &question,
        &json!({"what_happened": [{"text": "Listede 47 kişi vardı.", "last": ""}]}),
    );
    assert_eq!(life(store).len(), 2);
    assert_eq!(
        files_with(&store.directory().join("content"), "says \\\"47\\\"").len(),
        1
    );
    assert_eq!(next(store), None);

    // What was forgotten isn't told, whoever said it.
    let forgotten = store
        .add(&project(), Author::User, note("Rapor yazıldı."))
        .unwrap()
        .id();
    store.forget(forgotten, Author::User).unwrap();
    assert_eq!(texts(&life(store)), ["Rezervasyon 14:30'a alındı."]);
    assert!(store.open_line(lines[1].id).is_err());
}

#[test]
fn makes_one_line_of_ten() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    for day in 1..=14 {
        turn(store, &format!("Rapor {day}"), None);
    }
    assert_eq!((next(store), life(store).len()), (None, 14));
    turn(store, "Rapor 15", None);
    let question = next(store).unwrap();
    assert!(is_for_a_line(&question));
    assert!(
        question.text.contains("Rapor 1 istendi") && question.text.contains("Rapor 10 istendi"),
        "{}",
        question.text
    );
    assert!(!question.text.contains("Rapor 11"), "{}", question.text);
    hear(store, &question, &json!({"line": "On rapor yazıldı."}));
    let lines = life(store);
    assert_eq!(levels(&lines), [2, 1, 1, 1, 1, 1]);
    assert_eq!(
        (lines[0].text.as_str(), lines[0].steps),
        ("On rapor yazıldı.", 20)
    );
    let opened = store.open_line(lines[0].id).unwrap();
    assert_eq!((opened.lines.len(), opened.steps.len()), (10, 0));
    assert_eq!(opened.lines[9].text, "Rapor 10 istendi ve yapıldı.");

    // A number that is nowhere, and a model that never answers. There is a line all the same.
    for day in 16..=25 {
        turn(store, &format!("Rapor {day}"), None);
    }
    assert_eq!(fold(store, "Toplam 370 rapor yazıldı."), 1);
    let shortened = "Rapor 11 istendi ve yapıldı. … Rapor 20 istendi ve yapıldı.";
    assert_eq!(life(store)[1].text, shortened);
    for day in 26..=35 {
        turn(store, &format!("Rapor {day}"), None);
    }
    let problem = Problem {
        text: "no sense".to_owned(),
        is_down: false,
    };
    let mut asked = 0;
    for _ in 0..10 {
        if let Some(question) = next(store) {
            store.hear(&question, Some(1), Err(&problem)).unwrap();
            asked += 1;
        }
        fixture
            .now
            .fetch_add(4 * HOUR, std::sync::atomic::Ordering::SeqCst);
    }
    assert_eq!(asked, 3);
    let lines = life(store);
    assert_eq!(levels(&lines), [2, 2, 2, 1, 1, 1, 1, 1]);
    assert!(lines[2].text.starts_with("Rapor 21"), "{lines:?}");

    // The log says the same.
    fs::remove_file(fixture.path("view.sqlite")).unwrap();
    fixture.reopen();
    assert_eq!(life(&mut fixture.store), lines);
    assert_eq!(next(&mut fixture.store), None);
}

#[test]
fn stays_a_page_after_a_thousand_turns() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let long = "uzun bir cümle ".repeat(20);
    for number in 0..1_200 {
        turn(store, &format!("İş {number}"), None);
        fold(store, &long);
    }
    let lines = life(store);
    let length: usize = lines
        .iter()
        .map(|line| line.describe().chars().count())
        .sum();
    assert!(length <= ROOM, "{length}");
    assert_eq!(lines[0].first, Ref::Event(1));
    assert_eq!(lines[0].level, 3);
    assert_eq!(lines.iter().map(|line| line.steps).sum::<u64>(), 2_400);
    assert!(levels(&lines).is_sorted_by(|older, newer| older >= newer));

    // With little room, every level loses the oldest first.
    let (some, left_out) = store.life(Scope::Everything, 2_000).unwrap();
    assert!(left_out > 0);
    assert_eq!(some.last(), lines.last());
    assert_eq!(some[0].level, 3);
    let packet = store.moment(Moment::Wake, input(json!({}))).unwrap();
    assert!(packet.context.contains("more lines. Ask for the life"));
    assert!(packet.context.chars().count() <= 9_000);
}

#[test]
fn keeps_the_life_with_one_person_from_the_others() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    for number in 0..15 {
        turn(store, &format!("Ayşe'nin işi {number}"), Some("Ayşe"));
        turn(store, &format!("Mehmet'in işi {number}"), Some("Mehmet"));
        turn(store, &format!("Ortak iş {number}"), None);
    }
    let mut asked = 0;
    while let Some(question) = next(store) {
        let names = ["Ayşe'nin", "Mehmet'in", "Ortak"];
        let found: Vec<&str> = names
            .into_iter()
            .filter(|name| question.text.contains(name))
            .collect();
        let [name] = found[..] else {
            panic!("{}", question.text)
        };
        hear(store, &question, &json!({"line": format!("{name} on iş")}));
        asked += 1;
    }
    assert_eq!(asked, 3);
    for (person, other) in [("Ayşe", "Mehmet"), ("Mehmet", "Ayşe")] {
        store.set_listener(Listener::Person(Some(person.to_owned())));
        let lines = life(store);
        assert_eq!(lines.len(), 12);
        assert!(!lines.iter().any(|line| line.describe().contains(other)));
        let packet = store
            .moment(Moment::Wake, input(json!({"person": person})))
            .unwrap();
        assert!(packet.context.contains("Ortak iş"), "{}", packet.context);
        assert!(!packet.context.contains(other), "{}", packet.context);
    }
    store.set_listener(Listener::Person(None));
    assert!(
        life(store)
            .iter()
            .all(|line| line.text.starts_with("Ortak"))
    );
    store.set_listener(Listener::Owner);
    let hidden = life(store)
        .into_iter()
        .find(|line| line.person.as_deref() == Some("Ayşe"));
    store.set_listener(Listener::Person(Some("Mehmet".to_owned())));
    assert!(store.open_line(hidden.unwrap().id).is_err());
}

#[test]
fn finds_new_words_after_erasing() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    for number in 0..115 {
        let what = match number {
            37 => "Zeytin alerjisi".to_owned(),
            _ => format!("İş {number}"),
        };
        turn(store, &what, None);
        fold(store, "Zeytin dahil on şey");
    }
    let before = life(store);
    assert_eq!(levels(&before), [vec![2; 11], vec![1; 5]].concat());
    for number in 115..155 {
        turn(store, &format!("İş {number}"), None);
        fold(store, "Zeytin dahil on şey");
    }
    let before = life(store);
    assert_eq!(levels(&before), [vec![3], vec![2; 5], vec![1; 5]].concat());

    let request = EraseRequest {
        matching: Some("zeytin alerjisi".to_owned()),
        ..EraseRequest::default()
    };
    let plan = store.plan_erase(&request).unwrap();
    store.erase(&plan).unwrap();
    let content = store.directory().join("content");
    assert_eq!(files_with(&content, "alerjisi").len(), 0);
    let left = life(store);
    // The coarse lines around it are gone, and the finer ones are there to be read again.
    assert_eq!(left.iter().filter(|line| line.level == 3).count(), 0);
    assert!(left.len() > 15, "{left:?}");

    let mut asked = Vec::new();
    while let Some(question) = next(store) {
        assert!(!question.text.contains("Zeytin alerjisi"));
        asked.push(question.text.contains("# What happened"));
        hear(store, &question, &json!({"line": "Yeni satır"}));
    }
    assert!(asked[0], "the steps come first: {asked:?}");
    let after = life(store);
    assert_eq!(levels(&after), levels(&before));
    assert_eq!(
        after
            .iter()
            .map(|line| (line.first, line.last))
            .collect::<Vec<_>>(),
        before
            .iter()
            .map(|line| (line.first, line.last))
            .collect::<Vec<_>>()
    );

    // The same once more, from the log.
    fs::remove_file(fixture.path("view.sqlite")).unwrap();
    fixture.reopen();
    assert_eq!(life(&mut fixture.store), after);
    assert_eq!(next(&mut fixture.store), None);
}

#[test]
fn keeps_no_answer_about_what_was_erased_meanwhile() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    message(store, "Zeytin alerjisi var", None);
    end(store, "Not aldım.", None);
    let question = next(store).unwrap();
    let request = EraseRequest {
        matching: Some("zeytin alerjisi".to_owned()),
        ..EraseRequest::default()
    };
    let plan = store.plan_erase(&request).unwrap();
    store.erase(&plan).unwrap();
    hear(
        store,
        &question,
        &json!({"what_happened": [{"text": "Zeytin alerjisi olduğu söylendi.", "last": ""}]}),
    );
    assert_eq!(life(store).len(), 0);
    let content = store.directory().join("content");
    assert_eq!(files_with(&content, "alerjisi").len(), 0);
}

#[test]
fn a_crash_neither_loses_nor_doubles_a_line() {
    let mut fixture = Fixture::new();
    for number in 0..14 {
        turn(&mut fixture.store, &format!("İş {number}"), None);
    }
    message(&mut fixture.store, "İş 14", None);
    end(&mut fixture.store, "Tamam.", None);
    let question = next(&mut fixture.store).unwrap();
    let answer = json!({"what_happened": [{"text": "İş 14 bitti.", "last": ""}]});
    let look = question.began;
    fixture.store.end_look(look, Some(1), Ok(&answer)).unwrap();
    // It has the answer, and then it is gone.
    fixture.reopen();
    fixture.store.settle_looks().unwrap();
    assert_eq!(life(&mut fixture.store).len(), 15);

    let question = next(&mut fixture.store).unwrap();
    let answer = json!({"line": "On iş bitti."});
    let look = question.began;
    fixture.store.end_look(look, Some(1), Ok(&answer)).unwrap();
    fixture.reopen();
    fixture.store.settle_looks().unwrap();
    fixture.store.settle_looks().unwrap();
    assert_eq!(levels(&life(&mut fixture.store)), [2, 1, 1, 1, 1, 1]);
    assert_eq!(next(&mut fixture.store), None);
}

#[test]
fn keeps_work_apart_from_talk() {
    let mut fixture = Fixture::new();
    let store = &mut fixture.store;
    let step = |store: &mut Store, what: &str| {
        let step = json!({"tool": "Bash", "input": {"command": what}, "output": what, "ok": true});
        store.moment(Moment::After, input(step)).unwrap();
    };
    let write = |store: &mut Store, what: &str| {
        let question = next(store).unwrap();
        let line = json!({"what_happened": [{"text": what, "last": ""}]});
        hear(store, &question, &line);
    };
    for _ in 0..5 {
        // Its context is cut in the middle of the turn, and after that it still does what it was asked for.
        message(store, "Şunu düzelt", None);
        step(store, "make");
        store
            .moment(Moment::End, input(json!({"source": "compact"})))
            .unwrap();
        write(store, "İstendi");
        step(store, "make test");
        end(store, "Düzelttim.", None);
        write(store, "Düzeldi");
        // Nobody asked for this.
        step(store, "date");
        end(store, "Saat başı kontrolü yaptım.", None);
        write(store, "Kontrol");
    }
    assert_eq!(next(store), None, "ten of one kind and five of the other");
    for _ in 0..5 {
        message(store, "Teşekkürler", None);
        end(store, "Rica ederim.", None);
        write(store, "Teşekkür");
    }
    let question = next(store).unwrap();
    assert!(question.text.contains("İstendi") && question.text.contains("Düzeldi"));
    assert!(!question.text.contains("Kontrol"), "{}", question.text);
}
