## Restricted Coinbase transport architecture

The Coinbase execution transport is organized as a dedicated
module under `crates/pauli-submit/src/trading/`.

This modularization separates authentication, authorization,
HTTP handling and order operations without changing the
supervised execution lifecycle.

### Module organization

| Module | Responsibility |
|---|---|
| `mod.rs` | Stable transport interface and module organization |
| `credentials.rs` | Credential loading and Ed25519 secret decoding |
| `signing.rs` | Per-request JWT construction and Ed25519 signing |
| `endpoints.rs` | Restricted endpoint allowlist and diagnostics |
| `permissions.rs` | Credential permission and portfolio validation |
| `session.rs` | Bounded authenticated HTTP transport |
| `history.rs` | Conservative order-history inspection |
| `orders.rs` | Order lookup, submission and cancellation requests |
| `tests.rs` | Offline transport regression tests |

The existing `TradingSession` and `TradingKeyInfo` interfaces
remain available through the parent trading module.

The transport does not independently authorize live execution.

Approval, local admission, portfolio ownership, durable claims,
submission orchestration, cancellation intent and terminal
reconciliation remain responsibilities of the surrounding
execution layers.

### Credential boundaries

The execution transport supports two credential classes:

- View-only credentials.
- View-and-Trade credentials without Transfer permission.

View-only sessions cannot sign or transmit order-management
POST requests.

Trading credentials must be checked against current venue
permissions and the intended execution portfolio.

Standalone Coinbase API key identifiers and organization-scoped
key identifiers remain supported.

Credential secrets and authentication tokens must never be
printed or included in diagnostic errors.

### HTTP transport guarantees

The restricted transport configuration includes:

- HTTPS-only connections.
- Five-second connection timeout.
- Fifteen-second request timeout.
- No automatic redirects.
- No automatic retries.
- Explicit endpoint authorization.
- Bounded POST request bodies.
- Bounded GET and POST response bodies.
- Separate timeout and connection-failure classification.

A timeout, connection failure or unreadable response does not
prove that the venue failed to receive a submitted order.

Existing durable claims must be retained. Uncertain submission
outcomes require reconciliation using the original client order
identity.

A successful HTTP response is not proof of an accepted order
or completed execution.

### Open-order admission inspection

The open-order gate inspects paginated destination history
without venue-side order status filters.

The only accepted terminal statuses are:

- FILLED
- CANCELLED
- EXPIRED
- FAILED

All other statuses block admission, including unknown future
statuses and orders waiting for cancellation or modification.

History inspection uses:

- Up to 100 orders per page.
- Up to 100 pages.
- Bounded continuation cursors.
- Duplicate order identity detection.
- Repeated cursor detection.
- Additional-authentication detection.
- Complete pagination requirements.

History transport failures, malformed responses and incomplete
scans block admission.

This inspection is limited to the venue history visible to the
authenticated credentials and retains the venue's default
placement-source scope.

It is an observation rather than an atomic portfolio snapshot.
The local portfolio lease does not prevent external clients
from submitting orders directly to Coinbase.

The result is therefore not proof of exclusive control over
the exchange account.

### Credential-safe diagnostics

HTTP read errors identify the credential class and a fixed
endpoint label.

Example:

```text
View-only key GET order-history returned HTTP 400
```

Actual credential identifiers, order identifiers, cursors,
JWTs and raw HTTP response bodies are omitted from diagnostic
messages.

### Transport regression tests

Run the targeted offline transport tests:

```bash
cargo test --offline \
    -p pauli-submit \
    --features live-trading \
    --locked \
    trading::tests:: \
    -- --nocapture
```

The transport tests cover:

- Restricted endpoint authorization.
- Standalone and organization-scoped key identifiers.
- Trading permission requirements.
- View-only permission requirements.
- View-only mutation rejection.
- Ed25519 JWT signature verification.
- JWT request and expiration binding.
- Conservative order status classification.
- Complete history pagination.
- Later-page nonterminal order detection.
- Invalid continuation cursors.
- Repeated continuation cursors.
- Duplicate order identities.
- Oversized history pages.
- Incomplete history responses.
- Authentication barriers.
- Transport failures.
- Bounded page counts.

These tests use fictional credentials and synthetic venue
responses. No Coinbase order is submitted.

### Post-refactoring validation

Validate the complete workspace:

```bash
cargo fmt --all

cargo check --offline \
    --workspace --all-targets --locked

cargo test --offline \
    --workspace --locked

cargo clippy --offline \
    --workspace --all-targets --locked -- -D warnings
```

Validate the feature-gated Coinbase transport separately:

```bash
cargo check --offline \
    -p pauli-submit \
    --all-targets \
    --features live-trading \
    --locked

cargo test --offline \
    -p pauli-submit \
    --features live-trading \
    --locked

cargo clippy --offline \
    -p pauli-submit \
    --all-targets \
    --features live-trading \
    --locked \
    -- -D warnings
```

### Funded read-only Coinbase rehearsal

After offline validation succeeds, repeat the supervised
read-only rehearsal using fresh venue evidence:

```bash
bash scripts/coinbase_pilot_rehearsal.sh \
    BTC-USD \
    25.00 \
    artifacts/coinbase-live/claims \
    artifacts/coinbase-live/locks
```

A successful rehearsal must report:

```text
READ-ONLY PILOT REHEARSAL PASSED
```

The rehearsal result must also indicate:

```json
{
  "view_only": true,
  "local_admission_clear": true,
  "no_open_orders_observed": true,
  "submission_requests": 0,
  "cancellation_requests": 0,
  "order_claim_created": false
}
```

The rehearsal does not create a live execution authorization.
It does not submit an order, cancel an order or reserve funds
at the venue.

Historical rehearsal evidence must not be reused as a fresh
execution approval.

Live execution requires a fresh plan, explicit authorization,
final venue validation and durable one-send claim ownership.
