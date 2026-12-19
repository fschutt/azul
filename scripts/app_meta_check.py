#!/usr/bin/env python3
"""app_meta_check.py: checks the metadata file of every app (standard library only).

Each app keeps `<dir>/app.toml` and `<dir>/icon.svg` next to its crate; `apps/app_common.toml` holds what all apps share,
including the store limits in `[limits]`. The layout is described in doc/app_metadata.md.

    python3 -I scripts/app_meta_check.py [repo root]

Prints one `PROBLEM <file>: <text>` line per problem and a last line with the count. Exits 1 when a problem is found.
"""
import glob
import os
import re
import sys
import tomllib

ROOT = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
PATTERNS = ("apps/*/app.toml", "examples/*/app.toml", "libs/*/app.toml")


def main():
    problems = []
    common = tomllib.load(open(os.path.join(ROOT, "apps/app_common.toml"), "rb"))
    lim = common["limits"]
    # field -> the limit it is held to, in characters per language
    limits = {
        "name": min(lim["apple_name"], lim["play_title"]),
        "subtitle": lim["apple_subtitle"],
        "short_description": lim["play_short_description"],
        "description": min(lim["apple_description"], lim["play_full_description"]),
        "keywords": lim["apple_keywords"],
    }
    langs = common["locales"]["shipped"]
    files = sorted(f for p in PATTERNS for f in glob.glob(os.path.join(ROOT, p)))
    slugs = {}
    for path in files:
        rel = os.path.relpath(path, ROOT)
        folder = os.path.dirname(rel)
        try:
            data = tomllib.load(open(path, "rb"))
        except tomllib.TOMLDecodeError as e:
            problems.append((rel, f"does not parse: {e}"))
            continue
        app = data.get("app", {})
        slug = app.get("slug", "")
        if not re.fullmatch(r"[a-z0-9]+", slug):
            problems.append((rel, f"slug {slug!r} is not [a-z0-9]+"))
        if slug in slugs:
            problems.append((rel, f"slug {slug!r} is also used by {slugs[slug]}"))
        slugs[slug] = rel
        if app.get("dir") != folder:
            problems.append((rel, f"dir {app.get('dir')!r} differs from the folder {folder!r}"))
        if not os.path.isfile(os.path.join(ROOT, folder, "icon.svg")):
            problems.append((rel, f"{folder}/icon.svg is missing"))
        if not app.get("ships", True):
            continue
        if app.get("bundle_id") != f"io.azlin.{slug}":
            problems.append((rel, f"bundle_id {app.get('bundle_id')!r} is not 'io.azlin.{slug}'"))
        for field, limit in limits.items():
            table = data.get(field)
            if not isinstance(table, dict):
                problems.append((rel, f"[{field}] is missing"))
                continue
            for lang in langs:
                text = table.get(lang)
                if not isinstance(text, str) or not text.strip():
                    problems.append((rel, f"{field}.{lang} is missing"))
                elif len(text) > limit:
                    problems.append((rel, f"{field}.{lang} is {len(text)} characters, the limit is {limit}"))
    for rel, text in problems:
        print(f"PROBLEM {rel}: {text}")
    print(f"app_meta_check: {len(files)} app files, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
