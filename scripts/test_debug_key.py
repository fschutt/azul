#!/usr/bin/env python3
"""Tests of scripts/debug_key.py, .sh and .mjs: the key of an app's debug server reaches the app and its server, and nobody else.

    python3 scripts/test_debug_key.py

The server here is a stand-in that writes down what it was sent; no app is started.
"""

import contextlib
import http.server
import importlib.util
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest
import unittest.mock

ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import debug_key  # noqa: E402

GIVEN = "0123456789abcdef" * 2
LIMIT = 30


class Handler(http.server.BaseHTTPRequestHandler):
    """Writes down the key, the cookie and the body of each request. `/away` sends the client to `server.away`."""

    def answer(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0)).decode()
        self.server.seen.append({"path": self.path, "key": self.headers.get(debug_key.HEADER), "body": body})
        if self.path == "/away":
            self.send_response(302)
            self.send_header("Location", self.server.away)
        else:
            self.send_response(200)
        self.send_header("Content-Length", "2")
        self.end_headers()
        self.wfile.write(b"{}")

    do_GET = do_POST = answer

    def log_message(self, *_):
        pass


@contextlib.contextmanager
def stand_in():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.seen, server.away = [], ""
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        yield server
    finally:
        server.shutdown()
        server.server_close()


def environment(**more):
    return {**{name: value for name, value in os.environ.items() if name != debug_key.VARIABLE}, **more}


class PythonTests(unittest.TestCase):
    def setUp(self):
        with_no_key = unittest.mock.patch.dict(os.environ, environment(), clear=True)
        with_no_key.start()
        self.addCleanup(with_no_key.stop)

    def test_the_app_and_the_request_have_the_same_key_for_the_whole_run(self):
        started = debug_key.env(8765)
        self.assertEqual(started["AZ_DEBUG"], "8765")
        self.assertRegex(started["AZ_DEBUG_KEY"], r"^[0-9a-f]{32}$")
        with stand_in() as server:
            debug_key.urlopen("http://127.0.0.1:%d/health" % server.server_port, timeout=LIMIT).close()
        self.assertEqual([one["key"] for one in server.seen], [started["AZ_DEBUG_KEY"]])
        self.assertEqual(debug_key.env(8766)["AZ_DEBUG_KEY"], started["AZ_DEBUG_KEY"])

    def test_a_script_that_was_given_a_key_uses_it(self):
        os.environ[debug_key.VARIABLE] = GIVEN
        self.assertEqual(debug_key.env(1)["AZ_DEBUG_KEY"], GIVEN)
        self.assertEqual(debug_key.simulator_env(1), {"SIMCTL_CHILD_AZ_DEBUG": "1", "SIMCTL_CHILD_AZ_DEBUG_KEY": GIVEN})

    def test_a_key_that_is_none_ends_the_script(self):
        for wrong in ("", "secret", GIVEN.upper(), GIVEN + "0", GIVEN + "\n"):
            os.environ[debug_key.VARIABLE] = wrong
            with self.assertRaises(SystemExit, msg=repr(wrong)):
                debug_key.env(1)

    def test_the_key_does_not_go_to_another_computer(self):
        for url in ("http://example.org/", "http://127.0.0.1.example.org/", "http://127.0.0.1@example.org/", "http://192.168.0.7:8765/"):
            with self.assertRaises(ValueError, msg=url):
                debug_key.urlopen(url, timeout=LIMIT)

    def test_a_proxy_of_the_environment_does_not_see_the_key(self):
        with stand_in() as proxy, stand_in() as server:
            with unittest.mock.patch.dict(os.environ, {"http_proxy": "http://127.0.0.1:%d" % proxy.server_port, "no_proxy": ""}):
                # Python reads the proxies when the opener is made, and that is while the module loads: a script that starts with a proxy in
                # its environment loads the module after the proxy is there, so this test does too.
                started_behind_the_proxy = importlib.util.module_from_spec(debug_key.__spec__)
                debug_key.__spec__.loader.exec_module(started_behind_the_proxy)
                started_behind_the_proxy.urlopen("http://127.0.0.1:%d/" % server.server_port, timeout=LIMIT).close()
        self.assertEqual((len(proxy.seen), len(server.seen)), (0, 1))

    def test_a_server_that_sends_the_script_away_does_not_send_the_key_away(self):
        with stand_in() as other, stand_in() as server:
            server.away = "http://127.0.0.1:%d/" % other.server_port
            debug_key.urlopen("http://127.0.0.1:%d/away" % server.server_port, timeout=LIMIT).close()
        self.assertEqual([one["key"] for one in other.seen], [None])

    def test_the_phone_gets_the_key_and_no_argument_of_adb_has_it(self):
        with tempfile.TemporaryDirectory() as folder:
            adb = pathlib.Path(folder) / "adb"
            adb.write_text("#!/bin/sh\necho \"$@\" > '%s/arguments'\ncat > '%s/input'\n" % (folder, folder))
            adb.chmod(0o700)
            debug_key.give_to_phone([str(adb), "-s", "emulator-5554"])
            self.assertEqual((adb.parent / "arguments").read_text(), "-s emulator-5554 shell\n")
            self.assertEqual((adb.parent / "input").read_text(), "setprop debug.az.debug_key %s\n" % debug_key.key())

    def test_a_phone_that_refuses_the_key_ends_the_run(self):
        with self.assertRaises(RuntimeError):
            debug_key.give_to_phone(["false"])


