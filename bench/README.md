# Benchmarks

`gen_coverage.py` builds a branch-coverage `.coverage` file for a tree of Python
sources. It parses each file with coverage.py's own parser and walks the arc graph
from each code object's entry, so every recorded arc exists in the source and
`coverage xml` does the same work it does on real CI data. The result is
deterministic for a given `--seed`. `--copies N` mirrors the tree N times to scale
the file count.

The corpora are the sources of the packages pinned in the `bench` dependency group.

```bash
uv sync
SP=$(uv run python -c "import sysconfig; print(sysconfig.get_path('purelib'))")
uv run python bench/gen_coverage.py --source $SP/django --out bench/data/django
bench/bench.sh bench/data/django
```

`bench.sh` times `coverage xml` (including `uv run` startup), `fcoverage xml`, and
`fcoverage xml` on one thread, then checks that the two reports are identical. Both
tools read `bench/coverage.toml`, whose `partial_branches` uses lookahead the way many
projects' configs do.

`check.sh SOURCE_DIR WORK_DIR` generates data covering every file and diffs the
per-file analysis as well as the XML. Use it on any new corpus before trusting a
benchmark on it.

Most of fcoverage's CPU time goes to the regex scans. The lookahead patterns need the
backtracking engine. On a CI runner with 2 to 4 cores, expect a time between the
multi-thread and one-thread figures.
