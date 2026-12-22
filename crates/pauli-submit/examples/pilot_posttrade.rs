//! Single-action pilot diagnostics.
//! No order creation or cancellation.

#[path = "pilot_posttrade_support/args.rs"]
mod args;

#[path = "pilot_posttrade_support/cash.rs"]
mod cash;

#[path = "pilot_posttrade_support/context.rs"]
mod context;

#[path = "pilot_posttrade_support/report.rs"]
mod report;

use std::error::Error;
use std::process::ExitCode;

use pauli_submit::completion::recover_completion;
use pauli_submit::evidence::VenueEvidence;
use pauli_submit::settlement::{SettlementUnits, audit};
use serde_json::{Value, json};

use args::{Action, Command};
use context::Context;

fn main() -> ExitCode {
    match run() {
        Ok((report, clean)) => {
            println!("{report:#}");

            if clean {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(3)
            }
        }
        Err(error) => {
            eprintln!("Pilot post-trade check refused: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(Value, bool), Box<dyn Error>> {
    let command = args::parse(
        &std::env::args()
            .skip(1)
            .collect::<Vec<_>>(),
    )?;

    execute(command)
}

fn execute(
    command: Command,
) -> Result<(Value, bool), Box<dyn Error>> {
    let context = Context::load(
        &command.attempt,
        &command.locks,
    )?;

    let (name, details, clean) = match command.action {
        Action::Inspect => {
            let target = if context.has_accepted_identity()? {
                serde_json::to_value(context.accepted()?)?
            } else {
                Value::Null
            };

            (
                "inspect",
                json!({
                    "accepted_target": target,
                    "claimed_at_ms": context.inspection.claimed_at_ms,
                    "started_at_ms": context.inspection.started_at_ms,
                    "next_step": if target.is_null() {
                        "inspect or resolve saved attempt; never resend"
                    } else {
                        "observe saved venue order"
                    }
                }),
                true,
            )
        }

        Action::Audit { evidence } => {
            let claim = context.accepted()?;

            let evidence = VenueEvidence::load(
                &claim,
                evidence,
            )?;

            let units = SettlementUnits::from_claim(&claim)?;

            let audit = audit(
                &claim,
                &evidence,
                &units,
            )?;

            let (details, clean) = report::settlement(
                &context,
                &claim,
                &audit,
                false,
            )?;

            ("audit", details, clean)
        }

        Action::Verify => {
            let claim = context.accepted()?;

            let audit = recover_completion(&claim)?;

            let (details, clean) = report::settlement(
                &context,
                &claim,
                &audit,
                true,
            )?;

            ("verify", details, clean)
        }

        Action::Observe { env } => {
            #[cfg(feature = "live-trading")]
            {
                let claim = context.accepted()?;

                let observation =
                    pauli_submit::monitor::monitor_live(
                        &claim,
                        env,
                    )?;

                (
                    "observe",
                    json!({
                        "observation": observation,
                        "venue_terminal": observation.is_terminal(),
                        "cancellation_eligible": observation.can_cancel(),
                        "execution_reconciled": false
                    }),
                    true,
                )
            }

            #[cfg(not(feature = "live-trading"))]
            {
                let _ = env;

                return Err(
                    "observe requires live-trading feature".into(),
                );
            }
        }

        Action::Capture { env, output } => {
            #[cfg(feature = "live-trading")]
            {
                if output.symlink_metadata().is_ok() {
                    return Err(
                        "evidence output already exists".into(),
                    );
                }

                let parent = output
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .ok_or("explicit evidence directory required")?
                    .canonicalize()?;

                let claims = context
                    .path
                    .parent()
                    .ok_or("missing claim parent")?;

                if parent.starts_with(claims)
                    || parent.starts_with(
                        command.locks.canonicalize()?,
                    )
                {
                    return Err(
                        "evidence output must be outside claim \
                         and lock directories"
                            .into(),
                    );
                }

                let claim = context.accepted()?;

                let evidence =
                    pauli_submit::evidence::capture_live(
                        &claim,
                        env,
                    )?;

                evidence.save_new(
                    &claim,
                    &output,
                )?;

                (
                    "capture",
                    json!({
                        "evidence_path": output,
                        "execution_reconciled": false
                    }),
                    true,
                )
            }

            #[cfg(not(feature = "live-trading"))]
            {
                let _ = (env, output);

                return Err(
                    "capture requires live-trading feature".into(),
                );
            }
        }
    };

    Ok((
        report::envelope(
            &context,
            name,
            details,
        ),
        clean,
    ))
}
