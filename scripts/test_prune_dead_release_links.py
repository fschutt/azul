#!/usr/bin/env python3
"""Tests of scripts/prune_dead_release_links.py: which release links are dead and what replaces them. A dead link
of the page becomes a span that says "not available"; a dead link of a column of the Demos section is dropped,
and so is a column left without a link. Standard library only.

    python3 scripts/test_prune_dead_release_links.py
"""
import pathlib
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


if __name__ == "__main__":
    unittest.main(verbosity=2)
