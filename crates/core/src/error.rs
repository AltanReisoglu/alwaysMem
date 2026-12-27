use std::fmt;
use std::io;

use crate::event::Ref;
use crate::log::FORMAT;
use crate::notes::MAX_TEXT_BYTES;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    View(rusqlite::Error),
    Empty,
    TooLong(usize),
    NotFound(Ref),
    /// The first note is out of date, and the second one took its place.
    Replaced(Ref, Ref),
    /// The log was written by a version of this program that we don't know.
    Format(u32),
    /// The caller asked for something that makes no sense. The text says what would.
    Invalid(String),
}

impl Error {
    pub(crate) fn invalid<T>(text: impl Into<String>) -> Result<T> {
        Err(Error::Invalid(text.into()))
    }

    /// Whether it only says no to what was asked, and all is well otherwise.
    pub(crate) fn is_refusal(&self) -> bool {
        !matches!(self, Error::Io(_) | Error::View(_) | Error::Format(_))
    }

    /// Whether the view is broken, which costs nothing, since the log can build a new one.
    pub(crate) fn is_broken_view(&self) -> bool {
        use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
        match self {
            Error::View(rusqlite::Error::SqliteFailure(error, _)) => {
                matches!(error.code, DatabaseCorrupt | NotADatabase)
            }
            _ => false,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(error) => write!(f, "{error}"),
            Error::View(error) => write!(f, "view.sqlite: {error}"),
            Error::Empty => write!(f, "the text can't be empty"),
            Error::TooLong(bytes) => write!(
                f,
                "a note can have {MAX_TEXT_BYTES} bytes, and this one has {bytes}"
            ),
            Error::NotFound(what) => write!(f, "there is no {what}"),
            Error::Replaced(old, new) => write!(f, "{old} is out of date, use {new}"),
            Error::Format(format) => write!(
                f,
                "the log has format {format}, and this program only knows format {FORMAT}"
            ),
            Error::Invalid(text) => write!(f, "{text}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error::Io(error)
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Error::View(error)
    }
}
