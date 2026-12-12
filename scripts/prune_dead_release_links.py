#!/usr/bin/env python3
"""Turn every advertised download that was not actually published into a
visibly-unavailable entry instead of a 404.

WHY THIS EXISTS
---------------
`doc/src/dllgen/deploy.rs` renders the release page from a STATIC list of
what a release is *supposed* to contain, and it renders it during the
website-skeleton build — long before any real build artifact exists. So a
producer job that ships nothing does not remove a row from the page; it
leaves a link pointing at a file nobody ever uploaded.

Measured on the live 0.2.0 page: 71 GitHub-Release download links, 18 of
them 404 — fifteen iOS demo bundles that CI has never once produced, and
all three `azul-writer` desktop tarballs (the crate's binary is named
`azwriter`, so the staging loop copied a path that does not exist and
called it a cache hit).

A missing artifact must be an OMITTED row, never a dead link. This script
runs in `deploy_pages` after the real artifacts have been merged in and
the LARGE ones uploaded to the GitHub Release, so for the first time in
the pipeline both facts are available at once: what the page claims, and
what exists.

WHAT IT CHECKS
--------------
Two link shapes, matching `deploy.rs::asset_url`:

  https://github.com/<owner>/<repo>/releases/download/<version>/<name>
      present  <=>  <name> is in the release's asset list (--release-assets)

  https://azul.rs/ui/release/<version>/<path>
      present  <=>  <release-dir>/<path> exists on disk

Anything else is left alone.

An `<a>` whose target is absent becomes a non-clickable element carrying
the same label plus "not available", styled with the `is-missing` class
the page already uses for absent per-OS binaries.

The columns of the Demos section are the exception: a column holds only
the binaries that exist. A demo link whose file is missing is dropped from
its column, and a column left without a link is dropped as well.

Usage:
    python3 scripts/prune_dead_release_links.py \
        --version 0.2.0 \
        --release-dir website/ui/release/0.2.0 \
        --release-assets /tmp/release-asset-names.txt \
        --repo fschutt/azul \
        website/ui/release/0.2.0.html website/ui/release/0.2.0/index.html

THE RELEASES OF THE TOOLS, OF THE STORAGE SERVER AND OF THE APPS
-----------------------------------------------------------------
The pages of the tools and of the Storage Server link the files of other releases (a stable tag such as
`storage-latest`, in the same or in another repository). The pages of the apps link the demos of the release of the
version of the site. The build lists all of them in `release-downloads.json`
(doc/src/docgen/release_downloads.rs): for each release its repository, its tag and the pages that link it.
`--releases` reads that list, asks GitHub (`gh release view`) which assets each release has, and marks every link
to a file that is not there as "Not yet available":

    python3 scripts/prune_dead_release_links.py \
        --releases website/release-downloads.json --site website --missing-label "Not yet available"

A release that does not exist yet (`gh` says "release not found") is an empty release: every link to it is marked.
Any other failure of `gh` stops the run before a page is touched, because a failed call looks like an empty
release, and then every download of the site would say "Not yet available". A page of the list that is not in the
site stops it too: the list and the site must agree.

The answer is the state of the release at that moment. A run that publishes no demos (`website`) marks the demos
that are not on the release then. A page that is deployed again later shows what the release holds by then.
A grey box that the build wrote (a system with no file) holds no link, so it is left as it is.
"""
import argparse
import html
import json
import os
import re
import shlex
import subprocess
import sys

ANCHOR = re.compile(
    r"<a\b(?P<attrs>[^>]*?)\bhref=(?P<q>['\"])(?P<url>[^'\"]+)(?P=q)(?P<rest>[^>]*)>"
    r"(?P<inner>.*?)</a>",
    re.DOTALL | re.IGNORECASE,
)
CLASS_ATTR = re.compile(r"class=(['\"])(.*?)\1", re.IGNORECASE)
TAGS = re.compile(r"<[^>]+>")
# A column of the Demos section (deploy.rs / demo_apps.rs): a heading and a list of items that are one link each.
# The web column has a second class and holds commands, not links, so it does not match.
DEMO_COLUMN = re.compile(r"<li class='release-os'>(?P<head>.*?)<ul>(?P<items>.*?)</ul></li>\s*", re.DOTALL)
DEMO_LINK = re.compile(r"<li>(?P<link><a\b.*?</a>)</li>\s*", re.DOTALL)


