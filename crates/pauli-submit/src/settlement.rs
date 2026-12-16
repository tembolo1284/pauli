//! Reconcile one saved acceptance with bracketed venue evidence.
//!
//! Publish a separate immutable journal checkpoint only after exact
//! cumulative, count, value, fee and terminal-status checks agree.
//! This is not a wallet reconciliation or authorization to trade.

use std::collections::BTreeSet;
use std::fs;
#[cfg(unix)]
use std::fs::File;
use std::path::Path;

use pauli_coinbase::{
    history::{HistoricalFill, HistoricalOrder},
    parse_increment,
};
use pauli_core::codec::encode;
use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::lifecycle::{OrderEvent, OrderStatus, TrackedOrder};
use pauli_core::replay::{RecordAction, ReplayRecord};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};
use pauli_intent::decimal::ExactDecimal;
use pauli_reconcile::{
    build_execution_plan,
    cumulative::{QuantityAgreement, StatusAgreement, check_cumulative},
};
use pauli_recovery::{RecoveryInput, StoredInstrument, publish_checkpoint, recover_checkpoint};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::evidence::VenueEvidence;
use crate::monitor::{AcceptedClaim, assess_order};
use crate::{SubmitError, failure, hash_value, read_json, write_new};

/// Explicit journal units. New claims already retain their approved units.
/// Supplied values must agree exactly with those units. Legacy claims
/// require separately trusted historical metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementUnits {
    pub base_increment: String,
    pub price_increment: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SettlementAudit {
    pub venue_status: String,
    pub stable_order: bool,
    pub settled: bool,
    pub unique_fills: usize,
    pub destination_filled_lots: u64,
    pub recovered_filled_lots: u64,
    pub quantity_matches: bool,
    pub status_matches: bool,
    pub count_matches: bool,
    pub recovered_value: String,
    pub reported_value: String,
    pub value_matches: bool,
    pub recovered_commission: String,
    pub reported_fees: String,
    pub fees_match: bool,
    pub terminal_ready: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Totals {
    status: String,
    filled_size: ExactDecimal,
    value: u128,
    fees: u128,
    count: usize,
    settled: bool,
    pending_cancel: bool,
}

impl Totals {
    fn read(claim: &AcceptedClaim, raw: &Value) -> Result<Self, SubmitError> {
        let observation = assess_order(claim, claim.portfolio_id(), raw)?;
        let order = &raw["order"];
        let status = if observation.venue_status == "CANCELED" {
            "CANCELLED".to_owned()
        } else {
            observation.venue_status
        };
        let count_text = field(order, "number_of_fills")?;
        if count_text.is_empty() || !count_text.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(failure("invalid number_of_fills"));
        }
        let count = count_text.parse::<usize>().map_err(convert)?;
        if count > 10_000 {
            return Err(failure("venue fill count exceeds supported limit"));
        }
        Ok(Self {
            status,
            filled_size: ExactDecimal::parse(&observation.filled_base_size).map_err(convert)?,
            value: amount(field(order, "filled_value")?)?,
            fees: amount(field(order, "total_fees")?)?,
            count,
            settled: order["settled"]
                .as_bool()
                .ok_or_else(|| failure("missing settled flag"))?,
            pending_cancel: observation.pending_cancel,
        })
    }
}

pub fn audit(
    claim: &AcceptedClaim,
    evidence: &VenueEvidence,
    units: &SettlementUnits,
) -> Result<SettlementAudit, SubmitError> {
    Ok(prepare(claim, evidence, units)?.0)
}

