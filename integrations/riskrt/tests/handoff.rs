mod support;

use std::fs;

use pauli_coinbase::submission::SubmissionOutcome;

use pauli_riskrt_demo::{HandoffRequest, execute_reserved_once, inspect_handoff};

use pauli_submit::account_lock::PortfolioLease;
use pauli_submit::execution::ExecutionDisposition;
use pauli_submit::guard::claim_once;
use pauli_submit::inspection::AttemptState;
use pauli_submit::plan::PlanMode;
use pauli_submit::transport::TransportMode;

use riskrt_crypto::approval::ApprovalState;

use support::{Fixture, NOW, PORTFOLIO, TestClock, Transport, Validator};

fn request<'a>(fixture: &'a Fixture, lease: &'a PortfolioLease) -> HandoffRequest<'a> {
    HandoffRequest {
        claim_directory: &fixture.claims,
        lease,
        approved: fixture.approved.clone(),
        preview: &fixture.preview,
        risk_approval_id: &fixture.risk_id,
        policy: &fixture.policy,
        snapshot: &fixture.snapshot,
        limits: &fixture.limits,
    }
}

fn simulator(timeout: bool) -> Transport {
    Transport {
        mode: TransportMode::Simulator,
        timeout,
        calls: 0,
    }
}

#[test]
fn acceptance_keeps_reservation_and_claim_across_restart() {
    let fixture = Fixture::new(PlanMode::OfflineOnly, true);

    let lease = PortfolioLease::acquire(&fixture.locks, PORTFOLIO).unwrap();

    let mut reviewer = fixture.reviewer();
    let mut transport = simulator(false);

    let receipt = execute_reserved_once(
        request(&fixture, &lease),
        &mut reviewer,
        &mut transport,
        &mut Validator,
        &mut TestClock(NOW * 1000 + 1200),
    )
    .unwrap();

    assert_eq!(transport.calls, 1);
    assert_eq!(receipt.consumption_sequence, 3);

    assert!(receipt.execution.outcome_record.is_ok());

    assert!(matches!(
        receipt.execution.disposition,
        ExecutionDisposition::Attempted(SubmissionOutcome::Accepted(_))
    ));

    drop((reviewer, lease));

    let reviewer = fixture.reviewer();

    let lease = PortfolioLease::acquire(&fixture.locks, PORTFOLIO).unwrap();

    let view = inspect_handoff(
        &fixture.claims,
        &lease,
        &fixture.approved,
        &fixture.preview,
        &fixture.risk_id,
        &reviewer,
    )
    .unwrap();

    assert_eq!(view.risk_state, ApprovalState::Consumed { at: NOW + 1 });

    assert_eq!(view.attempt_state, Some(AttemptState::AcceptedRecorded));

    assert!(!view.pauli_portfolio_clear);
}

#[test]
fn timeout_never_retries_even_after_restart() {
    let fixture = Fixture::new(PlanMode::OfflineOnly, true);

    let lease = PortfolioLease::acquire(&fixture.locks, PORTFOLIO).unwrap();

    let mut reviewer = fixture.reviewer();
    let mut transport = simulator(true);

    let receipt = execute_reserved_once(
        request(&fixture, &lease),
        &mut reviewer,
        &mut transport,
        &mut Validator,
        &mut TestClock(NOW * 1000 + 1200),
    )
    .unwrap();

    assert!(matches!(
        receipt.execution.disposition,
        ExecutionDisposition::Attempted(SubmissionOutcome::Uncertain(_))
    ));

    assert!(receipt.execution.outcome_record.is_ok());

    drop((reviewer, lease));

    let mut reviewer = fixture.reviewer();

    let lease = PortfolioLease::acquire(&fixture.locks, PORTFOLIO).unwrap();

    let view = inspect_handoff(
        &fixture.claims,
        &lease,
        &fixture.approved,
        &fixture.preview,
        &fixture.risk_id,
        &reviewer,
    )
    .unwrap();

    assert_eq!(view.attempt_state, Some(AttemptState::UncertainRecorded));

    assert!(reviewer.registry().is_busy());

    assert!(
        execute_reserved_once(
            request(&fixture, &lease),
            &mut reviewer,
            &mut transport,
            &mut Validator,
            &mut TestClock(NOW * 1000 + 1400),
        )
        .is_err()
    );

    assert_eq!(transport.calls, 1);
}

