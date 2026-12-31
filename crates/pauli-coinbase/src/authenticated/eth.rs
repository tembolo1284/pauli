//! ETH-USD preview-only request. No submission conversion or order ID.
use pauli_core::{PriceTicks, Quantity};
use serde::{Deserialize, Serialize};

use super::{ReadOnlyClient, failure, ioc::decimal_text, valid_portfolio_id};
use crate::{CoinbaseError, PublicProduct};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EthPreviewKind {
    PassiveBuy,
    IocBuy,
    PassiveSell,
    IocSell,
}

impl EthPreviewKind {
    pub const fn is_buy(self) -> bool {
        matches!(self, Self::PassiveBuy | Self::IocBuy)
    }

    pub const fn is_passive(self) -> bool {
        matches!(self, Self::PassiveBuy | Self::PassiveSell)
    }
}

#[derive(Debug, Serialize)]
pub struct EthPreviewRequest {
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

impl EthPreviewRequest {
    pub fn new(
        public: &PublicProduct,
        quantity: Quantity,
        price: PriceTicks,
        portfolio: &str,
        kind: EthPreviewKind,
    ) -> Result<Self, CoinbaseError> {
        if public.product_id != "ETH-USD"
            || public.product_type != "SPOT"
            || public.base_currency_id != "ETH"
            || public.quote_currency_id != "USD"
            || public.status != "online"
            || public.is_disabled
            || public.trading_disabled
            || public.cancel_only
            || (!kind.is_passive() && (public.limit_only || public.post_only))
            || !valid_portfolio_id(portfolio)
        {
            return Err(failure("expected scoped, enabled ETH-USD preview"));
        }
        let spec = public.instrument_spec()?;
        if quantity.lots() < spec.minimum_quantity().lots() {
            return Err(failure("ETH preview quantity below minimum"));
        }
        let base_size = spec.format_quantity(quantity);
        let limit_price = spec.format_price(price);
        let order_configuration = if kind.is_passive() {
            Configuration::LimitLimitGtc {
                base_size,
                limit_price,
                post_only: true,
            }
        } else {
            Configuration::SorLimitIoc {
                base_size,
                limit_price,
            }
        };
        Ok(Self {
            product_id: "ETH-USD",
            side: if kind.is_buy() { "BUY" } else { "SELL" },
            retail_portfolio_id: portfolio.to_owned(),
            order_configuration,
        })
    }
}

/// Preserve original fixed decimal digits, even for JSON numeric tokens.
/// Missing errors or warnings are not interpreted as a clean response.
#[derive(Debug, Serialize, Deserialize)]
pub struct EthPreviewResponse {
    pub errs: Vec<String>,
    pub warning: Vec<String>,
    pub preview_id: Option<String>,
    #[serde(default, deserialize_with = "decimal_text")]
    pub base_size: Option<String>,
    #[serde(default, deserialize_with = "decimal_text")]
    pub quote_size: Option<String>,
    #[serde(default, deserialize_with = "decimal_text")]
    pub est_average_filled_price: Option<String>,
    #[serde(default, deserialize_with = "decimal_text")]
    pub order_total: Option<String>,
    #[serde(default, deserialize_with = "decimal_text")]
    pub commission_total: Option<String>,
}

impl ReadOnlyClient {
    pub fn preview_eth_spot(
        &self,
        request: &EthPreviewRequest,
    ) -> Result<EthPreviewResponse, CoinbaseError> {
        // Shared transport checks View-only permission and exact key portfolio
        // immediately before POST /orders/preview. No other POST is exposed.
        self.post_preview(&request.retail_portfolio_id, request)
    }
}
