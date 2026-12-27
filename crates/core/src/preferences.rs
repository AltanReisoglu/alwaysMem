//! The user's own rules, in a file that only the user writes. The agent can suggest, and no more.

use std::fs;
use std::io;
use std::path::PathBuf;

use serde_json::json;

use crate::error::{Error, Result};
use crate::event::{Author, Context, Draft, Kind, Ref};
use crate::store::Store;
use crate::view;

pub const FILE: &str = "preferences.md";

impl Store {
    pub fn preferences_path(&self) -> PathBuf {
        self.directory.join(FILE)
    }

    /// What the user wrote, word for word. A change since the last time goes into the log.
    pub fn preferences(&mut self) -> Result<String> {
        let text = match fs::read_to_string(self.preferences_path()) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error.into()),
        };
        let hash = hash(&text);
        let changed =
            |db: &_| Ok(view::meta::<String>(db, "preferences")?.unwrap_or_default() != hash);
        let empty = text.trim().is_empty();
        let known = self.read(|db| Ok(view::meta::<String>(db, "preferences")?.is_some()))?;
        if (known || !empty) && self.read(changed)? {
            let mut writer = self.write()?;
            if changed(writer.db())? {
                let draft = Draft::new(Kind::Preferences, Author::User)
                    .body(&Context::default(), &json!({"hash": hash, "text": text}));
                writer.append(draft)?;
            }
        }
        Ok(text.trim().to_owned())
    }

    /// Passes a wish of the agent on to the user.
    pub fn suggest_preference(&mut self, context: &Context, text: &str) -> Result<Ref> {
        if text.trim().is_empty() {
            return Err(Error::Empty);
        }
        let draft = Draft::new(Kind::Suggestion, Author::Agent)
            .body(context, &json!({"text": text.trim()}));
        Ok(Ref::Event(self.write()?.append(draft)?.id))
    }

    /// Suggestions since the user last changed the file.
    pub fn suggestions(&mut self) -> Result<Vec<(Ref, String)>> {
        let rows: Vec<(u64, Option<String>)> = self.read(|db| {
            let mut statement = db.prepare_cached(
                "SELECT id, content FROM heard_event WHERE kind = 'suggestion'
                 AND id > (SELECT coalesce(max(id), 0) FROM event WHERE kind = 'preferences') ORDER BY id",
            )?;
            let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        let mut found = Vec::new();
        for (id, content) in rows {
            if let Some(body) = self.body(content.as_deref())?
                && let Some(text) = body.data["text"].as_str()
            {
                found.push((Ref::Event(id), text.to_owned()));
            }
        }
        Ok(found)
    }
}

pub(crate) fn hash(text: &str) -> String {
    format!("{:016x}", fnv(text))
}

/// FNV-1a. It only has to notice a change, and to stay the same between versions of the program.
pub(crate) fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}
