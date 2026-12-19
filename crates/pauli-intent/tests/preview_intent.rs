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
use pauli_intent::evidence::save_preview_evidence;
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::preparation::{ExecutionLimits, prepare_order};
use pauli_intent::preview_intent::PreviewIntent;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let path = std::env::temp_dir().join(format!(
                "pauli-rebuild-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));

            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{error}"),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn save(root: &Scratch) -> (PathBuf, OrderIntent) {
    let id = InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap();

    // Deliberately retain trailing zero precision in the tick.
    let spec = InstrumentSpec::new(
        id.clone(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8).unwrap(),
        DecimalIncrement::new(NonZeroU64::new(10).unwrap(), 3).unwrap(),
        Quantity::new(1).unwrap(),
    )
    .unwrap();

    let intent = OrderIntent::new(
        ExecutionIdentity::new(
            "proposal-1",
            "spot-leg",
            "11111111-1111-1111-1111-111111111111",
        )
        .unwrap(),
        NewOrder::new(
            ClientOrderId::new("order-1").unwrap(),
            id,
            Side::Buy,
            Quantity::new(10_000).unwrap(),
            OrderKind::Limit {
                price: PriceTicks::new(9_000_000).unwrap(),
            },
            TimeInForce::GoodTillCancelled,
        ),
        spec,
        true,
    )
    .unwrap();

    let approval = RiskApproval::from_trusted_service(
        ClientOrderId::new("approval-1").unwrap(),
        intent.fingerprint(),
        1000,
        1060,
    )
    .unwrap();

    let limits = ExecutionLimits::new(
        NonZeroU64::new(10_000).unwrap(),
        NonZeroU64::new(2500).unwrap(),
        2,
    )
    .unwrap();

    let prepared = prepare_order(&intent, &approval, &limits, 1010).unwrap();

    let book = TopOfBook {
        product_id: "BTC-USD".to_owned(),
        bid_price: "90000.01".to_owned(),
        ask_price: "90000.02".to_owned(),
        bid_size: "1".to_owned(),
        ask_size: "1".to_owned(),
        venue_time_ms: 1_000_000,
        requested_at_ms: 1_000_000,
        received_at_ms: 1_000_100,
    };

    let preview = OrderPreview {
        errs: vec![],
        warning: vec![],
        preview_id: Some("fictional".to_owned()),
        order_total: Some("9.09".to_owned()),
        commission_total: Some("0.09".to_owned()),
    };

    let path = root.0.join("preview.json");

    save_preview_evidence(&path, &intent, &prepared, &book, &preview, true, 1_000_200).unwrap();

    (path, intent)
}

#[test]
fn rehydration_preserves_fingerprint_and_units() {
    let root = Scratch::new();
    let (path, original) = save(&root);

    let recovered = PreviewIntent::load(path).unwrap();

    assert_eq!(recovered.intent().fingerprint(), original.fingerprint());

    assert_eq!(recovered.intent().instrument(), original.instrument());
}

#[test]
fn rehashed_payload_changes_do_not_match_original_intent() {
    let root = Scratch::new();
    let (path, _) = save(&root);

    let mut envelope: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();

    envelope["record"]["order_payload"]["client_order_id"] = json!("other-order");

    envelope["sha256"] = json!(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&envelope["record"]).unwrap())
    ));

    fs::write(&path, serde_json::to_vec(&envelope).unwrap()).unwrap();

    assert!(PreviewIntent::load(path).is_err());
}

#[test]
fn legacy_metadata_is_not_guessed() {
    let root = Scratch::new();
    let (path, _) = save(&root);

    let mut envelope: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();

    envelope["record"]
        .as_object_mut()
        .unwrap()
        .remove("instrument");

    envelope["sha256"] = json!(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&envelope["record"]).unwrap())
    ));

    fs::write(&path, serde_json::to_vec(&envelope).unwrap()).unwrap();

    assert!(PreviewIntent::load(path).is_err());
}
