use super::*;
use crate::account_lock::PortfolioLease;
use crate::admission::check_new_attempt;
use crate::approval::ApprovedPlan;
use crate::completion::{record_completion, recover_completion, terminal_directory};
use crate::evidence::VenueEvidence;
use crate::guard::claim_once;
use crate::inspection::{AttemptState, inspect_attempt};
use crate::monitor::AcceptedClaim;
use crate::plan::{PlanDraft, PlanMode};
use crate::resolution::{OrderPage, ResolutionEvidence, record_offline_resolution};
use crate::settlement::{SettlementUnits, publish_terminal};
use crate::{hash_value, now_millis};
use pauli_intent::budget::PilotBudget;
use serde_json::json;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn scratch(name: &str) -> io::Result<PathBuf> {
    let root = std::env::temp_dir().join(format!(
        "pauli-{name}-{}-{}",
        std::process::id(),
        now_millis().unwrap()
    ));

    fs::create_dir(&root)?;

    Ok(root)
}

#[test]
fn competing_writer_cannot_replace_a_record() -> Result {
    let root = scratch("exclusive")?;

    let path = root.join("record.json");

    let result = publish(&path, |file| {
        file.write_all(b"second")?;

        assert!(!path.exists());

        write_new(&path, &json!("first")).unwrap();

        Ok(())
    });

    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::AlreadyExists);

    assert_eq!(crate::read_json(&path)?, "first");

    assert_eq!(fs::read_dir(&root)?.count(), 1);

    fs::remove_dir_all(root)?;

    Ok(())
}

#[test]
fn partial_outcome_preserves_resolution_and_zero_fill_completion() -> Result {
    let root = scratch("partial")?;

    let claims = root.join("claims");
    let locks = root.join("locks");

    fs::create_dir(&claims)?;
    fs::create_dir(&locks)?;

    let preview = root.join("preview.json");

    let r: Value = serde_json::from_str(include_str!("../../fixtures/pilot-preview-record.json"))?;

    write_new(
        &preview,
        &json!({
            "version": 1,
            "sha256": hash_value(&r)?,
            "record": r
        }),
    )?;

    let plan =
        PlanDraft::from_preview_evidence(preview, PlanMode::OfflineOnly, 2000, 60000, 30000)?;

    let cap = PilotBudget::from_usd("25.00")?;

    let line = ApprovedPlan::budget_confirmation_text(&plan, cap);

    let a = ApprovedPlan::approve_budgeted(plan, "fixture", cap, &line, 2100)?;

    let portfolio = a.plan().portfolio_id();

    let lease = PortfolioLease::acquire(&locks, portfolio)?;

    let permit = claim_once(&claims, a.clone(), 2200)?;

    let path = permit.attempt_path().to_owned();

    permit.mark_send_started(2300)?;

    drop(permit);

    let outcome = path.with_extension("outcome.json");

    let error = publish(&outcome, |file| {
        file.write_all(br#"{"outcome":{"kind":"accepted","#)?;

        assert!(!outcome.try_exists()?);

        Err(io::Error::other("injected short write"))
    })
    .unwrap_err();

    assert_eq!(error.to_string(), "injected short write");

    drop(lease);

    assert!(!outcome.try_exists()?);

    assert_eq!(
        inspect_attempt(&path)?.state,
        AttemptState::SendStartedOutcomeMissing
    );

    let lease = PortfolioLease::acquire(&locks, portfolio)?;

    assert!(check_new_attempt(&claims, &lease, &a).is_err());

    assert!(AcceptedClaim::load(&path).is_err());

    let mut raw: Value =
        serde_json::from_str(include_str!("../../fixtures/terminal-evidence.json"))?;

    let lookup = &mut raw["order"];

    lookup["order"]["client_order_id"] = json!(a.plan().client_order_id());

    for field in [
        "filled_size",
        "number_of_fills",
        "filled_value",
        "total_fees",
    ] {
        lookup["order"][field] = json!("0");
    }

    let proof = ResolutionEvidence {
        portfolio_id: portfolio.to_owned(),
        started_at_ms: 3000,
        finished_at_ms: 3100,

        pages: vec![OrderPage {
            requested_cursor: None,

            response: json!({
                "orders": [lookup["order"]],
                "has_next": false
            }),
        }],

        lookup: lookup.clone(),
    };

    record_offline_resolution(&path, &lease, &proof)?;

    drop(lease);

    let claim = AcceptedClaim::load(&path)?;

    assert!(claim.is_recovered());

    let evidence = VenueEvidence::offline(
        &claim,
        4000,
        4100,
        lookup.clone(),
        vec![json!({
            "fills": [],
            "cursor": ""
        })],
        lookup.clone(),
    )?;

    let units = SettlementUnits::from_claim(&claim)?;

    publish_terminal(&claim, &evidence, &units, terminal_directory(&claim))?;

    let audit = record_completion(&claim, &locks, 4200)?;

    assert!(audit.terminal_ready);

    assert_eq!(audit.venue_status, "CANCELLED");

    assert_eq!(audit.unique_fills, 0);

    assert_eq!(audit.recovered_filled_lots, 0);

    assert_eq!(audit.recovered_value, "0");

    assert_eq!(audit.recovered_commission, "0");

    assert_eq!(recover_completion(&AcceptedClaim::load(&path)?)?, audit);

    assert!(claim_once(&claims, a, 4300).is_err());

    fs::remove_dir_all(root)?;

    Ok(())
}
