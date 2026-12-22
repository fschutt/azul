#!/usr/bin/env python3
"""Tests of scripts/check_site_links.py. No request leaves the machine."""

import contextlib
import io
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import check_site_links as links  # noqa: E402

HOSTS = links.Hosts({
    "own": {"domains": ["azlin.io"], "up": ["ci.azlin.io"], "examples": ["https://drive.azlin.io/l/abc"]},
    "outside": {"examples": ["example.com", "github.com/me/"], "not_asked": ["paypal.me"]},
    "files": {"from_other_jobs": ["/ui/apt", "/ui/release/"]},
})


def page(body, head=""):
    return f"<!DOCTYPE html><html><head>{head}</head><body>{body}</body></html>"


class Links(unittest.TestCase):
    def check(self, files, pages_only=False):
        with tempfile.TemporaryDirectory() as folder:
            root = pathlib.Path(folder)
            for name, text in {"index.html": page(""), **files}.items():
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                (root / name).write_text(text, encoding="utf-8")
            dead, outside = links.check(links.Site(root, "https://azul.rs"), HOSTS, pages_only)
            return {address.removeprefix("https://azul.rs"): reason for address, reason in dead}, sorted(outside)

    def test_a_page_answers_at_its_address_without_html_and_as_a_folder(self):
        files = {"a.html": page(""), "b/index.html": page(""), "c/d.html": page("")}
        body = '<a href="/a">1</a><a href="/a.html">2</a><a href="/b">3</a><a href="/b/">4</a><a href="c/d">5</a><a href="/">6</a><a href="/a?x=1">7</a>'
        self.assertEqual(self.check({**files, "x.html": page(body)})[0], {})
        dead, _ = self.check({**files, "x.html": page('<a href="/a/">1</a><a href="/nowhere">2</a><a href="/c">3</a>')})
        self.assertEqual(set(dead), {"/a/", "/nowhere", "/c"})

    def test_an_anchor_has_to_be_on_the_page_the_reader_arrives_at(self):
        files = {
            "a.html": page('<h2 id="one">1</h2><a name="two">2</a><p name="three">3</p>'),
            "old.html": page("", '<meta http-equiv="refresh" content="0; url=/a">'),
        }
        good = '<a href="/a#one">1</a><a href="/a#two">2</a><a href="/old#one">3</a><a href="#here">4</a><p id="here"></p><a href="#top">5</a><a href="#">6</a>'
        self.assertEqual(self.check({**files, "x.html": page(good)})[0], {})
        dead, _ = self.check({**files, "x.html": page('<a href="/a#three">1</a><a href="/old#four">2</a><a href="#gone">3</a>')})
        self.assertEqual(set(dead), {"/a#three", "/old#four", "/x.html#gone"})

    def test_pictures_styles_and_the_tags_of_the_head_count(self):
        head = '<link rel="stylesheet" href="/a.css"><meta property="og:image" content="https://azul.rs/card.png"><link rel="canonical" href="https://azul.rs/x">'
        body = '<img src="/p.png" srcset="/p.png 1x, /p2.png 2x"><video poster="/v.jpg"></video><div style="background: url(\'/bg.webp\')"></div><style>i{background:url(/i.svg)}</style>'
        dead, _ = self.check({"x.html": page(body, head), "a.css": "b{background:url(data:image/png;base64,AAAA)} c{background:url('fonts/f.woff2')}"})
        self.assertEqual(set(dead), {"/card.png", "/p.png", "/p2.png", "/v.jpg", "/bg.webp", "/i.svg", "/fonts/f.woff2"})

    def test_a_link_with_a_page_in_another_language_needs_that_page(self):
        body = '<a href="/legal/imprint" data-lang-href="de">Imprint</a>'
        files = {"legal/imprint.html": page("")}
        self.assertEqual(set(self.check({**files, "x.html": page(body)})[0]), {"/de/legal/imprint"})
        self.assertEqual(self.check({**files, "de/legal/imprint.html": page(""), "x.html": page(body)})[0], {})

    def test_a_host_of_ours_that_is_not_listed_is_dead_and_an_example_is_not(self):
        body = '<a href="https://mail.azlin.io">1</a><a href="https://ci.azlin.io/install.sh">2</a><code>azproxy follow https://drive.azlin.io/l/abc#pk=9f...</code><a href="https://notazlin.io/">3</a>'
        dead, outside = self.check({"x.html": page(body)})
        self.assertEqual(set(dead), {"https://mail.azlin.io"})
        self.assertEqual(outside, ["https://ci.azlin.io/install.sh", "https://notazlin.io/"])

    def test_an_address_in_a_command_is_held_against_the_files(self):
        body = "<pre>curl https://azul.rs/ui/a.sh | sh\npip --index-url https://azul.rs/ui/pkg/\nServer = https://azul.rs/ui/pkg/$arch</pre><code>curl https://azul.rs/ui/gone.sh</code><script>var a='https://azul.rs/no'</script>"
        dead, _ = self.check({"x.html": page(body), "ui/a.sh": "", "ui/pkg/x86/file": ""})
        self.assertEqual(set(dead), {"/ui/gone.sh"})

    def test_the_files_of_other_jobs_are_left_out_only_when_the_pages_are_alone(self):
        body = '<a href="/ui/release/0.2.0/lib.so">1</a><code>https://azul.rs/ui/apt</code><a href="/ui/release">2</a>'
        self.assertEqual(set(self.check({"x.html": page(body)})[0]), {"/ui/release/0.2.0/lib.so", "/ui/apt", "/ui/release"})
        self.assertEqual(set(self.check({"x.html": page(body)}, pages_only=True)[0]), {"/ui/release"})

    def test_the_sitemap_the_search_and_the_feed_name_pages_that_exist(self):
        files = {
            "sitemap.xml": '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><url><loc>https://azul.rs/gone</loc></url></urlset>',
            "site.search.json": '{"v":"1","e":[{"n":"x","p":"css","a":"/lost"},{"n":"z","a":"struct.Z"},{"n":"y","url":"/away"}]}',
            "blog/feed.xml": '<feed xmlns="http://www.w3.org/2005/Atom"><link href="https://azul.rs/blog/no"/></feed>',
        }
        self.assertEqual(set(self.check(files)[0]), {"/gone", "/lost", "/away", "/blog/no"})

    def test_an_address_that_is_none_is_named_with_its_page_and_ends_nothing(self):
        body = '<code>http://[::1]:8080/</code><a href="http://[::1">1</a><a href="htps://azul.rs/">2</a><p>„https://azul.rs/“ and https://azul.rs/…</p><a href="https://AZUL.rs:443/gone">3</a>'
        dead, _ = self.check({"x.html": page(body)})
        self.assertEqual(set(dead), {"http://[::1", "htps://azul.rs/", "https://AZUL.rs:443/gone"})

    def test_a_form_an_object_and_a_drawing_have_links_too(self):
        body = '<button formaction="/a">1</button><object data="/b.svg"></object><svg><use xlink:href="/c.svg#d"/></svg>'
        self.assertEqual(set(self.check({"x.html": page(body)})[0]), {"/a", "/b.svg", "/c.svg#d"})

    def test_the_file_of_the_hosts_is_read_without_a_library(self):
        with tempfile.TemporaryDirectory() as folder:
            file = pathlib.Path(folder) / "hosts.toml"
            file.write_text('# a\n[own]\nup = [\n  "a.b",\n  # c\n  "c=d",\n]\none = ["x"]\n\n[offers]\npaid = false\n', encoding="utf-8")
            self.assertEqual(links.load_config(file), {"own": {"up": ["a.b", "c=d"], "one": ["x"]}, "offers": {"paid": False}})
            file.write_text('[own]\nup = [\n  "a",\n', encoding="utf-8")
            self.assertRaises(ValueError, links.load_config, file)

    def test_what_a_program_never_asks(self):
        def asked(address):
            parts = links.urllib.parse.urlsplit(address)
            return HOSTS.is_asked(address, parts.hostname, parts.path)

        self.assertFalse(asked("https://paypal.me/somebody"))
        self.assertFalse(asked("https://github.com/fschutt/azul/releases/download/0.2.0/x"))
        self.assertTrue(asked("https://github.com/fschutt/azul"))
        _, outside = self.check({"x.html": page('<a href="https://github.com/me/repo">1</a><a href="mailto:a@example.com">2</a><a href="http://HOST/x">3</a><a href="http://localhost:8000">4</a>')})
        self.assertEqual(outside, [])

    def test_the_file_of_the_site_can_be_read_and_the_exit_code_is_red_for_a_dead_link(self):
        links.Hosts(links.load_config())
        with tempfile.TemporaryDirectory() as folder, contextlib.redirect_stdout(io.StringIO()) as out, contextlib.redirect_stderr(io.StringIO()):
            root = pathlib.Path(folder)
            self.assertEqual(links.main([folder]), 2)
            (root / "index.html").write_text(page('<a href="/x">x</a>'), encoding="utf-8")
            self.assertEqual(links.main([folder]), 1)
            (root / "x.html").write_text(page('<a href="https://example.com/">x</a>'), encoding="utf-8")
            self.assertEqual(links.main([folder, "--outside", str(root / "list.txt")]), 0)
        self.assertIn("dead: https://azul.rs/x: no such file", out.getvalue())


if __name__ == "__main__":
    unittest.main()