class ShellTests(unittest.TestCase):
    def bash(self, script, **more):
        return subprocess.run(["bash", "-c", '. "%s"\n%s' % (ROOT / "scripts/debug_key.sh", script)], env=environment(**more),
                              capture_output=True, text=True, timeout=LIMIT)

    def test_what_the_script_starts_has_the_key_that_curl_sends(self):
        with stand_in() as server:
            done = self.bash('python3 -c \'import os; print(os.environ["AZ_DEBUG_KEY"])\'\n'
                             'debug_curl -s -X POST "http://localhost:%d/" -d \'{"op":"get_state"}\' > /dev/null' % server.server_port)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertRegex(done.stdout, r"^[0-9a-f]{32}\n$")
        self.assertEqual(server.seen, [{"path": "/", "key": done.stdout.strip(), "body": '{"op":"get_state"}'}])

    def test_no_argument_of_curl_has_the_key(self):
        with tempfile.TemporaryDirectory() as folder:
            curl = pathlib.Path(folder) / "curl"
            curl.write_text("#!/bin/sh\necho \"$@\"\ncat > /dev/null\n")
            curl.chmod(0o700)
            done = self.bash("debug_curl -s http://127.0.0.1:1/", PATH=folder + os.pathsep + os.environ["PATH"], AZ_DEBUG_KEY=GIVEN)
        self.assertIn("http://127.0.0.1:1/", done.stdout)
        self.assertNotIn(GIVEN, done.stdout)

    def test_the_key_does_not_go_to_another_computer(self):
        with stand_in() as server:
            done = self.bash("debug_curl -s http://example.org:%d/" % server.server_port)
        self.assertEqual(done.returncode, 2)
        self.assertIn("does not go to", done.stderr)

    def test_a_key_that_is_none_ends_the_script(self):
        for wrong in ("", "secret", GIVEN.upper(), GIVEN + "0"):
            done = self.bash("echo went on", AZ_DEBUG_KEY=wrong)
            self.assertEqual((done.returncode, done.stdout), (2, ""), wrong)


@unittest.skipUnless(shutil.which("node"), "no node")
class NodeTests(unittest.TestCase):
    def node(self, script, **more):
        source = "import * as debugKey from %s;\n%s" % (json.dumps((ROOT / "scripts/debug_key.mjs").as_uri()), script)
        return subprocess.run(["node", "--input-type=module", "-e", source], env=environment(**more), capture_output=True, text=True, timeout=LIMIT)

    def test_the_app_and_the_request_have_the_same_key(self):
        with stand_in() as server:
            done = self.node("console.log(debugKey.env(1).AZ_DEBUG_KEY); await debugKey.ask(%d, '/', { method: 'POST', body: 'x' });" % server.server_port)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertRegex(done.stdout, r"^[0-9a-f]{32}\n$")
        self.assertEqual(server.seen, [{"path": "/", "key": done.stdout.strip(), "body": "x"}])

    def test_a_server_that_sends_the_script_away_does_not_send_the_key_away(self):
        with stand_in() as other, stand_in() as server:
            server.away = "http://127.0.0.1:%d/" % other.server_port
            done = self.node("await debugKey.ask(%d, '/away');" % server.server_port)
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual(other.seen, [])

    def test_a_key_that_is_none_ends_the_script(self):
        for wrong in ("", "secret", GIVEN.upper()):
            self.assertNotEqual(self.node("debugKey.env(1);", AZ_DEBUG_KEY=wrong).returncode, 0, wrong)


class EveryScriptTests(unittest.TestCase):
    """A script that names the port itself starts an app whose key it does not have: every start goes through the three helpers."""

    # NAME: why it sets the port without a key
    WITHOUT = {
        "scripts/debug_key.py": "the helper",
        "scripts/debug_key.mjs": "the helper",
        "scripts/test_debug_key.py": "this test",
        "scripts/ci/azbuilder_proof.py": "the port is taken on purpose: no server starts",
    }
    PYTHON = re.compile(r"""["'](?:SIMCTL_CHILD_)?AZ_DEBUG["']\s*(?:\]\s*=|:)|\bAZ_DEBUG=str\(""")
    NODE = re.compile(r"\bAZ_DEBUG\s*:")
    SHELL = re.compile(r"^\s*(?:env\s+)?(?:\w+=\S+\s+)*(?:SIMCTL_CHILD_)?AZ_DEBUG=", re.MULTILINE)
    PHONE = re.compile(r"setprop debug\.az\.env .*AZ_DEBUG=")

    def test_no_script_starts_a_debug_server_past_the_helper(self):
        listed = subprocess.run(["git", "-C", str(ROOT), "ls-files", "-z", "--", "scripts", "apps", "tests"], capture_output=True, text=True, check=True,
                                timeout=LIMIT).stdout.split("\0")
        past = []
        for name in listed:
            path = ROOT / name
            if name in self.WITHOUT or path.suffix not in (".py", ".mjs", ".js", ".sh") or not path.is_file():
                continue
            text = path.read_text(encoding="utf-8", errors="replace")
            if path.suffix == ".py":
                bad = self.PYTHON.search(text) or (self.PHONE.search(text) and not re.search(r"open_debug_port|give_to_phone", text))
            elif path.suffix == ".sh":
                bad = (self.SHELL.search(text) or self.PHONE.search(text)) and "debug_key.sh" not in text
            else:
                bad = self.NODE.search(text)
            if bad:
                past.append(name)
        self.assertEqual(past, [], "take the port and the key from scripts/debug_key.py, .mjs or .sh")


if __name__ == "__main__":
    unittest.main()
