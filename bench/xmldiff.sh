#!/usr/bin/env bash
# Diff two coverage XML reports, ignoring the timestamp and coverage.py version stamps.
# Usage: bench/xmldiff.sh expected.xml actual.xml
set -euo pipefail
norm() {
  sed -E \
    -e 's/ timestamp="[0-9]+"//' \
    -e 's/ version="[^"]*"//' \
    -e 's#coverage.readthedocs.io/en/[^ ]*#coverage.readthedocs.io#' \
    "$1"
}
diff <(norm "$1") <(norm "$2") && echo "identical"
