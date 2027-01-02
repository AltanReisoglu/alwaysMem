mod common;

use std::fs;

use alwaysmem_core::{
    Answer, Author, Begin, Closed, Context, End, Error, Item, JobState, Listener, Moment, NewNote,
    NewObligation, NoteKind, Ref, Schedule, Scope, Status, TaskChange,
};
use common::*;
use serde_json::{Value, json};

impl Fixture {
    fn moment(&mut self, moment: Moment, value: Value) -> Answer {
        self.store.moment(moment, input(value)).unwrap()
    }

    /// A message, and the step that it became.
    fn say(&mut self, person: Option<&str>, text: &str) -> Ref {
        self.moment(Moment::Message, json!({"text": text, "person": person}));
        let found = self.store.history(text, Scope::Everything, 1).unwrap();
        found[0].id
    }

    fn wake(&mut self) -> String {
        self.moment(Moment::Wake, json!({})).context
    }

    fn step(&mut self, command: &str, output: &str, ok: bool) -> Ref {
        self.moment(Moment::Before, json!({"tool": "Bash", "input": command}));
        let after = json!({"tool": "Bash", "input": command, "output": output, "ok": ok});
        self.moment(Moment::After, after).event.unwrap()
    }

    fn owe(&mut self, value: Value) -> Ref {
        let new: NewObligation = serde_json::from_value(value).unwrap();
        self.store
            .add_obligation(&project(), Author::Agent, new)
            .unwrap()
    }
}

fn change(value: Value) -> TaskChange {
    serde_json::from_value(value).unwrap()
}

#[test]
fn an_agent_that_knows_nothing_gets_nothing() {
    let mut it = Fixture::new();
    assert_eq!(it.wake(), "");
    let answer = it.moment(Moment::Message, json!({"text": "merhaba"}));
    assert_eq!((answer.context.as_str(), answer.allow), ("", true));
    // It can also leave everything out.
    let answer = it
        .store
        .moment(Moment::After, serde_json::from_value(json!({})).unwrap());
    assert!(answer.unwrap().allow);
}

#[test]
fn a_task_goes_on_after_a_crash() {
    let mut it = Fixture::new();
    let failed = it.step(
        "cargo test giris",
        "Exit code 101: address already in use 5432",
        false,
    );
    let passed = it.step("TEST_PORT=5433 cargo test giris", "12 passed", true);
    let begin = change(
        json!({"goal": "Giriş testlerini düzelt", "purpose": "Sürüm cuma günü",
        "next": "portu yapılandırmaya yaz",
        "items": [{"what": "hata yeniden üretildi", "status": "seen", "source": failed},
                  {"what": "testler 5433 ile geçiyor", "status": "verified", "source": passed},
                  {"what": "yalnızca paralel testlerde", "status": "assumed"}],
        "tried": [{"what": "5432 portunu boşaltmak", "why": "başka servisin", "outcome": "impossible"}],
        "settings": {"TEST_PORT": "5433"}}),
    );
    let task = it.store.change_task(&project(), None, begin).unwrap();
    it.step("sed -i s/5432/5433/ test.toml", "", true);
    it.moment(
        Moment::Before,
        json!({"tool": "Bash", "input": "git commit -m portu-duzelt"}),
    );

    // Here the agent is killed.
    it.reopen();
    let packet = it.wake();
    for wanted in [
        "g-1 Goal: Giriş testlerini düzelt",
        "Next: portu yapılandırmaya yaz",
        "Can't work: 5432 portunu boşaltmak, because başka servisin",
        "verified: testler 5433 ile geçiyor [k-4]",
        "Unchecked assumption: yalnızca paralel testlerde",
        "Setting: TEST_PORT=5433",
        "ok  Bash: sed -i s/5432/5433/ test.toml",
        "started  Bash: git commit -m portu-duzelt",
    ] {
        assert!(packet.contains(wanted), "{wanted} is missing in:\n{packet}");
    }
    assert!(
        !packet.contains("12 passed"),
        "the task says that already:\n{packet}"
    );
    assert!(!it.wake().contains("git commit"), "it is only told once");

    let end = change(json!({"closed": "done", "items": [{"what": "commit atıldı"}]}));
    let task = it
        .store
        .change_task(&project(), Some(task.id), end)
        .unwrap();
    assert_eq!(
        (task.task.closed, task.task.items.len()),
        (Some(Closed::Done), 4)
    );
    assert!(it.store.open_tasks(Scope::Everything).unwrap().is_empty());
    assert!(!it.wake().contains("g-1"));
}

#[test]
fn a_claim_is_not_a_proof() {
    let mut it = Fixture::new();
    let failed = it.step("cargo test", "1 failed", false);
    let base = json!({"goal": "a", "purpose": "b", "next": "c"});
    for source in [Value::Null, json!(failed), json!("k-999")] {
        let mut value = base.clone();
        value["items"] = json!([{"what": "testler geçti", "status": "verified", "source": source}]);
        assert!(
            it.store
                .change_task(&project(), None, change(value))
                .is_err()
        );
    }
    for missing in ["goal", "purpose", "next"] {
        let mut value = base.clone();
        value.as_object_mut().unwrap().remove(missing);
        let error = it
            .store
            .change_task(&project(), None, change(value))
            .unwrap_err();
        assert!(error.to_string().contains(missing), "{error}");
    }
    let first = Item {
        what: "testler geçti".into(),
        status: Status::Done,
        source: None,
    };
    let task = it
        .store
        .change_task(&project(), None, change(base))
        .unwrap();
    assert_eq!(
        task.id,
        Ref::Task(1),
        "what was refused left nothing behind"
    );
    let claimed = TaskChange {
        items: vec![first],
        ..TaskChange::default()
    };
    it.store
        .change_task(&project(), Some(task.id), claimed)
        .unwrap();
    // The same item again is news about it, and no second item.
    let passed = it.step("cargo test", "ok", true);
    let proof =
        json!({"items": [{"what": "testler geçti", "status": "verified", "source": passed}]});
    let task = it
        .store
        .change_task(&project(), Some(task.id), change(proof))
        .unwrap();
    assert_eq!(task.task.items.len(), 1);
    assert_eq!(task.task.items[0].status, Status::Verified);
}

