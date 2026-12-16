use std::fs;
use std::num::NonZeroU64;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_coinbase::authenticated::OrderPreview;
use pauli_coinbase::book::TopOfBook;
use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};
use pauli_intent::approval::RiskApproval;
use pauli_intent::evidence::{read_preview_evidence, save_preview_evidence};
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::preparation::{ExecutionLimits, prepare_order};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let number = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "pauli-preview-evidence-{}-{number}",
                std::process::id()
            ));

            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }
                Err(error) => panic!("cannot create test directory: {error}"),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn intent(client: &str) -> OrderIntent {
    let instrument = InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap();

    OrderIntent::new(
        ExecutionIdentity::new(
            "proposal-1",
            "spot-leg",
            "11111111-1111-1111-1111-111111111111",
        )
        .unwrap(),
        NewOrder::new(
            ClientOrderId::new(client).unwrap(),
            instrument.clone(),
            Side::Buy,
            Quantity::new(10_000).unwrap(),
            OrderKind::Limit {
                price: PriceTicks::new(10_000).unwrap(),
            },
            TimeInForce::GoodTillCancelled,
        ),
        InstrumentSpec::new(
            instrument,
            "BTC-USD",
            DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8).unwrap(),
            DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2).unwrap(),
            Quantity::new(1).unwrap(),
        )
        .unwrap(),
        true,
    )
    .unwrap()
}

fn save(path: &std::path::Path, intent: &OrderIntent) {
    let approval = RiskApproval::from_trusted_service(
        ClientOrderId::new("approval-1").unwrap(),
        intent.fingerprint(),
        1_000,
        1_060,
    )
    .unwrap();

    let limits = ExecutionLimits::new(
        NonZeroU64::new(10_000).unwrap(),
        NonZeroU64::new(100).unwrap(),
        2,
    )
    .unwrap();

    let prepared = prepare_order(intent, &approval, &limits, 1_010).unwrap();

    let book = TopOfBook {
        product_id: "BTC-USD".to_owned(),
        bid_price: "100.00".to_owned(),
        ask_price: "100.01".to_owned(),
        bid_size: "1".to_owned(),
        ask_size: "1".to_owned(),
        venue_time_ms: 1_000,
        requested_at_ms: 1_000,
        received_at_ms: 1_100,
    };

    let preview = OrderPreview {
        errs: vec!["FICTIONAL_REJECTION".to_owned()],
        warning: vec![],
        preview_id: None,
        order_total: None,
        commission_total: None,
    };

    save_preview_evidence(path, intent, &prepared, &book, &preview, false, 1_200).unwrap();
}

#[test]
fn rejected_preview_evidence_round_trips() {
    let scratch = Scratch::new();
    let path = scratch.0.join("preview.json");
    let intent = intent("client-1");

    save(&path, &intent);

    let record = read_preview_evidence(&path, intent.fingerprint()).unwrap();

    assert_eq!(record["local_preflight_passed"], false);
    assert_eq!(record["preview"]["errs"][0], "FICTIONAL_REJECTION");
}

#[test]
fn evidence_cannot_be_reused_for_another_intent() {
    let scratch = Scratch::new();
    let path = scratch.0.join("preview.json");

    save(&path, &intent("client-1"));

    assert!(read_preview_evidence(&path, intent("client-2").fingerprint()).is_err());
}

#[test]
fn evidence_modification_is_detected() {
    let scratch = Scratch::new();
    let path = scratch.0.join("preview.json");
    let intent = intent("client-1");

    save(&path, &intent);

    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();

    value["record"]["local_preflight_passed"] = serde_json::json!(true);

    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();

    assert!(read_preview_evidence(&path, intent.fingerprint()).is_err());
}
