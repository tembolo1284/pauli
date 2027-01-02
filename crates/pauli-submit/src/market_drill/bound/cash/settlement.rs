//! Synthetic BTC-USD only. No venue or shared risk ledger updates.
use super::*;
use std::collections::BTreeSet;
const FILE: &str = "outcome.json";
const SEAL: &str = "outcome.checkpoint";
pub(super) fn known(name: &std::ffi::OsStr) -> bool {
    name == FILE || name == SEAL
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub enum Status {
    Filled,
    Cancelled,
    Rejected,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fill {
    pub id: u64,
    pub lots: u64,
    pub price_ticks: u64,
    pub fee_cents: u64,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Terminal {
    pub use_tip: String,
    pub client_order_id: String,
    pub status: Status,
    pub fills: Vec<Fill>,
    pub principal_cents: u64,
    pub fees_cents: u64,
    pub usd_after_cents: u64,
    pub btc_after_lots: u64,
}
#[derive(Clone, Copy)]
pub enum Action<'a> {
    Inspect,
    Record(&'a Terminal),
    RecoverAt(&'a str),
}
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub held_cents: u64,
    pub free_cents: u64,
    pub debit_cents: u64,
    pub released_cents: u64,
    pub credited_lots: u64,
    pub tip: String,
}
fn add(a: u64, b: u64) -> R<u64> {
    a.checked_add(b)
        .ok_or_else(|| failure("paper total overflow"))
}
impl Terminal {
    fn check(&self, b: &Balance, r: &Value) -> R<Outcome> {
        let bad = || failure("paper terminal evidence disagrees");
        let client = r["paper_quote"]["client_order_id"]
            .as_str()
            .ok_or_else(bad)?;
        if self.use_tip != b.tip
            || self.client_order_id != client
            || client.is_empty()
            || self.fills.len() > 128
        {
            return Err(bad());
        }
        let start = r["assets"]
            .as_array()
            .and_then(|rows| rows.iter().find(|a| a["product"] == "BTC-USD"))
            .and_then(|a| a["lots"].as_u64())
            .ok_or_else(bad)?;
        let mut ids = BTreeSet::new();
        let (mut lots, mut fees, mut value) = (0u64, 0u64, 0u128);
        for f in &self.fills {
            if f.id == 0 || !ids.insert(f.id) || f.lots == 0 || f.price_ticks == 0 {
                return Err(bad());
            }
            lots = add(lots, f.lots)?;
            fees = add(fees, f.fee_cents)?;
            value = value
                .checked_add(u128::from(f.lots) * u128::from(f.price_ticks))
                .ok_or_else(bad)?;
        }
        let p = self.principal_cents;
        let debit = add(p, fees)?;
        let status_ok = match self.status {
            Status::Filled => p == 4000,
            Status::Cancelled => p < 4000,
            Status::Rejected => self.fills.is_empty(),
        };
        if !status_ok
            || value != u128::from(p) * 100_000_000
            || fees != self.fees_cents
            || fees > WIRE - 4000
            || debit > WIRE
            || lots > r["stress_lots"].as_u64().ok_or_else(bad)?
            || add(start, lots)? != self.btc_after_lots
            || add(self.usd_after_cents, debit)? != b.opening_cents
        {
            return Err(bad());
        }
        let released = b.journal.held_cents.checked_sub(debit).ok_or_else(bad)?;
        if add(b.free_cents, released)? != self.usd_after_cents {
            return Err(bad());
        }
        Ok(Outcome {
            held_cents: 0,
            free_cents: self.usd_after_cents,
            debit_cents: debit,
            released_cents: released,
            credited_lots: lots,
            tip: String::new(),
        })
    }
}

pub struct Closing(Ledger);
impl Closing {
    pub fn open(parent: &Path) -> R<Self> {
        Ledger::lock(parent, false, true).map(Self)
    }
    pub fn inputs(&self) -> R<(Value, Value)> {
        let (a, b) = self.0.inputs()?;
        Ok((a, b.ok_or_else(|| failure("consumed paper hold required"))?))
    }
    pub fn finish(
        self,
        first: Observation<'_>,
        next: Observation<'_>,
        used: &str,
        action: Action<'_>,
    ) -> R<Outcome> {
        let r = next.risk.clone();
        let b = self.0.apply_locked(first, Some(next), Step::Recover)?;
        if b.tip != used {
            return Err(failure("wrong use checkpoint"));
        }
        let saved = self.0.pair(FILE, SEAL)?;
        let path = self.0.root.join(FILE);
        let seal = self.0.root.join(SEAL);
        let input = match action {
            Action::Record(t) => Some(t.clone()),
            _ if saved => Some(
                serde_json::from_value::<Terminal>(crate::read_json(&path)?["terminal"].clone())
                    .map_err(err)?,
            ),
            _ => None,
        };
        let out = if let Some(t) = input {
            let mut result = t.check(&b, &r)?;
            let body = json!({"schema":"pauli.paper-btc-outcome.v1","parent":used,"sequence":3,
                "terminal":t,"free_cents":result.free_cents,"held_cents":0,
                "debit_cents":result.debit_cents,"released_cents":result.released_cents,
                "credited_lots":result.credited_lots,"trading_authorized":false,
                "submission_requests":0,"riskrt_ledger_updated":false});
            result.tip = hash_value(&body)?;
            let record = envelope(body)?;
            let cp = json!({"schema":"pauli.paper-btc-outcome-checkpoint.v1","parent":used,
                "sequence":3,"record":result.tip});
            if !saved {
                let size = serde_json::to_vec_pretty(&record).map_err(err)?.len();
                if size > crate::MAX_FILE_BYTES {
                    return Err(failure("oversized outcome"));
                }
                write_new(&path, &record)?;
                write_new(&seal, &cp)?;
            }
            verify(&path, &record)?;
            verify(&seal, &cp)?;
            result
        } else {
            Outcome {
                held_cents: b.journal.held_cents,
                free_cents: b.free_cents,
                debit_cents: 0,
                released_cents: 0,
                credited_lots: 0,
                tip: b.tip,
            }
        };
        if matches!(action,Action::RecoverAt(t) if t!=out.tip.as_str()) {
            return Err(failure("outcome checkpoint mismatch"));
        }
        Ok(out)
    }
}
