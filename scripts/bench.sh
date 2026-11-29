#!/bin/sh
# Benchmark the release binary on generated specs (see examples/bench.rs).
#
#   scripts/bench.sh                      # every case, 5 runs each, with phases
#   scripts/bench.sh --only flat-1000,lsp-1000 --runs 9
#
# Generated specs go to target/bench (never committed); the Markdown table
# is printed and saved to target/bench/results.md.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --quiet
cargo build --release --quiet --example bench
mkdir -p target/bench
target/release/examples/bench --stoic target/release/stoic --out target/bench --phases "$@" \
  | tee target/bench/results.md
