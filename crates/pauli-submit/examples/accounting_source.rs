//! Reconstruct completed execution and wallet evidence under one local lease.
//! No credential loading, capture, submission, cancellation or posting.

#[path = "pilot_wallet_support/accounts.rs"]
#[allow(dead_code)]
mod accounts;
#[path = "pilot_wallet_support/amount.rs"]
mod amount;
#[path = "pilot_wallet_support/audit.rs"]
mod audit;
#[path = "pilot_posttrade_support/context.rs"]
#[allow(dead_code)]
mod context;
#[path = "execution_export_support/normalize.rs"]
mod normalize;
#[path = "pilot_wallet_support/proof.rs"]
#[allow(dead_code)]
mod proof;
#[path = "execution_export_support/schema.rs"]
mod schema;
#[path = "execution_export_support/source.rs"]
#[allow(dead_code)]
mod source;
#[path = "execution_export_support/storage.rs"]
#[allow(dead_code)]
mod storage;
#[path = "accounting_source_support/wallet.rs"]
mod wallet;

use pauli_submit::plan::PlanMode;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn regular(path: &str) -> Result<PathBuf> {
    let p = Path::new(path);
    if !fs::symlink_metadata(p)?.is_file() {
        return Err("original regular evidence required".into());
    }
    Ok(p.canonicalize()?)
}

fn directory(path: &str) -> Result<PathBuf> {
    let p = Path::new(path);
    if !fs::symlink_metadata(p)?.is_dir() {
        return Err("original lock directory required".into());
    }
    Ok(p.canonicalize()?)
}

fn live_paths(attempt: &Path, locks: &Path, before: &Path, after: &Path) -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let claims = root.join("artifacts/coinbase-live/claims");
    let live_locks = root.join("artifacts/coinbase-live/locks");
    let wallets = root.join("artifacts/coinbase-pilot-wallet");
    let run = before.parent().ok_or("missing wallet run")?;
    let observation = after.parent().ok_or("missing observation directory")?;
    if std::env::current_dir()? != root
        || claims.canonicalize()? != claims
        || live_locks.canonicalize()? != live_locks
        || wallets.canonicalize()? != wallets
        || attempt.parent() != Some(claims.as_path())
        || locks != live_locks
        || run.parent() != Some(wallets.as_path())
        || !run
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with("run-"))
        || observation.parent() != Some(run)
        || !observation
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with("observation-"))
        || before.file_name().and_then(|s| s.to_str()) != Some("before.json")
        || after.file_name().and_then(|s| s.to_str()) != Some("after.json")
    {
        return Err("original canonical live state and wallet observation required".into());
    }
    Ok(())
}

fn run(args: &[String]) -> Result<Value> {
    let [mode, attempt, locks, before, after] = args else {
        return Err("expected MODE ATTEMPT LOCK_DIR BEFORE AFTER".into());
    };
    let expected = match mode.as_str() {
        "OfflineOnly" => PlanMode::OfflineOnly,
        "SupervisedLive" => PlanMode::SupervisedLive,
        _ => return Err("explicit execution mode required".into()),
    };
    let attempt = regular(attempt)?;
    let locks = directory(locks)?;
    let before = regular(before)?;
    let after = regular(after)?;
    let claims = attempt.parent().ok_or("missing claim parent")?;
    if locks.starts_with(claims) || claims.starts_with(&locks) || before == after {
        return Err("independent source paths required".into());
    }
    if expected == PlanMode::SupervisedLive {
        live_paths(&attempt, &locks, &before, &after)?;
    }

    let identity = pauli_submit::inspection::inspect_attempt(&attempt)?;
    if identity.mode != expected {
        return Err("execution mode mismatch".into());
    }

    let context = context::Context::load(&attempt, &locks)?;
    let claim = context.accepted()?;
    if claim.mode() != expected {
        return Err("execution mode changed".into());
    }

    let first = wallet::Observation::load(&before)?;
    let last = wallet::Observation::load(&after)?;
    let body = source::completed_body(&claim, context.lease())?;
    let report = proof::reconcile(&context, &first.snapshot, Some(&last.snapshot))?;
    if report["wallet"]["status"] != "matched" {
        return Err("wallet comparison requires review".into());
    }

    // Both original verifiers run while the same portfolio lease is held.
    if source::completed_body(&claim, context.lease())? != body {
        return Err("completed execution changed during wallet comparison".into());
    }
    first.unchanged(&before)?;
    last.unchanged(&after)?;

    Ok(json!({
        "schema": "pauli.accounting-source.v1",
        "export": schema::envelope(body)?,
        "observations": {
            "before": first.evidence(),
            "after": last.evidence()
        },
        "wallet_report": report
    }))
}

fn main() -> Result<()> {
    println!("{}", run(&std::env::args().skip(1).collect::<Vec<_>>())?);
    Ok(())
}
