//! Separate entry points for interruption, recovery and
//! independent verification.

use std::io;

use crate::input::{LabInput, Mode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Interrupt,
    Recover,
    Verify,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

pub fn parse(
    args: impl IntoIterator<Item = String>,
    tokens: &str,
) -> io::Result<(Stage, LabInput)> {
    let mut args = args.into_iter();

    let (stage, base_mode, expected_mode) = match args.next().as_deref() {
        Some("interrupt") => (Stage::Interrupt, "execute", Mode::Execute),

        Some("recover") => (Stage::Recover, "recover", Mode::Recover),

        Some("verify") => (Stage::Verify, "recover", Mode::Recover),

        _ => {
            return Err(invalid("expected interrupt, recover or verify stage"));
        }
    };

    // Reuse the already validated loopback address,
    // state-directory and fictional-token input contract.
    let input = LabInput::parse(std::iter::once(base_mode.to_owned()).chain(args), tokens)?;

    if input.mode != expected_mode {
        return Err(invalid("inconsistent paper interruption mode"));
    }

    Ok((stage, input))
}
