# fcoverage must write the `coverage.lcov` that `coverage lcov` writes, byte by byte.

import shutil
import subprocess
import sys
from pathlib import Path

import coverage
import pytest
from coverage import CoverageData

ROOT = Path(__file__).resolve().parent.parent
RCFILE = ROOT / "bench" / "coverage.toml"
PY = [sys.executable, "-W", "ignore"]


def edge_cases(out: Path) -> Path:
    subprocess.run(
        [sys.executable, str(ROOT / "tests/edge_cases.py"), str(out)], check=True
    )
    return out


def coverage_sources(out: Path) -> Path:
    return Path(shutil.copytree(Path(coverage.__file__).parent, out))


CORPORA = {"edge_cases": edge_cases, "coverage_py": coverage_sources}


def generate(corpus: str, tmp_path: Path, file_hit: float) -> tuple[Path, Path]:
    src = CORPORA[corpus](tmp_path / "src")
    data = tmp_path / "data"
    subprocess.run(
        [
            *PY,
            str(ROOT / "bench/gen_coverage.py"),
            "--source",
            str(src),
            "--out",
            str(data),
            "--file-hit",
            str(file_hit),
        ],
        check=True,
        stdout=subprocess.DEVNULL,
    )
    return src, data / ".coverage"


def to_lines(arcs_file: Path, out: Path) -> Path:
    arcs = CoverageData(basename=str(arcs_file))
    arcs.read()
    lines = CoverageData(basename=str(out))
    lines.set_context("")
    lines.add_lines(
        {
            f: {n for arc in (arcs.arcs(f) or []) for n in arc if n > 0}
            for f in arcs.measured_files()
        }
    )
    lines.write()
    return out


def rcfile(tmp_path: Path, checksums: bool, skip_empty: bool = False) -> Path:
    rc = tmp_path / "rc.toml"
    text = RCFILE.read_text()
    if skip_empty:
        text = text.replace(
            "[tool.coverage.report]\n", "[tool.coverage.report]\nskip_empty = true\n"
        )
    if checksums:
        text += "\n[tool.coverage.lcov]\nline_checksums = true\n"
    rc.write_text(text)
    return rc


def run(tool: list[str], tmp_path: Path, dotcov: Path, rc: Path, args: list[str]):
    return subprocess.run(
        [*tool, "lcov", "-q", f"--rcfile={rc}", f"--data-file={dotcov}", *args],
        check=True,
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )


@pytest.mark.parametrize("corpus", CORPORA)
@pytest.mark.parametrize("kind", ["branch", "lines"])
@pytest.mark.parametrize("checksums", [False, True])
def test_matches_coverage_py(
    corpus: str, kind: str, checksums: bool, fcoverage: str, tmp_path: Path
) -> None:
    _, dotcov = generate(corpus, tmp_path, file_hit=1.0)
    if kind == "lines":
        dotcov = to_lines(dotcov, tmp_path / "lines.coverage")
    rc = rcfile(tmp_path, checksums)
    expected, actual = tmp_path / "expected.lcov", tmp_path / "actual.lcov"
    run([*PY, "-m", "coverage"], tmp_path, dotcov, rc, ["-o", str(expected)])
    run([fcoverage], tmp_path, dotcov, rc, ["-o", str(actual)])
    assert expected.read_text()
    assert actual.read_bytes() == expected.read_bytes()


@pytest.mark.parametrize("corpus", CORPORA)
def test_stdout(corpus: str, fcoverage: str, tmp_path: Path) -> None:
    _, dotcov = generate(corpus, tmp_path, file_hit=0.7)
    rc = rcfile(tmp_path, True)
    expected = run([*PY, "-m", "coverage"], tmp_path, dotcov, rc, ["-o", "-"])
    actual = run([fcoverage], tmp_path, dotcov, rc, ["-o", "-"])
    assert expected.stdout
    assert actual.stdout == expected.stdout


@pytest.mark.parametrize("corpus", CORPORA)
@pytest.mark.parametrize("skip_empty", [False, True])
def test_include_omit(
    corpus: str, skip_empty: bool, fcoverage: str, tmp_path: Path
) -> None:
    _, dotcov = generate(corpus, tmp_path, file_hit=0.9)
    rc = rcfile(tmp_path, True, skip_empty)
    for flags in (["--include=*/c*.py,*/p*.py"], ["--omit=*/p*.py,*/h*.py"]):
        expected, actual = tmp_path / "expected.lcov", tmp_path / "actual.lcov"
        run(
            [*PY, "-m", "coverage"], tmp_path, dotcov, rc, ["-o", str(expected), *flags]
        )
        run([fcoverage], tmp_path, dotcov, rc, ["-o", str(actual), *flags])
        assert expected.read_text()
        assert actual.read_bytes() == expected.read_bytes(), flags
