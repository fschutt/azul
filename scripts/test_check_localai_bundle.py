#!/usr/bin/env python3
"""Tests of scripts/ci/check_localai_bundle.py (does the bundle of an app that offers on-device AI hold the runtime library?) and of the
places that put the library there: demo_apps.py (the `local_ai` flag and the plan), demo_publish.py (the desktop archives),
demo_build.py (the APK and the iOS app), the build scripts and demos.yml.

    python3 scripts/test_check_localai_bundle.py            (Python 3.11+, standard library only)
"""
import contextlib
import copy
import io
import os
import pathlib
import re
import shutil
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE / "ci"))
import check_localai_bundle as clb  # noqa: E402
import demo_apps  # noqa: E402
import demo_build  # noqa: E402
import demo_publish  # noqa: E402
import icon_fixture  # noqa: E402

_ICONS = tempfile.TemporaryDirectory()
_ICONS_VAR = mock.patch.dict(os.environ, {"AZ_APP_ICONS": _ICONS.name})


def setUpModule():
    icon_fixture.write(_ICONS.name, ("AzMail", "AzNotes", "AzWidgets"))      # made up: the preflight host draws no SVG
    _ICONS_VAR.start()


def tearDownModule():
    _ICONS_VAR.stop()
    _ICONS.cleanup()

NAMES = clb.REQUIRED_EXPORTS


def elf(machine=62, names=NAMES, noise=b""):
    """A minimal ELF64 shared library whose dynamic symbol table defines `names` (the names in `noise` only appear as bytes)."""
    strtab = b"\0"
    offsets = {}
    for name in names:
        offsets[name] = len(strtab)
        strtab += name.encode() + b"\0"
    dynsym = bytes(24) + b"".join(struct.pack("<IBBHQQ", offsets[n], 0x12, 0, 1, 0x1000, 0) for n in names)
    shstr = b"\0.dynsym\0.dynstr\0.shstrtab\0"
    off_dynsym = 64
    off_strtab = off_dynsym + len(dynsym)
    off_shstr = off_strtab + len(strtab)
    off_sh = off_shstr + len(shstr)

    def section(name, kind, offset, size, link=0):
        return struct.pack("<IIQQQQIIQQ", name, kind, 0, 0, offset, size, link, 0, 8, 24 if kind == 11 else 0)

    headers = bytes(64) + section(1, 11, off_dynsym, len(dynsym), 2) + section(9, 3, off_strtab, len(strtab)) + section(17, 3, off_shstr, len(shstr))
    header = b"\x7fELF" + bytes([2, 1, 1, 0]) + bytes(8) + struct.pack("<HHIQQQIHHHHHH", 3, machine, 1, 0, 0, off_sh, 0, 64, 56, 0, 64, 4, 3)
    return header + dynsym + strtab + shstr + headers + noise


def macho(cpu=0x0100000C, names=NAMES):
    return b"\xcf\xfa\xed\xfe" + struct.pack("<I", cpu) + bytes(24) + b"".join(b"_" + n.encode() + b"\0" for n in names)


def pe(machine=0x8664, names=NAMES):
    head = b"MZ" + bytes(0x3A) + struct.pack("<I", 0x80)
    return head + bytes(0x80 - len(head)) + b"PE\0\0" + struct.pack("<H", machine) + bytes(60) + b"".join(n.encode() + b"\0" for n in names)


def library(column):
    """A good runtime library for `column`."""
    kind, cpu = clb.EXPECTED[column]
    return {
        "elf": lambda: elf(62 if cpu == "x86_64" else 183),
        "macho": lambda: macho(0x01000007 if cpu == "x86_64" else 0x0100000C),
        "pe": lambda: pe(),
    }[kind]()


def tar_gz(members):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as t:
        for name, data in members.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            t.addfile(info, io.BytesIO(data))
    return buf.getvalue()


def zipped(members):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        for name, data in members.items():
            z.writestr(name, data)
    return buf.getvalue()


