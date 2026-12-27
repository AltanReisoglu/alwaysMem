//! The second agent, with answers that the tests make up.

mod common;

use std::fs;

use alwaysmem_core::{Began, Problem, Purse, Ref, Spending, Why};
use common::{Fixture, HOUR, project};
use serde_json::json;

const PURSE: Purse = Purse {
    money: 1_000,
    looks: 100,
};
const MINUTE: u64 = 60_000;

fn no_login() -> Problem {
    Problem {
        text: "no login".to_owned(),
        is_down: true,
    }
}

fn begin(fixture: &mut Fixture, most: u64) -> Began {
    fixture
        .store
        .begin_look(&project(), Why::Check, "model-a", most, &PURSE)
        .unwrap()
}

fn go(fixture: &mut Fixture, most: u64) -> Ref {
    match begin(fixture, most) {
        Began::Go(began) => began,
        other => panic!("{other:?}"),
    }
}

fn spending(fixture: &mut Fixture) -> Spending {
    let now = fixture.store.spending().unwrap();
    // It has to be the same if all is read from the log again.
    fs::remove_file(fixture.path("view.sqlite")).unwrap();
    fixture.reopen();
    assert_eq!(fixture.store.spending().unwrap(), now);
    now
}

#[test]
fn spends_no_more_than_it_may() {
    let mut fixture = Fixture::new();
    let first = go(&mut fixture, 600);
    // It counts from the start, so a crash can't hide it.
    assert_eq!(spending(&mut fixture).money, 600);
    assert_eq!(begin(&mut fixture, 600), Began::Spent);

    // What it really cost takes the place of what was expected.
    let answer = json!({"sum": 42});
    fixture
        .store
        .end_look(first, Some(150), Ok(&answer))
        .unwrap();
    fixture.store.finish_look(first).unwrap();
    assert_eq!(spending(&mut fixture).money, 150);
    let second = go(&mut fixture, 850);
    // A command that doesn't say what it cost has cost what was expected.
    fixture.store.end_look(second, None, Ok(&answer)).unwrap();
    assert_eq!(spending(&mut fixture).money, 1_000);
    assert_eq!(begin(&mut fixture, 1), Began::Spent);

    fixture.pass(24 * HOUR);
    assert_eq!(spending(&mut fixture), Spending::default());
    go(&mut fixture, 1_000);
}

#[test]
fn counts_looks_for_models_that_cost_nothing() {
    let mut fixture = Fixture::new();
    let purse = Purse { money: 0, looks: 2 };
    let mut begin = || {
        fixture
            .store
            .begin_look(&project(), Why::Check, "local", 0, &purse)
            .unwrap()
    };
    assert!(matches!(begin(), Began::Go(_)));
    assert!(matches!(begin(), Began::Go(_)));
    assert_eq!(begin(), Began::Spent);
}

#[test]
fn rests_longer_after_each_failure() {
    let mut fixture = Fixture::new();
    for minutes in [1, 5, 25, 60, 60] {
        let began = go(&mut fixture, 10);
        fixture
            .store
            .end_look(began, Some(0), Err(&no_login()))
            .unwrap();
        let resting = spending(&mut fixture);
        assert_eq!(resting.problem.as_deref(), Some("no login"));
        let until = fixture.store.now() + minutes * MINUTE;
        assert_eq!(begin(&mut fixture, 10), Began::Resting(until));
        fixture.pass(minutes * MINUTE);
    }
    // One that goes well ends that.
    let began = go(&mut fixture, 10);
    fixture
        .store
        .end_look(began, Some(0), Ok(&json!({})))
        .unwrap();
    let spending = spending(&mut fixture);
    assert_eq!((spending.problem, spending.resting), (None, None));
    go(&mut fixture, 10);
}

#[test]
fn ends_each_look_once() {
    let mut fixture = Fixture::new();
    let began = go(&mut fixture, 10);
    fixture
        .store
        .end_look(began, Some(0), Err(&no_login()))
        .unwrap();
    assert!(
        fixture
            .store
            .end_look(began, Some(0), Ok(&json!({})))
            .is_err()
    );
    assert!(fixture.store.finish_look(began).is_err());
    assert!(fixture.store.finish_look(Ref::Event(999)).is_err());
}