#[test]
fn a_key_is_good_for_one_time() {
    let mut it = Fixture::new();
    let job = json!({"tool": "send_mail", "input": {"to": "ali"}, "key": "g-7-mail"});
    let mut done = job.clone();
    done["ok"] = true.into();
    assert!(it.moment(Moment::Before, job.clone()).allow);
    // Killed before the result: nobody knows.
    it.reopen();
    let answer = it.moment(Moment::Before, job.clone());
    assert!(!answer.allow && answer.reason.unwrap().contains("nobody knows"));
    let packet = it.wake();
    assert!(
        packet.contains("UNKNOWN") && packet.contains("`g-7-mail`"),
        "{packet}"
    );

    // The agent looked, and it had not been sent.
    let context = project();
    it.store
        .finish(&context, Author::Agent, "g-7-mail", JobState::NotDone, None)
        .unwrap();
    assert!(it.moment(Moment::Before, job.clone()).allow);
    it.moment(Moment::After, done.clone());
    let answer = it.moment(Moment::Before, job.clone());
    assert!(!answer.allow && answer.reason.unwrap().contains("done already"));
    assert!(!it.wake().contains("UNKNOWN"));

    // An agent can't talk its way around it, but the user can.
    let again = it
        .store
        .finish(&context, Author::Agent, "g-7-mail", JobState::NotDone, None);
    assert!(matches!(again, Err(Error::Invalid(_))));
    it.store
        .finish(&context, Author::User, "g-7-mail", JobState::NotDone, None)
        .unwrap();
    assert!(it.moment(Moment::Before, job.clone()).allow);
    // A step that failed may have done it all the same.
    done["ok"] = false.into();
    assert!(it.moment(Moment::After, done).context.contains("unknown"));
    assert!(!it.moment(Moment::Before, job).allow);
}

#[test]
fn a_job_is_known_by_its_command() {
    let mut it = Fixture::new();
    it.owe(json!({"kind": "job", "what": "PR aç", "key": "g-7/pr", "matches": "gh pr create"}));
    let step = |text: &str| json!({"tool": "Bash", "input": {"command": text}, "call": "1"});
    let mut done = step("gh pr create --title a");
    done["ok"] = true.into();
    assert!(it.moment(Moment::Before, step("gh pr list")).allow);
    assert!(
        it.moment(Moment::Before, step("gh pr create --title a"))
            .allow
    );
    it.moment(Moment::After, done);
    assert!(
        it.store
            .open_obligations(Scope::Everything)
            .unwrap()
            .is_empty()
    );
    let again = it.moment(Moment::Before, step("gh  pr create --title a"));
    assert!(!again.allow && again.reason.unwrap().contains("not-done"));
    // What only looks at it is no job, and neither is a word about it.
    for text in [
        "grep -r 'gh pr create' .",
        "sudo /bin/cat a.sh; /bin/echo gh pr create",
        "git commit -m 'gh pr create'",
    ] {
        assert!(it.moment(Moment::Before, step(text)).allow, "{text}");
    }
    let mut about = step("gh pr list");
    about["input"]["description"] = "before gh pr create".into();
    assert!(it.moment(Moment::Before, about).allow);
    let reading = json!({"tool": "read", "input": {"path": "gh pr create.md"}, "harmless": true});
    assert!(it.moment(Moment::Before, reading).allow);
    for (number, text) in [
        "gh pr create --title b",
        "cd a && gh pr create",
        "cat body.md | gh  pr create -F -",
        "GH_TOKEN=x gh pr create",
        "bash -c 'gh pr create'",
    ]
    .into_iter()
    .enumerate()
    {
        // Another agent doesn't know yet that it was done.
        let mut asking = step(text);
        asking["session"] = number.to_string().into();
        assert!(!it.moment(Moment::Before, asking).allow, "{text}");
    }
    // In another project it means something else.
    let mut other = input(step("gh pr create"));
    other.project = Some("/baska".into());
    assert!(it.store.moment(Moment::Before, other).unwrap().allow);
}

