use super::*;
use dispatch::{reserve as start, simulate};
use pauli_coinbase::submission::{SubmissionOutcome::*, UncertainReason::*};
use pauli_submit::transport::{HttpReply, TransportFailure::Timeout};
use quote::cash;
use std::os::unix::fs::PermissionsExt;

fn trial() -> Run {
    let d = Run::new();
    fs::set_permissions(&d.0, fs::Permissions::from_mode(0o700)).unwrap();
    d
}
fn funded(at: u64) -> Frame {
    let mut x = frame(at);
    x.sample.balances[0].available = "175.379999000000000001".into();
    x.snapshot.available_usd_cents = 17537;
    x
}
fn ack(id: &str) -> HttpReply {
    HttpReply {
        status: 200,
        body: json!({"success":true,"success_response":{
         "order_id":"fixture-1","client_order_id":id,"product_id":"BTC-USD","side":"BUY"
        }})
        .to_string()
        .into_bytes(),
    }
}
#[test]
fn exact_body_uses_second_preview_and_retains_hold() {
    let d = trial();
    let h = start(&d.0, &funded(10000)).unwrap();
    let a = simulate(
        &d.0,
        &h,
        &funded(11000),
        11006,
        11007,
        Ok(ack(&h.client_order_id)),
    )
    .unwrap();
    assert_eq!(
        a.request.body(),
        &json!({"client_order_id":h.client_order_id,
   "preview_id":"paper-11000","product_id":"BTC-USD","side":"BUY",
   "order_configuration":{"market_market_ioc":{"quote_size":"40.36"}}})
    );
    assert!(a.request.is_fixture());
    assert_eq!(a.request.scope(), SCOPE);
    assert!(matches!(a.outcome, Accepted(_)));
    let m: Value =
        serde_json::from_slice(&fs::read(d.0.join("btc-paper-attempt.json")).unwrap()).unwrap();
    assert_eq!(&m["request"], a.request.body());
    assert_eq!(m["used_tip"], a.used.balance.tip);
    assert_eq!(m["submission_requests"], 0);
    assert_eq!(m["trading_authorized"], false);
    assert_eq!(a.used.balance.free_cents, 13497);
    assert_eq!(a.used.balance.journal.held_cents, 4040);
    assert_eq!(cash::recover_at(&d.0, &a.used.balance.tip).unwrap(), a.used);
    assert!(simulate(&d.0, &h, &funded(12000), 12006, 12007, Err(Timeout)).is_err());
}
#[test]
fn ambiguous_replies_and_decline_never_rearm() {
    for i in 0..4 {
        let d = trial();
        let h = start(&d.0, &frame(10000)).unwrap();
        let reply = match i {
            0 => Err(Timeout),
            1 => Ok(ack("wrong")),
            _ => Ok(HttpReply {
                status: 200,
                body: json!({"success":false,"error_response":{
                 "error":if i==2{"DUPLICATE_CLIENT_ORDER_ID"}else{"INSUFFICIENT_FUND"}
                }})
                .to_string()
                .into_bytes(),
            }),
        };
        let a = simulate(&d.0, &h, &frame(11000), 11006, 11007, reply).unwrap();
        assert!(matches!(
            (i, a.outcome),
            (0, Uncertain(TransportFailure))
                | (1, Uncertain(IdentityMismatch))
                | (2, Uncertain(PossibleDuplicate))
                | (3, Declined(_))
        ));
        let u = cash::recover(&d.0).unwrap();
        assert!(u.balance.journal.consumed);
        assert_eq!(u.balance.free_cents, 0);
        assert!(simulate(&d.0, &h, &frame(12000), 12006, 12007, Err(Timeout)).is_err());
    }
}
#[test]
fn reject_stale_drift_and_wrong_hold_before_use() {
    let d = trial();
    let h = start(&d.0, &funded(10000)).unwrap();
    let f = funded(11000);
    for (time, which) in [
        (11004, 0),
        (14000, 0),
        (11006, 1),
        (11006, 2),
        (11006, 3),
        (11006, 4),
    ] {
        let mut bad = f.clone();
        let mut receipt = cash::recover(&d.0).unwrap();
        match which {
            1 => bad.sample.balances[0].available = "175.379999000000000002".into(),
            2 => bad.sample.fixture = funded(10000).sample.fixture,
            3 => bad.sample.fixture = bad.sample.fixture.replace("\"0.36\"", "\"0.37\""),
            4 => receipt.client_order_id.push('a'),
            _ => (),
        }
        assert!(simulate(&d.0, &receipt, &bad, time, time, Err(Timeout)).is_err());
        assert_eq!(cash::recover(&d.0).unwrap(), h);
    }
}
#[test]
fn after_use_clock_failure_is_final() {
    for late in [11005, 14000] {
        let d = trial();
        let h = start(&d.0, &frame(10000)).unwrap();
        assert!(simulate(&d.0, &h, &frame(11000), 11006, late, Err(Timeout)).is_err());
        assert!(cash::recover(&d.0).unwrap().balance.journal.consumed);
        assert!(simulate(&d.0, &h, &frame(12000), 12006, 12007, Err(Timeout)).is_err());
    }
}
#[test]
fn missing_or_corrupt_book_blocks() {
    for missing in [true, false] {
        let d = trial();
        let h = start(&d.0, &frame(10000)).unwrap();
        let path = d.0.join("btc-quote.riskl");
        if missing {
            fs::remove_file(path).unwrap()
        } else {
            fs::write(path, b"bad").unwrap()
        }
        assert!(simulate(&d.0, &h, &frame(11000), 11006, 11007, Err(Timeout)).is_err());
        assert_eq!(cash::recover(&d.0).unwrap(), h);
        assert!(start(&d.0, &frame(12000)).is_err());
    }
}
#[test]
fn concurrent_callers_get_one_classification() {
    let d = trial();
    let h = start(&d.0, &frame(10000)).unwrap();
    std::thread::scope(|s| {
        let run = || simulate(&d.0, &h, &frame(11000), 11006, 11007, Err(Timeout)).is_ok();
        let a = s.spawn(run);
        let b = s.spawn(run);
        assert_ne!(a.join().unwrap(), b.join().unwrap());
    });
    assert!(cash::recover(&d.0).unwrap().balance.journal.consumed);
}
#[test]
fn lost_use_pair_cannot_repeat_simulation() {
    let d = trial();
    let h = start(&d.0, &frame(10000)).unwrap();
    simulate(&d.0, &h, &frame(11000), 11006, 11007, Err(Timeout)).unwrap();
    for name in ["btc-paper-use.json", "use.checkpoint"] {
        fs::remove_file(d.0.join("btc-market-cash-v1").join(name)).unwrap();
    }
    assert!(simulate(&d.0, &h, &frame(12000), 12006, 12007, Err(Timeout)).is_err());
}
