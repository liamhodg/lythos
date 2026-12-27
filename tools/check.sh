#!/bin/sh
# The checks which do not need CEF, a display or a provider account.
set -eu
cd "$(dirname "$0")/.."
# Keep the existing wall-clock assertions out of competition with dozens of sibling tests.
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-2}"
rustc -Vv
cargo -V
uname -smr
git rev-parse HEAD
set -- --locked --workspace --exclude lythos --exclude lythos-stage
cargo fmt --all -- --check
cargo test "$@"
cargo clippy "$@" --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc "$@" --no-deps
