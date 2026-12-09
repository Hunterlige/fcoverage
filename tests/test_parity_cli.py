# fcoverage's commands must behave as coverage.py's do: output, exit status, and files.

import difflib
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import textwrap
from collections.abc import Callable
from pathlib import Path

import pytest

PY = [sys.executable, "-W", "ignore"]

PKG = {
    "pkg/__init__.py": "",
    "pkg/m.py": """\
        def f(x):
            if x > 0:
                return "pos"
            elif x < 0:
                return "neg"
            return "zero"

        def g(n):
            total = 0
            for i in range(n):
                if i % 2:
                    total += i
            return total  # pragma: no cover
        """,
    "pkg/other.py": """\
        def h():
            return 1
        """,
    "main.py": """\
        import sys
        from pkg.m import f, g
        print(f(int(sys.argv[1])), g(3))
        """,
}


def write_tree(root: Path, files: dict[str, str]) -> None:
    for name, text in files.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(textwrap.dedent(text))


def coverage_run(root: Path, *args: str, env: dict[str, str] | None = None) -> None:
    subprocess.run(
        [*PY, "-m", "coverage", "run", *args],
        cwd=root,
        check=True,
        capture_output=True,
        env={**os.environ, **(env or {})},
    )


def sql_dump(path: Path) -> list:
    if not path.exists():
        return ["<missing>"]
    con = sqlite3.connect(path)
    try:
        rows = []
        for query in [
            "select key, value from meta where key not in ('when', 'sys_argv', 'hash') order by key",
            "select path from file order by path",
            "select context from context order by context",
            (
                "select f.path, c.context, a.fromno, a.tono from arc a"
                " join file f on f.id = a.file_id join context c on c.id = a.context_id"
                " order by 1, 2, 3, 4"
            ),
            (
                "select f.path, c.context, hex(l.numbits) from line_bits l"
                " join file f on f.id = l.file_id join context c on c.id = l.context_id"
                " order by 1, 2"
            ),
            "select f.path, t.tracer from tracer t join file f on f.id = t.file_id order by 1",
        ]:
            rows.append(con.execute(query).fetchall())
        return rows
    except sqlite3.DatabaseError as err:
        return [f"<{err}>"]
    finally:
        con.close()


def normalize_text(text: str) -> str:
    text = re.sub(r' timestamp="\d+"', "", text)
    text = re.sub(r'"timestamp": "[^"]*"', '"timestamp": ""', text)
    # Python's warnings module shows where the warning came from.
    text = re.sub(r"(?m)^\S*\.py:\d+: CoverageWarning: ", "CoverageWarning: ", text)
    text = re.sub(r"(?m)^  \S.*\n", "", text)
    return text


def sorted_contexts(value: object) -> object:
    # coverage.py lists a line's contexts in set order, which varies by run.
    if isinstance(value, dict):
        return {
            key: (
                {line: sorted(names) for line, names in sorted(item.items())}
                if key == "contexts"
                else sorted_contexts(item)
            )
            for key, item in value.items()
        }
    return value


def snapshot(root: Path) -> dict[str, object]:
    out: dict[str, object] = {}
    for path in sorted(root.rglob("*")):
        rel = path.relative_to(root).as_posix()
        if path.is_dir() or "__pycache__" in rel:
            continue
        if rel.endswith(".py"):
            continue
        if re.search(r"(^|/)\.coverage(\.|$)", rel) or rel.endswith(".db"):
            out[rel] = sql_dump(path)
        else:
            try:
                text = path.read_text()
                if rel.endswith(".json"):
                    text = json.dumps(sorted_contexts(json.loads(text)))
                out[rel] = normalize_text(text)
            except UnicodeDecodeError:
                out[rel] = path.read_bytes()
    return out


def parallel_names(snap: dict[str, object]) -> dict[str, object]:
    # Parallel data file names carry a host, a pid, and random letters.
    renamed: dict[str, object] = {}
    for name, value in snap.items():
        renamed[re.sub(r"\.pid\d+\.X\w+x(\.H\w+h)?$", ".pid.X", name)] = value
    return dict(sorted(renamed.items(), key=lambda kv: (kv[0], repr(kv[1]))))


Setup = Callable[[Path], None]


