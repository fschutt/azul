#!/usr/bin/env python3
"""advisories.sh asks cargo-deny and cargo-audit about every lock file and is red when one of them finds something. No network: the programs are stand-ins."""
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = "scripts/supply-chain/advisories.sh"
ISO = ["iso/Cargo.lock", "iso/azworker/token/Cargo.lock", "iso/azworker/watcher/Cargo.lock", "iso/fuzz/Cargo.lock"]
# `cargo audit` finds the advisory FOUND in the lock LOCK, unless it is told to ignore it. `cargo deny` finds none.
CARGO = """#!/bin/sh
echo "$@" >> "$CALLS"
[ "$1" = audit ] || exit 0
case "$*" in *"--ignore $FOUND"*) exit 0 ;; *"--file $LOCK "*|*"--file $LOCK") exit 1 ;; esac
exit 0
"""


def run(lock="none", found="RUSTSEC-2026-0001", tools=("cargo-deny", "cargo-audit")):
    with tempfile.TemporaryDirectory() as d:
        root, bins, calls = Path(d, "tree"), Path(d, "bin"), Path(d, "calls")
        (root / SCRIPT).parent.mkdir(parents=True)
        shutil.copy(ROOT / SCRIPT, root / SCRIPT)
        for one in ISO:
            (root / one).parent.mkdir(parents=True, exist_ok=True)
        (root / "deny.toml").write_text('ignore = [\n    { id = "RUSTSEC-2026-0101", reason = "see RUSTSEC-2026-0999" },\n]\n', encoding="utf-8")
        for one in ("iso", "iso/azworker/token", "iso/azworker/watcher"):
            (root / one / "deny.toml").write_text('ignore = [\n    { id = "RUSTSEC-2026-0202", reason = "x" },\n]\n', encoding="utf-8")
        bins.mkdir()
        for name, text in {"cargo": CARGO, "python3": '#!/bin/sh\ncase "$*" in *--list-locks*) echo Cargo.lock; echo libs/x/Cargo.lock ;; esac\n', **{t: "#!/bin/sh\n" for t in tools}}.items():
            (bins / name).write_text(text, encoding="utf-8")
            (bins / name).chmod(0o755)
        env = {"PATH": f"{bins}:/usr/bin:/bin", "HOME": d, "CALLS": str(calls), "LOCK": lock, "FOUND": found}
        out = subprocess.run(["bash", str(root / SCRIPT)], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, universal_newlines=True, timeout=60)
        return out.returncode, out.stdout, calls.read_text(encoding="utf-8") if calls.exists() else ""


class Advisories(unittest.TestCase):
    def test_cargo_audit_reads_every_lock(self):
        code, text, calls = run()
        self.assertEqual(code, 0, text)
        read = re.findall(r"^audit .*--file (\S+)", calls, flags=re.M)
        self.assertEqual(sorted(read), sorted(["Cargo.lock", "libs/x/Cargo.lock", "apps/azctl/Cargo.lock", *ISO]))

    def test_a_find_in_any_lock_is_red_and_the_others_are_still_asked(self):
        for lock in ("Cargo.lock", "libs/x/Cargo.lock", "apps/azctl/Cargo.lock", *ISO):
            code, text, calls = run(lock)
            self.assertEqual(code, 1, f"{lock}: {text}")
            self.assertIn(f"FAILED: cargo-audit {lock}\n", text)
            self.assertEqual(calls.count("audit --"), 7)

    def test_an_ignore_counts_only_where_its_deny_toml_does(self):
        self.assertEqual(run("Cargo.lock", "RUSTSEC-2026-0101")[0], 0)
        self.assertEqual(run("Cargo.lock", "RUSTSEC-2026-0202")[0], 1)
        self.assertEqual(run("iso/Cargo.lock", "RUSTSEC-2026-0101")[0], 1)
        self.assertEqual(run("iso/Cargo.lock", "RUSTSEC-2026-0202")[0], 0)
        self.assertEqual(run("apps/azctl/Cargo.lock", "RUSTSEC-2026-0101")[0], 0)
        self.assertEqual(run("apps/azctl/Cargo.lock", "RUSTSEC-2026-0202")[0], 0)
        self.assertEqual(run("Cargo.lock", "RUSTSEC-2026-0999")[0], 1, "a number that only a reason names")

    def test_a_missing_tool_is_could_not_run(self):
        self.assertEqual(run(tools=("cargo-deny",))[0], 2)
        self.assertEqual(run(tools=("cargo-audit",))[0], 2)

    def test_cargo_deny_reads_the_crates_of_every_feature(self):
        for name in ("deny.toml", "iso/deny.toml"):
            graph = re.search(r"(?ms)^\[graph\]$(.*?)^\[", (ROOT / name).read_text(encoding="utf-8"))
            self.assertRegex(graph.group(1) if graph else "", r"(?m)^all-features = true$", name)


if __name__ == "__main__":
    unittest.main()
