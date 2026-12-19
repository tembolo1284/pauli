use std::num::NonZeroU64;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::{InstrumentId, PriceTicks, Quantity};

use pauli_intent::budget::PilotBudget;
use pauli_intent::decimal::ExactDecimal;

fn btc(minimum: u64) -> InstrumentSpec {
    InstrumentSpec::new(
        InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8).unwrap(),
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2).unwrap(),
        Quantity::new(minimum).unwrap(),
    )
    .unwrap()
}

#[test]
fn budget_includes_cent_rounded_fee_reserve() {
    let budget = PilotBudget::from_usd("25.00").unwrap();

    let sized = budget
        .size(&btc(1), PriceTicks::new(10_000_000).unwrap())
        .unwrap();

    assert_eq!(sized.quantity.lots(), 24_750);

    assert_eq!(sized.limit_notional, ExactDecimal::parse("24.75").unwrap());

    assert_eq!(sized.rounded_notional_cents, 2_475);
    assert_eq!(sized.reserved_cents, 2_500);
}

#[test]
fn one_more_lot_would_exceed_budget() {
    let budget = PilotBudget::from_usd("25").unwrap();

    let sized = budget
        .size(&btc(1), PriceTicks::new(9_000_000).unwrap())
        .unwrap();

    assert_eq!(sized.quantity.lots(), 27_500);
    assert_eq!(sized.reserved_cents, 2_500);
}

#[test]
fn insufficient_budget_and_minimum_quantity_fail_closed() {
    let price = PriceTicks::new(10_000_000).unwrap();

    assert!(
        PilotBudget::from_usd("1.00")
            .unwrap()
            .size(&btc(1), price)
            .is_err()
    );

    assert!(
        PilotBudget::from_usd("25")
            .unwrap()
            .size(&btc(24_751), price)
            .is_err()
    );
}

#[test]
fn strict_budget_syntax_and_limit() {
    for bad in ["", "0", "-1", "25.01", "25.001", "1.", ".5", "1e1", " 25"] {
        assert!(PilotBudget::from_usd(bad).is_err(), "{bad}");
    }

    assert_eq!(PilotBudget::from_usd("10.5").unwrap().cents(), 1_050);

    assert_eq!(PilotBudget::from_usd("25").unwrap().cents(), 2_500);
}
