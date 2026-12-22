#!/usr/bin/env python3
"""Tests of scripts/speech_engine.py: the speech engine in the downloads of the apps that ship it, whole, where the app looks, and in no other.

    python3 scripts/test_speech_engine.py

Nothing is fetched: the files here are stand-ins. (`speech_engine.py fetch` itself checks what it gets against the pinned hashes.)
"""
import argparse
import contextlib
import hashlib
import io
import os
import pathlib
import re
import sys
import tarfile
import tempfile
import unittest
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE / "ci"))
import app_bundle  # noqa: E402
import app_meta  # noqa: E402
import demo_apps  # noqa: E402
import demo_build  # noqa: E402
import demo_publish  # noqa: E402
import icon_fixture  # noqa: E402
import speech_engine as se  # noqa: E402
from test_check_localai_bundle import library  # noqa: E402

BUILTIN = ROOT / "dll" / "src" / "desktop" / "extra" / "speech" / "builtin" / "mod.rs"
MODEL, LICENSE = b"the model", b"the licence"
REAL_PIN = se.pinned


def pin(name):
    return {"MODEL_SHA256": hashlib.sha256(MODEL).hexdigest(), "LICENSE_SHA256": hashlib.sha256(LICENSE).hexdigest()}.get(name) or REAL_PIN(name)


_ICONS = tempfile.TemporaryDirectory()
_ICONS_VAR = mock.patch.dict(os.environ, {"AZ_APP_ICONS": _ICONS.name})


def setUpModule():
    icon_fixture.write(_ICONS.name, ("AzReview", "AzWidgets"))
    _ICONS_VAR.start()


def tearDownModule():
    _ICONS_VAR.stop()
    _ICONS.cleanup()


class Base(unittest.TestCase):
    def setUp(self):
        patch = mock.patch.object(se, "pinned", pin)
        patch.start()
        self.addCleanup(patch.stop)
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = pathlib.Path(folder.name)
        self.speech = self.root / "speech-files"
        for column, (engine, _) in se.COLUMNS.items():
            place = self.speech / column
            place.mkdir(parents=True)
            for name, data in ((engine, library(column)), (se.MODEL, MODEL), (se.LICENSE, LICENSE), (se.NOTICE, se.notice(column).encode())):
                (place / name).write_bytes(data)
        self.manifest = demo_apps.load()

    def app(self, package):
        return next(a for a in self.manifest["app"] if a["package"] == package)


class Places(Base):
    def test_the_files_lie_where_the_app_looks(self):
        source = BUILTIN.read_text(encoding="utf-8")
        looks = source[source.index("pub fn default_places"):][:400]
        self.assertIn('exe_dir.join("speech")', looks)              # Linux and Windows: the folder beside the program
        self.assertIn("exe_dir.to_path_buf()", looks)               # a Mac: the engine beside the program,
        self.assertIn('exe_dir.join("../Resources/speech")', looks)  # the rest in Resources
        self.assertIn(f'"{se.MODEL}"', source)
        for engine, _ in se.COLUMNS.values():
            self.assertIn(f'"{engine}"', source)

    def test_every_build_of_the_vendor_that_is_named_is_pinned(self):
        script = se.FETCH.read_text(encoding="utf-8")
        for _, tag in se.COLUMNS.values():
            self.assertRegex(script, rf'(?m)^\s*{tag}\)\s+echo "[0-9a-f]{{64}}"')

    def test_the_notice_says_whose_it_is_and_invents_nobody(self):
        text = se.notice("linux")
        for words in ("Cactus Compute", "https://huggingface.co/Cactus-Compute", REAL_PIN("ENGINE_VERSION"), REAL_PIN("MODEL_REVISION"), "Apache License 2.0",
                      "names no copyright holder", "without its source", "unchanged"):
            self.assertIn(words, text)
        self.assertNotIn("(c)", text.lower())
        self.assertNotIn("signature", text)
        self.assertIn("our signature on the engine", se.notice("macos-arm64"), "codesign writes into the library")


class Whole(Base):
    def test_what_is_not_the_pinned_file_is_refused(self):
        self.assertEqual(set(se.read("linux", self.speech / "linux")), {"libcactus.so", se.MODEL, se.LICENSE, se.NOTICE})
        for name, data, words in ((se.MODEL, MODEL + b"x", "not the pinned one"), (se.LICENSE, b"MIT", "not the pinned one"), ("libcactus.so", library("windows"), "no library for linux"),
                                  ("libcactus.so", b"nothing", "no library for linux"), (se.NOTICE, b"other words", "does not say")):
            path = self.speech / "linux" / name
            kept = path.read_bytes()
            path.write_bytes(data)
            with self.assertRaisesRegex(se.SpeechError, words):
                se.read("linux", self.speech / "linux")
            path.write_bytes(kept)
        (self.speech / "linux" / se.LICENSE).unlink()
        with self.assertRaisesRegex(se.SpeechError, "not whole: LICENSE"):
            se.read("linux", self.speech / "linux")

    def test_the_library_of_one_mac_is_not_the_one_of_the_other(self):
        (self.speech / "macos-intel" / "libcactus.dylib").write_bytes(library("macos-arm64"))
        with self.assertRaisesRegex(se.SpeechError, "no library for macos-intel"):
            se.in_app("macos-intel", self.speech / "macos-intel")


