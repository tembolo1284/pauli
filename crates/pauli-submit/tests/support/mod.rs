use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_coinbase::book::TopOfBook;
use pauli_intent::context::PreflightContext;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::final_checks::{FinalPolicy, FinalSnapshot, SnapshotValidator};
use pauli_submit::plan::{PlanDraft, PlanMode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> Self {
        loop {
            let number = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("pauli-execution-{}-{number}", std::process::id()));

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

pub fn approved(directory: &Path) -> ApprovedPlan {
    let record: Value =
        serde_json::from_str(include_str!("../../fixtures/preview-record.json")).unwrap();

    let hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&record).unwrap()));

    let path = directory.join("preview.json");

    fs::write(
        &path,
        serde_json::to_vec(&json!({
            "version": 1,
            "sha256": hash,
            "record": record
        }))
        .unwrap(),
    )
    .unwrap();

    let draft =
        PlanDraft::from_preview_evidence(&path, PlanMode::OfflineOnly, 2_000, 10_000, 5_000)
            .unwrap();

    let confirmation = draft.confirmation_text();

    ApprovedPlan::approve(draft, "test-operator", &confirmation, 2_100).unwrap()
}

pub fn validator() -> SnapshotValidator {
    let portfolio = "11111111-1111-1111-1111-111111111111";

    let context: PreflightContext = serde_json::from_value(json!({
        "product_observed_at": 2,
        "permissions_observed_at": 2,
        "balances_observed_at": 2,
        "product": {
            "product_id": "BTC-USD",
            "base_currency": "BTC",
            "quote_currency": "USD",
            "base_increment": "0.00000001",
            "price_increment": "0.01",
            "base_min_size": "0.00000001",
            "base_max_size": "10",
            "quote_min_size": "1",
            "quote_max_size": "1000000",
            "status": "online",
            "is_disabled": false,
            "trading_disabled": false,
            "cancel_only": false,
            "limit_only": false,
            "post_only": false,
            "view_only": false,
            "auction_mode": false
        },
        "binding": {
            "portfolio_id": portfolio,
            "can_view": true,
            "can_trade": false,
            "can_transfer": false
        },
        "balances": [{
            "portfolio_id": portfolio,
            "currency": "USD",
            "available": "10",
            "held": "0"
        }]
    }))
    .unwrap();

    let book = TopOfBook {
        product_id: "BTC-USD".to_owned(),
        bid_price: "100.00".to_owned(),
        ask_price: "100.01".to_owned(),
        bid_size: "1".to_owned(),
        ask_size: "1".to_owned(),
        venue_time_ms: 2_000,
        requested_at_ms: 2_000,
        received_at_ms: 2_100,
    };

    SnapshotValidator {
        snapshot: FinalSnapshot { context, book },
        policy: FinalPolicy {
            max_snapshot_age_ms: 5_000,
            max_book_age_ms: 5_000,
            fee_buffer_basis_points: 100,
        },
    }
}
