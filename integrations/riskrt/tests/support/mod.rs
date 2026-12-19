use std::collections::BTreeMap;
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
use pauli_intent::budget::PilotBudget;
use pauli_intent::evidence::save_preview_evidence;
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::preparation::{ExecutionLimits, prepare_order};
use pauli_intent::preview_intent::PreviewIntent;

use pauli_submit::SubmitError;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::execution::Clock;
use pauli_submit::final_checks::FinalValidator;
use pauli_submit::plan::{PlanDraft, PlanMode};
use pauli_submit::transport::{HttpReply, SubmissionTransport, TransportFailure, TransportMode};

use riskrt_crypto::{Asset, AssetState, Policy, ProductLimits, Snapshot, Units};

use riskrt_pauli::durable::DurableReviewer;
use riskrt_pauli::{ReviewContext, ReviewPurpose};

use serde_json::{Value, json};

pub const NOW: u64 = 1_000;

pub const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let path = std::env::temp_dir().join(format!(
                "pauli-risk-handoff-{}-{}",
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

pub struct Fixture {
    _root: Scratch,

    pub claims: PathBuf,
    pub locks: PathBuf,
    pub journal: PathBuf,
    pub preview: PreviewIntent,
    pub approved: ApprovedPlan,
    pub risk_id: ClientOrderId,
    pub policy: Policy,
    pub snapshot: Snapshot,
    pub limits: ExecutionLimits,
}

impl Fixture {
    pub fn new(mode: PlanMode, reserve: bool) -> Self {
        Self::with_ttl(mode, reserve, 30)
    }

    pub fn with_ttl(mode: PlanMode, reserve: bool, ttl: u64) -> Self {
        let root = Scratch::new();

        let claims = root.0.join("claims");
        let locks = root.0.join("locks");

        fs::create_dir(&claims).unwrap();
        fs::create_dir(&locks).unwrap();

        let id = InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap();

        let spec = InstrumentSpec::new(
            id.clone(),
            "BTC-USD",
            DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8).unwrap(),
            DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2).unwrap(),
            Quantity::new(1).unwrap(),
        )
        .unwrap();

        let price = PriceTicks::new(10_000_000).unwrap();

        let sized = PilotBudget::from_usd("25")
            .unwrap()
            .size(&spec, price)
            .unwrap();

        let intent = OrderIntent::new(
            ExecutionIdentity::new("fixture-proposal", "spot-leg", PORTFOLIO).unwrap(),
            NewOrder::new(
                ClientOrderId::new("fixture-order").unwrap(),
                id,
                Side::Buy,
                sized.quantity,
                OrderKind::Limit { price },
                TimeInForce::GoodTillCancelled,
            ),
            spec,
            true,
        )
        .unwrap();

        let limits = ExecutionLimits::new(
            NonZeroU64::new(sized.quantity.lots()).unwrap(),
            NonZeroU64::new(2_500).unwrap(),
            2,
        )
        .unwrap();

        // This local mock approval exists only to generate
        // fictional preview evidence.
        let mock = RiskApproval::from_trusted_service(
            ClientOrderId::new("fixture-preview").unwrap(),
            intent.fingerprint(),
            NOW,
            NOW + 60,
        )
        .unwrap();

        let prepared = prepare_order(&intent, &mock, &limits, NOW).unwrap();

        let book = TopOfBook {
            product_id: "BTC-USD".to_owned(),
            bid_price: "100000.01".to_owned(),
            ask_price: "100000.02".to_owned(),
            bid_size: "1".to_owned(),
            ask_size: "1".to_owned(),
            venue_time_ms: NOW * 1000,
            requested_at_ms: NOW * 1000,
            received_at_ms: NOW * 1000 + 100,
        };

        let venue = OrderPreview {
            errs: vec![],
            warning: vec![],
            preview_id: Some("fixture-preview".to_owned()),
            order_total: Some("24.99".to_owned()),
            commission_total: Some("0.24".to_owned()),
        };

        let preview_path = root.0.join("preview.json");

        save_preview_evidence(
            &preview_path,
            &intent,
            &prepared,
            &book,
            &venue,
            true,
            NOW * 1000 + 200,
        )
        .unwrap();

        let preview = PreviewIntent::load(&preview_path).unwrap();

        let plan =
            PlanDraft::from_preview_evidence(preview_path, mode, NOW * 1000 + 1000, 10_000, 5_000)
                .unwrap();

        let confirmation = plan.confirmation_text();

        let approved =
            ApprovedPlan::approve(plan, "fixture-operator", &confirmation, NOW * 1000 + 1100)
                .unwrap();

        let units = Units {
            quantity_atoms: 1,
            quantity_scale: 8,
            price_atoms: 1,
            price_scale: 2,
        };

        let policy = Policy {
            enabled: true,
            version: 1,
            portfolio_id: PORTFOLIO.to_owned(),
            max_age_seconds: 10,
            max_price_deviation_bps: 100,
            fee_buffer_bps: 100,
            max_gross_position_cents: 2_500,

            products: BTreeMap::from([(
                Asset::Btc,
                ProductLimits {
                    units,
                    max_order_lots: 100_000,
                    max_order_cents: 2_500,
                    max_position_cents: 2_500,
                },
            )]),
        };

        let snapshot = Snapshot {
            version: 1,
            portfolio_id: PORTFOLIO.to_owned(),
            observed_at: NOW,
            complete_and_idle: true,
            available_usd_cents: 2_500,

            assets: BTreeMap::from([(
                Asset::Btc,
                AssetState {
                    units,
                    position_lots: 0,
                    available_lots: 0,
                    mark_ticks: price.ticks(),
                    mark_observed_at: NOW,
                },
            )]),
        };

        let risk_id = ClientOrderId::new("fixture-risk").unwrap();

        let journal = root.0.join("fixture.riskj");

        {
            let mut reviewer = DurableReviewer::create(&journal, PORTFOLIO, 32).unwrap();

            if reserve {
                reviewer
                    .reserve(
                        &policy,
                        &snapshot,
                        ReviewContext {
                            purpose: ReviewPurpose::StandaloneSpot,
                            proposal_id: "fixture-proposal",
                            leg_id: "spot-leg",
                            valid_until: NOW + 60,
                            approval_ttl_seconds: ttl,
                        },
                        &intent,
                        risk_id.clone(),
                        NOW,
                    )
                    .unwrap();
            }
        }

        Self {
            _root: root,
            claims,
            locks,
            journal,
            preview,
            approved,
            risk_id,
            policy,
            snapshot,
            limits,
        }
    }

    pub fn reviewer(&self) -> DurableReviewer {
        DurableReviewer::recover(&self.journal, PORTFOLIO).unwrap()
    }
}

