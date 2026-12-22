type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[allow(dead_code)]
#[path = "../examples/pilot_wallet_support/accounts.rs"]
mod accounts;
#[path = "../examples/pilot_wallet_support/amount.rs"]
mod amount;
#[path = "../examples/pilot_wallet_support/audit.rs"]
mod audit;

use accounts::Balance;
use amount::{atoms, show};
use audit::{Snapshot, compare};

fn wallet(usd: &str, btc: &str) -> Snapshot {
    let row = |id: &str, value: &str| Balance {
        account_hash: id.repeat(64),
        available: value.into(),
        held: "0".into(),
    };
    Snapshot {
        binding: serde_json::json!({}),
        phase: "before".into(),
        start_ms: 1,
        end_ms: 2,
        usd: row("a", usd),
        btc: row("b", btc),
    }
}

#[test]
fn decimals() {
    for bad in [
        "",
        "-1",
        "+1",
        "1.",
        ".1",
        "1e2",
        "0.0000000000000000001",
        &"9".repeat(40),
    ] {
        assert!(atoms(bad).is_err());
    }
    assert_eq!(show(-1), "-0.000000000000000001");
    assert_eq!(show(atoms("24.873686521788").unwrap()), "24.873686521788");
}

#[test]
fn exact_buy_and_small_residual() -> Result<()> {
    let before = wallet("50", "0");
    let check = |usd| {
        compare(
            &before,
            &wallet(usd, "0.00055052"),
            55052,
            "0.00000001",
            "24.7499368376",
            "0.123749684188",
        )
    };
    assert_eq!(check("25.126313478212")?["status"], "matched");
    assert_eq!(
        check("25.126313478211")?["usd"]["unexplained"],
        "-0.000000000001"
    );
    Ok(())
}

#[test]
fn zero_fills_holds_and_cap() -> Result<()> {
    let b = wallet("50", "0");
    b.check(&b.binding, "before")?;
    assert_eq!(compare(&b, &b, 0, "0.01", "0", "0")?["status"], "matched");
    let mut held = wallet("49", "0");
    held.usd.held = "1".into();
    assert_eq!(compare(&b, &held, 0, "0.01", "0", "0")?["status"], "review");
    let over = compare(&b, &wallet("24", "1"), 1, "1", "25", "1")?;
    assert_eq!(over["status"], "review");
    assert_eq!(over["within_cap"], false);
    Ok(())
}