#[test]
fn missing_risk_approval_does_not_create_claim() {
    let fixture = Fixture::new(PlanMode::OfflineOnly, false);

    let lease = PortfolioLease::acquire(&fixture.locks, PORTFOLIO).unwrap();

    let mut reviewer = fixture.reviewer();
    let mut transport = simulator(false);

    assert!(
        execute_reserved_once(
            request(&fixture, &lease),
            &mut reviewer,
            &mut transport,
            &mut Validator,
            &mut TestClock(NOW * 1000 + 1200),
        )
        .is_err()
    );

    assert_eq!(transport.calls, 0);

    assert_eq!(fs::read_dir(&fixture.claims).unwrap().count(), 0);
}

#[test]
fn changed_snapshot_blocks_consumption_and_preserves_claim() {
    let mut fixture = Fixture::new(PlanMode::OfflineOnly, true);

    // The snapshot version is unchanged but its contents
    // no longer match the original reservation.
    fixture.snapshot.available_usd_cents += 1;

    let lease = PortfolioLease::acquire(&fixture.locks, PORTFOLIO).unwrap();

    let mut reviewer = fixture.reviewer();
    let mut transport = simulator(false);

    assert!(
        execute_reserved_once(
            request(&fixture, &lease),
            &mut reviewer,
            &mut transport,
            &mut Validator,
            &mut TestClock(NOW * 1000 + 1200),
        )
        .is_err()
    );

    assert_eq!(transport.calls, 0);

    drop((reviewer, lease));

    let mut reviewer = fixture.reviewer();

    let lease = PortfolioLease::acquire(&fixture.locks, PORTFOLIO).unwrap();

    let view = inspect_handoff(
        &fixture.claims,
        &lease,
        &fixture.approved,
        &fixture.preview,
        &fixture.risk_id,
        &reviewer,
    )
    .unwrap();

    assert_eq!(view.risk_state, ApprovalState::Reserved);

    assert_eq!(view.attempt_state, Some(AttemptState::ClaimOnly));

    // Restoring the original snapshot must not authorize
    // a second execution invocation.
    fixture.snapshot.available_usd_cents -= 1;

    assert!(
        execute_reserved_once(
            request(&fixture, &lease),
            &mut reviewer,
            &mut transport,
            &mut Validator,
            &mut TestClock(NOW * 1000 + 1400),
        )
        .is_err()
    );

    assert_eq!(transport.calls, 0);
}

#[test]
fn claim_only_after_crash_is_not_resumable() {
    let fixture = Fixture::new(PlanMode::OfflineOnly, true);

    let lease = PortfolioLease::acquire(&fixture.locks, PORTFOLIO).unwrap();

    // Simulate interruption after claim persistence and
    // before risk approval consumption.
    let permit = claim_once(&fixture.claims, fixture.approved.clone(), NOW * 1000 + 1200).unwrap();

    drop((permit, lease));

    let lease = PortfolioLease::acquire(&fixture.locks, PORTFOLIO).unwrap();

    let mut reviewer = fixture.reviewer();
    let mut transport = simulator(false);

    assert!(
        execute_reserved_once(
            request(&fixture, &lease),
            &mut reviewer,
            &mut transport,
            &mut Validator,
            &mut TestClock(NOW * 1000 + 1400),
        )
        .is_err()
    );

    assert_eq!(transport.calls, 0);

    assert_eq!(
        reviewer.registry().active().unwrap().state(),
        ApprovalState::Reserved
    );
}

