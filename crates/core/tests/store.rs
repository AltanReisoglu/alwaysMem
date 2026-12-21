use std::fs;
use std::io::Write;

use alwaysmem_core::{Added, Error, MAX_TEXT_BYTES, Memory, Scope, Store};
use tempfile::{TempDir, tempdir};

fn new() -> (TempDir, Store) {
    let folder = tempdir().unwrap();
    let store = Store::open(folder.path()).unwrap();
    (folder, store)
}

fn add(store: &mut Store, text: &str) -> u64 {
    match store.add(text, &[], None).unwrap() {
        Added::New(id) => id,
        Added::Existing(id) => panic!("m{id} is already there"),
    }
}

fn all(store: &mut Store) -> Vec<Memory> {
    let mut all = store.recent(Scope::Everything, usize::MAX).unwrap();
    all.sort_by_key(|memory| memory.id);
    all
}

fn texts(memories: &[Memory]) -> Vec<&str> {
    memories.iter().map(|memory| memory.text.as_str()).collect()
}

#[test]
fn survives_reopening() {
    let (folder, mut store) = new();
    let tags = ["db".to_owned(), " db ".to_owned(), String::new()];
    store
        .add("  postgres 5433'te\nçalışıyor ", &tags, Some("/proje"))
        .unwrap();
    let second = add(&mut store, "eski");
    store.update(second, "yeni").unwrap();
    let third = add(&mut store, "silinecek");
    store.forget(third).unwrap();
    let before = all(&mut store);
    drop(store);

    let after = all(&mut Store::open(folder.path()).unwrap());
    assert_eq!(after, before);
    assert_eq!(texts(&after), ["postgres 5433'te\nçalışıyor", "yeni"]);
    assert_eq!(
        (after[0].tags.as_slice(), after[0].project.as_deref()),
        (&["db".to_owned()][..], Some("/proje"))
    );
}

#[test]
fn refuses_bad_input() {
    let (_folder, mut store) = new();
    assert!(matches!(store.add(" \n", &[], None), Err(Error::Empty)));
    assert!(matches!(
        store.add(&"x".repeat(MAX_TEXT_BYTES + 1), &[], None),
        Err(Error::TooLong(_))
    ));
    assert!(matches!(store.update(7, "x"), Err(Error::NotFound(7))));
    assert!(matches!(store.forget(7), Err(Error::NotFound(7))));
}

#[test]
fn does_not_save_twice() {
    let (_folder, mut store) = new();
    let id = add(&mut store, "aynı");
    assert_eq!(store.add("aynı ", &[], None).unwrap(), Added::Existing(id));
    assert_eq!(
        store.add("aynı", &[], Some("/proje")).unwrap(),
        Added::New(id + 1)
    );
}

/// Cuts the log at every byte, as a crash could. Whatever was whole has to be there, and writing has to work.
#[test]
fn survives_a_crash_at_any_byte() {
    let (folder, mut store) = new();
    for text in ["birinci ç", "ikinci ğ", "üçüncü ş"] {
        add(&mut store, text);
    }
    let log = fs::read(store.path()).unwrap();
    let _ = folder;

    for cut in 0..=log.len() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("memories.jsonl");
        fs::write(&path, &log[..cut]).unwrap();
        let mut store = Store::open(folder.path()).unwrap();
        let whole = log[..cut]
            .iter()
            .filter(|&&byte| byte == b'\n')
            .count()
            .saturating_sub(1);
        let before = all(&mut store);
        assert_eq!(
            texts(&before),
            ["birinci ç", "ikinci ğ", "üçüncü ş"][..whole],
            "cut at {cut}"
        );

        add(&mut store, "sonraki");
        let after = all(&mut Store::open(folder.path()).unwrap());
        // A record that only lacked its newline is kept too.
        assert!(
            after.len() == whole + 1 || after.len() == whole + 2,
            "cut at {cut}"
        );
        assert_eq!(after[..whole], before);
        assert_eq!(after.last().unwrap().text, "sonraki");
        assert!(
            Store::open(folder.path()).unwrap().damaged().is_empty(),
            "cut at {cut}"
        );
        assert!(
            fs::read(&path).unwrap().starts_with(b"{\"op\":\"header\""),
            "cut at {cut}"
        );
    }
}

#[test]
fn skips_damaged_lines_but_keeps_them() {
    let (folder, mut store) = new();
    add(&mut store, "önce");
    let mut log = fs::OpenOptions::new()
        .append(true)
        .open(store.path())
        .unwrap();
    log.write_all(b"{bozuk \xff\n").unwrap();
    add(&mut store, "sonra");

    assert_eq!(texts(&all(&mut store)), ["önce", "sonra"]);
    assert_eq!(store.damaged(), [3]);
    let before = fs::read(store.path()).unwrap();
    assert!(matches!(store.compact(), Err(Error::Damaged(lines)) if lines == [3]));
    assert_eq!(
        fs::read(folder.path().join("memories.jsonl")).unwrap(),
        before
    );
}

