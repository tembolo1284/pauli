//! Restricted, preview-only BTC-USD spot sell request.

use pauli_core::{PriceTicks, Quantity, instrument::InstrumentSpec};
use serde::{Deserialize, Serialize};

use super::{OrderPreview, ReadOnlyClient, failure, ioc::decimal_text, valid_portfolio_id};
use crate::CoinbaseError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SellPreviewKind {
    Passive,
    Ioc,
}

#[derive(Debug, Serialize)]
pub struct SellPreviewRequest {
    product_id: &'static str,
    side: &'static str,
    retail_portfolio_id: String,
    order_configuration: Configuration,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Configuration {
    LimitLimitGtc {
        base_size: String,
        limit_price: String,
        post_only: bool,
    },
    SorLimitIoc {
        base_size: String,
        limit_price: String,
    },
}

impl SellPreviewRequest {
    pub fn new(
        spec: &InstrumentSpec,
        quantity: Quantity,
        price: PriceTicks,
        portfolio: &str,
        kind: SellPreviewKind,
    ) -> Result<Self, CoinbaseError> {
        if spec.id().as_str() != "CRYPTO:SPOT:BTC:USD"
            || spec.destination_symbol() != "BTC-USD"
            || spec.quantity_increment() != crate::parse_increment("0.00000001")?
            || spec.price_increment() != crate::parse_increment("0.01")?
            || quantity.lots() < spec.minimum_quantity().lots()
            || !valid_portfolio_id(portfolio)
        {
            return Err(failure("expected scoped BTC-USD spot sell preview"));
        }
        let base_size = spec.format_quantity(quantity);
        let limit_price = spec.format_price(price);
        let order_configuration = match kind {
            SellPreviewKind::Passive => Configuration::LimitLimitGtc {
                base_size,
                limit_price,
                post_only: true,
            },
            SellPreviewKind::Ioc => Configuration::SorLimitIoc {
                base_size,
                limit_price,
            },
        };
        Ok(Self {
            product_id: "BTC-USD",
            side: "SELL",
            retail_portfolio_id: portfolio.to_owned(),
            order_configuration,
        })
    }
}

/// Selected response fields. Neither deserializing nor checking them
/// establishes that the response came from an authenticated venue.
#[derive(Debug, Serialize, Deserialize)]
pub struct SellPreviewResponse {
    #[serde(flatten)]
    pub preview: OrderPreview,

    #[serde(default, deserialize_with = "decimal_text")]
    pub base_size: Option<String>,

    #[serde(default, deserialize_with = "decimal_text")]
    pub quote_size: Option<String>,

    #[serde(default, deserialize_with = "decimal_text")]
    pub est_average_filled_price: Option<String>,
}

impl ReadOnlyClient {
    pub fn preview_spot_sell(
        &self,
        request: &SellPreviewRequest,
    ) -> Result<SellPreviewResponse, CoinbaseError> {
        // The shared preview transport checks View-only scope again.
        self.post_preview(&request.retail_portfolio_id, request)
    }
}
