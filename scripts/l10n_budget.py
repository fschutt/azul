#!/usr/bin/env python3
"""Writes the budget of libs/srcgate/tests/site_words_gate.rs from the output of that test.

The gate lists every English literal it finds in the generators of the site, one line each:

    doc/src/docgen/apps.rs:1234: "<h2>Some words</h2>" (html-text)

This script counts them by file and rule and rewrites the block between `// budget:begin` and
`// budget:end` of the test file, with one `Allow::exactly` for each. The counts of a tree that
is extracted further only go down; run the script again after each step.

    cargo test -p azlin-srcgate --test site_words_gate > gate.log 2>&1
    python3 scripts/l10n_budget.py gate.log

Without a log it reads standard input. `--check` only reports whether the block is what the log
says and changes nothing. `--empty` writes an empty block, so that the next run of the test lists every
finding (a job can run the test, write the block from its output and run the test again).
"""

import re
import sys
from collections import Counter
from pathlib import Path

GATE = Path(__file__).resolve().parent.parent / "libs/srcgate/tests/site_words_gate.rs"
HIT = re.compile(r"^(doc/\S+?):(\d+): .*\((html-text|html-attr|sentence|script text)\)$")

# why a file stands in the budget, by the start of its path; the first match wins
WHY = [
    ("doc/src/docgen/apidocs.rs", "the API reference stays English (D track)"),
    ("doc/templates/api-", "scripts of the API reference, English (D track)"),
    ("doc/src/docgen/guide.rs", "the guide is locked text, English with lang=en (D track)"),
    ("doc/src/docgen/blog.rs", "the blog is locked text, English with lang=en (D track)"),
    ("doc/src/docgen/agentic.rs", "a file for language models, English"),
    ("doc/src/docgen/notify.rs", "the sign-up and its consent text stay English with lang=en"),
    ("doc/templates/notify.js", "the sign-up and its consent text stay English with lang=en"),
    ("doc/templates/", "script text of a page that is not extracted yet"),
    ("doc/src/", "not extracted yet: its page is English until it is"),
]


def why(path):
    for start, text in WHY:
        if path.startswith(start):
            return text
    return "not extracted yet: its page is English until it is"


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    check = "--check" in sys.argv
    if "--empty" in sys.argv:
        text = ""
    else:
        text = Path(args[0]).read_text() if args else sys.stdin.read()
    count = Counter()
    for line in text.splitlines():
        m = HIT.match(line.strip())
        if m:
            count[(m.group(1), m.group(3))] += 1
    lines = ["static BUDGET: &[Allow] = &["]
    for (path, rule), n in sorted(count.items()):
        lines.append(f'    Allow::exactly("{path}", "{rule}", {n}, "{why(path)}"),')
    lines.append("];")
    block = "\n".join(lines)
    src = GATE.read_text()
    begin = src.index("// budget:begin\n") + len("// budget:begin\n")
    end = src.index("// budget:end")
    if check:
        same = src[begin:end].strip() == block.strip()
        print("budget is what the log says" if same else "budget differs from the log")
        sys.exit(0 if same else 1)
    GATE.write_text(src[:begin] + block + "\n" + src[end:])
    print(f"budget: {sum(count.values())} finding(s) in {len({p for p, _ in count})} file(s), {len(count)} allowance(s)")


main()
