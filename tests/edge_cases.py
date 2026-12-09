"""Write a corpus of awkward Python files for checking fcoverage against coverage.py.

    python tests/edge_cases.py OUT_DIR

Each snippet targets one place where coverage.py's answer depends on a detail:
which lines CPython compiles code for (dead code, annotations, docstrings), how
tokens split logical lines, how exclusion pragmas spread, and every arc shape the
analyzer knows. `tests/test_parity.py` runs both tools over the result.
"""

import sys
from pathlib import Path

# Expressions used as `if`, `while` and `assert` tests: CPython folds jumps on some.
TESTS = [
    "True",
    "False",
    "None",
    "0",
    "1",
    "0.0",
    "1.5",
    "0j",
    "''",
    "'a'",
    "b''",
    "b'a'",
    "...",
    "()",
    "(1,)",
    "[]",
    "{}",
    "not 0",
    "not 1",
    "not None",
    "not not 1",
    "not x",
    "-1",
    "+1",
    "1+1",
    "1 if x else 0",
    "1 if 1 else 0",
    "0 if 0 else 1",
    "x if 1 else 0",
    "1 == 1",
    "__debug__",
    "not __debug__",
    "f''",
    "f'a'",
    "f'{x}'",
    "'a' 'b'",
    "'' ''",
    "x and 0",
    "0 and x",
    "x or 1",
    "1 or x",
    "x and 1",
    "1 and x",
    "x or 0",
    "0 or x",
    "1 and 0",
    "0 or 1",
    "x and (0 or y)",
    "(x or 1) and 0",
    "not (x and 0)",
    "not (x or 1)",
    "(y := 0)",
    "1 if x else 1",
    "0 if x else 0",
    "x if 0 else 0",
    "(0)",
    "x and y and 0",
    "x or y or 1",
    "(0 and x) or y",
    "(1 or x) and 0",
    "0x0",
    "None is None",
    "0 if 1 else x",
    "-0",
    "1-1",
    "~0",
    "(0,)",
    "((),)",
    "2**3",
    "2**200",
    "0**1",
    "'a'*0",
    "(1,) * 0",
    "() + ()",
    "1/0",
    "3 % 3",
    "'%s' % ''",
    "(1,2)[0]",
    "'ab'[0]",
    "b'a'[0]",
    "-0.0",
    "1 << 2",
    "True + 0",
    "not ()",
    "() or x",
    "f'' ''",
    "f'' 'a'",
    "f'' f''",
]

