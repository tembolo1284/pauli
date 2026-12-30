#[path = "../examples/paper_probe_support/mod.rs"]
mod paper_probe_support;

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use paper_probe_support::{parse_tokens, run_probe, validate_empty_session, validate_endpoint};

use planck_wire::{
    Heartbeat, LoginAccepted, LoginRejectReason, LoginRejected, LoginRequest, Message,
};

const TOKENS: [u64; 2] = [7007, 8008];
const EPOCH: u64 = 42;

fn accepted(client: u16) -> LoginAccepted {
    LoginAccepted {
        session_id: client,
        idle_timeout_ms: 0,
        epoch: EPOCH,
        next_report: 1,
        live_from: 1,
        last_client_order_id: 0,
        venue: planck_wire::VenueId {
            history_high: 1,
            history_low: 2,
            generation: 1,
        },
    }
}

fn listener() -> TcpListener {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();

    listener.set_nonblocking(true).unwrap();

    listener
}

fn accept_connection(listener: &TcpListener) -> TcpStream {
    let deadline = Instant::now() + Duration::from_secs(5);

    loop {
        assert!(
            Instant::now() < deadline,
            "mock venue accept deadline expired"
        );

        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();

                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();

                stream
                    .set_write_timeout(Some(Duration::from_secs(3)))
                    .unwrap();

                return stream;
            }

            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5));
            }

            Err(error) => {
                panic!("mock venue accept failed: {error}");
            }
        }
    }
}

fn exchange(listener: &TcpListener, expected: LoginRequest, response: &[u8]) -> TcpStream {
    let mut stream = accept_connection(listener);

    let mut request = [0_u8; LoginRequest::SIZE];

    stream.read_exact(&mut request).unwrap();

    let decoded = LoginRequest::decode(&request).unwrap();

    assert_eq!(decoded, expected);

    stream.write_all(response).unwrap();

    stream
}

fn assert_no_more_messages(mut stream: TcpStream) {
    let mut buffer = [0_u8; 1];

    // Every probe connection must close without sending
    // anything after its single login frame.
    assert_eq!(stream.read(&mut buffer).unwrap(), 0);
}

#[test]
fn rejects_non_loopback_and_unspecified_ports() {
    for address in [
        "192.0.2.10:9000",
        "0.0.0.0:9000",
        "127.0.0.1:0",
        "127.0.0.2:9000",
        "[::1]:9000",
    ] {
        assert!(
            validate_endpoint(address.parse().unwrap()).is_err(),
            "{address}"
        );
    }

    assert!(validate_endpoint("127.0.0.1:9000".parse().unwrap()).is_ok());
}

#[test]
fn token_parser_requires_exactly_two_distinct_nonzero_values() {
    assert_eq!(parse_tokens("7007\n8008\n").unwrap(), TOKENS);

    for input in [
        "",
        "1",
        "1 2 3",
        "0 2",
        "1 0",
        "1 1",
        "abc 2",
        "1 -2",
        "18446744073709551616 2",
    ] {
        assert!(parse_tokens(input).is_err());
    }

    assert!(parse_tokens(&" ".repeat(129)).is_err());
}

#[test]
fn genesis_requires_matching_identity_and_nonzero_epoch() {
    assert!(validate_empty_session(accepted(7), 7, Some(EPOCH),).is_ok());

    assert!(validate_empty_session(accepted(8), 7, Some(EPOCH),).is_err());

    let zero_epoch = LoginAccepted {
        epoch: 0,
        ..accepted(7)
    };

    assert!(validate_empty_session(zero_epoch, 7, None,).is_err());

    assert!(validate_empty_session(accepted(7), 7, Some(EPOCH + 1),).is_err());
}

#[test]
fn existing_history_and_unexpected_timeout_are_rejected() {
    for observation in [
        LoginAccepted {
            last_client_order_id: 1,
            ..accepted(7)
        },
        LoginAccepted {
            next_report: 2,
            ..accepted(7)
        },
        LoginAccepted {
            live_from: 2,
            ..accepted(7)
        },
        LoginAccepted {
            idle_timeout_ms: 5000,
            ..accepted(7)
        },
    ] {
        assert!(validate_empty_session(observation, 7, Some(EPOCH),).is_err());
    }
}

#[test]
fn invalid_input_fails_before_connection() {
    assert!(run_probe("192.0.2.10:9000".parse().unwrap(), TOKENS,).is_err());

    assert!(run_probe("127.0.0.1:9000".parse().unwrap(), [1, 1],).is_err());
}

#[test]
fn unrestricted_venue_is_rejected() {
    let listener = listener();
    let address = listener.local_addr().unwrap();

    let worker = thread::spawn(move || {
        let stream = exchange(
            &listener,
            LoginRequest::fresh(7, TOKENS[0] ^ 1),
            &accepted(7).to_bytes(),
        );

        assert_no_more_messages(stream);
    });

    assert!(run_probe(address, TOKENS).is_err());

    worker.join().unwrap();
}

#[test]
fn unexpected_login_message_fails_closed() {
    let listener = listener();
    let address = listener.local_addr().unwrap();

    let worker = thread::spawn(move || {
        let stream = exchange(
            &listener,
            LoginRequest::fresh(7, TOKENS[0] ^ 1),
            &Heartbeat {}.to_bytes(),
        );

        assert_no_more_messages(stream);
    });

    assert!(run_probe(address, TOKENS).is_err());

    worker.join().unwrap();
}

#[test]
fn complete_login_and_resume_flow_transmits_no_orders() {
    let listener = listener();
    let address = listener.local_addr().unwrap();

    let worker = thread::spawn(move || {
        let bad_credentials = LoginRejected {
            reason: LoginRejectReason::BadCredentials,
        };

        let already_logged_in = LoginRejected {
            reason: LoginRejectReason::AlreadyLoggedIn,
        };

        let incorrect = exchange(
            &listener,
            LoginRequest::fresh(7, TOKENS[0] ^ 1),
            &bad_credentials.to_bytes(),
        );

        assert_no_more_messages(incorrect);

        let first = exchange(
            &listener,
            LoginRequest::fresh(7, TOKENS[0]),
            &accepted(7).to_bytes(),
        );

        let second = exchange(
            &listener,
            LoginRequest::fresh(8, TOKENS[1]).expecting(accepted(7).venue),
            &accepted(8).to_bytes(),
        );

        let duplicate = exchange(
            &listener,
            LoginRequest::fresh(7, TOKENS[0]).expecting(accepted(7).venue),
            &already_logged_in.to_bytes(),
        );

        assert_no_more_messages(duplicate);
        assert_no_more_messages(first);

        let resume = LoginRequest::resuming(7, TOKENS[0], EPOCH, 1).expecting(accepted(7).venue);

        // Simulate the gateway still processing the
        // previous connection's disconnect.
        let busy = exchange(&listener, resume, &already_logged_in.to_bytes());

        assert_no_more_messages(busy);

        let resumed = exchange(&listener, resume, &accepted(7).to_bytes());

        assert_no_more_messages(resumed);
        assert_no_more_messages(second);
    });

    assert_eq!(run_probe(address, TOKENS).unwrap(), EPOCH);

    worker.join().unwrap();
}