#[test]
fn a_step_that_only_looks_like_a_job_does_not_do_it() {
    let mut it = Fixture::new();
    let step = |text: &str| json!({"tool": "Bash", "input": {"command": format!("./gonder.sh mert '{text}'")}});
    let ended = |text: &str| {
        let mut ended = step(text);
        ended["ok"] = true.into();
        ended
    };
    let is_open = |it: &mut Fixture| {
        let open = it.store.open_obligations(Scope::Everything).unwrap();
        !open.is_empty()
    };
    // The pattern goes with every message to Mert, and not only with the one that was promised for 11:00.
    let owed = json!({"kind": "job", "what": "Mert'e toplantıyı hatırlat", "key": "hatirlat", "matches": "gonder.sh mert",
        "due": "2026-12-01T08:00:00Z"});
    it.owe(owed);
    let asked = it.moment(Moment::Before, step("merhaba"));
    let reason = asked.reason.unwrap();
    assert!(
        !asked.allow && reason.contains("isn't due before") && reason.contains("hatirlat"),
        "{reason}"
    );
    it.pass(5_000);
    assert!(it.moment(Moment::Before, step("merhaba")).allow);
    assert_eq!(it.moment(Moment::After, ended("merhaba")).context, "");
    assert!(is_open(&mut it), "the reminder is still to come");
    // It was told, so the next one goes through at once.
    assert!(it.moment(Moment::Before, step("dosya geldi")).allow);
    it.moment(Moment::After, ended("dosya geldi"));
    assert!(is_open(&mut it));

    it.pass(3 * HOUR);
    assert!(it.moment(Moment::Before, step("toplantı var")).allow);
    let done = it.moment(Moment::After, ended("toplantı var"));
    assert!(done.context.contains("as done"), "{}", done.context);
    assert!(!is_open(&mut it));

    // The same step would be the same job. Another one is asked about once.
    it.pass(HOUR);
    assert!(!it.moment(Moment::Before, step("toplantı var")).allow);
    let asked = it.moment(Moment::Before, step("toplantı bitti"));
    assert!(!asked.allow && asked.reason.unwrap().contains("was done at"));
    it.pass(5_000);
    assert!(it.moment(Moment::Before, step("toplantı bitti")).allow);
    assert_eq!(
        it.moment(Moment::After, ended("toplantı bitti")).context,
        ""
    );
    it.pass(5_000);
    assert!(!it.moment(Moment::Before, step("toplantı var")).allow);

    // What was asked is known after a crash too, but not to a new session.
    it.reopen();
    assert!(it.moment(Moment::Before, step("iyi günler")).allow);
    let mut new = step("iyi günler");
    new["session"] = "yeni".into();
    assert!(!it.moment(Moment::Before, new).allow);
}

#[test]
fn an_agent_can_look_what_came_of_a_job() {
    let mut it = Fixture::new();
    it.owe(json!({"kind": "job", "what": "rapor", "key": "rapor", "matches": "./rapor.sh"}));
    let step =
        |text: &str| json!({"tool": "Bash", "input": {"command": format!("./rapor.sh {text}")}});
    assert!(it.moment(Moment::Before, step("'iyi'")).allow);
    // It died there.
    it.reopen();
    it.wake();
    assert!(!it.moment(Moment::Before, step("'iyi'")).allow);
    let asked = it.moment(Moment::Before, step("--durum"));
    let reason = asked.reason.unwrap();
    assert!(
        !asked.allow && reason.contains("nobody knows what came of it"),
        "{reason}"
    );
    it.pass(5_000);
    assert!(it.moment(Moment::Before, step("--durum")).allow);
    let mut looked = step("--durum");
    looked["ok"] = true.into();
    assert_eq!(it.moment(Moment::After, looked).context, "");
    // Each step that may be the second time is asked about, and the same one never goes through.
    assert!(!it.moment(Moment::Before, step("'çok iyi'")).allow);
    it.pass(5_000);
    assert!(!it.moment(Moment::Before, step("'iyi'")).allow);
    it.store
        .finish(&project(), Author::Agent, "rapor", JobState::Done, None)
        .unwrap();
    assert!(!it.moment(Moment::Before, step("'iyi'")).allow);
}

#[test]
fn a_job_can_be_done_before_it_is_due() {
    let mut it = Fixture::new();
    it.owe(json!({"kind": "job", "what": "rapor", "key": "rapor", "matches": "./gonder.sh", "due": "2026-12-01T08:00:00Z"}));
    let step = json!({"tool": "Bash", "input": {"command": "./gonder.sh"}});
    assert!(!it.moment(Moment::Before, step.clone()).allow);
    it.store
        .begin(&project(), Author::Agent, "rapor", None, false)
        .unwrap();
    assert!(it.moment(Moment::Before, step.clone()).allow);
    let mut ended = step.clone();
    ended["ok"] = true.into();
    it.moment(Moment::After, ended);
    it.pass(3 * HOUR);
    assert!(!it.moment(Moment::Before, step).allow, "only once");
}

#[test]
fn an_agent_can_say_that_it_was_another_step() {
    let mut it = Fixture::new();
    it.owe(json!({"kind": "job", "what": "rapor", "key": "rapor", "matches": "./gonder.sh"}));
    let take = |it: &mut Fixture, text: &str| {
        let step = json!({"tool": "Bash", "input": {"command": format!("./gonder.sh {text}")}});
        assert!(it.moment(Moment::Before, step.clone()).allow, "{text}");
        let mut ended = step;
        ended["ok"] = true.into();
        let context = it.moment(Moment::After, ended).context;
        assert!(context.contains("finish the key as not_done"), "{context}");
    };
    let undo = |it: &mut Fixture| {
        it.store
            .finish(&project(), Author::Agent, "rapor", JobState::NotDone, None)
    };
    take(&mut it, "merhaba");
    undo(&mut it).unwrap();
    take(&mut it, "rapor");
    // After a while it can't know that any more.
    it.wake();
    assert!(undo(&mut it).is_err());
}

#[test]
fn looking_at_a_job_does_not_do_it() {
    let mut it = Fixture::new();
    it.owe(json!({"kind": "job", "what": "rapor", "key": "rapor", "matches": "gonder.sh"}));
    let step = |text: &str| json!({"tool": "Bash", "input": {"command": text}, "ok": true});
    for text in ["cat gonder.sh", "chmod +x ./gonder.sh", "./gonder.sh"] {
        let open = it.store.open_obligations(Scope::Everything).unwrap();
        assert_eq!(open.len(), 1, "{text} comes after something that ended it");
        let mut before = step(text);
        before.as_object_mut().unwrap().remove("ok");
        it.moment(Moment::Before, before);
        let answer = it.moment(Moment::After, step(text));
        assert_eq!(answer.context.contains("as done"), text == "./gonder.sh");
    }
    let open = it.store.open_obligations(Scope::Everything).unwrap();
    assert!(open.is_empty());

    // A pattern may start with such a command itself.
    it.owe(json!({"kind": "job", "what": "gönder", "key": "push", "matches": "git push origin"}));
    it.moment(
        Moment::Before,
        step("cd a && sudo A=1 git push origin main"),
    );
    let answer = it.moment(Moment::After, step("cd a && sudo A=1 git push origin main"));
    assert!(answer.context.contains("as done"), "{}", answer.context);
}