SNIPPETS: dict[str, str] = {
    "empty": "",
    "comment_only": "# nothing here\n",
    "no_trailing_newline": "x = 1\nif x:\n    y = 2",
    "crlf": "x = 1\r\nif x:\r\n    y = (1,\r\n         2)\r\nz = 3\r\n",
    "form_feed": "x = 1\n\x0c\ndef f():\n    return 1\n",
    "bom": "\ufeffx = 1\nif x:\n    y = 2\n",
    "tabs": "def f(x):\n\tif x:\n\t\treturn 1\n\treturn 2\n",
    "unicode": "# -*- coding: utf-8 -*-\né = 'ü'\nif é:\n    print('→')\n",
    "annotations": """\
import x
if x:
    a: int
    b: int = 1
c: int
class K:
    d: int
    if x:
        e: int
    with x:
        e2: int
    f: int
def f(self):
    g: int
    self.h: int
    self.i[0]: int
    (j): int
    if x:
        k: int
    class L:
        m: int
        for i in x:
            n: int
    return L
(o): int
x.p: int
x[1]: int
for i in x:
    q: int
else:
    r: int
try:
    s: int
except E:
    t: int
finally:
    u: int
match x:
    case 1:
        v: int
while x:
    w: int
""",
    "docstrings": '''\
"""Module docstring
spanning lines."""
class K:
    """Class docstring."""
    def m(self):
        """Method docstring
        on two lines."""
        return 1
    async def n(self):
        'only a docstring'
def g():
    'a' 'b'
    'second'
    x = 1
def h():
    b'not a docstring'
    1
    return 2
def i():
    f"not a docstring"
class Empty:
    """Just a docstring."""
def j():
    ("""parenthesized
    docstring""")
    return 1
''',
    "dead_code": """\
def after_return():
    return 1
    x = 2
    y = 3
def after_raise():
    raise E
    yield
def loops(x):
    for i in x:
        continue
        y = 1
    for i in x:
        break
        y = 1
    z = 1
def nested_unreachable(x, b):
    return 1
    if x:
        y = 2
    for a in b:
        pass
    def inner():
        return 3
    class C:
        v = 1
def while_true(x):
    while True:
        x = 1
    z = 3
def while_true_else(x):
    while True:
        x = 1
    else:
        y = 1
    z = 3
def while_1_break():
    while 1:
        break
    z = 3
def while_true_return(x):
    while True:
        if x:
            return 1
    y = 2
def while_true_nested_break(x):
    while True:
        for i in x:
            break
    y = 2
def while_true_try_break(x):
    while True:
        try:
            break
        finally:
            x = 1
    y = 2
def while_true_finally_return(x):
    while True:
        try:
            break
        finally:
            return 1
    y = 2
def try_finally(x):
    try:
        return 1
    finally:
        x = 2
    y = 3
def try_all_return():
    try:
        return 1
    except E:
        return 2
    z = 1
def try_else_return(x):
    try:
        x = 1
    except E:
        return 2
    else:
        return 3
    z = 1
def try_handler_falls(x):
    try:
        return 1
    except E:
        x = 2
    z = 1
def try_finally_raise(x):
    try:
        x = 1
    finally:
        raise E
    z = 1
def if_else_return(x):
    if x:
        return 1
    else:
        return 2
    z = 1
    w = 2
def elif_return(x, y):
    if x:
        return 1
    elif y:
        return 2
    else:
        raise E
    z = 1
def with_return(x):
    with x:
        return 1
    z = 1
def match_all_return(x):
    match x:
        case 1:
            return 1
        case _:
            return 2
    z = 1
def match_capture_return(x):
    match x:
        case 1:
            return 1
        case other:
            return 2
    z = 1
def match_guard(x):
    match x:
        case 1:
            return 1
        case _ if x:
            return 2
    z = 1
def match_no_default(x):
    match x:
        case 1:
            return 1
        case 2:
            return 2
    z = 1
def for_else_return(x, y):
    for x in y:
        return 1
    else:
        return 2
    z = 1
def assert_false():
    assert False
    x = 1
def assert_true():
    assert True, 'm'
    x = 1
def if_true_return():
    if True:
        return 1
    x = 2
raise E
x = 1
""",
    "exclusions": """\
import typing
from typing import TYPE_CHECKING
if TYPE_CHECKING:
    import a
    def typed(): ...
if typing.TYPE_CHECKING:
    import b
else:
    import c
def stub(x: int) -> int: ...
def stub2(
    x: int,
) -> int: ...
class P:
    def m(self): ...
    def n(self):
        ...
    async def o(self) -> None: ...
def f(x):  # pragma: no cover
    if x:
        return 1
    return 2
@decorator  # pragma: no cover
def g(x):
    return x
@decorator
@other(
    1,
)
def h(x):  # pragma: no cover
    return x
class K:  # pragma: no cover
    x = 1
    def m(self):
        return 1
def i(x):
    if x:  # pragma: no cover
        y = 1
        z = 2
    else:
        y = 3
    try:
        y = 4
    except E:  # pragma: no cover
        y = 5
    for a in x:  # pragma: no branch
        y = 6
    while x:  # pragma: no branch
        break
    y = [  # pragma: no cover
        1,
        2,
    ]
    z = foo(
        1,  # pragma: no cover
    )
    return lambda: 1  # pragma: no cover
def j(x):
    y = {1: 2}  # PRAGMA NO COVER
    if x: z = 1  # pragma: no cover
    w = x[1:2]; v = 1  # pragma:no cover
    d = {
        'a': 1,  # pragma: no cover
    }
    def inner(a: int = 1):  # pragma: no cover
        return a
    return y
def k(x):
    match x:
        case 1:
            y = 1
        case _:
            raise AssertionError(x)  # pragma: no cover
    match x:
        case 1:
            y = 1
        case _:  # pragma: no cover
            raise AssertionError(x)
    match x:
        case 1:
            y = 1
        case _:
            raise AssertionError(  # pragma: no cover
                f'bad {x}'
            )
    match x:
        case 1:
            y = 1
        case other:
            y = 2  # pragma: no cover
            z = 3
    match x:
        case 1:
            y = 1
        case (
            _
        ):
            assert_never(x)  # pragma: no cover
    match x:
        case 1 | _:
            assert_never(x)  # pragma: no cover
    match x:
        case 1:
            y = 1
        case _:
            x = '''
            multi'''  # pragma: no cover
    return y
""",
    "partial_branches": """\
def f(x, y):
    while True:
        if x:
            break
    while 1:
        return 1
    if True:
        y = 1
    if 0:
        y = 2
    match x:
        case 1:
            y = 1
        case 2 if y:
            y = 2
        case (
            3
            | 4
        ):
            y = 3
    match y:
        case {'a': 1}:
            y = 4
        case [1, 2] if x: y = 5
    for i in x:  # pragma: no branch
        y = i
    return y
def g[
    T,
](x: T) -> T:
    return x
def h[T](x: T) -> T:
    return x
""",
    "multiline": '''\
x = (
    1 +
    2
)
y = """a
b
c"""
z = [
    1,
    2,
] + [3]
def f(
    a,
    b=(
        1
    ),
):
    return (a +
            b)
w = f(1,
      2); v = 3
s = 'a' \\
    'b'
t = f"""{x
    + 1} and {y:>{
    10}}"""
u = f"{x!r:^{z[0]}}" if x else f'{ {1: 2}[1] }'
d = {
    'k': [
        1,
    ],
    **{'j': 2},
}
l = lambda a: (
    a
)
if (x and
        y):
    pass
elif (
    z
):
    pass
for i in (
    1,
    2,
):
    pass
while (
    x
):
    break
with (
    open(x) as a,
    open(y) as b,
):
    pass
assert x, (
    "message"
)
class C(
    Base,
    metaclass=M,
):
    pass
''',
    "tstrings": 'name = 1\nt = t"hello {name}"\nu = t"""a\n{name:>{name}}\nb"""\nif t"":\n    pass\n',
    "decorators": """\
@a
def f(): pass
@a
@b
@c(
    1,
    2,
)
def g():
    return 1
@a
class K:
    @property
    def p(self):
        return 1
    @staticmethod
    @b
    async def q():
        return 2
@a.b.c
@d[0]
@(lambda f: f)
def h(): return 1
@a

# comment between

def spaced():
    return 1
""",
    "loops": """\
def f(xs, y):
    for x in xs:
        if x:
            continue
        if y:
            break
        z = 1
    else:
        z = 2
    while y:
        y -= 1
        if y == 3:
            continue
        elif y == 5:
            break
    else:
        z = 3
    for a in xs:
        for b in a:
            if b:
                break
        else:
            continue
        break
    while xs:
        try:
            if y:
                break
            continue
        finally:
            z = 4
    for x in xs: z = x
    while y: y -= 1
    async def g():
        async for i in xs:
            await i
        else:
            z = 5
        async with xs as a, y as b:
            pass
    return z
for i in range(3):
    pass
while False:
    pass
while 0:
    x = 1
else:
    x = 2
while not True:
    x = 3
while True:
    break
""",
    "tries": """\
def f(x):
    try:
        y = 1
    except A:
        y = 2
    except (B, C) as e:
        raise
    except:
        return 3
    else:
        y = 4
    finally:
        y = 5
    try:
        raise E
    finally:
        y = 6
    try:
        return 7
    except* A:
        y = 8
    try:
        try:
            raise E
        except A:
            raise B
        finally:
            y = 9
    except B:
        pass
    for i in x:
        try:
            if i:
                break
            elif y:
                continue
            else:
                return 1
        except A:
            break
        finally:
            y = 10
    try:
        pass
    finally:
        return 11
def g():
    try:
        return 1
    finally:
        try:
            x = 1
        finally:
            x = 2
def h():
    try:
        raise E
    except E:
        try:
            raise F
        except F:
            return 1
    return 2
try:
    import a
except ImportError:
    a = None
raise SystemExit
""",
    "withs": """\
def f(x, y):
    with x:
        a = 1
    b = 2
    with x as p, y as q:
        a = 3
    with x:
        with y:
            a = 4
    with x:
        with y:
            a = 5
        c = 6
    with x:
        return 7
def g(x, y):
    with x:
        if y:
            return 1
        a = 2
    with x:
        for i in y:
            with i:
                if i:
                    break
                continue
    with (
        x as p,
        y as q,
    ):
        a = 3
    with x: a = 4
    with x:
        pass
    with x:
        raise E
def h(x):
    with x:
        with x:
            with x:
                a = 1
    for i in x:
        with i:
            a = 2
    while x:
        with x:
            a = 3
    with x:
        try:
            a = 4
        finally:
            a = 5
    with x:
        with x:
            a = 6
        with x:
            a = 7
with open(1) as f:
    pass
with open(1) as f:
    with open(2) as g:
        pass
""",
    "matches": """\
def f(x, y):
    match x:
        case 1:
            a = 1
        case 2 | 3:
            a = 2
        case [p, *rest] if y:
            a = 3
        case {'k': v, **kw}:
            a = 4
        case C(a=1) as c:
            a = 5
        case _:
            a = 6
    match x:
        case str() | bytes():
            return 1
    match x:
        case (1, 2): return 2
        case other: return other
    match x:
        case (
            A()
            | B()
        ):
            a = 7
        case [
            1, 2
        ] if y:
            a = 8
    match x:
        case (1 as z) | (_ as z):
            a = 9
    match x:
        case _ if y:
            a = 10
    return a
match 1:
    case 1:
        pass
""",
    "classes_functions": """\
class A:
    x = 1
    class B:
        y = 2
        def m(self):
            class C:
                z = 3
            def inner():
                return C
            return inner
    def n(self): return 1
    if x:
        def o(self): return 2
    else:
        o = None
def outer():
    def a(): return 1
    def b():
        def c():
            yield 1
        return c
    return a, b
def gen(x):
    yield from x
    return 1
async def co(x):
    await x
    return [i async for i in x]
lam = lambda: (yield)
def deco_arg(f=lambda: 1, *a, k=[i for i in ()], **kw): pass
type X = int
type Y[T] = list[T]
class G[T]:
    def m[U](self, u: U) -> T: ...
    def n[U](self, u: U) -> T:
        return u
global_ = 1
def scopes():
    global global_
    v = 1
    def inner():
        nonlocal v
        v = 2
    return inner
del global_
import os, sys
from os import (
    path,
    sep,
)
pass
...
1
'expression'
""",
    "semicolons_oneliners": """\
a = 1; b = 2
if a: b = 3
else: b = 4
for i in (): pass
while a: break
try: a = 1
except E: a = 2
finally: a = 3
with a: pass
def f(): return 1
class K: pass
def g(x):
    if x: return 1
    elif x == 2: return 2
    else: return 3
def h(x):
    if x: return 1; y = 2
    return 3
""",
    "continuation": """\
x = 1 + \\
    2
if x and \\
        x:
    pass
def f(a, \\
      b):
    return a \\
        + b
assert x, \\
    'm'
""",
    "annotation_code_objects": """\
class K:
    a: int
    b: A[int, lambda v: v]
    c: A[int, (i for i in x)]
    d: A[int, [i for i in x]]
    e: A[int,
      lambda v: v]
    f: A[int, {i for i in x}] = 1
def f():
    b: A[int, lambda v: v]
    return 1
def g(
    a: A[int, lambda v: v],
) -> A[int, lambda: 1]:
    return 1
x: A[int, lambda v: v]
(y): A[int, lambda v: v]
""",
    # Python 3.12 syntax, kept apart so older Pythons still parse the rest.
    "annotation_code_objects_type_params": """\
type X = A[int, lambda: 1]
def h[T: (lambda: 1)](x: T): return x
""",
    # 3.11 keeps a code object compiled in dead code when live code loads a
    # constant added after it.
    "dead_code_objects_kept": """\
if 0:
    @dec
    def f(a=lambda: 1):
        x = 1
        if 0:
            y = lambda: 2
        return x
    class C(Base):
        z: int = 1
    g = [i for i in x]
z = 'later'
""",
    "dead_code_objects_trimmed": """\
def f(x):
    y = 1
    if 0:
        a = (i for i in x)
        b = lambda: 1
    return y
def g(x):
    "doc"
    while 0:
        a = lambda: 1
def h(x):
    return 1
    a = lambda: 2
""",
    "dead_code_objects_keywords": """\
class K:
    def m(self, x):
        if False:
            stack = [f for f in x]
        print(x, sep='')
""",
    "del_nothing": "x = 1\ndel ()\ndel [], ((), [])\ndel x, ()\ndef f():\n    del ()\n",
    "future_annotations": """\
from __future__ import annotations
class K:
    a: int
    (b): int
    c: A[int, lambda v: v]
    if x:
        d: int
def f():
    e: int
    (g): A[lambda: 1]
h: int
(i): int
j: A[lambda: 1]
x.k: int
""",
    "named_annotate": """\
def __annotate__(format):
    x = 1
    y = lambda: 2
    z = (i for i in x)
    w = [i for i in x]
    def inner(a=lambda: 0):
        return 3
    class C:
        v = 4
    @dec
    def inner2(): return 5
    if x:
        u = lambda: (
            6)
    for i in x:
        if i:
            return (j for j in i)
    return x
class K:
    def __annotate__(self):
        return 1
    x = 1
class __annotate__:
    x = 1
    def m(self):
        return 2
""",
    # The JSON report's regions: same-named functions get `@line`, nested
    # definitions leave their parents, and a line separator counts as a line.
    "json_regions": """\
def f(): return 1
def f(x):
    if x:
        return 2
    return 3
if x:
    def g():
        pass
else:
    def g():
        return 4
class Empty:
    pass
class Outer:
    @staticmethod
    @property
    def m(
        a,
    ):
        def inner():
            class Deep:
                def d(self):
                    return 5
            return Deep
        return inner
    class Nested:
        def n(self):  # pragma: no cover
            return 6
        async def an(self):
            for i in x:
                try:
                    pass
                except ValueError:
                    def h(): pass
                finally:
                    pass
def caf\u00e9():
    match x:
        case 1:
            def in_case(): return 7
    with x:
        return x
# \u2028 a line separator
""",
    "raise_at_module": "import x\nif x:\n    raise E\nclass K:\n    if x:\n        raise E\n    y = 1\n",
    "returns_in_loops": """\
def f(xs):
    for x in xs:
        return x
    return None
def g(xs):
    while xs:
        return 1
def h(xs):
    for x in xs:
        if x:
            return x
        else:
            continue
def i(xs):
    for x in xs:
        pass
def j(xs):
    if xs:
        pass
def k(xs):
    try:
        pass
    except E:
        pass
""",
}

for index, test in enumerate(TESTS):
    SNIPPETS[f"const_test_{index:02d}"] = f"""\
x = y = 1
if {test}:
    a = 1
else:
    b = 1
if {test}:
    a = 1
elif y:
    b = 1
def loop(x, y):
    while {test}:
        a = 1
    else:
        b = 1
    c = 1
def loop_break(x, y):
    while {test}:
        if x:
            break
        a = 1
    c = 1
def check(x, y):
    assert {test}
    c = 1
def case(x, y):
    match x:
        case 1 if {test}:
            return 1
        case _ if {test}:
            return 2
    c = 1
"""


def main() -> None:
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    for name, text in SNIPPETS.items():
        (out / f"{name}.py").write_bytes(text.encode())
    print(f"{out}: {len(SNIPPETS)} files")


if __name__ == "__main__":
    main()
