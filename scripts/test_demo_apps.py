#!/usr/bin/env python3
"""Tests of the demo pipeline's scripts: the manifest reader and planner (demo_apps.py), the engine gate
(demo_gate.py) and the pure parts of the builder (demo_build.py).

    python3 scripts/test_demo_apps.py            (Python 3.11+, standard library only)
"""
import argparse
import contextlib
import io
import copy
import hashlib
import json
import os
import pathlib
import plistlib
import re
import struct
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
import zipfile
from unittest import mock
from xml.etree import ElementTree

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import app_bundle  # noqa: E402
import app_icons  # noqa: E402
import app_meta  # noqa: E402
import demo_apps  # noqa: E402
import demo_build  # noqa: E402
import demo_gate  # noqa: E402
import demo_icon  # noqa: E402
import demo_publish  # noqa: E402
import demo_status_now  # noqa: E402
import icon_fixture  # noqa: E402
import release_sign  # noqa: E402
sys.path.insert(0, str(HERE / "ci"))
import azbuilder_proof  # noqa: E402
import png_compare  # noqa: E402
import release_upload  # noqa: E402
import smoke_verdict  # noqa: E402
import ui_find  # noqa: E402

_NO_SDK = mock.patch.dict(os.environ, {"ANDROID_HOME": "", "ANDROID_SDK_ROOT": ""})
RELEASE_CERTIFICATE = b"the certificate of the release key"


def plain_apk(name):
    """A small APK without a signature."""
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w") as z:
        z.writestr(zipfile.ZipInfo("AndroidManifest.xml"), name)
    return data.getvalue()


def signed_apk(name, certificate=RELEASE_CERTIFICATE):
    """A small APK that names `certificate` as its signer. The signature is made up: only a phone looks at that."""
    return release_sign.signed(plain_apk(name), certificate, b"public key", lambda text: b"signature")


def build_of(name):
    """What a run staged under this name."""
    return signed_apk(name) if name.endswith(".apk") else b"binary of " + name.encode()


def setUpModule():
    # verify_apk runs apksigner and aapt2 of the SDK's build-tools when the machine has them (ubuntu-latest has: its preflight job ran
    # them on the made-up APKs of these tests, which have no manifest and no signature, and failed twice). No test of this file is about
    # an SDK, so none sees one, wherever it is run.
    _NO_SDK.start()
    # the pictures of the apps: made up, the preflight host draws no SVG
    global _ICONS, _ICONS_VAR, _PIN
    _ICONS = tempfile.TemporaryDirectory()
    # the release key of these tests
    pin = pathlib.Path(_ICONS.name, "release_cert.sha256")
    pin.write_text(hashlib.sha256(RELEASE_CERTIFICATE).hexdigest() + "\n")
    _PIN = mock.patch.object(release_sign, "PIN", pin)
    _PIN.start()
    _ICONS_VAR = mock.patch.dict(os.environ, {"AZ_APP_ICONS": icon_fixture.write(_ICONS.name)})
    _ICONS_VAR.start()


def tearDownModule():
    _PIN.stop()
    _ICONS_VAR.stop()
    _ICONS.cleanup()
    _NO_SDK.stop()


def cargo_json(*artifacts):
    """A cargo JSON stream: each artifact is (package_id, features, kind, executable)."""
    lines = []
    for pid, features, kind, exe in artifacts:
        lines.append(json.dumps({
            "reason": "compiler-artifact", "package_id": pid, "features": features,
            "target": {"kind": [kind], "name": "x"}, "executable": exe, "filenames": [exe] if exe else [],
        }))
    lines.append(json.dumps({"reason": "build-finished", "success": True}))
    return "\n".join(lines) + "\n"


# What `python3 scripts/demo_apps.py assets <package>` prints: app, column, staged name, release name, one line
# per built file. doc/src/dllgen/demo_apps_test.rs holds the SAME lines against the names the release page
# generator gives the files (GOLDEN_AZWIDGETS and GOLDEN_AZCOMPANION there), and a test of that file reads this
# one for them: the script and the page agree to the byte as long as both match these, so change them together.
GOLDEN_AZWIDGETS = (
    "AzWidgets\tlinux\tAzWidgets-linux\tAzWidgets-linux.tar.gz\n"
    "AzWidgets\tmacos-arm64\tAzWidgets-macos\tAzWidgets-macos.tar.gz\n"
    "AzWidgets\tmacos-intel\tAzWidgets-macos-intel\tAzWidgets-macos-intel.tar.gz\n"
    "AzWidgets\twindows\tAzWidgets-windows.exe\tAzWidgets-windows.exe.tar.gz\n"
    "AzWidgets\tandroid-arm64\tAzWidgets-android-arm64.apk\tAzWidgets-android-arm64.apk\n"
    "AzWidgets\tandroid-x86_64\tAzWidgets-android-x86_64.apk\tAzWidgets-android-x86_64.apk\n"
    "AzWidgets\tios-device\tAzWidgets-ios-device.app.zip\tAzWidgets-ios-device.app.zip\n"
    "AzWidgets\tios-sim\tAzWidgets-ios-sim.app.zip\tAzWidgets-ios-sim.app.zip\n"
)
GOLDEN_AZCOMPANION = (
    "AzCompanion\tandroid-arm64\tAzCompanion-android-arm64.apk\tAzCompanion-android-arm64.apk\n"
    "AzCompanion\tandroid-x86_64\tAzCompanion-android-x86_64.apk\tAzCompanion-android-x86_64.apk\n"
    "AzCompanion\tios-device\tAzCompanion-ios-device.app.zip\tAzCompanion-ios-device.app.zip\n"
    "AzCompanion\tios-sim\tAzCompanion-ios-sim.app.zip\tAzCompanion-ios-sim.app.zip\n"
)

FACADE = "path+file:///w/dll#azul-dll@0.2.0"
CORE = "path+file:///w/core#azul-core@0.0.21"
LAYOUT = "path+file:///w/layout#azul-layout@0.0.21"
APP = "path+file:///w/apps/widgets#AzWidgets@0.1.0"


class GateTest(unittest.TestCase):
    def write(self, text):
        f = tempfile.NamedTemporaryFile("w", suffix=".json", delete=False)
        f.write(text)
        f.close()
        self.addCleanup(pathlib.Path(f.name).unlink)
        return f.name

    def test_every_spelling_of_a_package_id_names_its_package(self):
        self.assertEqual(demo_gate.package_name("azul-core 0.0.21 (path+file:///w/core)"), "azul-core")
        self.assertEqual(demo_gate.package_name(CORE), "azul-core")
        self.assertEqual(demo_gate.package_name("registry+https://github.com/rust-lang/crates.io-index#azul-css@0.0.21"), "azul-css")
        # cargo drops the name when the directory is named after the package
        self.assertEqual(demo_gate.package_name("path+file:///w/apps/sample#0.1.0"), "sample")

    def test_the_facade_alone_passes(self):
        log = self.write(cargo_json((FACADE, ["link-dynamic", "cabi_external", "rust_api"], "lib", None), (APP, [], "bin", "/t/AzWidgets")))
        r = demo_gate.check(log)
        self.assertEqual(r["engine_crates"], [])
        self.assertEqual(r["dll_engine_features"], [])
        self.assertEqual(demo_gate.main([log]), 0)

    def test_a_compiled_engine_crate_fails_the_app(self):
        log = self.write(cargo_json((CORE, [], "lib", None), (LAYOUT, [], "lib", None), (FACADE, ["link-dynamic"], "lib", None)))
        self.assertEqual(demo_gate.check(log)["engine_crates"], ["azul-core", "azul-layout"])
        self.assertEqual(demo_gate.main([log]), 1)

    def test_the_facade_built_with_an_engine_feature_fails_the_app(self):
        log = self.write(cargo_json((FACADE, ["link-static", "cabi_export", "std"], "lib", None)))
        r = demo_gate.check(log)
        self.assertEqual(r["dll_engine_features"], ["cabi_export", "link-static"])
        self.assertEqual(demo_gate.main([log]), 1)

    def test_an_allowed_engine_crate_passes(self):
        log = self.write(cargo_json((LAYOUT, [], "lib", None), (FACADE, ["link-dynamic"], "lib", None)))
        self.assertEqual(demo_gate.main([log, "--allow", "azul-layout"]), 0)

    def test_a_log_of_nothing_says_nothing(self):
        self.assertEqual(demo_gate.main([self.write("not json\n")]), 2)


class NamesTest(unittest.TestCase):
    def setUp(self):
        self.m = demo_apps.load()
        self.app = {a["package"]: a for a in self.m["app"]}

    def test_desktop_files_are_named_after_the_package_and_the_platform(self):
        a = self.app["AzWidgets"]
        self.assertEqual(demo_apps.staged_name(a, "linux"), "AzWidgets-linux")
        self.assertEqual(demo_apps.staged_name(a, "macos-arm64"), "AzWidgets-macos")
        self.assertEqual(demo_apps.staged_name(a, "macos-intel"), "AzWidgets-macos-intel")
        self.assertEqual(demo_apps.staged_name(a, "windows"), "AzWidgets-windows.exe")
        self.assertEqual(demo_apps.release_name(a, "windows"), "AzWidgets-windows.exe.tar.gz")

    def test_the_phone_files_have_the_names_azreview_downloads(self):
        a = self.app["AzCompanion"]
        self.assertEqual(demo_apps.staged_name(a, "android-arm64"), "AzCompanion-android-arm64.apk")
        self.assertEqual(demo_apps.staged_name(a, "android-x86_64"), "AzCompanion-android-x86_64.apk")
        self.assertEqual(demo_apps.staged_name(a, "ios-device"), "AzCompanion-ios-device.app.zip")
        self.assertEqual(demo_apps.staged_name(a, "ios-sim"), "AzCompanion-ios-sim.app.zip")
        self.assertEqual(demo_apps.release_name(a, "ios-device"), "AzCompanion-ios-device.app.zip")

    def test_the_assets_command_prints_the_names_the_release_page_generator_pins(self):
        for package, golden in (("AzWidgets", GOLDEN_AZWIDGETS), ("AzCompanion", GOLDEN_AZCOMPANION)):
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                self.assertEqual(demo_apps.main(["assets", package]), 0)
            self.assertEqual(out.getvalue(), golden, package)

    def test_no_two_assets_share_a_name(self):
        seen = {}
        for a in self.m["app"]:
            for c in demo_apps.columns_of(a):
                for n in {demo_apps.staged_name(a, c), demo_apps.release_name(a, c)}:
                    self.assertNotIn(n, seen, f"{n}: {a['package']} and {seen.get(n)}")
                    seen[n] = a["package"]

    def test_a_phone_app_builds_both_files_of_each_phone_platform(self):
        # the companion is for phones only; an app for both has the desktop columns first
        self.assertEqual(demo_apps.columns_of(self.app["AzCompanion"]), ["android-arm64", "android-x86_64", "ios-device", "ios-sim"])
        columns = demo_apps.columns_of(self.app["AzNotes"])
        self.assertEqual(columns, ["linux", "macos-arm64", "macos-intel", "windows",
                                   "android-arm64", "android-x86_64", "ios-device", "ios-sim"])
        self.assertEqual([c for c in columns if c not in demo_apps.DESKTOP],
                         ["android-arm64", "android-x86_64", "ios-device", "ios-sim"])
        self.assertEqual(demo_apps.columns_of(self.app["AzBuilder"]), ["linux", "macos-arm64", "macos-intel", "windows"])


class PlanTest(unittest.TestCase):
    def setUp(self):
        self.m = demo_apps.load()
        self.plan = demo_apps.plan(self.m)

    def test_every_app_is_built_once_per_platform_it_declares(self):
        for leg in demo_apps.DESKTOP:
            family = {"linux": "linux", "macos-arm64": "macos", "macos-intel": "macos", "windows": "windows"}[leg]
            built = []
            for e in self.plan["apps_" + family]:
                if e["leg"] == leg:
                    built += e["apps"].split()
            self.assertEqual(sorted(built), sorted(a["package"] for a in demo_apps.apps_of(self.m, leg)), leg)

    def test_a_group_never_repeats_an_app(self):
        for key, entries in self.plan.items():
            if not key.startswith("apps_"):
                continue
            for e in entries:
                names = e["apps"].split()
                self.assertEqual(len(names), len(set(names)), key)

    def test_every_phone_app_finds_its_library_among_the_libs_the_plan_builds(self):
        built = {e["artifact"] for k in ("libs_android", "libs_ios") for e in self.plan[k]}
        for kind in ("android", "ios"):
            for e in self.plan["apps_" + kind]:
                for a in e["apps"].split():
                    app = next(x for x in self.m["app"] if x["package"] == a)
                    self.assertIn(f"demolib-{e['leg']}-{app['mobile_lib']}", built, f"{a} on {e['leg']}")

    def test_only_the_apps_that_ask_for_iroh_get_its_library(self):
        for k in ("libs_android", "libs_ios"):
            for e in self.plan[k]:
                self.assertEqual("iroh" in e["features"].split(","), e["variant"] == "mobile-iroh", e["id"])
        wanting = [a["package"] for a in self.m["app"] if a.get("mobile_lib") == "mobile-iroh"]
        self.assertEqual(wanting, ["AzMeet", "AzChat", "AzCompanion"])

    def test_one_library_per_desktop_leg_and_the_windows_one_is_azul_lib(self):
        # (AzBuilder's own archive with the debug server is a second library of each leg: DesktopDebugLibTest)
        legs = [e["leg"] for k in ("libs_linux", "libs_macos", "libs_windows") for e in self.plan[k] if e["variant"] == "desktop"]
        self.assertEqual(sorted(legs), sorted(demo_apps.DESKTOP))
        files = {e["leg"]: e["lib_file"] for k in ("apps_linux", "apps_macos", "apps_windows") for e in self.plan[k]}
        self.assertEqual(files["windows"], "azul.lib")
        self.assertEqual(files["linux"], "libazul.a")

    def test_the_intel_leg_builds_for_x86_64_with_the_oldest_macos(self):
        intel = [e for e in self.plan["apps_macos"] if e["leg"] == "macos-intel"]
        self.assertTrue(intel)
        for e in intel:
            self.assertEqual((e["target"], e["deployment_target"]), ("x86_64-apple-darwin", "10.12"))

    def test_the_plan_names_the_release_the_workflow_names(self):
        self.assertRegex(self.plan["version"], r"^\d+\.\d+\.\d+$")


class PackTest(unittest.TestCase):
    def test_the_heavy_apps_are_spread_over_the_groups(self):
        apps = [{"package": f"Az{n}", "weight": w} for n, w in
                zip("ABCDEFGH", (3, 3, 3, 3, 1, 1, 1, 1))]
        groups = demo_apps.pack(apps, 4)
        self.assertEqual(len(groups), 4)
        for g in groups:
            self.assertEqual(sum(next(a["weight"] for a in apps if a["package"] == p) for p in g), 4)

    def test_there_are_never_more_groups_than_apps(self):
        self.assertEqual(demo_apps.pack([{"package": "AzA", "weight": 1}], 4), [["AzA"]])


class E2eVariantTest(unittest.TestCase):
    """The QA variant: the phone libazul with the engine's debug server (AZ_DEBUG=<port>) and E2E scripting, linked by the SAME app
    build as the shipped one, an artifact of the run and never an asset of the release or a link of the page."""

    def setUp(self):
        self.m = demo_apps.load()

    def app(self, name):
        return next(a for a in self.m["app"] if a["package"] == name)

    def test_the_names_are_the_shipped_names_with_e2e_after_the_app(self):
        w = self.app("AzWidgets")
        self.assertEqual(demo_apps.staged_name(w, "android-x86_64", e2e=True), "AzWidgets-e2e-android-x86_64.apk")
        self.assertEqual(demo_apps.staged_name(w, "ios-sim", e2e=True), "AzWidgets-e2e-ios-sim.app.zip")
        self.assertEqual(demo_apps.staged_name(w, "android-x86_64"), "AzWidgets-android-x86_64.apk")
        # the desktop QA builds: the same rule, the platform suffix of the shipped file after it
        self.assertEqual(demo_apps.staged_name(w, "linux", e2e=True), "AzWidgets-e2e-linux")
        self.assertEqual(demo_apps.staged_name(w, "macos-arm64", e2e=True), "AzWidgets-e2e-macos")
        self.assertEqual(demo_apps.staged_name(w, "windows", e2e=True), "AzWidgets-e2e-windows.exe")
        self.assertEqual(demo_apps.staged_name(w, "linux"), "AzWidgets-linux")

    def test_without_the_input_a_run_plans_nothing_of_it(self):
        plan = demo_apps.plan(self.m)
        for key, entries in plan.items():
            if key.startswith(("libs_", "apps_")):
                for e in entries:
                    self.assertFalse(str(e.get("variant")).startswith("mobile-e2e"), key)
                    self.assertFalse(e["artifact"].startswith("demoe2e-"), key)

    def test_with_the_input_the_libs_of_the_listed_columns_and_the_apps_that_ask_are_planned(self):
        plan = demo_apps.plan(self.m, e2e=True)
        libs = {(e["leg"], e["variant"]): e for k in ("libs_android", "libs_ios") for e in plan[k] if e["variant"].startswith("mobile-e2e")}
        self.assertEqual(sorted(libs), [("android-arm64", "mobile-e2e"), ("android-arm64", "mobile-e2e-iroh"),
                                        ("android-x86_64", "mobile-e2e"), ("android-x86_64", "mobile-e2e-iroh"),
                                        ("ios-sim", "mobile-e2e"), ("ios-sim", "mobile-e2e-iroh")])
        for (leg, variant), e in libs.items():
            feats = e["features"].split(",")
            self.assertIn("debug-server", feats)
            self.assertIn("e2e-scripting", feats)
            self.assertIn("test-hooks", feats)   # the failure-injection hooks of the QA matrix (AZ_GPU_FAIL, ...), read only when asked
            self.assertEqual("iroh" in feats, variant == "mobile-e2e-iroh")
            self.assertEqual("android-activity" in feats, leg.startswith("android"))
            self.assertEqual(e["artifact"], f"demolib-{leg}-{variant}")
        entries = {(e["leg"], e["variant"]): e for k in ("apps_android", "apps_ios") for e in plan[k]
                   if e.get("variant", "").startswith("mobile-e2e")}
        self.assertEqual(sorted(entries), sorted(libs))
        for (leg, variant), e in entries.items():
            want = sorted(a["package"] for a in self.m["app"] + self.m["qa_app"]
                          if a.get("e2e") and a["e2e_lib"] == variant and leg in demo_apps.columns_of(a))
            self.assertEqual(sorted(e["apps"].split()), want)
            self.assertEqual(e["lib_artifacts"], f"demolib-{leg}-{variant}")
            self.assertTrue(e["artifact"].startswith("demoe2e-"), e["artifact"])   # a name the shipped-files patterns never match
            self.assertTrue(e["results_artifact"].startswith("demoresults-"))
        # the apps that use iroh build against the iroh twin, the others against the plain QA library
        self.assertEqual(sorted(entries[("android-x86_64", "mobile-e2e-iroh")]["apps"].split()), ["AzChat", "AzCompanion", "AzMeet", "AzSelfTest"])
        self.assertNotIn("AzMeet", entries[("android-x86_64", "mobile-e2e")]["apps"].split())
        # two uploads of one artifact name fail a run: every artifact of every entry has a name of its own
        names = [e["artifact"] for e in entries.values()] + [e["results_artifact"] for e in entries.values()]
        self.assertEqual(len(names), len(set(names)))
        # the shipped builds of the same columns are still there, against the plain lib
        shipped = [e for k in ("apps_android", "apps_ios") for e in plan[k] if e.get("variant") == ""]
        self.assertTrue(shipped)
        for e in shipped:
            self.assertFalse(e["artifact"].startswith("demoe2e-"))

    def test_the_plan_command_takes_the_input_as_a_flag(self):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            self.assertEqual(demo_apps.main(["plan", "--e2e"]), 0)
        self.assertIn("demolib-android-x86_64-mobile-e2e", buf.getvalue())
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            self.assertEqual(demo_apps.main(["plan"]), 0)
        self.assertNotIn("mobile-e2e", buf.getvalue())

    def test_only_an_artifact_only_lib_may_carry_test_hooks(self):
        # a build with the cargo feature `test-hooks` reads stand-ins and failure injections from the environment: never what ships
        for variant in ("mobile", "desktop", "mobile-iroh"):
            m = demo_apps.load()
            m["lib"][variant]["features"] += ",test-hooks"
            errors = demo_apps.check(m)
            self.assertTrue(any(variant in e and "test-hooks" in e and "artifact_only" in e for e in errors), (variant, errors))

    def test_the_lib_script_checks_the_test_hooks_marker_both_ways(self):
        # scripts/check_no_test_hooks.py: a library built without the feature must not hold the marker, one built with it must (the
        # negative control: a check that cannot fail checks nothing)
        text = (HERE / "demo_lib.sh").read_text(encoding="utf-8")
        self.assertIn("check_no_test_hooks.py", text)
        self.assertIn("--expect-marker=test-hooks", text)
        self.assertRegex(text, r'case ",\$features," in\s+\*,test-hooks,\*\)')

    def test_an_app_never_ships_against_the_qa_lib(self):
        self.app("AzMaps")["mobile_lib"] = "mobile-e2e"
        errors = demo_apps.check(self.m)
        self.assertTrue(any("artifact_only" in e and "AzMaps" in e for e in errors), errors)

    def test_the_qa_lib_must_carry_the_debug_server_and_the_columns_of_one_family(self):
        for variant in ("mobile-e2e", "desktop-e2e"):
            m = demo_apps.load()
            m["lib"][variant]["features"] = "std,logging,link-static"
            self.assertTrue(any(variant in e and "debug-server" in e for e in demo_apps.check(m)), variant)
            # phone and desktop columns in one library: its features belong to one kind of build only
            m = demo_apps.load()
            m["lib"][variant]["targets"] = ["linux", "android-x86_64"]
            self.assertTrue(any(variant in e and "targets" in e and "not a mix" in e for e in demo_apps.check(m)), variant)
            m = demo_apps.load()
            m["lib"][variant]["targets"] = []
            self.assertTrue(any(variant in e and "targets" in e for e in demo_apps.check(m)), variant)
        # a column that is none of the built ones is refused as well
        m = demo_apps.load()
        m["lib"]["desktop-e2e"]["targets"] = ["linux", "freebsd"]
        self.assertTrue(any("desktop-e2e" in e and "targets" in e for e in demo_apps.check(m)))

    def test_an_e2e_app_needs_a_column_the_qa_lib_builds(self):
        self.m["lib"]["mobile-e2e"]["targets"] = ["ios-sim"]
        self.m["lib"]["desktop-e2e"]["targets"] = ["macos-arm64"]
        self.app("AzWidgets")["platforms"] = ["linux"]
        self.assertTrue(any("AzWidgets" in e and "e2e" in e for e in demo_apps.check(self.m)), demo_apps.check(self.m))

    def test_a_qa_lib_of_the_other_family_is_no_qa_lib_of_the_app(self):
        # e2e_lib is the library of the PHONE columns of an app, e2e_desktop_lib the one of its desktop columns
        self.app("AzWidgets")["e2e_lib"] = "desktop-e2e"
        self.assertTrue(any("AzWidgets" in e and "e2e_lib" in e and "phone" in e for e in demo_apps.check(self.m)), demo_apps.check(self.m))
        m = demo_apps.load()
        next(a for a in m["app"] if a["package"] == "AzWidgets")["e2e_desktop_lib"] = "mobile-e2e"
        self.assertTrue(any("AzWidgets" in e and "e2e_desktop_lib" in e and "desktop" in e for e in demo_apps.check(m)), demo_apps.check(m))
        # and never a lib that ships: the debug server would go to the users
        m = demo_apps.load()
        next(a for a in m["app"] if a["package"] == "AzWidgets")["e2e_desktop_lib"] = "desktop"
        self.assertTrue(any("AzWidgets" in e and "e2e_desktop_lib" in e for e in demo_apps.check(m)), demo_apps.check(m))

    def test_the_real_manifest_passes_its_own_check_with_the_variant_in_it(self):
        self.assertTrue(self.m["lib"]["mobile-e2e"]["artifact_only"])
        # the phone apps whose QA variant the layout audit and the scripted checks of the phone QA drive
        # (sorted, one per line: an app that joins the audit is one line more, whoever adds it)
        self.assertEqual(sorted(a["package"] for a in self.m["app"] if a.get("e2e")),
                         ["AzCalculator",
                          "AzCalendar",
                          "AzChat",
                          "AzClock",
                          "AzCompanion",
                          "AzContacts",
                          "AzDrive",
                          "AzERP",
                          "AzMail",
                          "AzMaps",
                          "AzMeet",
                          "AzNotes",
                          "AzPaint",
                          "AzReader",
                          "AzSheets",
                          "AzShow",
                          "AzTasks",
                          "AzWidgets",
                          "AzWorkspace",
                          "AzWriter"])
        self.assertTrue(self.m["lib"]["mobile-e2e-iroh"]["artifact_only"])
        self.assertEqual([e for e in demo_apps.check(self.m) if "e2e" in e], [])

    def test_a_qa_file_never_becomes_a_release_asset_or_a_page_link(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "demoe2e-android-x86_64").mkdir()
            (root / "demoe2e-android-x86_64" / "AzWidgets-e2e-android-x86_64.apk").write_bytes(signed_apk("an apk with the debug server"))
            (root / "demoapps-android-x86_64").mkdir()
            (root / "demoapps-android-x86_64" / "AzWidgets-android-x86_64.apk").write_bytes(signed_apk("the shipped apk"))
            listing = demo_publish.assemble(root, root / "release", "0.2.0", "abc")
        self.assertEqual([x["name"] for x in listing], ["AzWidgets-android-x86_64.apk"])
        for app in self.m["app"]:
            for col in demo_apps.columns_of(app):
                self.assertNotIn("-e2e-", demo_apps.release_name(app, col))

    def test_the_status_keeps_the_qa_builds_apart_from_the_shipped_cells(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "r").mkdir()
            (root / "r" / "AzWidgets.android-x86_64.result.json").write_text(json.dumps({
                "app": "AzWidgets", "column": "android-x86_64", "status": "built", "size": 2048, "shipped_size": 2048,
                "seconds": 12, "engine_crates": [], "artifact": "AzWidgets-android-x86_64.apk"}))
            (root / "r" / "AzWidgets.android-x86_64-e2e.result.json").write_text(json.dumps({
                "app": "AzWidgets", "column": "android-x86_64", "variant": "mobile-e2e", "status": "built", "size": 9000,
                "shipped_size": 9000, "seconds": 20, "engine_crates": [], "artifact": "AzWidgets-e2e-android-x86_64.apk"}))
            data, md = demo_apps.status([root / "r"], m=self.m)
        cell = next(r for r in data["apps"] if r["app"] == "AzWidgets")["cells"]["android-x86_64"]
        self.assertEqual(cell["size"], 2048)                       # the shipped cell is the shipped build
        self.assertEqual(data["summary"]["assets"], 1)             # and the QA build is not an asset
        self.assertEqual([(q["app"], q["column"], q["artifact"]) for q in data["summary"]["qa_builds"]],
                         [("AzWidgets", "android-x86_64", "AzWidgets-e2e-android-x86_64.apk")])
        self.assertIn("never published", md)

    def test_a_qa_result_is_a_file_of_its_own(self):
        with tempfile.TemporaryDirectory() as d:
            args = argparse.Namespace(out=str(pathlib.Path(d) / "out"), results=str(pathlib.Path(d) / "res"))
            job = demo_build.Job(args)
            app = job.apps["AzWidgets"]
            job.result(app, "android-x86_64", "x86_64-linux-android", "failed", "x", variant="mobile-e2e")
            job.result(app, "android-x86_64", "x86_64-linux-android", "failed", "x")
            names = sorted(p.name for p in (pathlib.Path(d) / "res").iterdir())
            qa = json.loads((pathlib.Path(d) / "res" / "AzWidgets.android-x86_64-e2e.result.json").read_text())
        self.assertEqual(names, ["AzWidgets.android-x86_64-e2e.result.json", "AzWidgets.android-x86_64.result.json"])
        self.assertEqual(qa["variant"], "mobile-e2e")

    def test_the_build_driver_takes_only_an_artifact_only_variant(self):
        with tempfile.TemporaryDirectory() as d:
            argv = ["android", "--target", "x86_64-linux-android", "--libs", d, "--apps", "AzWidgets",
                    "--out", str(pathlib.Path(d) / "o"), "--results", str(pathlib.Path(d) / "r")]
            with self.assertRaises(SystemExit):
                demo_build.main(argv + ["--variant", "mobile"])
            with self.assertRaises(SystemExit):
                demo_build.main(argv + ["--variant", "no-such-variant"])


def tomllib_loads(text):
    return demo_apps.tomllib.loads(text)


