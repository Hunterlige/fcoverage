#!/usr/bin/env bash
# Time `coverage xml` against `fcoverage xml` on one generated dataset.
# Usage: bench/bench.sh bench/data/NAME
set -euo pipefail
cd "$(dirname "$0")/.."
dir="$1"
rc=bench/coverage.toml
cargo build --release --quiet --manifest-path crates/fcoverage/Cargo.toml
hyperfine --warmup 1 --runs 5 --export-json "$dir/hyperfine.json" \
  -n coverage.py "uv run --group bench coverage xml -q --rcfile=$rc --data-file=$dir/.coverage -o $dir/coverage.xml" \
  -n fcoverage "crates/fcoverage/target/release/fcoverage xml -q --rcfile=$rc --data-file=$dir/.coverage -o $dir/fcoverage.xml" \
  -n fcoverage-1-thread "env RAYON_NUM_THREADS=1 crates/fcoverage/target/release/fcoverage xml -q --rcfile=$rc --data-file=$dir/.coverage -o $dir/fcoverage.xml"
bench/xmldiff.sh "$dir/coverage.xml" "$dir/fcoverage.xml"
