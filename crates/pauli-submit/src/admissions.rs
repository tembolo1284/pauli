//! Fail-closed portfolio admission from durable local evidence.
//! This module performs no venue requests and never releases a client ID.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::account_lock::PortfolioLease;
use crate::approval::ApprovedPlan;
use crate::completion::recover_completion;
use crate::inspection::{AttemptState, inspect_attempt};
use crate::monitor::AcceptedClaim;
use crate::plan::PlanMode;
use crate::{SubmitError, failure};

const MAX_ENTRIES: usize = 100_000;
const MAX_ATTEMPTS: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum AdmissionState {
    CleanNoSend,
    Completed,
    Blocked,
}

#[derive(Debug, Serialize)]
pub struct PortfolioAttempt {
    pub path: PathBuf,
    pub client_order_id: String,
    pub plan_digest: String,
    pub state: AttemptState,
    pub admission: AdmissionState,
    pub reason: String,
    extra_evidence: bool,
}

#[derive(Debug, Serialize)]
pub struct PortfolioReport {
    pub portfolio_id: String,
    pub mode: PlanMode,
    pub attempts: Vec<PortfolioAttempt>,
}

impl PortfolioReport {
    pub fn is_clear(&self) -> bool {
        self.attempts
            .iter()
            .all(|attempt| {
                attempt.admission != AdmissionState::Blocked
            })
    }
}

/// Inspect while the caller holds the portfolio lease. Malformed claims
/// and orphan siblings block the scan even if their portfolio is unknown.
/// A directory containing other portfolios may transiently fail closed.
pub fn inspect_portfolio(
    directory: impl AsRef<Path>,
    lease: &PortfolioLease,
    mode: PlanMode,
) -> Result<PortfolioReport, SubmitError> {
    let directory = directory.as_ref();

    let mut scopes = BTreeMap::<String, BTreeSet<String>>::new();

    for (index, entry) in fs::read_dir(directory)
        .map_err(convert)?
        .enumerate()
    {
        if index >= MAX_ENTRIES {
            return Err(failure(
                "claim directory entry limit exceeded",
            ));
        }

        let entry = entry.map_err(convert)?;
        let name = entry.file_name();

        let name = name
            .to_str()
            .ok_or_else(|| failure("non-UTF-8 directory entry"))?;

        let Some((scope, suffix)) = name.split_once(".attempt.")
        else {
            continue;
        };

        if scope.len() != 64
            || !scope.bytes().all(|b| {
                b.is_ascii_digit()
                    || (b'a'..=b'f').contains(&b)
            })
        {
            return Err(failure(
                "invalid attempt artifact filename",
            ));
        }

        let kind = entry.file_type().map_err(convert)?;

        let valid = match suffix {
            "terminal" => kind.is_dir(),

            "json"
            | "started.json"
            | "outcome.json"
            | "cancel-intent.json"
            | "cancel-outcome.json"
            | "completion.json" => kind.is_file(),

            _ => false,
        };

        if !valid {
            return Err(failure(format!(
                "invalid attempt artifact: {name}"
            )));
        }

        scopes
            .entry(scope.to_owned())
            .or_default()
            .insert(suffix.to_owned());

        if scopes.len() > MAX_ATTEMPTS {
            return Err(failure(
                "attempt inspection limit exceeded",
            ));
        }
    }

    let mut attempts = Vec::new();
    let mut venue_ids = BTreeSet::new();

    for (scope, files) in scopes {
        if !files.contains("json") {
            return Err(failure(format!(
                "orphan attempt evidence: {scope}"
            )));
        }

        let path =
            directory.join(format!("{scope}.attempt.json"));

        let inspection = inspect_attempt(&path)?;

        if inspection.portfolio_id != lease.portfolio_id() {
            continue;
        }

        let extra = [
            "terminal",
            "completion.json",
            "cancel-intent.json",
            "cancel-outcome.json",
        ]
        .iter()
        .any(|suffix| files.contains(*suffix));

        let (admission, reason) =
            if inspection.mode != mode {
                (
                    AdmissionState::Blocked,
                    "execution mode mismatch".to_owned(),
                )
            } else if inspection.state
                == AttemptState::NotSentThisRunRecorded
                && inspection.started_at_ms.is_none()
                && !extra
            {
                (
                    AdmissionState::CleanNoSend,
                    "durable no-send without send marker".to_owned(),
                )
            } else if inspection.state
                == AttemptState::AcceptedRecorded
            {
                let accepted = AcceptedClaim::load(&path)?;

                if !venue_ids.insert(
                    accepted.venue_order_id().to_owned(),
                ) {
                    return Err(failure(
                        "duplicate venue order ID in saved claims",
                    ));
                }

                match recover_completion(&accepted) {
                    Ok(_) => (
                        AdmissionState::Completed,
                        "verified durable execution completion"
                            .to_owned(),
                    ),

                    Err(error) => (
                        AdmissionState::Blocked,
                        format!(
                            "completion not verified: {error}"
                        ),
                    ),
                }
            } else {
                (
                    AdmissionState::Blocked,
                    "attempt requires reconciliation or manual review"
                        .to_owned(),
                )
            };

        attempts.push(PortfolioAttempt {
            path,
            client_order_id: inspection.client_order_id,
            plan_digest: inspection.plan_digest,
            state: inspection.state,
            admission,
            reason,
            extra_evidence: extra,
        });
    }

    Ok(PortfolioReport {
        portfolio_id: lease.portfolio_id().to_owned(),
        mode,
        attempts,
    })
}

