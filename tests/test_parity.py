"""fcoverage must write what `coverage xml` and `coverage json` write, byte by byte."""

import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

import coverage
import pytest

ROOT = Path(__file__).resolve().parent.parent
RCFILE = ROOT / "bench" / "coverage.toml"


@pytest.fixture(scope="session")
def fcoverage() -> str:
    found = os.environ.get("FCOVERAGE") or shutil.which("fcoverage")
    if found:
        # The tests run fcoverage from a temp dir, so a relative path would miss.
        return os.path.abspath(found)
    subprocess.run(
        [
            "cargo",
            "build",
            "--release",
            "--quiet",
            "--manifest-path",
            str(ROOT / "crates/fcoverage/Cargo.toml"),
        ],
        check=True,
    )
    return str(ROOT / "crates/fcoverage/target/release/fcoverage")


def edge_cases(out: Path) -> Path:
    subprocess.run(
        [sys.executable, str(ROOT / "tests/edge_cases.py"), str(out)], check=True
    )
    return out


def coverage_sources(out: Path) -> Path:
    # Copied so the generated data names files under tmp_path, like a project's would.
    return Path(shutil.copytree(Path(coverage.__file__).parent, out))


CORPORA = {"edge_cases": edge_cases, "coverage_py": coverage_sources}


def normalize(xml: str) -> str:
    return re.sub(r' timestamp="\d+"', "", xml)


def normalize_json(report: str) -> str:
    return re.sub(r'"timestamp": "[^"]*"', '"timestamp": ""', report)


def load(path: Path) -> dict[str, dict]:
    return {row["file"]: row for row in map(json.loads, path.read_text().splitlines())}


@pytest.mark.parametrize("corpus", CORPORA)
def test_matches_coverage_py(corpus: str, fcoverage: str, tmp_path: Path) -> None:
    src = CORPORA[corpus](tmp_path / "src")
    data = tmp_path / "data"
    py = [sys.executable, "-W", "ignore"]
    subprocess.run(
        [
            *py,
            str(ROOT / "bench/gen_coverage.py"),
            "--source",
            str(src),
            "--out",
            str(data),
            "--file-hit",
            "1.0",
        ],
        check=True,
    )
    dotcov = data / ".coverage"
    rc = f"--rcfile={RCFILE}"
    subprocess.run(
        [
            *py,
            "-m",
            "coverage",
            "xml",
            "-q",
            rc,
            f"--data-file={dotcov}",
            "-o",
            str(data / "expected.xml"),
        ],
        check=True,
        cwd=tmp_path,
    )
    reference = subprocess.run(
        [*py, str(ROOT / "tests/reference.py"), str(dotcov), str(RCFILE)],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    (data / "expected.jsonl").write_text(reference)
    subprocess.run(
        [
            fcoverage,
            "xml",
            "-q",
            rc,
            f"--data-file={dotcov}",
            "-o",
            str(data / "actual.xml"),
            "--dump-analysis",
            str(data / "actual.jsonl"),
        ],
        check=True,
        cwd=tmp_path,
    )

    expected, actual = load(data / "expected.jsonl"), load(data / "actual.jsonl")
    assert expected.keys() == actual.keys()
    mismatched = {
        name: sorted(
            k for k in expected[name] if expected[name][k] != actual[name].get(k)
        )
        for name in expected
        if expected[name] != {k: actual[name].get(k) for k in expected[name]}
    }
    assert mismatched == {}
    assert normalize((data / "actual.xml").read_text()) == normalize(
        (data / "expected.xml").read_text()
    )

    for flags in ([], ["--pretty-print"]):
        reports = {}
        for name, tool in (
            ("expected", [*py, "-m", "coverage"]),
            ("actual", [fcoverage]),
        ):
            out = data / f"{name}.json"
            subprocess.run(
                [
                    *tool,
                    "json",
                    "-q",
                    rc,
                    f"--data-file={dotcov}",
                    "-o",
                    str(out),
                    *flags,
                ],
                check=True,
                cwd=tmp_path,
            )
            reports[name] = normalize_json(out.read_text())
        assert reports["actual"] == reports["expected"], flags
