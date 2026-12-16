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
| Checkpoints | Retains source evidence and verifies journal reconstruction |
| Cumulative checks | Compares recovered quantity with an order observation |

## Recovery flow

```mermaid
flowchart TD
    Journal["Local journal"] --> Replay["Reconstruct local state"]
    Lookup["Destination order observation"] --> Identity["Check order identity"]
    Replay --> Identity
    Fills["Destination execution evidence"] --> Normalize["Normalize and deduplicate"]
    Identity --> Normalize
    Normalize --> Preview["Preview lifecycle changes"]
    Preview --> Compare["Compare cumulative quantities"]
    Compare --> Review["Review consistency and remaining gaps"]
