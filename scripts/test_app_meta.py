#!/usr/bin/env python3
"""Tests of the identity of the apps: the reader of app.toml (app_meta.py), its check (app_meta_check.py), the pictures (app_icons.py) and
the packer (app_bundle.py).

    python3 scripts/test_app_meta.py            (Python 3.11+, standard library only; no SVG renderer is needed)
"""
import contextlib
import copy
import io
import os
import pathlib
import plistlib
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest import mock
from xml.etree import ElementTree

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import app_bundle  # noqa: E402
import app_icons  # noqa: E402
import app_meta  # noqa: E402
import app_meta_check  # noqa: E402
import demo_apps  # noqa: E402
import icon_fixture  # noqa: E402

ROOT = app_meta.ROOT
# one app per kind: a desktop app with file types, a phone app with every prompt, an app without any capability, a QA app, a hidden one
SAMPLES = ("AzReview", "AzMeet", "AzCalculator", "AzSelfTest", "AzTerm", "AzShow")


def changed(meta, **tables):
    data = copy.deepcopy(meta.data)
    for key, value in tables.items():
        data[key] = {**data[key], **value} if isinstance(value, dict) else value
    return app_meta.AppMeta(data, meta.common, meta.path)


class WithIcons(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.folder = tempfile.TemporaryDirectory()
        cls.icons = icon_fixture.write(cls.folder.name, SAMPLES)

    @classmethod
    def tearDownClass(cls):
        cls.folder.cleanup()


class LoaderTest(unittest.TestCase):
    def test_every_app_of_the_build_list_has_its_own_id(self):
        m = demo_apps.load()
        apps = m["app"] + m["qa_app"] + m.get("cut_app", [])
        ids = {a["package"]: app_meta.of(a["package"]).id for a in apps}
        self.assertEqual(len(set(ids.values())), len(apps))
        for package, app_id in ids.items():
            self.assertRegex(app_id, r"^io\.azlin\.[a-z0-9]+$", package)
        self.assertEqual((ids["AzNotes"], ids["AzWriter"], ids["AzCompanion"]), ("io.azlin.notes", "io.azlin.docs", "io.azlin.companion"))

    def test_an_app_is_found_by_its_package_its_slug_and_its_folder(self):
        for word in ("AzNotes", "notes", "apps/notes", "apps/notes/", str(ROOT / "apps" / "notes")):
            self.assertEqual(app_meta.find(word).package, "AzNotes", word)
        with self.assertRaises(app_meta.MetaError):
            app_meta.find("AzNothing")

    def test_a_wrong_slug_an_old_id_and_a_missing_german_name_stop_a_build(self):
        notes = app_meta.of("AzNotes")
        self.assertIn("slug 'No-tes'", " ".join(app_meta.build_problems(changed(notes, app={"slug": "No-tes"}))))
        old = app_meta.build_problems(changed(notes, app={"bundle_id": "com.azul.AzNotes"}))
        self.assertEqual(old, ["bundle_id 'com.azul.AzNotes' is not 'io.azlin.notes'"])
        self.assertEqual(app_meta.build_problems(changed(notes, name={"de": ""})), ["name.de is missing"])
        with mock.patch.object(app_meta, "load", lambda root=ROOT: {"AzNotes": changed(notes, app={"slug": "other"})}):
            with self.assertRaises(app_meta.MetaError):
                app_meta.of("AzNotes")

    def test_a_file_that_is_no_toml_or_far_too_large_is_an_error_with_its_name(self):
        with tempfile.TemporaryDirectory() as d:
            path = pathlib.Path(d) / "app.toml"
            for text in ("a = [", "#" * (app_meta.MAX_FILE + 1)):
                path.write_text(text)
                with self.assertRaises(app_meta.MetaError) as caught:
                    app_meta.read_toml(path)
                self.assertIn("app.toml", str(caught.exception))


class CheckTest(unittest.TestCase):
    """app_meta_check.py over a copy of two apps."""

    def tree(self, d):
        root = pathlib.Path(d)
        for folder in ("apps/notes", "apps/maps"):
            (root / folder).mkdir(parents=True)
            for name in ("app.toml", "icon.svg", "icon.png"):
                shutil.copy(ROOT / folder / name, root / folder / name)
        shutil.copy(ROOT / app_meta.COMMON, root / app_meta.COMMON)
        return root

    def check(self, edit):
        with tempfile.TemporaryDirectory() as d:
            root = self.tree(d)
            edit(root)
            return [f"{rel}: {text}" for rel, text in app_meta_check.problems(root)]

    def replace(self, root, old, new, name="apps/notes/app.toml"):
        path = root / name
        text = path.read_text(encoding="utf-8")
        self.assertIn(old, text)
        path.write_text(text.replace(old, new), encoding="utf-8")

    def test_the_tree_has_no_problem(self):
        self.assertEqual(app_meta_check.problems(), [])
        self.assertEqual(self.check(lambda root: None), [])

    def test_each_thing_that_is_wrong_is_named(self):
        cases = {
            "icon.svg is missing": lambda r: (r / "apps/notes/icon.svg").unlink(),
            "icon.png is missing": lambda r: (r / "apps/notes/icon.png").unlink(),
            "icon.png is of another icon.svg": lambda r: self.replace(r, "<defs>", "<defs><!-- a new drawing -->", "apps/notes/icon.svg"),
            "'com.azul.AzNotes' is not 'io.azlin.notes'": lambda r: self.replace(r, "io.azlin.notes", "com.azul.AzNotes"),
            "line 3: org.azul.AzMaps": lambda r: self.replace(r, "schema = 1", 'schema = "org.azul.AzMaps"', "apps/maps/app.toml"),
            "slug 'notes' is also used by apps/maps/app.toml": lambda r: self.replace(r, 'slug = "maps"', 'slug = "notes"', "apps/maps/app.toml"),
            "name.de is missing": lambda r: self.replace(r, 'de = "Azlin Notizen"', 'de = ""'),
            "name.de is 41 characters": lambda r: self.replace(r, 'de = "Azlin Notizen"', f'de = "Azlin {"ü" * 35}"'),
            "purpose.de is missing": lambda r: self.replace(r, "Ihr Standort wird auf der Karte gezeigt, solange die App geöffnet ist.", "", "apps/maps/app.toml"),
            "does not parse": lambda r: (r / "apps/notes/app.toml").write_text("["),
        }
        for expected, edit in cases.items():
            found = self.check(edit)
            self.assertTrue(any(expected in f for f in found), (expected, found))

    def test_a_script_that_starts_an_app_by_an_old_id_is_a_problem(self):
        def edit(root):
            (root / "scripts/ci").mkdir(parents=True)
            (root / "scripts/ci/x.sh").write_text("adb shell am start -n com.azul.AzNotes/com.azul.app.AzulActivity\n")
            (root / "scripts/ci/test_x.py").write_text("com.azul.AzNotes\n")
        self.assertEqual(self.check(edit), ["scripts/ci/x.sh: line 1: com.azul.AzNotes (app_meta.py has the id of today)"])

    def test_a_program_that_types_its_id_or_names_none_is_a_problem(self):
        def source(text):
            def edit(root):
                (root / "apps/notes/src").mkdir()
                (root / "apps/notes/src/lib.rs").write_text(text)
            return self.check(edit)
        self.assertEqual(source("fn f() { azlin_app_identity::this_app!().create_app(d, c) }"), [])
        self.assertIn("does not start through", source("fn f() { App::create(d, c) }")[0])
        self.assertIn("src/lib.rs types an app id", source('fn f() { c.with_app_id("io.azlin.notes") }')[0])

    def test_an_old_id_in_the_build_list_is_a_problem(self):
        def edit(root):
            (root / "scripts").mkdir()
            (root / "scripts/demo_apps.toml").write_text('bundle_id = "com.azul.AzNotes"\n')
        self.assertEqual(self.check(edit), ["scripts/demo_apps.toml: line 1: com.azul.AzNotes (an app of ours is io.azlin.<slug>)"])


class TextTest(unittest.TestCase):
    def test_android_strings_carry_umlauts_and_escape_what_the_compiler_reads(self):
        show = changed(app_meta.of("AzShow"), name={"en": "Tom & \"Jerry's\" <1>", "de": "Azlin Präsentationen"})
        files = app_meta.android_strings(show)
        self.assertEqual(sorted(files), ["values-de/strings.xml", "values/strings.xml"])
        self.assertEqual(ElementTree.fromstring(files["values-de/strings.xml"].encode()).find("string").text, "Azlin Präsentationen")
        self.assertIn("Tom &amp; \\\"Jerry\\'s\\\" &lt;1&gt;", files["values/strings.xml"])
        self.assertEqual(app_meta.android_text("@home"), "\\@home")

    def test_the_strings_file_of_apple_escapes_quotes(self):
        text = app_meta.info_strings(changed(app_meta.of("AzShow"), name={"de": 'a "b" \\ c'}), "ios", "de")
        self.assertIn('"CFBundleDisplayName" = "a \\"b\\" \\\\ c";\n', text)

    def test_the_desktop_file_has_the_id_as_icon_and_class_and_both_languages(self):
        lines = app_meta.desktop_entry(app_meta.of("AzShow"), "AzShow-linux").splitlines()
        for line in ("[Desktop Entry]", "Name=Azlin Present", "Name[de]=Azlin Präsentationen", "Icon=io.azlin.present",
                     "StartupWMClass=io.azlin.present", "Exec=AzShow-linux %U"):
            self.assertIn(line, lines)
        mime = next(line for line in lines if line.startswith("MimeType="))
        self.assertIn("application/vnd.azul.show;", mime)
        self.assertIn("MimeType=x-scheme-handler/mailto;", app_meta.desktop_entry(app_meta.of("AzMail")))
        self.assertNotIn("*/*", app_meta.desktop_entry(app_meta.of("AzSelfTest")))

    def test_the_metainfo_is_xml_with_the_id_and_the_german_name(self):
        space = "{http://www.w3.org/XML/1998/namespace}lang"
        for package in SAMPLES:
            root = ElementTree.fromstring(app_meta.metainfo(app_meta.of(package), "0.2.0", "2026-12-21"))
            self.assertEqual(root.find("id").text, app_meta.of(package).id)
            self.assertEqual({n.get(space, "en"): n.text for n in root.findall("name")}["de"], app_meta.of(package).name("de"))

    def test_a_kind_that_shares_a_key_does_not_take_the_text_of_the_kind_that_owns_it(self):
        texts = app_meta.usage_texts(app_meta.of("AzReview"), "macos")
        purposes = dict(app_meta.of("AzReview").permissions)
        self.assertEqual(texts["NSMicrophoneUsageDescription"], purposes["microphone"]["en"])
        self.assertEqual(texts["NSSpeechRecognitionUsageDescription"], purposes["speech_recognition"]["en"])


class WrittenOutTest(unittest.TestCase):
    """What the systems ask for, word by word: a table of the scripts that loses a line must not take its test along."""

    def app(self, *kinds):
        meta = app_meta.of("AzCalculator")
        return changed(meta, permission=[{"kind": k, "purpose": {"en": f"{k} in English.", "de": f"{k} auf Deutsch."}} for k in kinds])

    def test_the_android_permissions_of_each_kind(self):
        always = ["INTERNET", "ACCESS_NETWORK_STATE", "VIBRATE"]
        for kind, asked in {
            "camera": ["CAMERA"], "microphone": ["RECORD_AUDIO"], "speech_recognition": ["RECORD_AUDIO"],
            "location": ["ACCESS_FINE_LOCATION", "ACCESS_COARSE_LOCATION"], "biometric": ["USE_BIOMETRIC"],
            "local_network": ["ACCESS_WIFI_STATE", "CHANGE_WIFI_MULTICAST_STATE"], "motion": ["ACTIVITY_RECOGNITION"],
            "notifications": ["POST_NOTIFICATIONS", "RECEIVE_BOOT_COMPLETED"], "exact_alarm": ["USE_EXACT_ALARM"], "screen_capture": [],
            "background": ["WAKE_LOCK", "FOREGROUND_SERVICE", "FOREGROUND_SERVICE_SPECIAL_USE"],
        }.items():
            self.assertEqual(app_meta.android_permissions(self.app(kind)), ["android.permission." + p for p in always + asked], kind)

    def test_the_apple_keys_of_each_kind(self):
        location = ["NSLocationUsageDescription", "NSLocationWhenInUseUsageDescription"]
        for kind, ios, macos in (
            ("camera", ["NSCameraUsageDescription"], ["NSCameraUsageDescription"]),
            ("microphone", ["NSMicrophoneUsageDescription"], ["NSMicrophoneUsageDescription"]),
            ("speech_recognition", ["NSMicrophoneUsageDescription", "NSSpeechRecognitionUsageDescription"],
             ["NSMicrophoneUsageDescription", "NSSpeechRecognitionUsageDescription"]),
            ("location", location[1:], location),
            ("biometric", ["NSFaceIDUsageDescription"], []),
            ("local_network", ["NSLocalNetworkUsageDescription"], ["NSLocalNetworkUsageDescription"]),
            ("motion", ["NSMotionUsageDescription"], []),
            ("notifications", [], []), ("exact_alarm", [], []), ("screen_capture", [], []), ("background", [], []),
        ):
            for system, keys in (("ios", ios), ("macos", macos)):
                self.assertEqual(app_meta.usage_texts(self.app(kind), system, "de"), {k: f"{kind} auf Deutsch." for k in keys}, (kind, system))

    def test_the_reasons_of_the_privacy_manifest(self):
        plist = plistlib.loads(app_meta.privacy_manifest())
        self.assertEqual((plist["NSPrivacyTracking"], plist["NSPrivacyTrackingDomains"], plist["NSPrivacyCollectedDataTypes"]), (False, [], []))
        self.assertEqual({a["NSPrivacyAccessedAPIType"]: a["NSPrivacyAccessedAPITypeReasons"] for a in plist["NSPrivacyAccessedAPITypes"]}, {
            "NSPrivacyAccessedAPICategoryFileTimestamp": ["C617.1", "3B52.1"],
            "NSPrivacyAccessedAPICategorySystemBootTime": ["35F9.1"],
            "NSPrivacyAccessedAPICategoryDiskSpace": ["E174.1"],
        })


class IconTest(WithIcons):
    def test_a_png_is_read_back_as_it_was_written(self):
        rows = [bytes((x * 7 + y * 13) & 255 for x in range(40)) for y in range(10)]
        self.assertEqual(app_icons.png_read(app_icons.png_write(rows)), (10, 10, rows))
        opaque = app_icons.png_read(app_icons.png_write(rows, alpha=False))[2]
        self.assertEqual(opaque[3][:4], rows[3][:3] + b"\xff")

    def test_an_app_is_never_packed_with_a_missing_wrong_or_empty_icon(self):
        meta = app_meta.of("AzCalculator")
        with tempfile.TemporaryDirectory() as d:
            made = pathlib.Path(d) / "calculator"
            for system in app_icons.JOBS:
                shutil.copytree(pathlib.Path(self.icons) / "calculator", made)
                variant, size = min(app_icons.JOBS[system], key=lambda j: (j[1] < 32, j[1]))
                picture = made / f"{variant}-{size}.png"
                for data in (None, icon_fixture.picture(size + 1), app_icons.png_write([bytes(4 * size)] * size)):
                    if data is None:
                        picture.unlink()
                    else:
                        picture.write_bytes(data)
                    with self.assertRaises(app_icons.IconError, msg=system):
                        app_icons.icon_files(meta, system, d)
                # an empty picture of ANY variant is one too many: the layer of an adaptive icon is drawn from another part of the drawing
                for variant in {v for v, _ in app_icons.JOBS[system]}:
                    for v, z in app_icons.JOBS[system]:
                        (made / f"{v}-{z}.png").write_bytes((pathlib.Path(self.icons) / "calculator" / f"{v}-{z}.png").read_bytes())
                        if v == variant:
                            (made / f"{v}-{z}.png").write_bytes(app_icons.png_write([bytes(4 * z)] * z, alpha=v != "bleed"))
                    with self.assertRaises(app_icons.IconError, msg=(system, variant)) as caught:
                        app_icons.icon_files(meta, system, d)
                    self.assertIn("empty", str(caught.exception))
                shutil.rmtree(made)

    def test_a_computer_without_a_renderer_says_what_to_install(self):
        with mock.patch.object(app_icons, "runs", lambda cmd: False), mock.patch.object(app_icons, "CHROME", ()):
            with self.assertRaises(app_icons.IconError) as caught:
                app_icons.icon_files(app_meta.of("AzCalculator"), "macos")
        self.assertIn("rsvg-convert", str(caught.exception))

    def test_the_icon_file_of_windows_holds_every_size(self):
        data = app_icons.icon_files(app_meta.of("AzCalculator"), "windows", self.icons)["app.ico"]
        self.assertEqual(struct.unpack("<HHH", data[:6]), (0, 1, len(app_icons.ICO_SIZES)))
        for i, size in enumerate(app_icons.ICO_SIZES):
            row = data[6 + 16 * i:22 + 16 * i]
            length, at = struct.unpack("<II", row[8:])
            self.assertEqual(row[0], size % 256)
            self.assertEqual(struct.unpack(">II", data[at + 16:at + 24]), (size, size))
            self.assertLessEqual(at + length, len(data))

    def test_the_icon_file_of_macos_holds_every_size(self):
        data = app_icons.icon_files(app_meta.of("AzCalculator"), "macos", self.icons)["AppIcon.icns"]
        self.assertEqual((data[:4], struct.unpack(">I", data[4:8])[0]), (b"icns", len(data)))
        at, seen = 8, {}
        while at < len(data):
            size = struct.unpack(">I", data[at + 4:at + 8])[0]
            seen[data[at:at + 4]] = struct.unpack(">I", data[at + 24:at + 28])[0]
            at += size
        # the element types of an .icns and their pixels: 16, 32, 128, 256 and 512 points, each at one and two pixels a point
        self.assertEqual(seen, {b"icp4": 16, b"ic11": 32, b"icp5": 32, b"ic12": 64, b"ic07": 128, b"ic13": 256, b"ic08": 256, b"ic14": 512,
                                b"ic09": 512, b"ic10": 1024})

    def test_the_corners_of_an_ios_icon_are_painted(self):
        clear, red, blue = b"\0\0\0\0", b"\xff\0\0\xff", b"\0\0\xff\xff"
        rows = [clear * 12] + [clear * 2 + red * 5 + blue * 3 + clear * 2] * 10 + [clear * 12]
        filled = app_icons.fill_corners(rows)
        self.assertEqual({r[3::4] for r in filled}, {b"\xff" * 12})
        self.assertEqual((filled[5][:4], filled[0][:4]), (red, red))

    @unittest.skipUnless(shutil.which("rsvg-convert") or shutil.which("resvg"), "no SVG renderer here")
    def test_the_icon_of_every_app_can_be_drawn(self):
        tool = app_icons.rasterizer()
        for meta in app_meta.load().values():
            app_icons.render(meta, [("full", 64), ("bleed", 120)], tool=tool)


class BundleTest(WithIcons):
    def program(self, d):
        path = pathlib.Path(d) / "program"
        path.write_bytes(b"a program")
        return path

    def test_a_macos_app_has_the_id_both_names_and_the_icon(self):
        with tempfile.TemporaryDirectory() as d:
            app = app_bundle.macos_app(app_meta.of("AzShow"), self.program(d), d, version="0.2.0", build="9", icons=self.icons, sign=False)
            self.assertEqual(app.name, "Azlin Present.app")
            plist = plistlib.loads((app / "Contents/Info.plist").read_bytes())
            self.assertEqual((plist["CFBundleIdentifier"], plist["CFBundleDisplayName"], plist["CFBundleVersion"]), ("io.azlin.present", "Azlin Present", "9"))
            self.assertTrue((app / "Contents/Resources" / (plist["CFBundleIconFile"] + ".icns")).is_file())
            german = (app / "Contents/Resources/de.lproj/InfoPlist.strings").read_text(encoding="utf-8")
            self.assertIn('"CFBundleDisplayName" = "Azlin Präsentationen";', german)
            packed = pathlib.Path(d) / "x.tar.gz"
            app_bundle.pack_app(app, packed)
            with tarfile.open(packed) as t:
                self.assertEqual(t.getmember("Azlin Present.app/Contents/MacOS/AzShow").mode, 0o755)

    def test_only_an_app_of_ours_is_replaced(self):
        with tempfile.TemporaryDirectory() as d:
            make = lambda: app_bundle.macos_app(app_meta.of("AzShow"), self.program(d), d, version="0.2.0", icons=self.icons, sign=False)
            app = make()
            (app / "old").write_text("x")
            self.assertFalse((make() / "old").exists())
            (app / "Contents" / "Info.plist").write_bytes(plistlib.dumps({"CFBundleIdentifier": "org.example.other"}))
            (app / "letter").write_text("x")
            with self.assertRaises(app_meta.MetaError):
                make()
            self.assertEqual((app / "letter").read_text(), "x")

    def test_a_missing_icon_leaves_no_macos_app(self):
        with tempfile.TemporaryDirectory() as d:
            with self.assertRaises(app_icons.IconError):
                app_bundle.macos_app(app_meta.of("AzShow"), self.program(d), d, icons=d, sign=False)
            self.assertEqual([p.name for p in pathlib.Path(d).iterdir()], ["program"])

    @unittest.skipUnless(shutil.which("codesign"), "codesign is on a Mac only")
    def test_a_macos_app_is_signed_with_its_library(self):
        with tempfile.TemporaryDirectory() as d:
            program = shutil.copy("/usr/bin/true", d)
            app = app_bundle.macos_app(app_meta.of("AzMeet"), program, d, [("/usr/bin/true", "libx.dylib")], icons=self.icons)
            said = subprocess.run(["codesign", "-dv", str(app)], capture_output=True, text=True).stderr
            self.assertIn("Identifier=io.azlin.meet", said)

    def test_the_linux_files_are_named_by_the_id(self):
        files = app_bundle.linux_files(app_meta.of("AzShow"), "AzShow-linux", "0.2.0", self.icons)
        self.assertIn("share/applications/io.azlin.present.desktop", files)
        self.assertIn("share/icons/hicolor/scalable/apps/io.azlin.present.svg", files)
        self.assertIn("share/icons/hicolor/48x48/apps/io.azlin.present.png", files)
        self.assertRegex(files["share/metainfo/io.azlin.present.metainfo.xml"].decode("utf-8"), r'<release version="0\.2\.0" date="20\d\d-\d\d-\d\d"/>')

    def resources(self, data):
        """[(type, name, language, bytes)] of a .res file."""
        at, out = 0, []
        while at < len(data):
            size, head = struct.unpack("<II", data[at:at + 8])
            _, kind, _, name = struct.unpack("<HHHH", data[at + 8:at + 16])
            out.append((kind, name, struct.unpack("<H", data[at + 22:at + 24])[0], data[at + head:at + head + size]))
            at += head + size + (-size % 4)
        self.assertEqual(at, len(data))
        return out

    def test_a_windows_program_carries_its_icon_and_its_names(self):
        found = self.resources(app_bundle.windows_res(app_meta.of("AzShow"), "0.2.0", "77", self.icons))
        self.assertEqual(found[0], (0, 0, 0, b""))
        icons = [r for r in found if r[0] == app_bundle.RT_ICON]
        group = next(r for r in found if r[0] == app_bundle.RT_GROUP_ICON)
        self.assertEqual((group[1], struct.unpack("<H", group[3][4:6])[0]), (1, len(icons)))
        for i, icon in enumerate(icons):
            row = group[3][6 + 14 * i:20 + 14 * i]
            self.assertEqual(struct.unpack("<IH", row[8:]), (len(icon[3]), icon[1]))
        versions = {lang: data for kind, _, lang, data in found if kind == app_bundle.RT_VERSION}
        self.assertEqual(sorted(versions), [0x0407, 0x0409])
        self.assertIn("Azlin Präsentationen".encode("utf-16-le"), versions[0x0407])
        for data in versions.values():
            self.assertEqual(struct.unpack("<H", data[:2])[0], len(data))
            # one string of the block, read the way Windows does: its length, its value length in characters with the NUL, "text", key, value
            key = "ProductVersion".encode("utf-16-le") + b"\0\0"
            at = data.index(key) - 6
            length, value_length, is_text = struct.unpack("<HHH", data[at:at + 6])
            value = at + 6 + len(key) + (-(6 + len(key)) % 4)
            self.assertEqual((is_text, value_length), (1, len("0.2.0") + 1))
            self.assertEqual(data[value:value + 2 * value_length].decode("utf-16-le"), "0.2.0\0")
            self.assertEqual(length, value + 2 * value_length - at)
            self.assertEqual(struct.unpack("<II", data[48:56]), (0 << 16 | 2, 0 << 16 | 77))

    def test_the_command_line_says_what_is_wrong(self):
        with contextlib.redirect_stderr(io.StringIO()) as said, tempfile.TemporaryDirectory() as d, \
                mock.patch.dict(os.environ, {"AZ_APP_ICONS": d}):
            self.assertEqual(app_bundle.main(["linux", "AzNothing", d]), 1)
            self.assertEqual(app_bundle.main(["windows", "AzShow", str(pathlib.Path(d) / "x.res")]), 1)
        self.assertIn("AzNothing", said.getvalue())
        self.assertIn("app_icons.py build", said.getvalue())


if __name__ == "__main__":
    unittest.main()
