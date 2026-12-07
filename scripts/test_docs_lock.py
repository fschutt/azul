#!/usr/bin/env python3
"""Tests of scripts/docs_lock.py: the hash, the text fingerprint of a template, the local check and the CI check against the secret.
Standard library only.

    python3 scripts/test_docs_lock.py
"""
import contextlib
import io
import json
import pathlib
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import docs_lock as lock  # noqa: E402

PAGE = """<!DOCTYPE html>
<html><head><title>Azul</title>
<style>.a { color: red; }</style>
<script>var x = "not a word of the page";</script></head>
<body class="ui-landing"><main><h1 id="h">The native GUI toolkit.</h1>
<p class="tagline">Six   platforms,
 seventeen languages.</p>
<img src="/a.png" alt="A window with a palette" loading="lazy">
<a href="/ui/guide" title="Read the guide">Get started</a></main></body></html>
"""


class Tree(unittest.TestCase):
    """A small tree with the shape of the repository."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = pathlib.Path(self.tmp.name)
        self.write("doc/guide/en/a.md", "# A\n\nThe owner wrote this.\n")
        self.write("doc/guide/en/sub/b.md", "# B\n\nAnd this.\n")
        self.write("doc/blog/2025-12-13-hello.md", "A post.\n")
        self.write("doc/templates/release-demos.toml", '[column]\nlinux = "Linux"\n')
        self.write("doc/templates/index.template.html", PAGE)
        self.write("doc/templates/release-page.template.html", "<h1>v$$version$$</h1><p>Released $$date$$</p>")
        self.write("api.json", json.dumps({"0.2.0": {"notes": ["First line.", "Second line."], "api": {}}}))
        (self.root / "doc/DOCS_LOCK.toml").write_text(lock.manifest_text(lock.locked_items(self.root)), encoding="utf-8")

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def refresh(self):
        (self.root / "doc/DOCS_LOCK.toml").write_text(lock.manifest_text(lock.locked_items(self.root)), encoding="utf-8")

    def run_check(self):
        err = io.StringIO()
        out = io.StringIO()
        with contextlib.redirect_stderr(err), contextlib.redirect_stdout(out):
            code = lock.cmd_check(self.root)
        return code, out.getvalue(), err.getvalue()

    def run_ci(self, secret, strict=False):
        err = io.StringIO()
        out = io.StringIO()
        env = {} if secret is None else {"DOCS_LOCK_HASH": secret}
        if strict:
            env["DOCS_LOCK_STRICT"] = "1"
        with contextlib.redirect_stderr(err), contextlib.redirect_stdout(out):
            code = lock.cmd_ci(self.root, env)
        return code, out.getvalue(), err.getvalue()


class HashTest(Tree):
    def test_the_hash_is_stable(self):
        a = lock.combined_hash(lock.locked_items(self.root))
        b = lock.combined_hash(lock.locked_items(self.root))
        self.assertEqual(a, b)
        self.assertRegex(a, r"^[0-9a-f]{64}$")

    def test_every_kind_of_locked_text_is_an_item(self):
        items = lock.locked_items(self.root)
        self.assertEqual(
            sorted(items),
            ["api.json#notes/0.2.0", "doc/blog/2025-12-13-hello.md", "doc/guide/en/a.md", "doc/guide/en/sub/b.md",
             "doc/templates/index.template.html", "doc/templates/release-demos.toml", "doc/templates/release-page.template.html"])

    def test_the_hash_does_not_depend_on_the_order_of_the_file_system(self):
        items = lock.locked_items(self.root)
        shuffled = dict(reversed(list(items.items())))
        self.assertEqual(lock.combined_hash(items), lock.combined_hash(shuffled))
        # a second tree with the same files written in another order has the same hash
        other = tempfile.TemporaryDirectory()
        self.addCleanup(other.cleanup)
        root2 = pathlib.Path(other.name)
        for rel in reversed(sorted(p.relative_to(self.root).as_posix() for p in self.root.rglob("*") if p.is_file())):
            dst = root2 / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            dst.write_bytes((self.root / rel).read_bytes())
        self.assertEqual(lock.combined_hash(lock.locked_items(root2)), lock.combined_hash(items))

    def test_a_markdown_file_is_hashed_by_its_bytes_so_a_rewrap_changes_it(self):
        before = lock.combined_hash(lock.locked_items(self.root))
        self.write("doc/guide/en/a.md", "# A\n\nThe owner wrote\nthis.\n")
        self.assertNotEqual(lock.combined_hash(lock.locked_items(self.root)), before)

    def test_a_word_of_the_release_notes_changes_the_hash(self):
        before = lock.combined_hash(lock.locked_items(self.root))
        self.write("api.json", json.dumps({"0.2.0": {"notes": ["First line.", "Second line!"], "api": {}}}))
        self.assertNotEqual(lock.combined_hash(lock.locked_items(self.root)), before)

    def test_the_rest_of_api_json_does_not_change_the_hash(self):
        before = lock.combined_hash(lock.locked_items(self.root))
        self.write("api.json", json.dumps({"0.2.0": {"notes": ["First line.", "Second line."], "api": {"x": 1}}}))
        self.assertEqual(lock.combined_hash(lock.locked_items(self.root)), before)


class FingerprintTest(unittest.TestCase):
    def test_the_fingerprint_is_the_words_in_document_order(self):
        words = lock.text_fingerprint(PAGE).split("\n")
        self.assertEqual(
            words,
            ["Azul", "The native GUI toolkit.", "Six platforms, seventeen languages.", "[alt] A window with a palette",
             "[title] Read the guide", "Get started"],
        )

    def test_script_and_style_are_not_words(self):
        fp = lock.text_fingerprint(PAGE)
        self.assertNotIn("not a word of the page", fp)
        self.assertNotIn("color", fp)

    def test_whitespace_is_normalized(self):
        a = lock.text_fingerprint("<p>one   two\n three</p>")
        b = lock.text_fingerprint("<p>one two three</p>")
        self.assertEqual(a, b)

    def test_a_css_or_structure_change_leaves_the_fingerprint_alone(self):
        changed = (PAGE.replace('class="tagline"', 'class="lede wide" data-x="1"')
                   .replace("<main>", "<main><div class='wrap'><section>").replace("</main>", "</section></div></main>")
                   .replace(".a { color: red; }", ".b { color: blue; margin: 0; }")
                   .replace('var x = "not a word of the page";', 'var y = 2;')
                   .replace('src="/a.png"', 'src="/b.webp" width="1" height="2"'))
        self.assertEqual(lock.text_fingerprint(changed), lock.text_fingerprint(PAGE))

    def test_a_word_change_changes_it(self):
        self.assertNotEqual(lock.text_fingerprint(PAGE.replace("native", "fast")), lock.text_fingerprint(PAGE))
        self.assertNotEqual(lock.text_fingerprint(PAGE.replace("Get started", "Get going")), lock.text_fingerprint(PAGE))

    def test_a_new_sentence_changes_it(self):
        self.assertNotEqual(lock.text_fingerprint(PAGE.replace("</main>", "<p>A new sentence.</p></main>")), lock.text_fingerprint(PAGE))

    def test_the_text_of_an_alt_or_a_title_is_a_word(self):
        self.assertNotEqual(lock.text_fingerprint(PAGE.replace("A window with a palette", "A fine window")), lock.text_fingerprint(PAGE))
        self.assertNotEqual(lock.text_fingerprint(PAGE.replace("Read the guide", "Read it")), lock.text_fingerprint(PAGE))

    def test_the_places_of_a_template_are_words_so_a_moved_place_is_seen(self):
        a = lock.text_fingerprint("<p>$$a$$</p><p>$$b$$</p>")
        b = lock.text_fingerprint("<p>$$b$$</p><p>$$a$$</p>")
        self.assertNotEqual(a, b)

    def test_the_real_templates_have_a_fingerprint(self):
        # the /ui page is always there; the release page template joins it with the release page restore
        self.assertTrue((lock.ROOT / "doc/templates/index.template.html").is_file())
        for name in lock.TEXT_FINGERPRINT_FILES:
            path = lock.ROOT / name
            if not path.is_file():
                continue
            fp = lock.text_fingerprint(path.read_text(encoding="utf-8"))
            self.assertGreater(len(fp.split("\n")), 10, name)
            self.assertNotIn("<", fp, name)


class CheckTest(Tree):
    def test_an_unchanged_tree_passes(self):
        code, out, err = self.run_check()
        self.assertEqual(code, 0, err)
        self.assertIn("docs lock: ok (7 locked items)", out)

    def test_a_changed_locked_file_fails_with_the_rule_and_its_name(self):
        self.write("doc/guide/en/a.md", "# A\n\nThe owner wrote this.\n\nA helpful summary.\n")
        code, out, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("the owner's wording changed", err)
        self.assertIn("Unless the owner says explicitly to copywrite them", err)
        self.assertIn("Never edit docs_lock.py", err)
        self.assertIn("changed: doc/guide/en/a.md", err)
        self.assertNotIn("changed: doc/guide/en/sub/b.md", err)

    def test_a_changed_template_word_fails_but_a_changed_class_passes(self):
        self.write("doc/templates/index.template.html", PAGE.replace('class="tagline"', 'class="other"'))
        self.assertEqual(self.run_check()[0], 0)
        self.write("doc/templates/index.template.html", PAGE.replace("native", "fast"))
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("changed: doc/templates/index.template.html", err)

    def test_a_new_file_inside_a_locked_glob_fails_until_it_is_approved(self):
        self.write("doc/guide/en/new-page.md", "# New\n\nAn agent wrote this page.\n")
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("new locked file (not in the manifest): doc/guide/en/new-page.md", err)
        self.refresh()                       # the owner's step 2
        self.assertEqual(self.run_check()[0], 0)

    def test_a_deleted_locked_file_fails(self):
        (self.root / "doc/guide/en/sub/b.md").unlink()
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("gone: doc/guide/en/sub/b.md", err)

    def test_a_changed_release_note_fails(self):
        self.write("api.json", json.dumps({"0.2.0": {"notes": ["A new, nicer first line."], "api": {}}}))
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("changed: api.json#notes/0.2.0", err)

    def test_a_missing_manifest_fails(self):
        (self.root / "doc/DOCS_LOCK.toml").unlink()
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("doc/DOCS_LOCK.toml is missing", err)

    def test_an_approved_change_passes(self):
        self.write("doc/guide/en/a.md", "# A\n\nThe owner changed this.\n")
        self.assertEqual(self.run_check()[0], 1)
        self.refresh()
        self.assertEqual(self.run_check()[0], 0)


class CiTest(Tree):
    def secret(self):
        return lock.combined_hash(lock.locked_items(self.root))

    def test_the_matching_secret_passes_and_prints_no_hash(self):
        secret = self.secret()
        code, out, err = self.run_ci(secret)
        self.assertEqual(code, 0, err)
        self.assertIn("docs lock: match", out)
        self.assertNotIn(secret, out + err)

    def test_the_secret_may_carry_a_newline(self):
        self.assertEqual(self.run_ci(self.secret() + "\n")[0], 0)

    def test_a_missing_secret_says_what_the_owner_runs_when_the_run_is_strict(self):
        for secret in (None, "", "   \n"):
            code, _, err = self.run_ci(secret, strict=True)
            self.assertEqual(code, 1)
            self.assertIn("DOCS_LOCK_HASH is not set", err)
            self.assertIn("python3 scripts/docs_lock.py hash | gh secret set DOCS_LOCK_HASH", err)

    def test_a_missing_secret_is_skipped_in_an_ordinary_run(self):
        for secret in (None, "", "   \n"):
            code, out, err = self.run_ci(secret)
            self.assertEqual(code, 0, err)
            self.assertIn("secret not set: skipped; website and deploy runs require it", out)
            self.assertEqual(err, "")

    def test_a_secret_that_is_set_and_does_not_match_fails_in_every_mode(self):
        self.write("doc/guide/en/a.md", "# A\n\nThe owner wrote this, and then an agent added more.\n")
        for strict in (False, True):
            code, _, err = self.run_ci("0" * 64, strict=strict)
            self.assertEqual(code, 1, strict)
            self.assertIn("mismatch", err)

    def test_a_changed_file_is_a_mismatch_and_is_named_and_no_hash_is_printed(self):
        secret = self.secret()
        self.write("doc/guide/en/a.md", "# A\n\nThe owner wrote this, and then an agent added more.\n")
        code, out, err = self.run_ci(secret)
        self.assertEqual(code, 1)
        self.assertIn("docs lock: mismatch", err)
        self.assertIn("changed: doc/guide/en/a.md", err)
        self.assertNotIn(secret, out + err)
        self.assertNotIn(lock.combined_hash(lock.locked_items(self.root)), out + err)

    def test_an_agent_that_also_edits_the_manifest_still_fails(self):
        secret = self.secret()
        self.write("doc/guide/en/a.md", "# A\n\nRewritten by a helpful agent.\n")
        self.refresh()                       # the agent refreshes the manifest to make the local check pass
        self.assertEqual(self.run_check()[0], 0)
        code, _, err = self.run_ci(secret)   # the secret is the owner's
        self.assertEqual(code, 1)
        self.assertIn("docs lock: mismatch", err)
        self.assertIn("Only the owner's secret decides", err)

    def test_a_secret_of_the_new_state_passes_after_the_owner_sets_it(self):
        self.write("doc/guide/en/a.md", "# A\n\nThe owner edited this.\n")
        self.refresh()
        self.assertEqual(self.run_ci(self.secret())[0], 0)


class CommandLineTest(unittest.TestCase):
    def run_cli(self, *args):
        return subprocess.run([sys.executable, str(HERE / "docs_lock.py"), *args], capture_output=True, text=True)

    def test_hash_prints_one_line_and_nothing_else(self):
        done = self.run_cli("hash")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertRegex(done.stdout, r"^[0-9a-f]{64}\n$")

    def test_an_unknown_command_prints_the_usage(self):
        done = self.run_cli("approve")
        self.assertEqual(done.returncode, 2)
        self.assertIn("THE RULE", done.stderr)

    def test_the_real_tree_passes_its_own_manifest(self):
        done = self.run_cli("check")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_the_real_tree_in_ci_without_the_secret_fails_with_the_command_when_strict(self):
        import os
        env = {k: v for k, v in os.environ.items() if k != "DOCS_LOCK_HASH"}
        env["DOCS_LOCK_STRICT"] = "1"
        done = subprocess.run([sys.executable, str(HERE / "docs_lock.py"), "ci"], capture_output=True, text=True, env=env)
        self.assertEqual(done.returncode, 1)
        self.assertIn("gh secret set DOCS_LOCK_HASH", done.stderr)

    def test_the_real_tree_in_an_ordinary_ci_run_without_the_secret_passes(self):
        import os
        env = {k: v for k, v in os.environ.items() if k not in ("DOCS_LOCK_HASH", "DOCS_LOCK_STRICT")}
        done = subprocess.run([sys.executable, str(HERE / "docs_lock.py"), "ci"], capture_output=True, text=True, env=env)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("skipped", done.stdout)


if __name__ == "__main__":
    unittest.main(verbosity=2)