def classify(url, version, repo, release_assets, release_dir, pages_prefix):
    """-> (kind, key) or None when the URL is not a release artifact link."""
    rel_prefix = f"https://github.com/{repo}/releases/download/{version}/"
    if url.startswith(rel_prefix):
        return ("release", url[len(rel_prefix):])
    for prefix in pages_prefix:
        if url.startswith(prefix):
            return ("pages", url[len(prefix):])
    return None


def is_present(kind, key, release_assets, release_dir):
    if kind == "release":
        return key in release_assets
    # Pages asset: strip any query/fragment, then look for the file.
    path = key.split("?", 1)[0].split("#", 1)[0]
    if not path:
        return True  # a link to the release dir itself
    candidate = os.path.join(release_dir, path)
    if os.path.exists(candidate):
        return True
    # An extensionless "clean URL" resolves to <path>/index.html.
    return os.path.exists(os.path.join(candidate, "index.html"))


def drop_dead_demo_links(src, dead_of):
    """The page without the dead links of the Demos columns -> (page, [(kind, key, label)] of the dropped).
    `dead_of(url)` is (kind, key) for a link whose file is missing and None for any other link."""
    dropped = []

    def column(m):
        def item(i):
            a = ANCHOR.search(i.group("link"))
            dead = dead_of(a.group("url")) if a else None
            if dead is None:
                return i.group(0)
            dropped.append((dead[0], dead[1], label_of(a.group("inner"))))
            return ""

        items = DEMO_LINK.sub(item, m.group("items"))
        if "<li" not in items:
            return ""
        return f"<li class='release-os'>{m.group('head')}<ul>{items}</ul></li>" + (
            m.group(0)[len(m.group(0).rstrip()):]
        )

    return DEMO_COLUMN.sub(column, src), dropped


def label_of(inner):
    """A readable label for a link whose body may be plain text or a card."""
    text = TAGS.sub(" ", inner)
    text = html.unescape(text)
    return " ".join(text.split())


def replacement(attrs, rest, inner, missing_label=None):
    """The inert stand-in for a dead link. `missing_label` (--missing-label) says "Not yet available" or the like
    instead of "not available", and turns a link that is a button (class `btn`) into a disabled button of
    the same look."""
    classes = ""
    m = CLASS_ATTR.search(attrs) or CLASS_ATTR.search(rest)
    if m:
        classes = m.group(2)
    if missing_label and "btn" in classes.split():
        # The button of the Storage Server page: the same label and stone, disabled (flora.css
        # `.btn.is-disabled`), and the plain word below the label.
        label = html.escape(missing_label, quote=True)
        return (
            f"<span class='{html.escape(classes, quote=True)} is-disabled' role='link' aria-disabled='true'>"
            f"{inner}<small class='btn-note'>{label}</small></span>"
        )
    text = missing_label or "not available"
    if missing_label and "docs-card" in classes.split():
        # The box of a download that is not published: the one grey box of the pages of the apps and of the
        # tools (docgen::apps::unavailable_box_html), under the heading of the tile, in the same markup.
        heading = re.search(r"<h4>.*?</h4>", inner, flags=re.DOTALL)
        return (
            '<div class="docs-card docs-card-unavailable" role="group" aria-disabled="true">'
            f'{heading.group(0) if heading else ""}<p class="docs-card-file">{html.escape(missing_label)}</p></div>'
        )
    if "docs-card" in classes:
        # Mirror deploy.rs::generate_asset_card's missing-asset tile exactly, so
        # a pruned card looks identical to one the generator knew was absent.
        body = re.sub(
            r"<p class='docs-card-file'>.*?</p>",
            "",
            inner,
            flags=re.DOTALL,
        )
        return (
            "<div class='docs-card is-missing'>"
            f"{body}<p class='docs-card-file'>{text}</p></div>"
        )
    return (
        f"<span class='release-link-missing is-missing'>{inner} "
        f"&mdash; {text}</span>"
    )


