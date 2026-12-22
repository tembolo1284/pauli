//! Export only a canonical completion that
//! can be reconstructed today.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use pauli_coinbase::parse_increment;
use pauli_intent::decimal::ExactDecimal;

use pauli_submit::account_lock::PortfolioLease;

use pauli_submit::completion::{
    completion_path,
    recover_completion,
    terminal_directory,
};

use pauli_submit::evidence::VenueEvidence;
use pauli_submit::inspection::inspect_attempt;
use pauli_submit::monitor::AcceptedClaim;

use pauli_submit::settlement::{
    SettlementUnits,
    audit,
};

use serde_json::{Value, json};

use super::{
    normalize,
    schema::Scope,
    storage,
};

pub struct CompletedSource {
    _lease: PortfolioLease,
    claim: AcceptedClaim,
    locks: PathBuf,
}

impl CompletedSource {
    pub fn load(
        attempt: &Path,
        locks: &Path,
    ) -> Result<Self, Box<dyn Error>> {
        if !fs::symlink_metadata(attempt)?.is_file()
            || !fs::symlink_metadata(locks)?.is_dir()
        {
            return Err(
                "original claim and lock directory required"
                    .into(),
            );
        }

        let attempt = attempt.canonicalize()?;

        let identity = inspect_attempt(
            &attempt,
        )?;

        let locks = locks.canonicalize()?;

        let claims = attempt
            .parent()
            .ok_or("missing claim parent")?;

        if locks.starts_with(claims)
            || claims.starts_with(&locks)
        {
            return Err(
                "claim and lock directories must be distinct"
                    .into(),
            );
        }

        let lease = PortfolioLease::acquire(
            &locks,
            &identity.portfolio_id,
        )?;

        let claim = AcceptedClaim::load(
            &attempt,
        )?;

        if claim.portfolio_id() != identity.portfolio_id
            || claim.client_order_id() != identity.client_order_id
            || claim.mode() != identity.mode
        {
            return Err(
                "claim changed while acquiring lock"
                    .into(),
            );
        }

        Ok(Self {
            _lease: lease,
            claim,
            locks,
        })
    }

    pub fn check_destination(
        &self,
        path: &Path,
    ) -> Result<(), Box<dyn Error>> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or("explicit export directory required")?
            .canonicalize()?;

        let claims = self
            .claim
            .path()
            .parent()
            .ok_or("missing claim parent")?;

        if parent.starts_with(claims)
            || parent.starts_with(&self.locks)
        {
            return Err(
                "export must be outside claim \
                 and lock directories"
                    .into(),
            );
        }

        Ok(())
    }

    pub fn body(
        &self,
    ) -> Result<Value, Box<dyn Error>> {
        let claim = &self.claim;

        let completion = completion_path(claim);

        let evidence_path =
            terminal_directory(claim)
                .join("venue-evidence.json");

        let completed_bytes =
            storage::bytes(&completion)?;

        let claim_bytes =
            storage::bytes(claim.path())?;

        let evidence_bytes =
            storage::bytes(&evidence_path)?;

        let recovered = recover_completion(
            claim,
        )?;

        let evidence = VenueEvidence::load(
            claim,
            &evidence_path,
        )?;

        let units = SettlementUnits::from_claim(
            claim,
        )?;

        if audit(
            claim,
            &evidence,
            &units,
        )? != recovered
            || !recovered.terminal_ready
        {
            return Err(
                "terminal completion and evidence disagree"
                    .into(),
            );
        }

        let scope = Scope {
            mode: claim.mode(),

            portfolio_id:
                claim.portfolio_id().to_owned(),

            product_id:
                claim.product_id().to_owned(),

            client_order_id:
                claim.client_order_id().to_owned(),

            venue_order_id:
                claim.venue_order_id().to_owned(),
        };

        for id in [
            &scope.portfolio_id,
            &scope.product_id,
            &scope.client_order_id,
            &scope.venue_order_id,
        ] {
            normalize::identifier(id)?;
        }

        let asset = match scope.product_id.as_str() {
            "BTC-USD" => "BTC",
            "ETH-USD" => "ETH",
            "SOL-USD" => "SOL",

            _ => {
                return Err(
                    "unsupported spot USD product".into(),
                );
            }
        };

        let (executions, totals) =
            normalize::normalize(
                &scope,
                evidence.unique_fills(claim)?,
                claim.limit_price(),
            )?;

        let base = parse_increment(
            &units.base_increment,
        )?;

        let historical = ExactDecimal::from_units(
            recovered.recovered_filled_lots,
            base,
        )?;

        let requested = ExactDecimal::parse(
            claim.base_size(),
        )?;

        let filled = ExactDecimal::parse(
            &totals.filled_base,
        )?;

        if totals.execution_count != recovered.unique_fills
            || filled != historical
            || filled.compare(requested)?.is_gt()
            || ExactDecimal::parse(&totals.gross_quote)?
                != ExactDecimal::parse(&recovered.recovered_value)?
            || ExactDecimal::parse(&totals.commission_reported)?
                != ExactDecimal::parse(&recovered.recovered_commission)?
        {
            return Err(
                "normalized export totals differ from completion"
                    .into(),
            );
        }

        let inspection = inspect_attempt(
            claim.path(),
        )?;

        let export_id = scope.export_id()?;

        if storage::bytes(&completion)? != completed_bytes
            || storage::bytes(claim.path())? != claim_bytes
            || storage::bytes(&evidence_path)? != evidence_bytes
            || recover_completion(claim)? != recovered
        {
            return Err(
                "canonical source changed during export"
                    .into(),
            );
        }

        Ok(json!({
            "export_id": export_id,
            "venue": "coinbase-spot",
            "scope": scope,

            "plan_digest": inspection.plan_digest,

            "claim_sha256":
                storage::sha(&claim_bytes),

            "completion_sha256":
                storage::sha(&completed_bytes),

            "evidence_file_sha256":
                storage::sha(&evidence_bytes),

            "identity_recovered": claim.is_recovered(),

            "terminal_status": recovered.venue_status,

            "side": "BUY",
            "base_asset": asset,
            "quote_asset": "USD",

            "requested_base": requested.to_string(),

            "limit_price":
                ExactDecimal::parse(claim.limit_price())?
                    .to_string(),

            "base_increment": units.base_increment,
            "price_increment": units.price_increment,

            "executions": executions,
            "totals": totals,

            "execution_reconciled": true,
            "accounting_posted": false,
            "trading_authorized": false
        }))
    }
}
