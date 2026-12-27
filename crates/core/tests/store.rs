mod common;

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use alwaysmem_core::{
    Added, Author, Context, EraseRequest, Error, MAX_TEXT_BYTES, Moment, NewNote, NoteKind, Ref,
    Scope, Store,
};
use common::*;
use serde_json::json;
use tempfile::tempdir;

const LOG: &str = "events/000001.jsonl";

#[test]
fn survives_reopening() {
    let mut it = Fixture::new();
    let first = NewNote {
        tags: vec!["db".into(), " db ".into(), String::new()],
        condition: Some("docker ile".into()),
        ..note("  postgres 5433'te\nçalışıyor ")
    };
    it.store.add(&project(), Author::Agent, first).unwrap();
    let second = add(&mut it.store, "eski");
    it.pass(1000);
    let third = it
        .store
        .update(second, Author::User, note("yeni"))
        .unwrap()
        .id();
    let fourth = add(&mut it.store, "silinecek");
    it.store.forget(fourth, Author::User).unwrap();
    let before = all(&mut it.store);

    it.reopen();
    let after = all(&mut it.store);
    assert_eq!(after, before);
    assert_eq!(texts(&after), ["postgres 5433'te\nçalışıyor", "yeni"]);
    assert_eq!(after[0].tags, ["db"]);
    assert_eq!(after[0].project.as_deref(), Some("/proje"));
    assert_eq!((after[1].id, after[1].replaces), (third, Some(second)));
    assert_eq!(
        (after[1].created_at, after[1].updated_at),
        (START, START + 1000)
    );

    // The view is only a view.
    fs::remove_file(it.path("view.sqlite")).unwrap();
    assert_eq!(all(&mut it.store), before, "while it is open");
    fs::write(
        it.path("view.sqlite"),
        "this is no database, and never was one",
    )
    .unwrap();
    it.reopen();
    assert_eq!(all(&mut it.store), before);
    assert_eq!(
        add(&mut it.store, "sonraki"),
        Ref::Note(5),
        "a number is never used again"
    );
}

#[test]
fn refuses_bad_input() {
    let Fixture {
        mut store,
        folder: _folder,
        ..
    } = Fixture::new();
    let nowhere = Context::default();
    let mut add = |text: &str| store.add(&nowhere, Author::User, note(text));
    assert!(matches!(add(" \n"), Err(Error::Empty)));
    assert!(matches!(
        add(&"x".repeat(MAX_TEXT_BYTES + 1)),
        Err(Error::TooLong(_))
    ));
    let missing = Ref::Note(7);
    assert!(matches!(
        store.update(missing, Author::User, note("x")),
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        store.forget(missing, Author::User),
        Err(Error::NotFound(_))
    ));
    let unfounded = NewNote {
        sources: vec![Ref::Event(99)],
        ..note("dayanaksız")
    };
    assert!(matches!(
        store.add(&nowhere, Author::Agent, unfounded),
        Err(Error::NotFound(_))
    ));
}

#[test]
fn does_not_save_twice() {
    let Fixture {
        mut store,
        folder: _folder,
        ..
    } = Fixture::new();
    let id = add(&mut store, "aynı");
    let nowhere = Context::default();
    assert_eq!(
        store.add(&nowhere, Author::User, note("aynı ")).unwrap(),
        Added::Existing(id)
    );
    let other = store.add(&project(), Author::User, note("aynı")).unwrap();
    assert_eq!(other.id(), Ref::Note(2));
}

#[test]
fn a_correction_keeps_what_it_replaces() {
    let Fixture {
        mut store,
        folder: _folder,
        ..
    } = Fixture::new();
    let decision = NewNote {
        kind: NoteKind::Decision,
        reason: Some("kurulumu kolay".into()),
        ..note("SQLite kullanıyoruz")
    };
    let old = store.add(&project(), Author::User, decision).unwrap().id();
    let new = store
        .update(old, Author::User, note("Postgres kullanıyoruz"))
        .unwrap()
        .id();
    assert_eq!(texts(&all(&mut store)), ["Postgres kullanıyoruz"]);
    assert!(
        store
            .search("sqlite", Scope::Everything, 9)
            .unwrap()
            .is_empty()
    );
    let note_now = store.note(new).unwrap();
    assert_eq!(
        (note_now.kind, note_now.replaces),
        (NoteKind::Decision, Some(old))
    );
    assert!(
        matches!(store.update(old, Author::User, note("x")), Err(Error::Replaced(a, b)) if (a, b) == (old, new))
    );
    let links = store.links(&new.to_string()).unwrap();
    assert_eq!(
        links,
        [(new.to_string(), "supersedes".into(), old.to_string())]
    );

    store.forget(new, Author::User).unwrap();
    assert!(all(&mut store).is_empty(), "the old one must not come back");
    assert!(matches!(store.note(old), Err(Error::NotFound(_))));
}

