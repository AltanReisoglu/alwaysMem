//! The log: a file with one JSON record on each line.
//!
//! - A change is one appended line, which is synced before the call returns.
//! - A line counts once it ends in a newline, so a crash in the middle of a write loses only that write.
//! - Every process takes the lock file for each call, and first reads what the others have appended.
//! - `compact` replaces the file by a rename. Other processes notice the new file and read it from the start.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::search::Index;

/// A memory is a fact or a decision, and not a document.
pub const MAX_TEXT_BYTES: usize = 16 * 1024;

const VERSION: u32 = 1;
const LOG: &str = "memories.jsonl";

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Empty,
    TooLong(usize),
    NotFound(u64),
    /// The log was written by a version of this program that we don't know.
    Version(u32),
    /// The numbers of the lines that can't be read. Only `compact` refuses to go on with them.
    Damaged(Vec<usize>),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(error) => write!(f, "{error}"),
            Error::Empty => write!(f, "a memory can't be empty"),
            Error::TooLong(bytes) => write!(
                f,
                "a memory can have {MAX_TEXT_BYTES} bytes, and this one has {bytes}"
            ),
            Error::NotFound(id) => write!(f, "there is no memory m{id}"),
            Error::Version(version) => {
                write!(
                    f,
                    "the log has format {version}, and this program only knows format {VERSION}"
                )
            }
            Error::Damaged(lines) => write!(
                f,
                "{LOG} has lines that can't be read, so nothing was changed: {lines:?}"
            ),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error::Io(error)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Memory {
    pub id: u64,
    pub text: String,
    pub tags: Vec<String>,
    /// The folder of the project that it belongs to, or `None` if it holds everywhere.
    pub project: Option<String>,
    /// In milliseconds since 1970.
    pub created_at: u64,
    pub updated_at: u64,
}

impl Memory {
    /// What a search looks at.
    fn searchable(&self) -> String {
        format!("{} {}", self.text, self.tags.join(" "))
    }
}

/// Which memories a query sees.
#[derive(Clone, Copy, Debug)]
pub enum Scope<'a> {
    Everything,
    /// Those of this project, and those that hold everywhere. `None` leaves just the latter.
    Project(Option<&'a str>),
}