class DesktopE2eTest(unittest.TestCase):
    """The QA builds of the DESKTOP apps for the E2E runs of the desktop column: the artifact-only `[lib.desktop-e2e]` (the shipped dist
    features plus the engine's debug server, E2E scripting and test hooks: an app cannot get them from its own dependency on azul-dll,
    `azul = link-dynamic` leaves the Az* symbols to the library) and the apps that say `e2e = true` linked against it as
    <Name>-e2e-<platform>, in artifacts named demoe2e-*. Like the phone QA variant: built only when a run asks, never published."""

    def setUp(self):
        self.m = demo_apps.load()

    def test_the_qa_lib_is_the_shipped_one_plus_the_three_qa_features_and_is_never_shipped(self):
        shipped, qa = self.m["lib"]["desktop"], self.m["lib"]["desktop-e2e"]
        self.assertTrue(qa["artifact_only"])
        self.assertFalse(shipped.get("artifact_only"))
        self.assertEqual(qa["profile"], shipped["profile"])
        self.assertEqual(sorted(set(qa["features"].split(",")) - set(shipped["features"].split(","))),
                         ["debug-server", "e2e-scripting", "test-hooks"])
        self.assertLessEqual(set(shipped["features"].split(",")), set(qa["features"].split(",")))
        self.assertEqual(demo_apps.lib_family(qa), "desktop")
        self.assertEqual(demo_apps.lib_family(self.m["lib"]["mobile-e2e"]), "phone")
        self.assertLessEqual(set(qa["targets"]), set(shipped["targets"]))
        self.assertEqual([e for e in demo_apps.check(self.m) if "e2e" in e], [])
        # the shipped library of the leg is the one without the features: no app's lib may be the QA one
        self.assertEqual(sorted(demo_apps.artifact_only_libs(self.m, "desktop")), ["desktop-e2e"])
        self.assertEqual(sorted(demo_apps.artifact_only_libs(self.m, "phone")), ["mobile-e2e", "mobile-e2e-iroh"])

    def test_without_the_input_a_run_plans_no_desktop_qa_build(self):
        plan = demo_apps.plan(self.m)
        for key in ("libs_linux", "libs_macos", "libs_windows", "apps_linux", "apps_macos", "apps_windows"):
            for e in plan[key]:
                self.assertNotEqual(e["variant"], "desktop-e2e", key)
                self.assertFalse(e["artifact"].startswith("demoe2e-"), key)
        # the shipped app entries say so: the workflow passes `--variant "$DEMO_VARIANT"` to every desktop app job
        for key in ("apps_linux", "apps_macos", "apps_windows"):
            self.assertTrue(plan[key])
            self.assertTrue(all(e["variant"] == "" for e in plan[key]), key)

    def test_with_the_input_the_lib_and_the_apps_of_each_qa_leg_are_planned(self):
        plan = demo_apps.plan(self.m, e2e=True)
        libs = {e["leg"]: e for k in ("libs_linux", "libs_macos", "libs_windows") for e in plan[k] if e["variant"] == "desktop-e2e"}
        self.assertEqual(sorted(libs), ["linux", "macos-arm64"])
        shipped = {e["leg"]: e for k in ("libs_linux", "libs_macos", "libs_windows") for e in plan[k] if e["variant"] == "desktop"}
        for leg, e in libs.items():
            self.assertEqual(e["features"], self.m["lib"]["desktop-e2e"]["features"])
            self.assertEqual((e["kind"], e["id"], e["artifact"]), ("desktop", f"lib-{leg}-desktop-e2e", f"demolib-{leg}-desktop-e2e"))
            # the runner, the target and the deployment target of the shipped library of the leg
            for key in ("os", "target", "codegen_os", "profile", "deployment_target"):
                self.assertEqual(e.get(key), shipped[leg].get(key), (leg, key))
        qa = {e["leg"]: e for k in ("apps_linux", "apps_macos", "apps_windows") for e in plan[k] if e["variant"] == "desktop-e2e"}
        self.assertEqual(sorted(qa), sorted(libs))
        for leg, e in qa.items():
            want = sorted(a["package"] for a in self.m["app"] if a.get("e2e") and leg in a["platforms"])
            self.assertTrue(want, leg)
            self.assertEqual(sorted(e["apps"].split()), want)
            self.assertEqual((e["lib_artifact"], e["artifact"], e["results_artifact"]),
                             (f"demolib-{leg}-desktop-e2e", f"demoe2e-{leg}", f"demoresults-{leg}-e2e"))
            self.assertEqual(e["lib_file"], "libazul.a")
        # two uploads of one artifact name fail a run: every artifact and every id of the plan is unique
        names = [e[k] for key, entries in plan.items() if key.startswith(("libs_", "apps_")) for e in entries
                 for k in ("artifact", "results_artifact") if k in e]
        self.assertEqual(sorted(n for n in set(names) if names.count(n) > 1), [])
        ids = [e["id"] for key, entries in plan.items() if key.startswith("libs_") for e in entries]
        self.assertEqual(sorted(i for i in set(ids) if ids.count(i) > 1), [])

    def test_the_shipped_builds_of_the_same_legs_are_unchanged_by_the_qa_ones(self):
        before = demo_apps.plan(self.m)
        after = demo_apps.plan(self.m, e2e=True)
        for key in ("libs_linux", "libs_macos", "libs_windows", "apps_linux", "apps_macos", "apps_windows"):
            self.assertEqual([e for e in after[key] if e["variant"] in ("", "desktop", "desktop-debug")], before[key], key)

    def test_the_features_command_prints_the_features_of_the_qa_lib_of_each_leg(self):
        for leg in ("linux", "macos-arm64"):
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                self.assertEqual(demo_apps.main(["features", leg, "desktop-e2e"]), 0)
            self.assertEqual(buf.getvalue().strip(), "dist,debug-server,e2e-scripting,test-hooks")
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            self.assertEqual(demo_apps.main(["features", "linux", "desktop"]), 0)           # the shipped library: no QA feature in it
        self.assertEqual(buf.getvalue().strip(), self.m["lib"]["desktop"]["features"])
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(demo_apps.main(["features", "windows", "desktop-e2e"]), 1)    # no QA build of that leg

    def test_a_qa_file_of_a_desktop_leg_never_becomes_a_release_asset(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "demoe2e-linux").mkdir()
            (root / "demoe2e-linux" / "AzWidgets-e2e-linux").write_bytes(b"an app with the debug server")
            (root / "demoapps-linux-0").mkdir()
            (root / "demoapps-linux-0" / "AzWidgets-linux").write_bytes(b"the shipped app")
            listing = demo_publish.assemble(root, root / "release", "0.2.0", "abc")
        self.assertEqual([x["name"] for x in listing], ["AzWidgets-linux.tar.gz"])
        for app in self.m["app"]:
            for col in demo_apps.columns_of(app):
                self.assertNotIn("-e2e", demo_apps.release_name(app, col))

    def test_the_status_keeps_a_desktop_qa_build_apart_from_the_shipped_cell(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "AzWidgets.linux.result.json").write_text(json.dumps({
                "app": "AzWidgets", "column": "linux", "status": "built", "size": 4096, "shipped_size": 4096, "seconds": 90,
                "engine_crates": [], "artifact": "AzWidgets-linux"}))
            (root / "AzWidgets.linux-e2e.result.json").write_text(json.dumps({
                "app": "AzWidgets", "column": "linux", "variant": "desktop-e2e", "status": "built", "size": 5000, "shipped_size": 5000,
                "seconds": 80, "engine_crates": [], "artifact": "AzWidgets-e2e-linux"}))
            data, md = demo_apps.status([root], m=self.m)
        cell = next(r for r in data["apps"] if r["app"] == "AzWidgets")["cells"]["linux"]
        self.assertEqual(cell["size"], 4096)
        self.assertEqual([(q["app"], q["column"], q["artifact"]) for q in data["summary"]["qa_builds"]],
                         [("AzWidgets", "linux", "AzWidgets-e2e-linux")])
        self.assertIn("never published", md)

    def test_the_driver_stages_a_qa_build_under_its_own_name_and_result_file(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            lib = root / "libazul.a"
            lib.write_bytes(b"!<arch>\n")
            exe = root / "built-AzWidgets"
            exe.write_bytes(b"\x7fELF an app")
            args = argparse.Namespace(out=str(root / "out"), results=str(root / "res"), leg="linux", lib=str(lib), apps="AzWidgets",
                                      target="", deployment_target="", run_check=False, variant="")
            job = demo_build.Job(args)
            envs = []

            def fake_cargo(cmd, env, tag):
                envs.append(dict(env))
                jpath, epath = job.logs / f"{tag}.json", job.logs / f"{tag}.stderr.txt"
                jpath.write_text(cargo_json((APP.replace("#AzWidgets@", "#azlin-widgets@"), [], "bin", str(exe))))
                epath.write_text("")
                return 0, jpath, epath

            with mock.patch.object(job, "run_cargo", fake_cargo), mock.patch.object(demo_build, "strip_binary"):
                demo_build.desktop(args, job)                                  # the shipped build of the leg ...
                args.variant = "desktop-e2e"
                demo_build.desktop(args, job)                                  # ... and the QA build of it, in the same directories
            staged = sorted(p.name for p in (root / "out").iterdir() if p.is_file())
            names = sorted(p.name for p in (root / "res").iterdir())
            qa = json.loads((root / "res" / "AzWidgets.linux-e2e.result.json").read_text())
            shipped = json.loads((root / "res" / "AzWidgets.linux.result.json").read_text())
        self.assertEqual(staged, ["AzWidgets-e2e-linux", "AzWidgets-linux"])
        self.assertEqual(names, ["AzWidgets.linux-e2e.result.json", "AzWidgets.linux.result.json"])
        self.assertEqual((qa["variant"], qa["status"], qa["artifact"]), ("desktop-e2e", "built", "AzWidgets-e2e-linux"))
        self.assertEqual((shipped["status"], shipped["artifact"]), ("built", "AzWidgets-linux"))
        self.assertNotIn("variant", shipped)
        self.assertEqual([e["AZ_LINK_PATH"] for e in envs], [str(lib.resolve())] * 2)     # the library the app is linked against

    def test_the_driver_takes_a_desktop_qa_variant_only_for_an_app_that_asks_for_it(self):
        with tempfile.TemporaryDirectory() as d:
            argv = ["desktop", "--leg", "linux", "--lib", str(pathlib.Path(d) / "libazul.a"), "--out", str(pathlib.Path(d) / "o"),
                    "--results", str(pathlib.Path(d) / "r")]
            with self.assertRaises(SystemExit):
                demo_build.main(argv + ["--apps", "AzWidgets", "--variant", "desktop"])          # a shipped lib is no QA variant
            with self.assertRaises(SystemExit):
                demo_build.main(argv + ["--apps", "AzWidgets", "--variant", "mobile-e2e"])       # the phone QA lib is not the desktop one
            no_e2e = next(a["package"] for a in self.m["app"] if not a.get("e2e") and "linux" in a["platforms"])
            with self.assertRaises(SystemExit):
                demo_build.main(argv + ["--apps", no_e2e, "--variant", "desktop-e2e"])           # an app that did not ask for it

    def test_the_build_script_builds_the_lib_and_the_apps_the_plan_names_and_deletes_nothing_of_the_checkout(self):
        path = HERE / "ci" / "desktop_e2e_build.sh"
        text = path.read_text(encoding="utf-8")
        self.assertEqual(subprocess.run(["bash", "-n", str(path)]).returncode, 0)
        for needle in ("demo_apps.py plan --e2e", "demo_apps.py features", "demo_lib.sh desktop", "demo_build.py", "--variant",
                       "demo-out/apps", "demo-out/results"):
            self.assertIn(needle, text)
        # the lib and the apps come from the plan: no hand-written feature list and no hard-coded app list
        code = "\n".join(l for l in text.splitlines() if not l.lstrip().startswith("#"))
        self.assertNotIn("debug-server", code)
        self.assertNotRegex(code, r"Az[A-Z]\w+")
        # the only removal is the runner cleanup (GitHub Actions only), of directories nobody needs
        removals = [l.strip() for l in code.splitlines() if re.search(r"\brm\b", l)]
        self.assertEqual(len(removals), 1)
        self.assertIn("/usr/share/dotnet", removals[0])

    def test_the_workflow_hands_the_variant_to_every_desktop_app_job(self):
        text = (demo_apps.ROOT / ".github" / "workflows" / "demos.yml").read_text(encoding="utf-8")
        body = text[text.index("\njobs:\n"):]
        parts = re.split(r"(?m)^  ([A-Za-z_][\w-]*):[ \t]*$", body)
        jobs = {parts[i]: parts[i + 1] for i in range(1, len(parts) - 1, 2)}
        for job in ("apps_linux", "apps_macos", "apps_windows"):
            self.assertIn("DEMO_VARIANT: ${{ matrix.variant }}", jobs[job], job)
            self.assertIn('--variant "$DEMO_VARIANT"', jobs[job], job)


def qa_only_manifest(directory, package="AzPaint"):
    """The real manifest with the entry of `package` made what AzSelfTest is: an app that exists only as a QA build (phones only, linked
    against the artifact-only library, `qa_only = true`). The package stands in for it because the checks look at crates that exist."""
    text = demo_apps.MANIFEST.read_text(encoding="utf-8")
    head, found, rest = text.partition(f'package = "{package}"\n')
    assert found, package
    block, sep, tail = rest.partition("\n[[app]]")
    block = block.replace('platforms = ["linux", "macos-arm64", "macos-intel", "windows", "android", "ios"]', 'platforms = ["android", "ios"]')
    block = block.replace('mobile_lib = "mobile"\n', 'mobile_lib = "mobile-e2e"\nqa_only = true\n')
    assert "qa_only = true" in block and 'platforms = ["android", "ios"]' in block, block
    path = pathlib.Path(directory) / "demo_apps.toml"
    path.write_text(head + found + block + sep + tail, encoding="utf-8")
    m = demo_apps.load(path)
    app = next(a for a in m["qa_app"] if a["package"] == package)       # its app.toml says the same platforms
    data = copy.deepcopy(app["meta"].data)
    data["app"]["platforms"] = ["android", "ios"]
    app["meta"] = app_meta.AppMeta(data, app["meta"].common, app["meta"].path)
    return m


class DesktopDebugLibTest(unittest.TestCase):
    """AzBuilder alone links a static archive with the engine's debug server ([lib.desktop-debug], `desktop_lib`): one standalone executable
    whose editor is the page that server serves. Every other app, the shared libazul and the DLL stay without it."""

    def setUp(self):
        self.m = demo_apps.load()
        self.app = {a["package"]: a for a in self.m["app"]}
        self.lib = self.m["lib"]["desktop-debug"]

    def test_the_library_is_shipped_for_every_desktop_leg_and_names_its_one_app(self):
        self.assertEqual(self.lib["features"], "dist,debug-server")
        self.assertFalse(self.lib.get("artifact_only"), "a QA library never ships; this one ships inside AzBuilder")
        self.assertEqual(sorted(self.lib["targets"]), sorted(demo_apps.DESKTOP))
        self.assertEqual(self.lib["only_for"], ["AzBuilder"])
        self.assertEqual(demo_apps.DEBUG_SERVER_APPS, ("AzBuilder",))

    def test_only_azbuilder_links_a_library_with_the_debug_server(self):
        for package, a in self.app.items():
            lib = self.m["lib"][a["desktop_lib"]]
            self.assertEqual(demo_apps.has_debug_server(lib), package == "AzBuilder", package)
        self.assertEqual(self.app["AzBuilder"]["desktop_lib"], "desktop-debug")
        self.assertEqual([p for p, a in self.app.items() if a["desktop_lib"] != "desktop"], ["AzBuilder"])

    def test_the_shared_libraries_stay_shut(self):
        for name, lib in self.m["lib"].items():
            if demo_apps.has_debug_server(lib):
                # the QA variants (artifact only) and the one private to AzBuilder; the shipped `desktop` and every phone library are not
                self.assertTrue(lib.get("artifact_only") or name == "desktop-debug", name)
        self.assertEqual(self.m["lib"]["desktop"]["features"], "dist")
        self.assertFalse(demo_apps.has_debug_server(self.m["lib"]["desktop"]))

    def test_the_manifest_says_azbuilder_needs_nothing_and_drops_the_question(self):
        self.assertEqual(self.app["AzBuilder"]["needs"], [])
        text = (demo_apps.ROOT / "scripts" / "demo_apps.toml").read_text(encoding="utf-8")
        self.assertNotIn("QUESTION FOR THE OWNER", text)

    def test_azbuilder_has_a_group_of_its_own_per_leg_that_links_the_debug_library(self):
        plan = demo_apps.plan(self.m)
        for key in ("apps_linux", "apps_macos", "apps_windows"):
            for e in plan[key]:
                apps = e["apps"].split()
                debug = e["lib_artifact"].endswith("-desktop-debug")
                self.assertEqual(debug, "AzBuilder" in apps, (e["leg"], apps))
                if debug:
                    self.assertEqual(apps, ["AzBuilder"], "nothing else links the library with the debug server")
                    self.assertEqual(e["lib_artifact"], f"demolib-{e['leg']}-desktop-debug")
                    self.assertEqual(e["variant"], "", "a shipped build, not a QA one")
        builds = [(e["leg"], e["lib_artifact"]) for key in ("libs_linux", "libs_macos", "libs_windows") for e in plan[key]
                  if e["variant"] == "desktop-debug" for e in [dict(e, lib_artifact=e["artifact"])]]
        self.assertEqual(sorted(leg for leg, _ in builds), sorted(demo_apps.DESKTOP))

    def test_the_library_is_built_when_azbuilder_is_part_of_the_run_and_not_otherwise(self):
        def variants(only):
            plan = demo_apps.plan(self.m, only=only)
            return sorted({e["variant"] for k in ("libs_linux", "libs_macos", "libs_windows", "libs_android", "libs_ios") for e in plan[k]})
        self.assertEqual(variants(["AzBuilder"]), ["desktop-debug"], "the run of AzBuilder builds its archive and nothing else")
        self.assertEqual(variants(["AzReview"]), ["desktop"], "no other app asks for the debug server")
        self.assertEqual(variants(["AzBuilder", "AzReview"]), ["desktop", "desktop-debug"])
        self.assertIn("desktop-debug", variants(None))

    def test_the_selection_of_a_run_names_apps_that_exist(self):
        with self.assertRaises(ValueError):
            demo_apps.plan(self.m, only=["AzNoSuchApp"])
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(demo_apps.main(["plan", "--only", "AzBuilder"]), 0)
        self.assertIn("only=AzBuilder", out.getvalue())
        self.assertIn('libs_android={"include":[]}', out.getvalue())

    def test_another_app_that_names_the_library_is_refused(self):
        m = copy.deepcopy(self.m)
        next(a for a in m["app"] if a["package"] == "AzWidgets")["desktop_lib"] = "desktop-debug"
        errors = demo_apps.check(m)
        self.assertTrue(any("AzWidgets" in e and "debug server" in e for e in errors), errors)

    def test_a_shipped_library_with_the_debug_server_must_name_its_apps(self):
        m = copy.deepcopy(self.m)
        del m["lib"]["desktop-debug"]["only_for"]
        self.assertTrue(any("only_for" in e for e in demo_apps.check(m)), demo_apps.check(m))
        m = copy.deepcopy(self.m)
        m["lib"]["desktop-debug"]["only_for"] = ["AzBuilder", "AzWidgets"]
        self.assertTrue(any("AzWidgets" in e and "only_for" in e for e in demo_apps.check(m)))

    def test_the_default_library_cannot_get_the_debug_server(self):
        m = copy.deepcopy(self.m)
        m["lib"]["desktop"]["features"] = "dist,debug-server"
        errors = demo_apps.check(m)
        self.assertTrue(any("desktop" in e and "debug" in e for e in errors), errors)

    def test_azbuilder_on_a_library_without_the_server_is_refused(self):
        m = copy.deepcopy(self.m)
        next(a for a in m["app"] if a["package"] == "AzBuilder")["desktop_lib"] = "desktop"
        self.assertTrue(any("AzBuilder" in e and "debug server" in e for e in demo_apps.check(m)))

    def test_a_build_against_the_wrong_library_fails_whatever_the_matrix_said(self):
        shared = {"features": "dist", "kind": "desktop"}
        debug = {"features": "dist,debug-server", "kind": "desktop"}
        builder, widgets = self.app["AzBuilder"], self.app["AzWidgets"]
        self.assertEqual(demo_build.lib_mismatch(builder, "", self.m, debug), "")
        self.assertEqual(demo_build.lib_mismatch(widgets, "", self.m, shared), "")
        self.assertIn("AzBuilder links the library desktop-debug", demo_build.lib_mismatch(builder, "", self.m, shared))
        self.assertIn("AzWidgets links the library desktop ", demo_build.lib_mismatch(widgets, "", self.m, debug))
        self.assertEqual(demo_build.lib_mismatch(builder, "", self.m, None), "", "a library built by hand has no info file")

    def test_the_desktop_lib_command_says_which_library_an_app_links(self):
        for package, want in (("AzBuilder", "desktop-debug"), ("AzWidgets", "desktop")):
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                self.assertEqual(demo_apps.main(["desktop-lib", package]), 0)
            self.assertEqual(out.getvalue().strip(), want)

    def test_the_status_table_of_a_selected_run_lists_the_selected_apps_only(self):
        data, md = demo_apps.status([], only=["AzBuilder"])
        self.assertEqual([r["app"] for r in data["apps"]], ["AzBuilder"])
        self.assertEqual(sorted(data["apps"][0]["cells"]), sorted(demo_apps.columns_of(self.app["AzBuilder"])))
        self.assertNotIn("AzWidgets", md)


class EditorProofTest(unittest.TestCase):
    """The editor proof (scripts/ci/azbuilder_proof.py, demos.yml `editor_proof`): the downloaded AzBuilder started with nothing set."""

    def test_the_plan_proves_the_editor_of_the_apps_with_the_debug_server_and_of_no_other(self):
        plan = demo_apps.plan(demo_apps.load())
        self.assertEqual([e["app"] for e in plan["proof_linux"]], ["AzBuilder"])
        entry = plan["proof_linux"][0]
        self.assertEqual(entry["staged"], "AzBuilder-linux")
        group = next(e for e in plan["apps_linux"] if e["artifact"] == entry["artifact"])
        self.assertEqual(group["apps"], "AzBuilder", "the proof downloads the artifact of the group that links the debug library")
        self.assertEqual(demo_apps.plan(demo_apps.load(), only=["AzReview"])["proof_linux"], [])

    def test_the_workflow_runs_the_proof_after_the_linux_apps_and_the_table_waits_for_it(self):
        text = (demo_apps.ROOT / ".github" / "workflows" / "demos.yml").read_text(encoding="utf-8")
        body = text[text.index("\n  editor_proof:"):text.index("\n  apps_macos:")]
        self.assertIn("needs: [plan, apps_linux]", body)
        self.assertIn("scripts/ci/azbuilder_proof.py", body)
        self.assertIn("name: demoproof-${{ matrix.app }}-linux", body)
        self.assertRegex(text, r"(?m)^    needs: \[plan,[^\]]*\beditor_proof\b[^\]]*\]\n    if: \$\{\{ !cancelled\(\) \}\}")

    def test_the_address_line_is_found_with_its_port_and_word(self):
        line = "AzBuilder editor: http://127.0.0.1:41873/?enter=0123456789abcdef0123456789abcdef\n"
        found = azbuilder_proof.ADDRESS.search("noise\n" + line)
        self.assertEqual((found.group(2), found.group(3)), ("41873", "0123456789abcdef0123456789abcdef"))
        self.assertIsNone(azbuilder_proof.ADDRESS.search("AzBuilder editor: http://localhost:8765/\n"))
        self.assertIsNone(azbuilder_proof.ADDRESS.search("AzBuilder editor: http://127.0.0.1:41873/?enter=short\n"))
        self.assertIsNone(azbuilder_proof.ADDRESS.search(line.replace("enter", "key")), "the key of the run stands in no address")

    def test_the_cookie_the_browser_sends_back_is_the_one_of_this_port(self):
        key = "0123456789abcdef0123456789abcdef"
        self.assertEqual(azbuilder_proof.key_of({"set-cookie": f"azul_key_41873={key}; Path=/; HttpOnly"}, 41873), key)
        self.assertEqual(azbuilder_proof.key_of({"set-cookie": f"azul_key_41874={key}; Path=/"}, 41873), "")
        self.assertEqual(azbuilder_proof.key_of({}, 41873), "")

    def test_a_proof_downloaded_flat_is_found_by_the_names_in_the_file(self):
        # the first demos run (47869303632): one artifact matched `demoproof-*`, the action put its files straight into demo-proof/ and the
        # table showed no verdict, because the reader took the app and the column from the name of the directory
        with tempfile.TemporaryDirectory() as tmp:
            (pathlib.Path(tmp) / "demo-proof").mkdir()
            (pathlib.Path(tmp) / "demo-proof" / "proof.json").write_text(json.dumps({
                "pass": True, "skipped": [], "package": "AzBuilder", "leg": "linux", "checks": [{"name": "a", "ok": True, "detail": ""}]}), encoding="utf-8")
            self.assertEqual(demo_apps.read_proofs([tmp]), {("AzBuilder", "linux"): {"pass": True, "checks": 1, "skipped": 0, "failed": []}})
        with tempfile.TemporaryDirectory() as tmp:    # no names in the file and no directory of the artifact: nobody to give the verdict to
            (pathlib.Path(tmp) / "proof.json").write_text(json.dumps({"pass": True, "checks": []}), encoding="utf-8")
            self.assertEqual(demo_apps.read_proofs([tmp]), {})

    def test_the_workflow_names_the_app_and_the_column_to_the_proof(self):
        text = (demo_apps.ROOT / ".github" / "workflows" / "demos.yml").read_text(encoding="utf-8")
        body = text[text.index("\n  editor_proof:"):text.index("\n  apps_macos:")]
        self.assertIn('--package "$DEMO_APP" --leg linux', body)
        self.assertIn("DEMO_APP: ${{ matrix.app }}", body)

    def test_a_proof_that_failed_says_which_check_in_the_status_table(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = pathlib.Path(tmp) / "demoproof-AzBuilder-linux"
            folder.mkdir()
            (folder / "proof.json").write_text(json.dumps({"pass": False, "skipped": [], "checks": [
                {"name": "start: it prints the address", "ok": True, "detail": ""},
                {"name": "guard: no key, refused", "ok": False, "detail": "200"}]}), encoding="utf-8")
            proofs = demo_apps.read_proofs([tmp])
            self.assertEqual(proofs[("AzBuilder", "linux")]["failed"], ["guard: no key, refused"])
            result = pathlib.Path(tmp) / "r"
            result.mkdir()
            (result / "AzBuilder.linux.result.json").write_text(json.dumps({
                "app": "AzBuilder", "column": "linux", "status": "built", "artifact": "AzBuilder-linux", "size": 5, "seconds": 1}), encoding="utf-8")
            data, md = demo_apps.status([tmp], only=["AzBuilder"])
            self.assertIn("EDITOR PROOF FAILED: guard: no key, refused", md)
            self.assertIn("EDITOR PROOF FAILED", data["apps"][0]["cells"]["linux"]["proof"])


class CutAppTest(unittest.TestCase):
    """An app that says `cut = true` was taken out of the release: no run builds it, no asset and no line of the status table names it. Its
    code stays in the workspace, so the manifest still lists it and checks it."""

    CUT = ["AzCode", "AzPasswordManager"]

    def setUp(self):
        self.m = demo_apps.load()

    def test_the_apps_the_owner_cut_are_in_no_list_of_the_release(self):
        self.assertEqual([a["package"] for a in self.m["cut_app"]], self.CUT)
        self.assertFalse(set(self.CUT) & {a["package"] for a in self.m["app"] + self.m["qa_app"]})
        self.assertEqual([e for e in demo_apps.check(self.m) if any(p in e for p in self.CUT)], [])
        for e2e in (False, True):
            for key, entries in demo_apps.plan(self.m, e2e=e2e).items():
                if key.startswith("apps_"):
                    for e in entries:
                        self.assertFalse(set(self.CUT) & set(e["apps"].split()), (key, e))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            demo_apps.main(["assets"])
        self.assertFalse([p for p in self.CUT if p in buf.getvalue()])

    def test_a_build_by_hand_may_still_name_one(self):
        self.assertEqual([a["package"] for a in demo_apps.select(self.m, ["AzCode"])["app"]], ["AzCode"])
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            self.assertEqual(demo_apps.main(["cargo-package", "AzCode"]), 0)
        self.assertEqual(buf.getvalue().strip(), "azlin-code")

    def test_cut_is_a_yes_or_a_no_and_never_a_qa_only_app(self):
        self.m["cut_app"][0]["cut"] = "yes"
        self.assertTrue(any("cut must be true or false" in e for e in demo_apps.check(self.m)))
        m = demo_apps.load()
        m["qa_app"][0]["cut"] = True
        self.assertTrue(any("qa_only and cut" in e for e in demo_apps.check(m)))


class OfferedAppsTest(unittest.TestCase):
    """The install wizard of AzWorkspace, the website and the downloads offer the same apps. The wizard has its own list in Rust
    (apps/workspace/src/model.rs: APPS, and RETIRED_APPS for what it once offered), so this test reads it there."""

    def setUp(self):
        self.m = demo_apps.load()
        source = (demo_apps.ROOT / "apps" / "workspace" / "src" / "model.rs").read_text(encoding="utf-8")
        self.wizard = self.apps_in(source, "APPS")
        self.retired = self.apps_in(source, "RETIRED_APPS")

    def apps_in(self, source, name):
        table = re.search(r"pub static %s: \[AppEntry; (\d+)\] = \[\n(.*?)\n\];" % name, source, re.S)
        self.assertTrue(table, name)
        apps = re.findall(r'^    app\("([a-z]+)", "(Az\w+)",', table[2], re.M)
        self.assertEqual(len(apps), int(table[1]), name)
        self.assertEqual([key for key, _ in apps], [app.lower() for _, app in apps])
        return [app for _, app in apps]

    def ships(self, app):
        with open(demo_apps.ROOT / app["dir"] / "app.toml", "rb") as fh:
            return demo_apps.tomllib.load(fh)["app"].get("ships", True)

    def is_for_a_computer(self, app):
        return bool(set(app["platforms"]) & set(demo_apps.DESKTOP))

    def test_the_wizard_offers_what_the_site_shows_for_a_computer(self):
        with open(demo_apps.ROOT / "doc" / "site_map.toml", "rb") as fh:
            site = demo_apps.tomllib.load(fh)
        shown = {a["package"] for g in site["app_group"] for a in g["app"] if a.get("linked", True)}
        self.assertGreater(len(shown), 10)
        released = {a["package"]: a for a in self.m["app"]}
        self.assertEqual(set(self.wizard), {name for name in shown if self.is_for_a_computer(released[name])})
        with open(demo_apps.ROOT / "apps" / "offered.toml", "rb") as fh:
            offered = demo_apps.tomllib.load(fh)
        self.assertEqual(set(self.wizard) | {"AzWorkspace"}, set(offered["desktop"]))
        self.assertEqual({name for name in shown if not self.is_for_a_computer(released[name])}, set(offered["phone_only"]))

    def test_every_app_of_the_wizard_has_a_download_for_a_desktop_and_a_store_file(self):
        released = {a["package"]: a for a in self.m["app"]}
        for name in self.wizard:
            self.assertIn(name, released)
            self.assertTrue(self.is_for_a_computer(released[name]), name)
            self.assertTrue(self.ships(released[name]), f"{name} is in no store and must not be offered")

    def test_what_was_hidden_or_cut_or_is_for_phones_only_is_retired_and_nothing_else(self):
        hidden = {a["package"] for a in self.m["app"] if not self.ships(a)}
        phones = {a["package"] for a in self.m["app"] if not self.is_for_a_computer(a)}
        cut = {a["package"] for a in self.m["cut_app"]}
        self.assertEqual(phones, {"AzCompanion"})
        self.assertEqual(set(self.retired), hidden | cut | phones)
        self.assertFalse(set(self.retired) & set(self.wizard))


class QaOnlyAppTest(unittest.TestCase):
    """An app that says `qa_only = true` (AzSelfTest: every device capability, one probe each) exists only as a QA build: built when a run asks
    for QA builds, for the columns of the artifact-only library it links, and nothing else. It is no row or link of the release page, no
    release asset, no cell of the status table and no entry of the shipped plan: it is not in the list of the apps of the release at all
    (`m["app"]`), so nothing that reads that list can ship it by forgetting to skip it."""

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.m = qa_only_manifest(self._tmp.name)

    def test_the_app_is_a_qa_app_and_not_one_of_the_release(self):
        self.assertNotIn("AzPaint", [a["package"] for a in self.m["app"]])
        # the stand-in, and the real one of the manifest (AzSelfTest)
        self.assertEqual([a["package"] for a in self.m["qa_app"]], ["AzPaint", "AzSelfTest"])
        app = self.m["qa_app"][0]
        self.assertTrue(app["qa_only"] and app["e2e"])
        self.assertEqual((app["mobile_lib"], app["e2e_lib"]), ("mobile-e2e", "mobile-e2e"))   # the QA lib it links is its QA lib
        self.assertTrue(all(a["qa_only"] is False for a in demo_apps.load()["app"]))

    def test_the_manifest_with_such_an_app_passes_its_own_check(self):
        self.assertEqual(demo_apps.check(self.m), [])

    def test_nothing_of_it_is_in_the_plan_of_a_run_that_asks_for_no_qa_builds(self):
        plan = demo_apps.plan(self.m)
        for key, entries in plan.items():
            if key.startswith(("libs_", "apps_")):
                for e in entries:
                    self.assertNotIn("AzPaint", e.get("apps", "").split(), key)
                    self.assertNotEqual(e.get("variant"), "mobile-e2e", key)

    def test_a_run_that_asks_for_qa_builds_builds_it_for_the_columns_of_its_qa_lib_only(self):
        plan = demo_apps.plan(self.m, e2e=True)
        built = {e["leg"] for k in ("apps_android", "apps_ios") for e in plan[k] if "AzPaint" in e["apps"].split()}
        self.assertEqual(built, {"android-arm64", "android-x86_64", "ios-sim"})      # no iOS device build: the QA lib has none
        for k in ("apps_android", "apps_ios"):
            for e in plan[k]:
                if "AzPaint" in e["apps"].split():
                    self.assertEqual(e["variant"], "mobile-e2e")                     # never a shipped entry (variant "")
                    self.assertTrue(e["artifact"].startswith("demoe2e-"), e["artifact"])
        libs = {e["leg"] for k in ("libs_android", "libs_ios") for e in plan[k] if e["variant"] == "mobile-e2e"}
        self.assertLessEqual(built, libs)

    def test_the_status_table_has_no_row_for_it_only_its_qa_builds(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "AzPaint.android-arm64-e2e.result.json").write_text(json.dumps({
                "app": "AzPaint", "column": "android-arm64", "variant": "mobile-e2e", "status": "built", "size": 9000,
                "shipped_size": 9000, "seconds": 20, "engine_crates": [], "artifact": "AzPaint-e2e-android-arm64.apk"}))
            data, md = demo_apps.status([root], m=self.m)
        self.assertNotIn("AzPaint", [r["app"] for r in data["apps"]])
        self.assertEqual([(q["app"], q["column"], q["artifact"]) for q in data["summary"]["qa_builds"]],
                         [("AzPaint", "android-arm64", "AzPaint-e2e-android-arm64.apk")])
        self.assertEqual(data["summary"]["assets"], 0)

    def test_the_asset_list_never_names_it_and_the_library_commands_answer_for_it(self):
        with mock.patch.object(demo_apps, "load", lambda path=demo_apps.MANIFEST: self.m):
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                self.assertEqual(demo_apps.main(["assets"]), 0)
            self.assertNotIn("AzPaint", buf.getvalue())
            self.assertTrue(buf.getvalue())
            for command in ("mobile-lib", "e2e-lib"):
                buf = io.StringIO()
                with contextlib.redirect_stdout(buf):
                    self.assertEqual(demo_apps.main([command, "AzPaint"]), 0, command)
                self.assertEqual(buf.getvalue().strip(), "mobile-e2e", command)

    def test_the_check_summary_counts_the_qa_only_apps_apart(self):
        buf = io.StringIO()
        with mock.patch.object(demo_apps, "load", lambda path=demo_apps.MANIFEST: self.m), contextlib.redirect_stdout(buf):
            self.assertEqual(demo_apps.main(["check"]), 0)
        # the stand-in of the fixture and the real one of the manifest (AzSelfTest)
        self.assertIn(f"ok - {len(self.m['app'])} apps (+ {len(self.m['qa_app'])} QA-only) (+ {len(self.m['cut_app'])} cut), ", buf.getvalue())

    def test_the_qa_only_command_and_the_ios_qa_script_know_it_has_no_shipped_build(self):
        with mock.patch.object(demo_apps, "load", lambda path=demo_apps.MANIFEST: self.m), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(demo_apps.main(["qa-only", "AzPaint"]), 0)
            self.assertEqual(demo_apps.main(["qa-only", "AzWidgets"]), 1)
            self.assertEqual(demo_apps.main(["qa-only"]), 2)
        path = HERE / "ci" / "ios_build_qa.sh"
        text = path.read_text(encoding="utf-8")
        self.assertEqual(subprocess.run(["bash", "-n", str(path)]).returncode, 0)
        self.assertIn('demo_apps.py qa-only "$app"', text)
        self.assertIn('variants="mobile-e2e"', text)
        self.assertIn("it has no shipped (mobile) build", text)

    def test_the_check_names_every_way_such_an_app_could_ship(self):
        def errors(**changes):
            m = qa_only_manifest(self._tmp.name)
            m["qa_app"][0].update(changes)
            return demo_apps.check(m)

        def named(errs, *words):
            return any("AzPaint" in e and all(w in e for w in words) for e in errs)

        self.assertTrue(named(errors(mobile_lib="mobile", e2e_lib="mobile"), "qa_only", "mobile_lib"), errors(mobile_lib="mobile", e2e_lib="mobile"))
        self.assertTrue(named(errors(platforms=["linux", "android"]), "qa_only", "platforms"), errors(platforms=["linux", "android"]))
        self.assertTrue(named(errors(e2e_lib="mobile-e2e-iroh"), "qa_only", "e2e_lib"), errors(e2e_lib="mobile-e2e-iroh"))
        # a value that is no boolean is not `true`: the app would stay in the list of the release
        text = demo_apps.MANIFEST.read_text(encoding="utf-8").replace('package = "AzPaint"\n', 'package = "AzPaint"\nqa_only = "yes"\n', 1)
        path = pathlib.Path(self._tmp.name) / "string.toml"
        path.write_text(text, encoding="utf-8")
        self.assertTrue(named(demo_apps.check(demo_apps.load(path)), "qa_only", "true or false"))
        # a shipped app that links the QA library stays an error: the debug server would go to the users
        m = demo_apps.load()
        next(a for a in m["app"] if a["package"] == "AzPaint")["mobile_lib"] = "mobile-e2e"
        self.assertTrue(named(demo_apps.check(m), "artifact_only"))

    def test_the_build_driver_has_no_shipped_build_of_it(self):
        with tempfile.TemporaryDirectory() as d:
            argv = ["android", "--target", "x86_64-linux-android", "--libs", d, "--apps", "AzPaint",
                    "--out", str(pathlib.Path(d) / "o"), "--results", str(pathlib.Path(d) / "r")]
            with mock.patch.object(demo_apps, "load", lambda path=demo_apps.MANIFEST: self.m), \
                    mock.patch.object(demo_build, "phone") as phone:
                with self.assertRaises(SystemExit) as caught:
                    demo_build.main(argv)                                     # no --variant: a shipped build
                self.assertIn("qa_only", str(caught.exception))
                phone.assert_not_called()
                self.assertEqual(demo_build.main(argv + ["--variant", "mobile-e2e"]), 0)    # the QA build is the build of it
                phone.assert_called_once()


class SmokeLogCheckTest(unittest.TestCase):
    """[app.smoke] log_present / log_absent: what the app's own log must hold and must not hold after the boot test. The companion's
    first screen must say that no Mac is paired and that the local network is left alone, and no iroh endpoint may be bound at all
    before a pairing starts (the line `[iroh::endpoint] endpoint; id=...` is what a bound endpoint logs): a bind that comes back fails the
    boot test of the emulator and of the simulator."""

    NO_MAC = "AzCompanion: no Mac is paired: the local network is left alone until a pairing starts"
    BIND_TEXT = "[iroh::endpoint] endpoint; id="
    BIND = "2026-11-28T01:02:03Z  INFO [iroh::endpoint] endpoint; id=7f3a9c, relay=none"

    def wanted(self, m):
        return ui_find.logs_wanted("AzCompanion", {"AZ_SMOKE_LOGS": demo_apps.plan(m)["smoke_logs"]})

    def facts(self, wanted, *logs):
        return {"alive": True, "alive_after": True, "screen_nonblank": True, "home_similarity": 0.5, "differs_from_home": True,
                "log": smoke_verdict.log_facts(wanted, logs)}

    def test_the_manifest_names_the_two_texts_and_the_plan_hands_them_on(self):
        m = demo_apps.load()
        smoke = next(a for a in m["app"] if a["package"] == "AzCompanion")["smoke"]
        self.assertEqual(smoke["log_present"], [self.NO_MAC])
        self.assertEqual(smoke["log_absent"], [self.BIND_TEXT])
        self.assertEqual(smoke["after_tap"], ["Demo Mac"])      # the demo still comes up (it binds nothing now)
        self.assertEqual(json.loads(demo_apps.plan(m)["smoke_logs"]), {"AzCompanion": {"present": [self.NO_MAC], "absent": [self.BIND_TEXT]}})
        self.assertEqual(self.wanted(m), {"present": [self.NO_MAC], "absent": [self.BIND_TEXT]})
        self.assertEqual(ui_find.logs_wanted("AzWidgets", {"AZ_SMOKE_LOGS": demo_apps.plan(m)["smoke_logs"]}), {})

    def test_a_log_with_the_line_and_without_the_bind_passes(self):
        wanted = self.wanted(demo_apps.load())
        passed, reason = smoke_verdict.judge(self.facts(wanted, "I azul: " + self.NO_MAC + "\nI azul: tap Try without Mac\n"))
        self.assertTrue(passed, reason)

    def test_the_bind_that_comes_back_fails_the_boot_test(self):
        wanted = self.wanted(demo_apps.load())
        # the bind is back and so is its line: the log of the launch holds both
        passed, reason = smoke_verdict.judge(self.facts(wanted, self.NO_MAC + "\n" + self.BIND + "\n"))
        self.assertFalse(passed)
        self.assertIn(self.BIND_TEXT, reason)
        self.assertIn("must not", reason)
        # the line that says the network is left alone is gone as well (the window setup connects): the other text is missing
        passed, reason = smoke_verdict.judge(self.facts(wanted, self.BIND + "\n"))
        self.assertFalse(passed)
        self.assertIn("no Mac is paired", reason)

    def test_the_check_is_there_because_the_manifest_says_so(self):
        # the negative control: with the two lines taken out of the manifest, the same log (the bind is back) passes, so the boot test
        # fails for it only through what the manifest names
        m = demo_apps.load()
        smoke = next(a for a in m["app"] if a["package"] == "AzCompanion")["smoke"]
        log = self.BIND + "\n"
        self.assertFalse(smoke_verdict.judge(self.facts(self.wanted(m), log))[0])
        del smoke["log_present"], smoke["log_absent"]
        self.assertEqual(self.wanted(m), {})
        self.assertTrue(smoke_verdict.judge(self.facts(self.wanted(m), log))[0])
        smoke["log_absent"] = [self.BIND_TEXT]      # only the absent text: the bind is still caught
        self.assertFalse(smoke_verdict.judge(self.facts(self.wanted(m), log))[0])

    def test_the_verdict_command_writes_what_it_looked_for(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "launch.txt").write_text("I azul: " + self.NO_MAC + "\n", encoding="utf-8")
            (root / "end.txt").write_text(self.BIND + "\n", encoding="utf-8")
            argv = ["--out", str(root / "r.json"), "--app", "AzCompanion-android-x86_64", "--alive", "1", "--alive-after", "1",
                    "--log-check", json.dumps({"present": [self.NO_MAC], "absent": [self.BIND_TEXT]}),
                    "--run-log", str(root / "launch.txt"), "--run-log", str(root / "end.txt"), "--run-log", str(root / "missing.txt")]
            smoke_verdict.main(argv)
            facts = json.loads((root / "r.json").read_text())
        self.assertEqual(facts["log"], {"present": {self.NO_MAC: True}, "absent": {self.BIND_TEXT: True}})

    def test_the_manifest_check_wants_lists_of_texts(self):
        for key in ("log_present", "log_absent"):
            m = demo_apps.load()
            next(a for a in m["app"] if a["package"] == "AzCompanion")["smoke"][key] = "a text"
            self.assertTrue(any("AzCompanion" in e and key in e and "list" in e for e in demo_apps.check(m)), key)
            m = demo_apps.load()
            next(a for a in m["app"] if a["package"] == "AzCompanion")["smoke"][key] = [" "]
            self.assertTrue(any("AzCompanion" in e and key in e for e in demo_apps.check(m)), key)
        m = demo_apps.load()
        smoke = next(a for a in m["app"] if a["package"] == "AzCompanion")["smoke"]
        smoke["log_absent"] = [self.NO_MAC]      # a text that must be there and must not be: no log can pass
        self.assertTrue(any("AzCompanion" in e and "log_present" in e and "log_absent" in e for e in demo_apps.check(m)))

    def test_both_boot_tests_turn_the_info_log_on_and_hand_the_logs_to_the_verdict(self):
        for name in ("android_smoke.sh", "ios_smoke.sh"):
            text = (HERE / "ci" / name).read_text(encoding="utf-8")
            self.assertIn("ui_find.py", text, name)
            self.assertIn("--logs", text, name)              # the texts of the manifest for this app
            self.assertIn("--log-check", text, name)         # handed to the verdict ...
            self.assertIn("--run-log", text, name)           # ... with the logs of the run
        android = (HERE / "ci" / "android_smoke.sh").read_text(encoding="utf-8")
        self.assertIn("logcat-launch.txt", android)          # the log of the launch, before the ring buffer of the emulator can drop it
        self.assertIn("debug.az.log", android)
        ios = (HERE / "ci" / "ios_smoke.sh").read_text(encoding="utf-8")
        self.assertIn("SIMCTL_CHILD_AZ_LOG=info", ios)
        self.assertEqual(subprocess.run(["bash", "-n", str(HERE / "ci" / "ios_smoke.sh")]).returncode, 0)
        self.assertEqual(subprocess.run(["bash", "-n", str(HERE / "ci" / "android_smoke.sh")]).returncode, 0)

    def test_the_workflow_and_the_build_script_hand_the_texts_on(self):
        yml = (demo_apps.ROOT / ".github" / "workflows" / "demos.yml").read_text(encoding="utf-8")
        self.assertIn("smoke_logs: ${{ steps.plan.outputs.smoke_logs }}", yml)
        self.assertEqual(yml.count("AZ_SMOKE_LOGS: ${{ needs.plan.outputs.smoke_logs }}"), 2)      # the Android and the iOS boot test
        build = (HERE / "ci" / "android_build_smoke.sh").read_text(encoding="utf-8")
        self.assertIn("AZ_SMOKE_LOGS", build)


class PendingCellTest(unittest.TestCase):
    """A status table made while a run is still going (or whose jobs did not all start) says per cell what is the matter: a cell whose job
    is queued or running is PENDING ("queued behind other jobs", "building now", "waiting for libazul"), not a red; a cell whose job ended
    without a result, or never started because a job it needs did not succeed, still is a failure. The state of the jobs comes from the API
    (`gh api .../actions/runs/<id>/jobs`), through `--jobs=<file>`."""

    def setUp(self):
        self.m = demo_apps.load()
        self.plan = demo_apps.plan(self.m)

    def apps_job(self, leg, package):
        key = {"linux": "apps_linux", "macos-arm64": "apps_macos", "macos-intel": "apps_macos", "windows": "apps_windows"}[leg]
        e = next(e for e in self.plan[key] if e["leg"] == leg and package in e["apps"].split())
        return f"Apps ({leg} {e['group']}/{e['groups']})"

    def job(self, name, status, conclusion=None):
        return {"name": "Demo apps / " + name, "status": status, "conclusion": conclusion}

    def cell(self, jobs, package, column):
        with tempfile.TemporaryDirectory() as d:
            data, md = demo_apps.status([pathlib.Path(d)], m=self.m, jobs=jobs)
        return next(r for r in data["apps"] if r["app"] == package)["cells"][column], data, md

    def test_a_queued_job_is_pending_and_not_a_failure(self):
        jobs = [self.job(self.apps_job("linux", "AzWidgets"), "queued"), self.job("libazul (lib-linux)", "completed", "success")]
        cell, data, md = self.cell(jobs, "AzWidgets", "linux")
        self.assertEqual((cell["status"], cell["reason"]), ("pending", "queued behind other jobs"))
        self.assertNotIn("AzWidgets/linux", data["summary"]["unexplained_failures"])
        self.assertIn("pending: queued behind other jobs", md)
        group = next(e for e in self.plan["apps_linux"] if "AzWidgets" in e["apps"].split())
        queued = [r["app"] for r in data["apps"] if r["cells"].get("linux", {}).get("reason") == "queued behind other jobs"]
        self.assertEqual(sorted(queued), sorted(group["apps"].split()))      # every app of the queued job, and no other

    def test_a_job_that_waits_for_a_library_that_is_not_built_says_so(self):
        jobs = [self.job("Apps (ios-sim)", "queued"), self.job("libazul (lib-ios-sim-mobile)", "queued"),
                self.job("libazul (lib-ios-device-mobile)", "in_progress"), self.job("libazul (lib-linux)", "completed", "success")]
        cell, _, _ = self.cell(jobs, "AzWidgets", "ios-sim")
        self.assertEqual(cell["status"], "pending")
        self.assertTrue(cell["reason"].startswith("waiting for libazul"), cell["reason"])
        self.assertIn("ios", cell["reason"])

    def test_a_running_job_is_building_now(self):
        cell, _, _ = self.cell([self.job("Apps (android-arm64)", "in_progress")], "AzWidgets", "android-arm64")
        self.assertEqual((cell["status"], cell["reason"]), ("pending", "building now"))

    def test_a_job_that_ended_without_a_result_is_still_a_failure(self):
        for conclusion, words in (("success", "finished but wrote no result"), ("failure", "failed before it wrote a result"),
                                  ("cancelled", "was cancelled")):
            cell, data, _ = self.cell([self.job(self.apps_job("linux", "AzWidgets"), "completed", conclusion)], "AzWidgets", "linux")
            self.assertEqual(cell["status"], "missing", conclusion)
            self.assertIn(words, cell["reason"], conclusion)
            self.assertIn("AzWidgets/linux", data["summary"]["unexplained_failures"], conclusion)

    def test_a_job_that_never_started_because_a_job_it_needs_failed_is_a_failure(self):
        cell, data, _ = self.cell([self.job("Apps (android-x86_64)", "completed", "skipped")], "AzWidgets", "android-x86_64")
        self.assertEqual(cell["status"], "missing")
        self.assertIn("not started", cell["reason"])
        self.assertIn("AzWidgets/android-x86_64", data["summary"]["unexplained_failures"])

    def test_a_job_the_run_has_not_created_yet_is_pending_while_the_run_goes_and_missing_when_it_is_over(self):
        # the jobs of a matrix that need a library appear only when that library is built: no record is not a failure while another job runs
        going = [self.job("libazul (lib-ios-sim-mobile)", "queued"), self.job("libazul (lib-linux)", "completed", "success")]
        cell, data, _ = self.cell(going, "AzWidgets", "ios-sim")
        self.assertEqual(cell["status"], "pending")
        self.assertIn("not started yet", cell["reason"])
        self.assertNotIn("AzWidgets/ios-sim", data["summary"]["unexplained_failures"])
        over = [self.job("libazul (lib-linux)", "completed", "success"), self.job("Status table", "in_progress")]   # the report job itself runs
        cell, data, _ = self.cell(over, "AzWidgets", "ios-sim")
        self.assertEqual(cell["status"], "missing")
        self.assertIn("AzWidgets/ios-sim", data["summary"]["unexplained_failures"])

    def test_a_cell_with_a_result_is_what_the_result_says_whatever_the_job_says(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "AzWidgets.linux.result.json").write_text(json.dumps({
                "app": "AzWidgets", "column": "linux", "status": "built", "size": 4096, "shipped_size": 4096, "seconds": 9,
                "engine_crates": [], "artifact": "AzWidgets-linux"}))
            data, _ = demo_apps.status([root], m=self.m, jobs=[self.job(self.apps_job("linux", "AzWidgets"), "in_progress")])
        self.assertEqual(next(r for r in data["apps"] if r["app"] == "AzWidgets")["cells"]["linux"]["status"], "built")

    def test_without_the_state_of_the_jobs_a_cell_without_a_result_is_missing_as_before(self):
        with tempfile.TemporaryDirectory() as d:
            data, _ = demo_apps.status([pathlib.Path(d)], m=self.m)
        cell = next(r for r in data["apps"] if r["app"] == "AzWidgets")["cells"]["linux"]
        self.assertEqual(cell["status"], "missing")
        self.assertEqual(data["summary"]["pending_cells"], 0)

    def test_the_jobs_file_is_one_array_or_one_object_per_line(self):
        jobs = [self.job("Apps (android-arm64)", "queued"), self.job("libazul (lib-linux)", "completed", "success")]
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "array.json").write_text(json.dumps(jobs), encoding="utf-8")
            (root / "lines.json").write_text("\n".join(json.dumps(j) for j in jobs) + "\n", encoding="utf-8")
            (root / "pages.json").write_text(json.dumps(jobs[:1]) + "\n" + json.dumps(jobs[1:]) + "\n", encoding="utf-8")   # gh api --paginate
            for name in ("array.json", "lines.json", "pages.json"):
                got = demo_apps.read_jobs(root / name)
                self.assertEqual(got, {"Apps (android-arm64)": ("queued", None), "libazul (lib-linux)": ("completed", "success")}, name)
            self.assertEqual(demo_apps.read_jobs(root / "none.json"), {})

    def test_the_report_job_hands_the_jobs_to_the_status_command_and_a_table_can_be_made_while_the_run_goes(self):
        yml = (demo_apps.ROOT / ".github" / "workflows" / "demos.yml").read_text(encoding="utf-8")
        self.assertIn("demo-jobs.json", yml)
        self.assertIn("--jobs=demo-jobs.json", yml)
        script = (HERE / "demo_status_now.py").read_text(encoding="utf-8")
        for needle in ('"gh"', "demoresults-", "demolibinfo-", "demosmoke-", "demo_apps.read_jobs", "demo_apps.status", "/actions/runs/"):
            self.assertIn(needle, script)
        self.assertEqual(demo_status_now.wanted_artifacts(["demoapps-linux-0", "demoresults-linux-0", "demolibinfo-lib-linux", "demosmoke-ios",
                                                           "demoe2e-linux", "demo-status", "codegen-tree-Linux"]),
                         ["demolibinfo-lib-linux", "demoresults-linux-0", "demosmoke-ios"])

    def test_the_command_line_reads_the_jobs_flag(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "jobs.json").write_text(json.dumps([self.job("Apps (android-arm64)", "queued")]), encoding="utf-8")
            cwd = os.getcwd()
            try:
                os.chdir(d)
                with contextlib.redirect_stdout(io.StringIO()):
                    demo_apps.main(["status", str(root), f"--jobs={root / 'jobs.json'}"])    # 1: the cells of the jobs the file lacks are missing
                data = json.loads((root / "demo-status.json").read_text(encoding="utf-8"))
            finally:
                os.chdir(cwd)
        cell = next(r for r in data["apps"] if r["app"] == "AzWidgets")["cells"]["android-arm64"]
        self.assertEqual(cell["status"], "pending")


class WorkflowContractTest(unittest.TestCase):
    """.github/workflows/demos.yml reads the plan job's outputs and the fields of its matrix entries: a name that the plan does not
    write is an empty value at run time, found hours into a run. The workflow is read as text (the standard library has no YAML)."""

    def setUp(self):
        self.path = demo_apps.ROOT / ".github" / "workflows" / "demos.yml"
        self.text = self.path.read_text(encoding="utf-8")
        self.plan = demo_apps.plan(demo_apps.load(), e2e=True)

    def jobs(self):
        """{job name: body text} of the `jobs:` section."""
        body = self.text[self.text.index("\njobs:\n"):]
        parts = re.split(r"(?m)^  ([A-Za-z_][\w-]*):[ \t]*$", body)
        return {parts[i]: parts[i + 1] for i in range(1, len(parts) - 1, 2)}

    def test_the_plan_job_hands_on_every_key_the_plan_writes(self):
        outputs = set(re.findall(r"(?m)^      (\w+): \$\{\{ steps\.plan\.outputs\.(\w+) \}\}$", self.jobs()["plan"]))
        self.assertTrue(all(a == b for a, b in outputs), outputs)
        self.assertEqual({a for a, _ in outputs}, set(self.plan))

    def test_every_matrix_field_a_job_reads_is_in_every_entry_of_its_plan_list(self):
        seen = 0
        for name, body in self.jobs().items():
            m = re.search(r"matrix: \$\{\{ fromJSON\(needs\.plan\.outputs\.(\w+)\) \}\}", body)
            if not m:
                continue
            key = m.group(1)
            self.assertIn(key, self.plan, f"{name} reads a list the plan does not write")
            fields = set(re.findall(r"matrix\.(\w+)", body))
            for entry in self.plan[key]:
                missing = sorted(fields - set(entry))
                self.assertEqual(missing, [], f"{name}: matrix.{missing} is in no field of the plan's {key} entry {entry.get('id') or entry.get('leg')}")
            seen += 1
        self.assertGreaterEqual(seen, 10)   # five libs, five apps

    def test_at_most_three_macos_jobs_run_at_the_same_time(self):
        # The macOS runners are the scarce kind (5 at once on the account, shared with every other run): the workflow takes at most three.
        # Two jobs can run together unless one of them needs the other (transitively); a matrix job runs min(max-parallel, entries) of its
        # entries at once. The worst case is the heaviest set of pairwise independent macOS jobs.
        import itertools
        jobs = self.jobs()
        needs = {}
        for name, body in jobs.items():
            m = re.search(r"(?m)^    needs: \[([^\]]*)\]", body)
            needs[name] = [n.strip() for n in m.group(1).split(",")] if m else []

        def ancestors(name, seen=None):
            seen = set() if seen is None else seen
            for n in needs.get(name, []):
                if n not in seen:
                    seen.add(n)
                    ancestors(n, seen)
            return seen

        weight = {}
        for name, body in jobs.items():
            key = re.search(r"matrix: \$\{\{ fromJSON\(needs\.plan\.outputs\.(\w+)\) \}\}", body)
            if key:
                entries = self.plan[key.group(1)]
                if entries and all(str(e.get("os", "")).startswith("macos") for e in entries):
                    limit = re.search(r"(?m)^      max-parallel: (\d+)", body)
                    weight[name] = min(int(limit.group(1)) if limit else len(entries), len(entries))
            elif re.search(r"(?m)^    runs-on: macos", body):
                weight[name] = 1
        self.assertGreaterEqual(len(weight), 5, weight)     # codegen, two libraries, two sets of apps, the iOS boot test
        worst = 0
        for size in range(1, len(weight) + 1):
            for group in itertools.combinations(sorted(weight), size):
                if all(a not in ancestors(b) and b not in ancestors(a) for a, b in itertools.combinations(group, 2)):
                    worst = max(worst, sum(weight[g] for g in group))
        self.assertLessEqual(worst, 3, f"macOS jobs at the same time: {worst} ({weight})")

    def test_no_expression_of_the_matrix_or_the_plan_is_expanded_into_a_script(self):
        # zizmor's template-injection audit (the supply-chain workflow's zizmor job runs it on every workflow file): a `${{ }}` inside a
        # `run:` block is pasted INTO the script, an environment variable is data. The matrix values of the plan reach the shell steps
        # through `env:` (DEMO_KIND, DEMO_TARGET, DEMO_FEATURES, DEMO_LEG, DEMO_APPS, DEMO_LIB_FILE, DEMO_DEPLOYMENT_TARGET, DEMO_VARIANT).
        for name, body in self.jobs().items():
            for run in re.findall(r"(?ms)^        run: (.*?)(?=^        \S|^      - |\Z)", body):
                self.assertNotIn("${{ matrix.", run, f"{name}: a matrix value is expanded into a script")
                self.assertNotIn("${{ needs.plan.outputs.", run, f"{name}: a plan output is expanded into a script")

    def test_the_phone_app_jobs_pass_the_variant_and_the_publish_job_never_reads_the_qa_artifacts(self):
        jobs = self.jobs()
        for name in ("apps_android", "apps_ios"):
            self.assertIn('--variant "$DEMO_VARIANT"', jobs[name], name)
            self.assertIn("DEMO_VARIANT: ${{ matrix.variant }}", jobs[name], name)
        self.assertIn("pattern: demoapps-*", jobs["publish"])
        self.assertNotIn("demoe2e", jobs["publish"])
        for entry in self.plan["apps_android"] + self.plan["apps_ios"]:
            self.assertEqual(entry["artifact"].startswith("demoe2e-"), entry["variant"].startswith("mobile-e2e"))

    def test_the_boot_tests_read_only_the_shipped_apps(self):
        jobs = self.jobs()
        self.assertIn("name: demoapps-android-x86_64", jobs["smoke_android"])
        self.assertIn("name: demoapps-ios-sim", jobs["smoke_ios"])

    def test_the_transport_test_step_of_the_companion_names_a_feature_the_crate_has(self):
        # `cargo test -p azlin-review-link --features <f>` fails with "the package does not have that feature" when it has none: the
        # step may only land together with (or after) the feature, which the companion agent's commit adds
        rust = (demo_apps.ROOT / ".github" / "workflows" / "rust.yml").read_text(encoding="utf-8")
        steps = re.findall(r"cargo test -p azlin-review-link --lib --features (\S+)", rust)
        self.assertEqual(len(steps), 1, "the dll_tests job runs the transport tests of the companion once")
        crate = tomllib_loads((demo_apps.ROOT / "libs" / "review-link" / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertIn(steps[0], crate["features"])
        step = rust[rust.index("Run azlin-review-link transport tests"):]
        step = step[:step.index("\n      - name:")]
        self.assertNotIn("AZ_MAY_LEAVE_OUT", step)                          # a libazul without the engine fails the tests, nothing lets them out
        self.assertIn("AZ_LINK_PATH: ${{ runner.temp }}/azul-cabi", step)   # the libazul the job builds for the other link-dynamic tests
        self.assertIn("zero_test_guard.sh --strict", step)

    def test_rust_yml_hands_the_inputs_to_the_workflow_and_keeps_no_list_of_apps(self):
        rust = (demo_apps.ROOT / ".github" / "workflows" / "rust.yml").read_text(encoding="utf-8")
        self.assertIn("uses: ./.github/workflows/demos.yml", rust)
        self.assertIn("publish: ${{ inputs.publish_demos }}", rust)
        self.assertIn("e2e: ${{ inputs.demos_e2e }}", rust)
        self.assertEqual(demo_apps.check(), [])


class BuildTest(unittest.TestCase):
    def test_a_windows_program_opens_no_console_and_the_settings_reach_the_program_alone(self):
        app = {"cargo_package": "azlin-x", "package": "AzX"}
        cmd = demo_build.desktop_command(app, "", ["f"], app_bundle.windows_link_args("C:/w/AzX.res"))
        self.assertEqual(cmd[:3], ["cargo", "rustc", "--release"])
        behind = cmd[cmd.index("--") + 1:]
        self.assertEqual(behind, ["-C", "link-arg=/SUBSYSTEM:WINDOWS", "-C", "link-arg=/ENTRY:mainCRTStartup", "-C",
                                  "link-arg=/DEPENDENTLOADFLAG:0x800", "-C", "link-arg=C:/w/AzX.res"])
        self.assertEqual(demo_build.desktop_command(app, "t", [])[:2], ["cargo", "build"])
        self.assertNotIn("--", demo_build.desktop_command(app, "t", []))

    def test_a_windows_program_that_would_load_a_library_from_beside_it_is_not_staged(self):
        import test_windows_imports as made  # noqa: E402
        with tempfile.TemporaryDirectory() as folder:
            path = pathlib.Path(folder) / "AzX-windows.exe"
            path.write_bytes(made.program({"KERNEL32.dll": ["ExitProcess"], "dwmapi.dll": ["DwmFlush"]}))
            self.assertIn("dwmapi.dll: DwmFlush", demo_build.check_windows_imports(path, "windows"))
            self.assertEqual(demo_build.check_windows_imports(path, "linux"), "")
            path.write_bytes(made.program({"dwmapi.dll": ["DwmFlush"]}, load_flag=0x800))
            self.assertEqual(demo_build.check_windows_imports(path, "windows"), "")
            self.assertIn("dwmapi.dll", demo_build.check_windows_imports(path, "windows", flag_counts=False))
            path.write_bytes(b"no program")
            self.assertIn("could not be read", demo_build.check_windows_imports(path, "windows"))
        # the other script that makes a program for Windows asks the same question
        self.assertIn("scripts/ci/windows_imports.py", (demo_apps.ROOT / "libs/azproxy/build-release.sh").read_text(encoding="utf-8"))

    def test_the_app_of_a_macos_program_holds_the_library_of_its_on_device_ai(self):
        app = next(a for a in demo_apps.load()["app"] if a["package"] == "AzMail")
        with tempfile.TemporaryDirectory() as d, mock.patch.object(app_bundle.shutil, "which", lambda name: "/bin/true"), \
                mock.patch.object(app_bundle.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "", "")):
            folder = pathlib.Path(d)
            for name in ("AzMail-macos", "localai-runtime-macos-arm64.dylib"):
                (folder / name).write_bytes(name.encode())
            packed = folder / demo_apps.macos_app_name(app, "macos-arm64")
            demo_build.stage_macos_app(app, folder / "AzMail-macos", packed, folder / "localai-runtime-macos-arm64.dylib", "11.0",
                                       {"name": "0.2.0", "build": "7"})
            with tarfile.open(packed) as t:
                held = t.extractfile("Azlin Mail.app/Contents/MacOS/libazul_localai_candle.dylib").read()
                plist = plistlib.loads(t.extractfile("Azlin Mail.app/Contents/Info.plist").read())
        self.assertEqual(held, b"localai-runtime-macos-arm64.dylib")
        self.assertEqual((plist["LSMinimumSystemVersion"], plist["CFBundleVersion"]), ("11.0", "7"))

    def test_the_app_of_azworkspace_holds_azci_and_it_is_the_command_line_build(self):
        app = next(a for a in demo_apps.load()["app"] if a["package"] == "AzWorkspace")
        self.assertEqual([c for c in ("linux", "macos-arm64", "macos-intel", "windows", "ios-device") if demo_apps.brings_azci(app, c)],
                         ["linux", "macos-arm64", "macos-intel"])
        cmd = demo_build.azci_command("x86_64-apple-darwin")
        self.assertEqual(cmd[cmd.index("--features") + 1], "metrics-db,mesh")
        self.assertIn("--no-default-features", cmd)
        self.assertEqual(cmd[-2:], ["--target", "x86_64-apple-darwin"])
        signed = []
        def run(cmd, **_):
            signed.append(cmd)
            return subprocess.CompletedProcess([], 0, "", "")
        with tempfile.TemporaryDirectory() as d, mock.patch.object(app_bundle.shutil, "which", lambda name: "/bin/true"), \
                mock.patch.object(app_bundle.subprocess, "run", side_effect=run):
            folder = pathlib.Path(d)
            for name in ("AzWorkspace-macos", "azci-macos-arm64"):
                (folder / name).write_bytes(name.encode())
            packed = folder / demo_apps.macos_app_name(app, "macos-arm64")
            demo_build.stage_macos_app(app, folder / "AzWorkspace-macos", packed, None, "11.0", {"name": "0.2.0", "build": "7"}, azci=folder / "azci-macos-arm64")
            with tarfile.open(packed) as t:
                held = next(m for m in t.getmembers() if m.name.endswith("/Contents/MacOS/azci"))
                self.assertEqual((t.extractfile(held).read(), held.mode), (b"azci-macos-arm64", 0o755))
        self.assertTrue(any(str(word).endswith("/MacOS/azci") for cmd in signed for word in cmd), "it is signed with the app")

    def test_the_apps_with_on_device_ai_are_built_in_one_group_and_its_job_builds_their_library(self):
        plan = demo_apps.plan(demo_apps.load())
        for key in ("apps_linux", "apps_macos", "apps_windows"):
            for leg in {e["leg"] for e in plan[key]}:
                groups = [e for e in plan[key] if e["leg"] == leg and {"AzMail", "AzMeet"} & set(e["apps"].split())]
                self.assertEqual(len(groups), 1, leg)
                self.assertEqual(groups[0]["runtime_column"], leg)
                self.assertEqual([e for e in plan[key] if e["leg"] == leg and e["runtime_column"] and e is not groups[0]], [])

    def test_a_failed_ai_library_does_not_take_the_other_macos_apps_along(self):
        text = (demo_apps.ROOT / ".github" / "workflows" / "demos.yml").read_text(encoding="utf-8")
        job = text[text.index("\n  apps_macos:\n"):text.index("\n  apps_windows:\n")]
        step = job[job.index("- name: The runtime library"):job.index("- uses:", job.index("- name: The runtime library"))]
        self.assertIn("continue-on-error: true", step)
        self.assertLess(job.index("- name: The runtime library"), job.index("- name: Build "))
        self.assertIn("steps.runtime.outcome == 'success'", job)

    def test_every_app_of_a_release_has_one_version_and_the_number_of_the_run(self):
        with mock.patch.dict(os.environ, {"GITHUB_RUN_NUMBER": "77", "GITHUB_SHA": "abcdef0123"}):
            self.assertEqual(demo_build.version_info(), {"name": demo_apps.azul_version(), "build": "77"})

    def test_the_first_error_is_the_first_compiler_error_with_its_place(self):
        err = {"reason": "compiler-message", "package_id": APP, "message": {
            "level": "error", "message": "cannot find value `x`", "spans": [{"is_primary": True, "file_name": "src/a.rs", "line_start": 7}]}}
        with tempfile.TemporaryDirectory() as d:
            j = pathlib.Path(d) / "b.json"
            j.write_text(json.dumps(err) + "\n")
            e = pathlib.Path(d) / "b.err"
            e.write_text("warning: x\n")
            self.assertEqual(demo_build.first_error(j, e), "AzWidgets: cannot find value `x` (src/a.rs:7)")

    def test_without_json_the_first_error_line_of_the_text_is_taken(self):
        with tempfile.TemporaryDirectory() as d:
            j = pathlib.Path(d) / "b.json"
            j.write_text("")
            e = pathlib.Path(d) / "b.err"
            e.write_text("   Compiling x\nerror: failed to run custom build command for `ring`\nmore\n")
            self.assertEqual(demo_build.first_error(j, e), "error: failed to run custom build command for `ring`")

    def first_error_of(self, text):
        with tempfile.TemporaryDirectory() as d:
            j = pathlib.Path(d) / "b.json"
            j.write_text("")
            e = pathlib.Path(d) / "b.err"
            e.write_text(text)
            return demo_build.first_error(j, e)

    def test_a_link_with_duplicate_c_abi_symbols_says_that_an_engine_crate_was_compiled_into_the_app(self):
        # AzMail on Linux, 2026-11-28: azul-mail-core, azul-appkit and azul-icons-haiku depend on azul-core, whose #[no_mangle] C ABI
        # functions (AzApp_*) are also in the prebuilt libazul.a: rust-lld stops at the first duplicate
        text = ("   Compiling AzMail v0.1.0\nerror: linking with `cc` failed: exit status: 1\n  = note: \"cc\" \"-m64\" ...\n"
                "  = note: rust-lld: error: duplicate symbol: AzApp_getInvocationCtx\n"
                "          >>> defined at host_invoker.rs:547 (core/src/host_invoker.rs:547)\n"
                "          rust-lld: error: duplicate symbol: AzApp_setGenericInvoker\n"
                "          rust-lld: error: duplicate symbol: AzApp_getInvocationCtx\n")
        got = self.first_error_of(text)
        self.assertTrue(got.startswith("engine crate compiled into the app: the link has 2 duplicate C ABI symbols (AzApp_getInvocationCtx, ...)"), got)
        self.assertIn("azul-core", got)
        self.assertLessEqual(len(got), 300)

    def test_the_msvc_linkers_duplicate_symbols_are_named_like_the_lld_ones(self):
        # the first Windows leg (2026-11-28): link.exe says LNK2005 "<symbol> already defined in <rlib>" per symbol and LNK1169 at the end
        text = ("error: linking with `link.exe` failed: exit code: 1169\n"
                "  = note: libazul.rlib(azul_core-bc92.rcgu.o) : error LNK2005: AzApp_getInvocationCtx already defined in libazul_core-d349.rlib(azul_core.o)\n"
                "          libazul.rlib(azul_core-bc92.rcgu.o) : error LNK2005: AzApp_setGenericInvoker already defined in libazul_core-d349.rlib(azul_core.o)\n"
                "          libazul.rlib(azul_core-bc92.rcgu.o) : error LNK2005: AzApp_getInvocationCtx already defined in libazul_core-d349.rlib(azul_core.o)\n"
                "          azul_mail.exe : fatal error LNK1169: one or more multiply defined symbols found\n")
        got = self.first_error_of(text)
        self.assertTrue(got.startswith("engine crate compiled into the app: the link has 2 duplicate C ABI symbols (AzApp_getInvocationCtx, ...)"), got)
        self.assertLessEqual(len(got), 300)

    def test_a_link_with_undefined_symbols_names_the_first_and_counts_the_rest(self):
        text = ("error: linking with `link.exe` failed: exit code: 1181\n  = note: azul.lib(x.o) : error LNK2019: unresolved\n"
                "  = note: /usr/bin/ld: x.o: undefined reference to `XOpenDisplay'\n  = note: /usr/bin/ld: y.o: undefined reference to `glXSwapBuffers'\n")
        self.assertEqual(self.first_error_of(text), "link failed: undefined symbol XOpenDisplay and 1 more")
        self.assertEqual(self.first_error_of("error: linking with `cc` failed: exit status: 1\n  = note: something else\n"),
                         "error: linking with `cc` failed: exit status: 1")     # a link error the reader knows nothing about stays as it is
        self.assertEqual(self.first_error_of("error[E0063]: missing fields `concealed`\n"), "error[E0063]: missing fields `concealed`")

    def test_the_executable_is_the_one_cargo_reports_for_the_package(self):
        with tempfile.TemporaryDirectory() as d:
            j = pathlib.Path(d) / "b.json"
            j.write_text(cargo_json((FACADE, [], "lib", None), (APP, [], "bin", "/t/release/AzWidgets")))
            self.assertEqual(demo_build.executable_of(j, "AzWidgets"), "/t/release/AzWidgets")
            self.assertIsNone(demo_build.executable_of(j, "AzMaps"))


class AndroidLevelsTest(unittest.TestCase):
    """The SDK levels of every APK are recorded in the manifest and are the ones the template of the Android manifest says."""

    def test_the_manifest_records_the_levels_and_the_template_agrees(self):
        m = demo_apps.load()
        self.assertEqual(m["android"], {"min_sdk": 24, "target_sdk": 34})
        self.assertEqual([e for e in demo_apps.check(m) if "SdkVersion" in e or "min_sdk" in e or "target_sdk" in e], [])

    def test_a_level_the_template_does_not_say_is_an_error(self):
        m = demo_apps.load()
        m["android"]["target_sdk"] = 35
        self.assertTrue(any("targetSdkVersion" in e and "35" in e for e in demo_apps.check(m)))
        m = demo_apps.load()
        m["android"]["min_sdk"] = 26
        self.assertTrue(any("minSdkVersion" in e and "26" in e for e in demo_apps.check(m)))

    def test_levels_that_are_no_numbers_or_a_target_below_the_minimum_are_errors(self):
        m = demo_apps.load()
        m["android"] = {"min_sdk": "24", "target_sdk": 34}
        self.assertTrue(any("min_sdk" in e for e in demo_apps.check(m)))
        m["android"] = {"min_sdk": 34, "target_sdk": 24}
        self.assertTrue(any("below" in e for e in demo_apps.check(m)))
        m["android"] = {}
        self.assertTrue(any("target_sdk" in e for e in demo_apps.check(m)))


class FloorApkTest(unittest.TestCase):
    """scripts/floor-apk: the APK of an empty Java Activity that the startup measurements compare the demo apps with: the same
    levels, key and launch path as the demo APKs, and nothing of azul in it."""

    def setUp(self):
        self.dir = demo_apps.ROOT / "scripts" / "floor-apk"

    def test_the_floor_has_the_sdk_levels_of_the_demo_apks(self):
        manifest = (self.dir / "AndroidManifest.xml").read_text(encoding="utf-8")
        android = demo_apps.load()["android"]
        self.assertIn(f'android:minSdkVersion="{android["min_sdk"]}"', manifest)
        self.assertIn(f'android:targetSdkVersion="{android["target_sdk"]}"', manifest)

    def test_the_floor_launches_like_a_demo_app_and_is_a_java_activity_without_a_native_library(self):
        manifest = (self.dir / "AndroidManifest.xml").read_text(encoding="utf-8")
        for needle in ("android.intent.action.MAIN", "android.intent.category.LAUNCHER", 'android:exported="true"',
                       'android:launchMode="singleTop"', 'android:hasCode="true"'):
            self.assertIn(needle, manifest)
        self.assertNotIn("lib_name", manifest)
        java = (self.dir / "FloorActivity.java").read_text(encoding="utf-8")
        self.assertIn("extends Activity", java)
        for forbidden in ("loadLibrary", "extends NativeActivity", "import com.azul"):
            self.assertNotIn(forbidden, java)

    def test_the_build_script_signs_with_the_key_of_the_demo_apks_and_uses_no_cargo(self):
        script = (self.dir / "build.sh").read_text(encoding="utf-8")
        self.assertIn("scripts/android/debug.keystore", script)
        for tool in ("aapt2", "d8", "zipalign", "apksigner", "javac"):
            self.assertIn(tool, script)
        code = "\n".join(l for l in script.splitlines() if not l.lstrip().startswith("#"))
        self.assertNotIn("cargo", code)
        self.assertNotRegex(code, r"\brm\b")   # it is run on developers' machines too: it never deletes
        self.assertEqual(subprocess.run(["bash", "-n", str(self.dir / "build.sh")]).returncode, 0)


class PurposeStringsTest(unittest.TestCase):
    """iOS refuses a camera, a microphone or a location without the Info.plist text that says why (and the engine now refuses to
    start the feature, naming the key): the texts come from the permissions of the app.toml, none is a default of the scripts."""

    def setUp(self):
        self.m = demo_apps.load()

    def app(self, name):
        return next(a for a in self.m["app"] if a["package"] == name)

    def test_the_phone_apps_that_use_the_camera_the_microphone_or_the_location_say_why(self):
        def usage(name):
            return app_meta.usage_texts(self.app(name)["meta"], "ios")
        self.assertIn("NSCameraUsageDescription", usage("AzMeet"))
        self.assertIn("NSMicrophoneUsageDescription", usage("AzMeet"))
        self.assertIn("NSLocationWhenInUseUsageDescription", usage("AzMaps"))
        self.assertIn("NSCameraUsageDescription", usage("AzCompanion"))
        self.assertEqual(usage("AzCalendar"), {})

    def with_permission(self, name, **permission):
        app = self.app(name)
        data = copy.deepcopy(app["meta"].data)
        data["permission"] = [permission]
        app["meta"] = app_meta.AppMeta(data, app["meta"].common, app["meta"].path)
        return demo_apps.check(self.m)

    def test_a_permission_without_its_text_in_a_language_is_an_error(self):
        errors = self.with_permission("AzMaps", kind="location", purpose={"en": "Your position is shown.", "de": " "})
        self.assertTrue(any("AzMaps" in e and "location" in e and "purpose.de" in e for e in errors), errors)

    def test_a_kind_nobody_knows_is_an_error(self):
        errors = self.with_permission("AzMaps", kind="telepathy", purpose={"en": "x", "de": "x"})
        self.assertTrue(any("AzMaps" in e and "telepathy" in e for e in errors), errors)

    def test_the_texts_say_something_to_a_person(self):
        for a in self.m["app"] + self.m["qa_app"]:
            for kind, purpose in a["meta"].permissions:
                for lang, text in purpose.items():
                    self.assertGreaterEqual(len(text), 25, (a["package"], kind, lang))
                    self.assertTrue(text.endswith("."), (a["package"], kind, lang))
                    self.assertNotRegex(text, r"(?i)todo|lorem|xxx|placeholder")

    def test_a_second_id_name_or_permission_in_the_build_list_is_an_error(self):
        with tempfile.TemporaryDirectory() as d:
            path = pathlib.Path(d) / "demo_apps.toml"
            text = demo_apps.MANIFEST.read_text(encoding="utf-8")
            path.write_text(text.replace('package = "AzPaint"\n', 'package = "AzPaint"\nbundle_id = "com.azul.AzPaint"\n'), encoding="utf-8")
            m = demo_apps.load(path)
        self.assertEqual(next(a for a in m["app"] if a["package"] == "AzPaint")["bundle_id"], "io.azlin.paint")
        errors = demo_apps.check(m)
        self.assertTrue(any("AzPaint" in e and "`bundle_id`" in e and "app.toml" in e for e in errors), errors)

    def test_an_app_without_an_app_toml_is_an_error(self):
        self.app("AzPaint")["meta"] = None
        self.assertTrue(any("AzPaint" in e and "app.toml is missing" in e for e in demo_apps.check(self.m)))

    def test_the_ios_build_script_runs_the_symbol_gate_after_the_bundle_and_before_it_signs(self):
        text = (HERE / "build-ios.sh").read_text(encoding="utf-8")
        gate, sign = text.index('python3 "$ASSET_ROOT/scripts/ci/ios_symbol_gate.py"'), text.index("codesign --force")
        self.assertLess(gate, sign)
        self.assertGreater(gate, text.index("strip -S -x"))
        self.assertIn('[[ -f "$ASSET_ROOT/scripts/ci/ios_symbol_gate.py" ]]', text)   # a checkout without the gate builds as before
        for needle in ('--binary "$BUNDLE_DIR/$APP_NAME"', '--min-os "$MIN_OS"', '--sdk "$(xcrun --sdk "$SDK_SHORT" --show-sdk-path)"',
                       "AZ_IOS_SYMBOL_JSON"):
            self.assertIn(needle, text)

    def test_the_builder_names_the_file_the_symbol_gate_writes_its_numbers_to(self):
        self.assertIn("AZ_IOS_SYMBOL_JSON", (HERE / "demo_build.py").read_text(encoding="utf-8"))


class IrohLibraryTest(unittest.TestCase):
    """A phone app that uses azul.iroh must link a libazul that has it: with the lean `mobile` library (no ring, no tokio) its endpoint cannot
    bind on a phone (bind_failure), which is how AzMeet shipped. `demo_apps.py check` reads the sources of every phone app and fails the preflight
    for an app that uses the engine's iroh API and names no iroh library, for its release build and for its QA build."""

    def setUp(self):
        self.m = demo_apps.load()

    def app(self, name):
        return next(a for a in self.m["app"] if a["package"] == name)

    def errors(self, *words):
        return [e for e in demo_apps.check(self.m) if all(w in e for w in words)]

    def test_the_real_manifest_names_an_iroh_library_for_every_app_that_uses_iroh_and_a_lean_one_for_the_rest(self):
        self.assertEqual([e for e in demo_apps.check(self.m) if "iroh" in e], [])
        for name in ("AzMeet", "AzCompanion"):
            self.assertEqual(self.app(name)["mobile_lib"], "mobile-iroh", name)
            self.assertEqual(self.app(name)["e2e_lib"], "mobile-e2e-iroh", name)
            self.assertTrue(self.app(name)["e2e"], name)
        for name in ("AzWidgets", "AzMaps", "AzPaint", "AzWriter"):
            self.assertEqual(self.app(name)["mobile_lib"], "mobile", name)     # no ring and no tokio on the phone for what does not use them
            self.assertEqual(self.app(name)["e2e_lib"], "mobile-e2e", name)

    def test_the_sources_of_azmeet_use_the_iroh_api_and_those_of_the_lean_apps_do_not(self):
        self.assertIn("apps/meet/src/", demo_apps.iroh_use(self.app("AzMeet")))
        for name in ("AzWidgets", "AzMaps", "AzPaint", "AzWriter"):
            self.assertIsNone(demo_apps.iroh_use(self.app(name)), name)
        # AzCompanion reaches iroh through the link crate, not in its own sources: it says so
        self.assertIsNone(demo_apps.iroh_use_in("apps/companion"))
        self.assertEqual(demo_apps.iroh_use(self.app("AzCompanion")), "scripts/demo_apps.toml (iroh = true)")

    def test_an_app_that_uses_iroh_and_links_the_lean_library_fails_the_check_and_names_the_file(self):
        self.app("AzMeet")["mobile_lib"] = "mobile"
        errors = self.errors("AzMeet", "iroh", "mobile_lib")
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("apps/meet/src/", errors[0])
        self.assertIn("bind_failure", errors[0])
        self.assertIn("mobile-iroh", errors[0])

    def test_the_qa_build_of_such_an_app_needs_the_iroh_twin_of_the_qa_library(self):
        self.app("AzMeet")["e2e_lib"] = "mobile-e2e"
        errors = self.errors("AzMeet", "QA lib")
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("mobile-e2e-iroh", errors[0])
        # without e2e the QA library does not matter
        self.app("AzMeet")["e2e"] = False
        self.assertEqual(self.errors("AzMeet", "QA lib"), [])

    def test_an_app_that_declares_iroh_is_held_to_the_same_rule(self):
        self.app("AzWidgets")["iroh"] = True
        errors = self.errors("AzWidgets", "iroh")
        self.assertTrue(any("mobile_lib" in e for e in errors) and any("QA lib" in e for e in errors), errors)
        self.assertTrue(all("scripts/demo_apps.toml (iroh = true)" in e for e in errors if "mobile_lib" in e))

    def test_an_app_that_uses_iroh_on_ios_says_why_it_wants_the_local_network(self):
        app = self.app("AzMeet")
        data = copy.deepcopy(app["meta"].data)
        data["permission"] = [p for p in data["permission"] if p["kind"] != "local_network"]
        app["meta"] = app_meta.AppMeta(data, app["meta"].common, app["meta"].path)
        self.assertTrue(self.errors("AzMeet", "local_network", "NSBonjourServices"))

    def test_an_app_that_only_a_desktop_builds_is_not_held_to_a_phone_library(self):
        self.app("AzMeet")["platforms"] = ["linux", "windows"]
        self.assertEqual(self.errors("AzMeet", "iroh API"), [])

    def test_the_comments_and_the_tests_of_an_app_do_not_count_as_a_use_of_iroh(self):
        with tempfile.TemporaryDirectory() as d:
            crate = pathlib.Path(d) / "examples" / "azul-x-comments"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text('[package]\nname = "AzX"\n')
            (crate / "src" / "lib.rs").write_text("// IrohEndpoint::bind(config) is what the old version did\nfn f() { let x = 1; }\n")
            (crate / "src" / "a_test.rs").write_text("fn t() { IrohEndpoint::bind(c) }\n")
            (crate / "src" / "tests").mkdir()
            (crate / "src" / "tests" / "b.rs").write_text("fn t() { IrohConfig::create() }\n")
            with mock.patch.object(demo_apps, "ROOT", pathlib.Path(d)):
                self.assertIsNone(demo_apps.iroh_use_in("examples/azul-x-comments"))
                (crate / "src" / "lib.rs").write_text("fn f() { let e = IrohEndpoint::bind(config); }\n")
                demo_apps.iroh_use_in.cache_clear()
                self.assertEqual(demo_apps.iroh_use_in("examples/azul-x-comments"), "examples/azul-x-comments/src/lib.rs")
            demo_apps.iroh_use_in.cache_clear()

    def test_the_twins_are_their_plain_libraries_with_iroh_and_nothing_else(self):
        libs = self.m["lib"]
        self.assertEqual(set(libs["mobile-iroh"]["features"].split(",")), set(libs["mobile"]["features"].split(",")) | {"iroh"})
        self.assertEqual(set(libs["mobile-e2e-iroh"]["features"].split(",")), set(libs["mobile-e2e"]["features"].split(",")) | {"iroh"})
        self.assertTrue(libs["mobile-e2e-iroh"]["artifact_only"])
        self.assertEqual(libs["mobile-e2e-iroh"]["targets"], libs["mobile-e2e"]["targets"])

    def test_an_e2e_lib_that_is_no_qa_library_is_an_error(self):
        self.app("AzMeet")["e2e_lib"] = "mobile-iroh"
        self.assertTrue(self.errors("AzMeet", "e2e_lib", "artifact_only"))
        self.app("AzMeet")["e2e_lib"] = "no-such-lib"
        self.assertTrue(self.errors("AzMeet", "e2e_lib"))

    def test_a_qa_build_names_its_own_library_and_the_driver_refuses_another(self):
        with tempfile.TemporaryDirectory() as d:
            argv = ["android", "--target", "x86_64-linux-android", "--libs", d, "--out", str(pathlib.Path(d) / "o"),
                    "--results", str(pathlib.Path(d) / "r")]
            with self.assertRaises(SystemExit) as caught:
                demo_build.main(argv + ["--apps", "AzMeet", "--variant", "mobile-e2e"])
            self.assertIn("mobile-e2e-iroh", str(caught.exception))
            with self.assertRaises(SystemExit):
                demo_build.main(argv + ["--apps", "AzWidgets", "--variant", "mobile-e2e-iroh"])

    def test_the_apps_that_use_iroh_hold_the_wifi_permissions_and_the_others_do_not(self):
        lock = "android.permission.CHANGE_WIFI_MULTICAST_STATE"       # the lock of dll/src/desktop/extra/iroh/multicast_lock.rs
        for name in ("AzMeet", "AzCompanion", "AzChat"):
            asked = app_meta.android_permissions(self.app(name)["meta"])
            self.assertIn(lock, asked, name)
            self.assertIn("android.permission.ACCESS_WIFI_STATE", asked, name)
        self.assertNotIn(lock, app_meta.android_permissions(self.app("AzCalculator")["meta"]))

    def test_azmeet_asks_ios_for_the_local_network_and_the_bonjour_service_of_iroh_in_two_languages(self):
        meta = self.app("AzMeet")["meta"]
        self.assertIn("Wi-Fi", app_meta.apple_plist(meta, "ios")["NSLocalNetworkUsageDescription"])
        self.assertEqual(app_meta.apple_plist(meta, "ios")["NSBonjourServices"], ["_irohv1._udp"])
        self.assertRegex(app_meta.info_strings(meta, "ios", "de"), '"NSLocalNetworkUsageDescription" = "[^"]*WLAN')


class WorkspacePhoneBuildTest(unittest.TestCase):
    """AzWorkspace is built for the phones as the other apps are: the lean phone library, the shipped build and the QA build, and the
    Android entry the activity needs (without it the APK opens to nothing)."""

    def setUp(self):
        self.m = demo_apps.load()
        self.app = next(a for a in self.m["app"] if a["package"] == "AzWorkspace")

    def test_the_manifest_lists_both_phones_and_the_lean_library(self):
        self.assertEqual(sorted(x for x in self.app["platforms"] if x in demo_apps.MOBILE), ["android", "ios"])
        self.assertEqual(self.app["mobile_lib"], "mobile")
        self.assertEqual(self.app["e2e_lib"], "mobile-e2e")      # its QA build links the debug-server twin of the phone library
        self.assertEqual(demo_apps.check(self.m), [])

    def test_the_plan_builds_it_on_every_phone_column_and_its_qa_build_too(self):
        plan = demo_apps.plan(self.m, e2e=True)
        for key in ("apps_android", "apps_ios"):
            legs = {e["leg"] for e in plan[key] if "AzWorkspace" in e["apps"].split() and e["variant"] == ""}
            self.assertEqual(legs, {"android-arm64", "android-x86_64"} if key == "apps_android" else {"ios-device", "ios-sim"}, key)
        qa = {e["leg"] for e in plan["apps_android"] + plan["apps_ios"] if "AzWorkspace" in e["apps"].split() and e["variant"] == "mobile-e2e"}
        self.assertTrue(qa, "the QA build of a phone")

    def test_the_android_entry_is_there_and_an_app_without_it_fails_the_check(self):
        self.assertEqual(demo_apps.android_entry_missing(self.app), "")
        broken = dict(self.app, dir="apps/monitor")           # a desktop app: no ctor function and no dependency
        why = demo_apps.android_entry_missing(broken)
        self.assertIn("#[ctor::ctor]", why)
        self.assertIn("`ctor` dependency", why)
        m = demo_apps.load()
        next(a for a in m["app"] if a["package"] == "AzMonitor")["platforms"].append("android")
        errors = [e for e in demo_apps.check(m) if "AzMonitor" in e and "Android entry" in e]
        self.assertEqual(len(errors), 1, errors)

    def test_every_app_that_lists_android_has_the_entry(self):
        for a in self.m["app"]:
            if "android" in a["platforms"]:
                self.assertEqual(demo_apps.android_entry_missing(a), "", a["package"])


class LibraryDeltaTest(unittest.TestCase):
    """What the iroh libraries add to the plain ones (ring and tokio) is a table of the status: the size and the build seconds of the
    library job, against the closest smaller library of the same target."""

    ANDROID_PLAIN = {"kind": "android", "target": "x86_64-linux-android", "seconds": 384, "size": 51713400,
                     "features": "std,logging,link-static,a11y,map-tiles,pdf,android-activity"}
    ANDROID_IROH = dict(ANDROID_PLAIN, seconds=639, size=61162072, features=ANDROID_PLAIN["features"] + ",iroh")

    def test_the_measured_android_pair_gives_nine_mib_and_four_minutes_more(self):
        # the first emulator runs of 2026-11-26 (run 45773860433: the plain library, run 45773884468: the one with iroh)
        deltas = demo_apps.lib_deltas([self.ANDROID_PLAIN, self.ANDROID_IROH])
        self.assertEqual(len(deltas), 1)
        self.assertEqual((deltas[0]["added"], deltas[0]["size"], deltas[0]["seconds"]), (["iroh"], 9448672, 255))

    def test_a_library_with_no_smaller_sibling_has_no_delta_and_other_targets_do_not_mix(self):
        other = dict(self.ANDROID_IROH, target="aarch64-linux-android")
        self.assertEqual(demo_apps.lib_deltas([self.ANDROID_PLAIN, other]), [])
        self.assertEqual(demo_apps.lib_deltas([self.ANDROID_PLAIN]), [])
        self.assertEqual(demo_apps.lib_deltas([]), [])

    def test_the_closest_smaller_library_is_the_base(self):
        qa = dict(self.ANDROID_PLAIN, seconds=481, size=57808488, features=self.ANDROID_PLAIN["features"] + ",debug-server,e2e-scripting,test-hooks")
        qa_iroh = dict(qa, seconds=700, size=67000000, features=qa["features"] + ",iroh")
        deltas = demo_apps.lib_deltas([self.ANDROID_PLAIN, self.ANDROID_IROH, qa, qa_iroh])
        got = sorted((tuple(d["added"]), d["size"]) for d in deltas)
        # the plain library with iroh against the plain one; the QA library against the plain one; the QA library with iroh against the QA
        # library (it contains the features of the QA library, which are more than the plain one with iroh has): the same "iroh", two sizes
        self.assertEqual(got, [(("debug-server", "e2e-scripting", "test-hooks"), 57808488 - 51713400), (("iroh",), 67000000 - 57808488),
                               (("iroh",), 61162072 - 51713400)])

    def test_the_status_prints_the_delta_with_its_percent_and_keeps_it_in_the_summary(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            for i, lib in enumerate((self.ANDROID_PLAIN, self.ANDROID_IROH)):
                (root / f"l{i}").mkdir()
                (root / f"l{i}" / "libazul.info.json").write_text(json.dumps(lib))
            data, md = demo_apps.status([root], m=demo_apps.load())
        self.assertEqual(data["summary"]["lib_deltas"][0]["added"], ["iroh"])
        self.assertIn("What a library adds to the one without it", md)
        self.assertIn("| x86_64-linux-android (android) | iroh | +9.0 MB (+18 %) | +255 s (+66 %) |", md)

    def test_no_pair_no_table(self):
        data, md = demo_apps.status([], m=demo_apps.load())
        self.assertEqual(data["summary"]["lib_deltas"], [])
        self.assertNotIn("What a library adds", md)

    def test_the_host_target_of_three_systems_is_three_pairs_not_one_mixed_one(self):
        # the first demos run with AzBuilder's library (47869303632): Linux, arm64 macOS and Windows all say target "host", and each
        # library with the debug server was set against the first plain one it met (-133 MB, +164 MB)
        def lib(os_, features, size, seconds):
            return {"kind": "desktop", "target": "host", "host_os": os_, "features": features, "size": size, "seconds": seconds}
        libs = [lib("linux", "dist", 304_000_000, 924), lib("linux", "dist,debug-server", 320_000_000, 838),
                lib("darwin", "dist", 162_000_000, 1379), lib("darwin", "dist,debug-server", 170_000_000, 1666),
                lib("windows", "dist", 327_000_000, 1468), lib("windows", "dist,debug-server", 446_000_000, 1402)]
        got = {d["target"]: (d["size"], d["seconds"]) for d in demo_apps.lib_deltas(libs)}
        self.assertEqual(got, {"host, linux": (16_000_000, -86), "host, darwin": (8_000_000, 287), "host, windows": (119_000_000, -66)})

    def test_a_host_library_without_its_system_keeps_the_old_label(self):
        self.assertEqual(demo_apps.lib_label({"kind": "desktop", "target": "host"}), "host")
        self.assertEqual(demo_apps.lib_label({"kind": "desktop"}), "host")
        self.assertEqual(demo_apps.lib_label({"kind": "desktop", "target": "x86_64-apple-darwin"}), "x86_64-apple-darwin")


class PublishListTest(unittest.TestCase):
    """`demo_publish.py list`: what a publication carries and which files of the manifest it does not (their links read "not available")."""

    def assembled(self, d, names):
        root = pathlib.Path(d)
        run = root / "run" / "demoapps-x"
        run.mkdir(parents=True)
        for n in names:
            (run / n).write_bytes(build_of(n))
        out = root / "release"
        demo_publish.assemble(root / "run", out, "0.2.0", "abc")
        return out

    def test_the_listing_names_the_assets_and_the_files_that_are_missing(self):
        with tempfile.TemporaryDirectory() as d:
            out = self.assembled(d, ["AzWidgets-linux", "AzWidgets-android-x86_64.apk"])
            listing = json.loads((out / "release-assets.json").read_text())
            text = demo_publish.render_listing(listing, demo_apps.load())
        self.assertIn("| AzWidgets-linux.tar.gz | AzWidgets | linux |", text)
        self.assertIn("| AzWidgets-android-x86_64.apk | AzWidgets | android-x86_64 |", text)
        self.assertIn("**2 assets,", text)
        self.assertIn("- AzWidgets: macos-arm64, macos-intel, windows, android-arm64, ios-device, ios-sim", text)
        self.assertIn("- AzMaps: linux, macos-arm64", text)        # every other app is missing everywhere
        self.assertIn('the page reads "not available" for each', text)

    def test_a_publication_of_everything_says_so(self):
        m = demo_apps.load()
        listing = [{"name": demo_apps.release_name(a, c), "app": a["package"], "column": c, "sha256": "0" * 64, "size": 1}
                   for a in m["app"] for c in demo_apps.columns_of(a)]
        text = demo_publish.render_listing(listing, m)
        self.assertIn("Every file of the manifest is in this publication.", text)
        self.assertEqual(demo_publish.unpublished(listing, m), [])

    def test_the_known_failing_reason_travels_with_the_missing_file(self):
        m = demo_apps.load()
        m["app"][0]["known_failing"] = {"ios": "the Simulator shows a black window"}
        missing = demo_publish.unpublished([], m)
        ios = [x for x in missing if x[0] == m["app"][0]["package"] and x[1].startswith("ios")]
        self.assertEqual({x[3] for x in ios}, {"the Simulator shows a black window"})

    def test_the_command_prints_the_listing_and_fails_on_an_empty_one(self):
        with tempfile.TemporaryDirectory() as d:
            out = self.assembled(d, ["AzWidgets-linux"])
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                self.assertEqual(demo_publish.main(["list", "--out", str(out)]), 0)
            self.assertIn("AzWidgets-linux.tar.gz", buf.getvalue())
            empty = pathlib.Path(d) / "empty"
            empty.mkdir()
            (empty / "release-assets.json").write_text("[]")
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(demo_publish.main(["list", "--out", str(empty)]), 1)
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(demo_publish.main(["list", "--out", str(pathlib.Path(d) / "none")]), 1)


class PublishWorkflowTest(unittest.TestCase):
    """.github/workflows/demos-publish.yml uploads the apps of a finished demos run to the release: read as text (no YAML module)."""

    def setUp(self):
        self.text = (demo_apps.ROOT / ".github" / "workflows" / "demos-publish.yml").read_text(encoding="utf-8")
        self.demos = (demo_apps.ROOT / ".github" / "workflows" / "demos.yml").read_text(encoding="utf-8")

    def test_it_is_dispatched_by_hand_and_a_dry_run_by_default(self):
        self.assertIn("workflow_dispatch:", self.text)
        for trigger in ("push:", "pull_request:", "schedule:", "workflow_call:", "workflow_run:"):
            self.assertNotIn("\n  " + trigger, self.text)
        self.assertRegex(self.text, r"(?s)run_id:\s+description: .*?required: true")
        self.assertRegex(self.text, r"(?s)dry_run:\s+description: .*?default: true")

    def test_it_can_write_to_the_release_only_inside_its_one_job(self):
        top = self.text.split("\njobs:\n")[0]
        self.assertIn("permissions:\n  contents: read", top)
        self.assertNotIn("contents: write", top)
        self.assertEqual(self.text.count("contents: write"), 1)
        self.assertIn("    permissions:\n      contents: write\n      actions: read", self.text)

    def test_the_upload_runs_only_when_it_was_asked_for_and_nothing_expands_an_input_into_a_script(self):
        self.assertIn("if: ${{ !inputs.dry_run }}", self.text)
        for run in re.findall(r"(?ms)^        run: (.*?)(?=^        \S|^      - |\Z)", self.text):
            self.assertNotIn("${{", run)

    def test_it_reads_only_the_shipped_artifacts_of_the_run_never_the_qa_builds(self):
        self.assertIn("pattern: demoapps-*", self.text)
        self.assertNotIn("demoe2e", "\n".join(l for l in self.text.splitlines() if not l.lstrip().startswith("#")))
        self.assertIn("run-id: ${{ inputs.run_id }}", self.text)
        self.assertIn("name: demo-status", self.text)

    def test_the_run_must_be_finished_and_a_run_of_rust_yml(self):
        self.assertIn('[ "$status" = completed ]', self.text)
        self.assertIn(".github/workflows/rust.yml*", self.text)
        self.assertIn("*[!0-9]*", self.text)      # a run id is a number

    def test_it_uses_the_same_pinned_actions_as_the_demos_workflow(self):
        for line in re.findall(r"(?m)^\s+- uses: (\S+@[0-9a-f]{40}) # (\S+)", self.text):
            self.assertIn(f"{line[0]} # {line[1]}", self.demos, line)
        self.assertEqual(len(re.findall(r"uses: \S+@", self.text)), len(re.findall(r"uses: \S+@[0-9a-f]{40} # v", self.text)))

    def test_it_assembles_with_the_script_the_demos_workflow_uses_and_lists_what_the_page_will_lack(self):
        self.assertIn("python3 scripts/demo_publish.py assemble --in demo-all --out release-assets", self.text)
        self.assertIn("python3 scripts/demo_publish.py list --out release-assets", self.text)
        self.assertIn("cp demo-status/demo-status.json release-assets/demo-status.json", self.text)


class PageAlignedStatusTest(unittest.TestCase):
    """The 16 KiB page check of the Android libraries is a line of the status table, not only a gate that fails a build: the result of an
    APK says how many of its libraries passed (page_aligned_libs), the info of a library says that it did (page_aligned)."""

    def test_no_test_of_this_file_sees_an_sdk_and_so_none_runs_the_apksigner_of_a_machine_that_has_one(self):
        # a machine with build-tools (ubuntu-latest) makes verify_apk run apksigner on the made-up APK of a test and fail it
        self.assertEqual(os.environ.get("ANDROID_HOME"), "")
        self.assertEqual(os.environ.get("ANDROID_SDK_ROOT"), "")
        with tempfile.TemporaryDirectory() as d:
            tools = pathlib.Path(d) / "build-tools" / "34.0.0"
            tools.mkdir(parents=True)
            (tools / "apksigner").write_text("#!/bin/sh\nexit 1\n")
            (tools / "apksigner").chmod(0o755)
            sys.path.insert(0, str(HERE))
            import test_android_elf_check as t
            apk = pathlib.Path(d) / "AzX.apk"
            t.apk(apk, [("classes.dex", b"dex\n035", False, 0), ("lib/x86_64/libazul.so", t.elf([0x4000] * 3), False, 0)])
            with mock.patch.dict(os.environ, {"ANDROID_HOME": d}):     # the machine HAS an SDK: the apksigner of it fails the APK
                with self.assertRaises(RuntimeError) as caught:
                    demo_build.verify_apk(apk, "x86_64")
            self.assertIn("not validly signed", str(caught.exception))
            self.assertEqual(demo_build.verify_apk(apk, "x86_64"), 1)   # without it, as every test of this file runs: the ELF check only

    def test_the_count_of_the_libraries_of_an_apk_is_returned_by_its_verification(self):
        import android_elf_check
        sys.path.insert(0, str(HERE))
        import test_android_elf_check as t
        with tempfile.TemporaryDirectory() as d:
            path = pathlib.Path(d) / "AzX.apk"
            t.apk(path, [("classes.dex", b"dex\n035", False, 0), ("lib/x86_64/libazul.so", t.elf([0x4000] * 3), False, 0),
                         ("lib/x86_64/libAzX.so", t.elf([0x4000] * 3), False, 0), ("res/mipmap/icon.png", b"png", False, 0)])
            self.assertEqual(android_elf_check.libraries(str(path)), ["lib/x86_64/libazul.so", "lib/x86_64/libAzX.so"])
            self.assertEqual(demo_build.verify_apk(path, "x86_64"), 2)
        self.assertEqual(android_elf_check.libraries("/no/such.apk"), [])

    def test_the_status_shows_the_count_in_the_files_table_and_the_alignment_of_a_library(self):
        m = demo_apps.load()
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "AzWidgets.android-x86_64.result.json").write_text(json.dumps({
                "app": "AzWidgets", "column": "android-x86_64", "status": "built", "size": 2048, "shipped_size": 2048, "seconds": 30,
                "engine_crates": [], "artifact": "AzWidgets-android-x86_64.apk", "page_aligned_libs": 2}))
            (root / "libs").mkdir()
            (root / "libs" / "libazul.info.json").write_text(json.dumps({
                "kind": "android", "target": "x86_64-linux-android", "features": "std", "seconds": 400, "size": 51713400, "page_aligned": True}))
            data, md = demo_apps.status([root], m=m)
        cell = next(r for r in data["apps"] if r["app"] == "AzWidgets")["cells"]["android-x86_64"]
        self.assertEqual(cell["page_aligned_libs"], 2)
        self.assertIn("16 KiB pages: 2 libraries aligned", md)
        self.assertIn("platform checks", md)
        self.assertIn("| 16 KiB pages aligned |", md)

    def test_the_library_script_writes_the_alignment_for_android_only(self):
        text = (HERE / "demo_lib.sh").read_text(encoding="utf-8")
        self.assertIn('info["page_aligned"] = True', text)
        self.assertIn('if kind == "android":', text)


class AbiGuardInitializerTest(unittest.TestCase):
    """`xcrun dyld_info -inits` of an Apple binary lists its initializers (the entries of __init_offsets on iOS, __mod_init_func on macOS).
    The generated ABI guard's load-time entry is ONE of them: dyld_info prints a Rust function pointer anonymously, so ONE entry is the
    expected evidence and none is the failure to look for (the iOS shell agent, from a miniature of the guard)."""

    ONE = "demo-out/apps/AzWidgets-macos [arm64]:\n    -inits:\n        0x00024068  <anon-00024068>\n"
    TWO = ONE + "        0x00031010  _some_c_constructor\n"
    NONE = "demo-out/apps/AzWidgets-macos [arm64]:\n    -inits:\n"

    def test_the_entries_of_the_listing_are_counted(self):
        self.assertEqual(demo_build.count_initializers(self.ONE), 1)
        self.assertEqual(demo_build.count_initializers(self.TWO), 2)
        self.assertEqual(demo_build.count_initializers(self.NONE), 0)
        self.assertEqual(demo_build.count_initializers(""), 0)

    def test_a_machine_without_the_tool_says_nothing(self):
        self.assertIsNone(demo_build.apple_initializers("/no/such/binary", which=lambda name: None))

    def test_the_count_travels_in_the_result_and_the_status_says_one_initializer(self):
        m = demo_apps.load()
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "AzWidgets.ios-sim.result.json").write_text(json.dumps({
                "app": "AzWidgets", "column": "ios-sim", "status": "built", "size": 2048, "shipped_size": 2048, "seconds": 60,
                "engine_crates": [], "artifact": "AzWidgets-ios-sim.app.zip", "initializers": 1}))
            (root / "AzMaps.ios-sim.result.json").write_text(json.dumps({
                "app": "AzMaps", "column": "ios-sim", "status": "built", "size": 2048, "shipped_size": 2048, "seconds": 60,
                "engine_crates": [], "artifact": "AzMaps-ios-sim.app.zip", "initializers": 0}))
            data, md = demo_apps.status([root], m=m)
        cell = next(r for r in data["apps"] if r["app"] == "AzWidgets")["cells"]["ios-sim"]
        self.assertEqual(cell["initializers"], 1)
        self.assertIn("1 initializer", md)
        self.assertNotIn("1 initializers", md)
        # none is the failure to look for
        self.assertEqual(data["summary"]["abi_guard_missing"], ["AzMaps/ios-sim"])
        self.assertIn("0 initializers", md)

    def test_the_build_driver_counts_them_for_the_apple_binaries_only(self):
        text = (HERE / "demo_build.py").read_text(encoding="utf-8")
        self.assertIn("apple_initializers(", text)
        self.assertIn('startswith("macos")', text)


class SymbolGateStatusTest(unittest.TestCase):
    """The numbers of scripts/ci/ios_symbol_gate.py (min_os, imports, unchecked, violations[...]) travel in the small results artifact as
    <App>.<column>.symbols.json (AZ_IOS_SYMBOL_JSON) and the status table shows them next to the iOS files, as information."""

    def test_the_counts_of_the_gate_are_in_the_cell_and_in_the_files_table(self):
        m = demo_apps.load()
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "AzWidgets.ios-sim.result.json").write_text(json.dumps({
                "app": "AzWidgets", "column": "ios-sim", "status": "built", "size": 2048, "shipped_size": 2048, "seconds": 60,
                "engine_crates": [], "artifact": "AzWidgets-ios-sim.app.zip"}))
            (root / "AzWidgets.ios-sim.symbols.json").write_text(json.dumps({
                "min_os": "16.0", "imports": 412, "unchecked": 37, "violations": []}))
            (root / "AzWidgets.ios-sim-e2e.symbols.json").write_text(json.dumps({"min_os": "16.0", "imports": 999, "unchecked": 1, "violations": []}))
            (root / "broken.symbols.json").write_text("{not json")
            data, md = demo_apps.status([root], m=m)
        cell = next(r for r in data["apps"] if r["app"] == "AzWidgets")["cells"]["ios-sim"]
        self.assertEqual(cell["symbols"], {"min_os": "16.0", "imports": 412, "unchecked": 37, "violations": 0})
        self.assertIn("412 imports, 37 unchecked, 0 violations", md)
        self.assertEqual(data["summary"]["symbol_violations"], [])

    def test_a_violation_is_listed_by_app_and_column(self):
        m = demo_apps.load()
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "AzMaps.ios-device.symbols.json").write_text(json.dumps({
                "min_os": "16.0", "imports": 10, "unchecked": 0,
                "violations": [{"name": "_AVCaptureDeviceTypeExternal", "lib": "AVFoundation", "weak": False, "why": "iOS 17.0"}]}))
            data, _ = demo_apps.status([root], m=m)
        self.assertEqual(data["summary"]["symbol_violations"], ["AzMaps/ios-device"])

    def test_an_app_without_the_numbers_shows_nothing(self):
        data, md = demo_apps.status([], m=demo_apps.load())
        cell = next(r for r in data["apps"] if r["app"] == "AzWidgets")["cells"]["ios-sim"]
        self.assertNotIn("symbols", cell)
        self.assertNotIn("unchecked", md)


