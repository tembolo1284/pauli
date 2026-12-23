//! Inject a history collision into either post-claim validation round.
use super::verify_candidate_history;
use crate::account_lock::PortfolioLease;
use crate::admission::{check_new_attempt, inspect_portfolio};
use crate::approval::ApprovedPlan;
use crate::execution::{Clock, ExecutionDisposition, execute_once};
use crate::final_checks::FinalValidator;
use crate::guard::claim_once;
use crate::inspection::{AttemptState, inspect_attempt};
use crate::plan::{PlanDraft, PlanMode};
use crate::transport::{HttpReply, SubmissionTransport, TransportFailure, TransportMode};
use crate::{SubmitError, hash_value, write_new};
use pauli_intent::budget::PilotBudget;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Fixed;

impl Clock for Fixed {
    fn now_ms(&mut self) -> Result<u64, SubmitError> {
        Ok(2300)
    }
}

struct NeverSend;

impl SubmissionTransport for NeverSend {
    fn mode(&self) -> TransportMode {
        TransportMode::Simulator
    }

    fn submit_once(&mut self, _: &Value) -> Result<HttpReply, TransportFailure> {
        panic!("collision reached transport")
    }
}

struct History {
    round: usize,
    collide_at: usize,
}

impl FinalValidator for History {
    fn check(
        &mut self,
        a: &ApprovedPlan,
        mode: TransportMode,
        now: u64,
    ) -> Result<(), SubmitError> {
        assert_eq!(mode, TransportMode::Simulator);
        a.validate(now)?;
        self.round += 1;

        let id = a.plan().client_order_id();

        let prior = if self.round == self.collide_at {
            id
        } else {
            "other"
        };

        verify_candidate_history(id, |_| {
            Ok(serde_json::from_value(json!({
                "orders":[{"order_id":"prior","client_order_id":prior,"status":"FILLED"}],
                "has_next":false
            }))
            .unwrap())
        })
    }
}

#[test]
fn collision_consumes_claim_and_preserves_marker_state_on_reopen() {
    for collide_at in [1, 2] {
        let dir = std::env::temp_dir().join(format!(
            "pauli-history-{}-{}-{collide_at}",
            std::process::id(),
            crate::now_millis().unwrap()
        ));

        fs::create_dir(&dir).unwrap();

        let root = Scratch(dir);
        let dir = &root.0;

        let preview = dir.join("preview.json");

        let record: Value =
            serde_json::from_str(include_str!("../../../fixtures/pilot-preview-record.json"))
                .unwrap();

        write_new(
            &preview,
            &json!({
                "version":1,"record":record,"sha256":hash_value(&record).unwrap()
            }),
        )
        .unwrap();

        let mode = PlanMode::OfflineOnly;

        let plan = PlanDraft::from_preview_evidence(preview, mode, 2000, 60000, 30000).unwrap();

        let cap = PilotBudget::from_usd("25.00").unwrap();

        let line = ApprovedPlan::budget_confirmation_text(&plan, cap);

        let a = ApprovedPlan::approve_budgeted(plan, "fixture", cap, &line, 2100).unwrap();

        let lock = || PortfolioLease::acquire(dir, a.plan().portfolio_id()).unwrap();

        let lease = lock();

        check_new_attempt(dir, &lease, &a).unwrap();

        let permit = claim_once(dir, a.clone(), 2200).unwrap();

        let path = permit.attempt_path().to_owned();

        let mut history = History {
            round: 0,
            collide_at,
        };

        let receipt = execute_once(permit, &mut NeverSend, &mut history, &mut Fixed);

        assert_eq!(history.round, collide_at);

        assert!(
            matches!(receipt.disposition, ExecutionDisposition::NotSentThisRun {reason}
            if reason.contains("already appears"))
        );

        receipt.outcome_record.unwrap();

        drop(lease);

        let lease = lock();

        let saved = inspect_attempt(&path).unwrap();

        assert_eq!(saved.state, AttemptState::NotSentThisRunRecorded);

        assert_eq!(saved.started_at_ms.is_some(), collide_at == 2);

        assert_eq!(
            inspect_portfolio(dir, &lease, mode).unwrap().is_clear(),
            collide_at == 1
        );

        assert!(check_new_attempt(dir, &lease, &a).is_err());

        assert!(claim_once(dir, a.clone(), 2400).is_err());
    }
}
