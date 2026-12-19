//! Synthetic end-to-end preview reconstruction and durable risk reservation.
//!
//! Never pass real portfolio data or a live journal to this program.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::num::NonZeroU64;
use std::path::Path;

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

use riskrt_crypto::approval::ApprovalState;
use riskrt_crypto::{Asset, AssetState, Policy, ProductLimits, Snapshot, Units};

use riskrt_pauli::durable::DurableReviewer;
use riskrt_pauli::{ReviewContext, ReviewPurpose};

const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

const NOW: u64 = 1_000;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.len() != 1 {
        return Err("expected NEW_SYNTHETIC_DIRECTORY".into());
    }

    let root = Path::new(&args[0]);

    // Refuse to overwrite an existing demonstration directory.
    fs::create_dir(root)?;

    let id = InstrumentId::new("CRYPTO:SPOT:BTC:USD")?;

    let spec = InstrumentSpec::new(
        id.clone(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8)?,
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2)?,
        Quantity::new(1)?,
    )?;

    let price = PriceTicks::new(10_000_000)?;

    let sized = PilotBudget::from_usd("25.00")?.size(&spec, price)?;

    let intent = OrderIntent::new(
        ExecutionIdentity::new("synthetic-proposal", "spot-leg", PORTFOLIO)?,
        NewOrder::new(
            ClientOrderId::new("synthetic-order-1")?,
            id,
            Side::Buy,
            sized.quantity,
            OrderKind::Limit { price },
            TimeInForce::GoodTillCancelled,
        ),
        spec,
        true,
    )?;

    let limits = ExecutionLimits::new(
        NonZeroU64::new(sized.quantity.lots()).ok_or("zero quantity")?,
        NonZeroU64::new(2_500).unwrap(),
        2,
    )?;

    // This approval is only for making a fictional preview artifact.
    let mock = RiskApproval::from_trusted_service(
        ClientOrderId::new("synthetic-preview")?,
        intent.fingerprint(),
        NOW,
        NOW + 60,
    )?;

    let prepared = prepare_order(&intent, &mock, &limits, NOW)?;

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

    let preview = OrderPreview {
        errs: vec![],
        warning: vec![],
        preview_id: Some("synthetic-preview".to_owned()),
        order_total: Some("24.99".to_owned()),
        commission_total: Some("0.24".to_owned()),
    };

    let evidence = root.join("preview.json");

    save_preview_evidence(
        &evidence,
        &intent,
        &prepared,
        &book,
        &preview,
        true,
        NOW * 1000 + 200,
    )?;

    let recovered = PreviewIntent::load(&evidence)?;

    assert_eq!(recovered.intent().fingerprint(), intent.fingerprint());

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

    let approval_id = ClientOrderId::new("synthetic-risk-approval")?;

    let journal = root.join("synthetic.riskj");

    // Phase 1: independently assess the reconstructed order and
    // durably reserve the simulated portfolio resources.
    {
        let mut reviewer = DurableReviewer::create(&journal, PORTFOLIO, 32)?;

        let reservation = reviewer.reserve(
            &policy,
            &snapshot,
            ReviewContext {
                purpose: ReviewPurpose::StandaloneSpot,
                proposal_id: "synthetic-proposal",
                leg_id: "spot-leg",
                valid_until: NOW + 60,
                approval_ttl_seconds: 30,
            },
            recovered.intent(),
            approval_id.clone(),
            NOW,
        )?;

        assert_eq!(
            reservation.record.reservation().reserved_usd_cents(),
            u128::from(sized.reserved_cents),
        );

        println!("Durable reserved cents: {}", sized.reserved_cents);
    }

    // Phase 2: reopen the journal and consume the reserved approval.
    // Verify that riskrt prepared precisely the original payload.
    {
        let mut reviewer = DurableReviewer::recover(&journal, PORTFOLIO)?;

        let consumed = reviewer.prepare_and_consume(
            &approval_id,
            recovered.intent(),
            &policy,
            &snapshot,
            &limits,
            NOW + 1,
        )?;

        assert_eq!(
            serde_json::to_value(consumed.prepared.payload())?,
            recovered.record()["order_payload"],
        );

        println!("Prepared payload matches preview: true");

        // The same approval may not be consumed twice.
        assert!(
            reviewer
                .prepare_and_consume(
                    &approval_id,
                    recovered.intent(),
                    &policy,
                    &snapshot,
                    &limits,
                    NOW + 2,
                )
                .is_err()
        );
    }

    // Phase 3: recover again. Consumption must survive restart,
    // and the cash reservation must remain active.
    let reviewer = DurableReviewer::recover(&journal, PORTFOLIO)?;

    let active = reviewer
        .registry()
        .active()
        .ok_or("missing active reservation")?;

    assert_eq!(active.state(), ApprovalState::Consumed { at: NOW + 1 });

    assert!(reviewer.registry().is_busy());

    println!("Intent fingerprint: {}", recovered.intent().fingerprint());

    println!("Quantity lots: {}", sized.quantity.lots());
    println!("Duplicate consumption rejected: true");
    println!("Consumed reservation survives restart: true");

    println!("Synthetic journal: {}", journal.display());

    println!(
        "No live authorization or order transmission. \
         Synthetic reservation retained."
    );

    Ok(())
}
