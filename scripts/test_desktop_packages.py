#!/usr/bin/env python3
"""Tests of the packages for macOS and Windows: app_bundle.py (signing), mac_dmg.py, mac_sign.py, ds_store.py, appx_manifest.py, msix_pack.py,
winget_manifest.py and offered.py, for every app that is offered.

    test_desktop_packages.py [--schemas <folder>]      the folder that scripts/windows_schemas.py fetch has filled

No tool of Apple or Microsoft runs: codesign, xcrun, spctl, ditto and hdiutil are small programs that write down how they were called. The pictures
come from icon_fixture.py.
"""
import hashlib
import io
import json
import os
import pathlib
import plistlib
import re
import shutil
import sys
import tarfile
import tempfile
import unittest
import zipfile
import zlib
from unittest import mock
from xml.etree import ElementTree

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import app_bundle  # noqa: E402
import app_icons  # noqa: E402
import app_meta  # noqa: E402
import appx_manifest  # noqa: E402
import demo_apps  # noqa: E402
import demo_publish  # noqa: E402
import desktop_packages  # noqa: E402
import ds_store  # noqa: E402
import icon_fixture  # noqa: E402
import mac_dmg  # noqa: E402
import mac_sign  # noqa: E402
import msix_pack  # noqa: E402
import offered  # noqa: E402
import windows_schemas  # noqa: E402
import winget_manifest  # noqa: E402

PUBLISHER = "CN=Felix Schütt, O=Azlin, C=DE"
# What a signature holds of the name in its certificate: the identifier of CN, UTF-8, the length, the name.
P7X = b"PKCX..\x06\x03\x55\x04\x03\x0c\x0d" + "Felix Schütt".encode()
IDENTITY = "Developer ID Application: Felix Schütt (ABCDE12345)"
SCHEMAS = None
FOUNDATION, UAP = "{http://schemas.microsoft.com/appx/manifest/foundation/windows10}", "{http://schemas.microsoft.com/appx/manifest/uap/windows10}"
MACHO = b"\xcf\xfa\xed\xfe" + bytes(range(256)) * 40

# One program under every name. FAKE_LOG gets a line of JSON for each call; FAKE_FAIL names what goes wrong.
FAKE = """#!{python}
import json, os, pathlib, shutil, sys
name, args, fail = pathlib.Path(sys.argv[0]).name, sys.argv[1:], os.environ.get("FAKE_FAIL", "")
row = {{"name": name, "args": args}}
if "--entitlements" in args:
    row["entitlements"] = pathlib.Path(args[args.index("--entitlements") + 1]).read_text()
with open(os.environ["FAKE_LOG"], "a") as log:
    log.write(json.dumps(row) + "\\n")
if name == "ditto":
    pathlib.Path(args[-1]).write_text("zip")
if name == "xcrun" and args[:2] == ["notarytool", "submit"]:
    refused = fail == "apple" or fail == "apple-image" and args[2].endswith(".dmg")
    print(json.dumps({{"id": "1-2-3", "status": "Invalid" if refused else "Accepted"}}))
if name == "xcrun" and args[:2] == ["notarytool", "log"]:
    print("The signature does not include a secure timestamp.")
if fail == "mark" and args[:2] == ["stapler", "staple"] and args[2].endswith(".app"):
    (pathlib.Path(args[2]) / "Contents" / "CodeResources").write_text("ticket")
if name == "spctl":
    print("accepted\\nsource=" + ("Developer ID" if fail == "spctl-source" else "Notarized Developer ID"), file=sys.stderr)
if name == "hdiutil" and args[0] == "create":
    shutil.copytree(args[args.index("-srcfolder") + 1], args[-1] + ".content", symlinks=True)
    if fail == "image":
        next(pathlib.Path(args[-1] + ".content").rglob("Info.plist")).write_text("other")
    pathlib.Path(args[-1]).write_text("dmg")
if name == "hdiutil" and args[0] == "attach":
    shutil.copytree(args[-1] + ".content", args[args.index("-mountpoint") + 1], symlinks=True, dirs_exist_ok=True)
if fail == name == "codesign":
    print("no such certificate", file=sys.stderr)
sys.exit(1 if fail == name else 0)
"""


def app_of(package):
    return app_meta.of(package)


