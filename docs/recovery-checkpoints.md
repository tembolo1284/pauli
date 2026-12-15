# Recovery checkpoints

## Purpose

A recovery checkpoint stores source execution evidence, instrument
units and a reconstructed execution journal together.

It is immutable after publication.

The current workflow is offline. It does not reopen an existing
journal or resume a live execution service.

## Files

| File | Contents |
| --- | --- |
| evidence.json | Baseline records, instrument units and source fills |
| journal.bin | Baseline records plus normalized execution events |
| COMMITTED | Format version and SHA-256 hashes of both files |

The checkpoint directory must be new.

The parent directory must already exist.

## Validation before publication

Before creating files, publication:

1. Validates evidence version and bounds.
2. Replays the baseline records.
3. Locates the target local order.
4. Validates and normalizes the supplied source fills.
5. Previews their lifecycle effects.
6. Replays the complete resulting record sequence.

Invalid evidence does not create a checkpoint directory.

## Publication

Evidence is written and synchronized first.

The coordinator writes the resulting journal, synchronizing each
record before publishing its corresponding in-memory state.

The COMMITTED manifest is written last.

On Unix, the checkpoint directory and its parent are synchronized
before publication returns success.

Equivalent directory-entry durability is not established on other
platforms.

An I/O failure may leave an incomplete directory. Do not reuse it.

A manifest may already exist when a later synchronization fails.
After any publication error, treat the result as uncertain and
inspect it through recovery before deciding what to do next.

## Recovery

Recovery requires all three files.

It verifies their hashes and reconstructs the expected journal from
the retained evidence.

The actual journal must exactly match the reconstructed record list.

Recovery performs no writes.

Use recovery only on quiescent checkpoint directories.

## Evidence boundaries

Original source fill JSON is retained, including commission fields.

Commission values are source evidence only. They are not validated,
converted or posted to an accounting ledger.

Checksums detect modifications. They do not authenticate evidence
against an attacker able to rewrite both files and the manifest.

The account label is an operator-supplied namespace. It is not verified
Coinbase account identity.

The supplied instrument units are retained for repeatable conversion.
Their provenance and historical correctness still require validation.

The destination order binding is supplied by the caller.

## Completeness

A valid checkpoint can contain only a subset of destination fills.

Successful recovery does not establish:

- Complete execution history.
- Agreement with the destination's latest cumulative filled size.
- Correct account balances or fee accounting.
- Current order status.
- Permission to resume trading.

Those checks belong to the broader reconciliation workflow.

## Remaining work

Existing-journal locking and restart append remain separate work.

Before live recovery, implement durable account and destination
identity, evidence provenance, execution corrections, cumulative
quantity checks and explicit reconciliation decisions.
