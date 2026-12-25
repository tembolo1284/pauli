# Pauli Part 7A Batch 3 — accounting candidate evidence

Batch 1 creates deterministic pauli.execution-replay.v1 receipts.
Batch 2 in riskrt durably stages distinct receipts and execution IDs.
Batch 3 binds a single-order receipt to the original terminal completion
and the original wallet observations, without changing either contract.

## Scope and reconstruction

The accounting_source example uses the existing pilot Context and its
portfolio lease. Both execution export reconstruction and the wallet
comparison run under that same lease. It verifies the canonical
completion again and checks the original wallet files did not change.

The wallet records are typed, checksummed and bounded. Duplicate members,
missing or unknown fields, wrong scopes, mismatched account hashes,
nonzero holds, incorrect chronology or any unexplained movement refuse.
The existing $25 BTC-USD BUY pilot restriction remains unchanged.

The Python builder independently validates the reconstructed export,
requires the exact single-order Batch 1 receipt and checks the wallet
report and economic deltas using exact integer atoms at scale 18.
Both original observations and stable account hashes accompany the
candidate; no raw account UUID or credential is included.

The candidate retains the original export ID and all execution IDs,
the raw claim/completion/evidence hashes, the export file hash and
the replay body and file hashes. The wallet report's completion checksum
is a semantic JSON checksum; it is not the raw completion file hash.

## Identity and authority

The schema is pauli.accounting-candidate.v1. The stable candidate ID
hashes the version domain and the original export ID. A different
observation of the same order retains the same ID but changes the
candidate body hash. Downstream must not treat that as another order
or silently replace evidence. Admission and actual economic posting
must be separately durable.

Gross USD value plus reported commission matches observed USD debit
under a USD commission hypothesis. That does not independently
establish fee denomination or exclude offsetting unrelated activity.
The comparison is explicitly marked matched_under_hypothesis; the
commission currency remains null.

The local_reconstruction_reported flag describes local reconstruction,
not authentication. All seven replay authority flags and
posting_authorized remain false. Account mapping, provenance,
fee currency, authoritative opening balances, external checkpoint
anchoring and actual ledger posting remain downstream conditions.

The accounting source packet is private local subprocess output,
not a signed authority. Never accept it merely because its hashes
or flags look correct. The verify command repeats native reconstruction
from the original source and requires exact candidate bytes.

## Offline demonstration

    bash scripts/coinbase_accounting_evidence_demo.sh

The fictional pilot drill provides real local terminal completion
and two fictional wallet snapshots. They are not Coinbase data.

The CLI requires explicit paths to the original attempt and lock
directory, the original before and after observations, the execution
export and its single-order replay receipt.

    python3 scripts/coinbase_accounting_evidence.py build \
        --mode OfflineOnly --portfolio-id PORTFOLIO \
        --attempt ATTEMPT --locks LOCK_DIR \
        --before BEFORE --after AFTER \
        --export EXPORT --replay REPLAY --candidate NEW_JSON

Use verify with precisely the same inputs and existing candidate.
The output parent must be an existing private directory disjoint
from claims, locks and wallet observation state. Files are published
without replacement; ambiguous publication must be inspected, not
automatically retried.

SupervisedLive is a saved-evidence mode only. Its native path check
requires the original canonical live checkout, original claim and
locks and original wallet run/observation directories. The candidate
must be under the ignored artifacts/coinbase-accounting-evidence
directory. Do not run this mode on a copied or secondary live history.
System76 remains the authoritative live host; this batch has only
been validated with fictional evidence.

No new order, cancellation, wallet capture, accounting posting or
reservation release occurs. Never use this candidate to authorize a
new submission or to bypass riskrt. Riskrt and ferrumdesk will need
to review this contract before integrating actual accounting.
