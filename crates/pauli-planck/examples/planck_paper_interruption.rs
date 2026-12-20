//! Interrupted execution, missing-report recovery and
//! independent recovery verification against Planck.
//!
//! Run through scripts/planck_paper_interruption.py.

#[path = "paper_execution_support/contract.rs"]
mod contract;

#[path = "paper_execution_support/input.rs"]
mod input;

#[path = "paper_execution_support/orders.rs"]
mod orders;

#[path = "paper_execution_support/store.rs"]
mod store;

mod paper_interruption_support {
    pub mod contract;
    pub mod replay;
    pub mod scenario;
    pub mod stage;
}

use std::env;
use std::io::{self, Read};
use std::process::ExitCode;

use paper_interruption_support::scenario;

use paper_interruption_support::stage::{Stage, parse};

fn run() -> store::LabResult<()> {
    let mut tokens = String::new();

    io::stdin().lock().take(129).read_to_string(&mut tokens)?;

    let (stage, input) = parse(env::args().skip(1), &tokens)?;

    match stage {
        Stage::Interrupt => scenario::interrupt(&input),
        Stage::Recover => scenario::recover(&input),
        Stage::Verify => scenario::verify(&input),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,

        Err(error) => {
            eprintln!("Planck interruption laboratory failed: {error}");

            ExitCode::FAILURE
        }
    }
}
