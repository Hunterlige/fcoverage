[![PyPI](https://badge.fury.io/py/fcoverage.svg)](https://pypi.org/project/fcoverage/)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)
[![Python versions](https://img.shields.io/badge/python-3.11%20%7C%203.12%20%7C%203.13%20%7C%203.14%20%7C%203.15-blue)](https://pypi.org/project/fcoverage/)

# fcoverage

A fast, drop-in replacement for the `coverage` command, written in Rust. It reads the
same `.coverage` files and config as coverage.py 7.17.5, takes the same options, and
prints and writes the same output, byte for byte apart from timestamps.

- ⚡️ 96x faster than `coverage xml` on SymPy, 67x on Django
- 🎯 Same reports as coverage.py 7.17.5, byte for byte
- 🧩 `report`, `xml`, `json`, `lcov`, and `html`, plus `combine` and `erase`
- 🪶 One Rust binary, installable via pip, with no Python dependencies
- 🐍 Python 3.11 to 3.15
- 🧵 Analyzes source files in parallel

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

Replace `coverage` with `fcoverage`:

```bash
fcoverage combine
fcoverage report -m
fcoverage xml -o coverage.xml
fcoverage html
```

`report`, `xml`, `json`, `lcov`, `html`, `combine`, `erase`, and `help` run in Rust.
`run` and `debug` hand their arguments to `python -m coverage`, using the Python in
`FCOVERAGE_PYTHON`, else the `python` next to the fcoverage binary, else `python3`.
`annotate` is not supported, since coverage.py marks it obsolete.

The reports also come out as coverage.py's would on that same Python, since the Python
version decides which lines count as statements.

## How it works

Most of the time a coverage.py report takes goes to analyzing source files in Python. fcoverage does the same analysis with ruff's parser, in parallel. It models which
lines CPython 3.11 to 3.15 compile code for and ports coverage.py's branch analysis, its function
and class regions, and every report layout.

## Limitations

fcoverage stops with an error rather than write a report that could differ. It rejects:

- `run.plugins`, because plugins are Python code
- source encodings other than UTF-8, ASCII, or Latin-1

## License

Apache-2.0. fcoverage ports code from
[coverage.py](https://github.com/coveragepy/coveragepy); see [NOTICE](NOTICE).
