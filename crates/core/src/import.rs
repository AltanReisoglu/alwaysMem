//! Takes in the file of the first version, once. The file stays as it is.

use std::collections::BTreeMap;
use std::fs;
use std::io;

use serde::Deserialize;
use serde_json::json;

use crate::error::{Error, Result};
use crate::event::{Author, Context, Draft, Kind, Ref};
use crate::notes::{self, NewNote};
use crate::store::Store;
use crate::view;

pub(crate) const FILE: &str = "memories.jsonl";

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Record {
    Header {
        version: u32,
        next_id: u64,
    },
    Add {
        id: u64,
        at: u64,
        updated_at: Option<u64>,
        text: String,
        #[serde(default)]
        tags: Vec<String>,
        project: Option<String>,
    },
    Update {
        id: u64,
        at: u64,
        text: String,
    },
    Forget {
        id: u64,
    },
}

pub(crate) fn first_version(store: &mut Store) -> Result<()> {
    let bytes = match fs::read(store.directory.join(FILE)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let done = |db: &rusqlite::Connection| -> Result<bool> {
        Ok(db
            .prepare_cached("SELECT count(*) FROM event WHERE kind = 'import'")?
            .query_row([], |row| row.get(0))?)
    };
    if store.read(done)? {
        return Ok(());
    }

    let mut memories: BTreeMap<u64, (Option<String>, NewNote)> = BTreeMap::new();
    let mut last = 0;
    for line in bytes.split_inclusive(|&byte| byte == b'\n') {
        // Lines that can't be read were skipped by the first version too.
        match serde_json::from_slice(line) {
            Ok(Record::Header { version, next_id }) => {
                if version != 1 {
                    return Err(Error::Format(version));
                }
                last = last.max(next_id.saturating_sub(1));
            }
            Ok(Record::Add {
                id,
                at,
                updated_at,
                text,
                tags,
                project,
            }) => {
                let note = NewNote {
                    text,
                    tags,
                    created_at: Some(at),
                    updated_at: Some(updated_at.unwrap_or(at)),
                    ..NewNote::default()
                };
                memories.insert(id, (project, note));
                last = last.max(id);
            }
            Ok(Record::Update { id, at, text }) => {
                if let Some((_, note)) = memories.get_mut(&id) {
                    note.text = text;
                    note.updated_at = Some(at);
                }
            }
            Ok(Record::Forget { id }) => {
                memories.remove(&id);
            }
            Err(_) => {}
        }
    }

    let mut writer = store.write()?;
    if done(writer.db())? {
        return Ok(()); // Another process was faster.
    }
    let count = memories.len();
    // If there are notes already, the old numbers can be taken, so the old notes get new ones.
    let fresh = view::next_number(writer.db(), "last_n")? == 1;
    let was_cut_short = view::meta::<u64>(writer.db(), "last_n")?.unwrap_or(0);
    for (id, (project, note)) in memories {
        let known: bool = writer.db().query_row(
            "SELECT count(*) FROM note WHERE text = ?1 AND project IS ?2",
            rusqlite::params![note.text, project],
            |row| row.get(0),
        )?;
        if known {
            continue; // A crash cut an earlier try short.
        }
        let id = if fresh || id > was_cut_short {
            id
        } else {
            view::next_number(writer.db(), "last_n")?
        };
        let context = Context {
            project,
            ..Context::default()
        };
        notes::save(
            &mut writer,
            &context,
            Author::Agent,
            Ref::Note(id),
            note,
            None,
        )?;
    }
    let last = last.max(view::next_number(writer.db(), "last_n")? - 1);
    let draft = Draft::new(Kind::Import, Author::Code)
        .about(Ref::Note(last))
        .body(&Context::default(), &json!({"file": FILE, "notes": count}));
    writer.append(draft)?;
    Ok(())
}