class FeaturesCommandTest(unittest.TestCase):
    """`demo_apps.py features <leg> <variant>`: the cargo features of a library of the plan, for the scripts that build one by hand
    (scripts/ci/ios_build_qa.sh): the same string the workflow's lib job gets, android-activity included on Android."""

    def features(self, *argv):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            code = demo_apps.main(["features", *argv])
        return code, buf.getvalue().strip()

    def test_the_features_of_a_library_are_the_ones_of_the_plan(self):
        plan = demo_apps.plan(demo_apps.load(), e2e=True)
        for kind in ("android", "ios"):
            for e in plan["libs_" + kind]:
                self.assertEqual(self.features(e["leg"], e["variant"]), (0, e["features"]), e["id"])

    def test_the_qa_variant_and_the_plain_one_differ_by_the_debug_server_and_the_hooks(self):
        _, plain = self.features("ios-sim", "mobile")
        _, qa = self.features("ios-sim", "mobile-e2e")
        self.assertTrue(qa.startswith(plain))
        self.assertEqual(sorted(set(qa.split(",")) - set(plain.split(","))), ["debug-server", "e2e-scripting", "test-hooks"])

    def test_a_library_the_plan_does_not_build_is_an_error(self):
        self.assertEqual(self.features("ios-sim", "no-such-variant")[0], 1)
        self.assertEqual(self.features("linux", "mobile")[0], 1)
        self.assertEqual(self.features("ios-sim")[0], 2)


