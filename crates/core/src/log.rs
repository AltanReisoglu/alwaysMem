//! The log: files with one JSON envelope on each line, in the order in which things happened.
//!
//! - An event is one appended line, which is synced before the call returns.
//! - A line counts once it ends in a newline, so a crash in the middle of a write loses only that write.
//! - Nothing in it is ever changed. When a file gets long, the next one begins.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::content::{folder, random, sync_folder};
use crate::error::{Error, Result};
use crate::event::Envelope;

pub(crate) const FORMAT: u32 = 2;
const SEGMENT_BYTES: u64 = 64 * 1024 * 1024;

/// The first line of the first file.
#[derive(Serialize, Deserialize)]
struct Header {
    format: u32,
    /// Tells this log from every other one, so that a view knows which it belongs to.
    log: String,
}

/// Up to where somebody has read. It is always after a newline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Position {
    pub segment: u32,
    pub offset: u64,
}

impl Position {
    pub const START: Position = Position {
        segment: 1,
        offset: 0,
    };
}

pub(crate) enum Line {
    Event(Box<Envelope>),
    Header,
    /// It can't be read. It is skipped, and stays in the file.
    Damaged,
}

pub(crate) struct Log {
    directory: PathBuf,
    segment_bytes: u64,
}

impl Log {
    pub fn open(directory: PathBuf) -> io::Result<Log> {
        folder(&directory)?;
        Ok(Log {
            directory,
            segment_bytes: SEGMENT_BYTES,
        })
    }

    #[cfg(test)]
    fn with_segments_of(mut self, bytes: u64) -> Log {
        self.segment_bytes = bytes;
        self
    }

    pub fn segment(&self, number: u32) -> PathBuf {
        self.directory.join(format!("{number:06}.jsonl"))
    }

    /// Which log this is, or `None` if nothing was written yet.
    pub fn name(&self) -> Result<Option<String>> {
        let mut line = Vec::new();
        match File::open(self.segment(1)) {
            Ok(file) => BufReader::new(file).read_until(b'\n', &mut line)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if line.last() != Some(&b'\n') {
            return Ok(None);
        }
        let header: Header = serde_json::from_slice(&line).map_err(|_| {
            Error::Invalid(format!(
                "{} doesn't begin like a log of alwaysmem",
                self.segment(1).display()
            ))
        })?;
        if header.format != FORMAT {
            return Err(Error::Format(header.format));
        }
        Ok(Some(header.log))
    }

    /// The last file from this one on, and how long it is.
    pub fn end(&self, from: u32) -> (u32, u64) {
        let length = |number| fs::metadata(self.segment(number)).map(|file| file.len());
        let mut end = (from, length(from).unwrap_or(0));
        while let Ok(length) = length(end.0 + 1) {
            end = (end.0 + 1, length);
        }
        end
    }

    /// Whether the log goes at least this far.
    pub fn reaches(&self, position: Position) -> bool {
        fs::metadata(self.segment(position.segment)).map_or(position == Position::START, |file| {
            file.len() >= position.offset
        })
    }

    /// Hands over each whole line after `from`, with the position after it.
    pub fn read(
        &self,
        from: Position,
        mut each: impl FnMut(Line, Position) -> Result<()>,
    ) -> Result<()> {
        let mut position = from;
        let mut line = Vec::new();
        loop {
            let mut file = match File::open(self.segment(position.segment)) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(error.into()),
            };
            file.seek(SeekFrom::Start(position.offset))?;
            let mut file = BufReader::new(file);
            loop {
                line.clear();
                let bytes = file.read_until(b'\n', &mut line)?;
                if line.last() != Some(&b'\n') {
                    break;
                }
                let is_first = position == Position::START;
                position.offset += bytes as u64;
                let read = if is_first {
                    Line::Header // `name` has checked it.
                } else {
                    serde_json::from_slice(&line).map_or(Line::Damaged, Line::Event)
                };
                each(read, position)?;
            }
            position = Position {
                segment: position.segment + 1,
                offset: 0,
            };
        }
    }