/// Each hook of an agent is a process of its own, and there are hundreds of them a day.
#[test]
fn many_short_processes_do_not_slow_down_the_next() {
    let mut memory = Fixture::new();
    let mut longest = 0;
    for number in 0..300 {
        memory
            .store
            .add(&project(), Author::Agent, note(&format!("bilgi {number}")))
            .unwrap();
        memory.reopen();
        longest = longest.max(fs::metadata(memory.path("view.sqlite-wal")).unwrap().len());
    }
    assert!(longest < 3 * 1024 * 1024, "{longest}");
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Cuts the log at every byte, as a crash could. Whatever was whole has to be there, and writing has to work,
/// both with a view that knows more than the log and without one.
#[test]
fn survives_a_crash_at_any_byte() {
    let mut it = Fixture::new();
    let wanted = ["birinci ç", "ikinci ğ", "üçüncü ş"];
    for text in wanted {
        add(&mut it.store, text);
    }
    let log = fs::read(it.path(LOG)).unwrap();
    let source = it.folder.path();
    let check = |cut: usize| {
        let copied = tempdir().unwrap();
        copy(source, copied.path());
        fs::write(copied.path().join(LOG), &log[..cut]).unwrap();
        if cut.is_multiple_of(2) {
            fs::remove_file(copied.path().join("view.sqlite")).unwrap();
        }
        let whole = log[..cut]
            .iter()
            .filter(|&&byte| byte == b'\n')
            .count()
            .saturating_sub(1);
        let mut store = Store::open(copied.path()).unwrap();
        let before = all(&mut store);
        assert_eq!(texts(&before), wanted[..whole], "cut at {cut}");

        add(&mut store, "sonraki");
        let mut store = Store::open(copied.path()).unwrap();
        let after = all(&mut store);
        // An event that only lacked its newline is kept too.
        assert!(
            after.len() == whole + 1 || after.len() == whole + 2,
            "cut at {cut}"
        );
        assert_eq!(after[..whole], before);
        assert_eq!(after.last().unwrap().text, "sonraki");
        assert!(store.damaged().unwrap().is_empty(), "cut at {cut}");
    };
    // Each cut has a folder of its own, so they can share the work.
    std::thread::scope(|scope| {
        for first in 0..8 {
            let (check, last) = (&check, log.len());
            scope.spawn(move || (first..=last).step_by(8).for_each(check));
        }
    });
}

#[test]
fn skips_damaged_lines_but_keeps_them() {
    let mut it = Fixture::new();
    add(&mut it.store, "önce");
    let mut log = fs::OpenOptions::new()
        .append(true)
        .open(it.path(LOG))
        .unwrap();
    log.write_all(b"{bozuk \xff\n").unwrap();
    add(&mut it.store, "sonra");
    assert_eq!(texts(&all(&mut it.store)), ["önce", "sonra"]);
    assert_eq!(it.store.damaged().unwrap().len(), 1);
    assert_eq!(files_with(it.folder.path(), "{bozuk ").len(), 1);
}

#[test]
fn refuses_a_newer_format() {
    let folder = tempdir().unwrap();
    fs::create_dir(folder.path().join("events")).unwrap();
    fs::write(folder.path().join(LOG), "{\"format\":3,\"log\":\"x\"}\n").unwrap();
    assert!(matches!(Store::open(folder.path()), Err(Error::Format(3))));
}

#[test]
fn writers_do_not_lose_or_repeat_numbers() {
    let folder = tempdir().unwrap();
    std::thread::scope(|scope| {
        for writer in 0..4 {
            let folder = folder.path();
            scope.spawn(move || {
                let mut store = Store::open(folder).unwrap();
                for number in 0..20 {
                    add(&mut store, &format!("yazan {writer} kayıt {number}"));
                }
            });
        }
    });
    let mut store = Store::open(folder.path()).unwrap();
    let ids: Vec<Ref> = all(&mut store).iter().map(|note| note.id).collect();
    assert_eq!(ids, (1..=80).map(Ref::Note).collect::<Vec<_>>());
    assert!(store.damaged().unwrap().is_empty());
}

#[test]
fn only_the_owner_can_read_it() {
    let mut it = Fixture::new();
    add(&mut it.store, "özel");
    it.store.refresh().unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    fn walk(folder: &Path, each: &mut impl FnMut(&Path)) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            each(&path);
            if path.is_dir() {
                walk(&path, each);
            }
        }
    }
    walk(it.folder.path(), &mut |path| {
        if path.is_dir() {
            assert_eq!(mode(path), 0o700, "{path:?}");
        } else if !path.starts_with(it.path("gorunum")) {
            assert_eq!(mode(path), 0o600, "{path:?}");
        }
    });
}

