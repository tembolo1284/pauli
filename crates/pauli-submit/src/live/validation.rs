use std::path::Path;

use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::{OrderPreview, PreviewRequest, ReadOnlyClient};
use pauli_intent::collection::collect_context;
use pauli_intent::decimal::ExactDecimal;

use super::convert;

use crate::account_lock::PortfolioLease;
use crate::admission::{check_claimed_attempt, check_new_attempt};
use crate::approval::ApprovedPlan;
use crate::final_checks::{FinalSnapshot, FinalValidator, SnapshotValidator};
use crate::inspection::AttemptState;
use crate::pilot::venue::{FINAL_POLICY, check_pilot_book};
use crate::plan::{PlanDraft, PlanMode};
use crate::trading::{TradingKeyInfo, TradingSession};
use crate::transport::TransportMode;
use crate::{SubmitError, failure, now_millis};

enum Phase {
    BeforeClaim,
    Claimed,
    Started,
    Complete,
}

pub(super) struct LiveValidator<'a> {
    trading: &'a TradingSession,
    view: ReadOnlyClient,
    public: PublicClient,
    claims: &'a Path,
    lease: &'a PortfolioLease,
    phase: Phase,
}

impl<'a> LiveValidator<'a> {
    pub(super) fn new(
        trading: &'a TradingSession,
        env: &Path,
        claims: &'a Path,
        lease: &'a PortfolioLease,
    ) -> Result<Self, SubmitError> {
        Ok(Self {
            trading,
            view: ReadOnlyClient::from_env_file(env).map_err(convert)?,
            public: PublicClient::new().map_err(convert)?,
            claims,
            lease,
            phase: Phase::BeforeClaim,
        })
    }
}

impl FinalValidator for LiveValidator<'_> {
    fn check(
        &mut self,
        approved: &ApprovedPlan,
        mode: TransportMode,
        _: u64,
    ) -> Result<(), SubmitError> {
        if mode != TransportMode::Live || approved.plan().mode() != PlanMode::SupervisedLive {
            return Err(failure("live validator requires live transport"));
        }

        approved.validate(now_millis()?)?;

        let next = match self.phase {
            Phase::BeforeClaim => {
                check_new_attempt(self.claims, self.lease, approved)?;

                Phase::Claimed
            }

            Phase::Claimed => {
                check_claimed_attempt(self.claims, self.lease, approved, AttemptState::ClaimOnly)?;

                Phase::Started
            }

            Phase::Started => {
                check_claimed_attempt(
                    self.claims,
                    self.lease,
                    approved,
                    AttemptState::SendStartedOutcomeMissing,
                )?;

                Phase::Complete
            }

            Phase::Complete => {
                return Err(failure("live validation already completed"));
            }
        };

        self.check_venue(approved)?;

        self.phase = next;

        Ok(())
    }
}

pub(super) fn verify_scope(
    session: &TradingSession,
    plan: &PlanDraft,
) -> Result<TradingKeyInfo, SubmitError> {
    let info = session.permissions()?;

    if info.portfolio_uuid != plan.portfolio_id() {
        return Err(failure("key portfolio differs from approved plan"));
    }

    session.ensure_no_open_orders()?;

    Ok(info)
}

impl LiveValidator<'_> {
    pub(super) fn check_venue(&self, approved: &ApprovedPlan) -> Result<(), SubmitError> {
        approved.validate(now_millis()?)?;

        let plan = approved.plan();

        let info = verify_scope(self.trading, plan)?;

        let mode = match (plan.mode(), info.can_trade) {
            (PlanMode::SupervisedLive, true) => TransportMode::Live,

            (PlanMode::OfflineOnly, false) => TransportMode::Simulator,

            _ => {
                return Err(failure("credential class differs from plan mode"));
            }
        };

        let mut data =
            collect_context(&self.public, &self.view, plan.product_id()).map_err(convert)?;

        let binding = &mut data.context.binding;

        if binding.portfolio_id != info.portfolio_uuid
            || !binding.can_view
            || binding.can_trade
            || binding.can_transfer
        {
            return Err(failure("read-only portfolio or permission mismatch"));
        }

        binding.can_trade = info.can_trade;

        binding.can_transfer = info.can_transfer;

        let request =
            PreviewRequest::from_order_payload(plan.payload().clone()).map_err(convert)?;

        let preview = self.view.preview_order(&request).map_err(convert)?;

        if !preview.has_clean_preview() {
            return Err(failure("fresh venue preview is not clean"));
        }

        let cost = approved.budgeted_preview_cost(&preview)?;

        if cost.is_none() {
            check_legacy_fee(approved, &preview)?;
        }

        let book = self
            .public
            .get_top_of_book(plan.product_id())
            .map_err(convert)?;

        check_pilot_book(plan, &data.instrument, &book, now_millis()?)?;

        let mut validator = SnapshotValidator {
            snapshot: FinalSnapshot {
                context: data.context,
                book,
            },
            policy: FINAL_POLICY,
        };

        validator.check(approved, mode, now_millis()?)?;

        if let Some(cost) = cost {
            let usd = validator
                .snapshot
                .context
                .balances
                .iter()
                .find(|b| b.currency == "USD")
                .ok_or_else(|| failure("missing USD balance"))?;

            cost.check_available(&usd.available)?;
        }

        approved.validate(now_millis()?)
    }
}

fn check_legacy_fee(approved: &ApprovedPlan, preview: &OrderPreview) -> Result<(), SubmitError> {
    let limit = &approved.plan().payload()["order_configuration"]["limit_limit_gtc"];

    let decimal = |value: Option<&str>| {
        ExactDecimal::parse(value.ok_or_else(|| failure("missing order or fee decimal"))?)
            .map_err(convert)
    };

    let quantity = decimal(limit["base_size"].as_str())?;

    let price = decimal(limit["limit_price"].as_str())?;

    let allowed = quantity
        .checked_mul(price)
        .map_err(convert)?
        .checked_mul(decimal(Some("0.01"))?)
        .map_err(convert)?;

    let fee = decimal(preview.commission_total.as_deref())?;

    if fee.compare(allowed).map_err(convert)?.is_gt() {
        return Err(failure(
            "fresh commission estimate exceeds 1% reserve policy",
        ));
    }

    Ok(())
}
