//! Exact whole-lot sizing for the supervised USD spot pilot and offline planning.
//!
//! Round notional upward to cents before rounding the fee reserve
//! upward. This matches the riskrt-crypto reservation convention.
//! This is a modeled cash requirement, not a venue fee guarantee.

use pauli_core::instrument::InstrumentSpec;
use pauli_core::{PriceTicks, Quantity};

use crate::decimal::ExactDecimal;
use crate::{IntentError, failure};

pub const MAX_BUDGET_CENTS: u64 = 2_500;
pub const FEE_BUFFER_BPS: u64 = 100;

/// A planning-only engineering bound, not a risk limit or live authorization.
pub const MAX_OFFLINE_BUDGET_CENTS: u64 = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PilotBudget {
    cents: u64,
}

/// A separate type deliberately not accepted by the supervised pilot.
///
/// ```compile_fail
/// use pauli_intent::budget::{OfflineBudget, PilotBudget};
/// let offline = OfflineBudget::from_usd("100").unwrap();
/// let _: PilotBudget = offline;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfflineBudget {
    cents: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetSizing {
    pub quantity: Quantity,
    pub limit_notional: ExactDecimal,
    pub rounded_notional_cents: u64,
    pub reserved_cents: u64,
}

impl PilotBudget {
    /// The budget includes the modeled fee reserve.
    pub fn from_usd(text: &str) -> Result<Self, IntentError> {
        let cents = parse_usd_cents(text)?;

        if cents == 0 || cents > MAX_BUDGET_CENTS {
            return Err(failure(
                "pilot cash budget must be positive and at most $25",
            ));
        }

        Ok(Self { cents })
    }

    pub fn cents(self) -> u64 {
        self.cents
    }

    pub fn amount(self) -> Result<ExactDecimal, IntentError> {
        usd_cents(self.cents)
    }

    pub fn size(
        self,
        spec: &InstrumentSpec,
        price: PriceTicks,
    ) -> Result<BudgetSizing, IntentError> {
        size_budget(self.cents, spec, price)
    }
}

impl OfflineBudget {
    pub fn from_usd(text: &str) -> Result<Self, IntentError> {
        let cents = parse_usd_cents(text)?;
        if cents == 0 || cents > MAX_OFFLINE_BUDGET_CENTS {
            return Err(failure(
                "offline cash budget must be positive and at most $1000",
            ));
        }
        Ok(Self { cents })
    }

    pub fn cents(self) -> u64 {
        self.cents
    }

    pub fn amount(self) -> Result<ExactDecimal, IntentError> {
        usd_cents(self.cents)
    }

    pub fn size(
        self,
        spec: &InstrumentSpec,
        price: PriceTicks,
    ) -> Result<BudgetSizing, IntentError> {
        size_budget(self.cents, spec, price)
    }
}

pub(crate) fn parse_usd_cents(text: &str) -> Result<u64, IntentError> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));

    if whole.is_empty()
        || fraction.len() > 2
        || (text.contains('.') && fraction.is_empty())
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(failure(
            "budget requires unsigned USD with at most two decimals",
        ));
    }

    let dollars: u64 = whole.parse().map_err(|_| failure("invalid budget"))?;

    let fractional = match fraction.len() {
        0 => 0,
        1 => {
            fraction
                .parse::<u64>()
                .map_err(|_| failure("invalid budget"))?
                * 10
        }
        _ => fraction.parse().map_err(|_| failure("invalid budget"))?,
    };

    let cents = dollars
        .checked_mul(100)
        .and_then(|value| value.checked_add(fractional))
        .ok_or_else(|| failure("budget overflow"))?;
    Ok(cents)
}

fn size_budget(
    cents: u64,
    spec: &InstrumentSpec,
    price: PriceTicks,
) -> Result<BudgetSizing, IntentError> {
    if !matches!(spec.destination_symbol(), "BTC-USD" | "ETH-USD" | "SOL-USD") {
        return Err(failure("unsupported pilot product"));
    }

    // ceil(notional_cents * 1.01) <= budget_cents.
    let cap_cents = cents * 10_000 / (10_000 + FEE_BUFFER_BPS);

    let cap = usd_cents(cap_cents)?;

    let price = ExactDecimal::from_units(price.ticks(), spec.price_increment())?;

    let notional =
        |lots| ExactDecimal::from_units(lots, spec.quantity_increment())?.checked_mul(price);

    // Find the greatest whole-lot count under the
    // conservative cap.
    let mut low = 0_u64;
    let mut high = u64::MAX;

    while low < high {
        let middle = low + (high - low).div_ceil(2);

        if notional(middle)?.compare(cap)?.is_gt() {
            high = middle - 1;
        } else {
            low = middle;
        }
    }

    if low < spec.minimum_quantity().lots() {
        return Err(failure("budget cannot meet the minimum base quantity"));
    }

    let limit_notional = notional(low)?;

    if limit_notional.compare(ExactDecimal::parse("1")?)?.is_lt() {
        return Err(failure("budget cannot meet the $1 pilot notional minimum"));
    }

    let mut left = 0;
    let mut right = cap_cents;

    while left < right {
        let middle = left + (right - left) / 2;

        if limit_notional.compare(usd_cents(middle)?)?.is_gt() {
            left = middle + 1;
        } else {
            right = middle;
        }
    }

    let reserved_cents = (left * (10_000 + FEE_BUFFER_BPS)).div_ceil(10_000);

    if reserved_cents > cents {
        return Err(failure("rounded reserve exceeds budget"));
    }

    Ok(BudgetSizing {
        quantity: Quantity::new(low).map_err(|error| failure(error.to_string()))?,
        limit_notional,
        rounded_notional_cents: left,
        reserved_cents,
    })
}

pub(crate) fn usd_cents(cents: u64) -> Result<ExactDecimal, IntentError> {
    ExactDecimal::parse(&format!("{}.{:02}", cents / 100, cents % 100))
}
