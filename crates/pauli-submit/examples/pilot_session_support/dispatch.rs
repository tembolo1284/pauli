#[path = "diagnostic.rs"]
pub mod diagnostic;

use super::{Result, audit::Snapshot, capture, files, gate, pilot_prompt};
use pauli_coinbase::submission::SubmissionOutcome;
use pauli_submit::execution::ExecutionDisposition;
use pauli_submit::live::execute_budgeted_live_once_guarded;
use pauli_submit::plan::{PlanDraft, PlanMode};
use pilot_prompt::clock::Clock;
use std::io::{self, Write};
use std::path::Path;

pub fn line(plan: &PlanDraft) -> String {
    let action = match plan.mode() {
        PlanMode::OfflineOnly => "PRACTICE SEND",
        PlanMode::SupervisedLive => "SEND ONCE",
    };
    format!("{action} {}", plan.digest())
}

pub fn confirm(plan: &PlanDraft, before: &Snapshot, clock: &mut Clock) -> Result<u64> {
    let expiry = plan.expires_at_ms();
    let (now, _, left) = clock.sample(expiry)?;
    plan.validate(now)?;
    let line = line(plan);
    println!(
        "{:?} | BTC-USD | modeled cap 25.00 USD | {left} ms remaining",
        plan.mode()
    );
    println!("{:#}", plan.payload());
    print!("Enter the exact line to continue:\n{line}\nConfirmation: ");
    io::stdout().flush()?;
    let (_, start, _) = clock.sample(expiry)?;
    pilot_prompt::exact(io::stdin().lock(), &line)?;
    let (_, end, _) = clock.sample(expiry)?;
    let fresh = capture::collect(before.binding.clone(), "preflight")?;
    gate::unchanged(before, &fresh)?;
    plan.validate(clock.sample(expiry)?.0)?;
    Ok(end - start)
}

pub fn send(dir: &Path, claims: &Path, locks: &Path) -> Result<()> {
    let decision = files::load(dir, "decision.json")?;
    let (a, before) = gate::approved(dir, &decision, pauli_submit::now_millis()?)?;
    let expiry = a.plan().expires_at_ms();
    let raw = &decision["approval"];
    let start = raw["plan"]["created_at_ms"]
        .as_u64()
        .ok_or("missing draft time")?;
    let saved = raw["approved_at_ms"]
        .as_u64()
        .ok_or("missing approval time")?;
    let (mut clock, _) = Clock::restore(
        serde_json::from_value(decision["clock"].clone())?,
        start,
        saved,
        expiry,
    )?;
    println!("LIVE ORDER. This can transmit one real Coinbase buy.");
    confirm(a.plan(), &before, &mut clock)?;
    if files::load(dir, "decision.json")? != decision {
        return Err("decision changed".into());
    }
    gate::approved(dir, &decision, clock.sample(expiry)?.0)?;
    let original = dir.join("approved.json");
    a.save_new(&original)?;
    println!("Original approval: {}", original.display());
    io::stdout().flush()?;
    a.validate(clock.sample(expiry)?.0)?;
    let digest = a.plan().digest().to_owned();
    let client = a.plan().client_order_id().to_owned();
    let receipt = execute_budgeted_live_once_guarded(
        a,
        ".env_dev",
        claims,
        locks,
        || clock.sample(expiry).map(|_| ()).map_err(|e| e.to_string()),
        |path| {
            let mut out = io::stdout().lock();
            writeln!(out, "Original attempt claim: {}", path.display())?;
            out.flush()?;
            files::save(dir, "attempt.json", &serde_json::json!({"attempt": path}))
                .map_err(|_| io::Error::other("cannot persist claim path"))
        },
    )?;
    if let Err(error) = &receipt.outcome_record {
        let backup = diagnostic::save(dir, &digest, &client, &receipt.disposition, error);
        eprintln!("Disposition: {:?}", receipt.disposition);
        match backup {
            Ok(()) => eprintln!("Review the original run's response-review.json"),
            Err(e) => eprintln!("Diagnostic persistence failed: {e}"),
        }
        return Err(format!(
            "outcome persistence failed: {error}. Preserve the response and inspect the claim. Never resend"
        ).into());
    }
    eprintln!("Disposition: {:?}", receipt.disposition);
    let saved = receipt.outcome_record?;
    println!("Outcome: {}", saved.display());
    match receipt.disposition {
        ExecutionDisposition::Attempted(SubmissionOutcome::Accepted(order)) => {
            println!(
                "Accepted {}. Monitor the original attempt.",
                order.venue_order_id
            );
            Ok(())
        }
        ExecutionDisposition::Attempted(SubmissionOutcome::Uncertain(_)) => {
            Err("uncertain outcome. Resolve the original identity".into())
        }
        ExecutionDisposition::Attempted(SubmissionOutcome::Declined(_)) => {
            Err("declined. Preserve the evidence for review".into())
        }
        ExecutionDisposition::NotSentThisRun { .. } => {
            Err("not sent by this run. Inspect the claim and marker".into())
        }
    }
}