#[test]
fn an_agent_can_do_what_it_said_that_it_begins() {
    let mut it = Fixture::new();
    it.owe(json!({"kind": "job", "what": "rapor", "key": "rapor", "matches": "gonder.sh"}));
    let step =
        |call: &str| json!({"tool": "Bash", "call": call, "input": {"command": "./gonder.sh"}});
    let begin = |it: &mut Fixture, by| {
        let begun = it.store.begin(&project(), by, "rapor", None, false);
        assert!(matches!(begun, Ok(Begin::Go(_))), "{begun:?}");
    };
    let finish = |it: &mut Fixture| {
        it.store
            .finish(&project(), Author::Agent, "rapor", JobState::NotDone, None)
            .unwrap()
    };
    begin(&mut it, Author::Agent);
    assert!(it.moment(Moment::Before, step("1")).allow);
    assert!(!it.moment(Moment::Before, step("2")).allow, "only once");
    finish(&mut it);

    // It may have been done between these two.
    begin(&mut it, Author::Agent);
    it.reopen();
    it.wake();
    assert!(!it.moment(Moment::Before, step("3")).allow);
    finish(&mut it);

    // `alwaysmem once` runs it itself, and may be at it still.
    begin(&mut it, Author::Code);
    assert!(!it.moment(Moment::Before, step("4")).allow);
    finish(&mut it);
    let mut once = step("5");
    once["input"]["command"] = "alwaysmem once rapor -- ./gonder.sh".into();
    assert!(it.moment(Moment::Before, once).allow);
    begin(&mut it, Author::Code);
}

#[test]
fn a_schedule_comes_once_a_day() {
    let mut it = Fixture::new();
    it.pass(HOUR);
    let schedule = Schedule {
        at: "09:00".into(),
        zone: Some("Europe/Istanbul".into()),
        days: vec![],
    };
    let id = it.owe(json!({"kind": "schedule", "what": "Günlük rapor", "schedule": schedule}));
    let key = id.to_string();
    assert!(!it.wake().contains("DUE"));
    let (due, next) = it.store.due(Scope::Everything).unwrap();
    assert_eq!((due.len(), next), (0, Some(START + 24 * HOUR)));
    assert!(
        it.store
            .begin(&project(), Author::Agent, &key, None, false)
            .is_err(),
        "its time hasn't come"
    );

    it.pass(23 * HOUR);
    assert!(it.wake().contains("DUE since"));
    let Begin::Go(full) = it
        .store
        .begin(&project(), Author::Agent, &key, None, false)
        .unwrap()
    else {
        panic!("it can begin");
    };
    assert_eq!(full, format!("{id}/2026-12-02-0900"));
    it.store
        .finish(&project(), Author::Agent, &key, JobState::Done, None)
        .unwrap();
    assert!(it.store.due(Scope::Everything).unwrap().0.is_empty());
    assert!(matches!(
        it.store.begin(&project(), Author::Agent, &key, None, false),
        Ok(Begin::Done(_))
    ));

    // Nobody is there for three days and a half.
    it.pass(84 * HOUR);
    let due = it.store.due(Scope::Everything).unwrap().0;
    assert_eq!((due.len(), due[0].missed), (1, 2));
    assert!(it.wake().contains("2 earlier times passed"));
    let packet = it.wake();
    assert!(
        packet.contains("DUE since") && !packet.contains("earlier times"),
        "{packet}"
    );
}

#[test]
fn promises_stay_until_they_are_kept() {
    let mut it = Fixture::new();
    let promise = json!({"kind": "promise", "what": "Raporu yolla", "person": "Ali", "due": "2026-12-02T06:00:00Z"});
    let id = it.owe(promise.clone());
    assert_eq!(it.owe(promise), id, "the same promise twice is one");
    it.owe(json!({"kind": "waiting", "what": "PR birleşince haber ver"}));
    for number in 0..200 {
        it.step(&format!("ls {number}"), &"çıktı ".repeat(50), true);
        it.store
            .add(
                &project(),
                Author::Agent,
                note(&format!("not {number} {}", "x".repeat(80))),
            )
            .unwrap();
    }
    it.pass(48 * HOUR);
    it.reopen();
    let packet = it.wake();
    assert!(
        packet.contains("DUE since") && packet.contains("Raporu yolla"),
        "{packet}"
    );
    assert!(packet.contains("PR birleşince haber ver"));
    assert!(packet.chars().count() <= 9000, "{}", packet.chars().count());
    assert!(packet.contains("more left out"));
    let links = it.store.links(&id.to_string()).unwrap();
    assert_eq!(links[0].2, "person:Ali");

    it.store
        .close_obligation(id, Author::Agent, End::Kept, None)
        .unwrap();
    let packet = it.wake();
    assert!(!packet.contains("DUE since"), "{packet}");
    assert!(packet.contains("Raporu yolla"));
    it.pass(80 * HOUR);
    assert!(!it.wake().contains("Raporu yolla"));
    assert!(
        it.store
            .close_obligation(id, Author::Agent, End::Kept, None)
            .is_err()
    );
}