#[test]
fn refuses_a_newer_format() {
    let folder = tempdir().unwrap();
    fs::write(
        folder.path().join("memories.jsonl"),
        "{\"op\":\"header\",\"version\":2,\"next_id\":1}\n",
    )
    .unwrap();
    assert!(matches!(Store::open(folder.path()), Err(Error::Version(2))));

    // Also if another program upgrades the log while we have it open, and on every later call.
    let (folder, mut store) = new();
    add(&mut store, "eski biçim");
    let newer = folder.path().join("newer");
    fs::write(&newer, "{\"op\":\"header\",\"version\":2,\"next_id\":1}\n").unwrap();
    fs::rename(&newer, store.path()).unwrap();
    for _ in 0..2 {
        assert!(matches!(
            store.add("yeni", &[], None),
            Err(Error::Version(2))
        ));
    }
}

#[test]
fn stores_see_each_other() {
    let (folder, mut a) = new();
    let mut b = Store::open(folder.path()).unwrap();
    let id = add(&mut a, "ortak bilgi");
    assert_eq!(
        texts(&b.search("ortak", Scope::Everything, 5).unwrap()),
        ["ortak bilgi"]
    );
    b.update(id, "değişen bilgi").unwrap();
    assert_eq!(texts(&all(&mut a)), ["değişen bilgi"]);

    // More than once, since the file system may give a new log the inode of an old one.
    for round in 0..5 {
        a.compact().unwrap();
        let id = add(&mut b, &format!("tur {round}"));
        assert_eq!(all(&mut a), all(&mut b));
        a.forget(id).unwrap();
        assert_eq!(all(&mut a), all(&mut b));
    }
}

#[test]
fn writers_do_not_lose_or_repeat_ids() {
    let (folder, mut store) = new();
    std::thread::scope(|scope| {
        for writer in 0..6 {
            let path = folder.path();
            scope.spawn(move || {
                let mut store = Store::open(path).unwrap();
                for number in 0..20 {
                    add(&mut store, &format!("yazan {writer} sayı {number}"));
                    if number % 7 == 0 {
                        store.compact().unwrap();
                    }
                }
            });
        }
    });
    let ids: Vec<u64> = all(&mut store).iter().map(|memory| memory.id).collect();
    assert_eq!(ids, (1..=120).collect::<Vec<u64>>());
    assert!(store.damaged().is_empty());
}

#[test]
fn compacting_erases_what_was_forgotten() {
    let (folder, mut store) = new();
    let first = add(&mut store, "gizli-eski");
    store.update(first, "kalan").unwrap();
    let last = add(&mut store, "gizli-silinen");
    store.forget(last).unwrap();
    let before = all(&mut store);
    assert!(fs::read_to_string(store.path()).unwrap().contains("gizli"));

    store.compact().unwrap();
    assert!(!fs::read_to_string(store.path()).unwrap().contains("gizli"));
    let mut store = Store::open(folder.path()).unwrap();
    assert_eq!(all(&mut store), before);
    assert_eq!(
        add(&mut store, "yeni"),
        last + 1,
        "an id is never used again"
    );
}

#[test]
fn keeps_projects_apart() {
    let (_folder, mut store) = new();
    store.add("port 1", &[], Some("/a")).unwrap();
    store.add("port 2", &[], Some("/b")).unwrap();
    store.add("port 3", &[], None).unwrap();
    let mut found = |scope| {
        let mut found: Vec<u64> = store
            .search("port", scope, 9)
            .unwrap()
            .iter()
            .map(|memory| memory.id)
            .collect();
        found.sort();
        found
    };
    assert_eq!(found(Scope::Project(Some("/a"))), [1, 3]);
    assert_eq!(found(Scope::Project(None)), [3]);
    assert_eq!(found(Scope::Everything), [1, 2, 3]);
}

#[test]
fn ranks_the_right_memory_first() {
    let (_folder, mut store) = new();
    for text in [
        "Kullanıcı kısa ve Türkçe cevap tercih ediyor",
        "Projenin ana dili Rust, Rattle sonraya bırakıldı",
        "Test veritabanı 5433 portunda çalışıyor",
        "Dağıtım cuma günleri yapılmaz",
        "The staging server is deployed from the release branch",
        "Kitaplığın kayıt biçimi JSONL",
    ] {
        add(&mut store, text);
    }
    for (query, wanted) in [
        ("hangi dili kullanıyoruz", 2),
        ("kullanıcının tercihleri neler", 1),
        ("veritabani portu", 3),
        ("CUMA dağıtımı", 4),
        ("which branch do we deploy from", 5),
        ("kitaplık", 6),
    ] {
        let found = store.search(query, Scope::Everything, 3).unwrap();
        assert_eq!(
            found.first().map(|memory| memory.id),
            Some(wanted),
            "{query}: {:?}",
            texts(&found)
        );
    }
    assert!(
        store
            .search("kahve makinesi", Scope::Everything, 3)
            .unwrap()
            .is_empty()
    );
    assert!(store.search("", Scope::Everything, 3).unwrap().is_empty());
}

#[test]
fn only_the_owner_can_read_it() {
    use std::os::unix::fs::PermissionsExt;
    let parent = tempdir().unwrap();
    let folder = parent.path().join("bellek");
    let store = Store::open(&folder).unwrap();
    assert_eq!(
        fs::metadata(&folder).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(store.path()).unwrap().permissions().mode() & 0o777,
        0o600
    );
}
