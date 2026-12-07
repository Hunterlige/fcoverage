"""Diff fcoverage's per-file analysis against coverage.py's, field by field.

    python tests/reference.py DATA > ref.jsonl
    fcoverage xml --data-file DATA -o out.xml --dump-analysis got.jsonl
    python tests/diff_analysis.py ref.jsonl got.jsonl

Prints each mismatch as file, field, what only coverage.py has, what only fcoverage
has; then a count per field. Exits 1 on any mismatch.
"""

import json
import sys
from collections import Counter


def load(path: str) -> dict[str, dict]:
    with open(path) as f:
        return {row["file"]: row for row in map(json.loads, f)}


def as_set(value: list[object] | dict[str, object]) -> set[object]:
    if isinstance(value, dict):
        return {(k, json.dumps(v)) for k, v in value.items()}
    return {json.dumps(v) for v in value}


def main() -> int:
    expected, actual = load(sys.argv[1]), load(sys.argv[2])
    limit = int(sys.argv[3]) if len(sys.argv) > 3 else 20
    bad: Counter[str] = Counter()
    bad_files = set()
    for name in sorted(actual.keys() - expected.keys()):
        print(f"{name}: not in the reference")
        bad["extra file"] += 1
    for name, got in sorted(actual.items()):
        want = expected.get(name)
        if want is None:
            continue
        if "error" in got:
            print(f"{name}: {got['error']}")
            bad["error"] += 1
            bad_files.add(name)
            continue
        for field in sorted(want.keys() - {"file"}):
            if field not in got:
                continue
            w, g = as_set(want[field]), as_set(got[field])
            if w != g:
                bad[field] += 1
                bad_files.add(name)
                if bad[field] <= limit:
                    print(
                        f"{name}: {field}: coverage.py only {sorted(w - g, key=str)[:12]}, fcoverage only {sorted(g - w, key=str)[:12]}"
                    )
    compared = len(actual.keys() & expected.keys())
    print(
        f"{compared} files compared, {len(bad_files)} with mismatches; by field: {dict(bad) or 'none'}"
    )
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
