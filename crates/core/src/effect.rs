//! Whether speaking up does any good: how often the same went on after a hint, and how often after one that was
//! kept from the agent.

use rusqlite::{OptionalExtension, params};

use crate::error::Result;
use crate::reflex::{Past, Rule, read_past};
use crate::store::Store;

/// So many steps after a hint tell what came of it.
pub const STEPS_AFTER: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effect {
    pub rule: Rule,
    /// Those that the agent got to hear.
    pub told: Count,
    /// Those that were kept back to compare.
    pub held: Count,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Count {
    pub all: usize,
    /// Those with a step after them.
    pub followed: usize,
    /// Those of them after which the same went on.
    pub went_on: usize,
}

impl Count {
    fn add(&mut self, hint: &Row, own: Option<&Past>, next: &[Past]) {
        self.all += 1;
        if !next.is_empty() {
            self.followed += 1;
            self.went_on += usize::from(goes_on(hint, own, next));
        }
    }
}

struct Row {
    event: u64,
    run: i64,
    rule: Rule,
    is_held: bool,
    step: i64,
    keys: String,
}

fn goes_on(hint: &Row, own: Option<&Past>, next: &[Past]) -> bool {
    let is_same = |after: &Past| after.step == hint.step;
    let failed = |after: &Past| is_same(after) && after.ok == Some(false);
    match hint.rule {
        Rule::SameStep => next.iter().any(failed),
        // It was told before the step, so the first one may be the step itself.
        Rule::NeverWorked => next[usize::from(is_same(&next[0]))..].iter().any(failed),
        Rule::SameResult => next
            .iter()
            .any(|after| is_same(after) && own.is_some_and(|own| own.result == after.result)),
        Rule::SameError => next
            .iter()
            .flat_map(|after| &after.errors)
            .any(|error| hint.keys.split(' ').any(|key| key == hint.rule.key(error))),
        Rule::NoProgress => !next.iter().any(|after| after.changed),
        // The step was stopped, and the agent did nothing else before it tried again.
        Rule::Constraint => is_same(&next[0]),
        // Nobody counts what this one is about, but it is meant to save the agent from trouble.
        Rule::Watcher => next.iter().any(|after| after.ok == Some(false)),
    }
}

impl Store {
    /// What came of the hints so far, in all projects. Rules that never spoke up are left out.
    pub fn effects(&mut self) -> Result<Vec<Effect>> {
        self.read(|db| {
            let mut statement =
                db.prepare("SELECT event, run, rule, held, step, keys FROM hint ORDER BY event")?;
            let rows = statement.query_map([], |row| {
                let Ok(rule) = row.get::<_, String>(2)?.parse() else {
                    return Ok(None); // A rule of a later version.
                };
                Ok(Some(Row {
                    event: row.get(0)?,
                    run: row.get(1)?,
                    rule,
                    is_held: row.get(3)?,
                    step: row.get(4)?,
                    keys: row.get(5)?,
                }))
            })?;
            let mut effects = Rule::ALL.map(|rule| Effect {
                rule,
                told: Count::default(),
                held: Count::default(),
            });
            let columns = "event, kind, step, ok, result, size, errors, waits, changed";
            let mut own =
                db.prepare(&format!("SELECT {columns} FROM timeline WHERE event = ?1"))?;
            let mut next = db.prepare(&format!(
                "SELECT {columns} FROM timeline WHERE run = ?1 AND event > ?2 AND kind = 0
                 ORDER BY event LIMIT ?3"
            ))?;
            for row in rows {
                let Some(hint) = row? else { continue };
                let own = own.query_row([hint.event], read_past).optional()?;
                let next = next
                    .query_map(params![hint.run, hint.event, STEPS_AFTER], read_past)?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                let effect = effects.iter_mut().find(|effect| effect.rule == hint.rule);
                let effect = effect.expect("every rule is there");
                let count = if hint.is_held {
                    &mut effect.held
                } else {
                    &mut effect.told
                };
                count.add(&hint, own.as_ref(), &next);
            }
            Ok(effects
                .into_iter()
                .filter(|effect| effect.told.all + effect.held.all > 0)
                .collect())
        })
    }
}