#[test]
fn takes_in_the_first_version_once() {
    let folder = tempdir().unwrap();
    let old = [
        r#"{"op":"header","version":1,"next_id":1}"#,
        r#"{"op":"add","id":1,"at":1000,"text":"Test portu 5433","tags":["db"],"project":"/proje"}"#,
        r#"{"op":"add","id":2,"at":2000,"text":"eski"}"#,
        r#"{"op":"update","id":2,"at":3000,"text":"yeni"}"#,
        r#"{"op":"add","id":5,"at":4000,"text":"silinen"}"#,
        r#"{"op":"forget","id":5,"at":5000}"#,
        "",
    ]
    .join("\n");
    fs::write(folder.path().join("memories.jsonl"), &old).unwrap();
    let mut store = Store::open(folder.path()).unwrap();
    let notes = all(&mut store);
    assert_eq!(texts(&notes), ["Test portu 5433", "yeni"]);
    assert_eq!(
        (notes[1].id, notes[1].created_at, notes[1].updated_at),
        (Ref::Note(2), 2000, 3000)
    );
    assert_eq!(
        add(&mut store, "sonraki"),
        Ref::Note(6),
        "the first version had used up to m5"
    );
    let mut again = Store::open(folder.path()).unwrap();
    assert_eq!(all(&mut again).len(), 3);
    assert_eq!(
        fs::read_to_string(folder.path().join("memories.jsonl")).unwrap(),
        old
    );

    let request = EraseRequest {
        what: vec![Ref::Note(1)],
        ..EraseRequest::default()
    };
    let plan = again.plan_erase(&request).unwrap();
    again.erase(&plan).unwrap();
    assert!(files_with(folder.path(), "portu 5433").is_empty());
}

#[test]
fn secrets_never_reach_the_disk() {
    let mut it = Fixture::new();
    let secret = format!("ghp_{}", "Zx9".repeat(12));
    let added = it
        .store
        .add(
            &project(),
            Author::Agent,
            note(&format!("anahtar {secret}")),
        )
        .unwrap();
    assert!(matches!(added, Added::New { redacted: true, .. }));
    it.store
        .moment(
            Moment::After,
            input(
                json!({"tool": "Bash", "input": {"command": format!("export T={secret}")},
                "output": {"DB_PASSWORD": "kedi-1234"}, "ok": true}),
            ),
        )
        .unwrap();
    it.store.refresh().unwrap();
    assert!(files_with(it.folder.path(), &secret).is_empty());
    assert!(files_with(it.folder.path(), "kedi-1234").is_empty());
}

#[test]
fn erasing_leaves_no_copy() {
    let mut it = Fixture::new();
    let secret = "Ali'nin yeni telefonu 555 0142";
    let id = it
        .store
        .add(&project(), Author::User, note(secret))
        .unwrap()
        .id();
    let kept = it
        .store
        .add(&project(), Author::User, note("Testler 5433 portunda"))
        .unwrap()
        .id();
    for (moment, value) in [
        (
            Moment::Message,
            json!({"text": format!("Şunu not al: {secret}")}),
        ),
        (
            Moment::After,
            json!({"tool": "recall", "output": [{"text": secret}], "ok": true}),
        ),
        (
            Moment::After,
            json!({"tool": "Bash", "output": "42 test geçti", "ok": true}),
        ),
    ] {
        it.store.moment(moment, input(value)).unwrap();
    }
    let source = it.store.history("not al", Scope::Everything, 1).unwrap()[0].id;
    let derived = NewNote {
        sources: vec![source],
        ..note("Kullanıcı numarasını değiştirdi")
    };
    let derived = it
        .store
        .add(&project(), Author::Agent, derived)
        .unwrap()
        .id();
    it.store.refresh().unwrap();
    fs::write(it.path("preferences.md"), format!("- {secret}\n")).unwrap();
    assert!(files_with(it.folder.path(), "555 0142").len() >= 5);

    let request = EraseRequest {
        what: vec![id],
        ..EraseRequest::default()
    };
    let plan = it.store.plan_erase(&request).unwrap();
    assert_eq!(
        plan.events.len(),
        3,
        "the note, the message and the output: {:?}",
        plan.events
    );
    assert_eq!(plan.withdrawn, [derived]);
    let left = it.store.erase(&plan).unwrap();
    assert!(left[0].contains("preferences.md"), "{left:?}");
    fs::remove_file(it.path("preferences.md")).unwrap();

    assert_eq!(
        files_with(it.folder.path(), "555 0142"),
        [] as [std::path::PathBuf; 0]
    );
    assert_eq!(
        all(&mut it.store)
            .iter()
            .map(|note| note.id)
            .collect::<Vec<_>>(),
        [kept]
    );
    assert_eq!(it.store.withdrawn().unwrap()[0].id, derived);
    assert!(it.store.damaged().unwrap().is_empty());
    assert_eq!(
        it.store
            .history("test geçti", Scope::Everything, 9)
            .unwrap()
            .len(),
        1
    );
    it.reopen();
    assert_eq!(add(&mut it.store, "sonraki"), Ref::Note(4));
}

