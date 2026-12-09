# fcoverage html must write the directory `coverage html` writes, byte by byte.

import re
import shutil
import subprocess
import sys
import textwrap
from pathlib import Path

import pytest
from test_parity import CORPORA, RCFILE, ROOT

PY = [sys.executable, "-W", "ignore"]
TIMESTAMP = re.compile(rb"created at \d{4}-\d\d-\d\d \d\d:\d\d [-+]\d{4}")


def run_html(tool: list[str], cwd: Path, args: list[str], out: Path) -> str:
    # Run one tool's html command into htmlcov/ and move the result to `out`.
    result = subprocess.run(
        [*tool, "html", *args],
        cwd=cwd,
        check=True,
        capture_output=True,
        text=True,
    )
    shutil.move(cwd / "htmlcov", out)
    return result.stdout + result.stderr


def tree(path: Path) -> dict[str, bytes]:
    return {
        str(p.relative_to(path)): TIMESTAMP.sub(b"created at <time>", p.read_bytes())
        for p in sorted(path.rglob("*"))
        if p.is_file()
    }


def assert_same_tree(expected: Path, actual: Path) -> None:
    want, got = tree(expected), tree(actual)
    assert sorted(got) == sorted(want)
    differing = [name for name in want if want[name] != got[name]]
    assert differing == []


def both(fcoverage: str, cwd: Path, args: list[str], name: str) -> tuple[Path, Path]:
    expected = cwd / f"{name}-expected"
    actual = cwd / f"{name}-actual"
    py_out = run_html([*PY, "-m", "coverage"], cwd, args, expected)
    fc_out = run_html([fcoverage], cwd, args, actual)
    # The report message goes to stderr; coverage.py's warnings carry a
    # Python source location, so only the message lines are compared.
    lines = lambda text: [
        line for line in text.splitlines() if line.startswith("Wrote")
    ]
    assert lines(fc_out) == lines(py_out)
    return expected, actual


def make_data(src: Path, data: Path, lines_only: bool) -> Path:
    subprocess.run(
        [
            *PY,
            str(ROOT / "bench/gen_coverage.py"),
            "--source",
            str(src),
            "--out",
            str(data),
            "--file-hit",
            "0.9",
        ],
        check=True,
        capture_output=True,
    )
    dotcov = data / ".coverage"
    if lines_only:
        # The same measurement, recorded as lines instead of arcs.
        script = textwrap.dedent(
            """
            import sys
            from coverage import CoverageData
            arcs = CoverageData(sys.argv[1]); arcs.read()
            lines = CoverageData(sys.argv[2])
            lines.add_lines({
                f: {n for arc in arcs.arcs(f) for n in arc if n > 0}
                for f in arcs.measured_files()
            })
            lines.write()
            """
        )
        target = data / ".coverage-lines"
        subprocess.run([*PY, "-c", script, str(dotcov), str(target)], check=True)
        return target
    return dotcov


