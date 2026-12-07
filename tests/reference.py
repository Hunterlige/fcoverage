"""Dump coverage.py's per-file analysis as JSON Lines, the reference fcoverage must match.

    python tests/reference.py DATA_FILE [RCFILE] > ref.jsonl

Each line holds one measured file: the parser's facts (statements, excluded, multiline,
possible arcs, exit counts, no-branch lines) and the report's facts (missing lines,
branch stats, missing branch arcs). Keys are sorted so two dumps diff cleanly.
"""

import json
import sys

from coverage import Coverage
from coverage.python import PythonFileReporter
from coverage.results import analysis_from_file_reporter


def main() -> None:
    rcfile = sys.argv[2] if len(sys.argv) > 2 else True
    cov = Coverage(data_file=sys.argv[1], config_file=rcfile)
    cov.load()
    data = cov.get_data()
    for filename in sorted(data.measured_files()):
        fr = cov._get_file_reporter(filename)
        assert isinstance(fr, PythonFileReporter)
        parser = fr.parser
        analysis = analysis_from_file_reporter(data, 2, fr, filename)
        row = {
            "file": filename,
            "statements": sorted(parser.statements),
            "excluded": sorted(parser.excluded),
            "multiline": {str(k): v for k, v in sorted(parser.multiline_map.items())},
            "arcs": sorted(parser.arcs()),
            "exit_counts": {str(k): v for k, v in sorted(parser.exit_counts().items())},
            "no_branch": sorted(fr.no_branch_lines()),
            "executed_arcs": sorted(analysis.arcs_executed_set),
            "missing": sorted(analysis.missing),
            "branch_stats": {
                str(k): list(v) for k, v in sorted(analysis.branch_stats().items())
            },
            "missing_branch_arcs": {
                str(k): v for k, v in sorted(analysis.missing_branch_arcs().items())
            },
        }
        print(json.dumps(row, sort_keys=True))


if __name__ == "__main__":
    main()