    /// Where the line after `end` goes.
    fn next(&self, end: Position) -> Position {
        if end.offset < self.segment_bytes {
            return end;
        }
        Position {
            segment: end.segment + 1,
            offset: 0,
        }
    }

    /// Prepares for `append`. `end` is after the last whole line. The caller holds the lock.
    pub fn repair(&self, end: Position) -> Result<()> {
        let end = self.next(end);
        let path = self.segment(end.segment);
        if !path.exists() {
            if end != Position::START {
                return Ok(()); // `append` makes the file.
            }
            return self.begin();
        }
        let mut file = OpenOptions::new().read(true).append(true).open(&path)?;
        let mut tail = Vec::new();
        file.seek(SeekFrom::Start(end.offset))?;
        file.read_to_end(&mut tail)?;
        if tail.is_empty() {
            return if end == Position::START {
                self.begin()
            } else {
                Ok(())
            };
        }
        // Whoever wrote this never got to say that it was saved. Keep it if it is whole, or else set it aside.
        if end != Position::START && serde_json::from_slice::<Envelope>(&tail).is_ok() {
            file.write_all(b"\n")?;
        } else {
            let mut aside = OpenOptions::new()
                .append(true)
                .create(true)
                .mode(0o600)
                .open(self.directory.join("damaged.log"))?;
            aside.write_all(&tail)?;
            aside.write_all(b"\n")?;
            aside.sync_all()?;
            file.set_len(end.offset)?;
        }
        file.sync_data()?;
        if end == Position::START {
            self.begin()?;
        }
        Ok(())
    }

    /// Writes one line after `end`. The caller holds the lock, and has called `repair`.
    pub fn append(&self, end: Position, envelope: &Envelope) -> Result<()> {
        let mut bytes = serde_json::to_vec(envelope).expect("an envelope is strings and numbers");
        bytes.push(b'\n');
        self.write(self.next(end), &bytes)
    }

    fn begin(&self) -> Result<()> {
        let header = Header {
            format: FORMAT,
            log: random()?,
        };
        let mut bytes = serde_json::to_vec(&header).expect("a header is a string and a number");
        bytes.push(b'\n');
        self.write(Position::START, &bytes)
    }

    fn write(&self, end: Position, bytes: &[u8]) -> Result<()> {
        let mut file = OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(self.segment(end.segment))?;
        if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_data()) {
            // Don't leave an event behind that we say wasn't saved. If this fails too, `repair` cleans up.
            let _ = file.set_len(end.offset);
            return Err(error.into());
        }
        if end.offset == 0 {
            sync_folder(&self.directory)?;
        }
        Ok(())
    }
}

/// The lock is held until the file is dropped.
pub(crate) fn lock(directory: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(directory.join("lock"))?;
    file.lock()?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Author, Kind};

    #[test]
    fn goes_on_in_the_next_file() {
        let folder = tempfile::tempdir().unwrap();
        let log = Log::open(folder.path().join("events"))
            .unwrap()
            .with_segments_of(300);
        assert_eq!(log.name().unwrap(), None);
        let mut end = Position::START;
        for id in 1..=20 {
            log.repair(end).unwrap();
            log.read(end, |_, after| {
                end = after;
                Ok(())
            })
            .unwrap();
            let envelope = Envelope {
                id,
                at: id,
                kind: Kind::Wake,
                by: Author::Code,
                subject: None,
                ok: None,
                links: vec![],
                shown: vec![],
                held: vec![],
                erased: vec![],
                hint: None,
                look: None,
                version: "s-1".into(),
                private: false,
                content: None,
            };
            log.append(end, &envelope).unwrap();
            log.read(end, |_, after| {
                end = after;
                Ok(())
            })
            .unwrap();
        }
        assert!(end.segment > 2);
        let mut ids = Vec::new();
        log.read(Position::START, |line, _| {
            if let Line::Event(envelope) = line {
                ids.push(envelope.id);
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(ids, (1..=20).collect::<Vec<_>>());
        assert!(log.name().unwrap().is_some() && log.reaches(end));
    }
}
