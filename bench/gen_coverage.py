"""Generate a large, realistic branch-coverage `.coverage` file for benchmarking.

It parses real Python sources with coverage.py's own parser, then walks each
file's arc graph from its entry points, taking each outgoing arc with a fixed
probability. The result is a data file whose arcs all exist in the source, so
`coverage xml` does the same work it does on CI data.

`--copies N` mirrors the source tree N times under the output directory, to
scale the file count past what the repo holds.
"""

import argparse
import random
import shutil
from collections import defaultdict
from pathlib import Path

from coverage import CoverageData
from coverage.exceptions import CoverageException
from coverage.parser import PythonParser


def simulate_arcs(
    arcs: set[tuple[int, int]], rng: random.Random, take: float
) -> set[tuple[int, int]]:
    outgoing: dict[int, list[tuple[int, int]]] = defaultdict(list)
    for arc in arcs:
        outgoing[arc[0]].append(arc)
    # The parser omits entry arcs, so a code object's (module, class, function body)
    # first line is a source no arc leads to. Enter each with probability `take`,
    # always the first (the module), then walk its body.
    targets = {dst for _, dst in arcs}
    entries = sorted(line for line in outgoing if line not in targets)
    frontier = [line for i, line in enumerate(entries) if i == 0 or rng.random() < take]
    seen = set(frontier)
    executed: set[tuple[int, int]] = {(-line, line) for line in frontier}
    while frontier:
        options = outgoing[frontier.pop()]
        chosen = [a for a in options if rng.random() < take] or [rng.choice(options)]
        for arc in chosen:
            executed.add(arc)
            dest = arc[1]
            if dest > 0 and dest not in seen and dest in outgoing:
                seen.add(dest)
                frontier.append(dest)
    return executed


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--source", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--copies", type=int, default=1)
    ap.add_argument("--take", type=float, default=0.8, help="arc-taking probability")
    ap.add_argument(
        "--file-hit", type=float, default=0.9, help="share of files measured"
    )
    ap.add_argument("--seed", type=int, default=0)
    args = ap.parse_args()

    rng = random.Random(args.seed)
    out: Path = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)

    sources = sorted(args.source.resolve().rglob("*.py"))
    parsed: list[tuple[Path, set[tuple[int, int]]]] = []
    for path in sources:
        try:
            parser = PythonParser(filename=str(path))
            parser.parse_source()
        except (CoverageException, SyntaxError, UnicodeDecodeError):
            continue
        parsed.append((path.relative_to(args.source.resolve()), set(parser.arcs())))

    roots: list[Path] = []
    if args.copies == 1:
        roots.append(args.source.resolve())
    else:
        for i in range(args.copies):
            dst = out / "src" / f"copy{i:03d}"
            if not dst.exists():
                shutil.copytree(
                    args.source,
                    dst,
                    ignore=lambda _d, names: [
                        n for n in names if not (n.endswith(".py") or "." not in n)
                    ],
                )
            roots.append(dst)

    data_file = out / ".coverage"
    data_file.unlink(missing_ok=True)
    data = CoverageData(basename=str(data_file))
    data.set_context("")
    batch: dict[str, set[tuple[int, int]]] = {}
    for root in roots:
        for rel, arcs in parsed:
            if rng.random() >= args.file_hit:
                continue
            batch[str(root / rel)] = simulate_arcs(arcs, rng, args.take)
    data.add_arcs(batch)
    data.write()

    n_arcs = sum(len(a) for a in batch.values())
    size_mb = data_file.stat().st_size / 1e6
    print(f"{data_file}: {len(batch)} files, {n_arcs} arcs, {size_mb:.1f} MB")


if __name__ == "__main__":
    main()