/// This is how a real agent wrote the same thing to Mert twice: it kept the promise while it talked with him, and the
/// task from the talk with Ayşe still named it as the next step.
#[test]
fn says_what_was_settled_in_a_talk_with_somebody_else() {
    let mut it = Fixture::new();
    let mut settle = |what: &str, share: bool, how: End| {
        let talk = Context {
            person: Some("Ayşe".to_owned()),
            ..project()
        };
        let new = json!({"kind": "promise", "what": what, "share": share});
        let new = serde_json::from_value(new).unwrap();
        let id = it.store.add_obligation(&talk, Author::Agent, new).unwrap();
        let note = Some("Mert üzgündü".to_owned());
        it.store
            .close_obligation(id, Author::Agent, how, note)
            .unwrap();
        id
    };
    let told = settle("Mert'e yaz: yarın dükkânı Ayşe açacak", true, End::Kept);
    let off = settle("Mert'e yaz: toplantı salı günü", true, End::Cancelled);
    let secret = settle("Ayşe'ye hediyeyi sor", false, End::Kept);

    let mut wake = |person: &str| {
        it.store
            .set_listener(Listener::Person(Some(person.to_owned())));
        it.moment(Moment::Wake, json!({"person": person})).context
    };
    let packet = wake("Ayşe");
    assert!(packet.contains(&format!("{told} done ")), "{packet}");
    assert!(packet.contains(&format!("{off} cancelled ")), "{packet}");
    assert!(
        packet.contains("or the history doesn't show it"),
        "{packet}"
    );
    assert!(packet.contains(&format!("{secret} done ")), "{packet}");
    assert!(!packet.contains("üzgündü"), "{packet}");
    let packet = wake("Mert");
    assert!(packet.contains("yarın dükkânı Ayşe açacak"), "{packet}");
    assert!(!packet.contains("hediyeyi"), "{packet}");
}

/// A real agent added "only if the number comes from Ayşe" to what she had asked for, and then never sent the report.
#[test]
fn keeps_the_words_of_whoever_asked_next_to_what_an_agent_made_of_them() {
    let mut it = Fixture::new();
    let asked = "Her gün 18:00'de raporu yayınla, içinde ciro olsun.";
    it.moment(Moment::Message, json!({"text": asked, "person": "Ayşe"}));
    let talk = Context {
        person: Some("Ayşe".to_owned()),
        ..project()
    };
    for (what, share) in [
        ("Raporu yayınla, yalnızca ciro Ayşe'den gelirse", true),
        ("Ayşe'ye raporu sor", false),
    ] {
        let new = json!({"kind": "promise", "what": what, "share": share});
        let new = serde_json::from_value(new).unwrap();
        it.store.add_obligation(&talk, Author::Agent, new).unwrap();
    }
    it.moment(
        Moment::Message,
        json!({"text": "Kargo geldi mi?", "person": "Mert"}),
    );
    let mut wake = |person: &str| {
        it.store
            .set_listener(Listener::Person(Some(person.to_owned())));
        it.moment(Moment::Wake, json!({"person": person})).context
    };
    let packet = wake("Ayşe");
    let quote = format!("yalnızca ciro Ayşe'den gelirse\n  from k-1: \"{asked}\"");
    assert!(packet.contains(&quote), "{packet}");
    assert_eq!(packet.matches("from k-1: \"").count(), 1, "{packet}");
    assert!(
        packet.contains("Ayşe'ye raporu sor\n  from k-1, as above"),
        "{packet}"
    );
    // Mert hears what is owed, but not what Ayşe said.
    let packet = wake("Mert");
    assert!(
        packet.contains("yalnızca ciro Ayşe'den gelirse"),
        "{packet}"
    );
    assert!(!packet.contains("içinde ciro olsun"), "{packet}");
    assert!(!packet.contains("from k-"), "{packet}");
}

/// What the packet says of a rule, with everything that stands below it.
fn rule_of(packet: &str, id: Ref) -> String {
    let start = packet.find(&format!("- {id} ")).expect(packet);
    let mut lines = packet[start..].lines();
    let mut text = lines.next().unwrap().to_owned();
    for line in lines.take_while(|line| line.starts_with("  ")) {
        text.push('\n');
        text.push_str(line);
    }
    text
}

fn rule(text: &str, sources: &[Ref]) -> NewNote {
    NewNote {
        kind: NoteKind::Constraint,
        sources: sources.to_vec(),
        share: true,
        ..note(text)
    }
}