class LibraryTest(unittest.TestCase):
    def test_a_good_library_passes_on_every_column(self):
        for column in clb.EXPECTED:
            self.assertEqual(clb.inspect(library(column), column), [], column)

    def test_the_processor_must_be_the_one_of_the_column(self):
        self.assertEqual(clb.inspect(elf(183), "android-x86_64"), ["is built for aarch64, android-x86_64 needs x86_64"])
        self.assertEqual(clb.inspect(macho(0x01000007), "macos-arm64"), ["is built for x86_64, macos-arm64 needs aarch64"])
        self.assertEqual(clb.inspect(macho(0x0100000C), "macos-intel"), ["is built for aarch64, macos-intel needs x86_64"])
        self.assertEqual(clb.inspect(pe(0xAA64), "windows"), ["is built for aarch64, windows needs x86_64"])

    def test_the_kind_of_file_must_be_the_one_of_the_platform(self):
        self.assertEqual(clb.inspect(elf(), "windows"), ["is no pe library (elf), which windows needs"])
        self.assertEqual(clb.inspect(pe(), "linux"), ["is no elf library (pe), which linux needs"])
        self.assertEqual(clb.inspect(b"not a library at all", "ios-sim"), ["is no macho library (unknown file), which ios-sim needs"])

    def test_every_function_the_loader_looks_up_must_be_exported(self):
        for missing in NAMES:
            names = [n for n in NAMES if n != missing]
            for column, data in (("linux", elf(names=names)), ("macos-arm64", macho(names=names)), ("windows", pe(names=names))):
                problems = clb.inspect(data, column)
                self.assertEqual(len(problems), 1, (missing, column, problems))
                self.assertIn(missing, problems[0])

    def test_a_name_that_is_only_a_string_in_an_elf_file_is_not_an_export(self):
        names = [n for n in NAMES if n != "azl_kev_ask"]
        problems = clb.inspect(elf(names=names, noise=b"azl_kev_ask: a message in the code"), "linux")
        self.assertEqual(len(problems), 1)
        self.assertIn("azl_kev_ask", problems[0])

    def test_the_exports_of_the_ffi_file_are_the_ones_this_check_requires(self):
        ffi = (ROOT / "libs" / "localai-candle" / "src" / "ffi.rs").read_text(encoding="utf-8")
        exported = set(re.findall(r'#\[no_mangle\]\s*pub (?:unsafe )?extern "C" fn (azl_\w+)', ffi))
        self.assertEqual(exported, set(NAMES))
        loader = (ROOT / "libs" / "localai" / "src" / "loader.rs").read_text(encoding="utf-8")
        looked_up = set(re.findall(r'symbol!\(lib, "(azl_\w+)"', loader))
        self.assertEqual(looked_up, set(NAMES))


class NamesTest(unittest.TestCase):
    def test_the_file_names_are_the_ones_the_apps_look_for(self):
        source = (ROOT / "libs" / "localai" / "src" / "local.rs").read_text(encoding="utf-8")
        for name in {clb.SO, clb.DYLIB, clb.DLL}:
            self.assertIn(f'"{name}"', source)
        self.assertEqual({clb.SHIPPED_NAME[c] for c in ("linux", "android-arm64", "android-x86_64")}, {clb.SO})
        self.assertEqual({clb.SHIPPED_NAME[c] for c in ("macos-arm64", "macos-intel", "ios-device", "ios-sim")}, {clb.DYLIB})
        self.assertEqual(clb.SHIPPED_NAME["windows"], clb.DLL)
        self.assertIn('pub const FRAMEWORKS_DIR: &str = "Frameworks";', source)

    def test_every_column_of_the_manifest_has_a_runtime_and_the_phone_targets_agree(self):
        self.assertEqual(set(clb.EXPECTED), set(demo_apps.ARTIFACT_COLUMNS))
        self.assertEqual(set(clb.SHIPPED_NAME), set(demo_apps.ARTIFACT_COLUMNS))
        for column, target in demo_apps.MOBILE_TARGETS.items():
            self.assertEqual(clb.RUST_TARGET[column], target, column)

    def test_where_each_bundle_keeps_the_library(self):
        self.assertEqual(clb.path_in_bundle("linux", "AzMail"), "runtime/libazul_localai_candle.so")
        self.assertEqual(clb.path_in_bundle("macos-intel", "AzMail"), "Azlin Mail.app/Contents/MacOS/libazul_localai_candle.dylib")
        self.assertEqual(clb.path_in_bundle("windows", "AzMail"), "runtime/azul_localai_candle.dll")
        self.assertEqual(clb.path_in_bundle("android-arm64", "AzMail"), "lib/arm64-v8a/libazul_localai_candle.so")
        self.assertEqual(clb.path_in_bundle("android-x86_64", "AzMail"), "lib/x86_64/libazul_localai_candle.so")
        self.assertEqual(clb.path_in_bundle("ios-sim", "AzMeet"), "AzMeet.app/Frameworks/libazul_localai_candle.dylib")
        self.assertEqual(clb.staged_name("macos-arm64"), "localai-runtime-macos-arm64.dylib")
        self.assertEqual(clb.staged_name("windows"), "localai-runtime-windows.dll")
        self.assertEqual(len({clb.staged_name(c) for c in clb.EXPECTED}), len(clb.EXPECTED), "one file per column: several can sit in one folder")

    def test_the_script_asks_this_file_for_the_names_of_a_column(self):
        for column in clb.EXPECTED:
            for what, want in (("target", clb.RUST_TARGET[column]), ("file", clb.SHIPPED_NAME[column]), ("staged", clb.staged_name(column)),
                               ("kind", clb.kind_of(column))):
                buf = io.StringIO()
                with contextlib.redirect_stdout(buf):
                    self.assertEqual(clb.main(["name", what, column]), 0)
                self.assertEqual(buf.getvalue().strip(), want)
        self.assertEqual({clb.kind_of(c) for c in clb.EXPECTED}, {"desktop", "android", "ios"})


