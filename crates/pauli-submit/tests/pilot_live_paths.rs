#![cfg(feature = "live-trading")]

#[allow(dead_code)]
#[path = "support/pilot_budget.rs"]
mod support;

use pauli_submit::live::execute_budgeted_live_once_reporting;
use pauli_submit::live::paths::{checked_paths, pilot_paths};
use pauli_submit::now_millis;
use pauli_submit::plan::PlanMode;
use std::fs;

use support::{Scratch, approve, draft, fresh_fixture};

#[test]
fn independent_directories_are_canonical_but_do_not_redirect_the_cli() {
    let s = Scratch::new();

    s.create_state_directories();

    let (c, l) = checked_paths(&s.claims(), &s.locks()).unwrap();

    assert_eq!(c, fs::canonicalize(s.claims()).unwrap(),);

    assert_eq!(l, fs::canonicalize(s.locks()).unwrap(),);

    assert!(pilot_paths(&c, &l).is_err());

    assert!(checked_paths(&c, &c).is_err());

    assert!(checked_paths(&c, &s.0).is_err());

    assert!(checked_paths(&s.0, &l).is_err());

    assert!(checked_paths(&c.join("../claims"), &l).is_err(),);
}

#[test]
fn missing_or_regular_state_is_never_created_or_replaced() {
    let s = Scratch::new();

    fs::create_dir(s.locks()).unwrap();

    assert!(checked_paths(&s.claims(), &s.locks()).is_err(),);

    assert!(!s.claims().exists());

    fs::write(s.claims(), b"keep").unwrap();

    assert!(checked_paths(&s.claims(), &s.locks()).is_err(),);

    assert_eq!(fs::read(s.claims()).unwrap(), b"keep",);
}

#[cfg(unix)]
#[test]
fn rejects_leaf_and_parent_symlinks() {
    use std::os::unix::fs::symlink;

    let s = Scratch::new();

    s.create_state_directories();

    let alias = s.0.join("alias");

    symlink(&s.0, &alias).unwrap();

    assert!(checked_paths(&alias.join("claims"), &s.locks(),).is_err(),);

    let link = s.0.join("link");

    symlink(s.locks(), &link).unwrap();

    assert!(checked_paths(&s.claims(), &link).is_err(),);
}

#[test]
fn same_directory_stops_before_lock_credentials_and_claim() {
    let s = Scratch::new();

    s.create_state_directories();

    let now = now_millis().unwrap();

    let plan = draft(&s, PlanMode::SupervisedLive, now, &fresh_fixture(now));

    let error = execute_budgeted_live_once_reporting(
        approve(plan, "2.02", now),
        s.0.join("missing.env"),
        s.claims(),
        s.claims(),
        |_| panic!("unexpected claim"),
    )
    .unwrap_err();

    assert!(error.to_string().contains("distinct"));

    assert_eq!(fs::read_dir(s.claims()).unwrap().count(), 0,);
}
