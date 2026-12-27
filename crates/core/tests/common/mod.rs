#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use alwaysmem_core::{Added, Author, Context, Hints, Input, NewNote, Note, Ref, Scope, Store};
use tempfile::{TempDir, tempdir};

pub const HOUR: u64 = 3_600_000;
/// 2026-12-01T06:00:00Z, which is 09:00 in Istanbul.
pub const START: u64 = 1_796_104_800_000;

/// A store with a clock that only moves when the test says so.
pub struct Fixture {
    pub folder: TempDir,
    pub now: Arc<AtomicU64>,
    pub store: Store,
}

impl Fixture {
    pub fn new() -> Fixture {
        let folder = tempdir().unwrap();
        let now = Arc::new(AtomicU64::new(START));
        let store = open(folder.path(), &now);
        Fixture { folder, now, store }
    }

    pub fn reopen(&mut self) {
        self.store = open(self.folder.path(), &self.now);
    }

    pub fn pass(&self, milliseconds: u64) {
        self.now.fetch_add(milliseconds, Ordering::SeqCst);
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }
}

fn open(folder: &Path, now: &Arc<AtomicU64>) -> Store {
    let now = now.clone();
    let mut store = Store::open_with(folder, Box::new(move || now.load(Ordering::SeqCst))).unwrap();
    store.set_hints(Hints {
        hide_one_in: 0,
        ..Hints::default()
    });
    store
}

pub fn note(text: &str) -> NewNote {
    NewNote {
        text: text.to_owned(),
        ..NewNote::default()
    }
}

pub fn project() -> Context {
    Context {
        project: Some("/proje".to_owned()),
        ..Context::default()
    }
}

pub fn input(value: serde_json::Value) -> Input {
    let mut value = value;
    value["project"] = "/proje".into();
    serde_json::from_value(value).unwrap()
}

pub fn add(store: &mut Store, text: &str) -> Ref {
    match store
        .add(&Context::default(), Author::User, note(text))
        .unwrap()
    {
        Added::New { id, .. } => id,
        Added::Existing(id) => panic!("{id} is already there"),
    }
}

pub fn all(store: &mut Store) -> Vec<Note> {
    let mut all = store.recent(Scope::Everything, usize::MAX).unwrap();
    all.sort_by_key(|note| note.id);
    all
}

pub fn texts(notes: &[Note]) -> Vec<&str> {
    notes.iter().map(|note| note.text.as_str()).collect()
}

/// The files below a folder that have these bytes in them.
pub fn files_with(folder: &Path, bytes: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files_with(&path, bytes));
        } else {
            let content = fs::read(&path).unwrap();
            if content
                .windows(bytes.len())
                .any(|window| window == bytes.as_bytes())
            {
                found.push(path);
            }
        }
    }
    found
}
