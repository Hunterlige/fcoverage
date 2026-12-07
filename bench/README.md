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

Results on an Apple M4 Max (14 cores), hyperfine median of 5 runs:

| corpus | files | `coverage xml` | `fcoverage xml` | 1 thread |
|--------|------:|---------------:|----------------:|---------:|
| Django 5.2.8 | 883 | 3.49 s | 0.052 s (67×) | 0.245 s |
| SymPy 1.14.0 | 1,531 | 19.1 s | 0.20 s (95×) | 1.12 s |

The chart in the top-level README is drawn from hyperfine's results by `plot.py`, which
writes `assets/benchmark-light.svg` and `assets/benchmark-dark.svg`:

```bash
uv run python bench/plot.py bench/data/sympy/hyperfine.json
```

`check.sh SOURCE_DIR WORK_DIR` generates data covering every file and diffs the
per-file analysis as well as the XML. Use it on any new corpus before trusting a
benchmark on it.

Most of fcoverage's CPU time goes to the regex scans. The lookahead patterns need the
backtracking engine. On a CI runner with 2 to 4 cores, expect a time between the
multi-thread and one-thread figures.
