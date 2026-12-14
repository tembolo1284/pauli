use pauli_core::codec::{MAX_RECORD_BYTES, decode, encode};
use pauli_core::execution::{ExecutionId, Fill};
use pauli_core::lifecycle::OrderEvent;
use pauli_core::replay::{RecordAction, ReplayRecord};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

fn id() -> ClientOrderId {
    ClientOrderId::new("order-1").unwrap()
}

fn event_record(event: OrderEvent) -> ReplayRecord {
    ReplayRecord::new(
        2,
        RecordAction::Event {
            client_order_id: id(),
            event,
        },
    )
}

fn assert_round_trip(record: ReplayRecord) {
    let encoded = encode(&record).unwrap();
    let decoded = decode(&encoded).unwrap();

    assert_eq!(decoded, record);
    assert_eq!(encode(&decoded).unwrap(), encoded);
}

#[test]
fn order_combinations_round_trip() {
    for side in [Side::Buy, Side::Sell] {
        for kind in [
            OrderKind::Market,
            OrderKind::Limit {
                price: PriceTicks::new(u64::MAX).unwrap(),
            },
        ] {
            for time_in_force in [
                TimeInForce::Day,
                TimeInForce::GoodTillCancelled,
                TimeInForce::ImmediateOrCancel,
                TimeInForce::FillOrKill,
            ] {
                assert_round_trip(ReplayRecord::new(
                    1,
                    RecordAction::Register(NewOrder::new(
                        id(),
                        InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap(),
                        side,
                        Quantity::new(u64::MAX).unwrap(),
                        kind,
                        time_in_force,
                    )),
                ));
            }
        }
    }
}

#[test]
fn every_lifecycle_event_round_trips() {
    for event in [
        OrderEvent::SubmissionStarted,
        OrderEvent::SubmissionUncertain,
        OrderEvent::Acknowledged,
        OrderEvent::CancelRequested,
        OrderEvent::CancelRejected,
        OrderEvent::CancelConfirmed,
        OrderEvent::Rejected,
        OrderEvent::Execution(Fill::new(
            id(),
            ExecutionId::new("exec-1").unwrap(),
            Quantity::new(u64::MAX).unwrap(),
            PriceTicks::new(u64::MAX).unwrap(),
        )),
    ] {
        assert_round_trip(event_record(event));
    }
}

#[test]
fn canonical_wire_representation_is_stable() {
    let record = event_record(OrderEvent::Acknowledged);

    assert_eq!(encode(&record).unwrap(), "P1|2|event|order-1|acknowledged");
}

#[test]
fn malformed_records_are_rejected() {
    for line in [
        "",
        "P2|1|event|order-1|acknowledged",
        "P1|0|event|order-1|acknowledged",
        "P1|01|event|order-1|acknowledged",
        "P1|+1|event|order-1|acknowledged",
        "P1|-1|event|order-1|acknowledged",
        "P1|18446744073709551616|event|order-1|acknowledged",
        "P1|1|event|order-1|unknown",
        "P1|1|event|order-1",
        "P1|1|event|order-1|acknowledged|extra",
        "P1|1|event|order-1|acknowledged|",
        "P1|1|event|order-1|acknowledged\n",
        "P1|1|event|ordér|acknowledged",
        "P1|1|event|bad id|acknowledged",
        "P1|1|event|order-1|execution|exec-1|0|100",
        "P1|1|event|order-1|execution|exec-1|1|0",
        "P1|1|register|order-1|BTC-USD|buy|1|market|100|day",
        "P1|1|register|order-1|BTC-USD|buy|1|limit|-|day",
        "P1|1|register|order-1|BTC-USD|buy|1|limit|100|unknown",
    ] {
        assert!(decode(line).is_err(), "unexpectedly accepted {line:?}");
    }
}

#[test]
fn oversized_input_is_rejected() {
    assert!(decode(&"x".repeat(MAX_RECORD_BYTES + 1)).is_err());
}

#[test]
fn mismatched_execution_envelope_cannot_be_encoded() {
    let record = event_record(OrderEvent::Execution(Fill::new(
        ClientOrderId::new("another-order").unwrap(),
        ExecutionId::new("exec-1").unwrap(),
        Quantity::new(1).unwrap(),
        PriceTicks::new(100).unwrap(),
    )));

    assert!(encode(&record).is_err());
}

#[test]
fn zero_sequence_cannot_be_encoded() {
    let record = ReplayRecord::new(
        0,
        RecordAction::Event {
            client_order_id: id(),
            event: OrderEvent::Acknowledged,
        },
    );

    assert!(encode(&record).is_err());
}

#[test]
fn every_truncated_execution_record_is_rejected() {
    let line = "P1|2|event|order-1|execution|exec-1|4|9000000";

    // Cut only at field boundaries so a shorter valid integer is not
    // incorrectly treated as detectable corruption.
    for (index, _) in line.match_indices('|') {
        assert!(decode(&line[..index]).is_err());
    }

    assert!(decode(line).is_ok());
}