class IosBuildQaScriptTest(unittest.TestCase):
    """scripts/ci/ios_build_qa.sh: build the Simulator app of one app from the `mobile` and the `mobile-e2e` library and run the QA of
    scripts/ci/ios_qa.sh on each, in ONE macOS job."""

    def setUp(self):
        self.path = HERE / "ci" / "ios_build_qa.sh"
        self.text = self.path.read_text(encoding="utf-8")

    def test_the_script_parses_and_builds_each_variant_with_the_library_the_plan_names(self):
        self.assertEqual(subprocess.run(["bash", "-n", str(self.path)]).returncode, 0)
        for needle in ("demo_apps.py features", "demo_lib.sh ios", "demo_build.py ios", "--variant", "ios_qa.sh", "ios_smoke.sh"):
            self.assertIn(needle, self.text)

    def test_the_qa_variant_gets_the_e2e_session_and_the_plain_one_the_lifecycle_session(self):
        self.assertRegex(self.text, r'mobile-e2e\)[^\n]*session=both')
        self.assertIn("session=qa", self.text)

    def test_the_libraries_are_those_of_the_app_it_is_given_and_not_of_the_word(self):
        # AzMeet and AzCompanion link the iroh libraries, the lean apps the plain ones: the script asks the manifest
        self.assertIn('python3 scripts/demo_apps.py mobile-lib "$app"', self.text)
        self.assertIn('python3 scripts/demo_apps.py e2e-lib "$app"', self.text)
        self.assertIn('demo-out/libs/demolib-$col-$lib', self.text)

    def test_the_script_deletes_nothing(self):
        code = "\n".join(l for l in self.text.splitlines() if not l.lstrip().startswith("#"))
        self.assertNotRegex(code, r"\brm\b")


