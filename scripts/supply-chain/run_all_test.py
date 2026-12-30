#!/usr/bin/env python3
"""run_all.sh does not pass when a tool of a gate is missing. The scripts run here in a copy where every other gate is an empty program that says yes."""
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TOOLS = ("cargo-vet", "cargo-deny", "cargo-audit")


def program(path, text="#!/bin/sh\nexit 0\n"):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    path.chmod(0o755)


def run(script, tools):
    """The exit number and the last line of `script` on a machine that has only `tools`."""
    with tempfile.TemporaryDirectory() as d:
        root, bins = Path(d, "tree"), Path(d, "bin")
        for rel in ("scripts/supply-chain/run_all.sh", "iso/scripts/supply-chain/run_all.sh"):
            (root / rel).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ROOT / rel, root / rel)
        for folder in ("vendor", "iso/target/sc-vendor", "iso/supply-chain", "iso/fuzz", "iso/azworker/token", "iso/azworker/watcher", "iso/crates/azlin-pay-service", "apps/azctl"):
            (root / folder).mkdir(parents=True)
        (root / "iso/deny.toml").write_text('id = "RUSTSEC-2000-0001"\n', encoding="utf-8")
        (root / "iso/scripts/supply-chain/build-script-policy.toml").write_text("# read by no program here\n", encoding="utf-8")
        for name in ("cargo", *tools):
            program(bins / name)
        # the only answer of the Python gates that the scripts read: which lock files there are
        program(bins / "python3", '#!/bin/sh\ncase "$*" in *--list-locks*) echo Cargo.lock ;; esac\nexit 0\n')
        env = {"PATH": f"{bins}:/usr/bin:/bin", "HOME": d}
        out = subprocess.run(["bash", str(root / script)], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, universal_newlines=True, timeout=60)
        return out.returncode, out.stdout.strip().splitlines()[-1], out.stdout


class AMissingToolIsNoPass(unittest.TestCase):
    def test_with_every_tool_the_root_script_passes(self):
        code, _, text = run("scripts/supply-chain/run_all.sh", TOOLS)
        self.assertEqual(code, 0, text)

    def test_without_one_of_them_the_root_script_is_red(self):
        for gone in TOOLS:
            code, _, text = run("scripts/supply-chain/run_all.sh", [t for t in TOOLS if t != gone])
            self.assertEqual(code, 1, f"without {gone}: {text}")

    def test_the_script_of_iso_alone_names_what_it_left_out(self):
        code, last, text = run("iso/scripts/supply-chain/run_all.sh", ["cargo-vet"])
        self.assertEqual(code, 0, text)
        self.assertIn("NOT run: cargo-deny cargo-audit", last)


if __name__ == "__main__":
    unittest.main()
