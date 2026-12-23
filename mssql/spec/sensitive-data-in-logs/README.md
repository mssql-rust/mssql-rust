# Sensitive data in logs

What the `mssql` crate may write to `tracing` events. A database driver sees
credentials and the application's data. Logs are copied, shipped and kept
far more widely than the database they came from, so data that reaches a
log has left the database's access control.

The key words MUST, MUST NOT, SHOULD and MAY follow RFC 2119 and RFC 8174.
Requirements are cited by ID (for example `LOG-2`).

## Requirements

- **LOG-1. Never credentials.** No event at any level may contain a
  password, an access token, an SSPI/Kerberos/NTLM token, a client private
  key, a PKCS#12 password, or a connection string that contains any of
  these. `Debug` impls of types holding them MUST redact them, and a test
  MUST pin each redaction.
- **LOG-2. Never row or parameter values.** No event at any level,
  including TRACE, may contain a column value, a parameter value, an
  `OUTPUT`/return value, or raw payload bytes. Log the kind, column count,
  ordinal, type or byte length instead. The precedent is `35061c0`.
- **LOG-3. Server message text counts as data.** The text of a server
  ERROR or INFO message, PRINT output and RAISERROR text can embed data
  values: a duplicate key value, a literal that failed to convert, or
  whatever a procedure printed. It MUST NOT be logged at INFO or above.
  It MAY be logged at DEBUG or TRACE. The error code, state, class and line
  MAY be logged at any level. The full text always reaches the caller
  through `Error::Server` / the returned token, which is where it belongs.
- **LOG-4. SQL text.** Query text MAY appear only at TRACE. It MUST NOT
  appear at INFO or above, because applications sometimes inline values
  into SQL.
- **LOG-5. Routine lifecycle events are DEBUG.** Connection, TLS,
  environment-change and routing events are DEBUG, not INFO (issues.md
  #281). Pool users open many short-lived connections.
- **LOG-6. Tests.** Each LOG-1/2/3 rule MUST have a test that captures
  events (as in `9f3152d`'s reliable TRACE capture) and asserts the
  sensitive value is absent.

- **LOG-7. Connection `Debug` output.** `Debug` for `Client` and
  `Connection` MUST NOT print receive or send buffers, because applications
  log these types. Print the buffer's length instead.

## Conformance on 2026-11-29

- LOG-3: conforms. Server ERROR text was logged at `Level::ERROR` until
  this branch. It now goes to DEBUG, the ERROR event carries only
  code/state/class/line, and the test
  `server_message_text_is_not_logged_above_debug` covers it.
- LOG-5: conforms since 2026-12-08. The routine TLS events (`Performing a
  TLS handshake`, `Using default/webpki-roots trust configuration`, `Using
  the caller's certificate verifier`) are DEBUG in rustls, native-tls and
  opentls; only `Trusting the server certificate without validation` stays
  WARN. The test `trust_configuration_events_are_debug_except_trust_all`
  covers it.
- LOG-7: conforms since 2026-12-22. `Debug` for `Connection` prints
  `buf_len`; `poison_desync_context_and_debug_helpers_are_observable` covers
  it.
