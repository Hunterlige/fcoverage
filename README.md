[![PyPI](https://img.shields.io/pypi/v/fcoverage?cacheSeconds=3600)](https://pypi.org/project/fcoverage/)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)
[![Python versions](https://img.shields.io/pypi/pyversions/fcoverage?cacheSeconds=3600)](https://pypi.org/project/fcoverage/)

# fcoverage

A fast, drop-in replacement for `coverage xml` and `coverage json`, written in Rust. It
reads the same `.coverage` file and `[tool.coverage.*]` config as coverage.py 7.17.5 on
CPython 3.14 and writes the same `coverage.xml` or `coverage.json`, byte for byte apart
from the timestamp.

<p align="center">
  <picture align="center">
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/Hunterlige/fcoverage/main/assets/benchmark-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="https://raw.githubusercontent.com/Hunterlige/fcoverage/main/assets/benchmark-light.svg">
    <img alt="Shows a bar chart with benchmark results." src="https://raw.githubusercontent.com/Hunterlige/fcoverage/main/assets/benchmark-light.svg">
  </picture>
</p>

<p align="center">
  <i>Writing <code>coverage.xml</code> for SymPy 1.14.0 (1,531 files, branch coverage), end to end. <a href="bench/README.md">Details</a>.</i>
</p>

## Install

```bash
pip install fcoverage
```

## Usage

```bash
fcoverage xml [--data-file PATH] [-o PATH] [--rcfile PATH]
fcoverage json [--data-file PATH] [-o PATH] [--rcfile PATH] [--pretty-print]
```

## How it works

Most of the time `coverage xml` and `coverage json` take goes to analyzing source files in
Python. fcoverage does the same analysis with ruff's parser, in parallel. It models which
lines CPython 3.14 compiles code for and ports coverage.py's branch analysis, its function
and class regions, and both report layouts.

## Limitations

fcoverage stops with an error rather than write a report that could differ. It rejects:

- config outside TOML (`.coveragerc`, `setup.cfg`, `tox.ini`)
- `[tool.coverage.paths]`, `run.plugins`, `run.relative_files`, `run.source`,
  `report.contexts`, and `json.show_contexts`
- source encodings other than UTF-8, ASCII, or Latin-1

Exclusion patterns use Rust regex syntax, and parse error messages are worded
differently.

## License

Apache-2.0. fcoverage ports code from
[coverage.py](https://github.com/coveragepy/coveragepy); see [NOTICE](NOTICE).
