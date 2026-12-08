import os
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


@pytest.fixture(scope="session")
def fcoverage() -> str:
    found = os.environ.get("FCOVERAGE") or shutil.which("fcoverage")
    if found:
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
    return Path(shutil.copytree(Path(coverage.__file__).parent, out))


CORPORA = {"edge_cases": edge_cases, "coverage_py": coverage_sources}


def lines_only(src: Path, dst: Path) -> None:
    arcs = CoverageData(basename=str(src))
    arcs.read()
    lines = CoverageData(basename=str(dst))
    lines.set_context("")
    lines.add_lines(
        {
            name: sorted({n for arc in arcs.arcs(name) or [] for n in arc if n > 0})
            for name in arcs.measured_files()
        }
    )
    lines.write()


@pytest.fixture(
    scope="session",
    params=[(c, k) for c in CORPORA for k in ("arcs", "lines")],
    ids=lambda p: "-".join(p),
)
def project(request, tmp_path_factory) -> tuple[Path, Path]:
    corpus, kind = request.param
    root = tmp_path_factory.mktemp(f"{corpus}_{kind}")
    src = CORPORA[corpus](root / "src")
    data = root / "data"
    subprocess.run(
        [
            *PY,
            str(ROOT / "bench/gen_coverage.py"),
            "--source",
            str(src),
            "--out",
            str(data),
            "--file-hit",
            "0.85",
            "--take",
            "0.6",
        ],
        check=True,
    )
    dotcov = data / ".coverage"
    if kind == "lines":
        lines_only(dotcov, data / "lines.coverage")
        dotcov = data / "lines.coverage"
    return root, dotcov


def sample_names(root: Path) -> list[str]:
    return sorted(str(p.relative_to(root)) for p in (root / "src").rglob("*.py"))[:3]


OPTIONS = [
    [],
    ["-m"],
    ["--show-missing"],
    ["--skip-covered"],
    ["--skip-covered", "--no-skip-covered"],
    ["--skip-empty"],
    ["--skip-covered", "--skip-empty", "-m"],
    ["--precision=0"],
    ["--precision=1"],
    ["--precision=3", "-m"],
    ["--format=text"],
    ["--format=markdown"],
    ["--format=markdown", "-m"],
    ["--format=markdown", "--skip-covered", "--skip-empty", "--precision=2"],
    ["--format=total"],
    ["--format=total", "--precision=3"],
    ["--format=bogus"],
    ["--sort=name"],
    ["--sort=-name"],
    ["--sort=stmts"],
    ["--sort=-stmts", "-m"],
    ["--sort=miss"],
    ["--sort=-miss"],
    ["--sort=branch"],
    ["--sort=brpart"],
    ["--sort=-brpart", "--format=markdown"],
    ["--sort=cover"],
    ["--sort=-cover", "--precision=2"],
    ["--sort=+Cover"],
    ["--sort=bogus"],
    ["--sort=bogus", "--format=total"],
    ["--sort=-"],
    ["--fail-under=50"],
    ["--fail-under=100"],
    ["--fail-under=99.5", "--precision=2"],
    ["--fail-under=0.5", "--format=total"],
    ["--include=*/__init__.py"],
    ["--include=*/__init__.py", "--skip-covered"],
    ["--omit=*/__init__.py,*/p*"],
    ["--omit=*", "--skip-covered"],
    ["--include=nothing*"],
    ["-i"],
    ["--contexts=nothing"],
    ["--contexts=.*"],
    ["--sort=miss", "-m", "--skip-covered", "--format=markdown", "--precision=1"],
]


def run(tool: list[str], args: list[str], root: Path, dotcov: Path):
    proc = subprocess.run(
        [*tool, "report", f"--rcfile={RCFILE}", f"--data-file={dotcov}", *args],
        check=False,
        cwd=root,
        capture_output=True,
        text=True,
    )
    return proc.returncode, proc.stdout


@pytest.mark.parametrize("args", OPTIONS, ids=lambda a: " ".join(a) or "plain")
def test_report_matches_coverage_py(args, project, fcoverage) -> None:
    root, dotcov = project
    expected = run([*PY, "-m", "coverage"], args, root, dotcov)
    actual = run([fcoverage], args, root, dotcov)
    assert actual == expected


def test_report_with_module_arguments(project, fcoverage) -> None:
    root, dotcov = project
    names = sample_names(root)
    for args in (names, [*names[:1], "-m"], [*names, "--format=markdown"]):
        assert run([fcoverage], args, root, dotcov) == run(
            [*PY, "-m", "coverage"], args, root, dotcov
        )


@pytest.mark.parametrize(
    "config",
    [
        "show_missing = true\nskip_covered = true\nprecision = 2\n",
        "format = markdown\nsort = -miss\nskip_empty = true\n",
        "format = total\nprecision = 1\nfail_under = 95\n",
        "sort = bogus\n",
        "format = bogus\n",
        "include = */__init__.py\n",
    ],
)
def test_report_config_options(config, project, fcoverage) -> None:
    root, dotcov = project
    rc = root / "report.ini"
    rc.write_text(f"[run]\nbranch = true\n[report]\n{config}")

    def go(tool):
        proc = subprocess.run(
            [*tool, "report", f"--rcfile={rc}", f"--data-file={dotcov}"],
            check=False,
            cwd=root,
            capture_output=True,
            text=True,
        )
        return proc.returncode, proc.stdout

    assert go([fcoverage]) == go([*PY, "-m", "coverage"])