class MacosBashTest(unittest.TestCase):
    """macOS runners (and Macs) have bash 3.2, where `"${array[@]}"` of an EMPTY array is an "unbound variable" error under `set -u`:
    the first macOS desktop library of the pipeline died at its first command with `target_flag[@]: unbound variable`
    (run 45779775681), because the host build has no --target. The scripts that run on a Mac expand an array only the empty-safe
    way, `${array[@]+"${array[@]}"}`."""

    SCRIPTS = ("demo_lib.sh", "build-ios.sh", "ci/ios_smoke.sh", "ci/ios_build_qa.sh")

    def test_no_script_that_runs_on_a_mac_expands_an_array_the_bash_3_2_cannot(self):
        for name in self.SCRIPTS:
            text = (HERE / name).read_text(encoding="utf-8")
            # an array expansion in double quotes that is not the inner half of `${array[@]+"${array[@]}"}` (that one follows a `+`)
            unsafe = [text.count("\n", 0, m.start()) + 1 for m in re.finditer(r'(?<!\+)"\$\{(\w+)\[@\]\}"', text)]
            self.assertEqual(unsafe, [], f"{name}: lines {unsafe} expand an array that may be empty")

    def test_the_host_build_of_the_desktop_library_survives_an_empty_target(self):
        text = (HERE / "demo_lib.sh").read_text(encoding="utf-8")
        self.assertIn('${target_flag[@]+"${target_flag[@]}"}', text)
        self.assertNotIn('"${target_flag[@]}" -p', text)


class MobileLibCommandTest(unittest.TestCase):
    """`demo_apps.py mobile-lib <package>`: which library variant a phone app links (the manifest's mobile_lib)."""

    def mobile_lib(self, *argv):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf), contextlib.redirect_stderr(io.StringIO()):
            code = demo_apps.main(["mobile-lib", *argv])
        return code, buf.getvalue().strip()

    def test_a_phone_app_names_its_library(self):
        self.assertEqual(self.mobile_lib("AzWidgets"), (0, "mobile"))
        self.assertEqual(self.mobile_lib("AzCompanion"), (0, "mobile-iroh"))

    def test_the_apps_that_use_iroh_name_the_iroh_libraries(self):
        self.assertEqual(self.mobile_lib("AzMeet"), (0, "mobile-iroh"))
        self.assertEqual(self.mobile_lib("AzCompanion"), (0, "mobile-iroh"))
        self.assertEqual(self.mobile_lib("AzWriter"), (0, "mobile"))

    def test_an_app_that_has_no_phone_build_or_is_unknown_is_an_error(self):
        self.assertEqual(self.mobile_lib("AzTerm")[0], 1)                    # a desktop-only app
        self.assertEqual(self.mobile_lib("AzNoSuchApp")[0], 1)
        self.assertEqual(self.mobile_lib()[0], 2)

    def e2e_lib(self, *argv):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf), contextlib.redirect_stderr(io.StringIO()):
            code = demo_apps.main(["e2e-lib", *argv])
        return code, buf.getvalue().strip()

    def test_the_qa_library_of_an_app_is_its_e2e_lib(self):
        self.assertEqual(self.e2e_lib("AzWidgets"), (0, "mobile-e2e"))
        self.assertEqual(self.e2e_lib("AzMeet"), (0, "mobile-e2e-iroh"))
        self.assertEqual(self.e2e_lib("AzCompanion"), (0, "mobile-e2e-iroh"))
        self.assertEqual(self.e2e_lib("AzMail"), (0, "mobile-e2e"))
        self.assertEqual(self.e2e_lib("AzMonitor")[0], 1)        # a desktop app: no QA build
        self.assertEqual(self.e2e_lib()[0], 2)