def prune(version, repo, release_dir, release_assets, pages, missing_label=None, fail_on_missing=False):
    """Marks the links of `pages` to files of the release `version` of `repo` that are not in `release_assets`.
    -> the exit code."""
    print(f"{len(release_assets)} published release assets for {version}")

    pages_prefix = (
        f"https://azul.rs/ui/release/{version}/",
        f"/ui/release/{version}/",
    )

    total_links = 0
    pruned = {}
    kept = 0

    for path in pages:
        if not os.path.exists(path):
            print(f"  (skip, absent) {path}")
            continue
        with open(path, encoding="utf-8") as fh:
            src = fh.read()

        def look(url):
            """(kind, key, present) for a release artifact link, None for any other link."""
            what = classify(
                url, version, repo, release_assets,
                release_dir, pages_prefix,
            )
            if what is None:
                return None
            kind, key = what
            return kind, key, is_present(kind, key, release_assets, release_dir)

        def dead_of(url):
            seen = look(url)
            return None if seen is None or seen[2] else seen[:2]

        src, dropped = drop_dead_demo_links(src, dead_of)
        removed_here = list(dropped)

        def sub(m):
            nonlocal kept
            seen = look(m.group("url"))
            if seen is None:
                return m.group(0)
            kind, key, present = seen
            if present:
                kept += 1
                return m.group(0)
            removed_here.append((kind, key, label_of(m.group("inner"))))
            return replacement(m.group("attrs"), m.group("rest"), m.group("inner"), missing_label)

        out, n = ANCHOR.subn(sub, src)
        total_links += n + len(dropped)
        if removed_here:
            with open(path, "w", encoding="utf-8") as fh:
                fh.write(out)
            for kind, key, label in removed_here:
                pruned.setdefault((kind, key), label)
        print(f"  {path}: {n} anchors scanned, {len(removed_here)} pruned")

    print(f"\n=== dead-link prune: {version} ===")
    print(f"  anchors scanned:        {total_links}")
    print(f"  artifact links kept:    {kept}")
    print(f"  artifact links pruned:  {len(pruned)}")
    for (kind, key), label in sorted(pruned.items()):
        print(f"    [{kind}] {key}  ({label})")

    if pruned and missing_label and not fail_on_missing:
        # A page that says "Not yet available" is the plan, not a defect: nothing is published yet.
        print(f"  {len(pruned)} link(s) say \"{missing_label}\": " + ", ".join(k for _, k in sorted(pruned)))
        return 0
    if pruned:
        # A warning, not an error: the page is now HONEST, which is the point.
        # The producer job that shipped nothing is where the red belongs, and
        # the post-release watchdog fetches whatever links survive.
        names = ", ".join(k for _, k in sorted(pruned))
        print(
            f"::warning::{len(pruned)} advertised artifact(s) were never "
            f"published and have been marked unavailable on the release page "
            f"instead of shipping as dead links: {names}"
        )
        if fail_on_missing:
            return 1
    return 0


class ListingFailed(Exception):
    """`gh` could not say which assets a release has, and it is not a release that does not exist."""


def list_assets(repo, tag, gh):
    """The names of the assets of the release `tag` of `repo`, as a set. `gh` is the command (a list of words).
    A release that does not exist yet is an empty release. Any other failure raises ListingFailed: a failed call must
    not look like an empty release, because then every link to it would be marked."""
    cmd = list(gh) + ["release", "view", tag, "--repo", repo, "--json", "assets", "-q", ".assets[].name"]
    try:
        done = subprocess.run(cmd, capture_output=True, text=True)
    except OSError as e:
        raise ListingFailed(f"{repo} {tag}: could not run {cmd[0]}: {e}")
    if done.returncode == 0:
        return {ln.strip() for ln in done.stdout.splitlines() if ln.strip()}
    if "not found" in done.stderr.lower():
        return set()
    raise ListingFailed(f"{repo} {tag}: {(done.stderr or done.stdout).strip()}")