impl Scope<'_> {
    fn has(self, memory: &Memory) -> bool {
        match self {
            Scope::Everything => true,
            Scope::Project(project) => {
                memory.project.is_none() || memory.project.as_deref() == project
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Added {
    New(u64),
    /// The same text was already there, so nothing was written.
    Existing(u64),
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Record {
    /// The first line. `next_id` keeps ids from being used again after `compact` has dropped their memories.
    Header {
        version: u32,
        next_id: u64,
    },
    Add {
        id: u64,
        at: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        updated_at: Option<u64>,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tags: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<String>,
    },
    Update {
        id: u64,
        at: u64,
        text: String,
    },
    Forget {
        id: u64,
        at: u64,
    },
}

/// What the log says so far.
struct State {
    memories: BTreeMap<u64, Memory>,
    index: Index,
    next_id: u64,
    /// How much of the log has been read, which always ends at a newline.
    read: u64,
    lines: usize,
    damaged: Vec<usize>,
}

impl State {
    fn new() -> State {
        State {
            memories: BTreeMap::new(),
            index: Index::default(),
            next_id: 1,
            read: 0,
            lines: 0,
            damaged: Vec::new(),
        }
    }

    /// Reads whole lines.
    fn read_lines(&mut self, bytes: &[u8]) -> Result<()> {
        for line in bytes.split_inclusive(|&byte| byte == b'\n') {
            self.lines += 1;
            self.read += line.len() as u64;
            if line.trim_ascii().is_empty() {
                continue;
            }
            let applied = match serde_json::from_slice(line) {
                Ok(record) => self.apply(record)?,
                Err(_) => false,
            };
            if !applied {
                self.damaged.push(self.lines);
            }
        }
        Ok(())
    }

    /// Whether the record made sense. If not, it changed nothing.
    fn apply(&mut self, record: Record) -> Result<bool> {
        match record {
            Record::Header { version, next_id } => {
                if version != VERSION {
                    return Err(Error::Version(version));
                }
                self.next_id = self.next_id.max(next_id);
            }
            Record::Add {
                id,
                at,
                updated_at,
                text,
                tags,
                project,
            } => {
                if self.memories.contains_key(&id) {
                    return Ok(false);
                }
                let memory = Memory {
                    id,
                    text,
                    tags,
                    project,
                    created_at: at,
                    updated_at: updated_at.unwrap_or(at),
                };
                self.next_id = self.next_id.max(id.saturating_add(1));
                self.index.insert(id, &memory.searchable());
                self.memories.insert(id, memory);
            }
            Record::Update { id, at, text } => {
                let Some(memory) = self.memories.get_mut(&id) else {
                    return Ok(false);
                };
                self.index.remove(id, &memory.searchable());
                memory.text = text;
                memory.updated_at = at;
                self.index.insert(id, &memory.searchable());
            }
            Record::Forget { id, .. } => {
                let Some(memory) = self.memories.remove(&id) else {
                    return Ok(false);
                };
                self.index.remove(id, &memory.searchable());
            }
        }
        Ok(true)
    }
}

pub struct Store {
    directory: PathBuf,
    /// It stays open, so that the inode of a replaced log can't be given to a new one.
    log: File,
    state: State,
}

impl Store {
    /// Opens the log in `directory`, and creates both if they aren't there.
    pub fn open(directory: impl Into<PathBuf>) -> Result<Store> {
        let directory = directory.into();
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&directory)?;
        let _lock = lock(&directory)?;
        let log = open_log(&directory)?;
        let mut store = Store {
            directory,
            log,
            state: State::new(),
        };
        store.catch_up()?;
        Ok(store)
    }

    pub fn path(&self) -> PathBuf {
        self.directory.join(LOG)
    }

    /// The numbers of the log's lines that can't be read. They are skipped, and stay in the file.
    pub fn damaged(&self) -> &[usize] {
        &self.state.damaged
    }

    pub fn add(&mut self, text: &str, tags: &[String], project: Option<&str>) -> Result<Added> {
        let text = checked(text)?;
        let _lock = self.begin_write()?;
        let same = |memory: &&Memory| memory.text == text && memory.project.as_deref() == project;
        if let Some(memory) = self.state.memories.values().find(same) {
            return Ok(Added::Existing(memory.id));
        }
        let mut kept: Vec<String> = Vec::new();
        for tag in tags.iter().map(|tag| tag.trim()) {
            if !tag.is_empty() && !kept.iter().any(|other| other == tag) {
                kept.push(tag.to_owned());
            }
        }
        let id = self.state.next_id;
        let project = project.map(str::to_owned);
        self.append(Record::Add {
            id,
            at: now(),
            updated_at: None,
            text: text.to_owned(),
            tags: kept,
            project,
        })?;
        Ok(Added::New(id))
    }

    pub fn update(&mut self, id: u64, text: &str) -> Result<()> {
        let text = checked(text)?;
        let _lock = self.begin_write()?;
        self.known(id)?;
        self.append(Record::Update {
            id,
            at: now(),
            text: text.to_owned(),
        })
    }

    /// Hides a memory. Its text stays in the log until `compact`.
    pub fn forget(&mut self, id: u64) -> Result<()> {
        let _lock = self.begin_write()?;
        self.known(id)?;
        self.append(Record::Forget { id, at: now() })
    }

    /// The best matches first, and the newer one first if two match as well.
    pub fn search(&mut self, query: &str, scope: Scope, limit: usize) -> Result<Vec<Memory>> {
        self.begin_read()?;
        let scores = self.state.index.search(query);
        let mut found: Vec<(f64, &Memory)> = scores
            .into_iter()
            .filter_map(|(id, score)| Some((score, self.state.memories.get(&id)?)))
            .filter(|(_, memory)| scope.has(memory))
            .collect();
        found.sort_by(|(a, x), (b, y)| b.total_cmp(a).then(y.id.cmp(&x.id)));
        Ok(found
            .into_iter()
            .take(limit)
            .map(|(_, memory)| memory.clone())
            .collect())
    }

    /// The latest changes first.
    pub fn recent(&mut self, scope: Scope, limit: usize) -> Result<Vec<Memory>> {
        self.begin_read()?;
        let mut found: Vec<&Memory> = self
            .state
            .memories
            .values()
            .filter(|memory| scope.has(memory))
            .collect();
        found.sort_by_key(|memory| std::cmp::Reverse((memory.updated_at, memory.id)));
        Ok(found.into_iter().take(limit).cloned().collect())
    }

    /// Rewrites the log with only the current memories. This erases the text of forgotten and updated ones from it.
    pub fn compact(&mut self) -> Result<()> {
        let _lock = self.begin_write()?;
        if !self.state.damaged.is_empty() {
            return Err(Error::Damaged(self.state.damaged.clone()));
        }
        let mut bytes = line(&Record::Header {
            version: VERSION,
            next_id: self.state.next_id,
        });
        for memory in self.state.memories.values().cloned() {
            let updated_at = (memory.updated_at != memory.created_at).then_some(memory.updated_at);
            let Memory {
                id,
                text,
                tags,
                project,
                created_at: at,
                ..
            } = memory;
            bytes.extend(line(&Record::Add {
                id,
                at,
                updated_at,
                text,
                tags,
                project,
            }));
        }
        let new = self.directory.join("memories.jsonl.new");
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&new)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&new, self.path())?;
        File::open(&self.directory)?.sync_all()?;
        self.catch_up()
    }

    fn known(&self, id: u64) -> Result<()> {
        if self.state.memories.contains_key(&id) {
            Ok(())
        } else {
            Err(Error::NotFound(id))
        }
    }

    fn begin_read(&mut self) -> Result<()> {
        let _lock = lock(&self.directory)?;
        self.catch_up()
    }

    /// Takes the lock, reads what is new, and leaves the log with a header and ending in a newline.
    fn begin_write(&mut self) -> Result<File> {
        let lock = lock(&self.directory)?;
        self.catch_up()?;
        let tail = self.unread()?;
        if !tail.is_empty() {
            // Whoever wrote this never got to say that it was saved. Keep it if it is whole, or else set it aside.
            if serde_json::from_slice::<Record>(&tail).is_ok() {
                self.log.write_all(b"\n")?;
            } else {
                let path = self.directory.join("damaged.log");
                let mut aside = OpenOptions::new()
                    .append(true)
                    .create(true)
                    .mode(0o600)
                    .open(path)?;
                aside.write_all(&tail)?;
                aside.write_all(b"\n")?;
                aside.sync_all()?;
                self.log.set_len(self.state.read)?;
            }
            self.log.sync_data()?;
            self.catch_up()?;
        }
        if self.state.read == 0 {
            self.append(Record::Header {
                version: VERSION,
                next_id: 1,
            })?;
            // The log itself may be new too.
            File::open(&self.directory)?.sync_all()?;
        }
        Ok(lock)
    }

    /// Reads the lines that were added since the last call. The caller holds the lock.
    fn catch_up(&mut self) -> Result<()> {
        let (old, current) = (self.log.metadata()?, fs::metadata(self.path()));
        let replaced = match &current {
            Ok(current) => (current.dev(), current.ino()) != (old.dev(), old.ino()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => true,
            Err(_) => return Err(current.unwrap_err().into()),
        };
        if replaced {
            self.log = open_log(&self.directory)?;
        }
        if replaced || self.log.metadata()?.len() < self.state.read {
            self.state = State::new();
        }
        let new = self.unread()?;
        let whole = new
            .iter()
            .rposition(|&byte| byte == b'\n')
            .map_or(0, |last| last + 1);
        let result = self.state.read_lines(&new[..whole]);
        if result.is_err() {
            // Start over next time, instead of going on after the line that we refused.
            self.state = State::new();
        }
        result
    }

    fn unread(&mut self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.log.seek(SeekFrom::Start(self.state.read))?;
        self.log.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    /// The caller holds the lock, and has caught up.
    fn append(&mut self, record: Record) -> Result<()> {
        let bytes = line(&record);
        if let Err(error) = self
            .log
            .write_all(&bytes)
            .and_then(|()| self.log.sync_data())
        {
            // Don't leave a memory behind that we say wasn't saved. If this fails too, the next write cleans up.
            let _ = self.log.set_len(self.state.read);
            return Err(error.into());
        }
        self.state.read_lines(&bytes)
    }
}

/// The lock is held until the file is dropped. It is apart from the log, since `compact` replaces that.
fn lock(directory: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(directory.join("lock"))?;
    file.lock()?;
    Ok(file)
}

fn open_log(directory: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .mode(0o600)
        .open(directory.join(LOG))?)
}

fn line(record: &Record) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(record).expect("a record has only strings and numbers");
    bytes.push(b'\n');
    bytes
}

fn checked(text: &str) -> Result<&str> {
    let text = text.trim();
    match text.len() {
        0 => Err(Error::Empty),
        bytes if bytes > MAX_TEXT_BYTES => Err(Error::TooLong(bytes)),
        _ => Ok(text),
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}
