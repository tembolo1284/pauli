//! Real process-failure experiment against an isolated
//! loopback Planck paper venue.
//!
//! This example must be launched by the accompanying
//! Python laboratory. It uses fictional session credentials.

#[path = "paper_crash_support/contract.rs"]
mod contract;

#[path = "paper_execution_support/input.rs"]
mod input;

#[path = "paper_execution_support/orders.rs"]
mod orders;

#[path = "paper_crash_support/replay.rs"]
mod replay;

#[path = "paper_crash_support/scenario.rs"]
mod scenario;

#[path = "paper_execution_support/store.rs"]
mod store;

use std::io::{self, Read};

use input::{LabInput, Mode};
use store::{LabResult, invalid};

#[derive(Debug, Clone, Copy)]
enum Stage {
    Park,
    Recover,
    Verify,
}

fn read_input() -> LabResult<(Stage, LabInput)> {
    let mut arguments = std::env::args().skip(1);

    let (stage, existing_mode) = match arguments.next().as_deref() {
        Some("park") => (Stage::Park, "execute"),
        Some("recover") => (Stage::Recover, "recover"),
        Some("verify") => (Stage::Verify, "recover"),
        _ => {
            return Err(invalid("expected park, recover, or verify").into());
        }
    };

    let mut tokens = String::new();

    io::stdin().take(257).read_to_string(&mut tokens)?;

    if tokens.len() > 256 {
        return Err(invalid("fictional session input is too large").into());
    }

    let mapped = std::iter::once(existing_mode.to_owned()).chain(arguments);

    let input = LabInput::parse(mapped, &tokens)?;

    Ok((stage, input))
}

fn main() -> LabResult<()> {
    let (stage, input) = read_input()?;

    match (stage, &input.mode) {
        (Stage::Park, Mode::Execute) => scenario::park(&input),

        (Stage::Recover, Mode::Recover) => scenario::recover(&input),

        (Stage::Verify, Mode::Recover) => scenario::verify(&input),

        _ => Err(invalid("stage and execution mode disagree").into()),
    }
}
