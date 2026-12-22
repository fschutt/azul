#!/usr/bin/env python3
"""Regenerates docs/COMMANDS.md from a built azctl's `--help`, or checks that it is current.

    python3 scripts/gen_commands_md.py target/debug/azctl            # rewrite docs/COMMANDS.md
    python3 scripts/gen_commands_md.py --check target/debug/azctl    # exit 1 when it is stale

It asks only the binary: `azctl --help`, then `azctl <command> --help` for every command the help lists, down
the tree. The doc's introduction (everything before the first `## ` heading) is kept as it is, and so is the
text written by hand after a section's help block: it moves with its command. A command that is gone loses its
section and its notes; a new one gets a section with no notes.

The help is asked for with an almost empty environment (no HOME, no AZLIN_* variables, no colour, a dumb
terminal), so the text does not depend on the machine or the operator's config.
"""
import argparse
import os
import re
import subprocess
import sys

HEAD = re.compile(r"^(#{2,6}) `(azctl[^`]*)`$", re.M)
DEFAULT_DOC = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "docs", "COMMANDS.md")
ENV = {"PATH": "/usr/bin:/bin", "NO_COLOR": "1", "TERM": "dumb", "LANG": "C", "LC_ALL": "C"}


def helptext(azctl, path):
    out = subprocess.run([azctl, *path, "--help"], capture_output=True, text=True, env=ENV)
    if out.returncode != 0:
        sys.exit(f"`{' '.join(['azctl', *path, '--help'])}` failed ({out.returncode}): {out.stderr.strip()}")
    return out.stdout.rstrip("\n")


def subcommands(text):
    m = re.search(r"^Commands:\n((?:  .*\n?)+)", text, re.M)
    if not m:
        return []
    names = []
    for line in m.group(1).splitlines():
        mm = re.match(r"^  (\S+)", line)
        if mm and mm.group(1) != "help":
            names.append(mm.group(1))
    return names


def old_notes(doc):
    """The hand-written text after each section's last code block, by command."""
    notes = {}
    heads = list(HEAD.finditer(doc))
    for i, h in enumerate(heads):
        end = heads[i + 1].start() if i + 1 < len(heads) else len(doc)
        body = doc[h.end():end]
        fence = body.rfind("```\n")
        if fence < 0:
            continue
        tail = body[fence + 4:].strip()
        if tail:
            notes[h.group(2)] = tail
    return notes


def section(azctl, path, out, notes):
    text = helptext(azctl, path)
    lines = text.split("\n")
    i = next((k for k, l in enumerate(lines) if l.startswith("Usage: ")), 0)
    about = " ".join(l.strip() for l in lines[:i] if l.strip())
    body = re.sub(r"^Usage: ", "", "\n".join(lines[i:]))
    name = " ".join(["azctl", *path])
    out.append(f"{'#' * min(2 + len(path), 6)} `{name}`\n")
    if about:
        out.append(about + "\n")
    out.append("```\n" + body + "\n```\n")
    if name in notes:
        out.append(notes[name] + "\n")
    for sub in subcommands(text):
        section(azctl, [*path, sub], out, notes)


def generate(azctl, doc):
    intro = doc[: doc.index("\n## ") + 1]
    out = []
    section(azctl, [], out, old_notes(doc))
    return intro + "\n".join(out)


def sections(doc):
    """Each command's section text, by command."""
    heads = list(HEAD.finditer(doc))
    return {
        h.group(2): doc[h.start():(heads[i + 1].start() if i + 1 < len(heads) else len(doc))]
        for i, h in enumerate(heads)
    }


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--check", action="store_true", help="compare only; exit 1 when the doc is stale")
    ap.add_argument("azctl", help="the azctl binary to ask, e.g. target/debug/azctl")
    ap.add_argument("doc", nargs="?", default=DEFAULT_DOC, help="the doc (default: docs/COMMANDS.md)")
    args = ap.parse_args()
    with open(args.doc) as f:
        doc = f.read()
    new = generate(args.azctl, doc)
    if not args.check:
        with open(args.doc, "w") as f:
            f.write(new)
        return
    if new == doc:
        print(f"{args.doc} is current ({len(sections(new))} commands)")
        return
    have, want = sections(doc), sections(new)
    for name in sorted(want.keys() - have.keys()):
        print(f"missing:  {name}")
    for name in sorted(have.keys() - want.keys()):
        print(f"retired:  {name}")
    for name in sorted(have.keys() & want.keys()):
        if have[name] != want[name]:
            print(f"changed:  {name}")
    print(f"{args.doc} is stale: run `python3 scripts/gen_commands_md.py {args.azctl}` and commit the result")
    sys.exit(1)


if __name__ == "__main__":
    main()
