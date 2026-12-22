//! Read-only wallet observations and local replay.
#[path = "pilot_wallet_support/accounts.rs"]
mod accounts;
#[path = "pilot_wallet_support/amount.rs"]
mod amount;
#[path = "pilot_wallet_support/audit.rs"]
mod audit;
#[path = "pilot_wallet_support/capture.rs"]
mod capture;
#[allow(dead_code)]
#[path = "pilot_posttrade_support/context.rs"]
mod context;
#[path = "pilot_wallet_support/proof.rs"]
mod proof;

use context::Context;
use pauli_submit::{account_lock::PortfolioLease, now_millis, pilot::PilotReview, plan::PlanMode};
use serde_json::Value;
use std::path::Path;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn run(args: &[String]) -> Result<Value> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let state = root.join("artifacts/coinbase-live");
    let claims = state.join("claims");
    let locks = state.join("locks");
    if let [op, attempt, dir, first, last] = args {
        if op != "drill" {
            return Err("expected drill".into());
        }
        let c = Context::load(Path::new(attempt), Path::new(dir))?;
        if c.inspection.mode != PlanMode::OfflineOnly {
            return Err("fictional state only".into());
        }
        return proof::reconcile(&c, &proof::snapshot(first)?, Some(&proof::snapshot(last)?));
    }
    if std::env::current_dir()? != root
        || claims.canonicalize()? != claims
        || locks.canonicalize()? != locks
    {
        return Err("use original checkout and canonical state".into());
    }
    if let [op, preview] = args {
        if op != "before" {
            return Err("expected before".into());
        }
        let r = PilotReview::load(preview, "BTC-USD", "25.00", now_millis()?)?;
        let lease = PortfolioLease::acquire(&locks, r.plan().portfolio_id())?;
        r.check_local_admission(&claims, &lease, now_millis()?)?;
        let b = capture::collect(proof::binding(r.plan(), "view-only")?, "before")?;
        r.retained_cost().check_available(&b.usd.available)?;
        r.validate(now_millis()?)?;
        return Ok(serde_json::to_value(b)?);
    }
    let [op, attempt, first, rest @ ..] = args else {
        return Err("missing wallet arguments".into());
    };
    let path = Path::new(attempt);
    if path.canonicalize()?.parent() != Some(&claims) {
        return Err("wrong claim directory".into());
    }
    let c = Context::load(path, &locks)?;
    if c.inspection.mode != PlanMode::SupervisedLive {
        return Err("original live attempt required".into());
    }
    let before = proof::snapshot(first)?;
    match (op.as_str(), rest) {
        ("after", []) => {
            let key = proof::reconcile(&c, &before, None)?;
            Ok(serde_json::to_value(capture::collect(key, "after")?)?)
        }
        ("verify", [last]) => proof::reconcile(&c, &before, Some(&proof::snapshot(last)?)),
        _ => Err("unknown wallet action".into()),
    }
}

fn main() -> Result<()> {
    println!("{}", run(&std::env::args().skip(1).collect::<Vec<_>>())?);
    Ok(())
}
