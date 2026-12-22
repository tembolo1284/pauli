//! Load historical approval under the original portfolio lease.

use std::error::Error;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use pauli_submit::account_lock::PortfolioLease;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::inspection::{
    AttemptInspection,
    AttemptState,
    inspect_attempt,
};
use pauli_submit::monitor::AcceptedClaim;
use serde_json::Value;

const MAX_BYTES: u64 = 1024 * 1024;

pub struct Context {
    _lease: PortfolioLease,

    pub path: PathBuf,
    pub inspection: AttemptInspection,
    pub approved: ApprovedPlan,
}

impl Context {
    pub fn load(
        attempt: &Path,
        locks: &Path,
    ) -> Result<Self, Box<dyn Error>> {
        if !fs::symlink_metadata(attempt)?.is_file()
            || !fs::symlink_metadata(locks)?.is_dir()
        {
            return Err(
                "regular claim and existing lock directory required"
                    .into(),
            );
        }

        let path = attempt.canonicalize()?;

        let first = inspect_attempt(&path)?;

        let lease = PortfolioLease::acquire(
            locks,
            &first.portfolio_id,
        )?;

        let inspection = inspect_attempt(&path)?;

        if first.portfolio_id != inspection.portfolio_id
            || first.plan_digest != inspection.plan_digest
            || first.client_order_id != inspection.client_order_id
        {
            return Err(
                "attempt identity changed while acquiring lease"
                    .into(),
            );
        }

        let mut bytes = Vec::new();

        File::open(&path)?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)?;

        if bytes.len() as u64 > MAX_BYTES {
            return Err(
                "claim exceeds supported size".into(),
            );
        }

        let raw: Value = serde_json::from_slice(&bytes)?;

        let approved: ApprovedPlan =
            serde_json::from_value(
                raw["approved_plan"].clone(),
            )?;

        approved.validate(
            inspection.claimed_at_ms,
        )?;

        if approved.plan().digest() != inspection.plan_digest
            || approved.plan().portfolio_id() != inspection.portfolio_id
            || approved.plan().client_order_id() != inspection.client_order_id
            || approved.plan().mode() != inspection.mode
        {
            return Err(
                "historical approval identity mismatch".into(),
            );
        }

        Ok(Self {
            _lease: lease,
            path,
            inspection,
            approved,
        })
    }

    pub fn accepted(
        &self,
    ) -> Result<AcceptedClaim, Box<dyn Error>> {
        Ok(AcceptedClaim::load(&self.path)?)
    }

    pub fn resolution_present(
        &self,
    ) -> Result<bool, Box<dyn Error>> {
        match fs::symlink_metadata(
            self.path.with_extension("resolution.json"),
        ) {
            Ok(meta) if meta.is_file() => Ok(true),

            Ok(_) => Err(
                "invalid resolution artifact".into(),
            ),

            Err(error)
                if error.kind()
                    == std::io::ErrorKind::NotFound =>
            {
                Ok(false)
            }

            Err(error) => Err(error.into()),
        }
    }

    pub fn has_accepted_identity(
        &self,
    ) -> Result<bool, Box<dyn Error>> {
        Ok(
            self.inspection.state
                == AttemptState::AcceptedRecorded
                || self.resolution_present()?,
        )
    }

    pub fn cash_budget_cents(&self) -> Option<u64> {
        self.approved.cash_budget_cents()
    }
}