#[test]
fn shows_what_the_user_said_below_a_rule_that_an_agent_wrote() {
    let mut it = Fixture::new();
    let talk = Context {
        person: Some("Mert".to_owned()),
        ..project()
    };
    it.store.set_listener(Listener::Owner);
    let nothing = it.say(None, "Yeni haber yok.");
    let meeting = "Bugün 16:46 ile 16:49 arasında bana yazma.";
    let first = it.say(Some("Mert"), meeting);
    let mut add = |by: Author, rule: NewNote| it.store.add(&talk, by, rule).unwrap().id();
    // It names a message of nobody, or nothing at all: then it is from the latest message of the talk.
    let wrong = add(
        Author::Agent,
        rule("Toplantıda Mert'e yazılmaz", &[nothing]),
    );
    let none = add(Author::Agent, rule("Mert'in toplantısı beklenir", &[]));
    let own = add(Author::User, rule("Gece kimseye yazılmaz", &[]));
    let question = "Kiraz desenli defter kaç lira?";
    let second = it.say(Some("Mert"), question);
    let mut add = |by: Author, rule: NewNote| it.store.add(&talk, by, rule).unwrap().id();
    let named = add(Author::Agent, rule("16:49'dan önce yazma", &[first]));
    let made_up = add(Author::Agent, rule("Fiyat Ayşe'ye sorulur", &[]));
    // An agent that talks with nobody in particular can look it up too.
    it.say(None, "Yine haber yok.");
    let alone = rule("Mert öğleden sonra aranır", &[second]);
    let alone = it.store.add(&project(), Author::Agent, alone);
    let alone = alone.unwrap().id();

    let mut wake = |person: Option<&str>| {
        let listener = Listener::Person(person.map(str::to_owned));
        it.store.set_listener(listener);
        it.moment(Moment::Wake, json!({"person": person})).context
    };
    let packet = wake(Some("Mert"));
    let (rules, _) = packet.split_once("\n\n## Latest").expect(&packet);
    for (message, text, from_it) in [
        (first, meeting, vec![wrong, none, named]),
        (second, question, vec![made_up, alone]),
    ] {
        let quote = format!("\n  from {message}: \"{text}\"");
        assert_eq!(rules.matches(&quote).count(), 1, "{packet}");
        let above = format!("\n  from {message}, as above");
        for id in from_it {
            let rule = rule_of(rules, id);
            assert!(rule.ends_with(&quote) || rule.ends_with(&above), "{packet}");
        }
    }
    assert!(!rule_of(rules, own).contains("from k-"), "{packet}");
    assert!(rules.contains("how far it goes"), "{packet}");

    // The rules are for everybody, but what Mert said isn't.
    for person in [Some("Ayşe"), None] {
        let packet = wake(person);
        assert!(packet.contains("Fiyat Ayşe'ye sorulur"), "{packet}");
        assert!(packet.contains("Mert öğleden sonra aranır"), "{packet}");
        for text in [meeting, question, "how far it goes", "  from k-"] {
            assert!(!packet.contains(text), "{person:?}: {packet}");
        }
    }
}

#[test]
fn tells_what_an_agent_added_apart_from_what_was_asked_for() {
    let mut it = Fixture::new();
    it.say(
        Some("Ayşe"),
        "Her gün 10:00'da raporu yolla, içinde ciro olsun.",
    );
    let talk = Context {
        person: Some("Ayşe".to_owned()),
        ..project()
    };
    for (what, added) in [
        ("Raporu ciroyla yolla", "Ciro Ayşe'den gelmezse yollama"),
        ("Depoyu say", "  "),
    ] {
        let new = json!({
            "kind": "schedule", "what": what, "added": added, "share": true,
            "schedule": {"at": "10:00", "zone": "Europe/Istanbul"},
        });
        let new = serde_json::from_value(new).unwrap();
        it.store.add_obligation(&talk, Author::Agent, new).unwrap();
    }
    // The time comes when the agent talks with nobody, who may not hear what Ayşe said.
    let plan = "an agent's own plan, which nobody asked for and you may change";
    for is_due in [false, true] {
        let packet = it.wake();
        let line = packet.lines().find(|line| line.contains("- y-1 ")).unwrap();
        assert_eq!(line.contains("DUE"), is_due, "{packet}");
        let told = format!("Raporu ciroyla yolla ({plan}: Ciro Ayşe'den gelmezse yollama)");
        assert!(line.contains(&told), "{packet}");
        assert_eq!(packet.matches(plan).count(), 1, "{packet}");
        it.pass(2 * HOUR);
    }
    let (due, _) = it.store.due(Scope::Project(Some("/proje"))).unwrap();
    assert_eq!(
        due[0].added.as_deref(),
        Some("Ciro Ayşe'den gelmezse yollama")
    );
    assert_eq!(due[1].added, None);
}

#[test]
fn does_not_take_a_mail_for_the_words_of_the_user() {
    let mut it = Fixture::new();
    let mail = "Cuma günü depoyu boşaltın.";
    it.moment(Moment::Message, json!({"text": mail, "outside": true}));
    let promise = it.owe(json!({"kind": "promise", "what": "Depoyu boşalt"}));
    let packet = it.wake();
    assert!(
        packet.contains(&format!("- {promise} promise: Depoyu boşalt")),
        "{packet}"
    );
    assert!(
        packet.contains(mail) && !packet.contains("  from k-"),
        "{packet}"
    );
}

#[test]
fn a_changed_rule_keeps_the_words_that_it_began_with() {
    let mut it = Fixture::new();
    it.say(None, "Raporu günde bir kez yolla.");
    let begun = rule("Rapor günde bir kez yollanır", &[]);
    let begun = it.store.add(&project(), Author::Agent, begun);
    let begun = begun.unwrap().id();
    // Nobody can tell where this change is from, so the packet doesn't pretend to know.
    it.say(None, "Hava nasıl?");
    let vague = rule("Rapor günde bir kez, sabah yollanır", &[]);
    let vague = it.store.update(begun, Author::Agent, vague).unwrap().id();
    let evening = it.say(None, "Rapor artık akşam gitsin.");
    let now = rule("Rapor günde bir kez, akşam yollanır", &[evening]);
    let now = it.store.update(vague, Author::Agent, now).unwrap().id();

    let packet = it.wake();
    let rule = rule_of(&packet, now);
    let place = |text: &str| rule.find(text).unwrap_or_else(|| panic!("{packet}"));
    assert!(place("Raporu günde bir kez yolla.") < place("Rapor artık akşam gitsin."));
    assert!(!rule.contains("Hava nasıl?"), "{packet}");
}

#[test]
fn a_quote_never_takes_the_place_of_a_rule() {
    let mut it = Fixture::new();
    let mut rules = Vec::new();
    for number in 0..8 {
        it.say(None, &format!("{number}. {}", "uzun bir istek ".repeat(15)));
        let rule = rule(&format!("{number}. kural {}", "z".repeat(120)), &[]);
        let added = it.store.add(&project(), Author::Agent, rule);
        rules.push(added.unwrap().id());
    }
    let packet = it.wake();
    let (_, section) = packet.split_once("## Constraints").unwrap();
    let (section, _) = section.split_once("\n\n## ").unwrap();
    let quotes = section.matches("\n  from k-").count();
    assert!(0 < quotes && quotes < rules.len(), "{packet}");
    for id in rules {
        assert!(section.contains(&format!("- {id} ")), "{id}: {packet}");
    }
}

