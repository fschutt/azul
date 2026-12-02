#!/usr/bin/env python3
"""clippy as the CI runs it (`-D warnings`), minus the lints named in --allow, and with those lints still
checked on the lines this branch changed.

    clippy_filtered.py --allow doc_markdown,too_long_first_doc_paragraph [--base <rev>] -- <cargo clippy arguments>

Why not `-A clippy::doc_markdown`: azul-css, azul-core and azul-layout enable `clippy::pedantic` and `clippy::nursery`
with `#![warn(..)]` in their lib.rs, and a level set in the source outranks one given on the command line, so the flag
changes nothing. Here every lint is capped to a warning (`--cap-lints warn`: all three crates are analysed, where a
`-D warnings` failure of azul-css stops the crates that depend on it) and the findings are sorted:

  * a lint that is not allowed fails the run, wherever it fires (what the CI's `-D warnings` does);
  * an allowed lint is ignored, except on a line that `git diff -U0 <base>` shows as changed in this branch: your own new
    code stays clean (`--base` names the revision to diff against, e.g. the fetched tip of master).

Exit code: 0 when nothing fails, 1 otherwise, 2 when cargo itself did not run.
"""
import argparse
import json
import re
import subprocess
import sys

HUNK = re.compile(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@")
ROLLUP = re.compile(r"^(aborting due to|\d+ warnings? emitted|\d+ previous errors?)")


def changed_lines(base):
    """{path: set of the line numbers the branch added or changed}, from `git diff -U0 <base> HEAD`."""
    out = subprocess.run(
        ["git", "diff", "-U0", "--no-color", base, "HEAD", "--", "*.rs"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    lines = {}
    path = None
    for line in out.splitlines():
        if line.startswith("+++ "):
            path = line[6:] if line.startswith("+++ b/") else None
        elif path and (m := HUNK.match(line)):
            start = int(m.group(1))
            count = 1 if m.group(2) is None else int(m.group(2))
            lines.setdefault(path, set()).update(range(start, start + count))
    return lines


def findings(stream):
    """The (code, file, first line, last line, column, text, rendered) of every lint diagnostic of a JSON stream."""
    seen = set()
    for raw in stream:
        try:
            message = json.loads(raw)
        except ValueError:
            continue
        if message.get("reason") != "compiler-message":
            continue
        diagnostic = message["message"]
        if diagnostic.get("level") not in ("warning", "error"):
            continue
        code = (diagnostic.get("code") or {}).get("code")
        text = diagnostic.get("message", "")
        if code is None and ROLLUP.match(text):
            continue
        primary = next((s for s in diagnostic.get("spans", []) if s.get("is_primary")), None)
        where = (
            (primary["file_name"], primary["line_start"], primary["line_end"], primary["column_start"])
            if primary
            else ("", 0, 0, 0)
        )
        key = (code, where, text)
        if key in seen:
            continue
        seen.add(key)
        yield code or "rustc", where[0], where[1], where[2], where[3], text, diagnostic.get("rendered") or text


def sort_findings(items, allow, mine):
    """(failures, ignored): the findings that fail the run and a count of the allowed ones per lint."""
    failures, ignored = [], {}
    for code, path, first, last, _column, text, rendered in items:
        short = code.split("::")[-1]
        if short not in allow:
            failures.append((code, path, first, text, rendered))
            continue
        touched = mine is not None and any(n in mine.get(path, ()) for n in range(first, last + 1))
        if touched:
            failures.append((code + " (on a line this branch changed)", path, first, text, rendered))
        else:
            ignored[short] = ignored.get(short, 0) + 1
    return failures, ignored


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--allow", default="", help="comma separated lint names (without the clippy:: prefix)")
    parser.add_argument("--base", help="the revision whose diff to HEAD names the lines that count as this branch's")
    parser.add_argument("cargo_args", nargs=argparse.REMAINDER, help="after `--`: the arguments of `cargo clippy`")
    args = parser.parse_args(argv)
    cargo_args = args.cargo_args[1:] if args.cargo_args[:1] == ["--"] else args.cargo_args
    allow = {name.strip().removeprefix("clippy::") for name in args.allow.split(",") if name.strip()}
    mine = changed_lines(args.base) if args.base else None
    if mine is None:
        print("clippy_filtered: no --base, so an allowed lint is ignored on every line", file=sys.stderr)
    else:
        print(
            f"clippy_filtered: {sum(len(v) for v in mine.values())} changed line(s) in {len(mine)} file(s) against {args.base}",
            file=sys.stderr,
        )

    command = ["cargo", "clippy", *cargo_args, "--message-format=json", "--", "--cap-lints", "warn"]
    print("+", " ".join(command), file=sys.stderr, flush=True)
    process = subprocess.Popen(command, stdout=subprocess.PIPE, text=True)
    items = list(findings(process.stdout))
    code = process.wait()
    if code != 0:
        print(f"cargo clippy exited with {code} (a lint cannot be the reason: they are capped to warnings)", file=sys.stderr)
        return 2

    failures, ignored = sort_findings(items, allow, mine)
    for lint, path, line, _text, rendered in failures:
        print(f"{lint}: {path}:{line}")
        print(rendered.rstrip())
    total = len(items)
    print()
    print(f"clippy: {total} finding(s), {len(failures)} fail the run")
    for lint, count in sorted(ignored.items()):
        print(f"  allowed, not on a changed line: {lint} x {count}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
