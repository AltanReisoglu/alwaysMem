//! alwaysMem: a memory for agents that stay on.
//!
//! The log is the only source of truth. Everything else is built from it, and can be built again.

mod agent;
pub mod clock;
mod command;
mod compile;
mod content;
mod doubts;
mod effect;
mod erase;
mod error;
mod event;
mod graph;
mod grounds;
mod import;
mod life;
mod log;
mod notes;
mod obligations;
pub mod ontology;
mod open;
mod origin;
mod packet;
mod people;
mod preferences;
pub mod redact;
mod reflex;
mod render;
mod rules;
mod search;
mod speak;
mod store;
mod tasks;
mod trace;
mod view;
mod watch;
mod write;

pub use agent::{Answer, Input, Moment};
pub use compile::Hints;
pub use doubts::ELSEWHERE;
pub use effect::{Count, Effect, STEPS_AFTER};
pub use erase::{ErasePlan, EraseRequest};
pub use error::{Error, Result};
pub use event::{Author, Context, Kind, Ref};
pub use graph::{Ask, Found};
pub use life::{Line, Opened, ROOM as ROOM_OF_A_LIFE};
pub use notes::{Added, MAX_TEXT_BYTES, NewNote, Note, NoteKind, Proposal, Scope};
pub use obligations::{
    Begin, Day, Due, End, Job, JobState, NewObligation, Obligation, ObligationKind, Schedule, told,
};
pub use open::Open;
pub use packet::{DEFAULT_ROOM, describe_task};
pub use people::Listener;
pub use reflex::{Hint, Rule};
pub use rules::Preference;
pub use search::words as folded_words;
pub use store::{MEMORY_VERSION, Store};
pub use tasks::{Attempt, Closed, Item, Outcome, Status, StoredTask, Task, TaskChange};
pub use trace::{Recorded, Step};
pub use watch::{
    Began, Errand, Look, Looked, Plan, Problem, Purse, Question, Reader, Spending, Stage, Strength,
    Why,
};
