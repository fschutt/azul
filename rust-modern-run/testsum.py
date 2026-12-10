#!/usr/bin/env python3
"""testsum.py LOG OUTFILE: totals of a `cargo test` log, and the sorted list of failed tests into OUTFILE (for a diff between editions)."""
import re
import sys

passed = failed = ignored = bins = 0
fails = set()
for line in open(sys.argv[1], errors="replace"):
    m = re.match(r"test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", line)
    if m:
        bins += 1
        passed += int(m.group(1))
        failed += int(m.group(2))
        ignored += int(m.group(3))
    m = re.match(r"test (\S+) \.\.\. FAILED", line)
    if m:
        fails.add(m.group(1))
open(sys.argv[2], "w").write("\n".join(sorted(fails)) + ("\n" if fails else ""))
print("tests: %d binaries, %d passed, %d failed, %d ignored; %d distinct failed names -> %s" % (bins, passed, failed, ignored, len(fails), sys.argv[2]))
