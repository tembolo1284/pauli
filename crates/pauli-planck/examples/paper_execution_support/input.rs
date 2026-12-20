use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Component, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Execute,
    Recover,
}

// Intentionally not Debug: this contains the disposable
// paper-session login tokens.
pub struct LabInput {
    pub mode: Mode,
    pub endpoint: SocketAddr,
    pub state_dir: PathBuf,
    pub tokens: [u64; 2],
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

impl LabInput {
    pub fn parse(
        args: impl IntoIterator<Item = String>,
        token_input: &str,
    ) -> io::Result<Self> {
        let mut args = args.into_iter();

        let mode = match args.next().as_deref() {
            Some("execute") => Mode::Execute,
            Some("recover") => Mode::Recover,

            _ => {
                return Err(invalid(
                    "expected execute or recover mode",
                ));
            }
        };

        let endpoint = args
            .next()
            .ok_or_else(|| invalid("missing venue endpoint"))?
            .parse::<SocketAddr>()
            .map_err(|_| invalid("invalid venue endpoint"))?;

        if endpoint.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST)
            || endpoint.port() == 0
        {
            return Err(invalid(
                "paper execution requires a concrete IPv4 loopback endpoint",
            ));
        }

        let state_dir = PathBuf::from(
            args.next()
                .ok_or_else(|| invalid("missing state directory"))?,
        );

        if !state_dir.is_absolute()
            || state_dir.file_name().and_then(|name| name.to_str())
                != Some("pauli-state")
            || state_dir.components().any(|component| {
                component == Component::ParentDir
            })
        {
            return Err(invalid(
                "expected an absolute laboratory pauli-state directory",
            ));
        }

        if args.next().is_some() {
            return Err(invalid("unexpected command-line arguments"));
        }

        if token_input.len() > 128 {
            return Err(invalid("oversized synthetic token input"));
        }

        let mut fields = token_input.split_whitespace();

        let first = fields
            .next()
            .and_then(|field| field.parse::<u64>().ok())
            .ok_or_else(|| invalid("invalid first synthetic token"))?;

        let second = fields
            .next()
            .and_then(|field| field.parse::<u64>().ok())
            .ok_or_else(|| invalid("invalid second synthetic token"))?;

        if first == 0
            || second == 0
            || first == second
            || fields.next().is_some()
        {
            return Err(invalid("invalid synthetic token pair"));
        }

        Ok(Self {
            mode,
            endpoint,
            state_dir,
            tokens: [first, second],
        })
    }
}
