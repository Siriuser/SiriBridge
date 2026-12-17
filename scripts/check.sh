#!/bin/sh
# Run all repository checks without downloading dependencies or contacting a provider.
set -eu
cd "$(dirname "$0")/.."
npm --prefix apps/desktop run build
npm --prefix apps/desktop test
cargo fmt --all --check
cargo clippy --workspace --all-targets --frozen -- -D warnings
cargo test --workspace --frozen
