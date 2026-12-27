//! A note that rests on a file says so when the file has changed since.

mod common;

use std::fs::{self, File};
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use alwaysmem_core::{Added, Author, Moment, NewNote, NoteKind, Ref};
use common::*;
use serde_json::json;

const PORT: &str = "Sunucunun portu 5433.";

impl Fixture {
    fn touch(&mut self, session: &str, tool: &str, path: &Path, ok: bool) -> Ref {
        let field = if tool == "Read" { "reads" } else { "writes" };
        let step =
            json!({"session": session, "tool": tool, "harmless": true, "ok": ok, field: [path]});
        let answer = self.store.moment(Moment::After, input(step)).unwrap();
        self.pass(10_000);
        answer.event.unwrap()
    }

    fn save(&mut self, text: &str, source: Ref) -> Ref {
        let new = NewNote {
            sources: vec![source],
            ..note(text)
        };
        let id = self.store.add(&project(), Author::Agent, new).unwrap().id();
        self.pass(10_000);
        id
    }

    fn doubt(&mut self, id: Ref) -> String {
        self.store.note(id).unwrap().look_again.unwrap_or_default()
    }
}

/// Changes the file, `later` milliseconds after the test began.
fn write(path: &Path, later: u64) {
    fs::write(path, "port = 5433").unwrap();
    let file = File::options().write(true).open(path).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_millis(START + later))
        .unwrap();
}

#[test]
fn a_later_step_changed_the_file() {
    let mut it = Fixture::new();
    let path = it.path("ayar.toml");
    write(&path, 0);
    let read = it.touch("a", "Read", &path, true);
    let id = it.save(PORT, read);
    assert_eq!(it.doubt(id), "");
    it.touch("b", "Edit", &path, false);
    assert_eq!(it.doubt(id), "", "nothing came of it");

    let edit = it.touch("b", "Edit", &path, true);
    let wanted = format!("{} was changed since, in {edit}", path.display());
    assert_eq!(it.doubt(id), wanted);
    // It is told all the same, wherever the note is.
    for (moment, text) in [
        (Moment::Message, "sunucu portu ne?"),
        (Moment::Wake, "startup"),
    ] {
        let value = json!({"session": "c", "text": text, "source": text});
        let context = it.store.moment(moment, input(value)).unwrap().context;
        assert!(
            context.contains(PORT) && context.contains(&format!("(look again: {wanted})")),
            "{context}"
        );
    }

    // Somebody looks, and it still holds.
    let read = it.touch("c", "Read", &path, true);
    let same = NewNote {
        sources: vec![read],
        ..note(PORT)
    };
    let new = it.store.update(id, Author::Agent, same).unwrap();
    assert!(matches!(new, Added::New { .. }));
    assert_eq!(it.doubt(new.id()), "");
    let same = it.store.update(new.id(), Author::Agent, note(PORT));
    assert_eq!(same.unwrap(), Added::Existing(new.id()));
}

#[test]
fn whoever_wrote_the_note_knows_what_they_did() {
    let mut it = Fixture::new();
    let path = it.path("ayar.toml");
    write(&path, 0);
    let read = it.touch("a", "Read", &path, true);
    write(&path, 10_000);
    it.touch("a", "Edit", &path, true);
    let id = it.save(PORT, read);
    assert_eq!(it.doubt(id), "");

    // But not what somebody else did in the meantime.
    let read = it.touch("a", "Read", &path, true);
    it.touch("b", "Edit", &path, true);
    let id = it.save("Zaman aşımı 30 saniye.", read);
    assert!(it.doubt(id).contains("was changed since"));
}

#[test]
fn somebody_changed_the_file_without_us() {
    let mut it = Fixture::new();
    let path = it.path("ayar.toml");
    write(&path, 0);
    let read = it.touch("a", "Read", &path, true);
    let id = it.save(PORT, read);
    write(&path, 1_000);
    assert_eq!(it.doubt(id), "", "the clocks may differ a bit");
    write(&path, 60_000);
    assert!(it.doubt(id).contains("was changed since, on 2026-12-01"));
    fs::remove_file(&path).unwrap();
    assert!(it.doubt(id).ends_with("ayar.toml is gone"));

    // On another computer there isn't even the folder.
    let far = Path::new("/boyle/bir/klasor/yok.toml");
    let read = it.touch("a", "Read", far, true);
    let id = it.save("Uzaktaki ayar 7.", read);
    assert_eq!(it.doubt(id), "");
}

#[test]
fn a_rule_that_may_be_out_of_date_says_so() {
    let mut it = Fixture::new();
    let path = it.path("KATKI.md");
    write(&path, 0);
    let read = it.touch("a", "Read", &path, true);
    let rule = NewNote {
        kind: NoteKind::Constraint,
        when: Some("git push".to_owned()),
        sources: vec![read],
        ..note("Önce testleri çalıştır.")
    };
    it.store.add(&project(), Author::Agent, rule).unwrap();
    write(&path, 60_000);
    let step = json!({"session": "b", "tool": "Bash", "input": {"command": "git push"}});
    let answer = it.store.moment(Moment::Before, input(step)).unwrap();
    let reason = answer.reason.unwrap();
    assert!(reason.contains("(look again: "), "{reason}");
}