# Sources that stress the syntax highlighting: tokenize's quirks with
# continuation lines, f- and t-string braces, soft keywords, and text the
# page has to escape or encode.
SYNTAX = {
    "continuations.py": r"""x = 1 + \
    2
s = 'a' \
    'b'
t = '''multi \
line'''
u = ['aaa',\
     'bbb \
     ccc']
# comment ends with a backslash \
if x and \
        s:
    v = (1,
         2)
w = f'{x}' \
    f'{s}'
y = 'q\\' \
    'r'
""",
    "fstrings.py": r"""x = 1
w = 3
a = f"a{{b}}c{x!r:>{w}} d"
b = f'{{'
c = f'''one {{
two }}
{x}'''
d = f"{x:{w}.{w}}" + f"{'nested' + f'{x}'}"
e = f"\N{BULLET} {x}"
g = t"q{{" if x else t"}}{x}"
h = t'''a
{x:>{w}}
b {{z}}'''
i = rf'{x}\d{{2}}'
j = f'{x=}' f"{x = }"
""",
    "softkw.py": """match = [1]
case = 2
type = 3
_ = 4
match match:
    case [case] if case:
        _ = type
    case _:
        pass
type Alias = list[int]
def f(match, type):
    match (match):
        case {'k': _}:
            return type
    return match
print(match, case, type, _)
""",
    "regions.py": """try:
    import missing_module
except ImportError:
    def lock(f):
        return False
else:
    def lock(f):
        return True
finally:
    def done():
        return None
""",
    "text.py": "# -*- coding: utf-8 -*-\n"
    "s = '<b>&amp;\"quoted\" \\'single\\''\n"
    "\u00fcml\u00e4ut = '\u00e9t\u00e9 \u2603 \U0001f600'\n"
    "ws = '\u00a0\u2028\x1c\u3000'  \n"
    "tab = '\tx\ty'\t# tab\tcomment\n"
    "if s:\n\tz = 1\n"
    "\n   \n"
    "def g():  # trailing spaces   \n"
    '    return """\n    doc <x>\n"""\n',
    "no_newline.py": "a = 1\nif a:\n    b = 2",
    "empty.py": "",
    "only_comments.py": "# nothing\n# here\n",
    "crlf.py": "x = 1\r\nif x:\r\n    y = (1,\r\n         2)\r\n",
}


def syntax_sources(out: Path) -> Path:
    out.mkdir(parents=True)
    for name, text in SYNTAX.items():
        (out / name).write_bytes(text.encode("utf-8"))
    return out


@pytest.fixture(scope="module", params=[*CORPORA, "syntax"])
def corpus(request, tmp_path_factory) -> tuple[Path, Path, Path]:
    root = tmp_path_factory.mktemp(request.param)
    src = {**CORPORA, "syntax": syntax_sources}[request.param](root / "src")
    arcs = make_data(src, root / "data", lines_only=False)
    lines = make_data(src, root / "data", lines_only=True)
    return root, arcs, lines


@pytest.mark.parametrize(
    "flags",
    [
        [],
        ["--skip-covered", "--skip-empty"],
        ["--precision=2", "--title=Some <b>&'title'\"", "--no-skip-covered"],
    ],
    ids=["plain", "skips", "title-precision"],
)
@pytest.mark.parametrize("kind", ["arcs", "lines"])
def test_corpus(corpus, kind: str, flags: list[str], fcoverage: str) -> None:
    root, arcs, lines = corpus
    dotcov = arcs if kind == "arcs" else lines
    args = [f"--rcfile={RCFILE}", f"--data-file={dotcov}", *flags]
    name = f"{kind}-{len(flags)}"
    assert_same_tree(*both(fcoverage, root, args, name))


def test_extra_css_and_config(corpus, fcoverage: str) -> None:
    root, arcs, _ = corpus
    (root / "extra.style.css").write_text("body { color: red; }\n")
    rc = root / "html.toml"
    rc.write_text(
        RCFILE.read_text()
        + textwrap.dedent(
            """
            [tool.coverage.html]
            extra_css = "extra.style.css"
            title = "Configured title"
            skip_covered = true
            """
        )
    )
    args = [f"--rcfile={rc}", f"--data-file={arcs}"]
    assert_same_tree(*both(fcoverage, root, args, "extra-css"))


