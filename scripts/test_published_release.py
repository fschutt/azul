#!/usr/bin/env python3
"""python3 scripts/test_published_release.py"""
import http.server, json, os, pathlib, subprocess, sys, tempfile, threading, unittest

SCRIPT = pathlib.Path(__file__).resolve().parent / "ci" / "published_release.py"


class Site(http.server.BaseHTTPRequestHandler):
    def do_HEAD(self):
        self.send_response(200 if self.path == "/ui/release/0.2.0/api.json" else 404)
        self.end_headers()

    def log_message(self, *_):
        pass


class Release(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site)
        threading.Thread(target=cls.server.serve_forever, daemon=True).start()

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.server.server_close()

    def ask(self, repository, *options):
        with tempfile.TemporaryDirectory() as folder:
            api = os.path.join(folder, "api.json")
            with open(api, "w", encoding="utf-8") as f:
                json.dump({repository: {}}, f)
            done = subprocess.run([sys.executable, str(SCRIPT), "--base", f"http://127.0.0.1:{self.server.server_port}", "--api", api, *options],
                                  capture_output=True, text=True)
            return done.returncode, done.stdout.strip(), done.stderr

    def test_the_published_release_is_checked_also_when_the_repository_is_ahead(self):
        code, version, said = self.ask("0.3.0", "--latest", "0.2.0")
        self.assertEqual((code, version), (0, "0.2.0"), said)
        self.assertIn("the repository is at azul 0.3.0, the checks run against the release 0.2.0", said)

    def test_the_same_version_needs_no_remark(self):
        code, version, said = self.ask("0.2.0", "--latest", "0.2.0")
        self.assertEqual((code, version), (0, "0.2.0"), said)
        self.assertNotIn("the repository is at", said)

    def test_a_version_that_is_not_out_ends_with_one_sentence(self):
        code, version, said = self.ask("0.3.0", "--latest", "0.2.0", "--version", "0.3.0")
        self.assertEqual((code, version), (1, ""), said)
        self.assertEqual(said.count("::error::"), 1)
        self.assertIn("azul 0.3.0 is not on the site", said)

    def test_without_a_release_there_is_nothing_to_check(self):
        self.assertEqual(self.ask("0.3.0")[:2], (1, ""))


if __name__ == "__main__":
    unittest.main()
