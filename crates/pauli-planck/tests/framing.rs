use std::io::{self, Cursor, Read};

use pauli_planck::framing::{decode_exact, decode_report, encode_report, read_venue_message};

use planck_wire::{Heartbeat, OrderAccepted, VenueMessage};

struct FragmentedReader {
    inner: Cursor<Vec<u8>>,
    maximum_chunk: usize,
}

impl Read for FragmentedReader {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let length = output.len().min(self.maximum_chunk);

        self.inner.read(&mut output[..length])
    }
}

fn accepted() -> OrderAccepted {
    OrderAccepted {
        client_order_id: 42,
        order_id: 100,
        timestamp: 1_000_000,
    }
}

#[test]
fn fragmented_message_is_reconstructed() {
    let report = accepted();

    let mut reader = FragmentedReader {
        inner: Cursor::new(report.to_bytes().to_vec()),
        maximum_chunk: 1,
    };

    let observed = read_venue_message(&mut reader).unwrap();

    assert_eq!(observed, VenueMessage::OrderAccepted(report));
}

#[test]
fn consecutive_messages_are_read_independently() {
    let report = accepted();

    let mut bytes = Heartbeat {}.to_bytes().to_vec();

    bytes.extend_from_slice(&report.to_bytes());

    let mut reader = Cursor::new(bytes);

    assert_eq!(
        read_venue_message(&mut reader).unwrap(),
        VenueMessage::Heartbeat
    );

    assert_eq!(
        read_venue_message(&mut reader).unwrap(),
        VenueMessage::OrderAccepted(report)
    );
}

#[test]
fn truncated_header_is_rejected() {
    let mut reader = Cursor::new(vec![4, 0]);

    assert!(read_venue_message(&mut reader).is_err());
}

#[test]
fn truncated_body_is_rejected() {
    let bytes = accepted().to_bytes();

    let mut reader = Cursor::new(bytes[..bytes.len() - 1].to_vec());

    assert!(read_venue_message(&mut reader).is_err());
}

#[test]
fn malformed_length_is_rejected() {
    let mut bytes = accepted().to_bytes();

    bytes[0] = 255;
    bytes[1] = 255;

    let mut reader = Cursor::new(bytes);

    assert!(read_venue_message(&mut reader).is_err());

    // Rejection must occur after reading only the header.
    assert_eq!(reader.position(), 4);
}

#[test]
fn nonzero_reserved_header_byte_is_rejected() {
    let mut bytes = accepted().to_bytes();

    bytes[3] = 1;

    assert!(decode_exact(&bytes).is_err());
}

#[test]
fn trailing_bytes_are_rejected() {
    let mut bytes = accepted().to_bytes().to_vec();

    bytes.push(0);

    assert!(decode_exact(&bytes).is_err());
}

#[test]
fn report_round_trip_preserves_message() {
    let report = VenueMessage::OrderAccepted(accepted());

    let bytes = encode_report(&report).unwrap();

    assert_eq!(decode_report(&bytes).unwrap(), report);
}

#[test]
fn heartbeat_is_not_a_journal_report() {
    assert!(encode_report(&VenueMessage::Heartbeat).is_err());

    assert!(decode_report(&Heartbeat {}.to_bytes()).is_err());
}