class BundleTest(unittest.TestCase):
    def test_a_desktop_archive_holds_the_library_next_to_the_program(self):
        for column in clb.DESKTOP:
            good = tar_gz({"AzMail-x": b"program", clb.path_in_bundle(column, "AzMail"): library(column)})
            self.assertEqual(clb.check_bundle(good, "AzMail", column), [], column)
            without = tar_gz({"AzMail-x": b"program"})
            problems = clb.check_bundle(without, "AzMail", column)
            self.assertEqual(len(problems), 1, column)
            self.assertIn(f"has no {clb.path_in_bundle(column, 'AzMail')}", problems[0])
            self.assertIn("runtime was not found", problems[0])

    def test_a_library_in_another_place_of_the_archive_is_not_the_one_of_the_app(self):
        # loose beside the program it would be taken from the Downloads folder too, where a web page can save a file
        for place in ("libazul_localai_candle.so", "lib/libazul_localai_candle.so"):
            archive = tar_gz({"AzMail-linux": b"program", place: library("linux")})
            self.assertIn("has no runtime/libazul_localai_candle.so", clb.check_bundle(archive, "AzMail", "linux")[0])

    def test_a_dot_slash_in_the_name_of_a_member_is_the_same_file(self):
        archive = tar_gz({"./AzMail-linux": b"program", "./runtime/libazul_localai_candle.so": library("linux")})
        self.assertEqual(clb.check_bundle(archive, "AzMail", "linux"), [])

    def test_the_library_must_be_the_one_of_the_column(self):
        archive = tar_gz({clb.path_in_bundle("macos-arm64", "AzMail"): library("macos-intel")})
        self.assertEqual(len(clb.check_bundle(archive, "AzMail", "macos-arm64")), 1)

    def test_an_app_that_offers_no_on_device_ai_must_not_carry_the_library(self):
        archive = tar_gz({"AzWidgets-linux": b"program", clb.path_in_bundle("linux", "AzWidgets"): library("linux")})
        problems = clb.check_bundle(archive, "AzWidgets", "linux", offers_ai=False)
        self.assertEqual(len(problems), 1)
        self.assertIn("does not offer on-device AI", problems[0])
        self.assertEqual(clb.check_bundle(tar_gz({"AzWidgets-linux": b"program"}), "AzWidgets", "linux", offers_ai=False), [])

    def test_an_apk_holds_the_library_in_the_folder_of_its_abi(self):
        for column, abi in clb.ANDROID_ABI.items():
            path = f"lib/{abi}/libazul_localai_candle.so"
            good = zipped({"classes.dex": b"dex", f"lib/{abi}/libazul.so": library(column), path: library(column)})
            self.assertEqual(clb.check_bundle(good, "AzMeet", column), [], column)
            other = "x86_64" if abi == "arm64-v8a" else "arm64-v8a"
            wrong = zipped({"classes.dex": b"dex", f"lib/{other}/libazul_localai_candle.so": library(column)})
            self.assertIn(f"has no {path}", clb.check_bundle(wrong, "AzMeet", column)[0])

    def test_an_ios_app_holds_the_library_in_its_frameworks(self):
        for column in ("ios-device", "ios-sim"):
            good = zipped({"AzMeet.app/AzMeet": b"program", "AzMeet.app/Frameworks/libazul_localai_candle.dylib": library(column)})
            self.assertEqual(clb.check_bundle(good, "AzMeet", column), [], column)
            loose = zipped({"AzMeet.app/AzMeet": b"program", "AzMeet.app/libazul_localai_candle.dylib": library(column)})
            self.assertIn("AzMeet.app/Frameworks/libazul_localai_candle.dylib", clb.check_bundle(loose, "AzMeet", column)[0])

    def test_a_file_that_is_no_archive_is_a_problem_and_no_crash(self):
        with tempfile.TemporaryDirectory() as d:
            path = pathlib.Path(d) / "AzMail-linux.tar.gz"
            path.write_bytes(b"this is not a gzip file")
            problems = clb.check_bundle(path, "AzMail", "linux", label="AzMail-linux.tar.gz")
        self.assertEqual(len(problems), 1)
        self.assertIn("cannot be read", problems[0])

    def test_the_command_line_checks_a_runtime_file_and_a_bundle(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            good = root / "good.so"
            good.write_bytes(library("linux"))
            bad = root / "bad.so"
            bad.write_bytes(elf(names=NAMES[:3]))
            archive = root / "AzMail-linux.tar.gz"
            archive.write_bytes(tar_gz({"AzMail-linux": b"program"}))
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(clb.main(["runtime", str(good), "--column", "linux"]), 0)
                self.assertEqual(clb.main(["runtime", str(bad), "--column", "linux"]), 1)
                self.assertEqual(clb.main(["bundle", str(archive), "--app", "AzMail", "--column", "linux"]), 1)
                self.assertEqual(clb.main(["bundle", str(archive), "--app", "AzWidgets", "--column", "linux", "--no-ai"]), 0)


class ManifestTest(unittest.TestCase):
    def setUp(self):
        self.m = demo_apps.load()

    def test_the_apps_that_open_the_runtime_say_so_and_the_check_agrees(self):
        self.assertEqual(sorted(a["package"] for a in self.m["app"] if a["local_ai"]), ["AzMail", "AzMeet"])
        self.assertEqual([e for e in demo_apps.check(self.m) if "local_ai" in e], [])

    def test_an_app_that_opens_the_runtime_and_does_not_say_so_fails_the_check(self):
        m = copy.deepcopy(self.m)
        next(a for a in m["app"] if a["package"] == "AzMail")["local_ai"] = False
        errors = [e for e in demo_apps.check(m) if "local_ai" in e]
        self.assertEqual(len(errors), 1)
        self.assertIn("AzMail", errors[0])

    def test_an_app_that_says_so_and_does_not_open_the_runtime_fails_the_check(self):
        m = copy.deepcopy(self.m)
        next(a for a in m["app"] if a["package"] == "AzWidgets")["local_ai"] = True
        errors = [e for e in demo_apps.check(m) if "local_ai" in e]
        self.assertEqual(len(errors), 1)
        self.assertIn("AzWidgets", errors[0])

    def test_the_flag_is_true_or_false(self):
        m = copy.deepcopy(self.m)
        next(a for a in m["app"] if a["package"] == "AzWidgets")["local_ai"] = "yes"
        self.assertTrue([e for e in demo_apps.check(m) if "local_ai must be true or false" in e])


class PlanTest(unittest.TestCase):
    def setUp(self):
        self.m = demo_apps.load()

    def entries(self, plan, kind):
        keys = {"desktop": ("apps_linux", "apps_macos", "apps_windows"), "phone": ("apps_android", "apps_ios")}[kind]
        return [e for k in keys for e in plan[k]]

    def test_each_desktop_leg_builds_the_runtime_once_in_a_job_that_has_an_app_that_opens_it(self):
        plan = demo_apps.plan(self.m)
        built = {}
        for e in self.entries(plan, "desktop"):
            if e["runtime_column"]:
                self.assertEqual(e["runtime_column"], e["leg"])
                self.assertEqual(e["runtime_artifact"], f"demoruntime-{e['leg']}")
                self.assertTrue({"AzMail", "AzMeet"} & set(e["apps"].split()), e["apps"])
                built[e["leg"]] = built.get(e["leg"], 0) + 1
        self.assertEqual(built, {leg: 1 for leg in demo_apps.DESKTOP})

    def test_a_run_of_apps_that_do_not_open_the_runtime_builds_none(self):
        plan = demo_apps.plan(self.m, only=["AzWidgets", "AzMaps"])
        entries = self.entries(plan, "desktop") + self.entries(plan, "phone")
        self.assertTrue(entries)
        self.assertEqual({e["runtime_column"] for e in entries}, {""})

    def test_a_phone_job_builds_the_runtime_for_its_column_when_an_app_of_it_opens_it(self):
        plan = demo_apps.plan(self.m, e2e=True)
        shipped = [e for e in self.entries(plan, "phone") if not e["variant"]]
        self.assertEqual(sorted(e["runtime_column"] for e in shipped), sorted(e["leg"] for e in shipped))
        qa = [e for e in self.entries(plan, "phone") if e["variant"]]
        self.assertTrue(qa)
        self.assertEqual({e["runtime_column"] for e in qa}, {""}, "a QA build is an artifact for the scripts and carries no runtime")
        for e in self.entries(plan, "desktop"):
            if e["variant"]:
                self.assertEqual((e["runtime_column"], e["runtime_artifact"]), ("", ""))


class WorkflowTest(unittest.TestCase):
    def setUp(self):
        self.text = (ROOT / ".github" / "workflows" / "demos.yml").read_text(encoding="utf-8")
        body = self.text[self.text.index("\njobs:\n"):]
        parts = re.split(r"(?m)^  ([A-Za-z_][\w-]*):[ \t]*$", body)
        self.jobs = {parts[i]: parts[i + 1] for i in range(1, len(parts) - 1, 2)}

    def test_every_apps_job_builds_the_runtime_with_the_script_and_reads_its_column_from_the_plan(self):
        for name in ("apps_linux", "apps_macos", "apps_windows", "apps_android", "apps_ios"):
            body = self.jobs[name]
            self.assertIn("if: ${{ matrix.runtime_column != '' }}", body, name)
            self.assertIn('run: bash scripts/ci/localai_runtime.sh "$RUNTIME_COLUMN" runtime-out', body, name)
            self.assertIn("RUNTIME_COLUMN: ${{ matrix.runtime_column }}", body, name)

    def test_the_desktop_jobs_keep_the_library_as_an_artifact_and_the_phone_jobs_hand_it_to_the_build(self):
        for name in ("apps_linux", "apps_macos", "apps_windows"):
            self.assertIn("name: ${{ matrix.runtime_artifact }}", self.jobs[name], name)
            self.assertIn("path: runtime-out", self.jobs[name], name)
        for name in ("apps_android", "apps_ios"):
            self.assertIn("--runtime runtime-out", self.jobs[name], name)
            step = self.jobs[name].split("- name: The runtime library of the on-device AI")[1].split("- name: Build")[0]
            self.assertIn("continue-on-error: true", step, name)

    def test_the_windows_step_runs_in_bash_and_the_android_step_has_the_ndk(self):
        step = self.jobs["apps_windows"].split("- name: The runtime library of the on-device AI")[1].split("- uses:")[0]
        self.assertIn("shell: bash", step)
        step = self.jobs["apps_android"].split("- name: The runtime library of the on-device AI")[1].split("- name: Build")[0]
        self.assertIn("ANDROID_NDK_HOME: ${{ steps.ndk.outputs.ndk-path }}", step)

    def test_the_publication_packs_the_library_and_checks_the_bundles_before_it_uploads(self):
        publish = self.jobs["publish"]
        self.assertIn("pattern: demoruntime-*", publish)
        self.assertIn("--runtime demo-runtime", publish)
        check = publish.index("python3 scripts/ci/check_localai_bundle.py assets release-assets")
        self.assertLess(publish.index("demo_publish.py assemble"), check)
        self.assertLess(check, publish.index("Upload them to the release"))

    def test_no_expression_is_expanded_into_one_of_the_new_scripts(self):
        for run in re.findall(r"(?ms)^        run: (.*?)(?=^        \S|^      - |\Z)", self.text):
            if "localai" in run:
                self.assertNotIn("${{", run)


class BuildScriptTest(unittest.TestCase):
    def test_the_android_script_puts_the_library_in_the_folder_of_the_abi_under_the_name_the_app_looks_for(self):
        text = (ROOT / "scripts" / "build-android.sh").read_text(encoding="utf-8")
        self.assertIn('cp "$AZ_ANDROID_LOCALAI_RUNTIME" "$BUILD_DIR/lib/$ABI/libazul_localai_candle.so"', text)
        self.assertLess(text.index("AZ_ANDROID_LOCALAI_RUNTIME\" \"$BUILD_DIR"), text.index('"$BT/aapt" add base.apk "lib/$ABI/"'))

    def test_the_ios_script_puts_the_library_in_frameworks_and_signs_it_before_the_app(self):
        text = (ROOT / "scripts" / "build-ios.sh").read_text(encoding="utf-8")
        self.assertIn('cp "$AZ_IOS_LOCALAI_RUNTIME" "$BUNDLE_DIR/Frameworks/libazul_localai_candle.dylib"', text)
        nested = text.index('codesign --force --sign - --timestamp=none "$BUNDLE_DIR/Frameworks/libazul_localai_candle.dylib"')
        self.assertLess(nested, text.index('codesign --force --sign - --timestamp=none "$BUNDLE_DIR"'))

    def test_the_runtime_script_builds_the_crate_for_the_target_of_the_column_and_runs_the_check_on_it(self):
        text = (ROOT / "scripts" / "ci" / "localai_runtime.sh").read_text(encoding="utf-8")
        self.assertIn("cd libs/localai-candle && cargo build --release --lib --locked --target", text)
        self.assertIn('python3 "$check" runtime "$out/$staged" --column "$column"', text)
        self.assertTrue(os.access(ROOT / "scripts" / "ci" / "localai_runtime.sh", os.X_OK))

    def test_the_runtime_script_gives_an_apple_library_a_plain_install_name_before_it_signs_it(self):
        text = (ROOT / "scripts" / "ci" / "localai_runtime.sh").read_text(encoding="utf-8")
        self.assertEqual(text.count('install_name_tool -id "@rpath/$file" "$out/$staged"'), 2)
        name = 'install_name_tool -id "@rpath/$file"'
        self.assertLess(text.index(name), text.index('codesign --force --sign - "$out/$staged"'))
        self.assertLess(text.rindex(name), text.index('codesign --force --sign - --timestamp=none "$out/$staged"'))
        self.assertIn("has a wrong install name", text)


class RuntimeLockTest(unittest.TestCase):
    """The library that ships is built from a lock in git (`cargo build --locked`), never from what crates.io offers that day.
    The script runs here in a copy of the tree with stand-ins for rustup and cargo: no lock, an untracked lock and a tracked lock."""

    LOCK = pathlib.Path("libs") / "localai-candle" / "Cargo.lock"
    TARGET = "x86_64-unknown-linux-gnu"

    def tree(self, d, lock, tracked=None):
        """A copy of the files the script needs in `d`/repo, the stand-ins in `d`/bin; returns (repo, environment, the file the cargo stand-in logs to)."""
        repo = pathlib.Path(d) / "repo"
        (repo / "scripts" / "ci").mkdir(parents=True)
        for rel in ("scripts/ci/localai_runtime.sh", "scripts/ci/check_localai_bundle.py"):
            shutil.copy(ROOT / rel, repo / rel)
        (repo / self.LOCK.parent).mkdir(parents=True)
        if lock:
            (repo / self.LOCK).write_text("version = 4\n", encoding="utf-8")
        bin_dir = pathlib.Path(d) / "bin"
        bin_dir.mkdir()
        log = pathlib.Path(d) / "cargo.log"
        for name, body in (("cargo", f'echo "$PWD: $@" >> "{log}"\n'), ("rustup", "")):
            path = bin_dir / name
            path.write_text("#!/bin/sh\n" + body, encoding="utf-8")
            path.chmod(path.stat().st_mode | stat.S_IEXEC)
        if tracked is not None:
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
            subprocess.run(["git", "add", *tracked], cwd=repo, check=True)
        return repo, {**os.environ, "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}"}, log

    def run_script(self, repo, env):
        return subprocess.run(["bash", "scripts/ci/localai_runtime.sh", "linux", str(repo / "out")], cwd=repo, env=env,
                              capture_output=True, text=True)

    def test_a_missing_lock_stops_the_build_before_cargo_runs(self):
        with tempfile.TemporaryDirectory() as d:
            repo, env, log = self.tree(d, lock=False)
            ran = self.run_script(repo, env)
            self.assertNotEqual(ran.returncode, 0)
            self.assertIn(f"{self.LOCK} is missing", ran.stdout + ran.stderr)
            self.assertFalse(log.exists(), "cargo ran without a lock")

    def test_a_lock_that_git_does_not_track_stops_the_build_before_cargo_runs(self):
        with tempfile.TemporaryDirectory() as d:
            repo, env, log = self.tree(d, lock=True, tracked=["scripts"])
            ran = self.run_script(repo, env)
            self.assertNotEqual(ran.returncode, 0)
            self.assertIn("is not tracked by git", ran.stdout + ran.stderr)
            self.assertFalse(log.exists(), "cargo ran with a lock that is not committed")

    def test_a_tracked_lock_is_built_with_locked_for_the_target_of_the_column(self):
        with tempfile.TemporaryDirectory() as d:
            repo, env, log = self.tree(d, lock=True, tracked=["scripts", str(self.LOCK)])
            self.run_script(repo, env)  # it fails after cargo: the stand-in builds no library
            calls = [line for line in log.read_text(encoding="utf-8").splitlines() if " build " in line]
            self.assertEqual(len(calls), 1, calls)
            self.assertTrue(calls[0].startswith(f"{repo.resolve()}/libs/localai-candle: "), calls[0])
            self.assertIn(f"build --release --lib --locked --target {self.TARGET}", calls[0])

    def test_every_cargo_build_of_the_script_is_locked_and_comes_after_the_check_of_the_lock(self):
        text = (ROOT / "scripts" / "ci" / "localai_runtime.sh").read_text(encoding="utf-8")
        builds = [line for line in text.splitlines() if re.search(r"\bcargo (build|rustc|check|test)\b", line) and not line.lstrip().startswith("#")]
        self.assertTrue(builds)
        for line in builds:
            self.assertIn("--locked", line)
        self.assertLess(text.index('[ -f "$lock" ]'), text.index("cargo build --release"))
        self.assertLess(text.index("git ls-files --error-unmatch"), text.index("cargo build --release"))

    def test_the_lock_is_in_git_and_not_ignored(self):
        if not (ROOT / ".git").exists():
            self.skipTest("not a git checkout")
        tracked = subprocess.run(["git", "ls-files", "--error-unmatch", str(self.LOCK)], cwd=ROOT, capture_output=True, text=True)
        self.assertEqual(tracked.returncode, 0, f"{self.LOCK} is not tracked: {tracked.stderr.strip()}")
        ignored = subprocess.run(["git", "check-ignore", "-q", str(self.LOCK)], cwd=ROOT)
        self.assertEqual(ignored.returncode, 1, f"{self.LOCK} is ignored by .gitignore")

    def test_the_jobs_that_build_the_library_do_it_with_the_script_and_with_nothing_else(self):
        # no job of a workflow builds the crate by itself: it would skip the lock check and `--locked`
        for path in (ROOT / ".github" / "workflows").glob("*.yml"):
            for n, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                if "localai-candle" in line and re.search(r"\bcargo (build|rustc|install)\b", line):
                    self.assertIn("--locked", line, f"{path.name}:{n}")


class PublishTest(unittest.TestCase):
    """The archives of the desktop apps: the runtime library in `runtime/` next to the program for the apps that offer on-device AI, in none other."""

    def run_dir(self, root, names):
        out = root / "demoapps-x" / "demos-out"
        out.mkdir(parents=True)
        for n in names:
            (out / n).write_bytes(b"binary of " + n.encode())
            column = "macos-intel" if n.endswith("-macos-intel") else "macos-arm64"
            runtime = root / clb.staged_name(column)
            runtime.write_bytes(library(column))
            icon_fixture.stage_app(out, n, [(runtime, clb.DYLIB)] if n.startswith("AzMail") else [])      # the macOS job packs it in
        return root

    def runtime_dir(self, root, columns=clb.DESKTOP):
        folder = root / "demo-runtime"
        folder.mkdir()
        for column in columns:
            (folder / clb.staged_name(column)).write_bytes(library(column))
        return folder

    def test_the_archives_of_the_apps_that_offer_it_hold_the_library_and_the_others_do_not(self):
        names = ["AzMail-linux", "AzMail-macos", "AzMail-macos-intel", "AzMail-windows.exe", "AzNotes-linux", "AzWidgets-linux", "AzWidgets-macos"]
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            run = self.run_dir(root, names)
            out = root / "release"
            demo_publish.assemble(run, out, "0.2.0", "abc", runtime_dir=self.runtime_dir(root))
            with tarfile.open(out / "AzMail-linux.tar.gz") as t:
                self.assertEqual(sorted(n for n in t.getnames() if not n.startswith("share/")), sorted(["AzMail-linux", f"runtime/{clb.SO}"]))
                self.assertEqual(t.getmember(f"runtime/{clb.SO}").mode, 0o755)
                self.assertEqual(t.extractfile(f"runtime/{clb.SO}").read(), library("linux"))
            with tarfile.open(out / "AzMail-macos.tar.gz") as t:
                self.assertEqual({n.split("/")[0] for n in t.getnames()}, {"Azlin Mail.app", "README-macOS.txt", "unquarantine.sh"})
                self.assertEqual(t.extractfile(clb.path_in_bundle("macos-arm64", "AzMail")).read(), library("macos-arm64"))
            with tarfile.open(out / "AzMail-macos-intel.tar.gz") as t:
                self.assertEqual(t.extractfile(clb.path_in_bundle("macos-intel", "AzMail")).read(), library("macos-intel"))
            with tarfile.open(out / "AzMail-windows.exe.tar.gz") as t:
                self.assertEqual(sorted(t.getnames()), sorted([f"runtime/{clb.DLL}", "AzMail-windows.exe"]))
            with tarfile.open(out / "AzWidgets-linux.tar.gz") as t:
                self.assertEqual([n for n in t.getnames() if not n.startswith("share/")], ["AzWidgets-linux"])
            with contextlib.redirect_stdout(io.StringIO()) as printed:
                self.assertEqual(clb.main(["assets", str(out)]), 0)
            self.assertIn("ok   AzMail-linux.tar.gz", printed.getvalue())
            self.assertIn("ok   AzWidgets-linux.tar.gz", printed.getvalue())

    def test_the_publication_stops_when_an_app_that_offers_it_has_no_library_to_pack(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            run = self.run_dir(root, ["AzMail-linux"])
            with self.assertRaises(SystemExit) as caught:
                demo_publish.assemble(run, root / "none", "0.2.0", "abc")
            self.assertIn("AzMail offers on-device AI", str(caught.exception))
            with self.assertRaises(SystemExit) as caught:
                demo_publish.assemble(run, root / "other", "0.2.0", "abc", runtime_dir=self.runtime_dir(root, columns=("windows",)))
            self.assertIn(clb.staged_name("linux"), str(caught.exception))

    def test_an_app_that_does_not_offer_it_needs_no_library(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            demo_publish.assemble(self.run_dir(root, ["AzWidgets-linux"]), root / "out", "0.2.0", "abc")
            with tarfile.open(root / "out" / "AzWidgets-linux.tar.gz") as t:
                self.assertEqual([n for n in t.getnames() if not n.startswith("share/")], ["AzWidgets-linux"])

    def test_the_check_of_the_assets_finds_an_archive_made_without_the_library(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            out = root / "release"
            out.mkdir()
            (out / "AzMail-linux.tar.gz").write_bytes(tar_gz({"AzMail-linux": b"program"}))
            (out / "AzWidgets-linux.tar.gz").write_bytes(tar_gz({"AzWidgets-linux": b"program", f"runtime/{clb.SO}": library("linux")}))
            with contextlib.redirect_stdout(io.StringIO()) as printed:
                self.assertEqual(clb.main(["assets", str(out)]), 1)
            text = printed.getvalue()
            self.assertIn("FAIL AzMail-linux.tar.gz", text)
            self.assertIn("FAIL AzWidgets-linux.tar.gz", text)
            self.assertIn("AzMail-linux.tar.gz: has no runtime/libazul_localai_candle.so", text)
            self.assertIn("AzWidgets does not offer on-device AI", text)

    def test_a_folder_without_any_asset_fails_because_nothing_was_checked(self):
        with tempfile.TemporaryDirectory() as d:
            with contextlib.redirect_stdout(io.StringIO()) as printed:
                self.assertEqual(clb.main(["assets", d]), 1)
            self.assertIn("no release asset of the manifest", printed.getvalue())
            self.assertIn("nothing was checked", printed.getvalue())


class PhoneBuildTest(unittest.TestCase):
    """verify_apk holds an APK of an app that offers on-device AI to the library, and an APK of any other app to having none."""

    def setUp(self):
        patcher = mock.patch.dict(os.environ, {"ANDROID_HOME": "", "ANDROID_SDK_ROOT": ""})
        patcher.start()
        self.addCleanup(patcher.stop)
        import test_android_elf_check as t
        self.t = t
        self.apps = {a["package"]: a for a in demo_apps.load()["app"]}

    def apk(self, root, with_runtime):
        path = pathlib.Path(root) / "AzX.apk"
        entries = [("classes.dex", b"dex\n035", False, 0), ("lib/x86_64/libazul.so", self.t.elf([0x4000] * 3), False, 0)]
        if with_runtime:
            entries.append(("lib/x86_64/libazul_localai_candle.so", self.t.elf([0x4000] * 3), False, 0))
        self.t.apk(path, entries)
        return path

    def test_an_apk_of_an_app_that_offers_it_needs_the_library_and_it_must_load_on_16_kib_pages(self):
        with tempfile.TemporaryDirectory() as d:
            with self.assertRaises(RuntimeError) as caught:
                demo_build.verify_apk(self.apk(d, False), "x86_64", runtime_for=(self.apps["AzMail"], "android-x86_64"))
            self.assertIn("has no lib/x86_64/libazul_localai_candle.so", str(caught.exception))
            # the library of the test is an ELF without the exports: the check of the runtime says so, and the page alignment passes
            with self.assertRaises(RuntimeError) as caught:
                demo_build.verify_apk(self.apk(d, True), "x86_64", runtime_for=(self.apps["AzMail"], "android-x86_64"))
            self.assertIn("does not export azl_abi_version", str(caught.exception))

    def test_an_apk_of_an_app_that_does_not_offer_it_must_not_carry_it(self):
        with tempfile.TemporaryDirectory() as d:
            self.assertEqual(demo_build.verify_apk(self.apk(d, False), "x86_64", runtime_for=(self.apps["AzWidgets"], "android-x86_64")), 1)
            with self.assertRaises(RuntimeError) as caught:
                demo_build.verify_apk(self.apk(d, True), "x86_64", runtime_for=(self.apps["AzWidgets"], "android-x86_64"))
            self.assertIn("does not offer on-device AI", str(caught.exception))

    def test_a_qa_build_is_not_held_to_the_library(self):
        with tempfile.TemporaryDirectory() as d:
            self.assertEqual(demo_build.verify_apk(self.apk(d, False), "x86_64"), 1)


if __name__ == "__main__":
    unittest.main()
