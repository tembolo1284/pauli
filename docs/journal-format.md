# Journal record format

## Status

P1 is the initial text encoding for Pauli replay records.

The codec operates on individual strings. It does not read or write
files and does not establish durability.

## Encoding

Records use ASCII fields separated by a vertical bar.

The codec returns a record without a newline. The future storage layer
will provide record framing.

Identifiers already exclude the field delimiter, whitespace and control
characters, so no escaping is required.

Unsigned integers use canonical decimal spelling:

- No sign.
- No leading zeros.
- No whitespace.
- Values must fit in u64.
- Sequence numbers must be positive.

The maximum encoded record length is 1024 bytes.

## Registration record

Fields appear in this order:

1. Format version: P1
2. Sequence
3. Action: register
4. Client order identifier
5. Instrument identifier
6. Side: buy or sell
7. Quantity in lots
8. Kind: market or limit
9. Price in ticks, or a dash for market orders
10. Time in force: day, gtc, ioc or fok

Example:

    P1|1|register|order-1|CRYPTO:SPOT:BTC:USD|buy|1000|limit|9000000|gtc

## Event record

Fields appear in this order:

1. Format version: P1
2. Sequence
3. Action: event
4. Client order identifier
5. Event kind

Supported event kinds:

- submission_started
- submission_uncertain
- acknowledged
- cancel_requested
- cancel_rejected
- cancel_confirmed
- rejected
- execution

An execution appends three fields:

1. Execution identifier
2. Incremental quantity in lots
3. Execution price in ticks

Example:

    P1|4|event|order-1|execution|exec-1|400|8999999

The enclosing order identifier is also the fill's order identifier.
Encoding rejects an execution whose identifiers disagree.

## Validation boundaries

The codec validates record structure and canonical representation.

Replay validates contiguous sequencing, registration and lifecycle
transitions.

Instrument metadata supplies numeric units. Metadata is not currently
encoded in P1 and will require a separate versioned persistence design.

Risk approval, account identity and destination identity are not
currently represented by these records.

## Integrity and framing

A syntactically valid mutation can pass codec validation.

For example, changing a quantity from 100 to 101 remains valid text.
Truncating a numeric field can also produce a different valid number.

The storage layer must therefore add explicit framing and an integrity
check rather than relying on text parsing to detect corruption.

Unknown versions and malformed records must fail recovery. The reader
must not silently skip them.

## Future disk journal

The next implementation stage must define:

- File header and format identification.
- Record framing and integrity checks.
- Exclusive writer ownership.
- Append and synchronization behavior.
- Recovery handling for incomplete final records.
- Fail-closed handling of corruption.
- Behavior after an ambiguous write or synchronization failure.

An order must not be externally submitted until its required intent
record has met the selected durability policy.
