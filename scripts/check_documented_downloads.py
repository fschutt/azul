#!/usr/bin/env python3
"""Every download that the published site documents exists where its URL says.

    check_documented_downloads.py <website dir> <release asset names> <version> [--pages-missing warn|error] [--release-missing warn|error]

The install steps and the guides name two places for a file of release/<version>/:
  https://azul.rs/ui/release/<version>/<file>                 the file is in <website dir>/ui/release/<version>/
  https://github.com/<owner>/<repo>/releases/download/<version>/<file>
                                                              the file is a name in <release asset names>
The trim step of rust.yml moves files from the first place to the second. A command that names a place
where the file is not leaves a user with a 404. The prune script cares for the links of the release page.
This checks the commands, which nothing else reads before the site is live.

It reads what users read: api.json of the release, the pages of the guide, the front page, the release
pages and the files for agents (skill.md, llms.txt). <release asset names> is the file the prune script
reads, one asset name per line. The names the demo workflow uploads (`Az...`) are not checked here.

--pages-missing and --release-missing say what a missing file is. The deploy passes `warn` for both:
some files come from builds that may fail (a macOS Intel library, a Python extension), and the
checks after the deploy fail on those. A warning names the file and the pages that document it.
Exit 0 = nothing is an error. Exit 1 = a list of the errors, or no documented download found at all.
"""
import argparse
import pathlib
import re
import sys

PAGES = re.compile(
    r"(?:\$HOSTNAME|%HOSTNAME%|\$\$HOSTNAME\$\$|https://azul\.rs)/ui/release/(?:\$VERSION|%VERSION%|\$\$VERSION\$\$|[0-9][0-9.]*)/([A-Za-z0-9_.\-/$%]+)"
)
RELEASE = re.compile(
    r"https://github\.com/[A-Za-z0-9_.\-]+/[A-Za-z0-9_.\-]+/releases/download/(?:\$VERSION|%VERSION%|\$\$VERSION\$\$|[0-9][0-9.]*)/([A-Za-z0-9_.\-$%]+)"
)


def documented(text: str, version: str):
    """(kind, file) for every download URL of a text, the version marker filled in."""
    fill = lambda s: s.replace("$$VERSION$$", version).replace("$VERSION", version).replace("%VERSION%", version)
    for m in PAGES.finditer(text):
        yield "pages", fill(m.group(1)).rstrip(".")
    for m in RELEASE.finditer(text):
        yield "release", fill(m.group(1)).rstrip(".")


def site_sources(site: pathlib.Path, version: str):
    """The files of the site that document downloads."""
    ui = site / "ui"
    yield ui / "release" / version / "api.json"
    for pattern in ("*.html", "*.txt", "*.md", "guide/**/*.html", "release/*.html"):
        yield from sorted(ui.glob(pattern))


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("website")
    ap.add_argument("assets")
    ap.add_argument("version")
    ap.add_argument("--pages-missing", choices=["warn", "error"], default="error")
    ap.add_argument("--release-missing", choices=["warn", "error"], default="error")
    args = ap.parse_args()

    site = pathlib.Path(args.website)
    release_dir = site / "ui" / "release" / args.version
    assets = {l.strip() for l in pathlib.Path(args.assets).read_text(encoding="utf-8").splitlines() if l.strip()}

    missing: dict[tuple, set] = {}
    checked = 0
    for src in site_sources(site, args.version):
        if not src.is_file():
            continue
        for kind, name in documented(src.read_text(encoding="utf-8", errors="replace"), args.version):
            if name.startswith("Az") or name.endswith(("/", "%", "$")):
                continue
            checked += 1
            ok = (release_dir / name).exists() if kind == "pages" else name in assets
            if not ok:
                missing.setdefault((kind, name), set()).add(str(src.relative_to(site)))
    if not checked:
        print("::error::found no documented download at all: the patterns or the paths are wrong", file=sys.stderr)
        return 1
    failed = 0
    for (kind, name), where in sorted(missing.items()):
        place = f"{release_dir}/{name}" if kind == "pages" else "the release assets"
        level = "warning" if (args.pages_missing if kind == "pages" else args.release_missing) == "warn" else "error"
        failed += level == "error"
        shown = ", ".join(sorted(where)[:3]) + (" ..." if len(where) > 3 else "")
        print(f"::{level}::{name} is documented on {kind} in {shown}, but it is not in {place}")
    print(f"{checked} documented downloads checked, {len(missing)} missing, {failed} of them an error")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
