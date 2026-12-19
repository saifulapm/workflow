#!/usr/bin/env bash
# Every check of this repo, stopping at the first red one: each crate's format,
# lint and tests, the two wasm crates' lint, and the shell suite.
# tests/suite.sh runs it in a copy of its own.

set -e
cd -- "$(dirname -- "$0")/.."

bash tests/needs.sh
for c in mem workflow hub hubpages; do
	cargo fmt --check --manifest-path "$c/Cargo.toml"
	cargo clippy -q --manifest-path "$c/Cargo.toml" --all-targets -- -D warnings
	cargo test -q --manifest-path "$c/Cargo.toml"
done
cargo clippy -q --manifest-path hubpages/Cargo.toml --target wasm32-unknown-unknown -- -D warnings
cargo fmt --check --manifest-path hubweb/Cargo.toml
cargo clippy -q --manifest-path hubweb/Cargo.toml --target wasm32-unknown-unknown -- -D warnings
cargo test -q --manifest-path hubweb/Cargo.toml
bash tests/run.sh
