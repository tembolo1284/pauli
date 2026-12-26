//! Typed BTC-USD buy preview. No conversion to the submission model.

use super::{OrderPreview, ReadOnlyClient, failure, valid_portfolio_id};
use crate::CoinbaseError;
use pauli_core::instrument::InstrumentSpec;
use pauli_core::{NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
pub struct IocPayload {
    client_order_id: String,

    #[serde(flatten)]
    request: Request,
}

#[derive(Debug, Serialize)]
struct Request {
    product_id: &'static str,
    side: &'static str,
    retail_portfolio_id: String,
    order_configuration: Configuration,
}

#[derive(Debug, Serialize)]
struct Configuration {
    sor_limit_ioc: Limit,
}

#[derive(Debug, Serialize)]
struct Limit {
    base_size: String,
    limit_price: String,
}

impl IocPayload {
    pub fn new(
        order: &NewOrder,
        spec: &InstrumentSpec,
        portfolio: &str,
        post_only: bool,
    ) -> Result<Self, CoinbaseError> {
        spec.validate_order(order).map_err(crate::invalid)?;

        let OrderKind::Limit { price } = order.kind() else {
            return Err(failure("IOC preview requires a limit"));
        };

        if spec.id().as_str() != "CRYPTO:SPOT:BTC:USD"
            || spec.destination_symbol() != "BTC-USD"
            || order.side() != Side::Buy
            || order.time_in_force() != TimeInForce::ImmediateOrCancel
            || post_only
            || !valid_portfolio_id(portfolio)
        {
            return Err(failure("expected a scoped BTC-USD IOC limit buy"));
        }

        let sor_limit_ioc = Limit {
            base_size: spec.format_quantity(order.quantity()),
            limit_price: spec.format_price(price),
        };

        Ok(Self {
            client_order_id: order.client_order_id().to_string(),
            request: Request {
                product_id: "BTC-USD",
                side: "BUY",
                retail_portfolio_id: portfolio.to_owned(),
                order_configuration: Configuration { sor_limit_ioc },
            },
        })
    }

    pub fn portfolio_id(&self) -> &str {
        &self.request.retail_portfolio_id
    }

    pub fn preview_body(&self) -> &impl Serialize {
        &self.request
    }
}

/// A preview-only request: no order ID, submission conversion or deserialization.
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct IocPreviewRequest(Request);

impl IocPreviewRequest {
    pub fn new(
        spec: &InstrumentSpec,
        quantity: Quantity,
        price: PriceTicks,
        portfolio: &str,
    ) -> Result<Self, CoinbaseError> {
        if spec.id().as_str() != "CRYPTO:SPOT:BTC:USD"
            || spec.destination_symbol() != "BTC-USD"
            || quantity.lots() < spec.minimum_quantity().lots()
            || !valid_portfolio_id(portfolio)
        {
            return Err(failure("expected scoped BTC-USD IOC buy preview"));
        }
        Ok(Self(Request {
            product_id: "BTC-USD",
            side: "BUY",
            retail_portfolio_id: portfolio.to_owned(),
            order_configuration: Configuration {
                sor_limit_ioc: Limit {
                    base_size: spec.format_quantity(quantity),
                    limit_price: spec.format_price(price),
                },
            },
        }))
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct IocResponse {
    #[serde(flatten)]
    pub preview: OrderPreview,

    #[serde(default, deserialize_with = "decimal_text")]
    pub base_size: Option<String>,

    #[serde(default, deserialize_with = "decimal_text")]
    pub est_average_filled_price: Option<String>,
}

// Preserve the original decimal digits for both JSON numbers and strings.
pub(super) fn decimal_text<'de, T: serde::Deserializer<'de>>(
    d: T,
) -> Result<Option<String>, T::Error> {
    let Some(raw) = Option::<Box<serde_json::value::RawValue>>::deserialize(d)? else {
        return Ok(None);
    };

    let s = raw.get();

    if s.starts_with('"') {
        serde_json::from_str(s)
            .map(Some)
            .map_err(serde::de::Error::custom)
    } else if s.as_bytes()[0].is_ascii_digit() {
        Ok(Some(s.to_owned()))
    } else {
        Err(serde::de::Error::custom("expected unsigned decimal"))
    }
}

impl ReadOnlyClient {
    pub fn preview_ioc_buy(
        &self,
        request: &IocPreviewRequest,
    ) -> Result<IocResponse, CoinbaseError> {
        self.post_preview(&request.0.retail_portfolio_id, request)
    }

    pub fn preview_ioc(&self, order: &IocPayload) -> Result<IocResponse, CoinbaseError> {
        self.post_preview(order.portfolio_id(), order.preview_body())
    }
}