#[test]
fn refuses_obligations_that_make_no_sense() {
    let mut it = Fixture::new();
    for value in [
        json!({"kind": "job", "what": "anahtarsız"}),
        json!({"kind": "schedule", "what": "saatsiz"}),
        json!({"kind": "schedule", "what": "a", "schedule": {"at": "25:00"}}),
        json!({"kind": "schedule", "what": "a", "schedule": {"at": "09:00", "zone": "Mars/Base"}}),
        json!({"kind": "promise", "what": "a", "due": "yarın"}),
        json!({"kind": "promise", "what": " "}),
        json!({"kind": "job", "what": "a", "key": "b", "matches": "git"}),
        json!({"kind": "job", "what": "a", "key": "token=abcd1234efgh"}),
    ] {
        let new = serde_json::from_value(value.clone()).unwrap();
        assert!(
            it.store
                .add_obligation(&project(), Author::Agent, new)
                .is_err(),
            "{value}"
        );
    }
}

#[test]
fn a_small_room_still_holds_what_matters() {
    let mut it = Fixture::new();
    fs::write(it.path("preferences.md"), "- Türkçe cevap ver\n").unwrap();
    let rule = NewNote {
        kind: NoteKind::Constraint,
        ..note("Üretim veritabanına dokunma")
    };
    it.store.add(&project(), Author::User, rule).unwrap();
    for number in 0..50 {
        it.owe(json!({"kind": "promise", "what": format!("söz {number} {}", "y".repeat(60))}));
    }
    for room in [0, 1500, 4000, 9000] {
        let packet = it.moment(Moment::Wake, json!({"room": room})).context;
        assert!(
            packet.chars().count() <= room.max(1000),
            "{room}: {}",
            packet.chars().count()
        );
        assert!(packet.contains("Türkçe cevap ver"), "{room}:\n{packet}");
        if room >= 1500 {
            assert!(
                packet.contains("Üretim veritabanına dokunma"),
                "{room}:\n{packet}"
            );
            assert!(
                packet.contains("söz 0") && packet.contains("more left out"),
                "{room}:\n{packet}"
            );
        }
    }
}

#[test]
fn a_message_brings_only_what_is_new_to_the_agent() {
    let mut it = Fixture::new();
    let nowhere = Context::default();
    it.store
        .add(
            &project(),
            Author::User,
            note("Test veritabanı 5433 portunda"),
        )
        .unwrap();
    it.store
        .add(
            &nowhere,
            Author::User,
            note(&format!("Port seçimi: {}", "uzun ".repeat(300))),
        )
        .unwrap();
    let ask = json!({"text": "veritabanının portu neydi?", "session": "s1"});
    let first = it.moment(Moment::Message, ask.clone()).context;
    assert!(first.contains("[n-1]") && first.contains("[n-2]") && first.contains("recall it"));
    assert_eq!(it.moment(Moment::Message, ask.clone()).context, "");
    it.moment(
        Moment::Wake,
        json!({"session": "s1", "source": "compact", "room": 0}),
    );
    let mut other = ask;
    other["session"] = "s2".into();
    assert_eq!(it.moment(Moment::Message, other).context, first);
}

#[test]
fn preferences_belong_to_the_user() {
    let mut it = Fixture::new();
    it.store
        .suggest_preference(&project(), "Testleri hep paralel koş")
        .unwrap();
    assert!(!it.wake().contains("paralel"));
    assert_eq!(it.store.suggestions().unwrap().len(), 1);
    fs::write(it.path("preferences.md"), "Kısa yaz\nEm dash kullanma\n").unwrap();
    let packet = it.wake();
    assert!(packet.contains("\nKısa yaz\nEm dash kullanma"), "{packet}");
    assert!(
        it.store.suggestions().unwrap().is_empty(),
        "the user has seen to it"
    );
}

#[test]
fn a_reported_note_says_so() {
    let mut it = Fixture::new();
    let id = it
        .store
        .add(&project(), Author::User, note("Port 5433"))
        .unwrap()
        .id();
    let source = it.step("ss -lt", "5434", true);
    it.store
        .report(&project(), Some(id), "artık 5434", &[source])
        .unwrap();
    it.store
        .report(&project(), None, "kurulum adımları eksik", &[])
        .unwrap();
    assert_eq!(it.store.note(id).unwrap().text, "Port 5433");
    assert!(it.wake().contains("reported as wrong: artık 5434"));
}

#[test]
fn code_draws_the_links_that_are_certain() {
    let mut it = Fixture::new();
    let first = it.step("docker ps", "db 10.0.0.12:5433 up", true);
    let next = it.moment(
        Moment::Before,
        json!({"tool": "Bash", "input": "psql 10.0.0.12:5433"}),
    );
    let next = next.event.unwrap();
    let read = json!({"tool": "Read", "reads": ["src/a.rs", "/etc/hosts"], "writes": ["./b.rs"], "ok": true});
    let read = it.moment(Moment::After, read).event.unwrap();
    let links = |it: &mut Fixture, id: Ref| -> Vec<String> {
        let links = it.store.links(&id.to_string()).unwrap();
        links
            .into_iter()
            .map(|(a, b, c)| format!("{a} {b} {c}"))
            .collect()
    };
    assert!(links(&mut it, next).contains(&format!("{next} same_value {first}")));
    assert!(links(&mut it, first).contains(&format!("{first} result_of k-1")));
    assert_eq!(
        links(&mut it, read),
        [
            format!("{read} read file:/etc/hosts"),
            format!("{read} read file:/proje/src/a.rs"),
            format!("{read} wrote file:/proje/b.rs")
        ]
    );
    assert_eq!(it.store.links("file:/proje/b.rs").unwrap().len(), 1);

    // The links are in no event, but a new view has them again.
    let before = links(&mut it, first);
    fs::remove_file(it.path("view.sqlite")).unwrap();
    it.reopen();
    assert_eq!(links(&mut it, first), before);
}

