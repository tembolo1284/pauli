use super::*;
use serde_json::json;

const H: &str = "11111111111111111111111111111111";
fn sample(open: bool) -> Record {
    let d = u64::from(open);
    let before = json!({"history":H,"generation":1,"commands":4-d,"reports":5-d,"events":3-d,
        "trades":1,"resting":d,"command":"a","state":"b","report":"c","market":"d","clients":"e"});
    let mut after = before.clone();
    for (k, v) in [
        ("generation", 3),
        ("commands", 5 - d),
        ("reports", 5),
        ("events", 3),
        ("resting", 0),
    ] {
        after[k] = json!(v);
    }
    after["command"] = json!("f");
    if open {
        for k in ["state", "report", "market"] {
            after[k] = json!("1");
        }
    }
    serde_json::from_value(json!({"resume":{"history":H,"generation":1,"epoch":8,
        "resumed_history":H,"resumed_generation":3,"resumed_epoch":9,"endpoint":"127.0.0.1:10",
        "catalog":CATALOG,"checkpoint":"test","open":open,"started_ns":1,"ready_ns":10},
        "before":before,"after":after,"appended":1,"files":{}}))
    .unwrap()
}

#[test]
fn skips_allowed_but_no_history_epoch_or_catalog_substitution() {
    let mut r = sample(false).resume;
    r.validate(H, 1, 8).unwrap();
    assert!(r.validate(H, 1, 7).is_err());
    r.resumed_generation = 1;
    assert!(r.validate(H, 1, 8).is_err());
    r.resumed_generation = 2;
    r.resumed_epoch = NonZeroU64::new(8).unwrap();
    assert!(r.validate(H, 1, 8).is_err());
    r.resumed_epoch = NonZeroU64::MIN;
    r.resumed_history = "2".repeat(32);
    assert!(r.validate(H, 1, 8).is_err());
    r.resumed_history = H.into();
    r.catalog.clear();
    assert!(r.validate(H, 1, 8).is_err());
}

#[test]
fn closed_book_cannot_change() {
    let mut r = sample(false);
    r.check().unwrap();
    r.after.market.push('1');
    assert!(r.check().is_err());
}

#[test]
fn open_book_requires_exactly_one_cancel_and_no_new_trade() {
    let mut r = sample(true);
    r.check().unwrap();
    r.after.trades = 2;
    assert!(r.check().is_err());
    r.after.trades = 1;
    r.after.reports = 4;
    assert!(r.check().is_err());
    r.after.reports = 5;
    r.after.report.clone_from(&r.before.report);
    assert!(r.check().is_err());
}

#[test]
fn prefix_and_clients_must_survive() {
    for open in [true, false] {
        let mut r = sample(open);
        r.appended = 2;
        assert!(r.check().is_err());
        r.appended = 1;
        r.after.clients.clear();
        assert!(r.check().is_err());
        r.after.clients.clone_from(&r.before.clients);
        r.before.commands = u64::MAX;
        assert!(r.check().is_err());
    }
}

#[test]
fn replacement_or_missing_prefix_never_passes() {
    use crate::RecordedReport;
    use planck_wire::{Canceled, Executed, Liquidity, OrderAccepted};
    let prefix = [
        RecordedReport {
            sequence: 1,
            message: M::OrderAccepted(OrderAccepted {
                client_order_id: 1,
                order_id: 55,
                timestamp: 1,
            }),
        },
        RecordedReport {
            sequence: 2,
            message: M::Executed(Executed {
                liquidity: Liquidity::Maker,
                order_id: 55,
                match_id: 9,
                price: 9000000,
                qty: 4000,
                leaves: 6000,
                timestamp: 2,
            }),
        },
    ];
    let mut seen = prefix.to_vec();
    assert!(compare_reports(&prefix, &seen, 3).is_err());
    seen.push(RecordedReport {
        sequence: 3,
        message: M::Canceled(Canceled {
            reason: CancelReason::Disconnected,
            order_id: 55,
            qty: 6000,
            timestamp: 3,
        }),
    });
    compare_reports(&prefix, &seen, 3).unwrap();
    let mut modified = seen.clone();
    if let M::Executed(ref mut f) = modified[1].message {
        f.price += 1;
    }
    assert!(compare_reports(&prefix, &modified, 3).is_err());
    if let M::Canceled(ref mut c) = seen[2].message {
        c.reason = CancelReason::UserRequested;
    }
    assert!(compare_reports(&prefix, &seen, 3).is_err());
}
