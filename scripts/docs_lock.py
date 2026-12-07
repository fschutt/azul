#!/usr/bin/env python3
"""docs_lock.py: the lock on the owner's wording.

THE RULE (the owner, 2026-12-07)
--------------------------------
The guide, the blog, the text of the /ui page, the release notes and the text of the release page are written by the owner. Unless he
says explicitly to copywrite them, an agent does not change them: no word, no paragraph, no heading, no rewrap, no summary sentence,
no "before / now" block, also not to document a new feature. Structure, CSS and the logic of a generator stay free to change; the
lock is about WORDING. A helpful agent that rewrites the human text makes everybody believe that all of it is AI text.

WHAT IS LOCKED (see locked_items())
    doc/guide/**/*.md, doc/blog/**/*.md               the bytes of the file
    doc/templates/release-demos.toml                  the bytes (the headings of the release page's Demos section)
    doc/templates/index.template.html                 the TEXT FINGERPRINT: the visible text and the text of alt / title /
    doc/templates/release-page.template.html          aria-label / placeholder, in document order, whitespace normalized,
                                                      script and style removed. A CSS or a structure change leaves it alone.
    api.json  versions.*.notes                        the strings of the release notes of every version

WHERE THE TRUTH IS
    One combined hash over all of it (`hash`) is the GitHub repository secret DOCS_LOCK_HASH. The repository does NOT hold the
    authoritative value. doc/DOCS_LOCK.toml lists the hash of every locked file for DIAGNOSTICS only: it tells which file changed. An
    agent that edits locked text and the manifest still fails in CI, because the combined hash no longer matches the secret.

OWNER FLOW (only the owner does this)
    1. edit or approve the wording
    2. python3 scripts/docs_lock.py manifest                      refreshes doc/DOCS_LOCK.toml
    3. python3 scripts/docs_lock.py hash | gh secret set DOCS_LOCK_HASH
    4. commit doc/DOCS_LOCK.toml

AGENTS: never set or read the secret, never edit this script, the manifest or the workflow job to get around a failure. A failure
means: you changed the owner's words. Put the change back (git checkout the file) and tell the owner what you wanted to say.

COMMANDS
    hash        the combined hash, one line, nothing else
    list        every locked item with its hash (no secret involved)
    manifest    write doc/DOCS_LOCK.toml (owner flow, step 2)
    check       local check against doc/DOCS_LOCK.toml: azul-doc check and tools/preflight_tree.sh run it
    ci          the CI job `docs_lock`: the combined hash against the secret in $DOCS_LOCK_HASH; prints only match or mismatch
                and the names of the files that differ from the manifest, never a hash. A missing secret fails only when
                $DOCS_LOCK_STRICT is set (the job sets it in website and deploy mode); an ordinary ci run prints one line and passes.
                A secret that is set and does not match fails in every mode.
"""
import hashlib
import json
import os
import pathlib
import re
import sys
from html.parser import HTMLParser

ROOT = pathlib.Path(__file__).resolve().parent.parent
MANIFEST = "doc/DOCS_LOCK.toml"

RAW_GLOBS = ("doc/guide/**/*.md", "doc/blog/**/*.md", "doc/templates/release-demos.toml")
TEXT_FINGERPRINT_FILES = ("doc/templates/index.template.html", "doc/templates/release-page.template.html")
API_JSON = "api.json"

RULE = (
    "docs lock: the guide, the blog, the /ui page text, the release notes and the release page text are the owner's wording.\n"
    "Unless the owner says explicitly to copywrite them, an agent does not change them. Structure, CSS and generator logic are free.\n"
    "Put the change back (git checkout the file) and tell the owner what you wanted to say. Never edit docs_lock.py, the manifest or\n"
    "the CI job to get around this. The owner unlocks: python3 scripts/docs_lock.py manifest, then\n"
    "python3 scripts/docs_lock.py hash | gh secret set DOCS_LOCK_HASH, then commit doc/DOCS_LOCK.toml."
)


