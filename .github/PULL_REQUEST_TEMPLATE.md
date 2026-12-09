## What and why

<!-- What this changes and why. Link the issue it fixes, if there is one
("Fixes #123"), and any upstream Tiberius PR or issue it ports. -->

## Checklist

<!-- For changes under mssql/. Tick what applies; say why if you skip one.
mssql/CONTRIBUTING.md has the details. -->

- [ ] Tests added or updated (unit tests, or live tests in `mssql/tests/`)
- [ ] `cargo test` passes for the feature combinations this touches, against a live SQL Server where relevant (which versions?)
- [ ] `cargo fmt --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`, also with `--features=all` and `--all-features`
- [ ] `mssql/CHANGELOG.md` updated for user-facing changes
- [ ] AI tool use, if any, disclosed (see "Using AI tools" in `mssql/CONTRIBUTING.md`)

<!-- For site changes under mssql-rust.github.io/: `npm run build` passes. -->
