//! One preview per session. Only an explicit, separate send can submit.
#[cfg(feature = "live-trading")]
pub mod pilot_session_support {
    //! A single draft clock covers rehearsal and operator review.
    #[path = "../pilot_wallet_support/accounts.rs"]
    mod accounts;
    #[allow(dead_code)]
    #[path = "../pilot_wallet_support/amount.rs"]
    mod amount;
    #[allow(dead_code)]
    #[path = "../pilot_wallet_support/audit.rs"]
    mod audit;
    #[path = "../pilot_wallet_support/capture.rs"]
    mod capture;
    #[allow(dead_code)]
    #[path = "../pilot_posttrade_support/context.rs"]
    mod context;
    pub mod dispatch;
    pub mod files;
    pub mod gate;
    #[path = "../pilot_prompt/mod.rs"]
    mod pilot_prompt;
    #[allow(dead_code)]
    #[path = "../pilot_wallet_support/proof.rs"]
    mod proof;
    pub mod split;

    use pauli_intent::budget::PilotBudget;
    use pauli_submit::approval::ApprovedPlan;
    use pauli_submit::live::{check_trading_key, paths::pilot_paths, timing::measure};
    use pauli_submit::pilot::{PilotReview, venue::rehearse};
    use pauli_submit::plan::{PlanDraft, PlanMode};
    use pilot_prompt::Result;
    pub use pilot_prompt::clock::Clock;
    use serde_json::json;
    use std::io::{self, IsTerminal};
    use std::path::Path;

    fn session_timing(
        r: &PilotReview,
        clock: &mut Clock,
        claims: &Path,
        locks: &Path,
    ) -> Result<serde_json::Value> {
        let expiry = r.plan().expires_at_ms();
        let initial = clock.sample(expiry)?.2;
        let mut probe = measure(r, Path::new(".env_dev"), claims, locks)?;
        // These are session samples bracketing the probe. Preserve measured durations.
        probe["initial_window_ms"] = json!(initial);
        probe["remaining_ms"] = json!(clock.sample(expiry)?.2);
        Ok(probe)
    }

    pub fn run(args: &[String]) -> Result<()> {
        let [op, name, extra @ ..] = args else {
            return Err("expected action and run name".into());
        };
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return Err("interactive terminal required".into());
        }
        let dir = files::directory(name)?;
        let state = Path::new("artifacts/coinbase-live");
        let (claims, locks) = pilot_paths(&state.join("claims"), &state.join("locks"))?;
        let env = Path::new(".env_dev");
        let operator = match (op.as_str(), extra) {
            ("practice" | "practice-start", []) => None,
            ("practice-finish", []) => return split::finish(&dir, &claims, &locks),
            ("authorize-only", [label]) => Some(label),
            ("send-once", []) => {
                split::exclude_practice(&dir)?;
                eprintln!("Never repeat this command. Preserve this run on any failure.");
                return dispatch::send(&dir, &claims, &locks);
            }
            _ => return Err("invalid session arguments".into()),
        };
        let preview = dir.join("preview.json");
        if !preview.symlink_metadata()?.is_file() {
            return Err("regular preview required".into());
        }
        let mut clock = Clock::begin()?;
        let start = clock.start;
        files::save(&dir, "opened.json", &json!({"action":op,"start_ms":start}))?;
        let r = PilotReview::load(&preview, "BTC-USD", "25.00", start)?;
        let before = gate::baseline(&dir, &r, start)?;
        let expiry = r.plan().expires_at_ms();
        let split = op == "practice-start";
        if split {
            println!("PRACTICE ONLY. Checking trading-key permissions. No submission.");
        }
        if (split || operator.is_some())
            && check_trading_key(env)?.portfolio_uuid != r.plan().portfolio_id()
        {
            return Err("trading portfolio mismatch".into());
        }
        let setup_ms = clock.sample(expiry)?.1;
        let report = serde_json::to_value(rehearse(&r, env, &claims, &locks)?)?;
        gate::rehearsal(&r, &before, &report, start, clock.sample(expiry)?.0)?;
        let plan = if operator.is_some() {
            PlanDraft::from_preview_evidence(
                &preview,
                PlanMode::SupervisedLive,
                start,
                60_000,
                30_000,
            )?
        } else {
            r.plan().clone()
        };
        let cap = PilotBudget::from_usd("25.00")?;
        let (line, input) = pilot_prompt::prompt(&r, &plan, cap, &mut clock, io::stdout().lock())?;
        pilot_prompt::recheck(&preview, &r, "25.00", start)?;
        let mut record = json!({
            "mode":op, "run":name, "baseline":before, "rehearsal":report,
            "review_digest":r.plan().digest(), "input_ms":input
        });
        if split {
            record["setup_ms"] = json!(setup_ms);
            return split::prepare(&dir, record, &mut clock, expiry);
        }
        if let Some(label) = operator {
            let stamp = clock.checkpoint(expiry)?;
            let now = stamp.last.wall;
            record["clock"] = serde_json::to_value(stamp)?;
            let approval = ApprovedPlan::approve_budgeted(plan, label, cap, &line, now)?;
            record["approval"] = serde_json::to_value(approval)?;
            gate::approved(&dir, &record, clock.sample(expiry)?.0)?;
            files::save(&dir, "decision.json", &record)?;
            let left = clock.sample(expiry)?.2;
            println!("Local decision saved for {name}. {left} ms remain. No order sent.");
        } else {
            let second = dispatch::confirm(&plan, &before, &mut clock)?;
            let timing = session_timing(&r, &mut clock, &claims, &locks)?;
            pilot_prompt::recheck(&preview, &r, "25.00", start)?;
            if serde_json::to_value(gate::baseline(&dir, &r, start)?)? != record["baseline"] {
                return Err("baseline changed".into());
            }
            let left = clock.sample(expiry)?.2;
            let summary = json!({
                "total_ms":expiry - start - left, "remaining_ms":left, "first_input_ms":input, "second_input_ms":second,
                "timing":timing, "live_authorization":false, "order_claim_created":false,
                "submission_requests":0, "cancellation_requests":0
            });
            record["result"] = summary.clone();
            files::save(&dir, "practice.json", &record)?;
            println!("{summary:#}\nINTEGRATED PRACTICE PASSED");
        }
        Ok(())
    }
}

#[cfg(feature = "live-trading")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pilot_session_support::run(&std::env::args().skip(1).collect::<Vec<_>>())
}

#[cfg(not(feature = "live-trading"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    Err("pilot_session requires live-trading".into())
}
