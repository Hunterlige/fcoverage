# fcoverage

A fast, drop-in replacement for `coverage xml`, written in Rust. It reads the same
`.coverage` file and `[tool.coverage.*]` config as coverage.py 7.17.5 on CPython 3.14
and writes the same `coverage.xml`, byte for byte apart from the timestamp.

| corpus | files | `coverage xml` | `fcoverage xml` |
|--------|------:|---------------:|----------------:|
| Django 5.2.8 | 883 | 3.49 s | 0.052 s (67×) |
| SymPy 1.14.0 | 1,531 | 18.72 s | 0.197 s (95×) |

Apple M4 Max, 14 cores, hyperfine mean of 5 runs. See [bench/](bench/README.md) to
reproduce.

## Install

```bash
uv tool install git+https://github.com/Hunterlige/fcoverage
```

This builds from source and needs a Rust toolchain.

## Usage

```bash
fcoverage xml [--data-file PATH] [-o PATH] [--rcfile PATH]
```

Run it where you would run `coverage xml`. It also accepts `--fail-under`, `-i`,
`--include`, `--omit`, `--skip-empty`, and `-q`, with coverage.py's exit codes.

## How it works

Most of the time `coverage xml` takes goes to analyzing source files in Python. fcoverage
does the same analysis with ruff's parser, in parallel. It models which lines CPython
3.14 compiles code for and ports coverage.py's branch analysis and XML layout.

## Limitations

fcoverage stops with an error rather than write a report that could differ. It rejects:

- config outside TOML (`.coveragerc`, `setup.cfg`, `tox.ini`)
- `[tool.coverage.paths]`, `run.plugins`, `run.relative_files`, `run.source`, and
  `report.contexts`
- source encodings other than UTF-8, ASCII, or Latin-1

Exclusion patterns use Rust regex syntax, and parse error messages are worded
differently.

## Correctness

`uv run pytest` runs both tools over generated coverage data and asserts equal XML and
equal per-file analysis. `bench/check.sh SOURCE_DIR WORK_DIR` does the same for any
tree of Python files. A new coverage.py or CPython release can change the expected
output, so rerun the checks after bumping the pin in `pyproject.toml`.

## License

Apache-2.0. fcoverage ports code from
[coverage.py](https://github.com/coveragepy/coveragepy); see [NOTICE](NOTICE).