class AndroidBuildSmokeScriptTest(unittest.TestCase):
    """scripts/ci/android_build_smoke.sh: build the named phone apps for Android x86_64 and boot-test them on the emulator, in ONE job."""

    def setUp(self):
        self.path = HERE / "ci" / "android_build_smoke.sh"
        self.text = self.path.read_text(encoding="utf-8")

    def test_the_script_builds_the_libraries_the_apps_name_then_the_apps_then_runs_the_boot_test_with_the_manifests_expectations(self):
        self.assertEqual(subprocess.run(["bash", "-n", str(self.path)]).returncode, 0)
        order = [self.text.index(n) for n in ("python3 scripts/demo_apps.py mobile-lib", "bash scripts/demo_lib.sh android",
                                              "python3 scripts/demo_build.py android", "bash scripts/ci/android_smoke.sh")]
        self.assertEqual(order, sorted(order))
        for var in ("AZ_SMOKE_TAPS", "AZ_SMOKE_EXPECTS", "AZ_SMOKE_AFTER"):
            self.assertIn(var, self.text)

    def test_it_deletes_only_on_a_runner(self):
        lines = self.text.splitlines()
        for i, line in enumerate(lines):
            if re.search(r"\brm\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(any('GITHUB_ACTIONS' in l for l in lines[max(0, i - 2):i]), line)


class AndroidBuildAllScriptTest(unittest.TestCase):
    """scripts/ci/android_build_all.sh: every phone app and the QA variant of AzWidgets for Android x86_64 in ONE runner job."""

    def setUp(self):
        self.path = HERE / "ci" / "android_build_all.sh"
        self.text = self.path.read_text(encoding="utf-8")

    def test_the_script_parses_and_builds_the_libraries_of_the_plan_then_every_build_of_the_plan_then_checks_the_pages(self):
        self.assertEqual(subprocess.run(["bash", "-n", str(self.path)]).returncode, 0)
        order = [self.text.index(n) for n in ('[ "$kind" = lib ] || continue', 'bash scripts/demo_lib.sh android',
                                              '[ "$kind" = apps ] || continue', "python3 scripts/demo_build.py android --target",
                                              "android_elf_check.py demo-out/apps")]
        self.assertEqual(order, sorted(order))
        self.assertIn("demo_apps.py features", self.text)

    def test_what_it_builds_is_the_plan_of_its_column_the_shipped_apps_and_the_qa_builds_of_every_qa_library(self):
        # the script reads the plan (`plan --e2e`): the libraries and the builds with their variants, none is named in the script, so the
        # QA twin of the iroh library and the QA builds of the apps that use iroh come with it
        plan = demo_apps.plan(demo_apps.load(), e2e=True)
        libs = sorted(e["variant"] for e in plan["libs_android"] if e["leg"] == "android-x86_64")
        self.assertEqual(libs, ["mobile", "mobile-e2e", "mobile-e2e-iroh", "mobile-iroh"])
        builds = {e["variant"]: sorted(e["apps"].split()) for e in plan["apps_android"] if e["leg"] == "android-x86_64"}
        self.assertEqual(builds[""], ["AzCalculator",
                                      "AzCalendar",
                                      "AzChat",
                                      "AzClock",
                                      "AzCompanion",
                                      "AzContacts",
                                      "AzDrive",
                                      "AzERP",
                                      "AzMail",
                                      "AzMaps",
                                      "AzMeet",
                                      "AzNotes",
                                      "AzPaint",
                                      "AzReader",
                                      "AzSheets",
                                      "AzShow",
                                      "AzTasks",
                                      "AzWidgets",
                                      "AzWorkspace",
                                      "AzWriter"])
        self.assertEqual(builds["mobile-e2e"], ["AzCalculator",
                                                "AzCalendar",
                                                "AzClock",
                                                "AzContacts",
                                                "AzDrive",
                                                "AzERP",
                                                "AzMail",
                                                "AzMaps",
                                                "AzNotes",
                                                "AzPaint",
                                                "AzReader",
                                                "AzSheets",
                                                "AzShow",
                                                "AzTasks",
                                                "AzWidgets",
                                                "AzWorkspace",
                                                "AzWriter"])
        self.assertEqual(builds["mobile-e2e-iroh"], ["AzChat", "AzCompanion", "AzMeet", "AzSelfTest"])   # AzSelfTest: QA only, and its LAN row uses iroh
        self.assertIn("plan --e2e", self.text)
        for name in ("mobile-e2e", "mobile-iroh"):
            self.assertNotIn(name, "\n".join(l for l in self.text.splitlines() if not l.lstrip().startswith("#")))

    def legs_of(self, only):
        """The lines the script's plan reader writes (kind, variant, apps...) for android-x86_64, with AZ_ONLY_APPS=`only`: the
        reader itself, cut out of the script and run for real on the real plan."""
        start = self.text.index("python3 - \"$col\" > demo-out/plan-legs.txt <<'PY'\n")
        body_start = self.text.index("\n", start) + 1
        body = self.text[body_start:self.text.index("\nPY\n", body_start)]
        plan = subprocess.run([sys.executable, str(HERE / "demo_apps.py"), "plan", "--e2e"], capture_output=True, text=True, check=True)
        with tempfile.TemporaryDirectory() as d:
            (pathlib.Path(d) / "demo-out").mkdir()
            (pathlib.Path(d) / "demo-out" / "plan.txt").write_text(plan.stdout, encoding="utf-8")
            (pathlib.Path(d) / "scripts").symlink_to(HERE)
            out = subprocess.run([sys.executable, "-c", body, "android-x86_64"], cwd=d, env=dict(os.environ, AZ_ONLY_APPS=only),
                                 capture_output=True, text=True, check=True)
        return [line.split("\t") for line in out.stdout.splitlines()]

    def test_a_run_for_a_few_apps_builds_only_their_libraries_and_their_builds(self):
        # no AZ_ONLY_APPS: every library and every build of the plan, as it was
        everything = self.legs_of("")
        self.assertEqual([l[1] for l in everything if l[0] == "lib"], ["mobile", "mobile-iroh", "mobile-e2e", "mobile-e2e-iroh"])
        # three apps without iroh: the plain library and the QA one, the shipped build and the QA build of those apps, nothing else
        few = self.legs_of("AzMaps AzPaint AzWriter")
        self.assertEqual(few, [["lib", "mobile"], ["lib", "mobile-e2e"],
                               ["apps", "-", "AzMaps AzPaint AzWriter"],
                               ["apps", "mobile-e2e", "AzMaps AzPaint AzWriter"]])
        # an app that uses iroh brings the iroh libraries of its builds
        meet = self.legs_of("AzMeet")
        self.assertEqual(meet, [["lib", "mobile-iroh"], ["lib", "mobile-e2e-iroh"],
                                ["apps", "-", "AzMeet"], ["apps", "mobile-e2e-iroh", "AzMeet"]])

    def test_it_deletes_only_on_a_runner(self):
        lines = self.text.splitlines()
        for i, line in enumerate(lines):
            if re.search(r"\brm\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(any('GITHUB_ACTIONS' in l for l in lines[max(0, i - 2):i]), line)


class IosPlistTest(unittest.TestCase):
    """The Info.plist of an iOS app is rendered by build-ios.sh from its app.toml: this runs those sections of the script for real (bash,
    sed, python3) with the environment demo_build.py gives it and reads the bundle back."""

    def render(self, package, variant="", environment=None):
        text = (HERE / "build-ios.sh").read_text(encoding="utf-8")
        def section(first, last):
            start = text.index(first)
            return text[start:text.index(last, start) + len(last)]
        script = (section('APP_FILES=""\n', "\nfi\n") + section('PLIST_EXTRA_FILE="$(mktemp)"', '"${PLIST_EXTRA_FILE:?}"')
                  + "\n" + section("HAVE_ICON=0\n", "plistlib.FMT_XML)\nPY\n"))
        app = next(a for a in demo_apps.load()["app"] if a["package"] == package)
        with tempfile.TemporaryDirectory() as d:
            bundle = pathlib.Path(d) / f"{package}.app"
            bundle.mkdir()
            identity = demo_build.identity_env(app, variant) if environment is None else environment
            env = dict(os.environ, **identity, ASSET_ROOT=str(demo_apps.ROOT), APP_NAME=package, WORKSPACE_ROOT=d, TARGET="aarch64-apple-ios",
                       BUNDLE_ID="org.example.none", DISPLAY_NAME="none", VERSION="0.2.0", BUILD="1", MIN_OS="16.0", IS_SIM="0",
                       BUNDLE_DIR=str(bundle))
            subprocess.run(["bash", "-c", "set -euo pipefail\n" + script], env=env, check=True)
            files = {p.relative_to(bundle).as_posix(): p.read_bytes() for p in bundle.rglob("*") if p.is_file()}
            return plistlib.loads(files["Info.plist"]), app, files

    def test_the_companion_asks_for_the_local_network_and_names_the_bonjour_service_of_its_link(self):
        plist, app, _ = self.render("AzCompanion")
        # without these two keys iOS refuses the lookup of the Mac (the denied prompt is what its "Local Network is off" screen shows)
        texts = app_meta.usage_texts(app["meta"], "ios")
        self.assertEqual(plist["NSLocalNetworkUsageDescription"], texts["NSLocalNetworkUsageDescription"])
        self.assertEqual(plist["NSBonjourServices"], ["_irohv1._udp"])
        self.assertEqual(plist["NSCameraUsageDescription"], texts["NSCameraUsageDescription"])

    def test_an_app_that_uses_no_capability_asks_for_none(self):
        plist, _, _ = self.render("AzWidgets")
        self.assertNotIn("NSBonjourServices", plist)
        self.assertFalse([k for k in plist if k.endswith("UsageDescription")])

    def test_the_meeting_app_says_why_it_wants_the_camera_and_the_microphone_in_both_languages(self):
        plist, app, files = self.render("AzMeet")
        self.assertEqual(sorted(k for k in plist if k.endswith("UsageDescription")),
                         ["NSCameraUsageDescription", "NSLocalNetworkUsageDescription", "NSMicrophoneUsageDescription"])
        german = files["de.lproj/InfoPlist.strings"].decode("utf-8")
        for key in app_meta.usage_texts(app["meta"], "ios"):
            self.assertIn(f'"{key}" = ', german)
        self.assertIn('"CFBundleDisplayName" = "Azlin Meet";', german)

    def test_the_bundle_has_the_names_the_privacy_manifest_and_the_icon_of_the_app(self):
        plist, _, files = self.render("AzShow")
        self.assertEqual(plist["CFBundleDisplayName"], "Azlin Present")
        self.assertIn('"CFBundleDisplayName" = "Azlin Präsentationen";', files["de.lproj/InfoPlist.strings"].decode("utf-8"))
        self.assertEqual(plist["CFBundleLocalizations"], ["en", "de"])
        self.assertEqual(plist["UIDeviceFamily"], [1, 2])
        self.assertIs(plistlib.loads(files["PrivacyInfo.xcprivacy"])["NSPrivacyTracking"], False)
        for name, size in app_icons.IOS.items():
            self.assertEqual(struct.unpack(">IIBB", files[name][16:26]), (size, size, 8, 2), "an iOS icon has no alpha")
        self.assertEqual(plist["CFBundleIcons"]["CFBundlePrimaryIcon"]["CFBundleIconFiles"], ["AppIcon60x60"])

    def test_a_qa_build_says_so_behind_its_name(self):
        plist, _, files = self.render("AzMeet", variant="mobile-e2e-iroh")
        self.assertEqual(plist["CFBundleDisplayName"], "Azlin Meet e2e")
        self.assertIn('"CFBundleDisplayName" = "Azlin Meet e2e";', files["de.lproj/InfoPlist.strings"].decode("utf-8"))

    def test_an_app_that_is_not_ours_keeps_what_its_builder_says(self):
        plist, _, _ = self.render("AzWidgets", environment={"AZ_IOS_USAGE": 'NSCameraUsageDescription=Tom & "Jerry" <b>look</b>.'})
        self.assertEqual(plist["CFBundleIdentifier"], "org.example.none")
        # the texts are escaped: a quote, an ampersand and a tag are text, not markup
        self.assertEqual(plist["NSCameraUsageDescription"], 'Tom & "Jerry" <b>look</b>.')

    def test_a_missing_icon_stops_the_build(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"AZ_APP_ICONS": d}), contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(subprocess.CalledProcessError) as caught:
                self.render("AzWidgets")
        self.assertEqual(caught.exception.returncode, 10)

    def test_every_phone_app_renders_a_plist_with_its_identity_and_the_oldest_ios(self):
        for app in demo_apps.load()["app"]:
            if "ios" not in app["platforms"]:
                continue
            plist, _, _ = self.render(app["package"])
            self.assertEqual(plist["CFBundleIdentifier"], app["bundle_id"], app["package"])
            self.assertTrue(plist["CFBundleIdentifier"].startswith("io.azlin."), app["package"])
            self.assertEqual(plist["CFBundleExecutable"], app["package"])
            self.assertEqual(plist["MinimumOSVersion"], "16.0")


class AndroidIdentityTest(unittest.TestCase):
    """The manifest and the resources of an APK, by the sections of build-android.sh that write them (no SDK: aapt2 is not run)."""

    def render(self, package, environment=None):
        text = (HERE / "build-android.sh").read_text(encoding="utf-8")
        def section(first, last):
            start = text.index(first)
            return text[start:text.index(last, start) + len(last)]
        script = ('HAS_JAVA=1\nCONFIG_CHANGES_EXTRA=""\n' + section('APP_RES=""\n', 'mkdir -p "$BUILD_DIR/lib/$ABI"')
                  + "\n" + section('MANIFEST_TEMPLATE="$ASSET_ROOT', '-z "$ICON_ATTR" && "${AZ_ANDROID_NO_ICON:-}" != "1" ]]; then\n')
                  + ":\nfi\n" + section('TEMPLATE_PERMISSIONS=()', '"$MANIFEST_TEMPLATE" > "$MANIFEST_OUT"'))
        app = next(a for a in demo_apps.load()["app"] if a["package"] == package)
        with tempfile.TemporaryDirectory() as d:
            identity = demo_build.identity_env(app) if environment is None else environment
            env = dict(os.environ, **identity, ASSET_ROOT=str(demo_apps.ROOT), WORKSPACE_ROOT=d, APP_NAME=package, ABI="x86_64",
                       PACKAGE="org.example.none", LABEL="none", LIB_NAME="x", VERSION_CODE="7", VERSION_NAME="0.2.0")
            subprocess.run(["bash", "-c", "set -euo pipefail\n" + script], env=env, check=True)
            build = pathlib.Path(d) / "target" / "android-bundle" / f"{package}-x86_64"
            files = {p.relative_to(build).as_posix(): p.read_bytes() for p in build.rglob("*") if p.is_file()}
            root = ElementTree.fromstring(files["AndroidManifest.xml"])
            space = "{http://schemas.android.com/apk/res/android}"
            asked = [e.get(space + "name").replace("android.permission.", "") for e in root.iter("uses-permission")]
            return root, asked, root.find("application").get(space + "label"), files

    def test_an_app_without_capabilities_asks_for_the_three_every_app_keeps(self):
        root, asked, label, files = self.render("AzCalculator")
        self.assertEqual(root.get("package"), "io.azlin.calculator")
        self.assertEqual(asked, ["INTERNET", "ACCESS_NETWORK_STATE", "VIBRATE"])
        self.assertEqual(label, "@string/app_name")
        self.assertIn('<string name="app_name">Azlin Rechner</string>', files["res/values-de/strings.xml"].decode("utf-8"))
        self.assertIn("res/mipmap-xxxhdpi/ic_launcher.png", files)
        self.assertIn("res/mipmap-anydpi-v26/ic_launcher.xml", files)
        self.assertIn("res/values/azul_theme.xml", files)

    def test_a_meeting_asks_for_what_it_uses_and_each_once(self):
        _, asked, _, _ = self.render("AzMeet")
        self.assertEqual(asked, ["INTERNET", "ACCESS_NETWORK_STATE", "VIBRATE", "CAMERA", "RECORD_AUDIO", "ACCESS_WIFI_STATE",
                                 "CHANGE_WIFI_MULTICAST_STATE", "POST_NOTIFICATIONS", "RECEIVE_BOOT_COMPLETED"])

    def test_the_notifications_of_an_app_that_posts_them_are_asked_for_once(self):
        _, asked, _, _ = self.render("AzClock")
        self.assertEqual(asked.count("POST_NOTIFICATIONS"), 1)
        self.assertNotIn("USE_BIOMETRIC", asked)

    def test_no_file_or_setting_of_an_app_goes_into_a_backup_or_to_a_new_phone(self):
        root, _, _, files = self.render("AzMail")
        space = "{http://schemas.android.com/apk/res/android}"
        application = root.find("application")
        self.assertEqual(application.get(space + "allowBackup"), "false")
        self.assertEqual(application.get(space + "dataExtractionRules"), "@xml/azul_data_rules")
        rules = ElementTree.fromstring(files["res/xml/azul_data_rules.xml"])
        domains = {prefix + name for prefix in ("", "device_") for name in ("root", "file", "database", "sharedpref")} | {"external"}
        for way in ("cloud-backup", "device-transfer"):
            self.assertEqual({(e.tag, e.get("domain"), e.get("path")) for e in rules.find(way)}, {("exclude", name, ".") for name in domains}, way)

    def build(self, **settings):
        """build-android.sh, started like a job that only makes the APK. It ends before cargo when it has no key."""
        done = subprocess.run(["bash", str(HERE / "build-android.sh"), "aarch64-linux-android", "AzX", "org.example.x"], capture_output=True, text=True,
                              env={"PATH": "/usr/bin:/bin", "HOME": "/nonexistent", "AZ_ANDROID_NO_DEPLOY": "1", **settings}, timeout=60)
        return done.returncode, done.stdout, done.stderr.splitlines()

    def test_an_apk_to_hand_on_is_not_built_without_a_key(self):
        code, out, said = self.build()
        self.assertEqual((code, out, len(said)), (8, "", 1), said)
        self.assertIn("no key to sign the APK with", said[0])
        code, out, said = self.build(AZ_ANDROID_KEYSTORE="/nonexistent/our.keystore")
        self.assertEqual((code, out, said), (8, "", ["AZ_ANDROID_KEYSTORE=/nonexistent/our.keystore is not a file"]))

    def test_whoever_only_makes_an_apk_says_which_key_it_gets(self):
        """`azul-doc mobile` and demo_build.py let build-android.sh make the APK and nothing else. Without a word about the key it ends with code 8."""
        root = HERE.parent
        files = [p for folder in ("doc/src", "scripts", ".github/workflows") for p in sorted((root / folder).rglob("*")) if p.suffix in (".rs", ".py", ".sh", ".yml")]
        texts = {p.relative_to(root).as_posix(): p.read_text(encoding="utf-8", errors="replace") for p in files}
        callers = {name for name, text in texts.items() if "ANDROID_NO_DEPLOY" in text}
        self.assertLessEqual({"doc/src/mobile/run.rs", "scripts/demo_build.py"}, callers)
        self.assertEqual([name for name in sorted(callers) if not re.search("ANDROID_(DEBUG_KEY|KEYSTORE)", texts[name])], [])

    def test_an_app_that_is_not_ours_keeps_the_permissions_of_the_template(self):
        root, asked, label, _ = self.render("AzCalculator", environment={"AZ_ANDROID_PERMISSIONS": "android.permission.CAMERA"})
        self.assertEqual((root.get("package"), label), ("org.example.none", "none"))
        self.assertIn("POST_NOTIFICATIONS", asked)
        self.assertIn("CAMERA", asked)


class DocumentsDeclarationTest(unittest.TestCase):
    """The files and links an app opens ([[document]] and [links] of its app.toml): ONE place, read by both phone builds."""

    def test_an_app_that_declares_nothing_gets_no_environment(self):
        self.assertEqual(demo_build.documents_env({"package": "AzX"}, pathlib.Path(tempfile.mkdtemp())), {})

    def test_the_declarations_reach_the_build_scripts_as_a_json_file(self):
        work = pathlib.Path(tempfile.mkdtemp())
        app = {"documents": [{"name": "E-book", "extensions": ["epub"], "mime": ["application/epub+zip"]}],
               "links": {"schemes": ["azreader"]}}
        env = demo_build.documents_env(app, work)
        data = json.loads(pathlib.Path(env["AZ_DOCUMENTS"]).read_text(encoding="utf-8"))
        self.assertEqual(data["documents"][0]["name"], "E-book")
        self.assertEqual(data["links"], {"schemes": ["azreader"]})

    def test_the_shipped_manifest_declares_valid_types_for_the_qa_app(self):
        manifest = demo_apps.load()
        self_test = next(a for a in manifest["qa_app"] if a["package"] == "AzSelfTest")
        self.assertTrue(self_test.get("documents"), "AzSelfTest declares what it opens: the rows files.open_in / files.share_in need it")
        import documents_manifest
        self.assertEqual(documents_manifest.validate(self_test["documents"], self_test.get("links")), [])

    def test_a_hostile_declaration_fails_the_check_with_its_reason(self):
        manifest = copy.deepcopy(demo_apps.load())
        app = next(a for a in manifest["app"] if "android" in a["platforms"])
        app["documents"] = [{"name": "x", "extensions": ["a\"><evil/>"], "mime": []}]
        errors = demo_apps.check(manifest)
        self.assertTrue(any(app["package"] in e and "extensions" in e for e in errors), errors)

    def test_declaring_types_for_an_app_with_no_phone_build_is_an_error(self):
        manifest = copy.deepcopy(demo_apps.load())
        app = next(a for a in manifest["app"] if not any(p in a["platforms"] for p in ("android", "ios")))
        app["documents"] = [{"name": "x", "extensions": ["a"], "mime": []}]
        errors = demo_apps.check(manifest)
        self.assertTrue(any(app["package"] in e and "no phone" in e for e in errors), errors)


ANDROID_DUMP = """<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
  <node index="0" text="" class="android.widget.FrameLayout" bounds="[0,0][1080,2400]">
    <node index="0" text="Demo Mac" content-desc="" class="android.view.View" bounds="[40,100][600,180]" />
    <node index="1" text="" content-desc="Remote" class="android.view.View" bounds="[0,2200][540,2400]" />
    <node index="2" text="Tone" content-desc="Quick button: Tone" class="android.view.View" bounds="[0,1800][270,1900]" />
  </node>
</hierarchy>
"""
IDB_DUMP = json.dumps([{"AXLabel": "Demo Mac", "type": "StaticText", "frame": {"x": 10, "y": 50, "width": 200, "height": 30}},
                       {"AXLabel": None, "AXValue": "Remote", "title": None, "frame": {"x": 0, "y": 800, "width": 100, "height": 40}}])


class UiFindTest(unittest.TestCase):
    """scripts/ci/ui_find.py: is a text on the screen, by the accessibility dump of uiautomator (Android) or idb (iOS)?"""

    def find(self, text, *words):
        with tempfile.TemporaryDirectory() as d:
            path = pathlib.Path(d) / "dump"
            path.write_text(text, encoding="utf-8")
            return ui_find.find(str(path), list(words))

    def test_a_text_or_a_content_description_of_the_android_dump_is_found_whatever_its_case(self):
        got = self.find(ANDROID_DUMP, "Demo Mac", "remote", "Quick button", "Connect to AzReview")
        self.assertEqual(got, {"Demo Mac": True, "remote": True, "Quick button": True, "Connect to AzReview": False})

    def test_a_label_or_a_value_of_the_idb_dump_is_found(self):
        got = self.find(IDB_DUMP, "demo mac", "Remote", "Files")
        self.assertEqual(got, {"demo mac": True, "Remote": True, "Files": False})

    def test_a_dump_that_cannot_be_read_finds_nothing(self):
        self.assertEqual(self.find("<hierarchy><node text='Demo Mac'", "Demo Mac"), {"Demo Mac": False})
        self.assertEqual(self.find("", "Demo Mac"), {"Demo Mac": False})
        self.assertEqual(ui_find.find("/no/such/dump", ["Demo Mac"]), {"Demo Mac": False})

    def test_the_command_prints_the_answer_as_json(self):
        with tempfile.TemporaryDirectory() as d:
            path = pathlib.Path(d) / "dump.xml"
            path.write_text(ANDROID_DUMP, encoding="utf-8")
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                self.assertEqual(ui_find.main([str(path), "Demo Mac", "Settings"]), 0)
            self.assertEqual(json.loads(buf.getvalue()), {"Demo Mac": True, "Settings": False})
            self.assertEqual(ui_find.main([]), 2)


class AfterTapTest(unittest.TestCase):
    """What must be on the screen once the button the manifest names was pressed (AzCompanion: the remote with its pretend Mac, and
    the pairing screen gone): the texts come from [app.smoke] after_tap and after_tap_gone."""

    BASE = {"alive": True, "alive_after": True, "screen_nonblank": True, "home_similarity": 0.2, "differs_from_home": True}

    def tap(self, **kw):
        return {**self.BASE, "tap": {"label": "Try without Mac", "alive": True, "fatal": None, "changed_screen": True, **kw}}

    def test_the_remote_is_there_and_the_pairing_screen_is_gone(self):
        facts = self.tap(after_found={"Demo Mac": True}, after_present={"Connect to AzReview": False})
        self.assertEqual(smoke_verdict.judge(facts), (True, "alive twice, on the screen, drawn, no fatal line"))

    def test_a_text_that_does_not_come_up_fails_the_app_and_says_which(self):
        passed, reason = smoke_verdict.judge(self.tap(after_found={"Demo Mac": False}, after_present={"Connect to AzReview": False}))
        self.assertFalse(passed)
        self.assertIn('"Try without Mac"', reason)
        self.assertIn('"Demo Mac"', reason)
        self.assertIn("does not show", reason)

    def test_a_text_that_must_be_gone_but_is_still_there_fails_the_app(self):
        passed, reason = smoke_verdict.judge(self.tap(after_found={"Demo Mac": True}, after_present={"Connect to AzReview": True}))
        self.assertFalse(passed)
        self.assertIn('"Connect to AzReview"', reason)
        self.assertIn("still shows", reason)

    def test_a_screen_that_did_not_change_is_the_first_thing_said(self):
        passed, reason = smoke_verdict.judge(self.tap(changed_screen=False, screen_similarity=1.0, after_found={"Demo Mac": False}))
        self.assertFalse(passed)
        self.assertIn("changed nothing", reason)

    def test_the_result_file_carries_the_questions_and_the_answers(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "home.png").write_bytes(synthetic_png(96, 160, home_screen))
            (root / "before.png").write_bytes(synthetic_png(96, 160, app_screen))
            (root / "after.png").write_bytes(synthetic_png(96, 160, lambda x, y: (30, 90, 200, 255) if (x + y) % 5 else (250, 250, 250, 255)))
            (root / "tap.json").write_text(json.dumps({"label": "Try", "found": "by its name", "alive": True, "fatal": None,
                                                       "after_found": {"Demo Mac": True}, "after_present": {"Connect to AzReview": False}}))
            argv = ["--out", str(root / "r.json"), "--app", "AzX", "--id", "x", "--alive", "1", "--alive-after", "1",
                    "--baseline", str(root / "home.png"), "--after", str(root / "before.png"), "--tap", str(root / "tap.json"),
                    "--tap-before", str(root / "before.png"), "--tap-after", str(root / "after.png")]
            self.assertEqual(smoke_verdict.main(argv), 0)
            tap = json.loads((root / "r.json").read_text())["tap"]
            self.assertEqual((tap["after_found"], tap["after_present"]), ({"Demo Mac": True}, {"Connect to AzReview": False}))

    def test_the_manifest_names_them_for_the_companion_and_the_plan_hands_them_on(self):
        m = demo_apps.load()
        smoke = next(a for a in m["app"] if a["package"] == "AzCompanion")["smoke"]
        self.assertEqual(smoke["after_tap"], ["Demo Mac"])
        self.assertEqual(smoke["after_tap_gone"], ["Connect to AzReview"])
        self.assertEqual(json.loads(demo_apps.plan(m)["smoke_after"]),
                         {"AzCompanion": {"found": ["Demo Mac"], "gone": ["Connect to AzReview"], "probe_tap": "", "probe_found": []}})

    def test_a_first_press_with_a_short_effect_is_looked_at_one_second_after_it(self):
        # a key that only shows a toast of 2.5 s: if it is on the screen 1 s after the press, a tap reaches the app's callbacks; if not,
        # none does (the input path)
        passed, reason = smoke_verdict.judge(self.tap(probe_label="Scan QR code", probe_found={"Scanning the code": False},
                                                      after_found={"Demo Mac": True}))
        self.assertFalse(passed)
        self.assertIn('1 s after pressing "Scan QR code"', reason)
        self.assertIn('"Scanning the code"', reason)
        self.assertTrue(smoke_verdict.judge(self.tap(probe_label="Scan QR code", probe_found={"Scanning the code": True},
                                                     after_found={"Demo Mac": True}))[0])

    def test_the_probe_answers_come_from_the_dump_of_that_moment(self):
        env = {"AZ_SMOKE_AFTER": json.dumps({"AzCompanion": {"found": ["Demo Mac"], "gone": [], "probe_tap": "Scan QR code",
                                                              "probe_found": ["scanning the code"]}})}
        with tempfile.TemporaryDirectory() as d:
            path = pathlib.Path(d) / "probe.xml"
            path.write_text('<hierarchy><node text="Scanning the code comes with the next version." content-desc="" /></hierarchy>')
            self.assertEqual(ui_find.probe(str(path), "AzCompanion", env), {"probe_label": "Scan QR code", "probe_found": {"scanning the code": True}})
            self.assertEqual(ui_find.probe(str(path), "AzWidgets", env), {})
            self.assertEqual(ui_find.probe_label("AzCompanion", env), "Scan QR code")
            self.assertEqual(ui_find.probe_label("AzWidgets", env), "")

    def test_a_probe_needs_a_tap_and_a_list_of_texts(self):
        m = demo_apps.load()
        next(a for a in m["app"] if a["package"] == "AzWidgets")["smoke"] = {"probe_tap": "X", "probe_after": ["y"]}
        self.assertTrue(any("AzWidgets" in e and "probe" in e and "tap" in e for e in demo_apps.check(m)))
        m = demo_apps.load()
        next(a for a in m["app"] if a["package"] == "AzCompanion")["smoke"]["probe_after"] = "text"
        self.assertTrue(any("AzCompanion" in e and "probe_after" in e and "list" in e for e in demo_apps.check(m)))
        m = demo_apps.load()
        next(a for a in m["app"] if a["package"] == "AzCompanion")["smoke"]["probe_tap"] = ""
        self.assertTrue(any("AzCompanion" in e and "probe_tap" in e for e in demo_apps.check(m)))

    def test_the_probe_can_be_left_out_and_the_build_and_boot_script_can_run_both_ways(self):
        # run 45787048273: the key pressed after the toast of the probe did nothing, and the page scrolled; whether the toast layer
        # or the key is at fault is told by the same test with the key pressed FIRST, in a fresh process
        smoke = (HERE / "ci" / "android_smoke.sh").read_text(encoding="utf-8")
        self.assertIn('AZ_SMOKE_NO_PROBE', smoke)
        build = (HERE / "ci" / "android_build_smoke.sh").read_text(encoding="utf-8")
        self.assertIn("AZ_SMOKE_BOTH_WAYS", build)
        self.assertIn("AZ_SMOKE_NO_PROBE=1 bash scripts/ci/android_smoke.sh demo-out/smoke-noprobe", build)

    def test_the_android_boot_test_turns_the_apps_info_log_on_for_an_app_with_a_press(self):
        text = (HERE / "ci" / "android_smoke.sh").read_text(encoding="utf-8")
        # AZ_LOG=info: the app's own lines of what a press did ("tap <Action>"); AZ_SMOKE_LOG=debug adds the shell's `[Android] motion
        # <Down|Up> at (x,y) -> <result>` line per touch event
        self.assertIn('setprop debug.az.log "${AZ_SMOKE_LOG:-info}"', text)
        self.assertIn("screenshot-probe.png", text)
        self.assertIn("--probe-label", text)

    def test_a_text_after_a_tap_needs_a_tap_and_is_a_list_of_texts(self):
        m = demo_apps.load()
        app = next(a for a in m["app"] if a["package"] == "AzWidgets")
        app["smoke"] = {"after_tap": ["Demo Mac"]}
        self.assertTrue(any("AzWidgets" in e and "after_tap" in e and "tap" in e for e in demo_apps.check(m)))
        m = demo_apps.load()
        next(a for a in m["app"] if a["package"] == "AzCompanion")["smoke"]["after_tap"] = "Demo Mac"
        self.assertTrue(any("AzCompanion" in e and "after_tap" in e and "list" in e for e in demo_apps.check(m)))

    def test_both_boot_tests_look_at_the_screen_after_the_press(self):
        for name in ("android_smoke.sh", "ios_smoke.sh"):
            text = (HERE / "ci" / name).read_text(encoding="utf-8")
            self.assertIn("AZ_SMOKE_AFTER", text, name)
            self.assertIn("ui_find.py", text, name)
            self.assertIn("--probe-label", text, name)     # the first press with a short effect (a toast), looked at 1 s after it
            self.assertIn("screenshot-probe.png", text, name)


class ApkGateTest(unittest.TestCase):
    """verify_apk is the gate of a built APK: what the phone checks before it runs anything, and that every library of it can be
    loaded on a device with 16 KiB pages (scripts/android_elf_check.py)."""

    def setUp(self):
        # verify_apk runs apksigner and aapt2 of the SDK's build-tools when the machine has them (ubuntu-latest has: its preflight job
        # ran them on these made-up APKs, which have no manifest, and failed); these tests are about the ELF check, so they see no SDK
        patcher = mock.patch.dict(os.environ, {"ANDROID_HOME": "", "ANDROID_SDK_ROOT": ""})
        patcher.start()
        self.addCleanup(patcher.stop)

    def make_apk(self, root, aligns, name="AzX.apk"):
        sys.path.insert(0, str(HERE))
        import test_android_elf_check as t
        path = pathlib.Path(root) / name
        t.apk(path, [("classes.dex", b"dex\n035", False, 0),
                     ("lib/arm64-v8a/libazul.so", t.elf(aligns), False, 0),
                     ("lib/arm64-v8a/libazul_x.so", t.elf(aligns), False, 0)])
        return path

    def test_an_apk_with_4_kib_libraries_is_a_failed_app_that_names_the_file(self):
        with tempfile.TemporaryDirectory() as d:
            with self.assertRaises(RuntimeError) as caught:
                demo_build.verify_apk(self.make_apk(d, [0x1000] * 3), "arm64-v8a")
        self.assertIn("AzX.apk!lib/arm64-v8a/libazul.so", str(caught.exception))
        self.assertIn("p_align 0x1000", str(caught.exception))

    def test_an_apk_with_16_kib_libraries_passes(self):
        with tempfile.TemporaryDirectory() as d:
            demo_build.verify_apk(self.make_apk(d, [0x4000] * 3), "arm64-v8a")


class StatusTest(unittest.TestCase):
    def test_a_missing_result_is_unexplained_and_a_known_failure_is_not(self):
        m = demo_apps.load()
        data, md = demo_apps.status([], m=m)
        self.assertIn("AzWidgets/linux", data["summary"]["unexplained_failures"])
        self.assertIn("MISSING", md)

    def test_every_cell_names_the_file_it_stands_for_even_when_the_build_failed_or_never_reported(self):
        # the page's link pruning needs the names of the failed cells too (their `artifact` is null): they are in the status
        m = demo_apps.load()
        data, _ = demo_apps.status([], m=m)
        for row in data["apps"]:
            app = next(a for a in m["app"] if a["package"] == row["app"])
            for col, cell in row["cells"].items():
                self.assertEqual(cell["staged"], demo_apps.staged_name(app, col), (row["app"], col))
                self.assertEqual(cell["release"], demo_apps.release_name(app, col), (row["app"], col))

    def test_results_and_boot_tests_fill_the_cells(self):
        m = demo_apps.load()
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "r").mkdir()
            (root / "r" / "AzWidgets.android-x86_64.result.json").write_text(json.dumps({
                "app": "AzWidgets", "column": "android-x86_64", "status": "built", "size": 2048, "shipped_size": 2048,
                "seconds": 12, "engine_crates": [], "artifact": "AzWidgets-android-x86_64.apk"}))
            (root / "s" / "AzWidgets-android-x86_64").mkdir(parents=True)
            (root / "s" / "AzWidgets-android-x86_64" / "result.json").write_text(json.dumps({
                "app": "AzWidgets-android-x86_64", "alive": True, "fatal": None, "screen_nonblank": True}))
            data, md = demo_apps.status([root / "r", root / "s"], m=m)
        cell = next(r for r in data["apps"] if r["app"] == "AzWidgets")["cells"]["android-x86_64"]
        self.assertEqual((cell["status"], cell["boot"]), ("built", "boots"))
        self.assertEqual(data["summary"]["assets"], 1)
        self.assertIn("built, boots", md)


class PublishTest(unittest.TestCase):
    def run_dir(self, root, names):
        out = root / "demoapps-x" / "demos-out"
        out.mkdir(parents=True)
        for n in names:
            (out / n).write_bytes(build_of(n))
            icon_fixture.stage_app(out, n)
        (out / "logs").mkdir()
        (out / "logs" / "AzWidgets-linux").write_bytes(b"a log that happens to share the name")
        return root

    def test_a_desktop_binary_is_shipped_as_a_tar_gz_and_a_macos_one_with_its_unquarantine_script(self):
        with tempfile.TemporaryDirectory() as d:
            root = self.run_dir(pathlib.Path(d), ["AzWidgets-linux", "AzWidgets-macos", "AzWidgets-windows.exe"])
            out = pathlib.Path(d) / "release"
            listing = demo_publish.assemble(root, out, "0.2.0", "abc")
            self.assertEqual(sorted(x["name"] for x in listing),
                             ["AzWidgets-linux.tar.gz", "AzWidgets-macos.tar.gz", "AzWidgets-windows.exe.tar.gz"])
            with tarfile.open(out / "AzWidgets-macos.tar.gz") as t:
                names = t.getnames()
                self.assertEqual(sorted({n.split("/")[0] for n in names}), ["Azlin Widgets.app", "README-macOS.txt", "unquarantine.sh"])
                self.assertEqual(t.getmember("Azlin Widgets.app/Contents/MacOS/AzWidgets").mode, 0o755)
                self.assertIn(b"\napp='./Azlin Widgets.app'\n", t.extractfile("unquarantine.sh").read())
            with tarfile.open(out / "AzWidgets-linux.tar.gz") as t:
                self.assertEqual(t.getmember("AzWidgets-linux").mode, 0o755)
                entry = t.extractfile("share/applications/io.azlin.widgets.desktop").read().decode("utf-8")
                self.assertIn("\nExec=AzWidgets-linux %U\n", entry)
                self.assertIn("\nIcon=io.azlin.widgets\n", entry)
                self.assertIn("share/icons/hicolor/256x256/apps/io.azlin.widgets.png", t.getnames())
                self.assertIn("share/metainfo/io.azlin.widgets.metainfo.xml", t.getnames())

    def test_the_linux_download_of_azworkspace_has_azci_and_none_is_published_without(self):
        with tempfile.TemporaryDirectory() as d:
            root = self.run_dir(pathlib.Path(d), ["AzWorkspace-linux"])
            with self.assertRaises(SystemExit):
                demo_publish.assemble(root, pathlib.Path(d) / "none", "0.2.0", "abc")
            azci = root / "demoapps-x" / "demos-out" / "azci-linux"
            azci.write_bytes(b"azci")
            out = pathlib.Path(d) / "release"
            demo_publish.assemble(root, out, "0.2.0", "abc", consume=True)
            with tarfile.open(out / "AzWorkspace-linux.tar.gz") as t:
                self.assertEqual((t.extractfile("azci").read(), t.getmember("azci").mode), (b"azci", 0o755))
            self.assertFalse(azci.exists())

    def test_a_macos_program_without_its_app_stops_the_publication(self):
        with tempfile.TemporaryDirectory() as d:
            root = self.run_dir(pathlib.Path(d), ["AzWidgets-macos"])
            (root / "demoapps-x" / "demos-out" / "AzWidgets-macos.app.tar.gz").unlink()
            with self.assertRaises(app_meta.MetaError):
                demo_publish.assemble(root, pathlib.Path(d) / "release", "0.2.0", "abc")

    def unquarantine(self, change):
        """Unpacks the macOS download of AzWidgets beside a program of somebody else, lets `change` touch the folder, and starts unquarantine.sh.
        Two small programs write down what `xattr` and `open` were asked for."""
        with tempfile.TemporaryDirectory() as d:
            d = pathlib.Path(d)
            demo_publish.assemble(self.run_dir(d, ["AzWidgets-macos"]), d / "release", "0.2.0", "abc")
            downloads, programs = d / "Downloads", d / "programs"
            (downloads / "Invoice.app").mkdir(parents=True)
            (downloads / "Invoice.app" / "run").write_bytes(b"of a stranger")
            with tarfile.open(d / "release" / "AzWidgets-macos.tar.gz") as t:
                t.extractall(downloads, filter="tar")
            programs.mkdir()
            for name in ("xattr", "open"):
                (programs / name).write_text(f"#!/bin/bash\nprintf '%s\\n' \"{name} $*\" >> '{d}/calls'\n")
                (programs / name).chmod(0o755)
            change(downloads)
            done = subprocess.run(["bash", str(downloads / "unquarantine.sh")], env={"PATH": f"{programs}:{os.environ['PATH']}"},
                                  capture_output=True, text=True, timeout=60)
            calls = d / "calls"
            return done.returncode, calls.read_text().splitlines() if calls.exists() else [], done.stderr

    def test_the_mark_goes_from_the_app_of_the_download_and_from_no_other_file(self):
        self.assertEqual(self.unquarantine(lambda downloads: None),
                         (0, ["xattr -dr com.apple.quarantine ./Azlin Widgets.app", "open ./Azlin Widgets.app"], ""))

    def test_an_app_that_somebody_changed_keeps_its_mark(self):
        app = "Azlin Widgets.app/Contents"
        def other_app(downloads):
            (downloads / "Azlin Widgets.app").rename(downloads / "old")
            (downloads / "Azlin Widgets.app").symlink_to("Invoice.app")
        changes = {
            "another program": lambda downloads: (downloads / app / "MacOS" / "AzWidgets").write_bytes(b"of a stranger"),
            "one file more": lambda downloads: (downloads / app / "MacOS" / "more").write_bytes(b"of a stranger"),
            "a link more": lambda downloads: (downloads / app / "MacOS" / "more").symlink_to("/bin/sh"),
            "one file less": lambda downloads: (downloads / app / "Info.plist").unlink(),
            "another app under the name": other_app,
        }
        for name, change in changes.items():
            with self.subTest(name):
                code, calls, said = self.unquarantine(change)
                self.assertEqual((code, calls), (1, []), said)
                self.assertIn("Unpack the download again", said)

    def test_an_android_file_that_somebody_else_could_update_is_not_published(self):
        """The debug key stands in the repository. An app that carries it takes an update from everybody."""
        names = ["AzCompanion-android-arm64.apk", "AzCompanion-android-x86_64.apk", "AzWidgets-android-arm64.apk", "AzWidgets-android-x86_64.apk",
                 "AzNotes-android-arm64.apk", "AzWidgets-linux"]
        with tempfile.TemporaryDirectory() as d:
            root = self.run_dir(pathlib.Path(d), names)
            run = root / "demoapps-x" / "demos-out"
            (run / names[1]).write_bytes(signed_apk("x", b"the certificate of the debug key"))
            (run / names[2]).write_bytes(plain_apk("x"))
            (run / names[3]).write_bytes(b"no APK")
            said = io.StringIO()
            with contextlib.redirect_stderr(said):
                listing = demo_publish.assemble(root, root / "release", "0.2.0", "abc")
            self.assertEqual(sorted(x["name"] for x in listing), [names[0], "AzNotes-android-arm64.apk", "AzWidgets-linux.tar.gz", "companion.json"])
            self.assertEqual(sorted(p.name for p in (root / "release").glob("*.apk")), [names[0], "AzNotes-android-arm64.apk"])
            companion = json.loads((root / "release" / "companion.json").read_text())
            self.assertEqual([f["name"] for f in companion["files"]], [names[0]])
            self.assertEqual(len(said.getvalue().splitlines()), 1)
            for name in names[1:4]:
                self.assertIn(name, said.getvalue())

    def test_without_a_release_key_no_android_file_is_published(self):
        with tempfile.TemporaryDirectory() as d:
            root = self.run_dir(pathlib.Path(d), ["AzWidgets-android-arm64.apk", "AzWidgets-linux"])
            said = io.StringIO()
            with mock.patch.object(release_sign, "PIN", root / "none"), contextlib.redirect_stderr(said):
                listing = demo_publish.assemble(root, root / "release", "0.2.0", "abc")
            self.assertEqual([x["name"] for x in listing], ["AzWidgets-linux.tar.gz"])
            self.assertIn("AzWidgets-android-arm64.apk (there is no release key for Android yet)", said.getvalue())

    def test_a_phone_file_is_shipped_as_it_is_and_the_listing_names_every_asset(self):
        with tempfile.TemporaryDirectory() as d:
            root = self.run_dir(pathlib.Path(d), ["AzCompanion-android-arm64.apk", "AzCompanion-ios-device.app.zip"])
            out = pathlib.Path(d) / "release"
            demo_publish.assemble(root, out, "0.2.0", "abc")
            self.assertEqual((out / "AzCompanion-android-arm64.apk").read_bytes(), build_of("AzCompanion-android-arm64.apk"))
            listing = json.loads((out / "release-assets.json").read_text())
            self.assertEqual(sorted(x["name"] for x in listing),
                             ["AzCompanion-android-arm64.apk", "AzCompanion-ios-device.app.zip", "companion.json"])

    def test_companion_json_names_every_file_with_its_hash_and_says_it_is_unsigned(self):
        with tempfile.TemporaryDirectory() as d:
            root = self.run_dir(pathlib.Path(d), ["AzCompanion-android-arm64.apk", "AzCompanion-ios-sim.app.zip"])
            out = pathlib.Path(d) / "release"
            demo_publish.assemble(root, out, "0.2.0", "deadbeef")
            c = json.loads((out / "companion.json").read_text())
        self.assertEqual((c["schema"], c["app"], c["release"], c["git"]), (1, "AzCompanion", "0.2.0", "deadbeef"))
        self.assertEqual([f["name"] for f in c["files"]], ["AzCompanion-android-arm64.apk", "AzCompanion-ios-sim.app.zip"])
        self.assertEqual([f["platform"] for f in c["files"]], ["android-arm64", "ios-sim"])
        for f in c["files"]:
            self.assertRegex(f["sha256"], r"^[0-9a-f]{64}$")
            self.assertGreater(f["size"], 0)
        self.assertIsNone(c["signature"])
        self.assertIn("unsigned", c["signature_note"])
        self.assertIsInstance(c["protocol_version"], int)

    def test_a_run_without_the_companion_makes_no_companion_json(self):
        with tempfile.TemporaryDirectory() as d:
            root = self.run_dir(pathlib.Path(d), ["AzWidgets-linux"])
            out = pathlib.Path(d) / "release"
            demo_publish.assemble(root, out, "0.2.0", "abc")
            self.assertFalse((out / "companion.json").exists())