/// Check admission before creating a fresh claim. Keep the lease held
/// through all subsequent validation, claim creation and outcome storage.
pub fn check_new_attempt(
    directory: impl AsRef<Path>,
    lease: &PortfolioLease,
    approved: &ApprovedPlan,
) -> Result<(), SubmitError> {
    check(directory.as_ref(), lease, approved, None)
}

/// Internal check for the current invocation only. A restart must always
/// enter through check_new_attempt, never this phase.
#[cfg(any(test, feature = "live-trading"))]
pub(crate) fn check_claimed_attempt(
    directory: &Path,
    lease: &PortfolioLease,
    approved: &ApprovedPlan,
    expected: AttemptState,
) -> Result<(), SubmitError> {
    if !matches!(
        expected,
        AttemptState::ClaimOnly
            | AttemptState::SendStartedOutcomeMissing
    ) {
        return Err(failure(
            "invalid current invocation phase",
        ));
    }

    check(directory, lease, approved, Some(expected))
}

fn check(
    directory: &Path,
    lease: &PortfolioLease,
    approved: &ApprovedPlan,
    current: Option<AttemptState>,
) -> Result<(), SubmitError> {
    let plan = approved.plan();

    if plan.portfolio_id() != lease.portfolio_id() {
        return Err(failure(
            "portfolio lease does not match approval",
        ));
    }

    let report =
        inspect_portfolio(directory, lease, plan.mode())?;

    let mut current_found = false;

    for attempt in report.attempts {
        if attempt.client_order_id == plan.client_order_id() {
            if current != Some(attempt.state)
                || attempt.plan_digest != plan.digest()
                || attempt.extra_evidence
            {
                return Err(failure(
                    "existing client-order-ID claim blocks admission",
                ));
            }

            // Also compare the exact stored operator approval.
            let saved = crate::read_json(&attempt.path)?;

            let expected =
                serde_json::to_value(approved).map_err(convert)?;

            if saved["approved_plan"] != expected {
                return Err(failure(
                    "current claim approval differs",
                ));
            }

            current_found = true;
        } else if attempt.admission == AdmissionState::Blocked {
            return Err(failure(format!(
                "another portfolio attempt blocks admission: {}",
                attempt.reason
            )));
        }
    }

    if current.is_some() && !current_found {
        return Err(failure(
            "current invocation claim is missing",
        ));
    }

    Ok(())
}

fn convert(
    error: impl std::fmt::Display,
) -> SubmitError {
    failure(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::guard::claim_once;
    use crate::plan::PlanDraft;

    use serde_json::{Value, json};

    #[test]
    fn only_owned_invocation_may_pass_the_current_claim_phases() {
        let root = std::env::temp_dir().join(format!(
            "pauli-admission-phase-{}-{}",
            std::process::id(),
            crate::now_millis().unwrap()
        ));

        fs::create_dir(&root).unwrap();

        struct Cleanup(PathBuf);

        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let _cleanup = Cleanup(root.clone());

        let record: Value = serde_json::from_str(
            include_str!("../fixtures/preview-record.json"),
        )
        .unwrap();

        let preview = root.join("preview.json");

        crate::write_new(
            &preview,
            &json!({
                "version": 1,
                "sha256": crate::hash_value(&record).unwrap(),
                "record": record
            }),
        )
        .unwrap();

        let draft = PlanDraft::from_preview_evidence(
            preview,
            PlanMode::OfflineOnly,
            2_000,
            10_000,
            5_000,
        )
        .unwrap();

        let confirmation = draft.confirmation_text();

        let approved = ApprovedPlan::approve(
            draft,
            "test-operator",
            &confirmation,
            2_100,
        )
        .unwrap();

        let lease = PortfolioLease::acquire(
            &root,
            approved.plan().portfolio_id(),
        )
        .unwrap();

        check_new_attempt(&root, &lease, &approved).unwrap();

        assert!(
            check_claimed_attempt(
                &root,
                &lease,
                &approved,
                AttemptState::ClaimOnly,
            )
            .is_err()
        );

        let permit = claim_once(
            &root,
            approved.clone(),
            2_200,
        )
        .unwrap();

        check_claimed_attempt(
            &root,
            &lease,
            &approved,
            AttemptState::ClaimOnly,
        )
        .unwrap();

        assert!(
            check_new_attempt(&root, &lease, &approved).is_err()
        );

        permit.mark_send_started(2_300).unwrap();

        check_claimed_attempt(
            &root,
            &lease,
            &approved,
            AttemptState::SendStartedOutcomeMissing,
        )
        .unwrap();

        assert!(
            check_claimed_attempt(
                &root,
                &lease,
                &approved,
                AttemptState::ClaimOnly,
            )
            .is_err()
        );

        assert!(
            check_new_attempt(&root, &lease, &approved).is_err()
        );

        drop((permit, lease));

        let restarted = PortfolioLease::acquire(
            &root,
            approved.plan().portfolio_id(),
        )
        .unwrap();

        assert!(
            check_new_attempt(&root, &restarted, &approved)
                .is_err()
        );
    }
}
