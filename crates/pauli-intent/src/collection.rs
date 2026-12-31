//! Conversion of collected Coinbase observations into preflight context.
//!
//! Only the required quote-currency balance is projected.
//! Other balances are not used to fund the proposed buy.
//! A separate sell projection selects exactly one base account.
//!
//! Collection is read-only and does not reserve funds.

use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::ReadOnlyClient;
use pauli_coinbase::snapshots::CollectedSnapshot;
use pauli_core::instrument::InstrumentSpec;

use crate::context::{BalanceEvidence, PortfolioBinding, PreflightContext, ProductRules};
use crate::{IntentError, failure};

#[derive(Debug)]
pub struct CollectedContext {
    pub context: PreflightContext,
    pub instrument: InstrumentSpec,
}

pub fn collect_context(
    public: &PublicClient,
    private: &ReadOnlyClient,
    product_id: &str,
) -> Result<CollectedContext, IntentError> {
    let snapshot = private
        .collect_snapshot(public, product_id)
        .map_err(|error| failure(error.to_string()))?;

    project_snapshot(snapshot)
}

/// Pure projection for offline testing.
///
/// Calling this with fabricated data does not authenticate it.
pub fn project_snapshot(snapshot: CollectedSnapshot) -> Result<CollectedContext, IntentError> {
    Ok(project_currency(snapshot, false)?.0)
}

/// Pure scoped base-account projection; not a settlement or reservation.
pub fn project_base_snapshot(
    snapshot: CollectedSnapshot,
) -> Result<(CollectedContext, String), IntentError> {
    let (context, ids) = project_currency(snapshot, true)?;
    let [id] = ids.as_slice() else {
        return Err(failure("expected exactly one scoped base account"));
    };
    Ok((context, id.clone()))
}

/// Pure projection with the exact quote account identity for diagnostics.
pub fn project_quote_snapshot(
    snapshot: CollectedSnapshot,
) -> Result<(CollectedContext, String), IntentError> {
    let (context, ids) = project_currency(snapshot, false)?;
    let [id] = ids.as_slice() else {
        return Err(failure("expected exactly one scoped quote account"));
    };
    Ok((context, id.clone()))
}

fn project_currency(
    snapshot: CollectedSnapshot,
    base: bool,
) -> Result<(CollectedContext, Vec<String>), IntentError> {
    snapshot
        .validate_scope()
        .map_err(|error| failure(error.to_string()))?;

    let instrument = snapshot
        .product
        .instrument_spec()
        .map_err(|error| failure(error.to_string()))?;

    let observed = snapshot.product;
    let product = observed.product;

    let mut balances = Vec::new();
    let mut ids = Vec::new();
    let currency = if base {
        &product.base_currency_id
    } else {
        &product.quote_currency_id
    };

    for account in snapshot.accounts {
        if &account.currency != currency {
            continue;
        }

        if !account.active || !account.ready {
            return Err(failure(if base {
                "required base account is not active and ready"
            } else {
                "required quote account is not active and ready"
            }));
        }

        ids.push(account.uuid);
        balances.push(BalanceEvidence {
            portfolio_id: account.retail_portfolio_id,
            currency: account.currency,
            available: account.available_balance.value,
            held: account.hold.value,
        });
    }

    if balances.is_empty() {
        return Err(failure(if base {
            "required base account was not returned"
        } else {
            "required quote account was not returned"
        }));
    }

    let context = PreflightContext {
        product_observed_at: snapshot.product_observed_at,
        permissions_observed_at: snapshot.permissions_observed_at,
        balances_observed_at: snapshot.balances_observed_at,

        product: ProductRules {
            product_id: product.product_id,
            base_currency: product.base_currency_id,
            quote_currency: product.quote_currency_id,
            base_increment: product.base_increment,
            price_increment: product.price_increment,
            base_min_size: product.base_min_size,
            base_max_size: observed.base_max_size,
            quote_min_size: product.quote_min_size,
            quote_max_size: observed.quote_max_size,
            status: product.status,
            is_disabled: product.is_disabled,
            trading_disabled: product.trading_disabled,
            cancel_only: product.cancel_only,
            limit_only: product.limit_only,
            post_only: product.post_only,
            view_only: observed.view_only,
            auction_mode: observed.auction_mode,
        },

        binding: PortfolioBinding {
            portfolio_id: snapshot.permissions.portfolio_uuid,
            can_view: snapshot.permissions.can_view,
            can_trade: snapshot.permissions.can_trade,
            can_transfer: snapshot.permissions.can_transfer,
        },

        balances,
    };

    Ok((
        CollectedContext {
            context,
            instrument,
        },
        ids,
    ))
}