class Downloads(Base):
    names = ("AzReview-linux", "AzReview-windows.exe", "AzReview-macos", "AzWidgets-linux", "AzWidgets-windows.exe")

    def run_dir(self):
        out = self.root / "demoapps-x" / "demos-out"
        out.mkdir(parents=True)
        for name in self.names:
            (out / name).write_bytes(b"binary of " + name.encode())
            if name == "AzReview-macos" and demo_apps.ships_speech(self.manifest, self.app("AzReview")):
                libs, resources = se.in_app("macos-arm64", self.speech / "macos-arm64")
                app = app_bundle.macos_app(app_meta.of("AzReview"), out / name, self.root / "app", libs, sign=False, resources=resources)
                app_bundle.pack_app(app, out / demo_apps.macos_app_name(self.app("AzReview"), "macos-arm64"))
            else:
                icon_fixture.stage_app(out, name, [])
        return self.root

    def assemble(self, **more):
        with contextlib.redirect_stdout(io.StringIO()):
            demo_publish.assemble(self.run_dir(), self.root / "release", "0.2.0", "abc", **more)
        return self.root / "release"

    def check(self, folder):
        with contextlib.redirect_stdout(io.StringIO()) as said:
            code = se.main(["assets", str(folder)])
        return code, said.getvalue()

    def test_the_apps_that_ship_it_hold_it_whole_and_the_others_hold_none(self):
        release = self.assemble(speech_dir=self.speech)
        with tarfile.open(release / "AzReview-linux.tar.gz") as tar:
            self.assertEqual({n for n in tar.getnames() if n.startswith("speech/")}, {f"speech/{n}" for n in ("libcactus.so", se.MODEL, se.LICENSE, se.NOTICE)})
            self.assertEqual((tar.getmember("speech/libcactus.so").mode, tar.getmember(f"speech/{se.MODEL}").mode), (0o755, 0o644))
            self.assertEqual(tar.extractfile(f"speech/{se.MODEL}").read(), MODEL)
        with tarfile.open(release / "AzReview-windows.exe.tar.gz") as tar:
            self.assertIn("speech/libcactus.dll", tar.getnames())
        with tarfile.open(release / "AzReview-macos.tar.gz") as tar:
            self.assertIn("Azlin Review.app/Contents/MacOS/libcactus.dylib", tar.getnames())
            self.assertIn(f"Azlin Review.app/Contents/Resources/speech/{se.NOTICE}", tar.getnames())
        with tarfile.open(release / "AzWidgets-linux.tar.gz") as tar:
            self.assertFalse([n for n in tar.getnames() if "speech" in n or "cactus" in n.lower()])
        code, said = self.check(release)
        self.assertEqual(code, 0, said)
        self.assertIn("ok   AzReview-macos.tar.gz: holds the speech engine", said)
        self.assertIn("ok   AzWidgets-linux.tar.gz: holds none", said)

    def test_the_publication_stops_when_it_is_missing(self):
        self.run_dir()
        for speech_dir, words in ((None, "no --speech"), (self.root / "nowhere", "not whole")):
            with self.assertRaises(SystemExit) as stopped:
                demo_publish.assemble(self.root, self.root / "release", "0.2.0", "abc", speech_dir=speech_dir)
            self.assertIn("AzReview ships the speech engine", str(stopped.exception))
            self.assertIn(words, str(stopped.exception))

    def test_one_line_takes_it_out_of_every_app(self):
        self.manifest["speech_engine"]["ship"] = False
        with mock.patch.object(demo_apps, "load", lambda *_: self.manifest):
            release = self.assemble()
            for name in ("AzReview-linux.tar.gz", "AzReview-macos.tar.gz"):
                self.assertEqual(se.held(release / name), {}, name)
            self.assertEqual(self.check(release)[0], 0)

    def test_an_archive_with_a_part_of_it_or_of_an_app_that_does_not_ship_it_is_found(self):
        def archive(name, members):
            with tarfile.open(self.root / name, "w:gz") as tar:
                for path, data in members.items():
                    info = tarfile.TarInfo(path)
                    info.size = len(data)
                    tar.addfile(info, io.BytesIO(data))
        whole = {path: data for path, (data, _) in se.beside("linux", self.speech / "linux").items()}
        review, widgets = self.app("AzReview"), self.app("AzWidgets")
        cases = [({k: v for k, v in whole.items() if not k.endswith(se.NOTICE)}, review, True, "NOTICE.txt is missing"),
                 ({f"files/{k}": v for k, v in whole.items()}, review, True, "does not look there"),
                 ({}, review, True, "is missing"),
                 (whole, widgets, False, "does not ship the speech engine"),
                 ({"bin/libcactus.so": library("linux")}, widgets, False, "libcactus.so")]
        for members, app, ships, words in cases:
            archive("x.tar.gz", {"AzX-linux": b"x", **members})
            self.assertIn(words, se.check_asset(self.root / "x.tar.gz", app, "linux", ships))
        archive("x.tar.gz", {"AzReview-linux": b"x", **whole})
        self.assertEqual(se.check_asset(self.root / "x.tar.gz", review, "linux", True), "")