def page_files(site, page):
    """The files of the page `page` (`storage/ctl`) of the site: `<page>.html` and `<page>/index.html`, the ones that exist."""
    candidates = (os.path.join(site, f"{page}.html"), os.path.join(site, page, "index.html"))
    return [p for p in candidates if os.path.isfile(p)]


def mark_releases(listing, site, gh, missing_label):
    """Reads `listing` (release-downloads.json) and marks the missing files of every release it names. -> the exit code."""
    with open(listing, encoding="utf-8") as fh:
        data = json.load(fh)
    releases = data.get("releases")
    if not isinstance(releases, list):
        print(f"::error::{listing} has no list `releases`")
        return 1
    # Everything is read before anything is written: one failed call must leave every page as it is.
    work = []
    for rel in releases:
        repo, tag, pages = rel["repo"], rel["tag"], rel["pages"]
        files = []
        for page in pages:
            here = page_files(site, page)
            if not here:
                print(f"::error::{listing} lists the page {page}, and neither {page}.html nor {page}/index.html is in {site}")
                return 1
            files.extend(here)
        try:
            assets = list_assets(repo, tag, gh)
        except ListingFailed as e:
            print(f"::error::could not list the assets of {e} - refusing to mark the downloads, because a failed call would look like an empty release")
            return 1
        if assets:
            print(f"{len(assets)} assets in {repo} {tag}")
        else:
            print(f"no assets in {repo} {tag}: every download of it says {missing_label}")
        work.append((repo, tag, assets, files))
    for repo, tag, assets, files in work:
        # the files of a release `tag` that sit on Pages are in ui/release/<tag>/ (the demos of the apps are all on the release itself)
        prune(tag, repo, os.path.join(site, "ui", "release", tag), assets, files, missing_label)
    return 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--version")
    ap.add_argument("--repo", help="owner/repo")
    ap.add_argument("--release-dir")
    ap.add_argument(
        "--release-assets",
        help="file with one published GitHub-Release asset name per line",
    )
    ap.add_argument(
        "--missing-label",
        help="what a link that was never published says instead of \"not available\" (the Storage Server "
             "pages: \"Not yet available\"); a link that is a button (class btn) becomes a disabled button, "
             "and a download tile (class docs-card) becomes the grey box of the pages of the apps",
    )
    ap.add_argument(
        "--fail-on-missing",
        action="store_true",
        help="exit 1 after pruning (for a run that must not ship holes at all)",
    )
    ap.add_argument(
        "--releases",
        help="release-downloads.json of the build: the releases whose files the pages link, with the pages. "
             "Asks GitHub for the assets of each one (needs --site; the other release options are not used)",
    )
    ap.add_argument("--site", help="the folder of the site, for --releases")
    ap.add_argument("--gh", default="gh", help="the command that is `gh` (a test puts its own in place)")
    ap.add_argument("pages", nargs="*", help="HTML files to rewrite")
    args = ap.parse_args()

    if args.releases:
        if not args.site:
            ap.error("--releases needs --site")
        return mark_releases(args.releases, args.site, shlex.split(args.gh), args.missing_label or "Not yet available")

    for name in ("version", "repo", "release_dir", "release_assets"):
        if getattr(args, name) is None:
            ap.error(f"--{name.replace('_', '-')} is required")
    if not args.pages:
        ap.error("no pages to rewrite")

    with open(args.release_assets, encoding="utf-8") as fh:
        release_assets = {ln.strip() for ln in fh if ln.strip()}
    return prune(
        args.version, args.repo, args.release_dir, release_assets, args.pages,
        args.missing_label, args.fail_on_missing,
    )


if __name__ == "__main__":
    sys.exit(main())