def test_incremental(corpus, fcoverage: str) -> None:
    # Unchanged pages are kept as they are; changed ones are rewritten.
    root, arcs, _ = corpus
    changed = root / "data" / ".coverage-changed"
    shutil.copy(arcs, changed)
    script = textwrap.dedent(
        """
        import sys
        from coverage import CoverageData
        data = CoverageData(sys.argv[1]); data.read()
        files = sorted(data.measured_files())
        # One file gains an arc; every other page stays as it was.
        data.add_arcs({files[len(files) // 2]: {(-1, 1)}})
        data.write()
        """
    )
    subprocess.run([*PY, "-c", script, str(changed)], check=True)
    # The data file's name is part of the configuration coverage.py hashes,
    # so both runs read the same name.
    current = root / "data" / ".coverage-current"
    outputs = {}
    for name, tool in (("expected", [*PY, "-m", "coverage"]), ("actual", [fcoverage])):
        run = lambda data, tool=tool: (
            shutil.copy(data, current)
            and subprocess.run(
                [*tool, "html", f"--rcfile={RCFILE}", f"--data-file={current}"],
                cwd=root,
                check=True,
                capture_output=True,
            )
        )
        run(arcs)
        # Mark every page, so a page the second run rewrites loses its mark.
        for page in (root / "htmlcov").glob("*.html"):
            page.write_bytes(page.read_bytes() + b"<!-- kept -->\n")
        run(changed)
        outputs[name] = root / f"incremental-{name}"
        shutil.move(root / "htmlcov", outputs[name])
    kept = [
        p.name
        for p in outputs["expected"].glob("*.html")
        if p.read_bytes().endswith(b"<!-- kept -->\n")
    ]
    assert kept, "the second run should reuse some pages"
    assert_same_tree(outputs["expected"], outputs["actual"])


def test_reuses_coverage_py_pages(corpus, fcoverage: str) -> None:
    # fcoverage reads coverage.py's status.json and skips the same pages.
    root, arcs, _ = corpus
    args = ["html", f"--rcfile={RCFILE}", f"--data-file={arcs}"]
    subprocess.run(
        [*PY, "-m", "coverage", *args], cwd=root, check=True, capture_output=True
    )
    for page in (root / "htmlcov").glob("*.html"):
        page.write_bytes(page.read_bytes() + b"<!-- kept -->\n")
    before = tree(root / "htmlcov")
    subprocess.run([fcoverage, *args], cwd=root, check=True, capture_output=True)
    after = tree(root / "htmlcov")
    shutil.rmtree(root / "htmlcov")
    reused = [n for n in before if n.endswith(".html") and after[n] == before[n]]
    pages = [n for n in before if n.endswith(".html") and "index" not in n]
    assert sorted(reused) == sorted(pages)


PROGRAM = """\
import sys


def helper(x):
    if x > 1:
        return "big"
    return "small"


class Thing:
    def method(self, flag):
        while flag:
            flag -= 1
        return flag


def test_one():
    helper(2)
    Thing().method(1)


def test_two():
    helper(0)


def test_ünïcode():
    return [n for n in range(3) if n]


def test_lt_gt_amp():
    try:
        raise ValueError
    except ValueError:
        pass


for name, func in sorted(globals().items()):
    if name.startswith("test_") and sys.argv[1:] != [name]:
        func()
"""


@pytest.fixture(scope="module")
def contexts_project(tmp_path_factory) -> Path:
    root = tmp_path_factory.mktemp("contexts")
    (root / "prog.py").write_text(PROGRAM)
    (root / ".coveragerc").write_text(
        "[run]\nbranch = True\ndynamic_context = test_function\nparallel = True\n"
    )
    run = lambda *args: subprocess.run(
        [*PY, "-m", "coverage", *args], cwd=root, check=True, capture_output=True
    )
    run("run", "--context=static <one> & 'two'", "prog.py")
    run("run", "--context=static2", "prog.py", "test_two")
    run("combine")
    return root


@pytest.mark.parametrize(
    "flags",
    [["--show-contexts"], ["--show-contexts", "--contexts=test_one,static2"], []],
    ids=["all", "some", "hidden"],
)
def test_contexts(contexts_project: Path, flags: list[str], fcoverage: str) -> None:
    name = "ctx-" + "-".join(f.strip("-").split("=")[0] for f in flags)
    assert_same_tree(*both(fcoverage, contexts_project, flags, name))