fn prepare(
    claim: &AcceptedClaim,
    evidence: &VenueEvidence,
    units: &SettlementUnits,
) -> Result<(SettlementAudit, RecoveryInput), SubmitError> {
    evidence.validate(claim)?;
    let before = Totals::read(claim, evidence.before())?;
    let after = Totals::read(claim, evidence.after())?;
    let stable = before == after;

    let (base, price, minimum_lots) = journal_units(claim, units)?;
    let id = InstrumentId::new(format!(
        "CRYPTO:SPOT:{}",
        claim.product_id().replace('-', ":")
    ))
    .map_err(convert)?;
    let spec = InstrumentSpec::new(
        id.clone(),
        claim.product_id(),
        base,
        price,
        Quantity::new(minimum_lots).map_err(convert)?,
    )
    .map_err(convert)?;
    let client_id = ClientOrderId::new(claim.client_order_id()).map_err(convert)?;
    let order = NewOrder::new(
        client_id.clone(),
        id,
        Side::Buy,
        Quantity::new(count_units(claim.base_size(), base)?).map_err(convert)?,
        OrderKind::Limit {
            price: PriceTicks::new(count_units(claim.limit_price(), price)?).map_err(convert)?,
        },
        TimeInForce::GoodTillCancelled,
    );

    let raw_fills = evidence.unique_fills(claim)?;
    let fills: Vec<HistoricalFill> = raw_fills
        .iter()
        .cloned()
        .map(serde_json::from_value)
        .collect::<Result<_, _>>()
        .map_err(convert)?;
    let mut trade_ids = BTreeSet::new();
    let mut value = 0_u128;
    let mut fees = 0_u128;

    for fill in &fills {
        if !trade_ids.insert(&fill.trade_id) {
            return Err(failure("ambiguous repeated trade ID across unique entries"));
        }
        let gross = ExactDecimal::parse(&fill.price)
            .map_err(convert)?
            .checked_mul(ExactDecimal::parse(&fill.size).map_err(convert)?)
            .map_err(convert)?;
        value = value
            .checked_add(amount(&gross.to_string())?)
            .ok_or_else(|| failure("gross value overflow"))?;
        fees = fees
            .checked_add(amount(&fill.commission)?)
            .ok_or_else(|| failure("commission sum overflow"))?;
    }

    let plan =
        build_execution_plan(&spec, &order, claim.venue_order_id(), &fills).map_err(convert)?;
    let mut tracked = TrackedOrder::new(order.clone());
    tracked
        .apply(OrderEvent::SubmissionStarted)
        .map_err(convert)?;
    tracked.apply(OrderEvent::Acknowledged).map_err(convert)?;

    let destination = HistoricalOrder {
        order_id: claim.venue_order_id().to_owned(),
        client_order_id: claim.client_order_id().to_owned(),
        product_id: claim.product_id().to_owned(),
        side: "BUY".to_owned(),
        status: after.status.clone(),
        filled_size: after.filled_size.to_string(),
    };
    let cumulative = check_cumulative(&spec, &plan, &tracked, &destination).map_err(convert)?;
    let quantity_matches = cumulative.quantity == QuantityAgreement::Equal;
    let status_matches = cumulative.status == StatusAgreement::Consistent;
    let count_matches = after.count == fills.len();
    let value_matches = after.value == value;
    let fees_match = after.fees == fees;
    // FAILED is not treated as a rejection of an already accepted order.
    let supported_terminal = matches!(after.status.as_str(), "FILLED" | "CANCELLED" | "EXPIRED");
    let terminal_ready = stable
        && after.settled
        && !after.pending_cancel
        && supported_terminal
        && quantity_matches
        && status_matches
        && count_matches
        && value_matches
        && fees_match;

    let report = SettlementAudit {
        venue_status: after.status.clone(),
        stable_order: stable,
        settled: after.settled,
        unique_fills: fills.len(),
        destination_filled_lots: cumulative.destination_lots,
        recovered_filled_lots: cumulative.recovered_lots,
        quantity_matches,
        status_matches,
        count_matches,
        recovered_value: format_amount(value),
        reported_value: format_amount(after.value),
        value_matches,
        recovered_commission: format_amount(fees),
        reported_fees: format_amount(after.fees),
        fees_match,
        terminal_ready,
    };

    // Reconstructed baseline, not an original chronological event log.
    let mut records = vec![
        encode(&ReplayRecord::new(1, RecordAction::Register(order))).map_err(convert)?,
        event(2, &client_id, OrderEvent::SubmissionStarted)?,
        event(3, &client_id, OrderEvent::Acknowledged)?,
    ];
    if matches!(after.status.as_str(), "CANCELLED" | "EXPIRED") {
        // Existing lifecycle explicitly permits late fills after cancellation.
        records.push(event(4, &client_id, OrderEvent::CancelConfirmed)?);
    }

    let input = RecoveryInput {
        version: 1,
        account_label: claim.portfolio_id().to_owned(),
        capacity: 1,
        client_order_id: claim.client_order_id().to_owned(),
        venue_order_id: claim.venue_order_id().to_owned(),
        instrument: StoredInstrument {
            instrument_id: spec.id().as_str().to_owned(),
            destination_symbol: spec.destination_symbol().to_owned(),
            quantity_atoms: base.atoms(),
            quantity_scale: base.scale(),
            price_atoms: price.atoms(),
            price_scale: price.scale(),
            minimum_lots,
        },
        baseline_records: records,
        source_fills: raw_fills,
    };

    Ok((report, input))
}

