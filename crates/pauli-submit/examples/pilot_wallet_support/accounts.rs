use super::{Result, amount::atoms};
use pauli_coinbase::snapshots::ScopedAccount;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Balance {
    pub account_hash: String,
    pub available: String,
    pub held: String,
}

impl Balance {
    pub fn total(&self) -> Result<i128> {
        if self.account_hash.len() != 64
            || !self.account_hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("invalid account reference".into());
        }
        atoms(&self.available)?
            .checked_add(atoms(&self.held)?)
            .ok_or_else(|| "wallet total overflow".into())
    }
}

pub fn select(rows: &[ScopedAccount], portfolio: &str, currency: &str) -> Result<Balance> {
    let mut found = rows.iter().filter(|a| a.currency == currency);
    let a = found.next().ok_or("missing wallet account")?;
    if found.next().is_some()
        || !a.active
        || !a.ready
        || a.uuid.is_empty()
        || a.retail_portfolio_id != portfolio
        || a.hold.currency != currency
        || a.available_balance.currency != currency
    {
        return Err("ambiguous, inactive or mis-scoped wallet account".into());
    }
    let balance = Balance {
        account_hash: format!("{:x}", Sha256::digest(a.uuid.as_bytes())),
        available: a.available_balance.value.clone(),
        held: a.hold.value.clone(),
    };
    balance.total()?;
    Ok(balance)
}
