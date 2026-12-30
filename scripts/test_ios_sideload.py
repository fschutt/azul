"""Tests of scripts/ios/sideload.sh with stand-ins for Apple's programs (no Xcode, no phone, no keychain): what it signs, in which order,
and that no failed step is reported as an installed app. Linux only: on a Mac a forgotten stand-in would be the real program."""
import hashlib
import os
import pathlib
import plistlib
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipfile

SCRIPT = pathlib.Path(__file__).resolve().parent / "ios" / "sideload.sh"
SHA1 = "0123456789ABCDEF0123456789ABCDEF01234567"
PROFILE = {"ExpirationDate": "2026-12-29", "Entitlements": {
    "application-identifier": "TEAM123456.*", "keychain-access-groups": ["TEAM123456.*", "com.apple.token"], "get-task-allow": True}}

# One program for all names: it writes its call down, fails when the file `fail` names a part of the call, else does the little that the
# script needs of it.
STAND_IN = r'''#!{python} -I
import json, os, pathlib, plistlib, shutil, sys, zipfile
here = pathlib.Path(__file__).parent
name, args = os.path.basename(sys.argv[0]), sys.argv[1:]
call = name + " " + " ".join(args)
with open(here / "calls", "a") as f:
    f.write(call + "\n")
fail = here / "fail"
if fail.exists() and fail.read_text() in call:
    print("error: refused", file=sys.stderr)
    sys.exit(1)
after = lambda flag: args[args.index(flag) + 1]
if name == "xcodebuild" and args == ["-version"]:
    print("Xcode 26.3\nBuild version 17C529")
elif name == "xcodebuild":
    app = pathlib.Path(after("-derivedDataPath"), "Build/Products/Debug-iphoneos/Stub.app")
    app.mkdir(parents=True)
    shutil.copy(here / "profile", app / "embedded.mobileprovision")
elif name == "security" and args[0] == "find-identity":
    print('  1) {sha1} "Apple Development: a@b.c (QQQQQQQQQQ)"\n     1 valid identities found')
elif name == "security" and args[0] == "find-certificate":
    print((here / "cert.pem").read_text())
elif name == "security" and args[:2] == ["cms", "-D"]:
    sys.stdout.write(pathlib.Path(after("-i")).read_text())
elif name == "xcrun" and args[:3] == ["devicectl", "list", "devices"]:
    phone = {"identifier": "X", "hardwareProperties": {"platform": "iOS", "udid": "PHONE"}, "connectionProperties": {"transportType": "wired"}}
    pathlib.Path(after("--json-output")).write_text(json.dumps({"result": {"devices": [phone]}}))
elif name == "ditto":
    zipfile.ZipFile(args[2]).extractall(args[3])
elif name == "codesign" and "--entitlements" in args:
    shutil.copy(after("--entitlements"), here / "signed-entitlements")
    shutil.copy(pathlib.Path(args[-1], "Info.plist"), here / "signed-plist")
elif name == "xcrun" and args[:4] == ["devicectl", "device", "install", "app"]:
    shutil.copy(pathlib.Path(args[-1], "Info.plist"), here / "installed-plist")
elif name == "plutil" and args[0] == "-replace":
    plist = pathlib.Path(args[-1])
    data = plistlib.loads(plist.read_bytes())
    data[args[1]] = args[args.index("-string") + 1]
    plist.write_bytes(plistlib.dumps(data))
elif name == "plutil" and args[0] == "-extract":
    print(plistlib.loads(pathlib.Path(args[-1]).read_bytes())[args[1]])
elif name == "curl":
    shutil.copy(here / "release.zip", after("-o"))
'''


