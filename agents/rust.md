# Editing `mssql/`

Read this before touching any file under `mssql/src/`, `mssql/tests/`,
`mssql/examples/`, or `mssql/Cargo.toml`.

## The non-negotiables

- **MSRV**: current stable minus two minor versions (currently `1.98`; see
  [`../mssql/spec/rust-msrv-n-minus-2/index.md`](../mssql/spec/rust-msrv-n-minus-2/index.md)).
  Don't use a language/stdlib feature stabilized after the MSRV. `cargo
  +1.98 check --all-targets` is the ground truth, not "it compiles on my
  machine."
- **`-D warnings`**: CI runs Clippy with default features, with `--features all`,
  and across all workspace targets with `--all-features`. Run the three
  commands in [CONTRIBUTING.md](../mssql/CONTRIBUTING.md#code-style-and-checks).
- **License header / attribution stays**: MIT/Apache-2.0 dual license,
  unchanged from Tiberius. `src/lib.rs`'s top doc comment and `README.md`'s
  "Fork of Tiberius" section both thank the Tiberius team explicitly — don't
  edit those out incidentally while touching something else nearby.

## Feature-gating a new type or API

Every optional capability in this crate is additive and off by default
(check `[features]` in `Cargo.toml` — `default = ["tds73", "winauth",
"native-tls"]`, everything else opt-in). When adding something
feature-gated:

1. Add the feature to `Cargo.toml`'s `[features]`, with a comment explaining
   *why* it's separate (see `sspi-rs`'s or `rustls-webpki-roots`'s comments
   for the expected level of detail) — not just what it does.
2. Add it to the `all` feature group too, so CI's `--features all` job
   actually exercises it.
3. If it needs a feature-gated example or test target, add a `[[example]]`
   or `[[test]]` stanza with `required-features = [...]` and a comment
   explaining why the target can't just be skipped-at-runtime (see the
   `webpki_roots` and `serde_json` example stanzas) — otherwise `cargo check
   --all-targets` under default features fails to compile it.
4. Document the flag in `README.md`'s feature-flag table (keep it
   alphabetical-ish and matching the existing row format) and, if it's the
   kind of thing a user picks between (a TLS backend, an auth method), in
   `../mssql-skill/references/feature-flags.md` too.
5. Update `llms.json`'s `feature_flags` map and `llms.txt`'s relevant
   section in **both** `mssql/` and `mssql-rust.github.io/static/` — see
   [`../spec/llms-json-and-llms-txt/index.md`](../spec/llms-json-and-llms-txt/index.md)
   for why those two copies aren't identical.
6. Add a `CHANGELOG.md` "Unreleased" → "Added" entry.

## Testing

- `cargo test --lib` — unit tests, no network needed, both default and
  `--features all`.
- `cargo test --test main <file>:: --features <features>` — the integration
  tests build as one binary, `tests/main.rs`, with each `tests/*.rs` file
  as a module (`autotests = false`); feature-gated files (`serde`,
  `tls_local`, `rustls_components`, `named-instance-*`) are `#[cfg]`-gated
  there. Add a new test file as a `mod` line in `tests/main.rs`, not as a
  `[[test]]` stanza. Only `tls_trust_native_system_roots` is its own
  binary (it sets `SSL_CERT_FILE` for the whole process).
- `cargo test --test main query:: --features all` and friends need a **live SQL
  Server**. Use [`docker/test-server.sh`](../mssql/docker/test-server.sh) to
  bring one up locally (podman or docker) before running these — don't claim
  a wire-protocol or bulk-insert change is verified without having actually
  run it against a live server, even if the unit tests pass. If no live
  server is reachable in your environment, say so explicitly rather than
  silently only running the unit tests.

### Faster local runs with cargo-nextest

Optional; CI keeps `cargo test`. `mssql/.config/nextest.toml` configures it, so
from `mssql/`:

```sh
cargo nextest run --lib --no-fail-fast   # offline unit tests, one process each
cargo test --doc                         # nextest skips doctests, so run both
```

The integration binaries (`tests/*.rs`) share one SQL Server, so they sit in a
one-thread `live-db` group; they still need `MSSQL_TEST_CONNECTION_STRING` (and
`--features all`) and fail without a server exactly as under `cargo test`.
Retries are off.

## Verifying a fix against upstream

If the change originates from an upstream Tiberius PR or issue (most do —
see [`pr-triage.md`](pr-triage.md)), read that PR/issue's **full diff**, not
just its description, before deciding what to port. This fork's own history
(`tasks.md`) has repeated examples of a PR's stated purpose being fine but
its actual diff mixing in something that shouldn't land (an unrelated
dependency bump, a silent behavior flip) — cherry-pick the relevant hunk
rather than merging wholesale when that happens.
