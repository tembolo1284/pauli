//! A checked request body and response identity. No authority or transport.
use crate::{
    SubmitError, failure,
    transport::{HttpReply, TransportFailure},
};
use pauli_coinbase::{
    authenticated::market_buy::Observation,
    submission::{SubmissionExpectation, SubmissionOutcome, UncertainReason, classify_response},
};
use pauli_core::{ClientOrderId, Side};
use pauli_intent::{market::spot_policy::market_buy::MarketBuy, spot_contract::SpotProduct};
use serde_json::{Value, json};

pub struct Request {
    body: Value,
    scope: String,
    fixture: bool,
    expected: SubmissionExpectation,
}
impl Request {
    pub fn checked(
        plan: &MarketBuy,
        scope: &str,
        o: &Observation<'_>,
        id: ClientOrderId,
    ) -> Result<Self, SubmitError> {
        if plan.product() != SpotProduct::Btc
            || plan.principal_cents() != 4000
            || plan.modeled_debit_cents() != 4040
            || o.is_fixture() != (scope == crate::market_drill::SCOPE)
        {
            return Err(failure("unsupported BTC terms or evidence source"));
        }
        plan.diagnose_adjusted(scope, 4036, o)
            .map_err(|_| failure("BTC preview mismatch"))?;
        let mut body =
            serde_json::to_value(o.probe()).map_err(|_| failure("cannot encode BTC preview"))?;
        if body
            != json!({"product_id":"BTC-USD","side":"BUY",
      "order_configuration":{"market_market_ioc":{"quote_size":"40.36"}}})
        {
            return Err(failure("unexpected market configuration"));
        }
        body["preview_id"] = json!(o.reply().preview_id);
        body["client_order_id"] = json!(id.as_str());
        let expected = SubmissionExpectation::new(id, "BTC-USD", Side::Buy)
            .map_err(|_| failure("invalid BTC response identity"))?;
        Ok(Self {
            body,
            scope: scope.into(),
            fixture: o.is_fixture(),
            expected,
        })
    }
    pub fn body(&self) -> &Value {
        &self.body
    }
    pub fn scope(&self) -> &str {
        &self.scope
    }
    pub fn is_fixture(&self) -> bool {
        self.fixture
    }
    /// Preserve the exact synthetic request before any response classification.
    pub fn record_fixture(
        &self,
        root: &std::path::Path,
        tip: &str,
        at: u64,
    ) -> Result<(), SubmitError> {
        if !self.fixture
            || at == 0
            || tip.len() != 64
            || !tip.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(failure("invalid fixture marker"));
        }
        crate::write_new(
            &root.join("btc-paper-attempt.json"),
            &json!({
             "schema":"pauli.paper-btc-attempt.v1","request":self.body,"scope":self.scope,
             "used_tip":tip,"at_ms":at,"submission_requests":0,"trading_authorized":false
            }),
        )
    }
    pub fn classify(&self, reply: Result<HttpReply, TransportFailure>) -> SubmissionOutcome {
        match reply {
            Ok(r) => classify_response(&self.expected, r.status, &r.body),
            Err(_) => SubmissionOutcome::Uncertain(UncertainReason::TransportFailure),
        }
    }
}
