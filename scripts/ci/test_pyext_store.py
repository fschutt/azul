#!/usr/bin/env python3
"""Tests of pyext_store.sh: which stored Python module goes into a release, and which one does not.

    python3 -I scripts/ci/test_pyext_store.py

Whoever forks the repository gets runs with artifacts of any name on it, by a pull request with a workflow file of his own. Each test gives
the script the list of artifacts that GitHub would give it, from a `gh` of ours, and looks whether the module was taken or is built.
"""
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
import unittest
import zipfile
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "pyext_store.sh"
OURS, FORK = 1, 2
CRATES = ["azul-dll", "azul-core", "azul-css", "azul-layout", "azul-text"]

GH = r"""#!/bin/bash
# gh api PATH [--jq FILTER]: the answers lie in files
case "$2" in
  */zip) cat "$ANSWERS/store.zip" ;;
  *artifacts\?*) jq -r "$4" "$ANSWERS/artifacts.json" ;;
  *actions/runs/*) jq -r "$4" "$ANSWERS/run-${2##*/}.json" ;;
  *) exit 1 ;;
esac
"""


@unittest.skipUnless(shutil.which("jq"), "gh has jq inside, the gh of this test needs the program")
class Store(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        top = Path(cls.tmp.name).resolve()
        cls.repo, cls.answers = top / "repo", top / "answers"
        cls.answers.mkdir()
        for crate in CRATES:
            (cls.repo / crate).mkdir(parents=True)
            (cls.repo / crate / "Cargo.toml").write_text(crate)
        for number in range(1000):
            (cls.repo / "azul-core" / f"{number}.rs").write_text(str(number))
        for name, text in {"scripts/ci/pyext_store.sh": SCRIPT.read_text(encoding="utf-8"), "target/codegen/python_api.rs": "generated",
                           ".github/workflows/rust.yml": "      - name: Build Python extension\n        run: cargo build\n      - name: Stage the Python extension\n"}.items():
            (cls.repo / name).parent.mkdir(parents=True, exist_ok=True)
            (cls.repo / name).write_text(text, encoding="utf-8")
        for args in (["init", "-q"], ["add", "-f", *CRATES]):
            subprocess.run(["git", *args], cwd=cls.repo, check=True)
        metadata = {"packages": [{"name": c, "manifest_path": str(cls.repo / c / "Cargo.toml"),
                                  "dependencies": [{"name": d, "path": str(cls.repo / d)} for d in CRATES[1:]] if c == "azul-dll" else []} for c in CRATES]}
        (cls.answers / "metadata.json").write_text(json.dumps(metadata))
        bin_dir = top / "bin"
        bin_dir.mkdir()
        for name, text in {"gh": GH, "cargo": '#!/bin/bash\ncat "$ANSWERS/metadata.json"\n', "rustc": "#!/bin/bash\necho rustc 1.0.0\n"}.items():
            (bin_dir / name).write_text(text)
            (bin_dir / name).chmod(0o755)
        cls.env = {"PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}", "HOME": str(top), "ANSWERS": str(cls.answers), "GITHUB_REPOSITORY": "o/r",
                   "GITHUB_REF_NAME": "release-1", "GITHUB_OUTPUT": str(top / "output"), "STORE_OS": "linux"}

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def find(self, *artifacts, inputs=None, run=None, digest=None):
        """One look into the store. `artifacts` are (number, repository of the branch, branch), the newest first. Returns whether a module was
        taken, and what the script said."""
        output = Path(self.env["GITHUB_OUTPUT"])
        output.write_text("")
        if inputs is None:
            inputs = self.inputs()
        with zipfile.ZipFile(self.answers / "store.zip", "w") as store:
            store.writestr("INPUTS", inputs + "\n")
            store.writestr("azul.so", b"\0" * 1_000_000)
        digest = digest or "sha256:" + hashlib.sha256((self.answers / "store.zip").read_bytes()).hexdigest()
        rows = [{"id": n, "expired": False, "digest": digest, "workflow_run": {"id": 100 + n, "repository_id": OURS, "head_repository_id": repo, "head_branch": branch}} for n, repo, branch in artifacts]
        (self.answers / "artifacts.json").write_text(json.dumps({"artifacts": rows}))
        for n, repo, _ in artifacts:
            made = {"path": ".github/workflows/rust.yml", "event": "push", "head_repository": {"id": repo}, "repository": {"id": OURS}, **(run or {})}
            (self.answers / f"run-{100 + n}.json").write_text(json.dumps(made))
        shutil.rmtree(self.repo / "dist-pyext", ignore_errors=True)
        done = subprocess.run(["bash", "scripts/ci/pyext_store.sh", "find"], cwd=self.repo, env=self.env, capture_output=True, text=True, timeout=100)
        self.assertEqual(done.returncode, 0, done.stderr)
        taken = "skip=true" in output.read_text().splitlines()
        self.assertEqual(taken, (self.repo / "dist-pyext" / "azul.so").exists(), done.stdout)
        return taken, done.stdout

    def inputs(self):
        """The hash of the inputs: the script says it before it looks into the store."""
        _, said = self.find(inputs="none")
        return next(line for line in said.splitlines() if line.startswith("inputs: ")).split("hash ")[1].split(",")[0]

    def test_a_module_of_a_push_to_this_repository_is_taken(self):
        for branch in ("master", "release-1"):
            taken, said = self.find((1, OURS, branch))
            self.assertTrue(taken, said)

    def test_a_module_of_a_fork_is_not_taken_whatever_its_branch_is_called(self):
        for branch in ("master", "release-1"):
            taken, said = self.find((9, FORK, branch))
            self.assertFalse(taken, said)
            self.assertIn("no module of these inputs", said)

    def test_a_newer_one_of_a_fork_does_not_hide_ours(self):
        taken, said = self.find((9, FORK, "master"), (1, OURS, "master"))
        self.assertTrue(taken, said)
        self.assertIn("found artifact 1 of run 101", said)

    def test_a_module_of_another_branch_workflow_or_event_is_not_taken(self):
        self.assertFalse(self.find((1, OURS, "somebody-tries"))[0])
        for run in ({"path": ".github/workflows/other.yml"}, {"event": "pull_request"}, {"event": "pull_request_target"}, {"head_repository": {"id": FORK}}):
            taken, said = self.find((1, OURS, "master"), run=run)
            self.assertFalse(taken, said)
            self.assertIn("another workflow or another repository", said)

    def test_an_archive_with_other_bytes_or_other_inputs_is_not_taken(self):
        for digest in ("sha256:" + "0" * 64, "null"):
            taken, said = self.find((1, OURS, "master"), digest=digest)
            self.assertFalse(taken, said)
            self.assertIn("not the one that the run uploaded", said)
        self.assertFalse(self.find((1, OURS, "master"), inputs="0" * 32)[0])


if __name__ == "__main__":
    unittest.main(verbosity=2)
