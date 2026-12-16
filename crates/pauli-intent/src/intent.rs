//! Immutable intent and deterministic approval fingerprint.
//!
//! The fingerprint binds proposal, leg, portfolio, destination,
//! order fields, numeric units and post-only behavior.

use std::fmt;

use pauli_core::NewOrder;
use pauli_core::codec::encode;
use pauli_core::instrument::InstrumentSpec;
use pauli_core::replay::{RecordAction, ReplayRecord};
use sha2::{Digest, Sha256};

use crate::identity::ExecutionIdentity;
use crate::{IntentError, failure};

const DESTINATION: &str = "coinbase-spot";
const FINGERPRINT_VERSION: &str = "pauli-intent-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IntentFingerprint([u8; 32]);

impl fmt::Display for IntentFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }

        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct OrderIntent {
    identity: ExecutionIdentity,
    order: NewOrder,
    instrument: InstrumentSpec,
    post_only: bool,
    fingerprint: IntentFingerprint,
}

impl OrderIntent {
    pub fn new(
        identity: ExecutionIdentity,
        order: NewOrder,
        instrument: InstrumentSpec,
        post_only: bool,
    ) -> Result<Self, IntentError> {
        instrument
            .validate_order(&order)
            .map_err(|error| failure(error.to_string()))?;

        // This initial destination supports canonical BASE-QUOTE symbols.
        let product = instrument.destination_symbol();

        let (base, quote) = product
            .split_once('-')
            .ok_or_else(|| failure("expected BASE-QUOTE destination symbol"))?;

        let valid_currency = |value: &str| {
            !value.is_empty()
                && value.len() <= 32
                && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
        };

        if !valid_currency(base) || !valid_currency(quote) {
            return Err(failure("invalid destination product symbol"));
        }

        let canonical = format!("CRYPTO:SPOT:{base}:{quote}");

        if instrument.id().as_str() != canonical {
            return Err(failure(
                "internal instrument and destination symbol disagree",
            ));
        }

        let order_record = encode(&ReplayRecord::new(1, RecordAction::Register(order.clone())))
            .map_err(|error| failure(error.to_string()))?;

        let mut hash = Sha256::new();

        for value in [
            FINGERPRINT_VERSION,
            DESTINATION,
            identity.proposal_id().as_str(),
            identity.leg_id().as_str(),
            identity.portfolio_id(),
            instrument.id().as_str(),
            instrument.destination_symbol(),
            order_record.as_str(),
        ] {
            put_text(&mut hash, value);
        }

        hash.update(instrument.quantity_increment().atoms().to_be_bytes());
        hash.update(instrument.quantity_increment().scale().to_be_bytes());
        hash.update(instrument.price_increment().atoms().to_be_bytes());
        hash.update(instrument.price_increment().scale().to_be_bytes());
        hash.update(instrument.minimum_quantity().lots().to_be_bytes());
        hash.update([u8::from(post_only)]);

        let fingerprint = IntentFingerprint(hash.finalize().into());

        Ok(Self {
            identity,
            order,
            instrument,
            post_only,
            fingerprint,
        })
    }

    pub fn identity(&self) -> &ExecutionIdentity {
        &self.identity
    }

    pub fn order(&self) -> &NewOrder {
        &self.order
    }

    pub fn instrument(&self) -> &InstrumentSpec {
        &self.instrument
    }

    pub fn post_only(&self) -> bool {
        self.post_only
    }

    pub fn fingerprint(&self) -> IntentFingerprint {
        self.fingerprint
    }

    pub fn destination(&self) -> &'static str {
        DESTINATION
    }
}

fn put_text(hash: &mut Sha256, value: &str) {
    hash.update((value.len() as u64).to_be_bytes());
    hash.update(value.as_bytes());
}
