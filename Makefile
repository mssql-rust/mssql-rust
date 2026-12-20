# Repository-level tasks that don't belong to any one family's own tooling
# (cargo covers the Rust crate; npm covers the site's own build/dev tasks —
# this covers cross-cutting operations on the monorepo as a whole).

.PHONY: github-pages

# Publish mssql-rust.github.io/ (a monorepo subtree, spec/monorepo-github-pages/)
# to the standalone, read-only GitHub Pages export repo. Delegates to
# bin/make-github-pages (a standalone POSIX script, not inlined here) so it
# can be run and read on its own like any other bin/ script.
github-pages:
	bin/make-github-pages

# Check and test on the minimum supported Rust version (N-2) and on N-1.
.PHONY: ci-minimum-supported-rust-version
ci-minimum-supported-rust-version:
	bin/make-ci-minimum-supported-rust-version

.PHONY: test-benchmarks
test-benchmarks:
	bin/test-benchmarks

.PHONY: test-coverage
test-coverage:
	bin/test-coverage

.PHONY: smoke
smoke:
	bin/ci-local --smoke

.PHONY: test-changed
test-changed:
	bin/ci-local --changed

.PHONY: ci-fast
ci-fast:
	bin/ci-local --fast

.PHONY: test-ci-local
test-ci-local:
	bin/test-ci-local

.PHONY: install-hooks
install-hooks:
	bin/install-hooks
