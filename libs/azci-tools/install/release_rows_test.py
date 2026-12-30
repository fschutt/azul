#!/usr/bin/env python3
"""Unit tests for release_rows.py and for release.sh prepare. The downloads go to a server of the test on the loopback."""
import contextlib
import functools
import http.server
import io
import json
import pathlib
import re
import shutil
import struct
import subprocess
import tempfile
import threading
import unittest

import release_rows as mod

COMMIT = "a" * 40
AZPROXY = [f"{part}-{cpu}-linux" for part in ("server", "runner", "root", "engine") for cpu in ("x86_64", "aarch64")] + ["package-php", "package-php-browser", "licences"]


def program(machine, filler=b""):
    return b"\x7fELF" + bytes(14) + struct.pack("<H", machine) + bytes(44) + filler


def content(platform):
    return program(183 if "aarch64" in platform else 62, platform.encode()) if platform.endswith("-linux") else platform.encode()


class Answers(http.server.SimpleHTTPRequestHandler):
    """Serves the folder as /install, and cuts a file short when a file NAME.cut lies beside it."""

    def do_GET(self):
        path = pathlib.Path(self.translate_path(self.path))
        if not path.is_file():
            return self.send_error(404)
        data = path.read_bytes()
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data[:len(data) // 2] if path.with_name(path.name + ".cut").exists() else data)

    def log_message(self, *_):
        pass


class Release(unittest.TestCase):
    def setUp(self):
        self.dir = pathlib.Path(tempfile.mkdtemp(prefix="release-rows-"))
        self.addCleanup(shutil.rmtree, self.dir)
        mod.time.sleep, before = lambda _: None, mod.time.sleep
        self.addCleanup(setattr, mod.time, "sleep", before)
        # the list of what is out, one of the test
        self.released, listed = self.dir / "released", mod.RELEASED
        self.released.write_text("# a comment\n")
        mod.RELEASED = self.released
        self.addCleanup(setattr, mod, "RELEASED", listed)

    def risen(self, *words):
        """The exit code of `risen` and what it printed."""
        said = io.StringIO()
        with contextlib.redirect_stdout(said), contextlib.redirect_stderr(said):
            return mod.main(["risen", *words]), said.getvalue()

    def entries(self, platforms, bytes_of=content):
        made = []
        for platform in platforms:
            file = self.dir / f"in-{platform}"
            file.write_bytes(bytes_of(platform.partition("@")[0]))
            made.append(f"{platform}={file}")
        return made

    def prepare(self, name, entries):
        out = self.dir / "out"
        done = subprocess.run(["bash", str(mod.HERE / "release.sh"), "prepare", str(out), name, "1.2.3", "2026122801", COMMIT, f"{name} --help", *entries],
                              capture_output=True, text=True)
        return out, done

    def test_every_platform_of_the_worker_has_its_target(self):
        known = mod.targets()
        self.assertEqual(known["engine-aarch64-linux"], "engine-aarch64-unknown-linux-gnu")
        for platform in [*mod.NEEDED["azproxy"], *mod.NEEDED["azci"]]:
            self.assertIn(platform, known)
        with self.assertRaises(mod.Wrong):
            mod.targets("const TARGETS = {\n  one: 2,\n};\n")
        with self.assertRaises(mod.Wrong):
            mod.target_of("engine-riscv64-linux", "", known)

    def test_what_is_missing_is_named(self):
        self.assertEqual(mod.missing("azproxy", AZPROXY), [])
        self.assertEqual(mod.missing("azproxy", [p for p in AZPROXY if p != "engine-aarch64-linux"]), ["engine-aarch64-linux"])
        self.assertEqual(mod.missing("azci", ["aarch64-linux", "x86_64-windows"]), ["x86_64-linux"])
        # a program without a list of its own: Linux on one processor asks for the other one
        self.assertEqual(mod.missing("stalwart", ["server-x86_64-linux", "source"]), ["server-aarch64-linux"])
        self.assertEqual(mod.missing("azdrive", ["aarch64-macos"]), [])

    def test_prepare_stops_before_it_writes_anything(self):
        out, done = self.prepare("azproxy", self.entries([p for p in AZPROXY if p != "engine-aarch64-linux"]))
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertIn("engine-aarch64-linux: missing", done.stderr)
        self.assertFalse(out.exists())

    def test_a_program_for_the_other_processor_is_refused(self):
        out, done = self.prepare("azproxy", self.entries(AZPROXY, lambda p: content(p.replace("aarch64", "x86_64"))))
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertIn("is a program for x86_64", done.stderr)
        self.assertFalse(out.exists())

    def test_a_test_build_is_in_no_release(self):
        # a program for a trial writes system images that a test key signed, as root; the mark is the one of its source
        source = (mod.HERE.parents[2] / "iso/crates/azlin-node-setup/src/server/trial.rs").read_text()
        mark = re.search(r'pub const MARKER: &str = "([^"]+)";', source)[1].encode()
        entries = self.entries(AZPROXY)
        root = self.dir / "in-root-aarch64-linux"
        root.write_bytes(program(183, b"x" * 100 + mark + b"\0"))
        out, done = self.prepare("azproxy", entries)
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertIn(f"root-aarch64-linux: {root} is a test build (build marker trial)", done.stderr)
        self.assertFalse(out.exists())

        # and when it comes into the folder after the first look, nothing is signed
        root.write_bytes(program(183))
        out, done = self.prepare("azproxy", entries)
        self.assertEqual(done.returncode, 0, done.stderr)
        signer, asked = self.dir / "sign", self.dir / "asked"
        signer.write_text(f'#!/bin/sh\necho "$1" >> "{asked}"\necho signature > "$2"\n')
        signer.chmod(0o700)
        packed = out / "azproxy" / "azproxy-root-aarch64-linux"
        packed.write_bytes(program(183, mark))
        done = subprocess.run(["bash", str(mod.HERE / "release.sh"), "finish", str(out), str(signer)], capture_output=True, text=True)
        self.assertEqual(done.returncode, 2, done.stderr)
        self.assertIn("a file of the release is a test build: nothing was signed", done.stderr)
        self.assertIn(f"{packed} is a test build", done.stderr)
        self.assertFalse(asked.exists() or (out / "upload").exists())

    def test_new_bytes_need_a_new_version(self):
        file = self.dir / "azlin-root"
        file.write_bytes(b"one")
        entry = f"x86_64-linux={file}"
        ended, line = self.risen("azlin-root", "0.9.0", entry)
        self.assertEqual((ended, line.split(" ")[:3]), (0, ["azlin-root", "0.9.0", "x86_64-linux"]))
        self.released.write_text(line)
        self.assertEqual(self.risen("azlin-root", "0.9.0", entry), (0, "\n"), "the same bytes, once more")
        file.write_bytes(b"two")
        ended, said = self.risen("azlin-root", "0.9.0", entry)
        self.assertEqual(ended, 1)
        self.assertIn("version 0.9.0 is out with other bytes", said)
        # 0.10.0 is higher than 0.9.0, and another processor or program has a line of its own
        self.assertEqual([self.risen(*words)[0] for words in (("azlin-root", "0.10.0", entry), ("azlin-root", "0.8.9", entry), ("azlin-root", "0.9.0", f"aarch64-linux={file}"), ("other", "0.1.0", entry))], [0, 1, 0, 0])
        for wrong in ("0.9", "0.9.0-rc1", "", "0.09.0"):
            self.assertEqual(self.risen("azlin-root", wrong, entry)[0], 1, wrong)
        self.released.write_text("azlin-root 0.9.0 x86_64-linux abc\n")
        self.assertEqual(self.risen("azlin-root", "1.0.0", entry)[0], 1, "a list that cannot be read stops the release")

    def test_the_list_of_what_is_out_can_be_read(self):
        mod.RELEASED = mod.HERE / "released-programs.txt"
        for name, version, platform, _ in mod.released():
            self.assertIn((name, platform), {("azlin-root", f"{cpu}-linux") for cpu in mod.PROCESSORS}, version)

    def test_every_file_of_the_manifest_has_a_row(self):
        out, done = self.prepare("azproxy", self.entries(AZPROXY))
        self.assertEqual(done.returncode, 0, done.stderr)
        spec = json.loads((out / "rows.json").read_text())
        known = mod.targets()
        self.assertEqual([row["target"] for row in spec["rows"]], [known[p] for p in AZPROXY] + ["manifest", "manifest.sig"])
        self.assertEqual((out / "to-sign.txt").read_text(), "azproxy/manifest\n")

    def test_azci_has_its_levels_and_its_records(self):
        out, done = self.prepare("azci", self.entries(["x86_64-linux@x86-64-v2", "x86_64-linux@x86-64-v3", "aarch64-linux"]))
        self.assertEqual(done.returncode, 0, done.stderr)
        targets = [row["target"] for row in json.loads((out / "rows.json").read_text())["rows"]]
        self.assertEqual(targets[:3], ["x86_64-unknown-linux-musl-x86-64-v2", "x86_64-unknown-linux-musl-x86-64-v3", "aarch64-unknown-linux-musl"])
        self.assertEqual(len((out / "to-sign.txt").read_text().splitlines()), 4)
        self.assertIn("arch aarch64\n", (out / "azci" / "azci-aarch64-linux.release").read_text())

    def test_a_visitor_gets_every_file_or_the_step_is_red(self):
        out, done = self.prepare("azproxy", self.entries(AZPROXY))
        self.assertEqual(done.returncode, 0, done.stderr)
        (out / "azproxy" / "manifest.sig").write_bytes(b"signature")
        served = self.dir / "served"
        shutil.copytree(out / "azproxy", served / "azproxy")
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Answers, directory=str(served)))
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        address = f"http://127.0.0.1:{server.server_address[1]}"
        self.assertEqual(mod.main(["fetched", str(out), "azproxy", address]), 1, "azlin-root is not in the list of what is out")
        ended, lines = self.risen("azlin-root", "0.1.0", *(f"{cpu}-linux={out}/azproxy/azproxy-root-{cpu}-linux" for cpu in mod.PROCESSORS))
        self.assertEqual((ended, len(lines.splitlines())), (0, 2))
        self.released.write_text(lines)
        self.assertEqual(mod.main(["fetched", str(out), "azproxy", address]), 0)

        engine = served / "azproxy" / "azproxy-engine-x86_64-linux"
        cut, whole = engine.with_name(engine.name + ".cut"), engine.read_bytes()
        cut.touch()
        self.assertIs(mod.download(f"{address}/azproxy/{engine.name}", "", len(whole))[0], mod.Got.SHORT)
        self.assertEqual(mod.main(["fetched", str(out), "azproxy", address]), 1)
        cut.unlink()
        engine.write_bytes(bytes(len(whole)))
        self.assertEqual(mod.main(["fetched", str(out), "azproxy", address]), 1)
        engine.unlink()
        self.assertIs(mod.download(f"{address}/azproxy/{engine.name}", "", len(whole))[0], mod.Got.REFUSED)
        self.assertEqual(mod.main(["fetched", str(out), "azproxy", address]), 1)


if __name__ == "__main__":
    unittest.main()
