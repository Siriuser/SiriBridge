#!/bin/sh
# Run all repository checks without downloading dependencies or contacting a provider.
set -eu
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --workspace --all-targets --frozen -- -D warnings
cargo test --workspace --frozen
