# Request cancellation

What must hold on a connection after a caller drops a request before reading
its whole response, for example when a timeout fires. A mistake here gives one
caller another caller's rows, because pools reuse connections.

The key words MUST, MUST NOT, SHOULD and MAY follow RFC 2119 and RFC 8174.
Requirements are cited by ID (for example `CANCEL-2`).

"Attention" is the TDS cancel message. The server answers each one with
exactly one acknowledgement.

## Requirements

- **CANCEL-1. A response belongs to its own request.** A request MUST NOT
  return rows, counts or errors that belong to an earlier request on the same
  connection.
- **CANCEL-2. Remember what is owed.** The connection MUST record that an
  acknowledgement is due before it sends an Attention, and clear the record
  only after reading that acknowledgement. The record MUST live on the
  connection, not in a future that a caller can drop.
- **CANCEL-3. One Attention at a time.** While an acknowledgement is due, the
  connection MUST resume waiting for it and MUST NOT send another Attention.
- **CANCEL-4. The wait can be interrupted anywhere.** Dropping any request
  future at any await point MUST leave the connection either able to resume or
  marked broken. Partly read token bytes MUST survive the drop.
- **CANCEL-5. Tell pools the truth.** When the connection can't be
  resynchronized, `Client::is_broken()` MUST return `true` and every later
  request MUST fail.
- **CANCEL-6. Unfinished bulk loads.** Dropping a bulk load before
  `finalize()` MUST NOT make the next request fail with the bulk load's error.
- **CANCEL-7. Tests.** A test with a mock server MUST drop the request future
  at each await point of the drain. A live test MUST cancel two or more
  requests in a row and check that later queries get their own results.

## Verification on 2026-12-27

The earlier assessment missed two cases in the [December 26 audit](../../../docs/audits/2026-12-26.md).
For C-1, `interrupted_bulk_send_cannot_be_resumed_or_finalized` interrupts
a packet after its first byte. Both ways to reuse the request now fail
without further writes and the connection stays broken. This test uses
a scripted transport. For C-2, a rejected savepoint or RPC name leaves
zero bytes on the in-memory transport, including after the next drain.
Live SQL Server 2022 (16.0.4335.5) passed the follow-up queries,
between-row abandonment and repeated-cancellation tests.

## Conformance on 2026-12-22

- CANCEL-1 to CANCEL-6: conform. `Connection::attention_due` holds the
  acknowledgement still owed and the partly read token.
- CANCEL-7: conforms. The unit test
  `a_drain_dropped_at_any_await_point_resumes_or_is_broken` drops the wait at
  each await point. `results_stay_matched_after_several_cancelled_requests` in
  `tests/attention.rs` cancels up to five requests in a row live, on SQL Server
  2022.
