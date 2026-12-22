#!/usr/bin/env python3
"""Runs the tests of scripts/ci/counted_tests.txt and is red when a crate passes fewer tests than the number kept there.

  scripts/ci/counted_tests.py                 every row
  scripts/ci/counted_tests.py storage sim     these rows
  scripts/ci/counted_tests.py --note [ROW..]  raise the numbers to what passed (only when every row is green)
  options: --jobs N (cargo -j), --out DIR (the logs, default target/counted-tests), --list FILE

Each row is one `cargo test --locked ... --no-fail-fast`. A row is red when cargo fails, when a test binary ran no test
(scripts/zero_test_guard.sh --strict), when fewer tests passed than the number, or when it needs libazul and AZ_LINK_PATH names none.
A number of 0 is red as well: nobody has noted how many there are. Ignored tests do not count. Standard library only.
"""

import argparse
import os
import pathlib
import re
import shlex
import subprocess
import sys
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent.parent
LIST = ROOT / "scripts/ci/counted_tests.txt"
GUARD = ROOT / "scripts/zero_test_guard.sh"
RESULT = re.compile(r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored;", re.M)


class Row:
    def __init__(self, line, number):
        parts = [part.strip() for part in line.split("|")]
        if len(parts) != 4 or not re.fullmatch(r"[a-z0-9-]+", parts[0]) or not parts[1].isdigit() or parts[2] not in ("-", "libazul") or not parts[3]:
            sys.exit(f"counted_tests: line {number} is not `name | number | libazul or - | arguments`: {line}")
        self.name, self.least, self.libazul, self.args = parts[0], int(parts[1]), parts[2] == "libazul", shlex.split(parts[3])
        self.passed, self.ignored, self.why, self.said = 0, 0, "", []


def rows(text):
    found = [Row(line, n) for n, line in enumerate(text.splitlines(), 1) if line.strip() and not line.lstrip().startswith("#")]
    names = [row.name for row in found]
    if not found or len(set(names)) != len(names):
        sys.exit("counted_tests: the list is empty or names a row twice")
    return found


def has_libazul(folder):
    return bool(folder) and any((pathlib.Path(folder) / name).is_file() for name in ("libazul.so", "libazul.dylib", "azul.dll"))


def failures(text):
    """What a red log says: the tests that failed and the errors of the compiler, else its last lines."""
    found = [line for line in text.splitlines() if re.match(r"test .* \.\.\. FAILED$|error(\[|:)|testrun: ", line)]
    return found[:40] or text.splitlines()[-20:]


def run(row, out, jobs):
    if row.libazul and not has_libazul(os.environ.get("AZ_LINK_PATH")):
        row.why = "it links libazul, and AZ_LINK_PATH names no folder that has one"
        return
    log = out / f"{row.name}.txt"
    command = ["cargo", "test", "--locked", *(["-j", str(jobs)] if jobs else []), *row.args, "--no-fail-fast"]
    with open(log, "wb") as file:
        code = subprocess.run(command, cwd=ROOT, stdin=subprocess.DEVNULL, stdout=file, stderr=subprocess.STDOUT).returncode
    text = log.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n")
    counts = [tuple(map(int, found)) for found in RESULT.findall(text)]
    row.passed, failed, row.ignored = (sum(count[at] for count in counts) for at in range(3))
    guard = subprocess.run(["bash", str(GUARD), "--strict", str(log)], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    if failed or code != 0:
        row.why = f"cargo ended with {code}, {failed} failed"
        row.said = failures(text)
    elif guard.returncode != 0:
        row.why = "a test binary ran no test (zero_test_guard.sh)"
    elif row.least == 0:
        row.why = "no number is noted for it"
    elif row.passed < row.least:
        row.why = f"{row.least - row.passed} fewer than the {row.least} that are noted"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("names", nargs="*")
    parser.add_argument("--note", action="store_true")
    parser.add_argument("--jobs", type=int)
    parser.add_argument("--out", type=pathlib.Path, default=ROOT / "target/counted-tests")
    parser.add_argument("--list", type=pathlib.Path, default=LIST)
    options = parser.parse_args()
    text = options.list.read_text(encoding="utf-8")
    chosen = rows(text)
    unknown = set(options.names) - {row.name for row in chosen}
    if unknown:
        sys.exit(f"counted_tests: no row is called {', '.join(sorted(unknown))}")
    chosen = [row for row in chosen if not options.names or row.name in options.names]
    out = options.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    print("row          passed  noted  ignored  seconds  verdict", flush=True)
    for row in chosen:
        began = time.monotonic()
        run(row, out, options.jobs)
        more = f" ({row.passed - row.least} more than noted)" if row.least and row.passed > row.least else ""
        print(f"{row.name:<12} {row.passed:>6} {row.least:>6} {row.ignored:>8} {time.monotonic() - began:>8.0f}  {'RED: ' + row.why if row.why else 'ok' + more}", flush=True)
        for line in row.said:
            print(f"    {line[:300]}", flush=True)
    red = [row for row in chosen if row.why and not (options.note and row.why in ("no number is noted for it",))]
    if options.note and not red:
        for row in chosen:
            if row.passed > row.least:
                text = re.sub(rf"(?m)^({re.escape(row.name)}\s*\|\s*)\d+", lambda found, n=row.passed: found.group(1) + str(n), text)
        options.list.write_text(text, encoding="utf-8")
        print(f"counted_tests: the numbers are noted in {options.list}")
    elif options.note:
        print("counted_tests: nothing is noted, because a row is red")
    print(f"counted_tests: {'RED: ' + ', '.join(row.name for row in red) if red else 'ok'}, the logs are in {out}")
    return 1 if red else 0


if __name__ == "__main__":
    sys.exit(main())