@unittest.skipIf(sys.platform == "darwin", "Linux only")
class Sideload(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.d = pathlib.Path(folder.name)
        text = STAND_IN.replace("{python}", sys.executable).replace("{sha1}", SHA1)
        for name in ("xcodebuild", "security", "xcrun", "ditto", "codesign", "plutil", "curl"):
            (self.d / name).write_text(text)
            (self.d / name).chmod(0o700)
        (self.d / "profile").write_bytes(plistlib.dumps(PROFILE))
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", os.devnull, "-out", str(self.d / "cert.pem"),
                        "-subj", "/CN=Apple Development: a@b.c (QQQQQQQQQQ)/OU=TEAM123456/O=A"], capture_output=True, check=True)
        self.zip = self.d / "release.zip"
        with zipfile.ZipFile(self.zip, "w") as z:
            z.writestr("AzMail.app/Info.plist", plistlib.dumps({"CFBundleIdentifier": "com.azul.AzMail", "CFBundleExecutable": "AzMail"}))
            z.writestr("AzMail.app/Frameworks/libone.dylib", "x")
        # the script beside a list of its own, because the stand-in for the download gives this zip
        self.script = self.d / "ios" / SCRIPT.name
        self.script.parent.mkdir()
        shutil.copy(SCRIPT, self.script)
        self.list_builds(hashlib.sha256(self.zip.read_bytes()).hexdigest())

    def list_builds(self, digest):
        (self.script.parent / "builds.txt").write_text(f"# a list\n0.2.0 AzMail {digest}\n0.2.0 AzNothing {digest}\n")

    def run_it(self, *args, fail=None):
        (self.d / "fail").unlink(missing_ok=True)
        (self.d / "calls").write_text("")
        if fail:
            (self.d / "fail").write_text(fail)
        done = subprocess.run(["bash", str(self.script), *map(str, args)], capture_output=True, text=True, timeout=60, check=False,
                              env={"PATH": f"{self.d}:{os.environ['PATH']}", "HOME": str(self.d)})
        return done.returncode, done.stdout + done.stderr, (self.d / "calls").read_text().splitlines()

    def test_an_app_is_signed_inside_out_for_itself_and_installed(self):
        code, said, calls = self.run_it(self.zip)
        self.assertEqual(code, 0, said)
        self.assertIn("AzMail: on the phone as io.azlin.side.mail until 2026-12-29", said)
        self.assertIn("team TEAM123456", said)
        steps = [c for c in calls if c.startswith("codesign") or " install app " in c]
        self.assertIn("libone.dylib", steps[0])
        self.assertTrue(steps[1].endswith("AzMail.app") and "--entitlements" in steps[1] and f"--sign {SHA1}" in steps[1], steps[1])
        self.assertIn("--verify", steps[2])
        self.assertIn("devicectl device install app --device PHONE", steps[3])
        self.assertEqual(plistlib.loads((self.d / "signed-plist").read_bytes()),
                         {"CFBundleIdentifier": "io.azlin.side.mail", "CFBundleExecutable": "AzMail"})
        self.assertEqual((self.d / "installed-plist").read_bytes(), (self.d / "signed-plist").read_bytes(), "changed after signing")
        self.assertTrue(next(c for c in calls if "process launch" in c).endswith("--device PHONE io.azlin.side.mail"))
        built = next(c for c in calls if "-scheme Stub" in c)
        self.assertIn("PRODUCT_BUNDLE_IDENTIFIER=io.azlin.side.mail DEVELOPMENT_TEAM=TEAM123456", built)
        signed = plistlib.loads((self.d / "signed-entitlements").read_bytes())
        self.assertEqual(signed, {"application-identifier": "TEAM123456.io.azlin.side.mail", "get-task-allow": True,
                                  "keychain-access-groups": ["TEAM123456.io.azlin.side.mail", "com.apple.token"]})

    def test_a_step_that_fails_is_never_an_installed_app(self):
        for step in ("-scheme Stub", "security cms", "plutil -replace", "libone.dylib", "--entitlements", "--verify", "device install app"):
            code, said, _ = self.run_it(self.zip, fail=step)
            self.assertEqual(code, 1, f"{step}: {said}")
            self.assertNotIn("on the phone", said, step)
            self.assertIn("not installed", said, step)

    def test_a_start_the_phone_refuses_is_an_installed_app_with_a_hint(self):
        code, said, _ = self.run_it(self.zip, fail="process launch")
        self.assertEqual(code, 0, said)
        self.assertIn("VPN & Device Management", said)

    def test_an_app_that_is_not_there_does_not_stop_the_next_one(self):
        code, said, calls = self.run_it("AzNothing", "AzMail", fail="AzNothing-ios-device")
        self.assertEqual(code, 1)
        self.assertIn("AzNothing: not installed", said)
        self.assertIn("AzMail: on the phone", said)
        self.assertTrue(any("releases/download/" in c and c.endswith("AzMail-ios-device.app.zip") for c in calls))

    def test_a_download_that_was_changed_is_not_signed(self):
        self.list_builds("0" * 64)
        code, said, calls = self.run_it("AzMail")
        self.assertEqual(code, 1, said)
        self.assertIn("is not the file of the release", said)
        self.assertFalse(any(c.startswith("codesign") or " install app " in c for c in calls), calls)

    def test_an_app_without_a_checksum_is_not_fetched(self):
        code, said, calls = self.run_it("AzNotes")
        self.assertEqual(code, 1, said)
        self.assertIn("has no checksum for AzNotes", said)
        self.assertFalse(any(c.startswith("curl") for c in calls), calls)

    def test_the_list_of_builds_has_one_checksum_for_each_app(self):
        rows = [line.split() for line in (SCRIPT.parent / "builds.txt").read_text().splitlines() if not line.startswith("#")]
        self.assertTrue(rows)
        self.assertTrue(all(len(row) == 3 and len(row[2]) == 64 and set(row[2]) <= set("0123456789abcdef") for row in rows), rows)
        self.assertEqual(len({tuple(row[:2]) for row in rows}), len(rows))

    def test_what_is_missing_is_said_and_nothing_is_signed(self):
        for fail, word in (("xcodebuild -version", "MISSING xcode"), ("find-identity", "MISSING certificate"), ("list devices", "MISSING iphone")):
            code, said, calls = self.run_it(self.zip, fail=fail)
            self.assertEqual(code, 1, said)
            self.assertIn(word, said)
            self.assertFalse(any(c.startswith("codesign") for c in calls), calls)

    def test_a_name_that_is_no_app_and_no_file_is_refused(self):
        self.assertEqual(self.run_it("../x")[0], 2)
        code, said, _ = self.run_it()
        self.assertEqual(code, 2)
        self.assertIn("Developer Mode", said)
        self.assertNotIn("pipefail", said)


if __name__ == "__main__":
    unittest.main()