pub struct TestClock(pub u64);

impl Clock for TestClock {
    fn now_ms(&mut self) -> Result<u64, SubmitError> {
        self.0 += 1;
        Ok(self.0)
    }
}

/// Synthetic validator only.
///
/// This does not replace authenticated live product,
/// market, balance or permission checks.
pub struct Validator;

impl FinalValidator for Validator {
    fn check(
        &mut self,
        approved: &ApprovedPlan,
        mode: TransportMode,
        now_ms: u64,
    ) -> Result<(), SubmitError> {
        assert_eq!(mode, TransportMode::Simulator);

        approved.validate(now_ms)
    }
}

pub struct Transport {
    pub mode: TransportMode,
    pub timeout: bool,
    pub calls: usize,
}

impl SubmissionTransport for Transport {
    fn mode(&self) -> TransportMode {
        self.mode
    }

    fn submit_once(&mut self, payload: &Value) -> Result<HttpReply, TransportFailure> {
        self.calls += 1;

        assert_eq!(self.mode, TransportMode::Simulator);

        if self.timeout {
            return Err(TransportFailure::Timeout);
        }

        Ok(HttpReply {
            status: 200,
            body: serde_json::to_vec(&json!({
                "success": true,
                "success_response": {
                    "order_id": "fictional-order-1",
                    "client_order_id": payload["client_order_id"],
                    "product_id": payload["product_id"],
                    "side": payload["side"]
                }
            }))
            .unwrap(),
        })
    }
}
