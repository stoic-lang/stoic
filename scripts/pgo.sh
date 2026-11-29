#!/bin/sh
# Build a profile-guided (PGO) release binary of stoic. Optional: normal
# builds never depend on it. See docs/research/05-optimization/toolchain.md.
#
#   rustup component add llvm-tools   # once: provides llvm-profdata
#   scripts/pgo.sh                    # -> target/pgo/stoic
#
# 1. builds an instrumented release binary (target/pgo/gen),
# 2. trains it: examples/bench.rs's generated specs (flat-100…10000, chain,
#    nest, results-50k, the language server) once each, then every command on
#    a git copy of spec/,
# 3. merges the profiles with the toolchain's own llvm-profdata (its LLVM
#    matches rustc's), and
# 4. rebuilds with -Cprofile-use into target/pgo/use, copied to target/pgo/stoic.
#
# Both builds pass --target explicitly, so RUSTFLAGS reach only stoic and its
# dependencies, not build scripts or proc macros (serde_derive); and their own
# target dirs, so target/release is left alone. They use [profile.release]
# (fat LTO); CARGO_PROFILE_RELEASE_LTO=false etc. override it for both. Rerun
# after changing src/: a profile of older code is partly discarded, with
# hash-mismatch warnings.
set -eu
cd "$(dirname "$0")/.."
root=$PWD
host=$(rustc -vV | sed -n 's/^host: //p')
profdata="$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-profdata"
if [ ! -x "$profdata" ]; then
  echo "pgo.sh: no $profdata; run: rustup component add llvm-tools" >&2
  exit 1
fi
out="$root/target/pgo"
rm -rf "$out/profiles" "$out/train" "$out/merged.profdata"
mkdir -p "$out/profiles" "$out/train"

echo "pgo.sh: building the instrumented binary" >&2
RUSTFLAGS="-Cprofile-generate=$out/profiles" \
  cargo build --release --quiet --target "$host" --target-dir "$out/gen"
gen="$out/gen/$host/release/stoic"
# The driver is built normally: only the stoic it spawns writes profiles.
cargo build --release --quiet --example bench
export LLVM_PROFILE_FILE="$out/profiles/stoic-%p-%m.profraw"

echo "pgo.sh: training on generated specs" >&2
target/release/examples/bench --stoic "$gen" --out "$out/train/bench" --runs 1 >/dev/null

echo "pgo.sh: training on spec/" >&2
s="$out/train/spec"
cp -R spec "$s"
(
  cd "$s"
  git init -q -b main .
  git add -A
  git -c user.name=pgo -c user.email=pgo@example.invalid commit -qm base
  "$gen" . >/dev/null
  "$gen" . --format json >/dev/null
  "$gen" . --format spec >/dev/null
  "$gen" tests . >/dev/null
  "$gen" tests . --format json >results.json
  "$gen" check . >/dev/null 2>&1 || true
  "$gen" brief . >/dev/null
  "$gen" segments >/dev/null
  "$gen" fmt --check . >/dev/null
  # Every locked test passes, so verify reads a whole results file.
  sed -n 's/^    "id": "\(.*\)",$/pass \1/p' results.json >results.txt
  "$gen" verify results.txt >/dev/null 2>&1 || true
  "$gen" verify results.txt --against HEAD >/dev/null 2>&1 || true
  printf '\n' >>values.stoic
  "$gen" lock . >/dev/null 2>&1 || true
  "$gen" merge-lock --check stoic.lock stoic.lock >/dev/null 2>&1 || true
)

echo "pgo.sh: merging $(ls "$out/profiles" | wc -l | tr -d ' ') profiles" >&2
"$profdata" merge -o "$out/merged.profdata" "$out/profiles"

echo "pgo.sh: building with the profile" >&2
# A stale profile warns of hash mismatches by default; PGO_VERBOSE=1 also
# lists the functions training never ran (~70, mostly drop glue).
use="-Cprofile-use=$out/merged.profdata"
if [ -n "${PGO_VERBOSE:-}" ]; then
  use="$use -Cllvm-args=-pgo-warn-missing-function"
fi
RUSTFLAGS="$use" cargo build --release --quiet --target "$host" --target-dir "$out/use"
cp "$out/use/$host/release/stoic" "$out/stoic"
echo "$out/stoic"