/// Publish fresh directory with copied evidence, existing recovery
/// checkpoint and a final manifest. Partial directories are not reused.
pub fn publish_terminal(
    claim: &AcceptedClaim,
    evidence: &VenueEvidence,
    units: &SettlementUnits,
    directory: impl AsRef<Path>,
) -> Result<SettlementAudit, SubmitError> {
    if AcceptedClaim::load(claim.path())? != *claim {
        return Err(failure("accepted claim changed"));
    }
    let (report, input) = prepare(claim, evidence, units)?;
    if !report.terminal_ready {
        return Err(failure("terminal reconciliation is incomplete"));
    }

    let directory = directory.as_ref();
    fs::create_dir(directory).map_err(convert)?;
    evidence.save_new(claim, directory.join("venue-evidence.json"))?;

    publish_checkpoint(directory.join("checkpoint"), &input).map_err(convert)?;
    verify_checkpoint(directory, &input, &report)?;
    write_new(
        &directory.join("TERMINAL.json"),
        &manifest(evidence, units, &report, &input)?,
    )?;

    #[cfg(unix)]
    {
        let parent = directory
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        File::open(parent)
            .and_then(|file| file.sync_all())
            .map_err(convert)?;
    }
    Ok(report)
}

/// Recompute the report and recovery input, then verify checkpoint bytes.
/// No mutation or live API request occurs here.
pub fn recover_terminal(
    claim: &AcceptedClaim,
    directory: impl AsRef<Path>,
) -> Result<SettlementAudit, SubmitError> {
    if AcceptedClaim::load(claim.path())? != *claim {
        return Err(failure("accepted claim changed"));
    }
    let directory = directory.as_ref();
    let saved = read_json(&directory.join("TERMINAL.json"))?;
    let units: SettlementUnits = serde_json::from_value(saved["units"].clone()).map_err(convert)?;
    let evidence = VenueEvidence::load(claim, directory.join("venue-evidence.json"))?;
    let (report, input) = prepare(claim, &evidence, &units)?;

    if !report.terminal_ready || saved != manifest(&evidence, &units, &report, &input)? {
        return Err(failure(
            "terminal record does not match reconstructed evidence",
        ));
    }
    verify_checkpoint(directory, &input, &report)?;
    Ok(report)
}

fn manifest(
    evidence: &VenueEvidence,
    units: &SettlementUnits,
    audit: &SettlementAudit,
    input: &RecoveryInput,
) -> Result<Value, SubmitError> {
    Ok(json!({
        "version": 1,
        "evidence_sha256": hash_value(&evidence.body()?)?,
        "recovery_input_sha256": hash_value(&serde_json::to_value(input).map_err(convert)?)?,
        "units": units,
        "audit": audit
    }))
}