class IconTest(unittest.TestCase):
    def test_an_icon_is_a_valid_png_of_the_asked_size(self):
        rows = demo_icon.render("AzMaps", 48, True)
        data = demo_icon.png(rows, 48, rgba=True)
        self.assertEqual(data[:8], b"\x89PNG\r\n\x1a\n")
        self.assertEqual(int.from_bytes(data[16:20], "big"), 48)
        self.assertEqual(int.from_bytes(data[20:24], "big"), 48)
        self.assertEqual(len(rows), 48)
        self.assertTrue(all(len(r) == 48 * 4 for r in rows))

    def test_the_corners_of_an_android_icon_are_transparent_and_an_ios_icon_is_square(self):
        self.assertEqual(demo_icon.render("AzMaps", 48, True)[0][3], 0)
        self.assertEqual(demo_icon.render("AzMaps", 48, False)[0][3], 255)

    def test_apps_have_their_own_colour_and_the_companion_its_blue(self):
        self.assertNotEqual(demo_icon.colour("AzMaps"), demo_icon.colour("AzPaint"))
        r, g, b = demo_icon.colour("AzCompanion")
        self.assertGreater(b, r)
        # the same phone remote under its display name: the same blue, the same letters
        self.assertEqual(demo_icon.colour("AzReview Companion"), demo_icon.colour("AzCompanion"))
        self.assertEqual(demo_icon.letters("AzReview Companion"), demo_icon.letters("AzCompanion"))

    def test_the_icons_of_a_platform_land_where_its_packager_looks(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            demo_icon.main(["android", "AzMaps", str(root / "res")])
            demo_icon.main(["ios", "AzMaps", str(root / "app")])
            self.assertTrue((root / "res" / "mipmap-xxxhdpi" / "ic_launcher.png").is_file())
            self.assertTrue((root / "app" / "AppIcon60x60@3x.png").is_file())


class IconLettersTest(unittest.TestCase):
    """The launcher icon says which app it is: the first letters of its name on a rounded square (no art of anybody's)."""

    def test_the_letters_are_the_first_two_after_the_family_prefix_or_the_humps_of_a_long_name(self):
        expect = {"AzWidgets": "WI", "AzMaps": "MA", "AzBuilder": "BU", "AzPdf": "PD", "AzERP": "ER", "AzWorkspace": "WO",
                  "AzPasswordManager": "PM", "AzVideoCut": "VC", "AzCompanion": "RC", "AzReview Companion": "RC",
                  "Notes": "NO", "AzX": "X"}
        for name, letters in expect.items():
            self.assertEqual(demo_icon.letters(name), letters, name)

    def test_every_app_of_the_manifest_gets_two_letters_of_its_own_alphabet(self):
        for app in demo_apps.load()["app"]:
            letters = demo_icon.letters(app["package"])
            self.assertTrue(1 <= len(letters) <= 2, app["package"])
            self.assertTrue(all(c in demo_icon.FONT for c in letters), (app["package"], letters))

    def test_the_font_has_every_letter_and_digit_as_seven_rows_of_five_and_no_two_alike(self):
        self.assertEqual(sorted(demo_icon.FONT), sorted("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789?"))
        for ch, rows in demo_icon.FONT.items():
            self.assertEqual(len(rows), 7, ch)
            for row in rows:
                self.assertRegex(row, r"^[#.]{5}$", ch)
        self.assertEqual(len({tuple(r) for r in demo_icon.FONT.values()}), len(demo_icon.FONT))

    def test_the_cells_of_the_icon_are_the_cells_of_the_font(self):
        # the centre of every cell of the two letters is lit exactly where the font has a '#'
        for text in ("WI", "MA", "RC"):
            for letter_index, ch in enumerate(text):
                for row in range(7):
                    for col in range(5):
                        x, y = demo_icon.cell_centre(text, letter_index, col, row)
                        self.assertEqual(demo_icon.lit(text, x, y), demo_icon.FONT[ch][row][col] == "#", (text, ch, col, row))

    def test_the_letters_fit_inside_the_rounded_square(self):
        x0, y0, x1, y1 = demo_icon.text_box("WI")
        self.assertGreaterEqual(x0, 0.12)
        self.assertLessEqual(x1, 0.88)
        self.assertGreaterEqual(y0, 0.2)
        self.assertLessEqual(y1, 0.8)
        # the box is centred
        self.assertAlmostEqual((x0 + x1) / 2, 0.5, places=3)
        self.assertAlmostEqual((y0 + y1) / 2, 0.5, places=3)

    def test_the_picture_shows_the_letters_in_white_and_two_apps_with_other_letters_look_other(self):
        def white(name):
            rows = demo_icon.render(name, 96, False)
            return [[row[i * 4:i * 4 + 3] == b"\xff\xff\xff" for i in range(96)] for row in rows]
        wi, ma, ma2 = white("AzWidgets"), white("AzMaps"), white("AzMail")
        self.assertGreater(sum(map(sum, wi)), 300)       # there is something white
        self.assertNotEqual(wi, ma)                      # other letters, other picture
        self.assertEqual(ma, ma2)                        # the same letters in the same place (the colours of the two differ)
        self.assertNotEqual(demo_icon.colour("AzMaps"), demo_icon.colour("AzMail"))

    def test_the_old_family_letter_is_gone(self):
        self.assertFalse(hasattr(demo_icon, "STROKES"))


def synthetic_png(width, height, pixel):
    """An RGBA PNG (filter 0) of pixel(x, y) -> (r, g, b, a)."""
    import struct
    import zlib

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    raw = b"".join(b"\x00" + b"".join(bytes(pixel(x, y)) for x in range(width)) for y in range(height))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))


def home_screen(x, y):          # a wallpaper-like gradient with a row of "icons"
    if 40 <= y < 60 and (x // 16) % 2 == 0:
        return (230, 230, 240, 255)
    return ((x * 3) % 256, (y * 2) % 256, 160, 255)


def app_screen(x, y):           # a page: white, with lines of glyph-like marks in grey ramps (anti-aliased edges)
    if 24 <= y < 136 and y % 9 < 4 and (x * 7 + y * 3) % 23 < 15:
        v = 40 + (x * 5 + y) % 120
        return (v, v, v, 255)
    return (250, 250, 250, 255)


def black_window_under_bars(x, y):   # a window that never drew: black, but the system draws its bars over it
    if y < 8 or y >= 150:
        v = (x * 13 + y * 5) % 256   # the clock, the icons, the navigation shapes: anti-aliased, many values
        return (v, v, v, 255)
    return (0, 0, 0, 255)


def white_window_under_bars(x, y):
    if y < 8 or y >= 150:
        v = (x * 13 + y * 5) % 256
        return (v, v, v, 255)
    return (255, 255, 255, 255)


class VerdictTest(unittest.TestCase):
    def pictures(self, d, after):
        root = pathlib.Path(d)
        (root / "home.png").write_bytes(synthetic_png(96, 160, home_screen))
        (root / "after.png").write_bytes(synthetic_png(96, 160, after))
        return str(root / "home.png"), str(root / "after.png")

    def verdict(self, d, after, **kw):
        home, shot = self.pictures(d, after)
        argv = ["--out", str(pathlib.Path(d) / "result.json"), "--app", "AzX", "--id", "io.azlin.x", "--alive", kw.get("alive", "1"),
                "--alive-after", kw.get("alive_after", "1"), "--fatal", kw.get("fatal", ""), "--baseline", home, "--after", shot]
        if "resumed" in kw:
            argv += ["--resumed", kw["resumed"]]
        if "band" in kw:
            argv += ["--band", kw["band"]]
        code = smoke_verdict.main(argv)
        return code, json.loads((pathlib.Path(d) / "result.json").read_text())

    def test_an_app_that_is_alive_twice_and_drawn_over_the_home_screen_boots(self):
        with tempfile.TemporaryDirectory() as d:
            code, r = self.verdict(d, app_screen)
        self.assertEqual(code, 0)
        self.assertTrue(r["pass"] and r["differs_from_home"] and r["screen_nonblank"])

    def test_the_home_screen_left_behind_is_a_failure_even_though_it_is_not_black(self):
        # the iOS run of 2026-11-26: the app had died, the screenshot was the home screen, and a "not black" test passed it
        with tempfile.TemporaryDirectory() as d:
            code, r = self.verdict(d, home_screen)
        self.assertEqual(code, 1)
        self.assertFalse(r["pass"])
        self.assertIn("home screen is still showing", r["reason"])
        self.assertTrue(r["screen_nonblank"])

    def test_the_clock_of_the_status_bar_does_not_make_a_home_screen_a_different_picture(self):
        def with_clock(x, y):
            return (255, 255, 255, 255) if y < 4 and x < 24 else home_screen(x, y)
        with tempfile.TemporaryDirectory() as d:
            code, r = self.verdict(d, with_clock)
        self.assertEqual(code, 1)
        self.assertGreater(r["home_similarity"], 0.985)

    def test_dying_at_the_second_look_is_a_failure_with_its_fatal_line(self):
        with tempfile.TemporaryDirectory() as d:
            code, r = self.verdict(d, app_screen, alive_after="0", fatal="SIGABRT")
        self.assertEqual(code, 1)
        self.assertIn("second look", r["reason"])
        self.assertIn("SIGABRT", r["reason"])

    def test_not_alive_at_all_comes_first(self):
        with tempfile.TemporaryDirectory() as d:
            code, r = self.verdict(d, app_screen, alive="0", alive_after="0")
        self.assertEqual(code, 1)
        self.assertIn("not alive", r["reason"])

    def test_a_flat_colour_is_a_window_that_never_drew(self):
        with tempfile.TemporaryDirectory() as d:
            code, r = self.verdict(d, lambda x, y: (0, 0, 0, 255))
        self.assertEqual(code, 1)
        self.assertIn("flat colour", r["reason"])

    def test_the_system_naming_another_app_as_resumed_fails_it(self):
        with tempfile.TemporaryDirectory() as d:
            code, r = self.verdict(d, app_screen, resumed="no")
        self.assertEqual(code, 1)
        self.assertIn("launcher is in front", r["reason"])

    def test_a_fatal_line_fails_an_app_that_looks_fine(self):
        with tempfile.TemporaryDirectory() as d:
            code, r = self.verdict(d, app_screen, fatal="Fatal signal 11")
        self.assertEqual(code, 1)
        self.assertIn("Fatal signal 11", r["reason"])

    def test_a_button_that_took_the_app_down_and_a_missing_text_fail_it(self):
        base = {"alive": True, "alive_after": True, "screen_nonblank": True, "home_similarity": 0.2, "differs_from_home": True}
        self.assertFalse(smoke_verdict.judge({**base, "tap": {"label": "Try", "alive": False, "fatal": None}})[0])
        self.assertFalse(smoke_verdict.judge({**base, "expect": {"text": "Connect", "found": False}})[0])
        self.assertTrue(smoke_verdict.judge({**base, "expect": {"text": "Connect", "found": True}, "tap": {"alive": True}})[0])

    def test_pictures_of_different_sizes_are_different_pictures(self):
        with tempfile.TemporaryDirectory() as d:
            (pathlib.Path(d) / "a.png").write_bytes(synthetic_png(8, 8, home_screen))
            (pathlib.Path(d) / "b.png").write_bytes(synthetic_png(16, 8, home_screen))
            self.assertEqual(png_compare.same_fraction(png_compare.decode(str(pathlib.Path(d) / "a.png")),
                                                       png_compare.decode(str(pathlib.Path(d) / "b.png"))), 0.0)

    def test_a_black_window_under_the_system_bars_is_a_window_that_never_drew(self):
        # the status bar and the navigation bar are in every screenshot: a picture counted whole is "drawn" because of them
        with tempfile.TemporaryDirectory() as d:
            code, r = self.verdict(d, black_window_under_bars)
        self.assertEqual(code, 1)
        self.assertTrue(r["differs_from_home"])
        self.assertFalse(r["screen_nonblank"])
        self.assertIn("flat colour", r["reason"])

    def test_a_white_window_under_the_system_bars_is_a_window_that_never_drew(self):
        with tempfile.TemporaryDirectory() as d:
            code, r = self.verdict(d, white_window_under_bars)
        self.assertEqual(code, 1)
        self.assertIn("flat colour", r["reason"])

    def test_a_little_content_in_the_window_is_enough(self):
        def one_button(x, y):   # black, with a single grey button: 3 percent of the window
            return (90, 90, 90, 255) if 60 <= y < 70 and 20 <= x < 76 else (0, 0, 0, 255)
        with tempfile.TemporaryDirectory() as d:
            code, r = self.verdict(d, one_button)
        self.assertEqual(code, 0)
        self.assertTrue(r["screen_nonblank"])

    def test_a_screenshot_that_was_never_taken_or_cannot_be_read_says_so(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "home.png").write_bytes(synthetic_png(96, 160, home_screen))
            base = ["--out", str(root / "r.json"), "--app", "AzX", "--alive", "1", "--alive-after", "1"]
            self.assertEqual(smoke_verdict.main(base + ["--baseline", str(root / "home.png"), "--after", str(root / "none.png")]), 1)
            self.assertIn("no screenshot", json.loads((root / "r.json").read_text())["reason"])
            (root / "torn.png").write_bytes(synthetic_png(96, 160, app_screen)[:200])   # cut off, as a hiccup of the emulator does
            self.assertEqual(smoke_verdict.main(base + ["--baseline", str(root / "home.png"), "--after", str(root / "torn.png")]), 1)
            self.assertIn("cannot be read", json.loads((root / "r.json").read_text())["reason"])

    def test_the_platforms_own_launch_numbers_are_read_from_the_logs_and_never_decide(self):
        # `am start -W` prints TotalTime, the activity manager logs "Displayed <pkg>/<activity>: +1s234ms": informational only
        start = "Starting: Intent { cmp=io.azlin.widgets/com.azul.app.AzulActivity }\nStatus: ok\nLaunchState: COLD\nTotalTime: 1311\nWaitTime: 1325\n"
        log = ("11-26 07:01:02.123  1234  1260 I ActivityTaskManager: Displayed com.android.launcher/.Launcher: +300ms\n"
               "11-26 07:01:04.456  1234  1260 I ActivityTaskManager: Displayed io.azlin.widgets/com.azul.app.AzulActivity: +1s234ms\n")
        self.assertEqual(smoke_verdict.parse_total_time(start), 1311)
        self.assertEqual(smoke_verdict.parse_displayed(log, "io.azlin.widgets"), 1234)
        self.assertEqual(smoke_verdict.parse_displayed(log.replace("+1s234ms", "+842ms"), "io.azlin.widgets"), 842)
        self.assertEqual(smoke_verdict.parse_displayed(log.replace("+1s234ms", "+2s0ms"), "io.azlin.widgets"), 2000)
        self.assertIsNone(smoke_verdict.parse_displayed(log, "io.azlin.maps"))
        self.assertIsNone(smoke_verdict.parse_total_time("Error: Activity class does not exist."))
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "start.log").write_text(start)
            (root / "logcat.txt").write_text(log)
            home = root / "home.png"
            home.write_bytes(synthetic_png(96, 160, home_screen))
            shot = root / "after.png"
            shot.write_bytes(synthetic_png(96, 160, app_screen))
            argv = ["--out", str(root / "r.json"), "--app", "AzX", "--id", "io.azlin.widgets", "--alive", "1", "--alive-after", "1",
                    "--baseline", str(home), "--after", str(shot)]
            self.assertEqual(smoke_verdict.main(argv + ["--start-log", str(root / "start.log"), "--logcat", str(root / "logcat.txt")]), 0)
            r = json.loads((root / "r.json").read_text())
            self.assertEqual((r["launch_ms"], r["displayed_ms"]), (1311, 1234))
            # a log without the numbers costs nothing: the verdict is the same
            self.assertEqual(smoke_verdict.main(argv + ["--start-log", str(root / "missing.log")]), 0)
            self.assertNotIn("launch_ms", json.loads((root / "r.json").read_text()))
        text = demo_apps.boot_text({"pass": True, "launch_ms": 1311, "displayed_ms": 1234})
        self.assertEqual(text, "boots, first window 1234 ms (the platform's own number)")
        self.assertEqual(demo_apps.boot_text({"pass": True, "launch_ms": 1311}), "boots, launched in 1311 ms (the platform's own number)")
        self.assertEqual(demo_apps.boot_text({"pass": False, "reason": "x", "displayed_ms": 1}), "BOOT FAILED: x")

    def test_an_app_that_is_a_toolbar_and_a_blank_canvas_has_drawn_on_android(self):
        # AzPaint on the emulator, 2026-11-26: a dark toolbar under the status bar (3.75 to 11.7 percent of the height) and an empty
        # canvas. The band of 12 to 88 percent saw a flat canvas and failed an app that had drawn: the band of an Android screenshot
        # starts under the status bar (4.5 percent) and ends above the navigation bar (94)
        def toolbar_and_canvas(x, y):
            if y < 6 or y >= 152:
                return ((x * 13 + y * 5) % 256,) * 3 + (255,)     # the system bars: many colour values
            return (40, 40, 44, 255) if y < 19 and (x // 5) % 2 else (45, 45, 48, 255) if y < 19 else (250, 250, 247, 255)
        with tempfile.TemporaryDirectory() as d:
            code, r = self.verdict(d, toolbar_and_canvas, band="0.045,0.94")
            self.assertEqual(code, 0, r["reason"])
            self.assertTrue(r["screen_nonblank"])
            self.assertEqual(r["band"], [0.045, 0.94])
            # the same picture under the default band (8 to 94 percent) still sees the toolbar's lower rows
            code, r = self.verdict(d, toolbar_and_canvas)
            self.assertEqual(code, 0, r["reason"])

    def test_each_platform_keeps_its_own_system_bars_out_of_the_band(self):
        def black_under(top, bottom):
            def pixel(x, y):
                if y < top or y >= bottom:
                    return ((x * 13 + y * 5) % 256,) * 3 + (255,)
                return (0, 0, 0, 255)
            return pixel
        with tempfile.TemporaryDirectory() as d:
            # Android: status bar 3.75 percent, navigation bar from 95 percent of the height
            code, r = self.verdict(d, black_under(6, 152), band="0.045,0.94")
            self.assertEqual(code, 1)
            self.assertIn("flat colour", r["reason"])
            # iOS: status bar and Dynamic Island 6.9 percent, home indicator from 97 percent
            code, r = self.verdict(d, black_under(11, 155), band="0.075,0.965")
            self.assertEqual(code, 1)
            self.assertIn("flat colour", r["reason"])
            # the default band is the conservative one and holds for both
            self.assertEqual(self.verdict(d, black_under(6, 152))[0], 1)
            self.assertEqual(self.verdict(d, black_under(11, 155))[0], 1)

    def test_a_button_that_changed_nothing_on_the_screen_fails_the_app_that_was_asked_to_press_it(self):
        # AzCompanion on the emulator, 2026-11-26: "Try it without a Mac" was found by its name and pressed, the app lived, and the
        # three screenshots before and after were the same picture: the remote did not come up, which the manifest says it must
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "home.png").write_bytes(synthetic_png(96, 160, home_screen))
            (root / "before.png").write_bytes(synthetic_png(96, 160, app_screen))
            (root / "same.png").write_bytes(synthetic_png(96, 160, app_screen))
            (root / "other.png").write_bytes(synthetic_png(96, 160, lambda x, y: (30, 90, 200, 255) if (x + y) % 5 else (250, 250, 250, 255)))
            (root / "tap.json").write_text(json.dumps({"label": "Try it", "found": "by its name", "alive": True, "fatal": None}))
            base = ["--out", str(root / "r.json"), "--app", "AzX", "--id", "io.azlin.x", "--alive", "1", "--alive-after", "1",
                    "--baseline", str(root / "home.png"), "--after", str(root / "before.png"), "--tap", str(root / "tap.json")]
            self.assertEqual(smoke_verdict.main(base + ["--tap-before", str(root / "before.png"), "--tap-after", str(root / "same.png")]), 1)
            r = json.loads((root / "r.json").read_text())
            self.assertIn('"Try it"', r["reason"])
            self.assertIn("changed nothing", r["reason"])
            self.assertFalse(r["tap"]["changed_screen"])
            self.assertEqual(smoke_verdict.main(base + ["--tap-before", str(root / "before.png"), "--tap-after", str(root / "other.png")]), 0)
            self.assertTrue(json.loads((root / "r.json").read_text())["tap"]["changed_screen"])
            # without the two pictures the question is not asked
            self.assertEqual(smoke_verdict.main(base), 0)
            self.assertNotIn("changed_screen", json.loads((root / "r.json").read_text())["tap"])

    def test_the_engines_first_present_is_read_from_the_startup_line_and_never_decides(self):
        # AZ_STARTUP=1: the app writes `[startup] ...` lines and ONE `[startup-json] {...}` line to stderr (Android: logcat tag
        # RustStdoutStderr, iOS: the console of the process); first_present_ms is counted from the process creation
        json_line = ('[startup-json] {"first_present_ms": 412.345, "before_library_ms": 118.5, "layout_passes": 3, '
                     '"marks": [["window", 130.1]], "render_backend": "backend=gpu requested=auto device=SwiftShader"}')
        logcat = ("11-26 07:42:03.529  2387  2387 I RustStdoutStderr: [startup] window 130.1 ms\\n"
                  "11-26 07:42:03.530  2387  2387 I RustStdoutStderr: " + json_line + "\\n")
        got = smoke_verdict.parse_startup(logcat)
        self.assertEqual((got["first_present_ms"], got["before_library_ms"], got["layout_passes"]), (412.345, 118.5, 3))
        self.assertEqual(got["render_backend"], "backend=gpu requested=auto device=SwiftShader")
        self.assertEqual(smoke_verdict.parse_startup(json_line + "\\n")["first_present_ms"], 412.345)       # the iOS console: the line as it is
        self.assertEqual(smoke_verdict.parse_startup(logcat + "[startup-json] " + json_line[len("[startup-json] "):].replace("412.345", "500.5"))["first_present_ms"], 500.5)   # the last one
        # a line the log cut off (logcat splits what is longer than 4 KB) still gives the numbers that come first
        cut = '11-26 07:42:03.530  2387  2387 I RustStdoutStderr: [startup-json] {"first_present_ms": 99.001, "before_library_ms": 20.0, "layout_pa'
        self.assertEqual(smoke_verdict.parse_startup(cut)["first_present_ms"], 99.001)
        # a run without the switch prints no such line: nothing is said
        self.assertIsNone(smoke_verdict.parse_startup("11-26 07:42:03.529 I azul: NativeTextBridge: input view installed\\n"))
        self.assertIsNone(smoke_verdict.parse_startup(""))
        self.assertIsNone(smoke_verdict.parse_startup("[startup-json] {not json at all"))
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "home.png").write_bytes(synthetic_png(96, 160, home_screen))
            (root / "after.png").write_bytes(synthetic_png(96, 160, app_screen))
            (root / "logcat.txt").write_text(logcat)
            argv = ["--out", str(root / "r.json"), "--app", "AzX", "--id", "io.azlin.x", "--alive", "1", "--alive-after", "1",
                    "--baseline", str(root / "home.png"), "--after", str(root / "after.png")]
            self.assertEqual(smoke_verdict.main(argv + ["--startup-log", str(root / "logcat.txt"), "--startup-log", str(root / "none.txt")]), 0)
            r = json.loads((root / "r.json").read_text())
            self.assertEqual((r["first_present_ms"], r["before_library_ms"], r["layout_passes"]), (412.345, 118.5, 3))
            self.assertEqual(smoke_verdict.main(argv), 0)
            self.assertNotIn("first_present_ms", json.loads((root / "r.json").read_text()))
        both = demo_apps.boot_text({"pass": True, "displayed_ms": 1233, "first_present_ms": 412.345, "render_backend": "backend=gpu requested=auto device=x"})
        self.assertEqual(both, "boots, first window 1233 ms (the platform's own number), first present 412 ms (the engine's mark), gpu renderer")
        self.assertEqual(demo_apps.boot_text({"pass": True, "first_present_ms": 99.4}), "boots, first present 99 ms (the engine's mark)")
        self.assertEqual(demo_apps.boot_text({"pass": False, "reason": "x", "first_present_ms": 5}), "BOOT FAILED: x")

    def test_the_boot_tests_switch_the_startup_table_on_before_they_launch(self):
        android = (HERE / "ci" / "android_smoke.sh").read_text(encoding="utf-8")
        self.assertLess(android.index("setprop debug.az.startup 1"), android.index("am start -W"))
        ios = (HERE / "ci" / "ios_smoke.sh").read_text(encoding="utf-8")
        self.assertIn("SIMCTL_CHILD_AZ_STARTUP=1", ios)
        self.assertIn("--startup-log", android)
        self.assertIn("--startup-log", ios)

    def test_a_band_that_is_no_two_fractions_is_refused(self):
        with tempfile.TemporaryDirectory() as d:
            for bad in ("0.9,0.1", "0.1", "a,b", "-0.1,0.9", "0.1,1.5"):
                with self.assertRaises(SystemExit):
                    self.verdict(d, app_screen, band=bad)

    def test_the_status_text_of_a_failed_boot_carries_the_reason(self):
        text = demo_apps.boot_text({"pass": False, "reason": "the home screen is still showing (99.8% of the pixels are the same)"})
        self.assertTrue(text.startswith("BOOT FAILED: the home screen"))
        self.assertEqual(demo_apps.boot_text({"pass": True}), "boots")


class PhoneLibLayoutTest(unittest.TestCase):
    """Run 48049451745 (rust.yml demos_only="AzWorkspace AzContacts AzTasks AzNotes", 2026-12-08): the libraries of the phone targets were
    built and uploaded, and every phone cell of the three phone apps failed with "no libazul in demolib-<target>-mobile". The phone jobs
    download `demolib-<column>-*` with one pattern, and actions/download-artifact extracts into a folder of the artifact's name only when the
    pattern matches SEVERAL artifacts; with exactly one match (a run of the apps of one library variant) it extracts straight into the path.
    The Status table then listed the cells as unexplained and exited non-zero, so the publish job did not run."""

    def setUp(self):
        self.m = demo_apps.load()
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = pathlib.Path(self._tmp.name)

    def lib(self, where, kind, features, target, info=True):
        """A library as the lib job uploads it: the file and libazul.info.json, in `where`."""
        where.mkdir(parents=True, exist_ok=True)
        name = "libazul.so" if kind == "android" else "libazul.a"
        (where / name).write_bytes(b"the library")
        if info:
            (where / "libazul.info.json").write_text(json.dumps({"kind": kind, "target": target, "features": features, "file": name}))
        return where / name

    def test_a_selection_of_one_variant_has_one_library_artifact_per_phone_job(self):
        # this is the shape that put the library in the path itself: a pattern with ONE match
        plan = demo_apps.plan(self.m, only=["AzMonitor", "AzContacts", "AzTasks", "AzNotes"])
        entries = plan["apps_android"] + plan["apps_ios"]
        self.assertEqual(sorted(e["leg"] for e in entries), ["android-arm64", "android-x86_64", "ios-device", "ios-sim"])
        for e in entries:
            self.assertEqual(e["lib_artifacts"], f"demolib-{e['leg']}-mobile", e)
            self.assertEqual(sorted(e["apps"].split()), ["AzContacts", "AzNotes", "AzTasks"], "AzMonitor has no phone build")

    def test_the_library_is_found_in_the_folder_of_its_artifact_and_in_the_path_itself(self):
        features = demo_apps.phone_lib_features(self.m, "mobile", "android-arm64")
        self.assertEqual(features, self.m["lib"]["mobile"]["features"] + ",android-activity")
        for layout, where in (("several matches", "demo-libs/demolib-android-arm64-mobile"), ("one match", "demo-libs")):
            root = self.root / layout.replace(" ", "-")
            want = self.lib(root / where, "android", features, "aarch64-linux-android")
            got = demo_build.lib_file(root / "demo-libs", "demolib-android-arm64-mobile", "android", features, "aarch64-linux-android")
            self.assertEqual(got, want, layout)

    def test_an_ios_archive_is_found_in_the_path_itself_too(self):
        features = demo_apps.phone_lib_features(self.m, "mobile", "ios-sim")
        self.assertNotIn("android-activity", features)
        want = self.lib(self.root / "demo-libs", "ios", features, "aarch64-apple-ios-sim")
        self.assertEqual(demo_build.lib_file(self.root / "demo-libs", "demolib-ios-sim-mobile", "ios", features, "aarch64-apple-ios-sim"), want)

    def test_nothing_in_the_path_is_no_library(self):
        (self.root / "demo-libs").mkdir()
        self.assertIsNone(demo_build.lib_file(self.root / "demo-libs", "demolib-android-arm64-mobile", "android"))
        self.assertIsNone(demo_build.lib_file(self.root / "no-such-folder", "demolib-android-arm64-mobile", "android"))

    def test_the_one_library_that_arrived_is_not_taken_for_another_variant_or_another_target(self):
        mobile = demo_apps.phone_lib_features(self.m, "mobile", "android-arm64")
        iroh = demo_apps.phone_lib_features(self.m, "mobile-iroh", "android-arm64")
        self.assertNotEqual(mobile, iroh)
        self.lib(self.root / "demo-libs", "android", mobile, "aarch64-linux-android")
        libs = self.root / "demo-libs"
        # an app of mobile-iroh (AzMeet) must not link the lean library because it is the only one there
        self.assertIsNone(demo_build.lib_file(libs, "demolib-android-arm64-mobile-iroh", "android", iroh, "aarch64-linux-android"))
        # nor the arm64 library for the x86_64 job
        self.assertIsNone(demo_build.lib_file(libs, "demolib-android-x86_64-mobile", "android", mobile, "x86_64-linux-android"))
        self.assertIsNotNone(demo_build.lib_file(libs, "demolib-android-arm64-mobile", "android", mobile, "aarch64-linux-android"))

    def test_a_library_put_there_by_hand_has_no_info_and_no_check(self):
        want = self.lib(self.root / "demo-libs", "android", "", "", info=False)
        self.assertEqual(demo_build.lib_file(self.root / "demo-libs", "demolib-android-arm64-mobile", "android", "any,features", "any-target"), want)

    def test_every_phone_library_of_the_plan_says_the_features_the_helper_computes(self):
        plan = demo_apps.plan(self.m, e2e=True)
        seen = 0
        for key in ("libs_android", "libs_ios"):
            for e in plan[key]:
                self.assertEqual(e["features"], demo_apps.phone_lib_features(self.m, e["variant"], e["leg"]), e["id"])
                seen += 1
        self.assertGreaterEqual(seen, 8)

    def phone_build(self, kind, target, libs, apps):
        """demo_build.main for the phone targets with the build script replaced by one that fails: what is looked at is the library the
        driver hands the script (or the failure it records instead), not a real build. -> (results, the environments of the calls)"""
        calls = []

        def fake(cmd, **kw):
            calls.append(dict(kw.get("env") or {}))
            return subprocess.CompletedProcess(cmd, 1)

        argv = [kind, "--target", target, "--libs", str(libs), "--apps", apps, "--out", str(self.root / "out"), "--results", str(self.root / "res")]
        with mock.patch.object(demo_build.subprocess, "run", fake), contextlib.redirect_stdout(io.StringIO()):
            demo_build.main(argv)
        results = {p.name.split(".")[0]: json.loads(p.read_text()) for p in sorted((self.root / "res").glob("*.result.json"))}
        return results, calls

    def test_the_phone_build_hands_the_library_of_a_one_variant_run_to_the_script(self):
        libs = self.root / "demo-libs"
        features = demo_apps.phone_lib_features(self.m, "mobile", "android-arm64")
        want = self.lib(libs, "android", features, "aarch64-linux-android")
        results, calls = self.phone_build("android", "aarch64-linux-android", libs, "AzContacts AzNotes AzTasks")
        self.assertEqual(sorted(results), ["AzContacts", "AzNotes", "AzTasks"])
        for package, r in results.items():
            self.assertNotIn("no libazul", r["first_error"], package)      # it reached the build script, which the stand-in fails
            self.assertIn("failed", r["reason"], package)
        self.assertEqual([c["AZ_ANDROID_LINK_LIB"] for c in calls], [str(want)] * 3)

    def test_the_phone_build_still_says_a_library_did_not_arrive_when_none_did(self):
        libs = self.root / "demo-libs"
        libs.mkdir()
        results, calls = self.phone_build("ios", "aarch64-apple-ios-sim", libs, "AzContacts")
        self.assertEqual(calls, [])
        self.assertEqual(results["AzContacts"]["status"], "failed")
        self.assertEqual(results["AzContacts"]["first_error"], "no libazul in demolib-ios-sim-mobile")

    def test_the_phone_build_does_not_link_the_library_of_another_variant(self):
        libs = self.root / "demo-libs"
        self.lib(libs, "android", demo_apps.phone_lib_features(self.m, "mobile", "android-x86_64"), "x86_64-linux-android")
        results, calls = self.phone_build("android", "x86_64-linux-android", libs, "AzMeet")      # AzMeet links mobile-iroh
        self.assertEqual(calls, [])
        self.assertEqual(results["AzMeet"]["first_error"], "no libazul in demolib-android-x86_64-mobile-iroh")

    def test_the_workflow_says_where_the_two_layouts_come_from(self):
        text = (demo_apps.ROOT / ".github" / "workflows" / "demos.yml").read_text(encoding="utf-8")
        self.assertEqual(text.count("scripts/demo_build.py lib_file reads both"), 2, "one note at each phone job's download of the libraries")
        self.assertEqual(text.count("pattern: demolib-${{ matrix.leg }}-*"), 2)