#[test]
fn live_modes_are_rejected_without_claim_or_consumption() {
    for (mode, transport_mode) in [
        (PlanMode::SupervisedLive, TransportMode::Simulator),
        (PlanMode::OfflineOnly, TransportMode::Live),
    ] {
        let fixture = Fixture::new(mode, true);

        let lease = PortfolioLease::acquire(&fixture.locks, PORTFOLIO).unwrap();

        let mut reviewer = fixture.reviewer();

        let mut transport = Transport {
            mode: transport_mode,
            ..simulator(false)
        };

        assert!(
            execute_reserved_once(
                request(&fixture, &lease),
                &mut reviewer,
                &mut transport,
                &mut Validator,
                &mut TestClock(NOW * 1000 + 1200),
            )
            .is_err()
        );

        assert_eq!(transport.calls, 0);

        assert_eq!(fs::read_dir(&fixture.claims).unwrap().count(), 0);

        assert_eq!(
            reviewer.registry().active().unwrap().state(),
            ApprovalState::Reserved
        );
    }
}

#[test]
fn expired_plan_cannot_consume_risk_approval() {
    let fixture = Fixture::new(PlanMode::OfflineOnly, true);

    let lease = PortfolioLease::acquire(&fixture.locks, PORTFOLIO).unwrap();

    let mut reviewer = fixture.reviewer();
    let mut transport = simulator(false);

    let expiry = fixture.approved.plan().expires_at_ms();

    assert!(
        execute_reserved_once(
            request(&fixture, &lease),
            &mut reviewer,
            &mut transport,
            &mut Validator,
            &mut TestClock(expiry),
        )
        .is_err()
    );

    assert_eq!(transport.calls, 0);

    assert_eq!(fs::read_dir(&fixture.claims).unwrap().count(), 0);

    assert_eq!(
        reviewer.registry().active().unwrap().state(),
        ApprovalState::Reserved
    );
}

#[test]
fn operator_plan_must_not_outlive_risk_approval() {
    // Two-second risk approval lifetime. The operator
    // plan remains valid for longer.
    let fixture = Fixture::with_ttl(PlanMode::OfflineOnly, true, 2);

    let lease = PortfolioLease::acquire(&fixture.locks, PORTFOLIO).unwrap();

    let mut reviewer = fixture.reviewer();
    let mut transport = simulator(false);

    assert!(
        execute_reserved_once(
            request(&fixture, &lease),
            &mut reviewer,
            &mut transport,
            &mut Validator,
            &mut TestClock(NOW * 1000 + 1200),
        )
        .is_err()
    );

    assert_eq!(transport.calls, 0);

    assert_eq!(fs::read_dir(&fixture.claims).unwrap().count(), 0);
}

#[test]
fn crash_after_consumption_before_send_stays_blocked() {
    let fixture = Fixture::new(PlanMode::OfflineOnly, true);

    let lease = PortfolioLease::acquire(&fixture.locks, PORTFOLIO).unwrap();

    let permit = claim_once(&fixture.claims, fixture.approved.clone(), NOW * 1000 + 1200).unwrap();

    let mut reviewer = fixture.reviewer();

    reviewer
        .prepare_and_consume(
            &fixture.risk_id,
            fixture.preview.intent(),
            &fixture.policy,
            &fixture.snapshot,
            &fixture.limits,
            NOW + 1,
        )
        .unwrap();

    // Simulate interruption before the send-start marker.
    drop((permit, reviewer, lease));

    let lease = PortfolioLease::acquire(&fixture.locks, PORTFOLIO).unwrap();

    let mut reviewer = fixture.reviewer();

    let view = inspect_handoff(
        &fixture.claims,
        &lease,
        &fixture.approved,
        &fixture.preview,
        &fixture.risk_id,
        &reviewer,
    )
    .unwrap();

    assert_eq!(view.risk_state, ApprovalState::Consumed { at: NOW + 1 });

    assert_eq!(view.attempt_state, Some(AttemptState::ClaimOnly));

    assert!(!view.pauli_portfolio_clear);

    let mut transport = simulator(false);

    assert!(
        execute_reserved_once(
            request(&fixture, &lease),
            &mut reviewer,
            &mut transport,
            &mut Validator,
            &mut TestClock(NOW * 1000 + 1400),
        )
        .is_err()
    );

    assert_eq!(transport.calls, 0);
}
