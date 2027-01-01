//! View-only, base-sized spot sell previews. Portfolio stays local.
use super::{ReadOnlyClient, failure, market_buy::Reply, valid_portfolio_id};
use crate::{CoinbaseError, snapshots::ObservedProduct};
use pauli_core::{PriceTicks, Quantity};
use serde::Serialize;

#[derive(Serialize)]
pub struct Probe {
    #[serde(skip)]
    scope: String,
    product_id: String,
    side: &'static str,
    order_configuration: Config,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Config {
    MarketMarketIoc {
        base_size: String,
    },
    LimitLimitGtc {
        base_size: String,
        limit_price: String,
        post_only: bool,
    },
}

impl Probe {
    /// Wire shape only. Planning checks notional, book and free inventory.
    pub fn new(
        r: &ObservedProduct,
        qty: Quantity,
        limit: Option<PriceTicks>,
        scope: &str,
    ) -> Result<Self, CoinbaseError> {
        let p = &r.product;
        let spec = p.instrument_spec()?;
        if !matches!(p.product_id.as_str(), "BTC-USD" | "ETH-USD")
            || !valid_portfolio_id(scope)
            || p.status != "online"
            || p.is_disabled
            || p.cancel_only
            || p.trading_disabled
            || r.view_only
            || r.auction_mode
            || qty.lots() < spec.minimum_quantity().lots()
            || (limit.is_none() && (p.limit_only || p.post_only))
        {
            return Err(failure("ineligible sized sell preview"));
        }
        let base_size = spec.format_quantity(qty);
        let order_configuration = match limit {
            None => Config::MarketMarketIoc { base_size },
            Some(price) => Config::LimitLimitGtc {
                base_size,
                limit_price: spec.format_price(price),
                post_only: true,
            },
        };
        Ok(Self {
            scope: scope.into(),
            product_id: p.product_id.clone(),
            side: "SELL",
            order_configuration,
        })
    }

    pub fn fixture(&self, bytes: &[u8]) -> Result<Observation<'_>, CoinbaseError> {
        if bytes.len() > super::MAX_RESPONSE_BYTES {
            return Err(failure("oversized sell fixture"));
        }
        let reply = serde_json::from_slice(bytes).map_err(|_| failure("invalid sell fixture"))?;
        Ok(Observation {
            probe: self,
            reply,
            fixture: true,
        })
    }
}

pub struct Observation<'a> {
    probe: &'a Probe,
    reply: Reply,
    fixture: bool,
}
impl Observation<'_> {
    /// Even identical wire bodies from different decisions are not interchangeable.
    pub fn reply_for(&self, probe: &Probe) -> Option<&Reply> {
        std::ptr::eq(self.probe, probe).then_some(&self.reply)
    }
    pub fn is_fixture(&self) -> bool {
        self.fixture
    }
}

impl ReadOnlyClient {
    pub fn preview_sized_sell<'a>(&self, p: &'a Probe) -> Result<Observation<'a>, CoinbaseError> {
        let reply = self.post_preview(&p.scope, p)?;
        Ok(Observation {
            probe: p,
            reply,
            fixture: false,
        })
    }
}
