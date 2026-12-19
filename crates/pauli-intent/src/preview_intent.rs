//! Reconstruct an immutable intent from a checksummed preview record.
//!
//! This is local evidence verification, not authentication, freshness,
//! risk approval, or authorization to send.

use std::path::Path;

use pauli_coinbase::parse_increment;
use pauli_core::instrument::InstrumentSpec;

use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use serde_json::{Value, json};

use crate::evidence::read_verified_record;
use crate::identity::ExecutionIdentity;
use crate::intent::OrderIntent;
use crate::{IntentError, failure};

#[derive(Debug)]
pub struct PreviewIntent {
    intent: OrderIntent,
    record: Value,
}

impl PreviewIntent {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, IntentError> {
        let record = read_verified_record(path.as_ref())?;

        let raw = &record["instrument"];
        let payload = &record["order_payload"];

        let config = &payload["order_configuration"]["limit_limit_gtc"];

        let id = InstrumentId::new(field(raw, "instrument_id")?).map_err(convert)?;

        let spec = InstrumentSpec::new(
            id.clone(),
            field(raw, "product_id")?,
            parse_increment(field(raw, "base_increment")?).map_err(convert)?,
            parse_increment(field(raw, "price_increment")?).map_err(convert)?,
            Quantity::new(count(raw, "minimum_lots")?).map_err(convert)?,
        )
        .map_err(convert)?;

        let quantity = Quantity::new(count(raw, "quantity_lots")?).map_err(convert)?;

        let price = PriceTicks::new(count(raw, "price_ticks")?).map_err(convert)?;

        let side = match field(payload, "side")? {
            "BUY" => Side::Buy,
            "SELL" => Side::Sell,
            _ => {
                return Err(failure("unsupported preview side"));
            }
        };

        let post_only = config["post_only"]
            .as_bool()
            .ok_or_else(|| failure("missing post-only flag"))?;

        let identity = ExecutionIdentity::new(
            field(&record, "proposal_id")?,
            field(&record, "leg_id")?,
            field(payload, "retail_portfolio_id")?,
        )?;

        let order = NewOrder::new(
            ClientOrderId::new(field(payload, "client_order_id")?).map_err(convert)?,
            id,
            side,
            quantity,
            OrderKind::Limit { price },
            TimeInForce::GoodTillCancelled,
        );

        let expected = json!({
            "client_order_id": order.client_order_id().as_str(),
            "product_id": spec.destination_symbol(),
            "side": match side {
                Side::Buy => "BUY",
                Side::Sell => "SELL",
            },
            "retail_portfolio_id": identity.portfolio_id(),
            "order_configuration": {
                "limit_limit_gtc": {
                    "base_size": spec.format_quantity(quantity),
                    "limit_price": spec.format_price(price),
                    "post_only": post_only
                }
            }
        });

        if *payload != expected
            || record["book"]["product_id"].as_str() != Some(spec.destination_symbol())
        {
            return Err(failure(
                "preview payload or book does not match historical units",
            ));
        }

        let intent = OrderIntent::new(identity, order, spec, post_only)?;

        if field(&record, "intent_fingerprint")? != intent.fingerprint().to_string() {
            return Err(failure("reconstructed intent fingerprint differs"));
        }

        Ok(Self { intent, record })
    }

    pub fn intent(&self) -> &OrderIntent {
        &self.intent
    }

    pub fn record(&self) -> &Value {
        &self.record
    }
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str, IntentError> {
    value[name]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| failure(format!("missing {name}")))
}

fn count(value: &Value, name: &str) -> Result<u64, IntentError> {
    value[name]
        .as_u64()
        .ok_or_else(|| failure(format!("missing {name}")))
}

fn convert(error: impl std::fmt::Display) -> IntentError {
    failure(error.to_string())
}
