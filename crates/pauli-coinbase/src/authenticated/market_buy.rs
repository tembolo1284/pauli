//! Quote-only market preview. The CDP key determines the portfolio.
use super::{ReadOnlyClient, failure, ioc::decimal_text, valid_portfolio_id};
use crate::CoinbaseError;
use serde::{Deserialize, Serialize};

#[derive(Serialize, PartialEq, Eq)]
pub struct Probe {
    #[serde(skip)]
    scope: String,
    #[serde(skip)]
    cents: u64,
    product_id: &'static str,
    side: &'static str,
    order_configuration: Config,
}
#[derive(Serialize, PartialEq, Eq)]
struct Config {
    market_market_ioc: Quote,
}
#[derive(Serialize, PartialEq, Eq)]
struct Quote {
    quote_size: &'static str,
}

impl Probe {
    pub fn new(product: &str, cents: u64, scope: &str) -> Result<Self, CoinbaseError> {
        if !valid_portfolio_id(scope) {
            return Err(failure("invalid preview scope"));
        }
        let (product_id, quote_size) = match (product, cents) {
            ("BTC-USD", 4000) => ("BTC-USD", "40.00"),
            ("ETH-USD", 5000) => ("ETH-USD", "50.00"),
            _ => return Err(failure("unsupported diagnostic target")),
        };
        Ok(Self {
            cents,
            scope: scope.into(),
            product_id,
            side: "BUY",
            order_configuration: Config {
                market_market_ioc: Quote { quote_size },
            },
        })
    }

    /// Two explicit test pairs. Keep the principal as local metadata.
    pub fn adjusted(
        product: &str,
        principal: u64,
        wire: u64,
        scope: &str,
    ) -> Result<Self, CoinbaseError> {
        let mut p = Self::new(product, principal, scope)?;
        p.order_configuration.market_market_ioc.quote_size = match (product, wire) {
            ("BTC-USD", 4036) => "40.36",
            ("ETH-USD", 5045) => "50.45",
            _ => return Err(failure("unsupported adjusted preview quote")),
        };
        Ok(p)
    }

    /// Original probes only. Scope and serialized amount must both match.
    pub fn matches(&self, product: &str, cents: u64, scope: &str) -> bool {
        Self::new(product, cents, scope).is_ok_and(|p| p == *self)
    }

    pub fn fixture(&self, bytes: &[u8]) -> Result<Observation<'_>, CoinbaseError> {
        if bytes.len() > super::MAX_RESPONSE_BYTES {
            return Err(failure("oversized fixture"));
        }
        let reply =
            serde_json::from_slice(bytes).map_err(|_| failure("invalid market preview fixture"))?;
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
    pub fn probe(&self) -> &Probe {
        self.probe
    }
    pub fn reply(&self) -> &Reply {
        &self.reply
    }
    pub fn is_fixture(&self) -> bool {
        self.fixture
    }
}

#[derive(Deserialize)]
pub struct Reply {
    #[serde(alias = "errors")]
    pub errs: Vec<String>,
    #[serde(alias = "warnings")]
    pub warning: Vec<String>,
    pub product_id: Option<String>,
    pub side: Option<String>,
    pub is_max: bool,
    pub preview_id: String,
    #[serde(deserialize_with = "decimal_text")]
    pub quote_size: Option<String>,
    #[serde(deserialize_with = "decimal_text")]
    pub base_size: Option<String>,
    #[serde(deserialize_with = "decimal_text")]
    pub est_average_filled_price: Option<String>,
    #[serde(deserialize_with = "decimal_text")]
    pub commission_total: Option<String>,
    #[serde(deserialize_with = "decimal_text")]
    pub order_total: Option<String>,
}

impl ReadOnlyClient {
    /// Shared transport rechecks View-only permissions and exact portfolio.
    pub fn preview_market_buy<'a>(&self, p: &'a Probe) -> Result<Observation<'a>, CoinbaseError> {
        let reply = self.post_preview(&p.scope, p)?;
        Ok(Observation {
            probe: p,
            reply,
            fixture: false,
        })
    }
}