# ---------------------------------------------------------------------------------------------
# the text fingerprint of an HTML template
# ---------------------------------------------------------------------------------------------
class _Text(HTMLParser):
    """The visible words of a page in document order: text nodes outside script and style, plus the text of the attributes a reader
    sees or a screen reader says (alt, title, aria-label, placeholder)."""

    ATTRS = ("alt", "title", "aria-label", "placeholder")
    SKIP = ("script", "style")

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.parts = []
        self.skip = 0

    def handle_starttag(self, tag, attrs):
        if tag in self.SKIP:
            self.skip += 1
        for name, value in attrs:
            if name in self.ATTRS and value and value.strip():
                self.parts.append(f"[{name}] " + " ".join(value.split()))

    def handle_startendtag(self, tag, attrs):
        # <img ... /> carries its attributes only; no skip depth to track
        for name, value in attrs:
            if name in self.ATTRS and value and value.strip():
                self.parts.append(f"[{name}] " + " ".join(value.split()))

    def handle_endtag(self, tag):
        if tag in self.SKIP and self.skip > 0:
            self.skip -= 1

    def handle_data(self, data):
        if self.skip:
            return
        text = " ".join(data.split())
        if text:
            self.parts.append(text)


def text_fingerprint(source):
    """The words of an HTML text, one per line, in document order. Two texts with the same words in the same order are the same
    fingerprint, whatever their tags, classes, scripts and styles are."""
    parser = _Text()
    parser.feed(source)
    parser.close()
    return "\n".join(parser.parts)


def _sha(text):
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _sha_bytes(data):
    return hashlib.sha256(data).hexdigest()


# ---------------------------------------------------------------------------------------------
# the locked items
# ---------------------------------------------------------------------------------------------
def locked_items(root=ROOT):
    """{item id: hash} of everything that is locked, from the files under `root`. The order of the file system does not matter."""
    root = pathlib.Path(root)
    items = {}
    for pattern in RAW_GLOBS:
        for path in sorted(root.glob(pattern)):
            if path.is_file():
                items[path.relative_to(root).as_posix()] = _sha_bytes(path.read_bytes())
    for name in TEXT_FINGERPRINT_FILES:
        path = root / name
        if path.is_file():
            items[name] = _sha(text_fingerprint(path.read_text(encoding="utf-8")))
    api = root / API_JSON
    if api.is_file():
        data = json.loads(api.read_text(encoding="utf-8"))
        for version in sorted(data):
            notes = data[version].get("notes") if isinstance(data[version], dict) else None
            items[f"{API_JSON}#notes/{version}"] = _sha(json.dumps(notes if notes is not None else [], ensure_ascii=False, separators=(",", ":")))
    return items


def combined_hash(items):
    """One hash over all items: the sorted lines `<id>\\t<hash>`."""
    return _sha("".join(f"{k}\t{items[k]}\n" for k in sorted(items)))


# ---------------------------------------------------------------------------------------------
# the manifest: diagnostics only
# ---------------------------------------------------------------------------------------------
MANIFEST_HEAD = """# doc/DOCS_LOCK.toml: the hash of every locked piece of the owner's wording. DIAGNOSTICS ONLY.
#
# THE RULE (the owner, 2026-12-07): the guide, the blog, the /ui page text, the release notes and the release page text are written by
# the owner. Unless he says explicitly to copywrite them, an agent does not change them. Structure, CSS and generator logic are free.
#
# This file only says WHICH file changed. The authoritative value is the repository secret DOCS_LOCK_HASH (one combined hash over all of
# the lines below, `python3 scripts/docs_lock.py hash`), which only the owner can set. An agent that edits locked text and this file
# still fails in CI. Agents never edit this file, scripts/docs_lock.py or the workflow job `docs_lock` to get around a failure.
#
# Owner flow: edit or approve the wording; python3 scripts/docs_lock.py manifest; python3 scripts/docs_lock.py hash | gh secret set
# DOCS_LOCK_HASH; commit this file. What is locked is written at the top of scripts/docs_lock.py.

[files]
"""


