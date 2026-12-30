//! Login-only connectivity probe for an isolated Planck paper venue.
//!
//! This module deliberately does not expose order submission,
//! cancellation, or arbitrary message transmission.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use planck_wire::{
    HEADER_SIZE, LoginAccepted, LoginRejectReason, LoginRequest, MAX_MESSAGE_SIZE, VenueMessage,
    next_frame,
};

const FIRST_CLIENT: u16 = 7;
const SECOND_CLIENT: u16 = 8;

const IO_TIMEOUT: Duration = Duration::from_secs(3);
const RESUME_TIMEOUT: Duration = Duration::from_secs(5);
const RETRY_DELAY: Duration = Duration::from_millis(25);

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    let duration = deadline.saturating_duration_since(Instant::now());

    if duration.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "paper probe deadline expired",
        ));
    }

    Ok(duration)
}

pub fn validate_endpoint(address: SocketAddr) -> io::Result<()> {
    if address.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST) || address.port() == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "paper probe requires 127.0.0.1 and a nonzero port",
        ));
    }

    Ok(())
}

pub fn parse_tokens(input: &str) -> io::Result<[u64; 2]> {
    if input.len() > 128 {
        return Err(invalid("oversized synthetic token input"));
    }

    let mut fields = input.split_whitespace();

    let first = fields
        .next()
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or_else(|| invalid("missing or invalid first synthetic token"))?;

    let second = fields
        .next()
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or_else(|| invalid("missing or invalid second synthetic token"))?;

    if fields.next().is_some() || first == 0 || second == 0 || first == second {
        return Err(invalid("invalid synthetic token pair"));
    }

    Ok([first, second])
}

fn read_exact_until(
    stream: &mut TcpStream,
    mut destination: &mut [u8],
    deadline: Instant,
) -> io::Result<()> {
    while !destination.is_empty() {
        stream.set_read_timeout(Some(remaining(deadline)?))?;

        match stream.read(destination) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "venue closed during a message",
                ));
            }

            Ok(count) => {
                destination = &mut destination[count..];
            }

            Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                continue;
            }

            Err(error) => return Err(error),
        }
    }

    Ok(())
}

fn read_message(stream: &mut TcpStream, deadline: Instant) -> io::Result<VenueMessage> {
    let mut bytes = [0_u8; MAX_MESSAGE_SIZE];

    read_exact_until(stream, &mut bytes[..HEADER_SIZE], deadline)?;

    // Validate the header before trusting its advertised length.
    next_frame(&bytes[..HEADER_SIZE])
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;

    let length = usize::from(u16::from_le_bytes([bytes[0], bytes[1]]));

    if !(HEADER_SIZE..=MAX_MESSAGE_SIZE).contains(&length) {
        return Err(invalid("invalid Planck frame length"));
    }

    read_exact_until(stream, &mut bytes[HEADER_SIZE..length], deadline)?;

    let frame = next_frame(&bytes[..length])
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
        .ok_or_else(|| invalid("incomplete Planck frame"))?;

    VenueMessage::decode(frame).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn login(
    address: SocketAddr,
    request: LoginRequest,
    deadline: Instant,
) -> io::Result<(TcpStream, VenueMessage)> {
    validate_endpoint(address)?;

    let mut stream = TcpStream::connect_timeout(&address, remaining(deadline)?)?;

    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(remaining(deadline)?))?;

    // LoginRequest is the only outbound message type exposed
    // by this probe.
    stream.write_all(&request.to_bytes())?;

    let message = read_message(&mut stream, deadline)?;

    match message {
        VenueMessage::LoginAccepted(_) | VenueMessage::LoginRejected(_) => Ok((stream, message)),

        _ => Err(invalid("expected a Planck login response")),
    }
}

fn fresh_login(
    address: SocketAddr,
    client_id: u16,
    token: u64,
) -> io::Result<(TcpStream, VenueMessage)> {
    login(
        address,
        LoginRequest::fresh(u32::from(client_id), token),
        Instant::now() + IO_TIMEOUT,
    )
}

fn require_rejection(message: VenueMessage, expected: LoginRejectReason) -> io::Result<()> {
    match message {
        VenueMessage::LoginRejected(rejected) if rejected.reason == expected => Ok(()),

        _ => Err(invalid("unexpected login rejection result")),
    }
}

