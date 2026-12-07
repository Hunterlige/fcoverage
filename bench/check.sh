#!/usr/bin/env bash
# Check fcoverage against coverage.py over one tree of Python sources.
# Usage: bench/check.sh SOURCE_DIR WORK_DIR
# Generates coverage data for SOURCE_DIR into WORK_DIR, then compares the two
# tools' per-file analysis and their XML reports.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
cd "$here/.."
source="$1"
work="$2"
rc=bench/coverage.toml
py=(uv run --group bench python -W ignore)
cargo build --release --quiet --manifest-path crates/fcoverage/Cargo.toml

"${py[@]}" bench/gen_coverage.py --source "$source" --out "$work" --file-hit 1.0
"${py[@]}" -m coverage xml -q --rcfile=$rc --data-file="$work/.coverage" -o "$work/coverage.xml"
"${py[@]}" tests/reference.py "$work/.coverage" "$rc" > "$work/reference.jsonl"
crates/fcoverage/target/release/fcoverage xml -q --rcfile=$rc --data-file="$work/.coverage" \
  -o "$work/fcoverage.xml" --dump-analysis "$work/fcoverage.jsonl"
"${py[@]}" tests/diff_analysis.py "$work/reference.jsonl" "$work/fcoverage.jsonl"
bench/xmldiff.sh "$work/coverage.xml" "$work/fcoverage.xml"