def manifest_text(items):
    return MANIFEST_HEAD + "".join(f'"{k}" = "{items[k]}"\n' for k in sorted(items))


def read_manifest(root=ROOT):
    path = pathlib.Path(root) / MANIFEST
    if not path.is_file():
        return None
    out = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        m = re.match(r'^"([^"]+)"\s*=\s*"([0-9a-f]{64})"\s*$', line)
        if m:
            out[m.group(1)] = m.group(2)
    return out


def differences(now, manifest):
    """(changed, new, gone): the item ids whose hash differs from the manifest, that the manifest does not list, and that the tree lost."""
    changed = sorted(k for k in now if k in manifest and now[k] != manifest[k])
    new = sorted(k for k in now if k not in manifest)
    gone = sorted(k for k in manifest if k not in now)
    return changed, new, gone


def report(changed, new, gone, out=None):
    out = out or sys.stderr
    for k in changed:
        print(f"  changed: {k}", file=out)
    for k in new:
        print(f"  new locked file (not in the manifest): {k}", file=out)
    for k in gone:
        print(f"  gone: {k}", file=out)


# ---------------------------------------------------------------------------------------------
# the commands
# ---------------------------------------------------------------------------------------------
def cmd_check(root=ROOT):
    manifest = read_manifest(root)
    if manifest is None:
        print(f"docs lock: {MANIFEST} is missing.\n{RULE}", file=sys.stderr)
        return 1
    changed, new, gone = differences(locked_items(root), manifest)
    if not (changed or new or gone):
        print(f"docs lock: ok ({len(manifest)} locked items)")
        return 0
    print("docs lock: the owner's wording changed.\n" + RULE, file=sys.stderr)
    report(changed, new, gone)
    return 1


def cmd_ci(root=ROOT, env=None):
    env = os.environ if env is None else env
    secret = (env.get("DOCS_LOCK_HASH") or "").strip()
    if not secret and not (env.get("DOCS_LOCK_STRICT") or "").strip():
        # an ordinary ci run: the secret may be missing; a website or deploy run sets DOCS_LOCK_STRICT and needs it
        print("docs lock: secret not set: skipped; website and deploy runs require it")
        return 0
    if not secret:
        print(
            "docs lock: the repository secret DOCS_LOCK_HASH is not set (or this run has no access to it).\n"
            "Only the owner sets it: python3 scripts/docs_lock.py hash | gh secret set DOCS_LOCK_HASH\n" + RULE,
            file=sys.stderr,
        )
        return 1
    items = locked_items(root)
    if combined_hash(items) == secret:
        print(f"docs lock: match ({len(items)} locked items)")
        return 0
    print("docs lock: mismatch. The owner's wording differs from what the owner approved.\n" + RULE, file=sys.stderr)
    manifest = read_manifest(root)
    if manifest is None:
        print(f"  ({MANIFEST} is missing, so the files cannot be named)", file=sys.stderr)
    else:
        changed, new, gone = differences(items, manifest)
        if changed or new or gone:
            report(changed, new, gone)
        else:
            print(
                "  no file differs from the manifest: the manifest itself was changed together with the text (or the secret is\n"
                "  older than the manifest). Only the owner's secret decides.",
                file=sys.stderr,
            )
    return 1


def main(argv):
    if len(argv) < 2 or argv[1] not in ("hash", "list", "manifest", "check", "ci"):
        print(__doc__, file=sys.stderr)
        return 2
    cmd = argv[1]
    if cmd == "hash":
        print(combined_hash(locked_items()))
        return 0
    if cmd == "list":
        for k, v in sorted(locked_items().items()):
            print(f"{v}  {k}")
        return 0
    if cmd == "manifest":
        items = locked_items()
        (ROOT / MANIFEST).write_text(manifest_text(items), encoding="utf-8")
        print(f"{MANIFEST}: {len(items)} locked items")
        return 0
    if cmd == "check":
        return cmd_check()
    return cmd_ci()


if __name__ == "__main__":
    sys.exit(main(sys.argv))