def compare(
    tmp_path: Path,
    fcoverage: str,
    setup: Setup,
    commands: list[list[str]],
    env: dict[str, str] | None = None,
) -> None:
    pristine = tmp_path / "pristine"
    pristine.mkdir()
    setup(pristine)
    results = {}
    for name, tool in (
        ("coverage", [sys.executable, "-m", "coverage"]),
        ("fcoverage", [fcoverage]),
    ):
        work = tmp_path / "work"
        if work.exists():
            shutil.rmtree(work)
        shutil.copytree(pristine, work, symlinks=True)
        runs = []
        for command in commands:
            proc = subprocess.run(
                [*tool, *command],
                check=False,
                cwd=work,
                capture_output=True,
                text=True,
                env={**os.environ, **(env or {})},
            )
            runs.append(
                (
                    command,
                    proc.returncode,
                    normalize_text(proc.stdout.replace("fcoverage", "coverage")),
                    normalize_text(proc.stderr.replace("fcoverage", "coverage")),
                )
            )
        results[name] = (runs, parallel_names(snapshot(work)))
    expected_runs, expected_files = results["coverage"]
    actual_runs, actual_files = results["fcoverage"]
    for expected, actual in zip(expected_runs, actual_runs):
        assert actual == expected
    for name in sorted(set(expected_files) | set(actual_files)):
        want, got = expected_files.get(name), actual_files.get(name)
        if isinstance(want, str) and isinstance(got, str) and want != got:
            diff = "".join(
                difflib.unified_diff(want.splitlines(True), got.splitlines(True))
            )
            pytest.fail(f"{name} differs:\n{diff}")
    assert actual_files == expected_files


def project(
    *runs: tuple[str, ...],
    files: dict[str, str] | None = None,
    config: dict[str, str] | None = None,
) -> Setup:
    def setup(root: Path) -> None:
        write_tree(root, {**PKG, **(files or {})})
        for args in runs:
            coverage_run(root, *args)
        write_tree(root, config or {})

    return setup


BRANCH_PARALLEL = project(
    ("-p", "--branch", "--context=one", "main.py", "1"),
    ("-p", "--branch", "--context=two", "main.py", "-1"),
    ("-p", "--branch", "main.py", "0"),
)
LINE_PARALLEL = project(
    ("-p", "main.py", "1"),
    ("-p", "main.py", "-1"),
)


@pytest.mark.parametrize(
    "setup, commands",
    [
        pytest.param(BRANCH_PARALLEL, [["combine"]], id="combine-branch"),
        pytest.param(LINE_PARALLEL, [["combine"]], id="combine-lines"),
        pytest.param(BRANCH_PARALLEL, [["combine", "--keep"]], id="combine-keep"),
        pytest.param(BRANCH_PARALLEL, [["combine", "-q"]], id="combine-quiet"),
        pytest.param(
            project(("main.py", "1"), ("-p", "main.py", "-1")),
            [["combine", "--append"]],
            id="combine-append",
        ),
        pytest.param(
            project(("main.py", "1"), ("-p", "main.py", "-1")),
            [["combine"]],
            id="combine-replaces",
        ),
        pytest.param(project(("main.py", "1")), [["combine"]], id="combine-nothing"),
        pytest.param(
            LINE_PARALLEL, [["combine", "nowhere"]], id="combine-missing-path"
        ),
        pytest.param(
            project(("-p", "main.py", "1"), files={"sub/x.txt": ""}),
            [["combine", "."], ["combine", "sub"]],
            id="combine-paths",
        ),
        pytest.param(
            project(("-p", "main.py", "1"), ("-p", "--branch", "main.py", "-1")),
            [["combine"]],
            id="combine-mixed",
        ),
        pytest.param(
            project(
                ("-p", "main.py", "1"), files={".coverage.bad.pid1.Xabcdefx": "junk"}
            ),
            [["combine"]],
            id="combine-corrupt",
        ),
        pytest.param(
            BRANCH_PARALLEL, [["xml"], ["json", "--pretty-print"]], id="auto-combine"
        ),
        pytest.param(BRANCH_PARALLEL, [["xml", "--keep-combined"]], id="keep-combined"),
        pytest.param(
            BRANCH_PARALLEL,
            [["json", "--show-contexts", "--contexts=one"]],
            id="contexts",
        ),
        pytest.param(BRANCH_PARALLEL, [["erase"]], id="erase"),
        pytest.param(
            project(
                ("-p", "main.py", "1"),
                config={".coveragerc": "[run]\nparallel = true\n"},
            ),
            [["erase"]],
            id="erase-parallel",
        ),
        pytest.param(project(), [["xml"], ["json"], ["lcov"]], id="no-data"),
        pytest.param(
            project(("main.py", "1")), [["xml", "-o", "-", "pkg/m.py"]], id="morfs"
        ),
        pytest.param(
            project(("main.py", "1")), [["xml", "--fail-under=99"]], id="fail-under"
        ),
        pytest.param(
            project(("main.py", "1")),
            [["xml", "--fail-under=12.5"]],
            id="fail-under-ok",
        ),
        pytest.param(
            project(("main.py", "1")),
            [
                ["xml", "--include=*/pkg/*", "-o", "-"],
                ["json", "--omit=*/m.py", "-o", "-"],
            ],
            id="include-omit",
        ),
    ],
)
def test_commands(
    tmp_path: Path, fcoverage: str, setup: Setup, commands: list[list[str]]
) -> None:
    compare(tmp_path, fcoverage, setup, commands)


