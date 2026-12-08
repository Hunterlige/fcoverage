# Writes coverage.py's help texts, as `fcoverage` would print them, for the binary to embed.

import sys
import textwrap
from pathlib import Path

from coverage import cmdline

OUT = Path(__file__).resolve().parent.parent / "crates/fcoverage/src/help"
COMMANDS = [
    "combine",
    "debug",
    "erase",
    "help",
    "html",
    "json",
    "lcov",
    "report",
    "run",
    "xml",
]

sys.argv[0] = "fcoverage"
for name in COMMANDS:
    text = cmdline.COMMANDS[name].format_help().strip() + "\n"
    (OUT / f"{name}.txt").write_text(text)

topic = cmdline.HELP_TOPICS["help"]
lines = [line for line in topic.splitlines() if "annotate    Annotate" not in line]
text = textwrap.dedent("\n".join(lines)).strip()
text = text.replace(
    "Coverage.py, version {__version__} {extension_modifier}", "{version}"
)
text = text.replace("Get help on using coverage.py.", "Get help on using fcoverage.")
text = text.replace("{program_name}", "fcoverage")
(OUT / "topic.txt").write_text(text + "\n")
