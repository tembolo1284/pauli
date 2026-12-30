# Planck wire v5 consumer migration — batch 1

Pauli's paper-only TCP adapter uses planck-wire 0.5.1. Both login
messages are 64 bytes. The canonical Planck Following function makes
the identity decision; there is no independent generation comparison
algorithm in Pauli. Login refusals and local identity refusals close
the connection; they never retry an order or alter the order claim.

The scope prefix managed-v1-<32 lowercase hex digits> supplies the
expected history before the first login. Other local paper scopes pin
the first managed history. Unmanaged, epochless and generation-zero
starts are refused for execution. The login-only probe follows a
managed start in memory and cannot send orders.

The highest observed generation and its epoch are appended and synced
in the existing client-ID journal under its exclusive lock, before
report observation or order writes. The previous allocation format and
hash chain are retained. A legacy journal can still be recovered for
inspection. A legacy checkpoint or nonempty allocation journal without
a floor cannot enter v5 execution. Do not insert a synthetic floor or
recreate the journal to bypass the refusal. A v4 reader refuses new
floor records. No migration of existing evidence is performed.

A higher generation advances the floor, **not** the report checkpoint.
Ordinary recovery still refuses EpochChanged. Login after this refusal
sends the durable newer epoch and requests report 1 rather than using
an older epoch's cursor. The managed continuation observation checks
the on-wire venue against the independently supplied proof and retains
its existing report-prefix and cancellation checks. The old report,
order and claim journals are not rewritten. The original client-ID
journal is extended by floor records; Faraday must account for this
append-only change when comparing the original evidence.

These are client-side safety rules, not distributed writer fencing or
authorization to submit. A copied complete journal on another host
is outside the local locking guarantee. Gate 4 remains open.

Next: coordinate Riskrt's direct planck-wire dependency and mock peers,
and update Faraday's pinned package and append-only identity evidence
acceptance. Repeat the managed clean-stop and kill drills using v5,
including stale and twin refusals. Do not treat the Pauli-only tests as
integrated Gate 4 evidence.

## Consumer migration — batch 2

The managed v5 continuation seal now includes the original client-ID journals
and their exact observed extensions for both clients. The original snapshots
must be a byte prefix of the observed files, with exactly one complete new
record. Riskrt independently recovers each journal (including the original
hash chain) and checks the recovered floor against the resumed identity before
either terminal posting. It must not settle with a valid old prefix, another
epoch, a different history, or an unsealed client-ID file.

The historical v4 source pins remain unchanged. Their existing receipts are
historical evidence, not v5 admission. This check is restricted to Faraday's
one-order-per-client paper drill; it does not migrate live or historical
journals and is not distributed writer fencing.
