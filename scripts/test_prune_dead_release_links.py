#!/usr/bin/env python3
"""Tests of scripts/prune_dead_release_links.py: which release links are dead and what replaces them. A dead link
of the page becomes a span that says "not available"; a dead link of a column of the Demos section is dropped,
and so is a column left without a link. The pages of the tools and of the Storage Server are marked from the list of the
build (--releases). Standard library only.

    python3 scripts/test_prune_dead_release_links.py
"""
import json
import os
import pathlib
import shlex
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE / "prune_dead_release_links.py"
VERSION = "0.2.0"
REPO = "owner/azul"
RELEASE = f"https://github.com/{REPO}/releases/download/{VERSION}"
PAGES = f"https://azul.rs/ui/release/{VERSION}"


def link(name, label=".tar.gz"):
    return f"<a href='{RELEASE}/{name}'>{label}</a>"


def demo_column(heading, names):
    """A column the way demo_apps.rs writes it: the heading, then one item with one link per app."""
    items = "\n                    ".join(f"<li>{link(n, n.split('-')[0])}</li>" for n in names)
    return (f"<li class='release-os'><strong>{heading}</strong>\n                  <ul>\n"
            f"                    {items}\n                  </ul></li>")


def demos(*columns):
    return ("<ul class='release-demos' id='demo-list'>\n                "
            + "\n                ".join(columns) + "\n              </ul>")


