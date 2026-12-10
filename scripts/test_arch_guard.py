#!/usr/bin/env python3
"""Tests of scripts/ci/arch_guard.sh, the architecture guard of a CI job.

    python3 scripts/test_arch_guard.py        (standard library only)

The guard reads `file -b`. The tests put a fake `file` first on the PATH, so that they do not need a binary of another
architecture, and run the real script with the real `uname` and `sysctl` of the machine they run on.
"""
import os
import pathlib
import platform
import stat
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
GUARD = HERE / "ci" / "arch_guard.sh"

# What libmagic prints for each kind of file (`file -b`), as the guard has to read it.
FIXTURES = {
    "x86_64": [
        "Mach-O 64-bit executable x86_64",
        "Mach-O 64-bit dynamically linked shared library x86_64",
        "ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), dynamically linked, for GNU/Linux 3.2.0",
        "ELF 64-bit LSB shared object, x86-64, version 1 (SYSV), dynamically linked, stripped",
        "PE32+ executable (console) x86-64, for MS Windows",
        "PE32+ executable (DLL) (GUI) x86-64, for MS Windows",
    ],
    "arm64": [
        "Mach-O 64-bit executable arm64",
        "Mach-O 64-bit dynamically linked shared library arm64",
        "ELF 64-bit LSB pie executable, ARM aarch64, version 1 (SYSV), dynamically linked, stripped",
        "PE32+ executable (console) Aarch64, for MS Windows",
        "PE32+ executable (console) ARM64, for MS Windows",
    ],
    "i386": [
        "ELF 32-bit LSB executable, Intel 80386, version 1 (SYSV), statically linked",
        "PE32 executable (console) Intel 80386, for MS Windows",
    ],
    "arm32": ["ELF 32-bit LSB executable, ARM, EABI5 version 1 (SYSV), dynamically linked"],
    "universal:x86_64+arm64": [
        "Mach-O universal binary with 2 architectures: [x86_64:Mach-O 64-bit executable x86_64] [arm64:Mach-O 64-bit executable arm64]",
        "Mach-O universal binary with 2 architectures: [x86_64:Mach-O 64-bit executable x86_64] [arm64e:Mach-O 64-bit executable arm64e]",
    ],
    "script": ["Bourne-Again shell script text executable, ASCII text", "a /usr/bin/env python3 script text executable, ASCII text"],
    "archive": ["current ar archive"],
    "wasm": ["WebAssembly (wasm) binary module version 0x1 (MVP)"],
    "unknown": ["data", "empty"],
}


def run(args, extra_path=None, env=None):
    e = dict(os.environ)
    if extra_path:
        e["PATH"] = str(extra_path) + os.pathsep + e["PATH"]
    e.pop("GITHUB_ACTIONS", None)
    e.pop("ARCH_GUARD_ALLOW", None)
    e.pop("ARCH_GUARD", None)
    e.update(env or {})
    return subprocess.run(["bash", str(GUARD)] + args, capture_output=True, text=True, env=e, timeout=60)


def other_arch_description():
    """A `file -b` line for a binary that this machine cannot run natively."""
    m = platform.machine().lower()
    if m in ("arm64", "aarch64"):
        return "ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), dynamically linked" if sys.platform != "darwin" \
            else "Mach-O 64-bit executable x86_64"
    return "ELF 64-bit LSB pie executable, ARM aarch64, version 1 (SYSV), dynamically linked" if sys.platform != "darwin" \
        else "Mach-O 64-bit executable arm64"


class ClassifyTests(unittest.TestCase):
    def test_every_fixture(self):
        for arch, lines in FIXTURES.items():
            for line in lines:
                with self.subTest(line=line):
                    r = subprocess.run(["bash", str(GUARD), "--classify"], input=line + "\n", capture_output=True, text=True)
                    self.assertEqual(r.returncode, 0)
                    self.assertEqual(r.stdout.strip(), arch)


class GuardTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = pathlib.Path(self.tmp.name)
        self.bin = self.dir / "bin"
        self.bin.mkdir()
        self.target = self.dir / "program"
        self.target.write_bytes(b"\x00" * 16)

    def tearDown(self):
        self.tmp.cleanup()

    def fake_file(self, description):
        f = self.bin / "file"
        f.write_text('#!/bin/sh\nprintf "%s\\n" "' + description.replace('"', '\\"') + '"\n')
        f.chmod(f.stat().st_mode | stat.S_IXUSR)

    def test_prints_the_machine(self):
        self.fake_file("data")
        r = run([str(self.target)], self.bin)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("uname -m =", r.stdout)
        if sys.platform == "darwin":
            self.assertIn("sysctl.proc_translated", r.stdout)

    def test_a_mismatch_fails(self):
        self.fake_file(other_arch_description())
        r = run([str(self.target)], self.bin)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("MISMATCH", r.stdout + r.stderr)

    def test_a_mismatch_in_github_actions_is_an_error_annotation(self):
        self.fake_file(other_arch_description())
        r = run([str(self.target)], self.bin, {"GITHUB_ACTIONS": "true"})
        self.assertEqual(r.returncode, 1)
        self.assertIn("::error::MISMATCH", r.stdout)

    def test_warn_does_not_fail(self):
        self.fake_file(other_arch_description())
        r = run(["--warn", str(self.target)], self.bin)
        self.assertEqual(r.returncode, 0)
        self.assertIn("MISMATCH", r.stdout + r.stderr)

    def test_an_allow_entry_with_a_reason_lets_it_pass_and_says_why(self):
        self.fake_file(other_arch_description())
        r = run(["--allow", "program|the one test program of another architecture", str(self.target)], self.bin)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("ALLOWED", r.stdout)
        self.assertIn("the one test program of another architecture", r.stdout)

    def test_the_allow_environment_works_too(self):
        self.fake_file(other_arch_description())
        r = run([str(self.target)], self.bin, {"ARCH_GUARD_ALLOW": "*/program|from the environment"})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("from the environment", r.stdout)

    def test_an_allow_entry_without_a_reason_is_refused(self):
        self.fake_file("data")
        r = run(["--allow", "program", str(self.target)], self.bin)
        self.assertEqual(r.returncode, 2)

    def test_a_native_binary_is_ok(self):
        # the architecture of this machine, as the platform of the test names it
        m = platform.machine().lower()
        if sys.platform == "darwin":
            desc = "Mach-O 64-bit executable arm64" if m == "arm64" else "Mach-O 64-bit executable x86_64"
        else:
            desc = "ELF 64-bit LSB pie executable, ARM aarch64, version 1 (SYSV)" if m in ("arm64", "aarch64") \
                else "ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV)"
        self.fake_file(desc)
        r = run([str(self.target)], self.bin)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("OK", r.stdout)

    def test_scripts_archives_and_unknown_files_are_skipped(self):
        for desc in ("Bourne-Again shell script text executable", "current ar archive", "data", "WebAssembly (wasm) binary module"):
            with self.subTest(desc=desc):
                self.fake_file(desc)
                r = run([str(self.target)], self.bin)
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_a_missing_file_is_skipped_not_failed(self):
        self.fake_file(other_arch_description())
        r = run([str(self.dir / "not-there")], self.bin)
        self.assertEqual(r.returncode, 0)
        self.assertIn("does not exist", r.stdout)

    def test_a_command_that_is_not_installed_is_skipped(self):
        self.fake_file(other_arch_description())
        r = run(["--on-path", "azul-no-such-command-12345"], self.bin)
        self.assertEqual(r.returncode, 0)
        self.assertIn("not installed", r.stdout)

    def test_on_path_resolves_the_command(self):
        self.fake_file(other_arch_description())
        tool = self.bin / "azul-fake-tool"
        tool.write_bytes(b"\x00" * 16)
        tool.chmod(0o755)
        r = run(["--on-path", "azul-fake-tool"], self.bin)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("azul-fake-tool", r.stdout + r.stderr)

    def test_no_file_command_is_not_a_failure(self):
        # a PATH with no `file` at all: the guard says so and passes
        empty = self.dir / "empty"
        empty.mkdir()
        for tool in ("bash", "uname", "sysctl", "sed", "cat", "head", "sort", "find", "basename"):
            found = subprocess.run(["which", tool], capture_output=True, text=True).stdout.strip()
            if found:
                (empty / tool).symlink_to(found)
        e = {"PATH": str(empty)}
        r = subprocess.run(["bash", str(GUARD), str(self.target)], capture_output=True, text=True, env=e, timeout=60)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("no 'file'", r.stdout)

    def test_off_switch(self):
        self.fake_file(other_arch_description())
        r = run([str(self.target)], self.bin, {"ARCH_GUARD": "off"})
        self.assertEqual(r.returncode, 0)

    def test_a_directory_is_scanned_and_capped(self):
        self.fake_file(other_arch_description())
        d = self.dir / "many"
        d.mkdir()
        for i in range(230):
            p = d / f"tool{i:03d}"
            p.write_bytes(b"\x00" * 4)
            p.chmod(0o755)
        r = run(["--warn", "--quiet", str(d)], self.bin)
        self.assertEqual(r.returncode, 0)
        self.assertIn("200 file(s) checked", r.stdout)


if __name__ == "__main__":
    unittest.main()