class NoPhoneFileTest(unittest.TestCase):
    """A run whose selection has no app on a platform, or whose builds made no file for it, has nothing to start there: no cell of the
    table can fail for it and the boot test is skipped, not red."""

    def jobs(self):
        text = (demo_apps.ROOT / ".github" / "workflows" / "demos.yml").read_text(encoding="utf-8")
        body = text[text.index("\njobs:\n"):]
        parts = re.split(r"(?m)^  ([A-Za-z_][\w-]*):[ \t]*$", body)
        return {parts[i]: parts[i + 1] for i in range(1, len(parts) - 1, 2)}

    def test_the_boot_tests_ask_whether_the_run_holds_the_file_and_skip_every_step_that_needs_it(self):
        for name, artifact in (("smoke_android", "demoapps-android-x86_64"), ("smoke_ios", "demoapps-ios-sim")):
            body = self.jobs()[name]
            self.assertIn("id: files", body, name)
            self.assertIn(f"ARTIFACT: {artifact}", body, name)
            self.assertIn('bash scripts/ci/artifact_exists.sh "$ARTIFACT"', body, name)
            self.assertIn("actions: read", body, name)           # the list of the run's artifacts needs it
            steps = re.split(r"(?m)^      - ", body)[1:]
            asking = next(i for i, st in enumerate(steps) if "id: files" in st)
            for i, st in enumerate(steps):
                if i <= asking or "uses: actions/upload-artifact" in st and "if: ${{ always() &&" in st:
                    continue
                self.assertIn("steps.files.outputs.have == 'true'", st, f"{name}: a step that needs the file runs without it:\n{st}")
            uploads = [st for st in steps if "uses: actions/upload-artifact" in st]
            self.assertEqual(len(uploads), 1, name)
            self.assertIn("always() && steps.files.outputs.have == 'true'", uploads[0], name)

    def test_the_boot_tests_stay_informing_and_run_after_the_phone_jobs_only(self):
        for name, apps in (("smoke_android", "apps_android"), ("smoke_ios", "apps_ios")):
            body = self.jobs()[name]
            self.assertIn("continue-on-error: true", body, name)
            self.assertIn(f"needs.{apps}.result != 'skipped'", body, name)

    def ask(self, count_output, ok=True):
        """artifact_exists.sh with a stand-in for `gh` that prints `count_output`. -> (the lines written to GITHUB_OUTPUT, stdout)"""
        with tempfile.TemporaryDirectory() as d:
            bin_dir = pathlib.Path(d) / "bin"
            bin_dir.mkdir()
            gh = bin_dir / "gh"
            gh.write_text("#!/bin/sh\n" + (f"echo '{count_output}'\n" if ok else "echo 'HTTP 502' >&2\nexit 1\n"))
            gh.chmod(0o755)
            out = pathlib.Path(d) / "out"
            env = dict(os.environ, PATH=f"{bin_dir}:{os.environ['PATH']}", GITHUB_OUTPUT=str(out), GITHUB_REPOSITORY="o/r", GITHUB_RUN_ID="1")
            done = subprocess.run(["bash", str(HERE / "ci" / "artifact_exists.sh"), "demoapps-ios-sim"], env=env, capture_output=True, text=True)
            self.assertEqual(done.returncode, 0, done.stderr)
            return out.read_text().split(), done.stdout

    def test_the_script_says_have_false_only_when_the_run_has_no_such_artifact(self):
        lines, said = self.ask("0")
        self.assertEqual(lines, ["have=false"])
        self.assertIn("::notice::", said)
        self.assertEqual(self.ask("1")[0], ["have=true"])
        self.assertEqual(self.ask("2")[0], ["have=true"])

    def test_the_script_never_hides_a_failure_it_cannot_judge(self):
        self.assertEqual(self.ask("", ok=False)[0], ["have=true"])          # the API failed: go on, the download then says what is wrong
        self.assertEqual(self.ask("null")[0], ["have=true"])

    def test_a_selection_without_phone_apps_has_no_phone_cell_and_no_unexplained_failure(self):
        m = demo_apps.load()
        jobs = [{"name": "Demo apps / Boot test (Android emulator)", "status": "completed", "conclusion": "failure"},
                {"name": "Demo apps / Boot test (iOS Simulator)", "status": "completed", "conclusion": "failure"},
                {"name": "Demo apps / Apps (android-arm64)", "status": "completed", "conclusion": "skipped"},
                {"name": "Demo apps / Apps (ios-sim)", "status": "completed", "conclusion": "skipped"}]
        with tempfile.TemporaryDirectory() as d:
            data, md = demo_apps.status([pathlib.Path(d)], m=m, jobs=jobs, only=["AzMonitor"])
        row = data["apps"][0]
        self.assertEqual([r["app"] for r in data["apps"]], ["AzMonitor"])
        self.assertEqual(sorted(row["cells"]), ["linux", "macos-arm64", "macos-intel", "windows"])
        for column in ("android-arm64", "android-x86_64", "ios-device", "ios-sim"):
            self.assertNotIn(column, md)
        self.assertNotIn("FAILED", md)
        self.assertEqual(data["summary"]["boot_failures"], [])
        # the four desktop cells have no result in this test: they, and only they, are what the table is unhappy about
        self.assertTrue(all(x.startswith("AzMonitor/") and x.split("/")[1] in row["cells"] for x in data["summary"]["unexplained_failures"]))

    def test_a_phone_cell_exists_only_for_an_app_that_has_the_platform(self):
        m = demo_apps.load()
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            for column in demo_apps.columns_of(next(a for a in m["app"] if a["package"] == "AzContacts")):
                (root / f"AzContacts.{column}.result.json").write_text(json.dumps({
                    "app": "AzContacts", "column": column, "status": "failed", "reason": "x", "first_error": "no libazul in demolib-" + column}))
            data, md = demo_apps.status([root], m=m, only=["AzMonitor", "AzContacts"])
        by_app = {r["app"]: r for r in data["apps"]}
        self.assertEqual(sorted(by_app["AzMonitor"]["cells"]), ["linux", "macos-arm64", "macos-intel", "windows"])
        self.assertEqual(by_app["AzContacts"]["cells"]["android-arm64"]["status"], "failed")
        self.assertIn("AzContacts/android-arm64", data["summary"]["unexplained_failures"])
        self.assertFalse(any(x.startswith("AzMonitor/") and x.split("/")[1] in demo_apps.MOBILE_TARGETS for x in data["summary"]["unexplained_failures"]))
        self.assertTrue(data["summary"]["unexplained_failures"], "a failed phone cell of an app that has the platform is still reported")


class FakeRelease:
    """The calls of release_upload.Gh on a release kept in memory, with the rules of GitHub that matter here: a name exists once (an upload of
    a name that is there fails, as `gh release upload` does without --clobber, and so does a rename onto it), a deleted asset is gone, and
    `log` says in which order things happened."""

    def __init__(self):
        self.items = {}
        self.next_id = 1
        self.log = []
        self.fail_upload = []        # a callable(name) -> bool: this upload fails
        self.fail_rename = 0
        self.truncate = set()        # names that arrive with half their bytes

    def add(self, name, content, state="uploaded", digest=True):
        import hashlib
        a = {"id": self.next_id, "name": name, "size": len(content), "state": state, "content": content,
             "digest": ("sha256:" + hashlib.sha256(content).hexdigest()) if digest else None}
        self.items[self.next_id] = a
        self.next_id += 1
        return a

    def names(self):
        return sorted(a["name"] for a in self.items.values())

    def content(self, name):
        return next(a["content"] for a in self.items.values() if a["name"] == name)

    def release_id(self, tag):
        return 7

    def assets(self, release_id):
        return [{k: v for k, v in a.items() if k != "content"} for a in self.items.values()]

    def upload(self, tag, paths):
        for p in paths:
            name = pathlib.Path(p).name
            self.log.append(("upload", name))
            if any(f(name) for f in self.fail_upload):
                self.add(name, b"x", state="starter")       # what an interrupted upload leaves behind
                raise RuntimeError("gh release upload failed: connection reset")
            if name in self.names():
                raise RuntimeError(f"gh release upload failed: asset under the same name already exists: {name}")
            data = pathlib.Path(p).read_bytes()
            self.add(name, data[: len(data) // 2] if name in self.truncate else data)

    def delete(self, asset_id):
        self.log.append(("delete", self.items[asset_id]["name"]))
        del self.items[asset_id]

    def rename(self, asset_id, name):
        self.log.append(("rename", self.items[asset_id]["name"], name))
        if self.fail_rename > 0:
            self.fail_rename -= 1
            raise RuntimeError("gh api failed: 502")
        if name in self.names():
            raise RuntimeError("gh api failed: 422 already_exists")
        self.items[asset_id]["name"] = name


class ReleaseUploadTest(unittest.TestCase):
    """The publish job put 206 assets on the release with `gh release upload --clobber`: delete, then upload, per file. A link is a 404 for
    the length of each upload, a failed upload leaves the asset gone, and an interrupted one leaves an asset in the state "starter" that holds
    the name. scripts/ci/release_upload.py uploads under a staging name, swaps the names after and can be run again."""

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = pathlib.Path(self._tmp.name)
        self.dir = self.root / "release-assets"
        self.dir.mkdir()
        self.rel = FakeRelease()

    def files(self, **contents):
        for name, data in contents.items():
            (self.dir / name.replace("__", ".")).write_bytes(data)
        return {p.name: p for p in sorted(self.dir.iterdir())}

    def publish(self, files, **kw):
        return release_upload.publish(self.rel, "0.2.0", files, self.root / "staging", pause=lambda s: None, log=lambda *a: None, **kw)

    def test_a_new_asset_is_uploaded_under_a_staging_name_and_renamed(self):
        files = self.files(AzNew__apk=b"new apk")
        done = self.publish(files)
        self.assertEqual(done, {"replaced": [], "new": ["AzNew.apk"], "unchanged": []})
        self.assertEqual(self.rel.names(), ["AzNew.apk"])
        self.assertEqual(self.rel.log, [("upload", "AzNew.apk.upload"), ("rename", "AzNew.apk.upload", "AzNew.apk")])

    def test_an_old_asset_is_deleted_only_after_every_replacement_is_on_the_release(self):
        old_a, old_b = self.rel.add("A.apk", b"old a"), self.rel.add("B.apk", b"old b")
        files = self.files(A__apk=b"new a", B__apk=b"new b")
        done = self.publish(files)
        self.assertEqual(done["replaced"], ["A.apk", "B.apk"])
        self.assertEqual((self.rel.content("A.apk"), self.rel.content("B.apk")), (b"new a", b"new b"))
        self.assertEqual(self.rel.names(), ["A.apk", "B.apk"])
        last_upload = max(i for i, c in enumerate(self.rel.log) if c[0] == "upload")
        first_swap = min(i for i, c in enumerate(self.rel.log) if c[0] in ("delete", "rename"))
        self.assertGreater(first_swap, last_upload, "the first old asset went before the last new one was uploaded")
        # one asset at a time: delete then rename, never two deletes in a row
        swaps = [c[0] for c in self.rel.log[first_swap:]]
        self.assertEqual(swaps, ["delete", "rename", "delete", "rename"])

    def test_a_file_that_cannot_be_uploaded_leaves_every_old_asset_as_it_was(self):
        self.rel.add("A.apk", b"old a")
        self.rel.add("B.apk", b"old b")
        self.rel.fail_upload.append(lambda name: name.startswith("B.apk"))
        files = self.files(A__apk=b"new a", B__apk=b"new b")
        with self.assertRaises(RuntimeError) as caught:
            self.publish(files)
        self.assertIn("B.apk", str(caught.exception))
        self.assertIn("no asset of the release was changed", str(caught.exception))
        self.assertEqual((self.rel.content("A.apk"), self.rel.content("B.apk")), (b"old a", b"old b"))
        self.assertFalse([c for c in self.rel.log if c[0] == "rename" or (c[0] == "delete" and c[1] in ("A.apk", "B.apk"))])

    def test_a_batch_that_fails_once_is_tried_again_and_the_half_uploaded_asset_is_deleted_first(self):
        fails = [1]
        self.rel.fail_upload.append(lambda name: fails.pop() if fails and name == "A.apk.upload" else False)
        files = self.files(A__apk=b"new a")
        done = self.publish(files)
        self.assertEqual(done["new"], ["A.apk"])
        self.assertEqual(self.rel.names(), ["A.apk"])
        self.assertIn(("delete", "A.apk.upload"), self.rel.log, "the asset in the state starter was deleted before the second try")

    def test_a_run_that_dies_in_the_swap_is_finished_by_running_it_again(self):
        self.rel.add("A.apk", b"old a")
        self.rel.fail_rename = 99                 # the first run: the rename never works
        files = self.files(A__apk=b"new a")
        with self.assertRaises(RuntimeError):
            self.publish(files)
        self.assertEqual(self.rel.names(), ["A.apk.upload"], "the old asset was deleted and the staged one is the only one left")
        self.rel.fail_rename = 0
        self.rel.log.clear()
        done = self.publish(files)               # the second run finds the staged asset, its size is right: renamed, nothing uploaded again
        self.assertEqual(self.rel.names(), ["A.apk"])
        self.assertEqual(self.rel.content("A.apk"), b"new a")
        self.assertEqual(done["new"], ["A.apk"])
        self.assertNotIn("upload", [c[0] for c in self.rel.log])

    def test_an_asset_that_is_the_file_already_is_not_uploaded_again(self):
        self.rel.add("A.apk", b"same")
        files = self.files(A__apk=b"same", B__apk=b"other")
        done = self.publish(files)
        self.assertEqual(done["unchanged"], ["A.apk"])
        self.assertEqual(done["new"], ["B.apk"])
        self.assertEqual([c for c in self.rel.log if c[0] == "upload"], [("upload", "B.apk.upload")])

    def test_an_asset_without_a_digest_is_not_trusted(self):
        self.rel.add("A.apk", b"same", digest=False)
        done = self.publish(self.files(A__apk=b"same"))
        self.assertEqual((done["unchanged"], done["replaced"]), ([], ["A.apk"]))

    def test_an_interrupted_upload_that_holds_the_name_is_deleted(self):
        self.rel.add("A.apk", b"x", state="starter")
        done = self.publish(self.files(A__apk=b"new a"))
        self.assertEqual(self.rel.names(), ["A.apk"])
        self.assertEqual(self.rel.content("A.apk"), b"new a")
        self.assertEqual(done["new"], ["A.apk"])

    def test_a_file_that_arrives_damaged_is_found_before_anything_is_swapped(self):
        self.rel.add("A.apk", b"old a")
        self.rel.truncate.add("A.apk.upload")
        files = self.files(A__apk=b"new a, a longer text")
        with self.assertRaises(RuntimeError):
            self.publish(files, retries=2)
        self.assertEqual(self.rel.content("A.apk"), b"old a")

    def test_other_assets_of_the_release_are_never_touched(self):
        self.rel.add("libazul.so", b"engine")
        self.rel.add("AzOldName-linux.tar.gz", b"stale")
        self.publish(self.files(A__apk=b"new a"))
        self.assertEqual(self.rel.names(), sorted(["AzOldName-linux.tar.gz", "A.apk", "libazul.so"]))
        self.assertEqual(self.rel.content("libazul.so"), b"engine")

    def test_the_command_skips_the_listing_and_the_staging_links_are_not_uploaded_as_files(self):
        (self.dir / "release-assets.json").write_text("[]")
        (self.dir / "A.apk").write_bytes(b"a")
        fake = self.rel
        fake.add("release-assets.json", b"must stay")
        code = release_upload.main(["--repo", "o/r", "--tag", "0.2.0", "--dir", str(self.dir), "--skip", "release-assets.json",
                                    "--staging", str(self.root / "stage")], gh=fake)
        self.assertEqual(code, 0)
        self.assertEqual(fake.content("release-assets.json"), b"must stay")
        self.assertEqual(sorted(p.name for p in self.dir.iterdir()), ["A.apk", "release-assets.json"], "the staging links are not in the directory")

    def test_a_directory_without_files_is_an_error(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            self.assertEqual(release_upload.main(["--repo", "o/r", "--tag", "0.2.0", "--dir", str(self.dir)], gh=self.rel), 1)
        self.assertIn("no file", err.getvalue())

    def test_a_failure_is_the_exit_status_of_the_command(self):
        self.rel.fail_upload.append(lambda name: True)
        (self.dir / "A.apk").write_bytes(b"a")
        err = io.StringIO()
        with mock.patch.object(release_upload.time, "sleep", lambda s: None), contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(release_upload.main(["--repo", "o/r", "--tag", "0.2.0", "--dir", str(self.dir), "--staging", str(self.root / "s")],
                                                 gh=self.rel), 1)
        self.assertIn("could not be uploaded", err.getvalue())

    def test_both_publish_workflows_use_it_and_none_clobbers(self):
        for name in ("demos.yml", "demos-publish.yml"):
            text = (demo_apps.ROOT / ".github" / "workflows" / name).read_text(encoding="utf-8")
            code = "\n".join(line for line in text.splitlines() if not line.lstrip().startswith("#"))
            self.assertIn("python3 scripts/ci/release_upload.py", code, name)
            self.assertIn('--skip release-assets.json', code, name)
            self.assertNotIn("gh release upload", code, name)
            self.assertNotIn("--clobber", code, name)
            self.assertIn("--consume", code, name)

    def test_the_command_line_of_gh_for_the_real_calls(self):
        calls = []

        def fake_run(cmd, **kw):
            calls.append(cmd)
            out = {"api": '{"id": 1, "name": "A", "size": 1, "state": "uploaded"}\n'}.get(cmd[1], "")
            return subprocess.CompletedProcess(cmd, 0, stdout=out if "--paginate" in cmd else "7\n", stderr="")

        gh = release_upload.Gh("o/r")
        with mock.patch.object(release_upload.subprocess, "run", fake_run):
            self.assertEqual(gh.release_id("0.2.0"), 7)
            self.assertEqual(gh.assets(7)[0]["name"], "A")
            gh.upload("0.2.0", [pathlib.Path("x.upload")])
            gh.delete(5)
            gh.rename(5, "x")
        self.assertEqual(calls[0][:3], ["gh", "api", "repos/o/r/releases/tags/0.2.0"])
        self.assertIn("--paginate", calls[1])
        self.assertEqual(calls[2], ["gh", "release", "upload", "0.2.0", "x.upload", "--repo", "o/r"])
        self.assertEqual(calls[3], ["gh", "api", "-X", "DELETE", "repos/o/r/releases/assets/5"])
        self.assertEqual(calls[4], ["gh", "api", "-X", "PATCH", "repos/o/r/releases/assets/5", "-f", "name=x"])
        with mock.patch.object(release_upload.subprocess, "run", lambda cmd, **kw: subprocess.CompletedProcess(cmd, 1, stdout="", stderr="HTTP 403")):
            with self.assertRaises(RuntimeError) as caught:
                gh.delete(5)
        self.assertIn("HTTP 403", str(caught.exception))


class AssembleLimitsTest(unittest.TestCase):
    """What the publish job holds on its disk and in the release, for the apps of the manifest: their files and two small ones."""

    def run_dir(self, root, names, size=64):
        d = root / "demo-all"
        d.mkdir()
        for n in names:
            (d / n).write_bytes(build_of(n) + (b"" if n.endswith(".apk") else b"." * size))
            icon_fixture.stage_app(d, n)
        return d

    def test_a_full_publication_has_the_files_of_the_manifest_and_two_more_and_fits_the_limit_of_a_release(self):
        m = demo_apps.load()
        names = {demo_apps.release_name(a, c) for a in m["app"] for c in demo_apps.columns_of(a)}
        self.assertEqual(len(names), sum(len(demo_apps.columns_of(a)) for a in m["app"]))
        uploaded = len(names) + 2                      # companion.json and demo-status.json; release-assets.json is not uploaded
        # GitHub: 1000 assets per release. The release holds the packages and bindings of the other jobs too (342 assets on 2026-12-09)
        self.assertLess(uploaded + 342, 1000)
        self.assertGreater(1000 - (uploaded + 342), 300, "room left in the release: the apps of the manifest may grow, the room may not run out")

    def test_consume_leaves_no_input_behind_and_makes_the_same_assets(self):
        m = demo_apps.load()
        names = ["AzWidgets-linux", "AzWidgets-macos", "AzWidgets-android-arm64.apk", "AzCompanion-ios-device.app.zip", "AzNotes-linux"]
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "a").mkdir()
            (root / "b").mkdir()
            plain_in = self.run_dir(root / "a", names)
            eaten_in = self.run_dir(root / "b", names)
            plain = demo_publish.assemble(plain_in, root / "out-plain", "0.2.0", "abc")
            self.assertTrue(all((plain_in / n).exists() for n in names), "without --consume the input stays")
            eaten = demo_publish.assemble(eaten_in, root / "out-eaten", "0.2.0", "abc", consume=True)
            self.assertEqual([n for n in names if (eaten_in / n).exists()], [], "with --consume no input is left")
            self.assertEqual([(x["name"], x["sha256"], x["size"]) for x in plain], [(x["name"], x["sha256"], x["size"]) for x in eaten])
            self.assertEqual(sorted(p.name for p in (root / "out-plain").iterdir()), sorted(p.name for p in (root / "out-eaten").iterdir()))
            self.assertEqual(json.loads((root / "out-plain" / "companion.json").read_text())["files"],
                             json.loads((root / "out-eaten" / "companion.json").read_text())["files"])

    def test_the_same_binary_is_the_same_asset_every_time(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            a = demo_publish.assemble(self.run_dir(root, ["AzWidgets-linux"]), root / "one", "0.2.0", "abc")
            demo_publish.assemble(root / "demo-all", root / "two", "0.2.0", "abc")
            sha256 = demo_publish.sha256_of(root / "one" / "AzWidgets-linux.tar.gz")
            self.assertEqual(sha256, demo_publish.sha256_of(root / "two" / "AzWidgets-linux.tar.gz"))
            self.assertEqual(a[0]["sha256"], sha256)

    def test_companion_json_lists_the_phone_files_and_a_desktop_build_of_the_companion_is_no_asset(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            names = ["AzCompanion-linux", "AzCompanion-macos", "AzCompanion-windows.exe", "AzCompanion-android-arm64.apk", "AzCompanion-ios-sim.app.zip"]
            demo_publish.assemble(self.run_dir(root, names), root / "out", "0.2.0", "abc")
            c = json.loads((root / "out" / "companion.json").read_text())
            self.assertEqual([f["name"] for f in c["files"]], ["AzCompanion-android-arm64.apk", "AzCompanion-ios-sim.app.zip"])
            listing = json.loads((root / "out" / "release-assets.json").read_text())
            self.assertEqual([x["name"] for x in listing if "linux" in x["name"] or "macos" in x["name"] or "windows" in x["name"]], [])
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            demo_publish.assemble(self.run_dir(root, ["AzCompanion-linux"]), root / "out", "0.2.0", "abc")
            self.assertFalse((root / "out" / "companion.json").exists(), "a run with desktop builds of the companion only has no phone manifest")


class RemoteWorkflowCacheTest(unittest.TestCase):
    """.github/workflows/remote.yml: a build cache newer than the checkout must not make cargo run old code (run 48328708688: the
    checkout was commit B, the log listed the test of commit A, cargo printed no Compiling line)."""

    TOUCH = "Make the sources newer than the restored build"

    @staticmethod
    def steps():
        """{step name: the text of the step} of the one job, in file order."""
        text = (demo_apps.ROOT / ".github" / "workflows" / "remote.yml").read_text(encoding="utf-8")
        body = text.split("\n    steps:\n", 1)[1]
        out = {}
        for chunk in re.split(r"(?m)^      - name: ", body)[1:]:
            name, _, rest = chunk.partition("\n")
            out[name.strip()] = rest
        return out

    def test_the_touch_step_is_after_the_restore_and_before_everything_that_builds(self):
        names = list(self.steps())
        touch = names.index(self.TOUCH)
        self.assertGreater(touch, names.index("Rust build cache"))
        # the generator of the bindings is a workspace crate of the same cache: it must not run stale either
        self.assertLess(touch, names.index("Generate the bindings"))
        self.assertLess(touch, names.index("Run the command"))

    def test_the_touch_step_runs_with_bash_on_every_runner(self):
        step = self.steps()[self.TOUCH]
        self.assertIn("shell: bash", step)
        self.assertNotIn("\n        if:", step, "the step is for every runner and every command")

    def command(self):
        step = self.steps()[self.TOUCH]
        block = step.split("run: |\n", 1)[1]
        lines = [ln[10:] for ln in block.splitlines() if ln.startswith("          ")]
        return "\n".join(lines)

    def test_it_touches_the_checkout_and_leaves_the_cache_and_git_alone(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            now = int(time.time())
            files = {
                "css/src/lib.rs": now - 120,            # the checkout, two minutes ago
                "dll/src/a file with spaces.rs": now - 120,
                "Cargo.lock": now - 120,
                "target/debug/.fingerprint/x/dep-lib-x": now - 5,        # the cache: newer than the checkout, older than now
                ".git/HEAD": now - 120,
            }
            for rel, mtime in files.items():
                path = root / rel
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("x")
                os.utime(path, (mtime, mtime))
            done = subprocess.run(["bash", "-c", self.command()], cwd=root, capture_output=True, text=True)
            self.assertEqual(done.returncode, 0, done.stderr)
            stat = lambda rel: int((root / rel).stat().st_mtime)
            cache = stat("target/debug/.fingerprint/x/dep-lib-x")
            for rel in ("css/src/lib.rs", "dll/src/a file with spaces.rs", "Cargo.lock"):
                self.assertGreater(stat(rel), cache, f"{rel} is older than the restored build: cargo would take its crate as fresh")
            self.assertEqual(cache, now - 5, "the restored build keeps its time")
            self.assertEqual(stat(".git/HEAD"), now - 120, "git's own files are not touched")

    def test_the_command_of_a_run_needs_no_touch_prefix(self):
        text = (demo_apps.ROOT / "scripts" / "remote.sh").read_text(encoding="utf-8")
        self.assertIn("needs no `find ... -exec touch` prefix", text)


class WorkflowPipeExitCodeTest(unittest.TestCase):
    """A `| tee` in a workflow step hides the exit code of the command on its left unless the step runs with pipefail: GitHub's default
    bash on Linux is `bash -e`, only an explicit `shell: bash` (or `set -o pipefail`) adds it. The coverage analysis step stayed green
    when analyze_coverage.py failed."""

    @staticmethod
    def steps_with_tee():
        """[(workflow file, line number, the text of the step up to the tee line)] for every `| tee` that is not a deliberate `|| true`."""
        found = []
        for path in sorted((demo_apps.ROOT / ".github" / "workflows").glob("*.yml")):
            lines = path.read_text(encoding="utf-8").split("\n")
            for number, line in enumerate(lines):
                if not re.search(r"\|\s*tee\b", line) or line.lstrip().startswith("#") or "|| true" in line:
                    continue
                start = number
                while start > 0 and not re.match(r"\s*- (name|uses|run):", lines[start]):
                    start -= 1
                found.append((path.name, number + 1, "\n".join(lines[start:number + 1])))
        return found

    def test_the_scan_finds_the_tee_steps_of_the_workflows(self):
        found = self.steps_with_tee()
        self.assertGreater(len(found), 50, "the scan sees the tee pipes of rust.yml")
        self.assertIn("remote.yml", {name for name, _, _ in found})

    def test_every_tee_step_runs_with_pipefail(self):
        bad = [f"{name}:{number}" for name, number, block in self.steps_with_tee()
               if "pipefail" not in block and not re.search(r"shell:\s*bash", block)]
        self.assertEqual(bad, [], "a failing command on the left of `| tee` stays green here: add `set -o pipefail` to the step")

    def test_the_coverage_analysis_step_sets_pipefail_before_the_pipe(self):
        text = (demo_apps.ROOT / ".github" / "workflows" / "rust.yml").read_text(encoding="utf-8")
        step = text.split("- name: Run coverage analysis\n", 1)[1].split("\n      - name:", 1)[0]
        self.assertIn("set -o pipefail", step)
        self.assertLess(step.index("set -o pipefail"), step.index("python3 scripts/analyze_coverage.py"))

    def test_the_scan_catches_a_step_without_pipefail(self):
        """The check itself: the old coverage step (no shell, no pipefail) is reported, the fixed one is not."""
        old = "      - name: Run coverage analysis\n        run: python3 scripts/analyze_coverage.py coverage.txt | tee coverage_analysis.txt"
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            (root / ".github" / "workflows").mkdir(parents=True)
            (root / ".github" / "workflows" / "a.yml").write_text("steps:\n" + old + "\n", encoding="utf-8")
            (root / ".github" / "workflows" / "b.yml").write_text(
                "steps:\n      - name: x\n        run: |\n          set -o pipefail\n          python3 a.py | tee b.txt\n", encoding="utf-8")
            with mock.patch.object(demo_apps, "ROOT", root):
                found = {name: block for name, _, block in self.steps_with_tee()}
        self.assertNotIn("pipefail", found["a.yml"])
        self.assertIn("pipefail", found["b.yml"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