class Base(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.shared = tempfile.TemporaryDirectory(prefix="desktop-packages-")
        cls.icons = icon_fixture.write(pathlib.Path(cls.shared.name) / "icons", offered.desktop())

    @classmethod
    def tearDownClass(cls):
        cls.shared.cleanup()

    def setUp(self):
        self.work = tempfile.TemporaryDirectory(prefix="desktop-package-")
        self.addCleanup(self.work.cleanup)
        self.dir = pathlib.Path(self.work.name)

    def refused(self, kind, words, call, *args, **more):
        with self.assertRaises(kind) as e:
            call(*args, **more)
        self.assertIn(words, str(e.exception))


class MacBase(Base):
    def setUp(self):
        super().setUp()
        self.log = self.dir / "log"
        self.log.write_text("")
        tools = self.dir / "tools"
        tools.mkdir()
        for name in ("codesign", "xcrun", "spctl", "ditto", "hdiutil"):
            (tools / name).write_text(FAKE.format(python=sys.executable))
            (tools / name).chmod(0o755)
        # only the stand-ins: a call of a real tool would fail
        change = mock.patch.dict(os.environ, {"PATH": str(tools), "FAKE_LOG": str(self.log), "FAKE_FAIL": ""})
        change.start()
        self.addCleanup(change.stop)

    def calls(self, name=None):
        rows = [json.loads(line) for line in self.log.read_text().splitlines()]
        return [r for r in rows if name in (None, r["name"])]

    def app(self, package, libs=("libazul.dylib",), **more):
        program = self.dir / "program"
        program.write_bytes(MACHO + package.encode())
        files = []
        for name in libs:
            (self.dir / name).write_bytes(MACHO + name.encode())
            files.append((self.dir / name, name))
        out = self.dir / "out"
        out.mkdir(exist_ok=True)
        return app_bundle.macos_app(app_of(package), program, out, files, version="0.3.0", icons=self.icons, **more)


class Mac(MacBase):
    def test_the_apps_carry_what_app_toml_says(self):
        for package in offered.desktop():
            meta = app_of(package)
            app = self.app(package, sign=False)
            info = plistlib.loads((app / "Contents" / "Info.plist").read_bytes())
            self.assertEqual((app.name, info["CFBundleIdentifier"], info["CFBundleShortVersionString"], info["CFBundleExecutable"]),
                             (f"{meta.name()}.app", meta.id, "0.3.0", package))
            self.assertEqual((app / "Contents" / "Resources" / f"{info['CFBundleIconFile']}.icns").read_bytes()[:4], b"icns", package)

    def test_ad_hoc_without_an_identity(self):
        app = self.app("AzMeet")
        rows = [r["args"] for r in self.calls("codesign")]
        self.assertEqual([r[:3] for r in rows], [["--force", "--sign", "-"], ["--force", "--sign", "-"], ["--verify", "--strict", str(app)]])
        self.assertTrue(rows[0][-1].endswith("libazul.dylib"))
        self.assertEqual(rows[1][-1], str(app))

    def test_with_an_identity_inside_out_and_hardened(self):
        app = self.app("AzMeet", identity=IDENTITY)
        library, bundle, verify = self.calls("codesign")
        for row in (library, bundle):
            self.assertEqual(row["args"][:6], ["--force", "--options", "runtime", "--timestamp", "--sign", IDENTITY])
        self.assertNotIn("entitlements", library)
        self.assertEqual(plistlib.loads(bundle["entitlements"].encode()),
                         {"com.apple.security.device.camera": True, "com.apple.security.device.audio-input": True})
        self.assertEqual((bundle["args"][-1], verify["args"][0]), (str(app), "--verify"))

    def profile(self, app_id, groups):
        """A provisioning profile as Apple makes it: a signed envelope around a property list."""
        file = self.dir / "app.provisionprofile"
        said = {"TeamIdentifier": ["ABCDE12345"], "Entitlements": {"com.apple.application-identifier": app_id, "keychain-access-groups": groups}}
        file.write_bytes(b"0\x82\x01" + plistlib.dumps(said) + b"\x00\x01signature")
        return file

    def test_with_a_profile_the_programs_share_the_keychain(self):
        meta = app_of("AzWorkspace")
        file = self.profile(f"ABCDE12345.{meta.id}", ["ABCDE12345.*"])
        app = self.app("AzWorkspace", identity=IDENTITY, profile=file)
        said = plistlib.loads(self.calls("codesign")[1]["entitlements"].encode())
        self.assertEqual(said["keychain-access-groups"], [f"ABCDE12345.{group}" for group in app_bundle.KEYCHAIN_GROUPS])
        self.assertEqual(said["com.apple.application-identifier"], f"ABCDE12345.{meta.id}")
        self.assertEqual((app / "Contents" / "embedded.provisionprofile").read_bytes(), file.read_bytes())

    def test_the_groups_are_the_services_of_the_keyring(self):
        places = (pathlib.Path(app_bundle.ROOT) / "libs/storage/src/keyring_places.rs").read_text(encoding="utf-8")
        self.assertEqual(app_bundle.KEYCHAIN_GROUPS, re.findall(r'Purpose::\w+ => "(io\.azlin\.\w+)"', places))

    def test_a_profile_that_would_keep_the_app_from_starting_is_refused(self):
        meta = app_of("AzWorkspace")
        for app_id, groups, words in ((f"ABCDE12345.{meta.id}", [], "keychain group"), ("ABCDE12345.org.example.other", ["ABCDE12345.*"], "is not for")):
            self.refused(app_bundle.app_meta.MetaError, words, app_bundle.macos_entitlements, meta, self.profile(app_id, groups))
        self.refused(app_bundle.app_meta.MetaError, "certificate of the team", self.app, "AzWorkspace", profile=self.profile(f"ABCDE12345.{meta.id}", ["ABCDE12345.*"]))
        self.assertNotIn("keychain-access-groups", app_bundle.macos_entitlements(meta))     # never without a profile: macOS would not start it

    def test_the_entitlements_are_the_permissions(self):
        for package in offered.desktop():
            meta = app_of(package)
            kinds = {kind for kind, _ in meta.permissions}
            keys = set(app_bundle.macos_entitlements(meta))
            self.assertEqual("com.apple.security.device.camera" in keys, "camera" in kinds, package)
            self.assertEqual("com.apple.security.device.audio-input" in keys, bool(kinds & {"microphone", "speech_recognition"}), package)
            self.assertFalse([k for k in keys if "cs." in k], package)       # nothing weakens the runtime

    def test_an_image_holds_the_app_and_the_link(self):
        app = self.app("AzNotes", sign=False)
        image = self.dir / "Azlin Notes.dmg"
        mac_dmg.make(app, image)
        content = mac_dmg.content(f"{image}.content")
        self.assertEqual(content["Applications"], "-> /Applications")
        self.assertIn(f"{app.name}/Contents/Info.plist", content)
        rows = {(n, k): v for n, k, v in ds_store.read((pathlib.Path(f"{image}.content") / ".DS_Store").read_bytes())}
        self.assertEqual({n for n, k in rows if k == "Iloc"}, {app.name, "Applications"})
        create = self.calls("hdiutil")[0]["args"]
        self.assertEqual(create[create.index("-volname") + 1], "Azlin Notes")
        attach = next(r["args"] for r in self.calls("hdiutil") if r["args"][0] == "attach")
        self.assertIn("-nobrowse", attach)
        self.assertEqual(self.calls("hdiutil")[-1]["args"][0], "detach")
        self.refused(mac_dmg.DmgError, "there already", mac_dmg.make, app, image)

    def test_an_image_with_something_else_is_refused(self):
        app = self.app("AzNotes", sign=False)
        for fail, words in (("image", "does not hold the app"), ("hdiutil", "hdiutil create")):
            with mock.patch.dict(os.environ, {"FAKE_FAIL": fail}):
                self.refused(mac_dmg.DmgError, words, mac_dmg.make, app, self.dir / f"{fail}.dmg")
            self.assertFalse((self.dir / f"{fail}.dmg").exists())
        self.refused(mac_dmg.DmgError, "is no app of macOS", mac_dmg.make, self.dir / "tools", self.dir / "x.dmg")

    def test_signed_checked_by_apple_and_stapled(self):
        app = self.app("AzMeet", libs=("libazul.dylib", "azbridge"), sign=False)
        image = self.dir / "AzMeet.dmg"
        mac_sign.sign(app_of("AzMeet"), app, image, IDENTITY, "azlin")
        names = [f"{r['name']} {r['args'][0]}" if r["name"] != "xcrun" else " ".join(r["args"][:2]) for r in self.calls()]
        self.assertEqual(names, ["codesign --force", "codesign --force", "codesign --force", "codesign --verify", "ditto -c", "notarytool submit", "stapler staple", "stapler validate",
                                 "spctl --assess", "hdiutil create", "hdiutil verify", "hdiutil attach", "hdiutil detach", "codesign --force", "notarytool submit",
                                 "stapler staple", "stapler validate", "spctl --assess"])
        signed = [pathlib.Path(r["args"][-1]).name for r in self.calls("codesign")]
        self.assertEqual(signed, ["azbridge", "libazul.dylib", app.name, app.name, image.name])
        for row in self.calls("xcrun"):
            if row["args"][1] == "submit":
                self.assertIn("--wait", row["args"])
                self.assertEqual(row["args"][row["args"].index("--keychain-profile") + 1], "azlin")

    def test_no_image_stays_when_apple_or_the_mac_says_no(self):
        for fail, words in (("apple", "secure timestamp"), ("apple-image", "did not accept"), ("spctl-source", "would warn"), ("spctl", "spctl --assess"), ("ditto", "ditto")):
            app = self.app("AzMeet", sign=False)
            image = self.dir / f"{fail}.dmg"
            with mock.patch.dict(os.environ, {"FAKE_FAIL": fail}):
                self.refused(mac_sign.SignError, words, mac_sign.sign, app_of("AzMeet"), app, image, IDENTITY, "azlin")
            self.assertFalse(image.exists(), fail)
        app = self.app("AzMeet", sign=False)
        self.refused(mac_sign.SignError, "is no Developer ID", mac_sign.sign, app_of("AzMeet"), app, self.dir / "x.dmg", "Apple Development: x", "azlin")

    def test_a_dry_run_starts_nothing(self):
        app = self.app("AzMeet", sign=False)
        with mock.patch("sys.stdout"):
            code = mac_sign.main(["AzMeet", str(app), str(self.dir / "x.dmg"), "--identity", IDENTITY, "--profile", "azlin", "--dry-run"])
        self.assertEqual((code, self.calls()), (0, []))


class WindowFile(unittest.TestCase):
    def test_what_is_written_is_read(self):
        icons = {"Azlin Notes.app": (150, 160), "Applications": (410, 160), "Ünter Grün.app": (1, 2)}
        data = ds_store.window(icons, colour=(0.5, 0.25, 1.0))
        rows = {(n, k): v for n, k, v in ds_store.read(data)}
        self.assertEqual(rows["Applications", "Iloc"][:8], (410).to_bytes(4, "big") + (160).to_bytes(4, "big"))
        self.assertEqual({n for n, k in rows if k == "Iloc"}, set(icons))
        self.assertEqual(plistlib.loads(rows[".", "icvp"])["backgroundColorGreen"], 0.25)
        self.assertEqual(data, ds_store.window(icons, colour=(0.5, 0.25, 1.0)))
        with self.assertRaises(ValueError):
            ds_store.window({f"file {i}": (1, 1) for i in range(200)})

    def test_the_free_space_is_what_no_block_uses(self):
        """The allocator splits 2 GB in halves: every byte is in one block or in one free piece, once."""
        body = ds_store.window({"a": (1, 1)})[4:]
        at = int.from_bytes(body[4:8], "big")
        root = body[at:]
        count = int.from_bytes(root[:4], "big")
        pieces = [(a & ~31, 1 << (a & 31)) for a in (int.from_bytes(root[8 + 4 * i:12 + 4 * i], "big") for i in range(count))]
        pieces.append((0, 32))
        pos = 8 + 1024 + 4 + 5 + 4
        for power in range(32):
            free = int.from_bytes(root[pos:pos + 4], "big")
            pieces += [(int.from_bytes(root[pos + 4 + 4 * i:pos + 8 + 4 * i], "big"), 1 << power) for i in range(free)]
            pos += 4 + 4 * free
        end = 0
        for start, size in sorted(pieces):
            self.assertEqual((start, start % size), (end, 0))
            end = start + size
        self.assertEqual(end, 1 << 31)


class WindowsBase(Base):
    exe = b"MZ" + bytes(range(256)) * 1000

    def package(self, package="AzNotes", publisher=PUBLISHER, version="0.3.0", **more):
        program = self.dir / "program.exe"
        program.write_bytes(self.exe)
        return msix_pack.make(app_of(package), program, publisher, version, icons=self.icons, **more)

    def written(self, data, name="a.msix"):
        path = self.dir / name
        path.write_bytes(data)
        return path


class Windows(WindowsBase):
    def test_every_app_is_packed_and_read_again(self):
        for package in offered.desktop():
            meta = app_of(package)
            path = self.written(self.package(package), f"{package}.msix")
            root = msix_pack.check(path)
            identity = root.find(f"{FOUNDATION}Identity")
            self.assertEqual((identity.get("Name"), identity.get("Publisher"), identity.get("Version"), identity.get("ProcessorArchitecture")),
                             (f"Azlin.{meta.slug.capitalize()}", PUBLISHER, "0.3.0.0", "x64"))
            self.assertEqual(root.find(f"{FOUNDATION}Properties/{FOUNDATION}DisplayName").text, meta.name())
            self.assertEqual([r.get("Language") for r in root.iter(f"{FOUNDATION}Resource")], ["en-US", "de-DE"])
            app = root.find(f"{FOUNDATION}Applications/{FOUNDATION}Application")
            self.assertEqual((app.get("Id"), app.get("Executable"), app.get("EntryPoint")), (package, f"{package}.exe", "Windows.FullTrustApplication"))
            kinds = {kind for kind, _ in meta.permissions}
            named = {c.get("Name") for c in root.find(f"{FOUNDATION}Capabilities")}
            self.assertLessEqual({"internetClient", "runFullTrust"}, named)
            for kind, capability in (("camera", "webcam"), ("microphone", "microphone"), ("location", "location"), ("local_network", "privateNetworkClientServer")):
                wanted = kind in kinds or kind == "microphone" and "speech_recognition" in kinds
                self.assertEqual(capability in named, wanted, f"{package} {kind}")
            with zipfile.ZipFile(path) as z:
                self.assertEqual(z.read(f"{package}.exe"), self.exe)
                for name, width, height in appx_manifest.TILES:
                    found = app_icons.png_read(z.read(f"Assets/{name}"))
                    self.assertEqual(found[:2], (width, height), name)
            if SCHEMAS:
                windows_schemas.check_msix(SCHEMAS, path)

    def test_the_same_input_gives_the_same_package(self):
        self.assertEqual(self.package(), self.package())

    def test_the_tile_is_the_icon(self):
        size, white = 8, b"\xff\xff\xff\xff"
        rows = [white * 4 + b"\0\0\0\0" * 4] * size
        self.assertEqual(appx_manifest.scaled(rows, 2), [white + b"\0\0\0\0"] * 2)
        self.assertEqual(appx_manifest.scaled([bytes((200, 100, 0, 255)) + bytes((9, 9, 9, 0))] * 2, 1), [bytes((200, 100, 0, 127))])

    def test_a_change_of_one_byte_is_found(self):
        data = self.package()
        path = self.written(data)
        msix_pack.check(path)
        with zipfile.ZipFile(path) as z:
            at = z.getinfo("AzNotes.exe").header_offset + 100
        broken = bytearray(data)
        broken[at] ^= 1
        with self.assertRaises((msix_pack.PackError, zipfile.BadZipFile, zlib.error)):
            msix_pack.check(self.written(bytes(broken), "b.msix"))

    def test_a_file_that_the_map_does_not_have_is_found(self):
        path = self.written(self.package())
        with zipfile.ZipFile(path, "a") as z:
            z.writestr("extra.txt", "x")
        self.refused(msix_pack.PackError, "does not name the files", msix_pack.check, path)

    def test_another_program_with_the_old_map_is_found(self):
        old = self.written(self.package())
        new = self.dir / "new.msix"
        with zipfile.ZipFile(old) as a, zipfile.ZipFile(new, "w") as b:
            for info in a.infolist():
                data = a.read(info.filename)
                b.writestr(zipfile.ZipInfo(info.filename), b"MZ" + data[2:-1] + b"!" if info.filename.endswith(".exe") else data)
        self.refused(msix_pack.PackError, "AzNotes.exe: a block has another hash", msix_pack.check, new)

    def test_refused_packages(self):
        for publisher in ("", "Felix", "CN=", "CN=a<b", "CN=a, X=b", "CN=a,O=b", "CN=a\nO=b"):
            self.refused(app_meta.MetaError, "is no subject of a certificate", self.package, publisher=publisher)
        for version in ("0.3.0-rc1", "", "0.3.0.1", "70000.0.0"):
            self.refused(app_meta.MetaError, "version of a Windows package", self.package, version=version)
        self.assertEqual(appx_manifest.four_parts("0.3", "7"), "0.3.0.7")
        good = appx_manifest.files(app_of("AzNotes"), PUBLISHER, "0.3.0", icons=self.icons)
        good["AzNotes.exe"] = self.exe
        msix_pack.pack(good)
        for change, words in (({"Grüße.txt": b"x"}, "is no name for a file"), ({"a b.txt": b"x"}, "is no name for a file"), ({"../x.txt": b"x"}, "is no name for a file"),
                              ({"aznotes.EXE": b"x"}, "one name for Windows"), ({"AppxSignature.p7x": b"x"}, "made here"), ({"a.odd": b"x"}, "no content type")):
            self.refused(msix_pack.PackError, words, msix_pack.pack, {**good, **change})
        for missing in ("Assets/Square44x44Logo.png", "Assets/StoreLogo.png", "AzNotes.exe"):
            self.refused(msix_pack.PackError, "has no such file", msix_pack.pack, {k: v for k, v in good.items() if k != missing})
        (self.dir / "script.sh").write_text("#!/bin/sh")
        self.refused(msix_pack.PackError, "is no Windows program", msix_pack.make, app_of("AzNotes"), self.dir / "script.sh", PUBLISHER, "0.3.0", icons=self.icons)

    def signer(self, body):
        path = self.dir / "signer.py"
        path.write_text("import shutil, sys, zipfile\n" + body)
        return f'"{sys.executable}" "{path}" {{in}} {{out}}'

    def test_signed_by_a_command(self):
        out = self.dir / "signed.msix"
        good = "shutil.copyfile(sys.argv[1], sys.argv[2])\nwith zipfile.ZipFile(sys.argv[2], 'a') as z: z.writestr('AppxSignature.p7x', " + repr(P7X) + ")\n"
        msix_pack.write(out, self.package(), self.signer(good))
        self.assertIn("AppxSignature.p7x", zipfile.ZipFile(out).namelist())
        other = good.replace(repr(P7X), repr(P7X.replace(b"Felix", b"Fritz")))
        for body, words in (("sys.exit(1)", "did not sign"), (other, "is not the one of CN=Felix"), ("shutil.copyfile(sys.argv[1], sys.argv[2])", "without a signature")):
            self.refused(msix_pack.PackError, words, msix_pack.write, self.dir / "no.msix", self.package(), self.signer(body))
            self.assertFalse((self.dir / "no.msix").exists())

    def test_names_in_two_languages(self):
        meta = app_of("AzTasks")
        found = appx_manifest.files(meta, PUBLISHER, "0.3.0", icons=self.icons, resources=True)
        german = ElementTree.fromstring(found["Strings/de-DE/Resources.resw"])
        self.assertEqual(german.find("data[@name='AppName']/value").text, meta.name("de"))
        self.assertIn(b"ms-resource:AppName", found["AppxManifest.xml"])
        ElementTree.fromstring(found["priconfig.xml"])
        pri = self.dir / "resources.pri"
        pri.write_bytes(b"mrm_pri2")
        with zipfile.ZipFile(self.written(self.package("AzTasks", pri=pri))) as z:
            self.assertIn("resources.pri", z.namelist())
            self.assertFalse([n for n in z.namelist() if n.startswith("Strings/") or n == "priconfig.xml"])


class Winget(WindowsBase):
    def zip_of(self, package):
        path = self.dir / f"{package}.zip"
        with zipfile.ZipFile(path, "w") as z:
            z.writestr(f"{package}.exe", self.exe)
        return path

    def test_every_app_is_packed_and_read_again(self):
        for package in offered.desktop():
            meta, archive = app_of(package), self.zip_of(package)
            found = winget_manifest.files(meta, "0.3.0", archive, f"https://azlin.io/dl/{package}.zip", date="2026-12-22")
            slug = meta.slug.capitalize()
            self.assertEqual(sorted(found), sorted(f"a/Azlin/{slug}/0.3.0/Azlin.{slug}{part}.yaml" for part in ("", ".installer", ".locale.de-DE", ".locale.en-US")))
            text = found[f"a/Azlin/{slug}/0.3.0/Azlin.{slug}.installer.yaml"]
            self.assertIn(hashlib.sha256(archive.read_bytes()).hexdigest().upper(), text)
            self.assertIn(f"RelativeFilePath: {package}.exe", text)
            self.assertIn(meta.name("de"), found[f"a/Azlin/{slug}/0.3.0/Azlin.{slug}.locale.de-DE.yaml"])
            if SCHEMAS:
                for name, content in found.items():
                    windows_schemas.check_winget(SCHEMAS, content, name)

    def test_the_family_name_is_the_one_of_windows(self):
        """Known answers: the calculator and the terminal of Microsoft."""
        self.assertEqual(winget_manifest.family_name("Microsoft.WindowsCalculator", "CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US"),
                         "Microsoft.WindowsCalculator_8wekyb3d8bbwe")
        self.assertEqual(winget_manifest.family_name("x", "CN=Microsoft Windows, O=Microsoft Corporation, L=Redmond, S=Washington, C=US"), "x_cw5n1h2txyewy")

    def test_a_package_with_a_signature(self):
        meta, path = app_of("AzNotes"), self.written(self.package())
        url = "https://azlin.io/dl/AzNotes.msix"
        self.refused(app_meta.MetaError, "is not signed", winget_manifest.files, meta, "0.3.0", msix=path, msix_url=url)
        with zipfile.ZipFile(path, "a") as z:
            z.writestr("AppxSignature.p7x", "PKCX")
        found = winget_manifest.files(meta, "0.3.0", msix=path, msix_url=url)
        text = next(v for k, v in found.items() if k.endswith("installer.yaml"))
        self.assertIn(f"SignatureSha256: {json.dumps(hashlib.sha256(b'PKCX').hexdigest().upper())}".replace('"', ""), text.replace('"', ""))
        self.assertIn(winget_manifest.family_name("Azlin.Notes", PUBLISHER), text)
        self.refused(app_meta.MetaError, "has the version 0.3.0.0, not 0.4.0", winget_manifest.files, meta, "0.4.0", msix=path, msix_url=url)
        self.refused(app_meta.MetaError, "is the package of Azlin.Notes", winget_manifest.files, app_of("AzMail"), "0.3.0", msix=path, msix_url=url)
        if SCHEMAS:
            for name, content in found.items():
                windows_schemas.check_winget(SCHEMAS, content, name)

    def test_refused_packages(self):
        meta, archive = app_of("AzNotes"), self.zip_of("AzMail")
        self.refused(app_meta.MetaError, "has no AzNotes.exe", winget_manifest.files, meta, "0.3.0", archive, "https://azlin.io/x")
        self.refused(app_meta.MetaError, "no https address", winget_manifest.files, meta, "0.3.0", archive, "http://azlin.io/x")
        self.refused(app_meta.MetaError, "no version of a release", winget_manifest.files, meta, "latest", archive, "https://azlin.io/x")

    def test_text_that_yaml_could_read_as_something_else(self):
        text = winget_manifest.yaml({"a": "no", "b": "1.0", "c": 'say "x": y', "d": ["- x", {"e": "#", "f": ["on"]}], "g": "two\nlines"})
        self.assertEqual(text, 'a: "no"\nb: "1.0"\nc: "say \\"x\\": y"\nd:\n- "- x"\n- e: "#"\n  f:\n  - "on"\ng: "two\\nlines"\n')


class Release(MacBase):
    """A folder as demo_publish.py assemble leaves it, with two offered apps and one that is kept back."""

    def setUp(self):
        super().setUp()
        self.release = self.dir / "release"
        self.release.mkdir()
        rows = []
        for package in ("AzNotes", "AzMeet", "AzClock"):
            self.archive(f"{package}-windows.exe.tar.gz", {f"{package}-windows.exe": b"MZ" + package.encode(), "speech/libx.dll": b"MZlib"})
            rows.append((f"{package}-windows.exe.tar.gz", package, "windows"))
            if package != "AzClock":
                app = self.app(package, sign=False)
                for name, column in (("macos", "macos-arm64"), ("macos-intel", "macos-intel")):
                    app_bundle.pack_app(app, self.release / f"{package}-{name}.tar.gz")
                    rows.append((f"{package}-{name}.tar.gz", package, column))
        self.rows = [{"name": n, "app": a, "column": c, "sha256": demo_publish.sha256_of(self.release / n), "size": 1} for n, a, c in rows]
        (self.release / "release-assets.json").write_text(json.dumps(self.rows))
        for change in (mock.patch.object(offered, "desktop", return_value=["AzNotes", "AzMeet"]), mock.patch.object(app_bundle, "release_version", return_value="0.3.0")):
            change.start()
            self.addCleanup(change.stop)

    def archive(self, name, files):
        with tarfile.open(self.release / name, "w:gz") as tar:
            for path, data in files.items():
                info = tarfile.TarInfo(path)
                info.size = len(data)
                tar.addfile(info, io.BytesIO(data))

    def listed(self):
        rows = {r["name"]: r for r in json.loads((self.release / "release-assets.json").read_text())}
        for name, row in rows.items():
            self.assertEqual(row["sha256"], demo_publish.sha256_of(self.release / name), name)
        return set(rows)

    def quiet(self, _):
        pass

    def test_the_packages_of_a_release(self):
        before = self.listed()
        desktop_packages.zips(self.release, say=self.quiet)
        self.assertEqual(self.listed() - before, {"AzNotes-windows.zip", "AzMeet-windows.zip"})
        with zipfile.ZipFile(self.release / "AzNotes-windows.zip") as z:
            self.assertEqual({n: z.read(n) for n in z.namelist()}, {"AzNotes.exe": b"MZAzNotes", "speech/libx.dll": b"MZlib"})
        desktop_packages.winget(self.release, "0.3.0", "https://azlin.io/dl/0.3.0/", self.dir / "winget", say=self.quiet)
        text = (self.dir / "winget/a/Azlin/Notes/0.3.0/Azlin.Notes.installer.yaml").read_text(encoding="utf-8")
        self.assertIn("InstallerUrl: https://azlin.io/dl/0.3.0/AzNotes-windows.zip", text)
        self.assertIn("ArchiveBinariesDependOnPath: true", text)       # a library lies beside the program
        self.refused(desktop_packages.PackagesError, "not 0.9.0", desktop_packages.winget, self.release, "0.9.0", "https://azlin.io/x", self.dir / "w", say=self.quiet)

    def test_the_images_and_the_signed_app_in_the_update(self):
        old = demo_publish.sha256_of(self.release / "AzMeet-macos.tar.gz")
        with mock.patch.dict(os.environ, {"FAKE_FAIL": "mark"}):
            desktop_packages.mac(self.release, IDENTITY, "azlin", say=self.quiet)
        self.assertLessEqual({"AzNotes-macos.dmg", "AzMeet-macos.dmg", "AzNotes-macos-intel.dmg", "AzMeet-macos-intel.dmg"}, self.listed())
        self.assertNotEqual(old, demo_publish.sha256_of(self.release / "AzMeet-macos.tar.gz"))
        with tarfile.open(self.release / "AzMeet-macos.tar.gz") as tar:
            self.assertIn("Azlin Meet.app/Contents/CodeResources", tar.getnames())
        calls = len(self.calls())
        desktop_packages.mac(self.release, IDENTITY, "azlin", say=self.quiet)
        self.assertEqual(len(self.calls()), calls, "what is there is not made again")

    def test_a_new_build_and_a_stop_make_the_packages_again(self):
        desktop_packages.zips(self.release, say=self.quiet)
        desktop_packages.mac(self.release, IDENTITY, "azlin", say=self.quiet)
        # stopped between the image and its row
        rows = [r for r in json.loads((self.release / "release-assets.json").read_text()) if r["name"] != "AzNotes-macos.dmg"]
        (self.release / "release-assets.json").write_text(json.dumps(rows))
        said = []
        desktop_packages.mac(self.release, IDENTITY, "azlin", say=said.append)
        self.assertEqual(said, ["AzNotes-macos.dmg"])
        self.assertIn("AzNotes-macos.dmg", self.listed())
        # another build into the same folder: assemble writes a fresh list, the old packages lie there
        self.archive("AzNotes-windows.exe.tar.gz", {"AzNotes-windows.exe": b"MZ new"})
        for row in self.rows:
            row["sha256"] = demo_publish.sha256_of(self.release / row["name"])
        (self.release / "release-assets.json").write_text(json.dumps(self.rows))
        self.refused(desktop_packages.PackagesError, "neither .zip nor .msix", desktop_packages.winget, self.release, "0.3.0", "https://azlin.io/x", self.dir / "w", say=self.quiet)
        desktop_packages.zips(self.release, say=self.quiet)
        with zipfile.ZipFile(self.release / "AzNotes-windows.zip") as z:
            self.assertEqual(z.read("AzNotes.exe"), b"MZ new")

    def test_one_app_alone_and_half_of_the_macs(self):
        desktop_packages.zips(self.release, ["AzNotes"], say=self.quiet)
        self.assertNotIn("AzMeet-windows.zip", self.listed())
        rows = [r for r in self.rows if r["name"] != "AzMeet-macos-intel.tar.gz"]
        (self.release / "release-assets.json").write_text(json.dumps(rows))
        self.refused(desktop_packages.PackagesError, "no file of AzMeet for macos-intel", desktop_packages.mac, self.release, IDENTITY, "azlin", say=self.quiet)
        desktop_packages.mac(self.release, IDENTITY, "azlin", ["AzNotes"], say=self.quiet)
        self.refused(desktop_packages.PackagesError, "not in apps/offered.toml", desktop_packages.zips, self.release, ["AzClock"], say=self.quiet)
        # what cannot be built today is said, and is no error
        apps = json.loads(json.dumps(demo_apps.load(), default=lambda _: None))
        next(a for a in apps["app"] if a["package"] == "AzMeet")["known_failing"] = {"macos-intel": "a reason"}
        said = []
        with mock.patch.object(demo_apps, "load", return_value=apps):
            desktop_packages.mac(self.release, IDENTITY, "azlin", say=said.append)
        self.assertIn("AzMeet for macos-intel: not in this release (a reason)", said)

    def test_the_reason_of_codesign_is_said(self):
        with mock.patch.dict(os.environ, {"FAKE_FAIL": "codesign"}):
            self.refused(app_meta.MetaError, "no such certificate", desktop_packages.mac, self.release, IDENTITY, "azlin")

    def test_a_refused_app_leaves_the_release_as_it_was(self):
        before, files = self.listed(), sorted(p.name for p in self.release.iterdir())
        with mock.patch.dict(os.environ, {"FAKE_FAIL": "apple"}):
            self.refused(mac_sign.SignError, "did not accept", desktop_packages.mac, self.release, IDENTITY, "azlin")
        self.assertEqual((self.listed(), sorted(p.name for p in self.release.iterdir())), (before, files))

    def test_windows_packages_and_what_is_missing(self):
        with mock.patch.dict(os.environ, {"AZ_APP_ICONS": self.icons}):
            self.refused(msix_pack.PackError, "did not sign", desktop_packages.windows, self.release, "0.3.0", PUBLISHER, f'"{sys.executable}" -c "import sys; sys.exit(1)"')
            signer = self.dir / "sign.py"
            signer.write_text("import shutil, sys, zipfile\nshutil.copyfile(sys.argv[1], sys.argv[2])\nwith zipfile.ZipFile(sys.argv[2], 'a') as z: z.writestr('AppxSignature.p7x', " + repr(P7X) + ")\n")
            desktop_packages.windows(self.release, "0.3.0", PUBLISHER, f'"{sys.executable}" "{signer}" {{in}} {{out}}', say=self.quiet)
        self.assertLessEqual({"AzNotes-windows.msix", "AzMeet-windows.msix"}, self.listed())
        with zipfile.ZipFile(self.release / "AzNotes-windows.msix") as z:
            self.assertEqual(z.read("speech/libx.dll"), b"MZlib")
        desktop_packages.winget(self.release, "0.3.0", "https://azlin.io/dl/0.3.0", self.dir / "winget", say=self.quiet)
        self.assertIn("InstallerType: msix", (self.dir / "winget/a/Azlin/Notes/0.3.0/Azlin.Notes.installer.yaml").read_text(encoding="utf-8"))
        (self.release / "AzNotes-windows.exe.tar.gz").write_bytes(b"other")
        self.refused(desktop_packages.PackagesError, "is not the file of the list", desktop_packages.zips, self.release)
        with mock.patch.object(offered, "desktop", return_value=["AzNotes", "AzTasks"]):
            self.refused(desktop_packages.PackagesError, "no file of AzTasks for windows", desktop_packages.zips, self.release)


class Schemas(Base):
    def test_a_wrong_manifest_is_refused(self):
        if not SCHEMAS:
            self.skipTest("needs --schemas")
        meta = app_of("AzMeet")
        good = appx_manifest.manifest(meta, PUBLISHER, "0.3.0")
        windows_schemas.check_manifest(SCHEMAS, good.encode())
        for old, new in (("runFullTrust", "runWithEverything!"), ('Name="webcam"', 'Name="web cam"'), ("Executable=", "Program="), ("Azlin.Meet", "Azlin Meet"), ("CN=", "XX=")):
            self.assertIn(old, good)
            self.refused(windows_schemas.SchemaError, "", windows_schemas.check_manifest, SCHEMAS, good.replace(old, new).encode())
        archive = self.dir / "a.zip"
        with zipfile.ZipFile(archive, "w") as z:
            z.writestr("AzMeet.exe", b"MZ")
        text = next(v for k, v in winget_manifest.files(meta, "0.3.0", archive, "https://azlin.io/a.zip").items() if "installer" in k)
        self.refused(windows_schemas.SchemaError, "", windows_schemas.check_winget, SCHEMAS, text.replace("InstallerType: zip", "InstallerType: archive"))


class Offered(unittest.TestCase):
    def test_the_list_and_the_apps_agree(self):
        self.assertEqual(offered.problems(), [])

    def test_an_app_in_no_list_and_a_name_without_an_app(self):
        with tempfile.TemporaryDirectory() as work:
            apps = pathlib.Path(work) / "apps"
            for path in ("app_common.toml", "offered.toml", "notes/app.toml"):
                (apps / path).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(HERE.parent / "apps" / path, apps / path)
            text = (apps / "offered.toml").read_text(encoding="utf-8")
            (apps / "offered.toml").write_text(text.replace('"AzNotes", ', ""), encoding="utf-8")
            said = "\n".join(offered.problems(work))
            self.assertIn("AzNotes", said)
            self.assertIn("AzMail", said)


if __name__ == "__main__":
    if "--schemas" in sys.argv:
        at = sys.argv.index("--schemas")
        SCHEMAS = sys.argv[at + 1]
        del sys.argv[at:at + 2]
    unittest.main()