fn verify_checkpoint(
    directory: &Path,
    input: &RecoveryInput,
    report: &SettlementAudit,
) -> Result<(), SubmitError> {
    let checkpoint = directory.join("checkpoint");
    let saved_input = read_json(&checkpoint.join("evidence.json"))?;
    if saved_input != serde_json::to_value(input).map_err(convert)? {
        return Err(failure("checkpoint source differs from terminal evidence"));
    }
    let recovered = recover_checkpoint(checkpoint).map_err(convert)?;
    let expected_status = if report.venue_status == "FILLED" {
        OrderStatus::Filled
    } else {
        OrderStatus::Cancelled
    };

    if recovered.tracked_order.status() != expected_status
        || recovered.tracked_order.filled_lots() != report.recovered_filled_lots
        || recovered.tracked_order.execution_count() != report.unique_fills
    {
        return Err(failure("checkpoint and terminal report disagree"));
    }
    Ok(())
}

fn event(sequence: u64, id: &ClientOrderId, event: OrderEvent) -> Result<String, SubmitError> {
    encode(&ReplayRecord::new(
        sequence,
        RecordAction::Event {
            client_order_id: id.clone(),
            event,
        },
    ))
    .map_err(convert)
}

impl SettlementUnits {
    /// Recover the exact original units without consulting current metadata.
    pub fn from_claim(claim: &AcceptedClaim) -> Result<Self, SubmitError> {
        let instrument = claim
            .historical_instrument()
            .ok_or_else(|| failure("legacy claim requires trusted historical units"))?;
        Ok(Self {
            base_increment: instrument.base_increment.clone(),
            price_increment: instrument.price_increment.clone(),
        })
    }
}

fn journal_units(
    claim: &AcceptedClaim,
    units: &SettlementUnits,
) -> Result<(DecimalIncrement, DecimalIncrement, u64), SubmitError> {
    let base = parse_increment(&units.base_increment).map_err(convert)?;
    let price = parse_increment(&units.price_increment).map_err(convert)?;

    if let Some(instrument) = claim.historical_instrument() {
        let original_base = parse_increment(&instrument.base_increment).map_err(convert)?;
        let original_price = parse_increment(&instrument.price_increment).map_err(convert)?;

        if ExactDecimal::from_units(1, base).map_err(convert)?
            != ExactDecimal::from_units(1, original_base).map_err(convert)?
            || ExactDecimal::from_units(1, price).map_err(convert)?
                != ExactDecimal::from_units(1, original_price).map_err(convert)?
        {
            return Err(failure(
                "settlement units differ from approved historical units",
            ));
        }

        // Preserve the original representation and minimum lot count,
        // even if the caller supplied equivalent decimal spellings.
        return Ok((original_base, original_price, instrument.minimum_lots));
    }

    // Legacy checkpoint reconstruction retains its original policy.
    Ok((base, price, 1))
}

fn count_units(value: &str, increment: DecimalIncrement) -> Result<u64, SubmitError> {
    let value = parse_increment(value).map_err(convert)?;
    let scale = value.scale().max(increment.scale());
    let n = u128::from(value.atoms()) * 10_u128.pow(scale - value.scale());
    let d = u128::from(increment.atoms()) * 10_u128.pow(scale - increment.scale());
    if n % d != 0 {
        return Err(failure(
            "approved order is not an exact multiple of journal units",
        ));
    }
    u64::try_from(n / d).map_err(convert)
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str, SubmitError> {
    value[name]
        .as_str()
        .ok_or_else(|| failure(format!("missing {name}")))
}

// Unsigned 18-place accumulator. No rounding, signed rebates or
// floating-point arithmetic. Unsupported precision fails closed.
fn amount(value: &str) -> Result<u128, SubmitError> {
    let canonical = ExactDecimal::parse(value).map_err(convert)?.to_string();
    let (whole, fraction) = canonical.split_once('.').unwrap_or((&canonical, ""));
    let whole = whole.parse::<u128>().map_err(convert)?;
    let fractional = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u128>().map_err(convert)? * 10_u128.pow(18 - fraction.len() as u32)
    };
    whole
        .checked_mul(10_u128.pow(18))
        .and_then(|n| n.checked_add(fractional))
        .ok_or_else(|| failure("amount overflow"))
}

fn format_amount(atoms: u128) -> String {
    let scale = 10_u128.pow(18);
    format!("{}.{:018}", atoms / scale, atoms % scale)
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

fn convert(error: impl std::fmt::Display) -> SubmitError {
    failure(error.to_string())
}
