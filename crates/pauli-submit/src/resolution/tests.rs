use super::*;
use crate::guard::claim_once;
use crate::plan::PlanDraft;

use pauli_coinbase::submission::{SubmissionOutcome, UncertainReason};

use std::sync::atomic::{AtomicU64, Ordering};

const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let path = std::env::temp_dir().join(format!(
                "pauli-resolution-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));

            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("{e}"),
            }
        }
    }

    fn approved(&self, mode: PlanMode) -> ApprovedPlan {
        let preview: Value =
            serde_json::from_str(include_str!("../../fixtures/preview-record.json")).unwrap();

        let path = self.0.join("preview.json");

        if !path.exists() {
            write_new(
                &path,
                &json!({
                    "version": 1,
                    "sha256": hash_value(&preview).unwrap(),
                    "record": preview
                }),
            )
            .unwrap();
        }

        let draft = PlanDraft::from_preview_evidence(path, mode, 2000, 10000, 5000).unwrap();

        let confirmation = draft.confirmation_text();

        ApprovedPlan::approve(draft, "test-operator", &confirmation, 2100).unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn evidence() -> OfflineResolutionEvidence {
    let fixture: Value =
        serde_json::from_str(include_str!("../../fixtures/terminal-evidence.json")).unwrap();

    OfflineResolutionEvidence {
        portfolio_id: PORTFOLIO.to_owned(),
        started_at_ms: 100_000,
        finished_at_ms: 100_100,
        pages: vec![OrderPage {
            requested_cursor: None,
            response: json!({
                "has_next": false,
                "orders": [fixture["order"]["order"].clone()]
            }),
        }],
        lookup: fixture["order"].clone(),
    }
}

#[test]
fn resolution_is_immutable_and_original_outcome_survives() {
    let root = Scratch::new();

    let lease = PortfolioLease::acquire(&root.0, PORTFOLIO).unwrap();

    let permit = claim_once(&root.0, root.approved(PlanMode::OfflineOnly), 2200).unwrap();

    let path = permit.attempt_path().to_owned();

    permit.mark_send_started(2300).unwrap();

    let outcome = permit
        .record_outcome(
            SubmissionOutcome::Uncertain(UncertainReason::TransportFailure),
            2400,
        )
        .unwrap();

    let before = fs::read(&outcome).unwrap();
    let observed = evidence();

    let identity = record_offline_resolution(&path, &lease, &observed).unwrap();

    assert_eq!(identity.venue_order_id, "venue-order-1");

    assert_eq!(recover_offline_resolution(&path, &lease).unwrap(), identity);

    assert!(record_offline_resolution(&path, &lease, &observed).is_err());

    assert_eq!(fs::read(&outcome).unwrap(), before);

    assert_eq!(
        inspect_attempt(&path).unwrap().state,
        AttemptState::UncertainRecorded
    );

    let mut record = read_json(&resolution_path(&path)).unwrap();

    record["body"]["identity"]["venue_order_id"] = json!("wrong");

    record["sha256"] = json!(hash_value(&record["body"]).unwrap());

    fs::write(resolution_path(&path), serde_json::to_vec(&record).unwrap()).unwrap();

    assert!(recover_offline_resolution(&path, &lease).is_err());

    // Simulate accidental loss in a temporary test directory only.
    fs::remove_file(&path).unwrap();

    fs::remove_file(path.with_extension("started.json")).unwrap();

    fs::remove_file(outcome).unwrap();

    assert!(claim_once(&root.0, root.approved(PlanMode::OfflineOnly), 2500,).is_err());
}

#[test]
fn incomplete_ambiguous_or_mismatched_evidence_blocks_resolution() {
    let root = Scratch::new();

    let lease = PortfolioLease::acquire(&root.0, PORTFOLIO).unwrap();

    let permit = claim_once(&root.0, root.approved(PlanMode::OfflineOnly), 2200).unwrap();

    let path = permit.attempt_path().to_owned();

    permit.mark_send_started(2300).unwrap();

    let mut bad = evidence();

    bad.pages[0].response["orders"] = json!([]);

    assert!(record_offline_resolution(&path, &lease, &bad).is_err());

    bad = evidence();

    bad.pages[0].response["has_next"] = json!(true);

    assert!(record_offline_resolution(&path, &lease, &bad).is_err());

    bad = evidence();

    let mut other = bad.pages[0].response["orders"][0].clone();

    other["order_id"] = json!("another-order");

    bad.pages[0].response["orders"]
        .as_array_mut()
        .unwrap()
        .push(other);

    assert!(record_offline_resolution(&path, &lease, &bad).is_err());

    bad = evidence();

    bad.lookup["order"]["retail_portfolio_id"] = json!("wrong");

    assert!(record_offline_resolution(&path, &lease, &bad).is_err());

    bad = evidence();

    bad.lookup["order"]["order_configuration"]["limit_limit_gtc"]["base_size"] = json!("0.03");

    assert!(record_offline_resolution(&path, &lease, &bad).is_err());

    assert!(!resolution_path(&path).exists());

    record_offline_resolution(&path, &lease, &evidence()).unwrap();

    assert_eq!(
        inspect_attempt(&path).unwrap().state,
        AttemptState::SendStartedOutcomeMissing
    );
}

#[test]
fn live_and_unstarted_claims_reject_offline_resolution() {
    for mode in [PlanMode::OfflineOnly, PlanMode::SupervisedLive] {
        let root = Scratch::new();

        let lease = PortfolioLease::acquire(&root.0, PORTFOLIO).unwrap();

        let permit = claim_once(&root.0, root.approved(mode), 2200).unwrap();

        assert!(record_offline_resolution(permit.attempt_path(), &lease, &evidence(),).is_err());

        if mode == PlanMode::SupervisedLive {
            permit.mark_send_started(2300).unwrap();

            assert!(
                record_offline_resolution(permit.attempt_path(), &lease, &evidence(),).is_err()
            );
        }
    }
}

#[test]
fn pages_follow_cursor_and_reject_cycles() {
    let mut calls = 0;

    let pages = collect_pages(|cursor| {
        calls += 1;

        if calls == 1 {
            assert_eq!(cursor, None);

            Ok(json!({
                "orders": [],
                "has_next": true,
                "cursor": "next"
            }))
        } else {
            assert_eq!(cursor, Some("next"));

            Ok(evidence().pages[0].response.clone())
        }
    })
    .unwrap();

    assert_eq!(calls, 2);

    assert_eq!(
        search(&pages, "BTC-USD", "demo-client-1").unwrap(),
        "venue-order-1"
    );

    assert!(
        collect_pages(|_| Ok(json!({
            "orders": [],
            "has_next": true,
            "cursor": "repeat"
        })))
        .is_err()
    );

    assert!(
        collect_pages(|_| Ok(json!({
            "orders": [],
            "has_next": false,
            "proof_token_required": true
        })))
        .is_err()
    );
}

#[test]
fn recovered_identity_requires_terminal_completion_before_admission() {
    use crate::admission::{check_new_attempt, inspect_portfolio};

    use crate::completion::{record_completion, terminal_directory};

    use crate::evidence::VenueEvidence;
    use crate::monitor::AcceptedClaim;
    use crate::settlement::{SettlementUnits, publish_terminal};

    let root = Scratch::new();

    let lease = PortfolioLease::acquire(&root.0, PORTFOLIO).unwrap();

    let approved = root.approved(PlanMode::OfflineOnly);

    let permit = claim_once(&root.0, approved.clone(), 2200).unwrap();

    let path = permit.attempt_path().to_owned();

    permit.mark_send_started(2300).unwrap();

    permit
        .record_outcome(
            SubmissionOutcome::Uncertain(UncertainReason::TransportFailure),
            2400,
        )
        .unwrap();

    record_offline_resolution(&path, &lease, &evidence()).unwrap();

    let target = AcceptedClaim::load(&path).unwrap();

    assert!(target.is_recovered());

    assert!(
        !inspect_portfolio(&root.0, &lease, PlanMode::OfflineOnly,)
            .unwrap()
            .is_clear()
    );

    let fixture: Value =
        serde_json::from_str(include_str!("../../fixtures/terminal-evidence.json")).unwrap();

    let terminal = VenueEvidence::offline(
        &target,
        100_200,
        100_300,
        fixture["order"].clone(),
        fixture["pages"].as_array().unwrap().clone(),
        fixture["order"].clone(),
    )
    .unwrap();

    publish_terminal(
        &target,
        &terminal,
        &SettlementUnits::from_claim(&target).unwrap(),
        terminal_directory(&target),
    )
    .unwrap();

    drop(lease);

    record_completion(&target, &root.0, 100_400).unwrap();

    let lease = PortfolioLease::acquire(&root.0, PORTFOLIO).unwrap();

    assert!(
        inspect_portfolio(&root.0, &lease, PlanMode::OfflineOnly,)
            .unwrap()
            .is_clear()
    );

    assert!(check_new_attempt(&root.0, &lease, &approved).is_err());

    // A different internally consistent resolution must invalidate the
    // downstream checkpoint and completion that referenced the old one.
    let mut modified = evidence();

    modified.pages.insert(
        0,
        OrderPage {
            requested_cursor: None,
            response: json!({
                "orders": [],
                "has_next": true,
                "cursor": "next"
            }),
        },
    );

    modified.pages[1].requested_cursor = Some("next".to_owned());

    let original = Original::load(&path, PORTFOLIO, PlanMode::OfflineOnly).unwrap();

    let (record, _) = reconstruct(&original, &modified).unwrap();

    fs::write(resolution_path(&path), serde_json::to_vec(&record).unwrap()).unwrap();

    assert!(recover_offline_resolution(&path, &lease).is_ok());

    assert!(
        !inspect_portfolio(&root.0, &lease, PlanMode::OfflineOnly,)
            .unwrap()
            .is_clear()
    );
}

#[cfg(feature = "live-trading")]
#[test]
fn live_recovery_rejects_offline_before_credentials() {
    let root = Scratch::new();

    let lease = PortfolioLease::acquire(&root.0, PORTFOLIO).unwrap();

    let permit = claim_once(&root.0, root.approved(PlanMode::OfflineOnly), 2200).unwrap();

    permit.mark_send_started(2300).unwrap();

    let error = record_live_resolution(
        permit.attempt_path(),
        &lease,
        root.0.join("nonexistent.env"),
    )
    .unwrap_err();

    assert!(error.to_string().contains("mode or portfolio mismatch",));
}
