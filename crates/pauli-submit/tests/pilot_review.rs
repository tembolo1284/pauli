use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_coinbase::authenticated::OrderPreview;
use pauli_submit::account_lock::PortfolioLease;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::guard::claim_once;
use pauli_submit::pilot::PilotReview;
use pauli_submit::plan::{PlanDraft, PlanMode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let number = NEXT_ID.fetch_add(1, Ordering::Relaxed);

            let path = std::env::temp_dir().join(format!(
                "pauli-pilot-review-{}-{number}",
                std::process::id(),
            ));

            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }
                Err(error) => panic!("cannot create test directory: {error}"),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture() -> Value {
    serde_json::from_str(include_str!("../fixtures/pilot-preview-record.json")).unwrap()
}

fn write_evidence(directory: &Path, record: &Value) -> PathBuf {
    let path = directory.join("preview.json");

    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(record).unwrap()),);

    fs::write(
        &path,
        serde_json::to_vec(&json!({
            "version": 1,
            "sha256": digest,
            "record": record,
        }))
        .unwrap(),
    )
    .unwrap();

    path
}

fn review(directory: &Path) -> PilotReview {
    let path = write_evidence(directory, &fixture());

    PilotReview::load(path, "BTC-USD", "2.02", 2_000).unwrap()
}

fn preview() -> OrderPreview {
    serde_json::from_value(fixture()["preview"].clone()).unwrap()
}

#[test]
fn review_is_always_offline_only() {
    let scratch = Scratch::new();

    let reviewed = review(&scratch.0);

    assert_eq!(reviewed.plan().mode(), PlanMode::OfflineOnly,);

    assert_eq!(reviewed.plan().client_order_id(), "fictional-pilot-order-1",);

    assert!(reviewed.validate(2_100).is_ok());
}

#[test]
fn rounded_reserve_matches_exact_budget() {
    let scratch = Scratch::new();

    let reviewed = review(&scratch.0);
    let cost = reviewed.retained_cost();

    assert_eq!(cost.budget_cents, 202);
    assert_eq!(cost.limit_notional, "1.9998");
    assert_eq!(cost.rounded_notional_cents, 200);
    assert_eq!(cost.reserved_cents, 202);

    assert_eq!(cost.preview_total, "2.0197");
    assert_eq!(cost.preview_commission, "0.0199");
}

#[test]
fn insufficient_budget_is_rejected() {
    let scratch = Scratch::new();

    let path = write_evidence(&scratch.0, &fixture());

    let error = PilotReview::load(path, "BTC-USD", "2.01", 2_000).unwrap_err();

    assert!(error.to_string().contains("reserve exceeds"), "{error}",);
}

#[test]
fn unsupported_product_is_rejected() {
    let scratch = Scratch::new();

    let path = write_evidence(&scratch.0, &fixture());

    assert!(PilotReview::load(&path, "SOL-USD", "2.02", 2_000,).is_err());

    assert!(PilotReview::load(&path, "ETH-USD", "2.02", 2_000,).is_err());
}

#[test]
fn malformed_or_excessive_budgets_are_rejected() {
    let scratch = Scratch::new();

    let path = write_evidence(&scratch.0, &fixture());

    for budget in ["", "0", "-1", "25.01", "2.001", "1e1", "NaN"] {
        assert!(
            PilotReview::load(&path, "BTC-USD", budget, 2_000,).is_err(),
            "unexpectedly accepted budget: {budget}",
        );
    }
}

#[test]
fn insufficient_available_balance_is_rejected() {
    let scratch = Scratch::new();
    let reviewed = review(&scratch.0);
    let cost = reviewed.retained_cost();

    assert!(cost.check_available("2.02").is_ok());
    assert!(cost.check_available("25").is_ok());

    assert!(cost.check_available("2.0199").is_err());
    assert!(cost.check_available("0").is_err());
    assert!(cost.check_available("unknown").is_err());
}

#[test]
fn fresh_preview_cannot_increase_cash_requirement() {
    let scratch = Scratch::new();
    let reviewed = review(&scratch.0);

    let mut current = preview();

    current.order_total = Some("2.03".to_owned());

    assert!(reviewed.check_preview(&current).is_err());

    current = preview();

    current.commission_total = Some("0.02".to_owned());

    assert!(reviewed.check_preview(&current).is_err());
}

#[test]
fn missing_preview_fields_are_rejected() {
    let scratch = Scratch::new();
    let reviewed = review(&scratch.0);

    let mut current = preview();

    current.order_total = None;

    assert!(reviewed.check_preview(&current).is_err());

    current = preview();

    current.commission_total = None;

    assert!(reviewed.check_preview(&current).is_err());

    current = preview();

    current.preview_id = None;

    assert!(reviewed.check_preview(&current).is_err());
}

#[test]
fn venue_warnings_block_review() {
    let scratch = Scratch::new();
    let reviewed = review(&scratch.0);

    let mut current = preview();

    current.warning.push("fictional-warning".to_owned());

    assert!(reviewed.check_preview(&current).is_err());
}

#[test]
fn expired_review_is_rejected() {
    let scratch = Scratch::new();
    let reviewed = review(&scratch.0);

    assert!(reviewed.validate(reviewed.plan().expires_at_ms()).is_err());
}

#[test]
fn clear_portfolio_admission_does_not_create_claim() {
    let scratch = Scratch::new();

    let reviewed = review(&scratch.0);

    let claims = scratch.0.join("claims");
    let locks = scratch.0.join("locks");

    fs::create_dir(&claims).unwrap();
    fs::create_dir(&locks).unwrap();

    let lease = PortfolioLease::acquire(&locks, reviewed.plan().portfolio_id()).unwrap();

    reviewed
        .check_local_admission(&claims, &lease, 2_100)
        .unwrap();

    assert_eq!(fs::read_dir(&claims).unwrap().count(), 0,);
}

#[test]
fn existing_claim_blocks_rehearsal() {
    let scratch = Scratch::new();

    let reviewed = review(&scratch.0);

    let claims = scratch.0.join("claims");
    let locks = scratch.0.join("locks");

    fs::create_dir(&claims).unwrap();
    fs::create_dir(&locks).unwrap();

    let lease = PortfolioLease::acquire(&locks, reviewed.plan().portfolio_id()).unwrap();

    let draft = PlanDraft::from_preview_evidence(
        scratch.0.join("preview.json"),
        PlanMode::SupervisedLive,
        2_000,
        60_000,
        30_000,
    )
    .unwrap();

    let confirmation = draft.confirmation_text();

    let approved =
        ApprovedPlan::approve(draft, "synthetic-test-operator", &confirmation, 2_100).unwrap();

    let permit = claim_once(&claims, approved, 2_200).unwrap();

    drop(permit);

    let error = reviewed
        .check_local_admission(&claims, &lease, 2_300)
        .unwrap_err();

    assert!(
        error.to_string().contains("already been claimed"),
        "{error}",
    );

    assert_eq!(fs::read_dir(&claims).unwrap().count(), 1,);
}

#[test]
fn wrong_portfolio_lease_blocks_rehearsal() {
    let scratch = Scratch::new();

    let reviewed = review(&scratch.0);

    let claims = scratch.0.join("claims");
    let locks = scratch.0.join("locks");

    fs::create_dir(&claims).unwrap();
    fs::create_dir(&locks).unwrap();

    let lease = PortfolioLease::acquire(&locks, "different-fictional-portfolio").unwrap();

    assert!(
        reviewed
            .check_local_admission(&claims, &lease, 2_100,)
            .is_err()
    );
}
