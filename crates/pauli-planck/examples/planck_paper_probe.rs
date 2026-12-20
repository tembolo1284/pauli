//! Probe a freshly launched local Planck paper venue.
//!
//! Synthetic login tokens are supplied through stdin by the
//! isolated lab launcher, never through command-line arguments.

mod paper_probe_support;

use std::env;
use std::io::{self, Read};
use std::net::SocketAddr;
use std::process::ExitCode;

use paper_probe_support::{parse_tokens, run_probe, validate_endpoint};

fn run() -> io::Result<()> {
    let mut args = env::args().skip(1);

    let address = args
        .next()
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "usage: planck_paper_probe 127.0.0.1:PORT",
            )
        })?
        .parse::<SocketAddr>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid paper venue address"))?;

    if args.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unexpected command-line argument",
        ));
    }

    validate_endpoint(address)?;

    let mut input = String::new();

    io::stdin().lock().take(129).read_to_string(&mut input)?;

    let tokens = parse_tokens(&input)?;

    let epoch = run_probe(address, tokens)?;

    println!("Planck paper venue: {address}");
    println!("Protocol version: {}", planck_wire::PROTOCOL_VERSION);
    println!("Verified venue epoch: {epoch}");
    println!("Incorrect credential rejected: true");
    println!("Independent client sessions verified: true");
    println!("Duplicate session rejected: true");
    println!("Same-epoch reconnect verified: true");
    println!("Client order high-water marks: 0");
    println!("Next report sequence: 1");
    println!("Order frames transmitted: 0");
    println!("Cancellation frames transmitted: 0");
    println!("PAPER VENUE PROBE PASSED");

    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,

        Err(error) => {
            eprintln!("Planck paper probe failed: {error}");
            ExitCode::FAILURE
        }
    }
}