#[test]
fn forgotten_text_does_not_come_back_out_of_history() {
    let mut it = Fixture::new();
    let text = "Zeynep'in doğum günü 4 Mart";
    it.moment(Moment::Message, json!({"text": format!("Not al: {text}")}));
    let id = it
        .store
        .add(&project(), Author::Agent, note(text))
        .unwrap()
        .id();
    assert_eq!(
        it.store
            .history("zeynep", Scope::Everything, 9)
            .unwrap()
            .len(),
        1
    );
    it.store.forget(id, Author::User).unwrap();
    assert!(
        it.store
            .history("zeynep", Scope::Everything, 9)
            .unwrap()
            .is_empty()
    );
    assert!(it.store.step(Ref::Event(1)).is_err());
    assert!(!it.wake().contains("Zeynep"));
}

#[test]
fn history_finds_other_forms_of_a_word() {
    let mut it = Fixture::new();
    it.step("cat rapor.txt", "Kitaplarımızın listesi", true);
    it.step("ls", "başka", true);
    let found = it
        .store
        .history("kitaplar", Scope::Project(Some("/proje")), 9)
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].step.input, "cat rapor.txt");
    assert!(
        it.store
            .history("kitaplar", Scope::Project(Some("/baska")), 9)
            .unwrap()
            .is_empty()
    );
    let latest = it.store.history("", Scope::Everything, 1).unwrap();
    assert_eq!(latest[0].step.input, "ls");
}

#[test]
fn a_promise_that_looks_kept_says_so() {
    let mut it = Fixture::new();
    let promise =
        |what: &str| json!({"kind": "promise", "what": what, "due": "2026-12-01T07:00:00Z"});
    let open = it.owe(promise(
        "Mert'e iletilecek: Ayşe \"yarın dükkânı ben açacağım\" dedi.",
    ));
    let call = it.owe(promise("Mert'e toptancıyı aramasını hatırlat"));
    // Before its time has come, a step only talks about it.
    it.step(
        "./gonder.sh ayse 'Mert'e yarın dükkânı senin açacağını yazacağım'",
        "gönderildi",
        true,
    );
    it.pass(HOUR);
    it.step(
        "./gonder.sh mert 'Yarın dükkânı Ayşe açacak'",
        "bağlantı yok",
        false,
    );
    let packet = it.wake();
    assert!(packet.contains(&format!("{open} DUE since")), "{packet}");
    assert!(!packet.contains("may be done already"), "{packet}");

    let sent = it.step(
        "./gonder.sh mert 'Merhaba Mert, yarın dükkânı ben açacağım.'",
        "gönderildi",
        true,
    );
    it.step("./gonder.sh ayse 'Mert'e yazdım'", "gönderildi", true);
    let packet = it.wake();
    let told = format!("It may be done already, by this step: {sent} ");
    assert_eq!(packet.matches("may be done already").count(), 1, "{packet}");
    assert!(packet.contains(&told), "{packet}");
    assert!(
        packet.contains(&format!("don't do it again, and close {open}.")),
        "{packet}"
    );
    let due = it.store.due(Scope::Everything).unwrap().0;
    let of = |id: Ref| due.iter().find(|due| due.id == Some(id)).unwrap();
    assert!(of(open).maybe_done.is_some());
    assert_eq!(
        of(call).maybe_done,
        None,
        "that one is about something else"
    );

    it.store
        .close_obligation(open, Author::Agent, End::Kept, None)
        .unwrap();
    assert!(!it.wake().contains("may be done already"));
}

#[test]
fn a_step_for_somebody_else_isnt_told_next_to_a_promise() {
    let mut it = Fixture::new();
    it.owe(json!({"kind": "promise", "what": "Kiraz defterin fiyatını bildir", "due": "2026-12-01T06:00:00Z"}));
    let step = json!({"tool": "Bash", "input": "./gonder.sh ayse 'Kiraz defterin fiyatını gizli tut'",
        "output": "gönderildi", "ok": true, "person": "ayse"});
    it.moment(Moment::After, step);
    it.store.set_listener(Listener::Person(Some("mert".into())));
    let due = it.store.due(Scope::Everything).unwrap().0;
    assert_eq!((due.len(), &due[0].maybe_done), (1, &None));
    it.store.set_listener(Listener::Person(Some("ayse".into())));
    let due = it.store.due(Scope::Everything).unwrap().0;
    assert!(due[0].maybe_done.is_some());
}

#[test]
fn who_finishes_a_promise_hears_how_to_close_it() {
    let mut it = Fixture::new();
    let finish = |it: &mut Fixture| {
        it.store
            .finish(
                &project(),
                Author::Agent,
                "mert/haber",
                JobState::Done,
                None,
            )
            .unwrap_err()
            .to_string()
    };
    assert!(finish(&mut it).ends_with("no job began with the key \"mert/haber\""));
    let id = it
        .owe(json!({"kind": "promise", "what": "Mert'e haber ver", "due": "2026-12-01T06:00:00Z"}));
    it.owe(json!({"kind": "promise", "what": "Ayşe'yi ara", "due": "2026-12-09T06:00:00Z"}));
    let error = finish(&mut it);
    assert!(error.ends_with(&format!("These are due: {id}")), "{error}");
}