class Harness(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = pathlib.Path(self.tmp.name)
        self.release_dir = self.dir / "release"
        self.release_dir.mkdir()

    def run_prune(self, html, assets=(), extra=(), version=VERSION, repo=REPO):
        """Run the script on one page -> (the page afterwards, stdout)."""
        page = self.dir / "page.html"
        page.write_text(html, encoding="utf-8")
        names = self.dir / "assets.txt"
        names.write_text("".join(a + "\n" for a in assets), encoding="utf-8")
        cmd = [sys.executable, str(SCRIPT), "--version", version, "--repo", repo,
               "--release-dir", str(self.release_dir), "--release-assets", str(names), *extra, str(page)]
        done = subprocess.run(cmd, capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        return page.read_text(encoding="utf-8"), done.stdout


class PruneTest(Harness):
    # ---- the links of the page ---------------------------------------------------------------------
    def test_a_published_release_link_is_kept(self):
        html = f"<p>{link('AzWidgets-linux.tar.gz')}</p>"
        out, log = self.run_prune(html, assets=["AzWidgets-linux.tar.gz"])
        self.assertEqual(out, html)
        self.assertIn("artifact links kept:    1", log)

    def test_a_dead_release_link_becomes_a_span_with_the_label_and_the_bare_text(self):
        out, log = self.run_prune(f"<td>{link('AzWidgets-linux.tar.gz')}</td>", assets=["other.zip"])
        self.assertEqual(out, "<td><span class='release-link-missing is-missing'>.tar.gz &mdash; not available</span></td>")
        self.assertNotIn("href", out)
        self.assertNotIn("title=", out)
        self.assertIn("artifact links pruned:  1", log)

    def test_a_pages_link_is_dead_when_its_file_is_not_in_the_release_dir(self):
        (self.release_dir / "here.txt").write_text("x")
        html = (f"<a href='{PAGES}/here.txt'>here</a> <a href='{PAGES}/gone.txt'>gone</a> "
                f"<a href='https://example.org/x'>elsewhere</a>")
        out, _ = self.run_prune(html, assets=["x"])
        self.assertIn(f"<a href='{PAGES}/here.txt'>here</a>", out)
        self.assertIn("<span class='release-link-missing is-missing'>gone &mdash; not available</span>", out)
        self.assertIn("<a href='https://example.org/x'>elsewhere</a>", out)

    def test_a_dead_card_keeps_its_tile_and_loses_the_file_line(self):
        html = (f"<a class='docs-card' href='{RELEASE}/guide.pdf'><h4>Guide</h4>"
                f"<p class='docs-card-file'>guide.pdf</p></a>")
        out, _ = self.run_prune(html, assets=["x"])
        self.assertEqual(out, "<div class='docs-card is-missing'><h4>Guide</h4>"
                              "<p class='docs-card-file'>not available</p></div>")

    # ---- the columns of the Demos section ----------------------------------------------------------
    def test_a_dead_demo_link_is_dropped_from_its_column(self):
        page = demos(demo_column("Linux", ["AzMaps-linux.tar.gz", "AzPaint-linux.tar.gz", "AzMeet-linux.tar.gz"]))
        out, log = self.run_prune(page, assets=["AzMaps-linux.tar.gz", "AzMeet-linux.tar.gz"])
        self.assertIn("AzMaps-linux.tar.gz", out)
        self.assertIn("AzMeet-linux.tar.gz", out)
        self.assertNotIn("AzPaint", out)
        self.assertNotIn("not available", out)
        self.assertEqual(out.count("<li><a "), 2)
        self.assertIn("<strong>Linux</strong>", out)
        self.assertIn("artifact links pruned:  1", log)

    def test_a_column_without_a_link_is_dropped_with_its_heading(self):
        page = demos(demo_column("Linux", ["AzMaps-linux.tar.gz"]),
                     demo_column("Windows", ["AzMaps-windows.exe.tar.gz"]))
        out, _ = self.run_prune(page, assets=["AzMaps-linux.tar.gz"])
        self.assertIn("<strong>Linux</strong>", out)
        self.assertNotIn("Windows", out)
        self.assertNotIn("not available", out)
        self.assertEqual(out.count("release-os"), 1)

    def test_a_page_whose_demos_were_all_published_does_not_change(self):
        page = demos(demo_column("Linux", ["AzMaps-linux.tar.gz", "AzPaint-linux.tar.gz"]),
                     demo_column("Windows", ["AzMaps-windows.exe.tar.gz"]))
        out, log = self.run_prune(
            page, assets=["AzMaps-linux.tar.gz", "AzPaint-linux.tar.gz", "AzMaps-windows.exe.tar.gz"])
        self.assertEqual(out, page)
        self.assertIn("artifact links kept:    3", log)
        self.assertIn("artifact links pruned:  0", log)

    def test_the_web_column_holds_commands_and_is_left_alone(self):
        web = ("<li class='release-os release-os-web'><strong>Web (Docker, experimental)</strong>\n"
               "                  <ul>\n                    <li><strong>AzMaps</strong>\n"
               "                      <pre><code class='language-bash'>docker build https://azul.rs/ui/release/0.2.0/AzMaps.Dockerfile -t azmaps\n"
               "docker run -p 8080:8080 azmaps</code></pre></li>\n                  </ul></li>")
        page = demos(demo_column("Linux", ["AzMaps-linux.tar.gz"]), web)
        out, _ = self.run_prune(page, assets=["x"])
        self.assertNotIn("<strong>Linux</strong>", out)
        self.assertIn(web, out)

    def test_the_links_outside_the_demos_are_still_marked_not_available(self):
        page = demos(demo_column("Linux", ["AzMaps-linux.tar.gz"])) + f"<p>{link('libazul.so', 'libazul')}</p>"
        out, _ = self.run_prune(page, assets=["x"])
        self.assertEqual(out.count("&mdash; not available</span>"), 1)
        self.assertIn("libazul &mdash; not available", out)
        self.assertNotIn("AzMaps", out)


# The Storage Server page: its buttons link a release of another repository under a stable tag, and a file
# that is not published says "Not yet available" (rust.yml, "Mark the Storage Server downloads ..."). The two
# anchors are the text docgen's downloads_test.rs holds the button function to.
STORAGE_REPO = "owner/files"
STORAGE_TAG = "storage-latest"
STORAGE_URL = f"https://github.com/{STORAGE_REPO}/releases/download/{STORAGE_TAG}"
STORAGE_PRIMARY = (f'<a class="btn btn-primary" href="{STORAGE_URL}/StorageServer-x86_64.iso" '
                   'title="Storage Server ISO for x86-64">Download ISO</a>')
STORAGE_SECONDARY = (f'<a class="btn btn-secondary" href="{STORAGE_URL}/StorageServer-x86_64.iso" '
                     'title="Storage Server ISO for x86-64">Download ISO</a>')
STORAGE_MORE = f'<a href="{STORAGE_URL}/SHA256SUMS">SHA-256 checksums</a>'


class StorageDownloadsTest(Harness):
    def storage(self, html, assets=()):
        return self.run_prune(html, assets=assets, extra=["--missing-label", "Not yet available"],
                              version=STORAGE_TAG, repo=STORAGE_REPO)

    def test_a_published_button_is_kept(self):
        html = f"<div>{STORAGE_PRIMARY}\n{STORAGE_MORE}</div>"
        out, _ = self.storage(html, assets=["StorageServer-x86_64.iso", "SHA256SUMS"])
        self.assertEqual(out, html)

    def test_a_missing_primary_button_is_a_disabled_button_that_says_not_yet_available(self):
        out, log = self.storage(STORAGE_PRIMARY, assets=["SHA256SUMS"])
        self.assertEqual(out, "<span class='btn btn-primary is-disabled' role='link' aria-disabled='true'>"
                              "Download ISO<small class='btn-note'>Not yet available</small></span>")
        self.assertNotIn("href", out)
        self.assertIn("Not yet available", log)

    def test_a_missing_secondary_button_keeps_its_stone(self):
        out, _ = self.storage(STORAGE_SECONDARY, assets=[])
        self.assertTrue(out.startswith("<span class='btn btn-secondary is-disabled'"), out)

    def test_a_missing_plain_link_says_not_yet_available_not_not_available(self):
        out, _ = self.storage(STORAGE_MORE, assets=[])
        self.assertEqual(out, "<span class='release-link-missing is-missing'>SHA-256 checksums &mdash; Not yet available</span>")

    def test_an_empty_release_disables_every_button_and_is_not_an_error(self):
        out, _ = self.storage(f"{STORAGE_PRIMARY} {STORAGE_SECONDARY} {STORAGE_MORE}", assets=[])
        self.assertNotIn("href", out)
        self.assertEqual(out.count("Not yet available"), 3)

    def test_without_the_flag_a_button_is_the_old_span(self):
        out, _ = self.run_prune(STORAGE_PRIMARY, assets=[], version=STORAGE_TAG, repo=STORAGE_REPO)
        self.assertEqual(out, "<span class='release-link-missing is-missing'>Download ISO &mdash; not available</span>")

    def test_a_missing_tile_of_a_tool_page_becomes_the_grey_box_under_its_heading(self):
        tile = (f"<a class=\"docs-card\" data-os=\"linux\" href=\"{STORAGE_URL}/AzCtl-linux-x86_64.tar.gz\">"
                "<h4>Linux x86-64</h4><p class=\"docs-card-file\">AzCtl-linux-x86_64.tar.gz</p></a>")
        out, _ = self.storage(tile, assets=[])
        self.assertEqual(out, "<div class=\"docs-card docs-card-unavailable\" role=\"group\" aria-disabled=\"true\">"
                              "<h4>Linux x86-64</h4><p class=\"docs-card-file\">Not yet available</p></div>")
        self.assertNotIn("href", out)
        self.assertNotIn("data-os", out)
        kept, _ = self.storage(tile, assets=["AzCtl-linux-x86_64.tar.gz"])
        self.assertEqual(kept, tile)

    def test_a_link_of_another_release_is_left_alone(self):
        html = f'<a class="btn" href="https://github.com/owner/files/releases/download/other/x.iso">x</a>'
        out, _ = self.storage(html, assets=[])
        self.assertEqual(out, html)


# The page of a tool, as docgen's tool_pages.rs writes it: a tile for each system and, last in the same grid, the tile of
# the checksums. The strings are the text tool_pages_test.rs holds the generator to. A tool names its own release (here: owner/tools, the
# tag page-proxy-latest), and the page of the Storage Server another one.
TOOL_REPO = "owner/tools"
TOOL_TAG = "page-proxy-latest"
TOOL_URL = f"https://github.com/{TOOL_REPO}/releases/download/{TOOL_TAG}"


def tile(os_name, heading, file, url=TOOL_URL):
    return (f'<a class="docs-card" data-os="{os_name}" href="{url}/{file}"><h4>{heading}</h4>'
            f'<p class="docs-card-file">{file}</p></a>\n')


CHECKSUMS_HEADING = "SHA-256 of every file"


def checksums_tile(url=TOOL_URL):
    """The tile of the checksums: the tile of a file that is no build for a system, so it has no data-os."""
    return (f'<a class="docs-card" href="{url}/SHA256SUMS"><h4>{CHECKSUMS_HEADING}</h4>'
            '<p class="docs-card-file">SHA256SUMS</p></a>\n')


def grey_box(heading):
    """The box of docgen::apps::unavailable_box_html, without its line break."""
    return ('<div class="docs-card docs-card-unavailable" role="group" aria-disabled="true">'
            f'<h4>{heading}</h4><p class="docs-card-file">Not yet available</p></div>')


LINUX = tile("linux", "Linux x86-64", "AzPageProxy-linux-x86_64.tar.gz")
ARM = tile("linux", "Linux arm64", "AzPageProxy-linux-arm64.tar.gz")


def tool_page(*tiles, checksums=True):
    """A tool page: the navigation (a link that is no release link), the boxes with the checksums last, the copy."""
    return ('<nav><a href="/storage">Storage</a> <a href="https://github.com/owner/tools">Source</a></nav>\n'
            '<h2 id="downloads">Downloads</h2>\n<div class="docs-card-grid">\n' + "".join(tiles)
            + (checksums_tile() if checksums else "") + "</div>\n" + '<div class="app-copy"><h2>Install</h2></div>\n')


class ToolPageTest(Harness):
    def tool(self, html, assets=()):
        return self.run_prune(html, assets=assets, extra=["--missing-label", "Not yet available"],
                              version=TOOL_TAG, repo=TOOL_REPO)

    def test_a_tool_page_whose_files_are_all_published_does_not_change(self):
        html = tool_page(LINUX, ARM)
        out, log = self.tool(html, assets=["AzPageProxy-linux-x86_64.tar.gz", "AzPageProxy-linux-arm64.tar.gz", "SHA256SUMS"])
        self.assertEqual(out, html)
        self.assertIn("artifact links pruned:  0", log)

    def test_a_tool_page_of_a_release_that_does_not_exist_has_a_grey_box_for_every_system_and_no_link(self):
        out, _ = self.tool(tool_page(LINUX, ARM), assets=[])
        self.assertEqual(out.count(grey_box("Linux x86-64")), 1)
        self.assertEqual(out.count(grey_box("Linux arm64")), 1)
        self.assertEqual(out.count(grey_box(CHECKSUMS_HEADING)), 1, "the tile of the checksums is a grey box like the others")
        self.assertEqual(out.count("Not yet available"), 3, out)
        self.assertNotIn(TOOL_URL, out)
        self.assertNotIn("data-os", out)
        self.assertNotIn("release-link-missing", out, "no line of words is left: every file of the page is a tile")
        # the other links of the page are not the business of the script
        self.assertIn('<a href="/storage">Storage</a> <a href="https://github.com/owner/tools">Source</a>', out)
        self.assertIn('<h2 id="downloads">Downloads</h2>', out)
        self.assertIn('<div class="app-copy"><h2>Install</h2></div>', out)

    def test_a_tool_page_with_some_of_its_files_keeps_the_tiles_that_are_there_in_their_places(self):
        out, _ = self.tool(tool_page(LINUX, ARM), assets=["AzPageProxy-linux-x86_64.tar.gz", "SHA256SUMS"])
        self.assertIn(LINUX, out)
        self.assertNotIn("AzPageProxy-linux-arm64.tar.gz", out)
        self.assertIn(f"{LINUX}{grey_box('Linux arm64')}", out, "the grey box stands where the tile was")
        self.assertIn(checksums_tile(), out)
        self.assertEqual(out.count("Not yet available"), 1)

    def test_a_tool_page_whose_checksums_are_missing_marks_only_that_tile(self):
        out, _ = self.tool(tool_page(LINUX), assets=["AzPageProxy-linux-x86_64.tar.gz"])
        self.assertIn(f"{LINUX}{grey_box(CHECKSUMS_HEADING)}", out, "the grey box stands where the tile was, with its heading")
        self.assertNotIn("SHA256SUMS", out)
        self.assertEqual(out.count("Not yet available"), 1)

    def test_a_tool_page_without_a_file_has_nothing_to_mark(self):
        html = tool_page(grey_box("Linux x86-64") + "\n", checksums=False)
        out, log = self.tool(html, assets=[])
        self.assertEqual(out, html)
        self.assertIn("artifact links pruned:  0", log)

    def test_a_tile_of_another_release_on_the_same_page_is_left_alone(self):
        other = tile("linux", "Linux x86-64", "AzCtl-linux-x86_64.tar.gz",
                     url="https://github.com/owner/files/releases/download/storage-latest")
        out, _ = self.tool(tool_page(LINUX, other), assets=[])
        self.assertIn(other, out)
        self.assertIn(grey_box("Linux x86-64"), out)


# --releases: the list of the build, one call of `gh` for each release, and every page of the list rewritten. A stand-in for
# `gh` answers from a file, so the test needs no network: it says "release not found" for a release that is not in the
# file, and the words of an error for a release whose entry is {"error": ...}.
FAKE_GH = """\
import json, os, sys
args = sys.argv[1:]
with open(os.environ["FAKE_GH_LOG"], "a") as log:
    log.write(" ".join(args) + "\\n")
world = json.load(open(os.environ["FAKE_GH_WORLD"]))
tag, repo = args[2], args[args.index("--repo") + 1]
entry = world.get(repo + "@" + tag)
if entry is None:
    sys.stderr.write("release not found\\n")
    sys.exit(1)
if isinstance(entry, dict):
    sys.stderr.write(entry["error"] + "\\n")
    sys.exit(1)
for name in entry:
    print(name)
"""
FILES_REPO = "owner/files"
FILES_TAG = "storage-latest"
FILES_URL = f"https://github.com/{FILES_REPO}/releases/download/{FILES_TAG}"
CTL = tile("linux", "Linux x86-64", "AzCtl-linux-x86_64.tar.gz", url=FILES_URL)
CTL_MAC = tile("macos", "macOS Apple Silicon", "AzCtl-macos-arm64.tar.gz", url=FILES_URL)
TABLE = (f'<table><tr><td><a href="{FILES_URL}/StorageServer-x86_64.iso">StorageServer-x86_64.iso</a></td>'
         f'<td>The boot image.</td></tr></table>\n')


class ReleasesHarness(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = pathlib.Path(self.tmp.name)
        self.site = self.dir / "site"
        self.site.mkdir()
        (self.dir / "gh.py").write_text(FAKE_GH, encoding="utf-8")
        self.log = self.dir / "gh.log"

    def page(self, name, html):
        """A page at both addresses, as the build writes it."""
        for path in (self.site / f"{name}.html", self.site / name / "index.html"):
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(html, encoding="utf-8")

    def read(self, name):
        return (self.site / f"{name}.html").read_text(encoding="utf-8"), (self.site / name / "index.html").read_text(encoding="utf-8")

    def listing(self, releases):
        path = self.dir / "release-downloads.json"
        path.write_text(json.dumps({"releases": releases}), encoding="utf-8")
        return path

    def run_releases(self, listing, world, gh=None, expect=0):
        (self.dir / "world.json").write_text(json.dumps(world), encoding="utf-8")
        env = dict(os.environ, FAKE_GH_WORLD=str(self.dir / "world.json"), FAKE_GH_LOG=str(self.log))
        gh = gh or f"{shlex.quote(sys.executable)} {shlex.quote(str(self.dir / 'gh.py'))}"
        done = subprocess.run([sys.executable, str(SCRIPT), "--releases", str(listing), "--site", str(self.site),
                               "--missing-label", "Not yet available", "--gh", gh],
                              capture_output=True, text=True, env=env)
        self.assertEqual(done.returncode, expect, done.stdout + done.stderr)
        return done.stdout



class ReleasesModeTest(ReleasesHarness):
    def two_releases(self):
        self.page("storage/ctl", tool_page_of(CTL, CTL_MAC))
        self.page("storage/releases", TABLE)
        self.page("pages/proxy", tool_page(LINUX, ARM))
        return self.listing([
            {"repo": FILES_REPO, "tag": FILES_TAG, "files": ["AzCtl-linux-x86_64.tar.gz"], "pages": ["storage/ctl", "storage/releases"]},
            {"repo": TOOL_REPO, "tag": TOOL_TAG, "files": ["AzPageProxy-linux-x86_64.tar.gz"], "pages": ["pages/proxy"]},
        ])

    def test_no_release_at_all_marks_every_download_of_every_listed_page_at_both_addresses(self):
        listing = self.two_releases()
        out = self.run_releases(listing, world={})
        for name in ("storage/ctl", "storage/releases", "pages/proxy"):
            for html in self.read(name):
                self.assertNotIn("releases/download", html, name)
                self.assertNotIn("data-os", html, name)
                self.assertIn("Not yet available", html, name)
        self.assertEqual(self.read("storage/ctl")[0], self.read("storage/ctl")[1])
        self.assertIn(grey_box("macOS Apple Silicon"), self.read("storage/ctl")[0])
        self.assertIn("StorageServer-x86_64.iso &mdash; Not yet available", self.read("storage/releases")[0])
        self.assertIn(f"no assets in {FILES_REPO} {FILES_TAG}", out)

    def test_each_release_is_asked_once_with_the_exact_call(self):
        self.run_releases(self.two_releases(), world={})
        calls = self.log.read_text(encoding="utf-8").splitlines()
        self.assertEqual(calls, [
            f"release view {FILES_TAG} --repo {FILES_REPO} --json assets -q .assets[].name",
            f"release view {TOOL_TAG} --repo {TOOL_REPO} --json assets -q .assets[].name",
        ])

    def test_a_release_with_some_of_its_files_keeps_those_and_marks_the_rest(self):
        listing = self.two_releases()
        self.run_releases(listing, world={f"{FILES_REPO}@{FILES_TAG}": ["AzCtl-linux-x86_64.tar.gz", "SHA256SUMS"]})
        ctl, ctl_twin = self.read("storage/ctl")
        self.assertIn(CTL, ctl)
        self.assertIn(grey_box("macOS Apple Silicon"), ctl)
        self.assertEqual(ctl, ctl_twin)
        self.assertIn("StorageServer-x86_64.iso &mdash; Not yet available", self.read("storage/releases")[0])
        proxy = self.read("pages/proxy")[0]
        self.assertNotIn("releases/download", proxy, "the other release does not exist")

    def test_a_published_release_leaves_every_page_as_it_was(self):
        listing = self.two_releases()
        before = {n: self.read(n) for n in ("storage/ctl", "storage/releases", "pages/proxy")}
        world = {
            f"{FILES_REPO}@{FILES_TAG}": ["AzCtl-linux-x86_64.tar.gz", "AzCtl-macos-arm64.tar.gz", "StorageServer-x86_64.iso"],
            f"{TOOL_REPO}@{TOOL_TAG}": ["AzPageProxy-linux-x86_64.tar.gz", "AzPageProxy-linux-arm64.tar.gz", "SHA256SUMS"],
        }
        self.run_releases(listing, world=world)
        after = {n: self.read(n) for n in before}
        self.assertEqual(after["storage/ctl"], before["storage/ctl"])
        self.assertEqual(after["storage/releases"], before["storage/releases"])
        self.assertEqual(after["pages/proxy"], before["pages/proxy"])

    def test_an_error_of_gh_that_is_not_a_missing_release_stops_the_run_before_any_page_is_touched(self):
        listing = self.two_releases()
        before = {n: self.read(n) for n in ("storage/ctl", "storage/releases", "pages/proxy")}
        for message in ("HTTP 502: Bad Gateway", "API rate limit exceeded for installation", "HTTP 401: Bad credentials"):
            # the first release does not exist (it would be marked), the second one fails: nothing is written
            out = self.run_releases(listing, world={f"{TOOL_REPO}@{TOOL_TAG}": {"error": message}}, expect=1)
            self.assertIn("::error::", out)
            self.assertIn("refusing to mark the downloads", out)
            self.assertIn(message, out)
            self.assertEqual({n: self.read(n) for n in before}, before, message)

    def test_a_gh_that_cannot_be_started_stops_the_run(self):
        listing = self.two_releases()
        before = self.read("storage/ctl")
        out = self.run_releases(listing, world={}, gh=str(self.dir / "no-such-gh"), expect=1)
        self.assertIn("::error::", out)
        self.assertEqual(self.read("storage/ctl"), before)

    def test_a_page_of_the_list_that_is_not_in_the_site_stops_the_run(self):
        listing = self.two_releases()
        data = json.loads(listing.read_text(encoding="utf-8"))
        data["releases"][0]["pages"].append("storage/gone")
        listing.write_text(json.dumps(data), encoding="utf-8")
        before = self.read("storage/ctl")
        out = self.run_releases(listing, world={}, expect=1)
        self.assertIn("storage/gone", out)
        self.assertEqual(self.read("storage/ctl"), before, "nothing is written when the list and the site disagree")

    def test_a_page_that_has_only_one_of_its_two_addresses_is_still_marked(self):
        self.page("pages/proxy", tool_page(LINUX))
        (self.site / "pages" / "proxy" / "index.html").unlink()
        listing = self.listing([{"repo": TOOL_REPO, "tag": TOOL_TAG, "files": [], "pages": ["pages/proxy"]}])
        self.run_releases(listing, world={})
        self.assertIn(grey_box("Linux x86-64"), (self.site / "pages" / "proxy.html").read_text(encoding="utf-8"))

    def test_a_page_of_two_releases_is_marked_for_each(self):
        self.page("storage/ctl", tool_page_of(CTL, LINUX))
        listing = self.listing([
            {"repo": FILES_REPO, "tag": FILES_TAG, "files": [], "pages": ["storage/ctl"]},
            {"repo": TOOL_REPO, "tag": TOOL_TAG, "files": [], "pages": ["storage/ctl"]},
        ])
        self.run_releases(listing, world={f"{TOOL_REPO}@{TOOL_TAG}": ["AzPageProxy-linux-x86_64.tar.gz"]})
        html = self.read("storage/ctl")[0]
        self.assertIn(grey_box("Linux x86-64"), html, "the tile of the missing release")
        self.assertIn(LINUX, html, "the tile of the published one")

    def test_a_list_without_releases_does_nothing_and_a_list_without_the_key_is_an_error(self):
        self.page("storage/ctl", tool_page_of(CTL))
        before = self.read("storage/ctl")
        self.run_releases(self.listing([]), world={})
        self.assertFalse(self.log.exists(), "no release, no call")
        self.assertEqual(self.read("storage/ctl"), before)
        broken = self.dir / "broken.json"
        broken.write_text("{}", encoding="utf-8")
        out = self.run_releases(broken, world={}, expect=1)
        self.assertIn("::error::", out)

    def test_the_old_options_are_still_needed_without_releases(self):
        done = subprocess.run([sys.executable, str(SCRIPT), "--version", "0.2.0"], capture_output=True, text=True)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("--repo is required", done.stderr)
        done = subprocess.run([sys.executable, str(SCRIPT), "--releases", "x.json"], capture_output=True, text=True)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("--releases needs --site", done.stderr)


def tool_page_of(*tiles):
    return tool_page(*tiles, checksums=False)


# The pages of the apps (docgen::apps): a tile for each build, a grey box the build wrote for a system with no file, and the main
# button. The demos are files of the release of the version of the site, in the repository of the site (here: owner/azul, 0.2.0).
APP_URL = f"https://github.com/{REPO}/releases/download/{VERSION}"
APP_LINUX = tile("linux", "Linux x86-64", "AzMaps-linux.tar.gz", url=APP_URL)
APP_MAC = tile("macos", "macOS Apple Silicon", "AzMaps-macos.tar.gz", url=APP_URL)
APP_APK = tile("android", "Android arm64 APK", "AzMaps-android-arm64.apk", url=APP_URL)
APP_GREY = grey_box("Windows x86-64") + "\n"


def app_page(*tiles):
    return ('<p class="app-actions"><a class="btn btn-primary app-main" href="#downloads">Download</a></p>\n'
            '<h2 id="downloads">Downloads</h2>\n<div class="docs-card-grid">\n' + "".join(tiles) + "</div>\n"
            '<p class="app-links"><a href="/apps/maps/releases">Releases</a> <a href="/apps/maps/docs">Documentation</a></p>\n')


class AppPagesTest(ReleasesHarness):
    """The demos of the release of the version: the same list, the same call, the same boxes as the tools."""

    def apps(self):
        self.page("apps/maps", app_page(APP_LINUX, APP_MAC, APP_GREY, APP_APK))
        self.page("apps/maps/releases", app_page(APP_LINUX, APP_MAC, APP_GREY, APP_APK))
        self.page("apps/paint", app_page(tile("linux", "Linux x86-64", "AzPaint-linux.tar.gz", url=APP_URL)))
        return {"repo": REPO, "tag": VERSION, "files": [], "pages": ["apps/maps", "apps/maps/releases", "apps/paint"]}

    def test_no_release_greys_every_demo_and_keeps_the_grey_boxes_of_the_build_as_they_are(self):
        listing = self.listing([self.apps()])
        out = self.run_releases(listing, world={})
        for name in ("apps/maps", "apps/maps/releases"):
            for html in self.read(name):
                self.assertNotIn("releases/download", html, name)
                self.assertNotIn("data-os", html, name)
                self.assertEqual(html.count("docs-card-unavailable"), 4, "three tiles became grey boxes, the fourth was one already")
                self.assertEqual(html.count("Not yet available"), 4, name)
                self.assertIn(APP_GREY, html, "the grey box of the build is as the build wrote it")
                self.assertIn('<a class="btn btn-primary app-main" href="#downloads">Download</a>', html)
                self.assertIn('<a href="/apps/maps/releases">Releases</a>', html)
        self.assertIn(f"no assets in {REPO} {VERSION}", out)

    def test_some_assets_keep_their_tiles_and_the_rest_become_grey_boxes_in_the_same_places(self):
        listing = self.listing([self.apps()])
        self.run_releases(listing, world={f"{REPO}@{VERSION}": ["AzMaps-linux.tar.gz", "AzMaps-android-arm64.apk", "AzPaint-linux.tar.gz"]})
        html, twin = self.read("apps/maps")
        self.assertEqual(html, twin)
        self.assertIn(APP_LINUX + grey_box("macOS Apple Silicon") + "\n" + APP_GREY + APP_APK, html)
        self.assertEqual(html.count("Not yet available"), 2)
        self.assertEqual(self.read("apps/paint")[0], app_page(tile("linux", "Linux x86-64", "AzPaint-linux.tar.gz", url=APP_URL)))

    def test_a_grey_box_of_the_build_is_not_marked_twice(self):
        # a page whose only tile is published: nothing changes, and the grey box stays one box
        self.page("apps/maps", app_page(APP_LINUX, APP_GREY))
        listing = self.listing([{"repo": REPO, "tag": VERSION, "files": [], "pages": ["apps/maps"]}])
        before = self.read("apps/maps")
        self.run_releases(listing, world={f"{REPO}@{VERSION}": ["AzMaps-linux.tar.gz"]})
        self.assertEqual(self.read("apps/maps"), before)
        self.assertEqual(before[0].count("docs-card-unavailable"), 1)

    def test_a_bad_gateway_for_the_demos_stops_the_run_and_the_pages_of_the_tools_stay_as_they_were(self):
        listing = self.listing([self.apps(), self.tool_release()])
        before = {n: self.read(n) for n in ("apps/maps", "apps/paint", "pages/proxy")}
        out = self.run_releases(listing, world={f"{REPO}@{VERSION}": {"error": "HTTP 502: Bad Gateway"}}, expect=1)
        self.assertIn("::error::", out)
        self.assertIn(f"{REPO} {VERSION}", out)
        self.assertEqual({n: self.read(n) for n in before}, before)

    def tool_release(self):
        self.page("pages/proxy", tool_page(LINUX, ARM))
        return {"repo": TOOL_REPO, "tag": TOOL_TAG, "files": [], "pages": ["pages/proxy"]}

    def test_a_file_on_pages_is_looked_up_in_the_folder_of_its_release_not_in_the_root_of_the_site(self):
        small = f"<a href='/ui/release/{VERSION}/api.json'>api.json</a> <a href='/ui/release/{VERSION}/gone.json'>gone</a>"
        self.page("apps/maps", small)
        (self.site / "ui" / "release" / VERSION).mkdir(parents=True)
        (self.site / "ui" / "release" / VERSION / "api.json").write_text("{}")
        listing = self.listing([{"repo": REPO, "tag": VERSION, "files": [], "pages": ["apps/maps"]}])
        self.run_releases(listing, world={f"{REPO}@{VERSION}": ["x"]})
        html = self.read("apps/maps")[0]
        self.assertIn(f"<a href='/ui/release/{VERSION}/api.json'>api.json</a>", html)
        self.assertIn("gone &mdash; Not yet available", html)

    def test_the_demos_and_the_tools_are_asked_in_the_order_of_the_list_with_one_call_each(self):
        listing = self.listing([self.apps(), self.tool_release()])
        self.run_releases(listing, world={})
        self.assertEqual(self.log.read_text(encoding="utf-8").splitlines(), [
            f"release view {VERSION} --repo {REPO} --json assets -q .assets[].name",
            f"release view {TOOL_TAG} --repo {TOOL_REPO} --json assets -q .assets[].name",
        ])


if __name__ == "__main__":
    unittest.main(verbosity=2)
