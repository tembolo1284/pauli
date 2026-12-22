#![cfg(feature = "live-trading")]

#[allow(dead_code)]
#[path = "support/pilot_budget.rs"]
mod support;

use pauli_coinbase::book::TopOfBook;
use pauli_coinbase::parse_increment;
use pauli_core::instrument::InstrumentSpec;
use pauli_core::{InstrumentId, Quantity};

use pauli_submit::account_lock::PortfolioLease;
use pauli_submit::admission::inspect_portfolio;
use pauli_submit::guard::claim_once;
use pauli_submit::inspection::{AttemptState, inspect_attempt};
use pauli_submit::pilot::venue::check_pilot_book;
use pauli_submit::plan::{PlanDraft, PlanMode};

use support::{Scratch, approve, draft, fresh_fixture};

const NOW: u64 = 100_000;

fn setup() -> (PlanDraft, InstrumentSpec, TopOfBook) {
    let record = fresh_fixture(NOW);

    let plan = draft(&Scratch::new(), PlanMode::SupervisedLive, NOW, &record);

    let units = plan.historical_instrument().unwrap().unwrap();

    let spec = InstrumentSpec::new(
        InstrumentId::new(units.instrument_id).unwrap(),
        units.product_id,
        parse_increment(&units.base_increment).unwrap(),
        parse_increment(&units.price_increment).unwrap(),
        Quantity::new(units.minimum_lots).unwrap(),
    )
    .unwrap();

    (
        plan,
        spec,
        serde_json::from_value(record["book"].clone()).unwrap(),
    )
}

#[test]
fn spread_and_latency_boundaries_are_inclusive() {
    let (plan, spec, mut book) = setup();

    book.ask_price = "101.00".into();

    book.requested_at_ms = NOW - 10_000;

    check_pilot_book(&plan, &spec, &book, NOW).unwrap();

    book.ask_price = "101.01".into();

    assert!(check_pilot_book(&plan, &spec, &book, NOW,).is_err(),);

    book.ask_price = "101.00".into();

    book.requested_at_ms -= 1;

    assert!(check_pilot_book(&plan, &spec, &book, NOW,).is_err(),);
}

#[test]
fn rejects_stale_future_and_expired_inputs() {
    let (plan, spec, mut book) = setup();

    check_pilot_book(&plan, &spec, &book, NOW + 5_000).unwrap();

    assert!(check_pilot_book(&plan, &spec, &book, NOW + 5_001,).is_err(),);

    book.venue_time_ms = NOW + 2_001;

    assert!(check_pilot_book(&plan, &spec, &book, NOW,).is_err(),);

    let expiry = plan.expires_at_ms();

    book.venue_time_ms = expiry;

    book.requested_at_ms = expiry;

    book.received_at_ms = expiry;

    assert!(check_pilot_book(&plan, &spec, &book, expiry,).is_err(),);
}

#[test]
fn restart_with_marker_and_missing_outcome_blocks_admission() {
    let (plan, _, _) = setup();

    let s = Scratch::new();

    s.create_state_directories();

    let approved = approve(plan.clone(), "2.02", NOW);

    let permit = claim_once(s.claims(), approved.clone(), NOW).unwrap();

    let path = permit.attempt_path().to_owned();

    drop(permit);

    let marker = serde_json::json!({
        "version": 1,
        "plan_digest": plan.digest(),
        "client_order_id": plan.client_order_id(),
        "started_at_ms": NOW
    });

    std::fs::write(path.with_extension("started.json"), marker.to_string()).unwrap();

    assert_eq!(
        inspect_attempt(&path).unwrap().state,
        AttemptState::SendStartedOutcomeMissing
    );

    let lease = PortfolioLease::acquire(s.locks(), plan.portfolio_id()).unwrap();

    assert!(
        !inspect_portfolio(s.claims(), &lease, PlanMode::SupervisedLive,)
            .unwrap()
            .is_clear()
    );

    assert!(claim_once(s.claims(), approved, NOW + 1,).is_err(),);
}
