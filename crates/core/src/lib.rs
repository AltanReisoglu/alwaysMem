//! Memories in an append-only log, with a search index in RAM.
//!
//! The log is the only source of truth: the index is rebuilt from it on open.

mod search;
mod store;

pub use store::{Added, Error, MAX_TEXT_BYTES, Memory, Result, Scope, Store};
