//! Two-party execution and recovery against a dedicated
//! local Planck paper venue.
//!
//! Run through scripts/planck_paper_execution.py.

#[path = "paper_execution_support/contract.rs"]
mod contract;

#[path = "paper_execution_support/input.rs"]
mod input;

#[path = "paper_execution_support/orders.rs"]
mod orders;

#[path = "paper_execution_support/scenario.rs"]
mod scenario;

#[path = "paper_execution_support/store.rs"]
mod store;

use std::env;
use std::io::{self, Read};
use std::process::ExitCode;

use input::{LabInput, Mode};

fn run() -> store::LabResult<()> {
    let mut token_input = String::new();

    io::stdin()
        .lock()
        .take(129)
        .read_to_string(&mut token_input)?;

    let input = LabInput::parse(env::args().skip(1), &token_input)?;

    match input.mode {
        Mode::Execute => scenario::execute(&input),
        Mode::Recover => scenario::recover(&input),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,

        Err(error) => {
            eprintln!("Planck paper execution laboratory failed: {error}");

            ExitCode::FAILURE
        }
    }
}
