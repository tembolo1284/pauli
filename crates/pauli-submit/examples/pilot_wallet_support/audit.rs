use super::{
    Result,
    accounts::Balance,
    amount::{atoms, movement, show},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub binding: Value,
    pub phase: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub usd: Balance,
    pub btc: Balance,
}

impl Snapshot {
    pub fn check(&self, binding: &Value, phase: &str) -> Result<()> {
        let duration = self
            .end_ms
            .checked_sub(self.start_ms)
            .ok_or("clock reversal")?;
        if &self.binding != binding
            || self.phase != phase
            || self.start_ms == 0
            || duration > 15_000
            || self.usd.account_hash == self.btc.account_hash
        {
            return Err("wallet identity, duration or phase mismatch".into());
        }
        self.usd.total()?;
        self.btc.total()?;
        Ok(())
    }
}

pub fn compare(
    before: &Snapshot,
    after: &Snapshot,
    lots: u64,
    unit: &str,
    value: &str,
    fee: &str,
) -> Result<Value> {
    if before.usd.account_hash != after.usd.account_hash
        || before.btc.account_hash != after.btc.account_hash
    {
        return Err("wallet accounts changed".into());
    }
    let increment = atoms(unit)?;
    if increment == 0 {
        return Err("zero BTC increment".into());
    }
    let quantity = increment
        .checked_mul(lots.into())
        .ok_or("quantity overflow")?;
    let debit = atoms(value)?
        .checked_add(atoms(fee)?)
        .ok_or("cash overflow")?;
    let usd = movement(before.usd.total()?, after.usd.total()?, -debit)?;
    let btc = movement(before.btc.total()?, after.btc.total()?, quantity)?;
    let mut holds = false;
    for wallet in [before, after] {
        holds |= atoms(&wallet.usd.held)? != 0 || atoms(&wallet.btc.held)? != 0;
    }
    let cap_ok = debit <= atoms("25")?;
    let matched = usd["matches"] == true && btc["matches"] == true && !holds && cap_ok;
    Ok(json!({
        "status":if matched {"matched"} else {"review"},
        "usd":usd, "btc":btc, "holds_present":holds, "within_cap":cap_ok,
        "debit_with_fees":show(debit), "commission":fee, "gross_value":value
    }))
}
