use super::{Result, accounts::select, audit::Snapshot};
use pauli_coinbase::{PublicClient, authenticated::ReadOnlyClient};
use pauli_submit::now_millis;
use serde_json::Value;
use std::time::{Duration, Instant};

pub fn collect(binding: Value, phase: &str) -> Result<Snapshot> {
    let client = ReadOnlyClient::from_env_file(".env_dev")?;
    let public = PublicClient::new()?;
    let timer = Instant::now();
    let start_ms = now_millis()?;
    let data = client.collect_snapshot(&public, "BTC-USD")?;
    let end_ms = now_millis()?;
    data.validate_scope()?;
    let portfolio = &data.permissions.portfolio_uuid;
    if binding["portfolio"] != portfolio.as_str() || timer.elapsed() > Duration::from_secs(15) {
        return Err("unexpected portfolio or slow balance collection".into());
    }
    let result = Snapshot {
        usd: select(&data.accounts, portfolio, "USD")?,
        btc: select(&data.accounts, portfolio, "BTC")?,
        phase: phase.into(),
        start_ms,
        end_ms,
        binding,
    };
    result.check(&result.binding, phase)?;
    Ok(result)
}
