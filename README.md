# fcoverage

A Rust replacement for `coverage xml`. It reads the same `.coverage` file and the same
`[tool.coverage.*]` config as coverage.py 7.17.5 on CPython 3.14, and writes the same
`coverage.xml` byte for byte. Only the `timestamp` attribute differs. It runs 65 to 95
times faster.

| corpus | files | `.coverage` | `coverage xml` | `fcoverage xml` | 1 thread |
|--------|------:|------------:|---------------:|----------------:|---------:|
| Django 5.2.8 | 883 | 2.6 MB | 3.49 s | 0.052 s (67×) | 0.245 s |
| SymPy 1.14.0 | 1,531 | 11 MB | 18.72 s | 0.197 s (95×) | 1.096 s |

Apple M4 Max, 14 cores, warm file cache, hyperfine mean of 5 runs. fcoverage also uses
about 8× less memory. See [bench/README.md](bench/README.md) to reproduce.

## Install

```bash
uv tool install git+https://github.com/Hunterlige/fcoverage
```

This builds from source, so it needs a Rust toolchain until wheels are on PyPI. Or build
it yourself with `cargo build --release --manifest-path crates/fcoverage/Cargo.toml`.

## Usage

```bash
fcoverage xml [--data-file PATH] [-o PATH] [--rcfile PATH]
```

Run it where you would run `coverage xml`. It reads `pyproject.toml` there, unless
`--rcfile` or `COVERAGE_RCFILE` names another TOML file. It also accepts
`--fail-under`, `-i`, `--include`, `--omit`, `--skip-empty`, and `-q`, with the same
exit codes: 1 for an error, 2 when total coverage is under `fail_under`.

## How it works

`coverage xml` spends about three quarters of its time analyzing source files in
Python: tokenizing, compiling to find the executable lines, and walking the AST to
find the possible branches. fcoverage does that analysis with ruff's parser and runs
the files in parallel.

- `statements.rs` finds the executable lines. coverage.py reads them from the line
  tables of compiled bytecode, so this module models what CPython 3.14 emits code for:
  no code after `return`, under constant tests, for bare annotations, `global`, or
  function docstrings, and code for `except` and `case` lines.
- `tokens.rs` maps each line of a multi-line statement to its first line and extends
  an excluded `def`, `class`, or block header to its whole suite.
- `arcs.rs` ports coverage.py's `AstArcAnalyzer`: possible arcs, exit counts, and the
  `with` exit fix-ups.
- `pyregex.rs` runs the exclusion and partial-branch patterns, sending lookaround
  patterns to `fancy-regex` and the rest to `regex`.
- `report.rs` and `xml.rs` port `Analysis` and `XmlReporter`, including the layout of
  minidom's `toprettyxml`.

## What it rejects

fcoverage stops with an error instead of writing a report that could differ:

- Config in `.coveragerc`, `setup.cfg`, or `tox.ini`. Only TOML is read.
- `[tool.coverage.paths]`, `run.plugins`, `run.relative_files`, `run.source`, and
  `report.contexts`.
- A data file schema other than version 7.
- A source encoding other than UTF-8, ASCII, or Latin-1.

## Known differences

- ruff's parser accepts some files that CPython rejects only when it compiles them,
  such as a `match` whose alternatives bind different names. coverage.py reports
  "Couldn't parse" for those. fcoverage analyzes them.
- Parse error messages are worded differently. Exit codes and `-i` match.
- Patterns use Rust regex syntax. A pattern only Python's `re` accepts fails at startup
  and the error names it.
- A relative path in the data file resolves against the current directory only.
- With measured files outside the current directory, coverage.py orders `<source>`
  entries by set iteration, which varies between runs. fcoverage uses first-seen order.

## Correctness

`tests/test_parity.py` runs both tools over generated coverage data and asserts equal
XML and equal per-file analysis: statements, exclusions, multi-line map, possible
arcs, exit counts, and missing branches. It covers 90 edge-case snippets
(`tests/edge_cases.py`) and coverage.py's own source.

```bash
uv run pytest
bench/check.sh SOURCE_DIR bench/data/NAME   # any tree of .py files
```

Checked with zero mismatches: the Django and SymPy corpora above, plus about 18,000
files from numpy, pandas, scipy, and other site-packages, and a 2,000-file private codebase.

A new coverage.py or CPython release can change the expected output. Bump the pin in
`pyproject.toml` and rerun the checks.

## License

Apache-2.0, as fcoverage ports code from
[coverage.py](https://github.com/coveragepy/coveragepy). See [NOTICE](NOTICE).