CONFIGS = {
    "coveragerc": {
        ".coveragerc": """\
            [run]
            branch = True
            [report]
            precision = 2
            exclude_lines =
                pragma: no cover
                return "neg"
            omit = */other.py
            [xml]
            output = out/cov.xml
            [json]
            pretty_print = yes
            """,
    },
    "setup-cfg": {
        "setup.cfg": """\
            [metadata]
            name = x
            [coverage:report]
            exclude_also =
                def g
            fail_under = 90
            """,
    },
    "tox-ini": {
        "tox.ini": """\
            [tox]
            envlist = py
            [coverage:xml]
            package_depth = 1
            """,
    },
    "pyproject": {
        "pyproject.toml": """\
            [tool.coverage.report]
            partial_branches = ["if x > 0"]
            ignore_errors = true
            [tool.coverage.json]
            output = "${OUTDIR-dflt}/c.json"
            """,
    },
    "unknown-option": {".coveragerc": "[report]\nbogus = 1\n"},
    "bad-boolean": {".coveragerc": "[report]\nskip_empty = maybe\n"},
    "bad-int": {".coveragerc": "[report]\nprecision = x\n"},
    "no-section": {".coveragerc": "precision = 1\n"},
}


@pytest.mark.parametrize("name", CONFIGS)
def test_config_files(tmp_path: Path, fcoverage: str, name: str) -> None:
    setup = project(("--branch", "main.py", "1"), config=CONFIGS[name])
    compare(tmp_path, fcoverage, setup, [["xml"], ["json"]], env={"OUTDIR": "o"})


def moved_project(relative: bool) -> Setup:
    def setup(root: Path) -> None:
        old = root / "old"
        write_tree(old, PKG)
        rc = "[run]\nrelative_files = true\n" if relative else ""
        write_tree(old, {".coveragerc": rc})
        coverage_run(old, "-p", "--branch", "main.py", "1")
        coverage_run(old, "-p", "--branch", "main.py", "-1")
        new = root / "new"
        write_tree(new, PKG)
        for data in old.glob(".coverage.*"):
            shutil.move(data, new / data.name)
        paths = f"[paths]\nsource =\n    .\n    {old}\n"
        write_tree(new, {".coveragerc": rc + paths})
        shutil.rmtree(old)

    return setup


@pytest.mark.parametrize("relative", [False, True])
def test_paths_remapping(tmp_path: Path, fcoverage: str, relative: bool) -> None:
    setup = moved_project(relative)
    compare(tmp_path, fcoverage, setup, [["combine"], ["xml"], ["json"]])


def test_cli_errors(tmp_path: Path, fcoverage: str) -> None:
    commands = [
        ["nosuch"],
        ["xml", "--nosuch"],
        ["xml", "--s"],
        ["xml", "-o"],
        ["xml", "--fail-under=abc"],
        ["json", "--pretty-print=1"],
        ["xml", "--data-file"],
        ["report", "--precision=x"],
    ]
    compare(tmp_path, fcoverage, project(("main.py", "1")), commands)


@pytest.mark.parametrize(
    "command", ["xml", "json", "lcov", "report", "html", "combine", "erase", "help"]
)
def test_help(fcoverage: str, command: str) -> None:
    expected = subprocess.run(
        [str(Path(sys.executable).parent / "coverage"), "help", command],
        check=False,
        capture_output=True,
        text=True,
    ).stdout
    for args in (["help", command], [command, "--help"]):
        actual = subprocess.run(
            [fcoverage, *args], check=False, capture_output=True, text=True
        ).stdout
        assert actual.replace("fcoverage", "coverage") == expected
