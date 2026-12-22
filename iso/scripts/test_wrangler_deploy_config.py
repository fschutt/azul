#!/usr/bin/env python3
"""Tests of wrangler_deploy_config.py: [build] goes, nothing else does, on a planted file and on the two
Workers' real wrangler.toml.

    python3 -m unittest scripts/test_wrangler_deploy_config.py        (from iso/; Python 3.11)
"""
import os
import sys
import tomllib
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import wrangler_deploy_config as w  # noqa: E402

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")

PLANTED = """\
name = "x"
main = "build/worker/shim.mjs"

[observability]
enabled = false

[build]
# worker-build pinned to the `worker` crate of Cargo.lock
command = "cargo install -q worker-build --version 0.8.7 --locked && worker-build --release"

[vars]
A = "1"

[[ratelimits]]
name = "R"

[env.trial]
name = "x-trial"
"""


class Strip(unittest.TestCase):
    def test_build_goes_and_everything_else_stays(self):
        out = w.strip_build(PLANTED)
        self.assertNotIn("[build]", out)
        self.assertNotIn("worker-build", out)
        self.assertNotIn("worker-build pinned", out)
        got = tomllib.loads(out)
        want = tomllib.loads(PLANTED)
        want.pop("build")
        self.assertEqual(got, want)
        self.assertIn("[vars]", out)
        self.assertIn("[[ratelimits]]", out)
        self.assertIn("[env.trial]", out)

    def test_a_file_without_build_is_unchanged(self):
        text = PLANTED.replace(PLANTED[PLANTED.index("[build]"):PLANTED.index("[vars]")], "")
        self.assertEqual(w.strip_build(text), text)

    def test_a_build_table_at_the_end_goes_too(self):
        text = 'name = "x"\n\n[build]\ncommand = "x"\n'
        self.assertEqual(w.strip_build(text), 'name = "x"\n\n')

    def test_the_real_workers_lose_only_their_build_command(self):
        for worker in ("token", "watcher"):
            path = os.path.join(ROOT, "azworker", worker, "wrangler.toml")
            text = open(path, encoding="utf-8").read()
            self.assertIn("[build]", text, worker)
            out = w.strip_build(text)
            self.assertNotIn("[build]", out, worker)
            self.assertNotIn("worker-build", out.replace("worker-build pinned", ""), worker)
            real = tomllib.loads(text)
            real.pop("build")
            self.assertEqual(tomllib.loads(out), real, worker)
            for key in ("name", "main", "compatibility_date"):
                self.assertIn(key, tomllib.loads(out), worker)


if __name__ == "__main__":
    unittest.main()