class Build(Base):
    def test_a_mac_app_without_the_files_is_not_built(self):
        lib = self.root / "libazul.a"
        lib.write_bytes(b"")
        said = []
        job = mock.Mock(apps={a["package"]: a for a in self.manifest["app"]}, manifest=self.manifest, logs=self.root, out=self.root)
        job.result.side_effect = lambda app, column, target, status, reason, **more: said.append((app["package"], status, reason, more.get("first_error", "")))
        job.run_cargo.side_effect = AssertionError("it is not even built")
        args = argparse.Namespace(leg="macos-arm64", lib=str(lib), apps="AzReview", variant="", target="", deployment_target="11.0", runtime="", speech=str(self.root / "nowhere"),
                                  run_check=False)
        with mock.patch.object(demo_build, "release_key_env", lambda variant: {}):
            demo_build.desktop(args, job)
        self.assertEqual([row[:3] for row in said], [("AzReview", "failed", "the speech engine did not arrive")])
        self.assertIn("not whole", said[0][3])

    def test_put_brings_the_files_to_an_app_of_ones_own(self):
        se.put(self.root / "folder", "linux", self.speech / "linux")
        self.assertEqual((self.root / "folder" / "speech" / se.MODEL).read_bytes(), MODEL)
        se.put(self.root / "Azlin Review.app", "macos-arm64", self.speech / "macos-arm64")
        self.assertTrue((self.root / "Azlin Review.app" / "Contents" / "MacOS" / "libcactus.dylib").is_file())
        self.assertTrue((self.root / "Azlin Review.app" / "Contents" / "Resources" / "speech" / se.LICENSE).is_file())


class Manifest(Base):
    def test_the_two_apps_that_write_down_speech_ship_it(self):
        self.assertEqual([a["package"] for a in self.manifest["app"] if demo_apps.ships_speech(self.manifest, a)], ["AzMeet", "AzReview"])
        for package in ("AzMeet", "AzReview"):
            sources = "".join(p.read_text(encoding="utf-8") for p in (ROOT / self.app(package)["dir"] / "src").glob("*.rs"))
            self.assertIn("SpeechSession", sources, package)

    def test_the_switch_is_one_line(self):
        self.assertEqual(len(re.findall(r"(?m)^ship = (true|false)$", (HERE / "demo_apps.toml").read_text(encoding="utf-8"))), 1)
        self.assertFalse(demo_apps.ships_speech({"speech_engine": {"ship": False}}, {"speech": True}))
        self.assertFalse(demo_apps.ships_speech({}, {"speech": True}))

    def test_the_workflows_fetch_it_before_they_pack_and_check_it_before_they_upload(self):
        demos = (ROOT / ".github" / "workflows" / "demos.yml").read_text(encoding="utf-8")
        again = (ROOT / ".github" / "workflows" / "demos-publish.yml").read_text(encoding="utf-8")
        macos = demos[demos.index("\n  apps_macos:"):demos.index("\n  apps_windows:")] if demos.index("\n  apps_macos:") < demos.index("\n  apps_windows:") else demos[demos.index("\n  apps_macos:"):]
        fetch = macos.index('speech_engine.py fetch --out speech-out --columns "$DEMO_LEG" --apps "$DEMO_APPS"')
        self.assertLess(fetch, macos.index("demo_build.py desktop"))
        self.assertIn("--speech speech-out", macos)
        for text in (demos[demos.index("\n  publish:"):], again):
            fetch, pack = text.index('speech_engine.py fetch --out demo-speech --columns "linux windows"'), text.index("demo_publish.py assemble")
            check, up = text.index("speech_engine.py assets release-assets"), text.index("Upload them to the release")
            self.assertTrue(fetch < pack < check < up)
            self.assertIn("--speech demo-speech", text)


if __name__ == "__main__":
    unittest.main()
