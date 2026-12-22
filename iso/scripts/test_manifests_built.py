#!/usr/bin/env python3
"""Tests of manifests_built.py on small repositories made in a temporary directory: a manifest nothing builds
is found, a workspace member built by `--workspace` or `-p` is not, a crate outside the workspace needs
`--manifest-path`/`working-directory:`, `--locked` and its lock.

    python3 -m unittest scripts/test_manifests_built.py        (from iso/; needs PyYAML and Python 3.11)
"""
import os
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import workflow_lint as wl  # noqa: E402
import manifests_built as mb  # noqa: E402

try:
    import tomllib  # noqa: F401
    HAVE = wl._yaml() is not None
except ImportError:
    HAVE = False

WORKFLOW = """\
name: t
on: {workflow_dispatch: {}}
permissions: {contents: read}
jobs:
  check:
    runs-on: ubuntu-24.04
    defaults:
      run: {working-directory: iso}
    steps:
%s
"""


def repo(files: dict, steps: str):
    d = tempfile.TemporaryDirectory()
    root = Path(d.name)
    for rel, text in files.items():
        p = root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(textwrap.dedent(text))
    wfd = root / ".github/workflows"
    wfd.mkdir(parents=True)
    (wfd / "t.yml").write_text(WORKFLOW % textwrap.indent(textwrap.dedent(steps), "      "))
    return d, root


WS = {
    "iso/Cargo.toml": '[workspace]\nmembers = ["crates/*"]\nexclude = ["fuzz"]\n',
    "iso/crates/a/Cargo.toml": '[package]\nname = "a"\n',
    "iso/crates/b/Cargo.toml": '[package]\nname = "b"\n',
}
FUZZ = {"iso/fuzz/Cargo.toml": '[package]\nname = "fz"\n', "iso/fuzz/Cargo.lock": ""}


@unittest.skipUnless(HAVE or os.environ.get("AZ_REQUIRE") == "1", "PyYAML or tomllib is missing (AZ_REQUIRE=1 makes this a failure)")
class Built(unittest.TestCase):
    def run_check(self, files, steps, ignored=None):
        d, root = repo(files, steps)
        with d:
            return mb.check(root, ignored if ignored is not None else {})

    def test_the_tools_are_there_when_required(self):
        self.assertTrue(HAVE, "AZ_REQUIRE=1 and PyYAML or tomllib is missing")

    def test_a_workspace_built_with_workspace_covers_its_members(self):
        findings, _ = self.run_check(WS, "- run: cargo clippy --workspace -- -D warnings\n")
        self.assertEqual(findings, [])

    def test_a_member_nobody_names_is_found(self):
        findings, _ = self.run_check(WS, "- run: cargo test -p a\n")
        self.assertEqual(len(findings), 1)
        self.assertIn("iso/crates/b/Cargo.toml", findings[0])

    def test_the_fuzz_crate_needs_its_own_line_with_locked_and_a_lock(self):
        files = {**WS, **FUZZ}
        findings, _ = self.run_check(files, "- run: cargo clippy --workspace\n")
        self.assertEqual(len(findings), 1)
        self.assertIn("iso/fuzz/Cargo.toml: no workflow builds it", findings[0])
        findings, _ = self.run_check(files, "- run: cargo clippy --workspace\n- run: cargo check --manifest-path fuzz/Cargo.toml --bins --locked\n")
        self.assertEqual(findings, [])
        findings, _ = self.run_check(files, "- run: cargo clippy --workspace\n- run: cargo check --manifest-path fuzz/Cargo.toml --bins\n")
        self.assertEqual(len(findings), 1)
        self.assertIn("--locked", findings[0])
        no_lock = {k: v for k, v in files.items() if not k.endswith("Cargo.lock")}
        findings, _ = self.run_check(no_lock, "- run: cargo clippy --workspace\n- run: cargo check --manifest-path fuzz/Cargo.toml --bins --locked\n")
        self.assertEqual(len(findings), 1)
        self.assertIn("no Cargo.Lock".replace("Lock", "lock"), findings[0])

    def test_a_working_directory_with_a_matrix_names_each_crate(self):
        files = {**WS, "iso/azworker/x/Cargo.toml": '[package]\nname = "x"\n', "iso/azworker/x/Cargo.lock": "",
                 "iso/azworker/y/Cargo.toml": '[package]\nname = "y"\n', "iso/azworker/y/Cargo.lock": ""}
        steps = "- run: cargo clippy --workspace\n"
        d, root = repo(files, steps)
        with d:
            (root / ".github/workflows/w.yml").write_text(textwrap.dedent("""\
                name: w
                on: {workflow_dispatch: {}}
                permissions: {contents: read}
                jobs:
                  workers:
                    runs-on: ubuntu-24.04
                    strategy:
                      matrix:
                        worker: [x]
                    defaults:
                      run:
                        working-directory: iso/azworker/${{ matrix.worker }}
                    steps:
                      - run: cargo check --locked
                """))
            findings, _ = mb.check(root, {})
        self.assertEqual(len(findings), 1)
        self.assertIn("iso/azworker/y/Cargo.toml", findings[0])

    def test_an_ignored_prefix_is_not_asked_and_a_stale_one_is_found(self):
        files = {**WS, "planning/e/Cargo.toml": '[package]\nname = "e"\n'}
        findings, _ = self.run_check(files, "- run: cargo clippy --workspace\n", {"planning/": "research"})
        self.assertEqual(findings, [])
        findings, _ = self.run_check(WS, "- run: cargo clippy --workspace\n", {"planning/": "research"})
        self.assertTrue(any("IGNORED lists planning/" in f for f in findings))

    def test_a_checkout_path_of_this_repository_is_its_root(self):
        files = {"Cargo.toml": '[workspace]\nmembers = ["apps/x"]\nexclude = ["iso"]\n', "apps/x/Cargo.toml": '[package]\nname = "X"\n'}
        d, root = repo(files, "- run: echo\n")
        with d:
            (root / ".github/workflows/t.yml").write_text(textwrap.dedent(f"""\
                name: t
                on: {{workflow_dispatch: {{}}}}
                permissions: {{contents: read}}
                jobs:
                  b:
                    runs-on: ubuntu-24.04
                    steps:
                      - uses: actions/checkout@{'0' * 40} # v4
                        with: {{path: apps-repo, persist-credentials: false}}
                      - working-directory: apps-repo
                        run: cargo build -r -p X
                """))
            findings, _ = mb.check(root, {})
        self.assertEqual(findings, [])


if __name__ == "__main__":
    unittest.main()