/// A crash after the event was written, and before the texts were gone.
#[test]
fn erasing_goes_on_after_a_crash() {
    let mut it = Fixture::new();
    let id = add(&mut it.store, "çok gizli bir bilgi");
    let copied = tempdir().unwrap();
    copy(it.folder.path(), copied.path());
    let request = EraseRequest {
        what: vec![id],
        ..EraseRequest::default()
    };
    let plan = it.store.plan_erase(&request).unwrap();
    it.store.erase(&plan).unwrap();
    // Only the log got to the disk.
    fs::copy(it.path(LOG), copied.path().join(LOG)).unwrap();
    assert!(!files_with(copied.path(), "gizli").is_empty());
    let mut store = Store::open(copied.path()).unwrap();
    assert!(all(&mut store).is_empty());
    assert!(files_with(copied.path(), "gizli").is_empty());
}

#[test]
fn erases_what_was_forgotten_or_replaced() {
    let mut it = Fixture::new();
    let first = add(&mut it.store, "eski telefon 555 0142");
    it.store
        .update(first, Author::User, note("yeni telefon 555 0199"))
        .unwrap();
    let last = add(&mut it.store, "unutulan bilgi zeytin");
    it.store.forget(last, Author::User).unwrap();
    let before = all(&mut it.store);
    let request = EraseRequest {
        forgotten: true,
        ..EraseRequest::default()
    };
    let plan = it.store.plan_erase(&request).unwrap();
    it.store.erase(&plan).unwrap();
    assert!(files_with(it.folder.path(), "555 0142").is_empty());
    assert!(files_with(it.folder.path(), "zeytin").is_empty());
    assert_eq!(all(&mut it.store), before);
    assert!(
        it.store.plan_erase(&request).is_err(),
        "there is nothing left to erase"
    );
}

#[test]
fn erases_by_text() {
    let mut it = Fixture::new();
    add(&mut it.store, "Müşterinin adı Zeynep");
    add(&mut it.store, "Başka bir şey");
    it.store
        .moment(Moment::Message, input(json!({"text": "ZEYNEP aradı"})))
        .unwrap();
    let request = EraseRequest {
        matching: Some("zeynep".into()),
        ..EraseRequest::default()
    };
    let plan = it.store.plan_erase(&request).unwrap();
    assert_eq!(plan.events.len(), 2);
    it.store.erase(&plan).unwrap();
    assert_eq!(texts(&all(&mut it.store)), ["Başka bir şey"]);
}

#[test]
fn the_files_for_people() {
    let mut it = Fixture::new();
    let folder = |it: &Fixture| {
        let mut entries = fs::read_dir(it.path("gorunum")).unwrap();
        entries.next().unwrap().unwrap().path()
    };
    it.store
        .add(&project(), Author::User, note("Testler 5433 portunda"))
        .unwrap();
    let hidden = NewNote {
        private: true,
        ..note("Kimse görmesin")
    };
    it.store.add(&project(), Author::User, hidden).unwrap();
    assert!(it.store.refresh().unwrap().is_empty());
    let file = folder(&it).join("notlar.md");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("### n-1 · Testler 5433 portunda"), "{text}");
    assert!(files_with(&it.path("gorunum"), "görmesin").is_empty());

    // What somebody wrote into it is kept, but aside.
    fs::write(&file, text.replace("5433", "9999")).unwrap();
    it.store
        .add(&project(), Author::User, note("İkinci"))
        .unwrap();
    let told = it.store.refresh().unwrap();
    assert!(told[0].contains("changed by hand"), "{told:?}");
    assert!(fs::read_to_string(&file).unwrap().contains("5433"));
    assert_eq!(
        files_with(&it.path("gorunum"), "9999"),
        [folder(&it).join("notlar.elle-1.md")]
    );
    fs::remove_file(folder(&it).join("notlar.elle-1.md")).unwrap();

    for id in 1..=3 {
        it.store.forget(Ref::Note(id), Author::User).unwrap();
    }
    it.store.refresh().unwrap();
    assert!(!file.exists());
}
