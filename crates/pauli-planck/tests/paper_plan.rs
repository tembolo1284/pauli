mod common;

use std::num::{NonZeroU16, NonZeroU64};
use std::thread;
use std::time::Duration;

use common::{Fixture, TestDirectory};

use pauli_core::venue::{
    ExecutionEnvironment, ExecutionScope, VenueId,
};

use pauli_planck::{
    ClientIds, OrderRegistry, PaperPlan, PlanckError,
    ReportCheckpoint, ReportJournal,
};

use planck_wire::VenueMessage;

#[test]
fn exact_confirmation_produces_approval() {
    let mut fixture = Fixture::new();

    let id = fixture.register("paper-001");

    let plan = fixture.plan(id);

    assert_eq!(plan.wire_client_id(), id);
    assert_eq!(plan.report_boundary(), 1);
    assert_eq!(plan.digest().len(), 64);

    let digest = plan.digest().to_owned();
    let confirmation = plan.confirmation();

    let approved =
        plan.approve(&confirmation).unwrap();

    assert_eq!(approved.wire_client_id(), id);
    assert_eq!(approved.digest(), digest);
}

#[test]
fn incorrect_confirmation_is_rejected() {
    let mut fixture = Fixture::new();

    let id = fixture.register("paper-001");

    let plan = fixture.plan(id);

    assert!(matches!(
        plan.approve("APPROVE PAPER ORDER INCORRECT"),
        Err(PlanckError::ApprovalMismatch)
    ));

    assert!(fixture.claims.is_empty());
}

#[test]
fn approval_does_not_create_send_claim() {
    let mut fixture = Fixture::new();

    let id = fixture.register("paper-001");

    let approval = fixture.approve(id);

    assert_eq!(approval.wire_client_id(), id);

    assert!(fixture.claims.is_empty());
    assert!(fixture.reports.reports().is_empty());
}

#[test]
fn zero_and_excessive_lifetimes_are_rejected() {
    let mut fixture = Fixture::new();

    let id = fixture.register("paper-001");

    for lifetime in [0, 30_001] {
        assert!(
            PaperPlan::prepare(
                &fixture.registry,
                &fixture.reports,
                id,
                lifetime,
            )
            .is_err()
        );
    }
}

#[test]
fn expired_plan_cannot_be_approved() {
    let mut fixture = Fixture::new();

    let id = fixture.register("paper-001");

    let plan = PaperPlan::prepare(
        &fixture.registry,
        &fixture.reports,
        id,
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
fn unregistered_order_cannot_be_planned() {
    let fixture = Fixture::new();

    assert!(
        PaperPlan::prepare(
            &fixture.registry,
            &fixture.reports,
            999,
            30_000,
        )
        .is_err()
    );
}

#[test]
fn observed_order_cannot_receive_new_plan() {
    let mut fixture = Fixture::new();

    let id = fixture.register("paper-001");

    fixture.record(
        VenueMessage::OrderAccepted(
            common::accepted(id, 55),
        ),
    );

    assert!(
        PaperPlan::prepare(
            &fixture.registry,
            &fixture.reports,
            id,
            30_000,
        )
        .is_err()
    );
}

#[test]
fn different_orders_have_different_digests() {
    let mut fixture = Fixture::new();

    let first = fixture.register("paper-001");
    let second = fixture.register("paper-002");

    let first_plan = fixture.plan(first);
    let second_plan = fixture.plan(second);

    assert_ne!(
        first_plan.digest(),
        second_plan.digest()
    );

    assert!(matches!(
        second_plan.approve(
            &first_plan.confirmation(),
        ),
        Err(PlanckError::ApprovalMismatch)
    ));
}

#[test]
fn offline_simulation_cannot_prepare_paper_plan() {
    let directory = TestDirectory::new();

    let scope = ExecutionScope::new(
        VenueId::Planck,
        ExecutionEnvironment::OfflineSimulation,
        "simulation",
        "account",
        "portfolio",
    )
    .unwrap();

    let client_id = NonZeroU16::new(7).unwrap();

    let ids = ClientIds::create(
        &directory.join("ids.journal"),
        scope.clone(),
        client_id,
    )
    .unwrap();

    let checkpoint = ReportCheckpoint::new(
        scope,
        client_id,
        NonZeroU64::MIN,
        NonZeroU64::MIN,
    )
    .unwrap();

    let reports = ReportJournal::create(
        &directory.join("reports.journal"),
        &ids,
        &checkpoint,
    )
    .unwrap();

    let registry = OrderRegistry::create(
        &directory.join("orders.journal"),
        &ids,
        &reports,
    )
    .unwrap();

    assert!(matches!(
        PaperPlan::prepare(
            &registry,
            &reports,
            1,
            30_000,
        ),
        Err(PlanckError::InvalidScope)
    ));
}
