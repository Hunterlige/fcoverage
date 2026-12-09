import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent

# fcoverage models the compiler of the Python that coverage.py runs on: this one.
os.environ["FCOVERAGE_PYTHON"] = sys.executable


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
