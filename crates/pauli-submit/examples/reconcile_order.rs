//! Read-only Coinbase collection plus offline audit and recovery.
//!
//! capture ENV_FILE ATTEMPT_FILE OUTPUT_JSON
//! audit ATTEMPT_FILE EVIDENCE_JSON BASE_INCREMENT PRICE_INCREMENT
//! publish ATTEMPT_FILE EVIDENCE_JSON BASE_INCREMENT PRICE_INCREMENT NEW_DIRECTORY
//! verify ATTEMPT_FILE TERMINAL_DIRECTORY
//! No branch creates or cancels an order.

use std::error::Error;

use pauli_submit::evidence::{VenueEvidence, capture_live};
use pauli_submit::monitor::AcceptedClaim;
use pauli_submit::settlement::{SettlementUnits, audit, publish_terminal, recover_terminal};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    match args.first().map(String::as_str) {
        Some("capture") if args.len() == 4 => {
            let claim = AcceptedClaim::load(&args[2])?;
            let evidence = capture_live(&claim, &args[1])?;
            evidence.save_new(&claim, &args[3])?;
            println!("Saved venue evidence: {}", args[3]);
        }
        Some("audit") if args.len() == 5 => {
            let claim = AcceptedClaim::load(&args[1])?;
            let evidence = VenueEvidence::load(&claim, &args[2])?;
            let report = audit(&claim, &evidence, &units(&args))?;
            println!("{report:#?}");
            if !report.terminal_ready {
                return Err("terminal reconciliation not established".into());
            }
        }
        Some("publish") if args.len() == 6 => {
            let claim = AcceptedClaim::load(&args[1])?;
            let evidence = VenueEvidence::load(&claim, &args[2])?;
            let report = publish_terminal(&claim, &evidence, &units(&args), &args[5])?;
            println!("{report:#?}");
            println!("Terminal checkpoint published: {}", args[5]);
        }
        Some("verify") if args.len() == 3 => {
            let claim = AcceptedClaim::load(&args[1])?;
            let report = recover_terminal(&claim, &args[2])?;
            println!("{report:#?}");
            println!("Terminal checkpoint verified.");
        }
        _ => {
            return Err(
                "expected capture, audit, publish or verify with documented arguments".into(),
            );
        }
    }

    println!("Read-only/offline operation; no trading authorization implied.");
    Ok(())
}

fn units(args: &[String]) -> SettlementUnits {
    SettlementUnits {
        base_increment: args[3].clone(),
        price_increment: args[4].clone(),
    }
}
