import os
import shutil
import subprocess
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent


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
