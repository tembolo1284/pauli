mod cancel_common;
mod common;

use std::thread;
use std::time::Duration;

use cancel_common::{CancelFixture, VENUE_ID, fill};

use pauli_planck::{CancelPlan, PlanckError};

use planck_wire::VenueMessage;

#[test]
fn accepted_order_can_prepare_cancel_plan() {
    let fixture = CancelFixture::working(0);

    let plan = fixture.plan();

    assert_eq!(plan.wire_client_id(), fixture.id);
    assert_eq!(plan.venue_order_id(), VENUE_ID);
    assert_eq!(plan.observed_open_lots(), 10);
    assert_eq!(plan.report_boundary(), 2);
    assert_eq!(plan.digest().len(), 64);

    let confirmation = plan.confirmation();

    let approved = plan.approve(&confirmation).unwrap();

    assert_eq!(approved.venue_order_id(), VENUE_ID);
    assert!(fixture.cancels.is_empty());
}

#[test]
fn partial_fill_binds_exact_observed_remainder() {
    let fixture = CancelFixture::working(4);

    let plan = fixture.plan();

    assert_eq!(plan.observed_open_lots(), 6);
    assert_eq!(plan.report_boundary(), 3);
}

#[test]
fn incorrect_confirmation_is_rejected() {
    let fixture = CancelFixture::working(0);

    let plan = fixture.plan();

    assert!(matches!(
        plan.approve("APPROVE PAPER CANCEL WRONG"),
        Err(PlanckError::ApprovalMismatch)
    ));

    assert!(fixture.cancels.is_empty());
}

#[test]
fn expired_cancellation_plan_is_rejected() {
    let fixture = CancelFixture::working(0);

    let plan = CancelPlan::prepare(
        &fixture.base.claims,
        &fixture.base.registry,
        &fixture.base.reports,
        fixture.id,
        10,
    )
    .unwrap();

    let confirmation = plan.confirmation();

    thread::sleep(Duration::from_millis(30));

    assert!(matches!(
        plan.approve(&confirmation),
        Err(PlanckError::ApprovalExpired)
    ));
}

#[test]
fn registration_without_submission_cannot_be_cancelled() {
    let fixture = CancelFixture::new();

    assert!(
        CancelPlan::prepare(
            &fixture.base.claims,
            &fixture.base.registry,
            &fixture.base.reports,
            fixture.id,
            30_000,
        )
        .is_err()
    );
}

#[test]
fn accepting_report_without_submission_claim_is_rejected() {
    let mut fixture = CancelFixture::new();

    fixture
        .base
        .record(VenueMessage::OrderAccepted(common::accepted(
            fixture.id, VENUE_ID,
        )));

    assert!(
        CancelPlan::prepare(
            &fixture.base.claims,
            &fixture.base.registry,
            &fixture.base.reports,
            fixture.id,
            30_000,
        )
        .is_err()
    );
}

#[test]
fn fully_filled_order_cannot_be_cancelled() {
    let mut fixture = CancelFixture::working(0);

    fixture.base.record(VenueMessage::Executed(fill(99, 10, 0)));

    assert!(
        CancelPlan::prepare(
            &fixture.base.claims,
            &fixture.base.registry,
            &fixture.base.reports,
            fixture.id,
            30_000,
        )
        .is_err()
    );
}

#[test]
fn invalid_plan_lifetimes_are_rejected() {
    let fixture = CancelFixture::working(0);

    for lifetime in [0, 30_001] {
        assert!(
            CancelPlan::prepare(
                &fixture.base.claims,
                &fixture.base.registry,
                &fixture.base.reports,
                fixture.id,
                lifetime,
            )
            .is_err()
        );
    }
}

#[test]
fn unknown_client_order_cannot_be_cancelled() {
    let fixture = CancelFixture::working(0);

    assert!(
        CancelPlan::prepare(
            &fixture.base.claims,
            &fixture.base.registry,
            &fixture.base.reports,
            999,
            30_000,
        )
        .is_err()
    );
}