pub fn validate_empty_session(
    accepted: LoginAccepted,
    expected_client: u16,
    expected_epoch: Option<u64>,
) -> io::Result<()> {
    if accepted.session_id != expected_client {
        return Err(invalid("login session identity mismatch"));
    }

    if !accepted.venue.managed() || accepted.venue.generation == 0 {
        return Err(invalid("managed venue identity required"));
    }

    if accepted.epoch == 0 {
        return Err(invalid("invalid venue epoch"));
    }

    if expected_epoch.is_some_and(|epoch| accepted.epoch != epoch) {
        return Err(invalid("venue epoch changed"));
    }

    if accepted.last_client_order_id != 0 {
        return Err(invalid("paper probe found existing venue order history"));
    }

    if accepted.next_report != 1 || accepted.live_from != 1 {
        return Err(invalid("paper probe requires an empty report history"));
    }

    // The dedicated launcher disables idle expiry for the
    // duration of this bounded experiment.
    if accepted.idle_timeout_ms != 0 {
        return Err(invalid("unexpected paper venue idle timeout configuration"));
    }

    Ok(())
}

fn require_accepted(
    message: VenueMessage,
    client_id: u16,
    epoch: Option<u64>,
) -> io::Result<LoginAccepted> {
    let VenueMessage::LoginAccepted(accepted) = message else {
        return Err(invalid("paper login was not accepted"));
    };

    validate_empty_session(accepted, client_id, epoch)?;

    Ok(accepted)
}

fn same_start(following: &planck_wire::Following, accepted: LoginAccepted) -> io::Result<()> {
    if following.judge(&accepted.venue, accepted.epoch) != planck_wire::Verdict::Same {
        return Err(invalid("unexpected venue start"));
    }
    Ok(())
}

fn resume_empty(
    address: SocketAddr,
    client_id: u16,
    token: u64,
    following: &planck_wire::Following,
) -> io::Result<()> {
    let deadline = Instant::now() + RESUME_TIMEOUT;

    loop {
        let request = LoginRequest::resuming(u32::from(client_id), token, following.epoch, 1)
            .expecting(following.venue);

        let attempt_deadline = deadline.min(Instant::now() + IO_TIMEOUT);

        let (_stream, message) = login(address, request, attempt_deadline)?;

        match message {
            VenueMessage::LoginAccepted(accepted) => {
                same_start(following, accepted)?;
                return validate_empty_session(accepted, client_id, Some(following.epoch));
            }

            VenueMessage::LoginRejected(rejected)
                if rejected.reason == LoginRejectReason::AlreadyLoggedIn =>
            {
                // Planck may still be processing the previous
                // empty connection's disconnect.
                //
                // Retry only this explicitly refused login.
                // Never retry order or cancellation requests.
                thread::sleep(RETRY_DELAY.min(remaining(deadline)?));
            }

            _ => {
                return Err(invalid("paper session resume was refused"));
            }
        }
    }
}

/// Exercise authentication, simultaneous isolated sessions,
/// duplicate-session rejection, and same-epoch reconnection.
///
/// Returns the common verified venue epoch.
///
/// No order or cancellation frames are transmitted.
pub fn run_probe(address: SocketAddr, tokens: [u64; 2]) -> io::Result<u64> {
    validate_endpoint(address)?;

    if tokens[0] == 0 || tokens[1] == 0 || tokens[0] == tokens[1] {
        return Err(invalid("invalid synthetic token pair"));
    }

    // Deliberately incorrect synthetic credential.
    {
        let (_stream, message) = fresh_login(address, FIRST_CLIENT, tokens[0] ^ 1)?;

        require_rejection(message, LoginRejectReason::BadCredentials)?;
    }

    let (first, message) = fresh_login(address, FIRST_CLIENT, tokens[0])?;

    let accepted = require_accepted(message, FIRST_CLIENT, None)?;

    let epoch = accepted.epoch;
    let mut following = planck_wire::Following::default();
    if !following.take(&accepted.venue, epoch).accepted() {
        return Err(invalid("venue refused"));
    }

    // Keep both independent client sessions connected.
    let (_second, message) = login(
        address,
        LoginRequest::fresh(u32::from(SECOND_CLIENT), tokens[1]).expecting(following.venue),
        Instant::now() + IO_TIMEOUT,
    )?;
    same_start(
        &following,
        require_accepted(message, SECOND_CLIENT, Some(epoch))?,
    )?;

    // A second simultaneous connection for the first
    // client ID must be rejected.
    {
        let (_duplicate, message) = login(
            address,
            LoginRequest::fresh(u32::from(FIRST_CLIENT), tokens[0]).expecting(following.venue),
            Instant::now() + IO_TIMEOUT,
        )?;

        require_rejection(message, LoginRejectReason::AlreadyLoggedIn)?;
    }

    // No orders exist, so disconnecting this empty session
    // should not generate execution reports.
    drop(first);

    resume_empty(address, FIRST_CLIENT, tokens[0], &following)?;

    Ok(epoch)
}
