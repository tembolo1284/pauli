# Recovery milestones

## Implemented

| Capability | Current behavior |
| --- | --- |
| Public connectivity | Reads Coinbase product specifications |
| Authentication | Ed25519 signed read-only requests |
| Accounts | Bounded paginated balance reads |
| History | Bounded order and fill observations |
| Known-order lookup | Reads an order by destination ID |
| Client-ID search | Searches observed history without automatic resend |
| Execution normalization | Exact lots and ticks with duplicate checks |
| Lifecycle preview | Applies executions to a copy of tracked state |
| Checkpoints | Retains evidence and verifies journal reconstruction |
| Cumulative checks | Compares recovered quantity with an order observation |
| Journal ownership | Exclusive writer and shared reader locks |
| Restart append | Validates existing journals and continues sequencing |
| Coordinator restart | Replays state before accepting further commits |

## Local restart flow

```mermaid
flowchart TD
    Open["Open existing journal"] --> Lock["Acquire exclusive ownership"]
    Lock --> Scan["Validate frames and sequences"]
    Scan --> Replay["Reconstruct order state"]
    Replay --> Ready["Accept local commits"]
    Scan -->|"Invalid journal"| Stop["Reject opening"]
    Replay -->|"Invalid history"| Stop
```

## Destination recovery

A successfully reopened local journal does not establish current
destination state.

Pending and uncertain submissions still require destination lookup.

Execution recovery still requires identity checks, exact normalization,
duplicate handling and cumulative quantity comparison.

## Next work

1. Injected write and synchronization failure tests.
2. Durable authenticated account and destination bindings.
3. Live read-only evidence collection with cumulative verification.
4. Explicit readiness state before external submission.
5. Exact order payload construction and destination constraints.
6. Fee, balance and exposure checks.
7. Submission adapter and supervised live pilot.

## Trading boundary

The current code does not submit live orders.

Keep the existing API key View-only while the submission path is built
and tested.
