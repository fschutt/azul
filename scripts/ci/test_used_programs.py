#!/usr/bin/env python3
"""Tests of used_programs.py with a small folder of its own."""
import contextlib
import io
import json
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import used_programs  # noqa: E402

LOCK = """
[[package]]
name = "wasmer"
version = "7.0.0"

[[package]]
name = "wasmtime-internal-core"
version = "41.0.0"

[[package]]
name = "serde"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"""


class UsedPrograms(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = pathlib.Path(folder.name)
        was = used_programs.ROOT
        self.addCleanup(lambda: setattr(used_programs, "ROOT", was))
        used_programs.ROOT = root
        self.write("Cargo.lock", LOCK)
        self.write("deny.toml", '[advisories]\nignore = ["RUSTSEC-2020-0001", { id = "RUSTSEC-2020-0002", reason = "not used" }]\n')
        self.write("libs/workspace-core/src/stalwart_plan.rs", 'const DEFAULT_STALWART: &str = "v0.15.0";\n')

    def write(self, name, text):
        path = used_programs.ROOT / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def list_with(self, **nodes):
        self.write("libs/azci-tools/tools.json", json.dumps({"tools": [{"name": "php", "version": "8.3.38"}], "node_headers": {}, **{name: {"version": version} for name, version in nodes.items()}}))
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(used_programs.main(), 0)
        return json.loads(out.getvalue())

    def test_each_version_of_node_that_a_job_can_take_is_in_the_list(self):
        got = self.list_with(node22="v22.24.0", node24="v24.1.0")
        self.assertEqual([one["version"] for one in got["programs"] if one["program"] == "Node"], ["22.24.0", "24.1.0"])
        self.assertEqual({one["program"]: one["version"] for one in got["programs"] if one["program"] != "Node"}, {"Stalwart": "0.15.0", "Wasmer": "7.0.0", "Cranelift (Wasmtime)": "41.0.0", "PHP": "8.3.38"})
        self.assertEqual((got["packages"], got["known"]), ([{"ecosystem": "crates.io", "name": "serde", "version": "1.0.0"}], ["RUSTSEC-2020-0001", "RUSTSEC-2020-0002"]))

    def test_a_list_of_tools_without_node_is_an_error(self):
        with self.assertRaises(SystemExit) as end:
            self.list_with()
        self.assertIn("no version of Node", str(end.exception))


if __name__ == "__main__":
    unittest.main()
