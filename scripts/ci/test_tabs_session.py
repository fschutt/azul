#!/usr/bin/env python3
"""Tests of the tab strip sessions of both phones (scripts/ci/android_qa.sh `tabs`, scripts/ci/ios_qa.sh `tabs`): which scenario files they run by default
(python3 -I scripts/ci/test_tabs_session.py)."""
import re
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
E2E = ROOT / "examples" / "azul-widgets" / "e2e"
DEFAULT = re.compile(r"\$\{AZ_QA_TABS_FILES:-([^}]*)\}")


def default_parts(script):
    """The default AZ_QA_TABS_FILES of a session script, as one list per place that names it (the Android script names it in a comment too)."""
    text = (HERE / script).read_text(encoding="utf-8")
    return [m.group(1).split() for m in DEFAULT.finditer(text)]


def runs(parts, rel):
    """e2e_matrix.py --only: a file runs when its path contains the part."""
    return any(part in rel for part in parts)


def phone_capable(path):
    """A scenario file has a test that can run on a phone: one without `only_on`, or one that names android or ios. A file whose tests are all desktop-only
    (tab_desktop_row.json: the desktop pill row scroll) is skipped on a phone by design and need not be in the phone sessions."""
    import json
    tests = json.loads(Path(path).read_text(encoding="utf-8"))
    return any(t.get("only_on") is None or {"android", "ios"} & set(t["only_on"]) for t in tests)


class DefaultFilesTests(unittest.TestCase):
    def test_every_tab_scenario_of_azwidgets_runs_in_both_phone_sessions(self):
        files = sorted(p.name for p in E2E.glob("tab_*.json") if phone_capable(p))
        self.assertIn("tab_content_toggle.json", files)
        self.assertNotIn("tab_desktop_row.json", files)         # desktop only: skipped on a phone by design
        for script in ("android_qa.sh", "ios_qa.sh"):
            places = default_parts(script)
            self.assertTrue(places, script)
            for parts in places:
                for name in files:
                    self.assertTrue(runs(parts, f"examples/azul-widgets/e2e/{name}"), f"{script} does not run {name} by default")

    def test_a_part_names_exactly_one_file_so_no_file_runs_twice(self):
        files = sorted(p.name for p in E2E.glob("tab_*.json"))
        for script in ("android_qa.sh", "ios_qa.sh"):
            for parts in default_parts(script):
                for part in parts:
                    hits = [n for n in files if part in f"examples/azul-widgets/e2e/{n}"]
                    self.assertEqual(len(hits), 1, f"{script}: '{part}' names {hits}")

    def test_both_phones_run_the_same_files(self):
        android, ios = default_parts("android_qa.sh"), default_parts("ios_qa.sh")
        self.assertTrue(all(sorted(a) == sorted(ios[0]) for a in android), (android, ios))


class DisplayFeaturesTests(unittest.TestCase):
    """The iOS session keeps what the app's window knows of the phone's display (the cutouts the strip builds its lanes around the island from)."""

    TEXT = (HERE / "ios_qa.sh").read_text(encoding="utf-8")

    def test_the_plain_start_and_every_extra_app_are_asked_for_their_display_features(self):
        self.assertEqual(self.TEXT.count('"op":"get_display_features"'), 2)
        self.assertIn("display-features-start.json", self.TEXT)
        self.assertIn("$xn-display-features.json", self.TEXT)
        self.assertEqual(self.TEXT.count("SIMCTL_CHILD_AZ_DEBUG=8797"), 2)

    def test_the_simulators_hardware_keyboard_is_disconnected_on_a_runner_only(self):
        line = next(l for l in self.TEXT.splitlines() if "ConnectHardwareKeyboard" in l and "defaults write" in l)
        self.assertIn('"${GITHUB_ACTIONS:-}" = "true"', line)       # on the user's Mac it is the user's preference
        self.assertLess(self.TEXT.index("ConnectHardwareKeyboard"), self.TEXT.index("simctl create azul-qa"))

    def test_the_script_is_valid_shell(self):
        import subprocess
        self.assertEqual(subprocess.run(["bash", "-n", str(HERE / "ios_qa.sh")]).returncode, 0)


class TextSizeTests(unittest.TestCase):
    """The tab sessions of both phones take a picture at the largest system text size, for the plain start and for every extra app (AzWriter), so that
    'the engine ignores the system text size' is measured on more than one app."""

    def test_android_takes_font_scale_1_3_and_2_0_for_the_plain_start_and_the_extra_apps(self):
        text = (HERE / "android_qa.sh").read_text(encoding="utf-8")
        self.assertIn('device-fontscale-$fs.png', text)
        self.assertIn('$xn-fontscale-$fs.png', text)
        self.assertEqual(text.count("for fs in 1.3 2.0; do"), 2)
        self.assertGreaterEqual(text.count("settings put system font_scale 1.0"), 2)        # put back after each of the two loops

    def test_ios_takes_the_largest_accessibility_size_and_puts_the_default_back(self):
        text = (HERE / "ios_qa.sh").read_text(encoding="utf-8")
        self.assertGreaterEqual(text.count("content_size accessibility-extra-extra-extra-large"), 2)       # + the matrix's text-ax5 size (WP-A11Y, 2 Dec 2026)
        self.assertGreaterEqual(text.count("content_size large"), 2)        # after the plain start, after each extra app (and after the matrix's sizes)
        self.assertIn("device-text-xxxl.png", text)
        self.assertIn("$xn-text-xxxl.png", text)

    def test_the_scripts_are_valid_shell(self):
        import subprocess
        for name in ("android_qa.sh", "ios_qa.sh"):
            self.assertEqual(subprocess.run(["bash", "-n", str(HERE / name)]).returncode, 0, name)


class MatrixTextSizeTests(unittest.TestCase):
    """The matrix sessions of both phones can run the same scenario files once per system text size (AzMail's text_size.json): AZ_QA_TEXT_SIZES."""

    def test_android_sets_the_font_scale_before_each_run_and_puts_1_0_back(self):
        text = (HERE / "android_qa.sh").read_text(encoding="utf-8")
        self.assertIn('for ts in $AZ_QA_TEXT_SIZES; do', text)
        self.assertIn('settings put system font_scale "$ts"', text)
        self.assertIn('--out "$d/matrix-text-$ts"', text)
        self.assertLess(text.index('settings put system font_scale "$ts"'), text.index('--out "$d/matrix-text-$ts"'))

    def test_ios_sets_the_content_size_before_each_run_and_puts_large_back(self):
        text = (HERE / "ios_qa.sh").read_text(encoding="utf-8")
        self.assertIn('for ts in $AZ_QA_TEXT_SIZES; do', text)
        self.assertIn('content_size "$ts"', text)
        self.assertIn('--out "$out/text-$ts"', text)
        self.assertIn("content_size large", text)

    def test_the_plain_matrix_is_what_runs_without_the_variable(self):
        for name in ("android_qa.sh", "ios_qa.sh"):
            text = (HERE / name).read_text(encoding="utf-8")
            self.assertIn("else", text[text.index("AZ_QA_TEXT_SIZES"):])


class AuditJobTests(unittest.TestCase):
    TEXT = (HERE / "audit_job.sh").read_text(encoding="utf-8")

    def test_the_job_builds_the_e2e_variant_of_the_app_and_runs_the_audit_session_on_it(self):
        self.assertIn("mobile-e2e", self.TEXT)
        self.assertIn('"${apps[*]} audit" audit', self.TEXT)
        self.assertIn("demo-out/qa-audit", self.TEXT)

    def test_several_apps_share_one_emulator_boot_through_the_audit_apk_list(self):
        self.assertIn('apps=("$@")', self.TEXT)
        self.assertIn('--apps "${apps[*]}"', self.TEXT)
        self.assertIn('AZ_QA_AUDIT_APKS="${others[*]:-}"', self.TEXT)

    def test_the_script_is_valid_shell(self):
        import subprocess
        self.assertEqual(subprocess.run(["bash", "-n", str(HERE / "audit_job.sh")]).returncode, 0)

    def test_the_audit_session_runs_an_app_script_for_azmaps_by_the_name_of_the_apk(self):
        text = (HERE / "android_qa.sh").read_text(encoding="utf-8")
        self.assertIn("AzMaps-*) ascript=maps", text)


class MatrixRecordTests(unittest.TestCase):
    TEXT = (HERE / "ios_qa.sh").read_text(encoding="utf-8")

    def test_the_iphone_matrix_can_record_the_screen_of_the_whole_run(self):
        self.assertIn("AZ_QA_MATRIX_RECORD", self.TEXT)
        self.assertIn('recordVideo --codec=h264 --force "$out/matrix.mp4"', self.TEXT)
        self.assertLess(self.TEXT.index('recordVideo --codec=h264 --force "$out/matrix.mp4"'), self.TEXT.index('--shots "$out/shots"'))
        self.assertIn('kill -INT "$rec"', self.TEXT)

    def test_the_script_is_valid_shell(self):
        import subprocess
        self.assertEqual(subprocess.run(["bash", "-n", str(HERE / "ios_qa.sh")]).returncode, 0)


class TextSizeJobTests(unittest.TestCase):
    TEXT = (HERE / "text_size_job.sh").read_text(encoding="utf-8")

    def test_the_job_builds_the_e2e_variant_and_runs_the_matrix_once_per_size(self):
        self.assertIn("mobile-e2e", self.TEXT)
        self.assertIn('AZ_QA_TEXT_SIZES="$sizes"', self.TEXT)
        self.assertIn('AZ_QA_MATRIX_ONLY="$part"', self.TEXT)
        self.assertIn("1.0 1.3 2.0", self.TEXT)
        self.assertIn("large accessibility-extra-extra-extra-large", self.TEXT)

    def test_the_script_is_valid_shell(self):
        import subprocess
        self.assertEqual(subprocess.run(["bash", "-n", str(HERE / "text_size_job.sh")]).returncode, 0)


class IosTabsJobDevicesTests(unittest.TestCase):
    """ios_tabs_job.sh: both phones by default, one phone for a lean job (AZ_TABS_IOS_DEVICES, device types separated by ;)"""
    TEXT = (HERE / "ios_tabs_job.sh").read_text(encoding="utf-8")

    def test_the_default_is_both_phones_in_the_old_order(self):
        self.assertIn('AZ_TABS_IOS_DEVICES:-iPhone 16 Pro;iPhone SE (3rd generation)', self.TEXT)
        self.assertLess(self.TEXT.index("iPhone 16 Pro;iPhone SE"), self.TEXT.index('for dev in "${device_list[@]}"'))

    def test_the_device_types_are_split_on_semicolons_so_that_names_with_spaces_survive(self):
        self.assertIn("IFS=';' read -r -a device_list", self.TEXT)

    def test_the_script_is_valid_shell(self):
        import subprocess
        self.assertEqual(subprocess.run(["bash", "-n", str(HERE / "ios_tabs_job.sh")]).returncode, 0)

    def test_the_split_gives_the_names_back_whole(self):
        import subprocess
        out = subprocess.run(["bash", "-c", 'devices="iPhone 16 Pro;iPhone SE (3rd generation)"; IFS=";" read -r -a l <<<"$devices"; printf "%s|" "${l[@]}"'],
                             capture_output=True, text=True).stdout
        self.assertEqual(out, "iPhone 16 Pro|iPhone SE (3rd generation)|")


class IosStartupJobTests(unittest.TestCase):
    """ios_startup_job.sh: the plain app's cold starts on the Simulator with the engine's timeline, and the layout_begin lines of every start in one file (E76)"""
    TEXT = (HERE / "ios_startup_job.sh").read_text(encoding="utf-8")

    def test_the_job_builds_the_plain_app_runs_the_startup_session_and_collects_the_passes(self):
        for needle in ("libs_ios mobile ios-sim", 'AZ_QA_STARTS="${AZ_QA_STARTS:-6}"', "ios_qa.sh demo-out/qa-startup", "AzWidgets startup", "layout_begin", "layout-begin.txt"):
            self.assertIn(needle, self.TEXT)
        self.assertNotIn("mobile-e2e", self.TEXT)             # the plain app: no debug server, no QA hooks

    def test_the_script_is_valid_shell(self):
        import subprocess
        self.assertEqual(subprocess.run(["bash", "-n", str(HERE / "ios_startup_job.sh")]).returncode, 0)


class IdbProbeTests(unittest.TestCase):
    """ios_idb_probe.sh: one macOS job that asks whether idb gives the Simulator a REAL touch (a tap and a swipe) on a runner"""
    TEXT = (HERE / "ios_idb_probe.sh").read_text(encoding="utf-8")

    def test_the_job_installs_idb_taps_swipes_and_says_the_verdict(self):
        for needle in ("brew trust facebook/fb", "brew install idb-companion", "fb-idb", "idb ui tap", "idb ui swipe", "IDB WORKS", "verdict.txt"):
            self.assertIn(needle, self.TEXT)

    def test_the_script_is_valid_shell(self):
        import subprocess
        self.assertEqual(subprocess.run(["bash", "-n", str(HERE / "ios_idb_probe.sh")]).returncode, 0)


class QaScenarioFilesTests(unittest.TestCase):
    """scripts/ci/scenarios/*.json: QA's own probe scenarios (run through e2e_job.sh like any scenario file): valid JSON, a list of tests, every step an op"""

    def test_every_probe_file_is_a_list_of_tests_with_named_steps(self):
        import json
        files = sorted((HERE / "scenarios").glob("*.json"))
        self.assertTrue(files)
        for f in files:
            tests = json.loads(f.read_text(encoding="utf-8"))
            self.assertIsInstance(tests, list, f.name)
            for t in tests:
                self.assertTrue(t.get("name"), f.name)
                self.assertTrue(t.get("steps"), f.name)
                for step in t["steps"]:
                    self.assertIn("op", step, f"{f.name}: {step}")

    def test_the_review_probe_reads_the_scroll_offsets_before_and_after_the_click_and_asserts_nothing(self):
        import json
        steps = json.loads((HERE / "scenarios" / "qa_probe_review_click_scroll_offsets.json").read_text(encoding="utf-8"))[0]["steps"]
        ops = [s["op"] for s in steps]
        click = ops.index("click")
        self.assertIn("get_scroll_states", ops[:click])
        self.assertIn("get_scroll_states", ops[click:])
        self.assertFalse([o for o in ops if o.startswith("assert")])


class E2eJobTests(unittest.TestCase):
    """e2e_job.sh: ONE runner job of the e2e session for the scenario files named: the step responses (the debug server's run_e2e_tests answer) are kept"""
    TEXT = (HERE / "e2e_job.sh").read_text(encoding="utf-8")

    def test_the_job_builds_the_e2e_variant_and_hands_the_files_to_the_session(self):
        self.assertIn("mobile-e2e", self.TEXT)
        self.assertEqual(self.TEXT.count('AZ_QA_SCENARIOS="$files"'), 2)       # once per platform
        self.assertIn('android_qa.sh demo-out/qa-e2e "$apk" swiftshader_indirect "$app e2e" e2e', self.TEXT)
        self.assertIn('ios_qa.sh demo-out/qa-e2e "$zip" "$app e2e" e2e', self.TEXT)

    def test_the_extra_knobs_and_the_files_to_keep_are_documented_where_the_job_is_started_from(self):
        self.assertIn("AZ_QA_EXTRA_ENV", self.TEXT)
        self.assertIn("scenario-<file stem>.json", self.TEXT)
        self.assertIn("!demo-out/qa-e2e/**/*.mp4", self.TEXT)

    def test_both_sessions_read_the_scenarios_and_the_session_writes_the_answers(self):
        for name in ("android_qa.sh", "ios_qa.sh"):
            self.assertIn("AZ_QA_SCENARIOS", (HERE / name).read_text(encoding="utf-8"), name)
        e2e = (HERE / "mobile_e2e.py").read_text(encoding="utf-8")
        self.assertIn('f"scenario-{name}.json"', e2e)

    def test_the_script_is_valid_shell(self):
        import subprocess
        self.assertEqual(subprocess.run(["bash", "-n", str(HERE / "e2e_job.sh")]).returncode, 0)


class DocAppsPhoneJobTests(unittest.TestCase):
    TEXT = (HERE / "docapps_phone_job.sh").read_text(encoding="utf-8")

    def test_the_script_is_valid_shell(self):
        import subprocess
        self.assertEqual(subprocess.run(["bash", "-n", str(HERE / "docapps_phone_job.sh")]).returncode, 0)

    def test_the_audit_runs_the_three_apps_on_one_boot_and_the_e2e_runs_their_device_scenarios(self):
        self.assertIn("audit_job.sh android AzWriter AzSheets AzShow", self.TEXT)
        for pair in ("AzWriter writer", "AzSheets sheets", "AzShow show"):
            self.assertIn(pair, self.TEXT)
        self.assertIn("e2e_job.sh", self.TEXT)
        self.assertIn("_device.json", self.TEXT)

    def test_every_device_scenario_exists_and_runs_only_on_the_phone_platforms(self):
        import json
        root = HERE.parent.parent
        for stem in ("writer", "sheets", "show"):
            path = root / ("examples/azul-writer" if stem == "writer" else f"apps/{stem}") / "e2e" / f"{stem}_device.json"
            tests = json.loads(path.read_text(encoding="utf-8"))
            self.assertGreaterEqual(len(tests), 1, path)
            for test in tests:
                self.assertEqual(test["only_on"], ["android", "ios"], test["name"])
                ops = [step["op"] for step in test["steps"]]
                self.assertNotIn("resize", ops, test["name"])
                self.assertNotIn("set_display_preset", ops, test["name"])

    def test_the_scenarios_measure_the_quadrant_of_the_band_and_not_the_one_row_of_the_old_one(self):
        import json
        root = HERE.parent.parent
        for stem, grid in (("writer", "#__azwriter_band_buttons"), ("sheets", "#__azsheets_formula-row_buttons"), ("show", "#__azshow_band_buttons")):
            for name in (f"{stem}_device.json", f"{stem}_quadrant.json"):
                path = root / ("examples/azul-writer" if stem == "writer" else f"apps/{stem}") / "e2e" / name
                text = path.read_text(encoding="utf-8")
                steps = [step for test in json.loads(text) for step in test["steps"]]
                measured = {(step["selector"], step["property"], step["expected"]) for step in steps if step["op"] == "assert_layout"}
                self.assertIn((grid, "width", 96.0), measured, path)
                self.assertIn((grid, "height", 96.0), measured, path)
                self.assertIn((f"{grid} > div:nth-child(4)", "x", 48.0), measured, path)
                self.assertIn((f"{grid} > div:nth-child(4)", "y", 48.0), measured, path)
                self.assertIn((f"{grid} > div:nth-child(1) > .__azul-native-button", "width", 40.0), measured, path)
                # the numbers of the one-row band of 2026-12-07 (192 / 176 / 184 wide, 103 tall) are gone
                for old in (192.0, 176.0, 184.0):
                    self.assertNotIn((grid, "width", old), measured, path)
            self.assertFalse((root / ("examples/azul-writer" if stem == "writer" else f"apps/{stem}") / "e2e" / f"{stem}_long_title.json").exists(), stem)

    def test_the_diet_scenarios_count_the_rail_and_look_for_no_mark_on_a_saved_row(self):
        import json
        root = HERE.parent.parent
        # the buttons of the rail at 915 px: the Home band's quadrant is not offered again
        for stem, quick in (("writer", 4), ("sheets", 5), ("show", 1)):
            path = root / ("examples/azul-writer" if stem == "writer" else f"apps/{stem}") / "e2e" / f"{stem}_diet.json"
            steps = [step for test in json.loads(path.read_text(encoding="utf-8")) for step in test["steps"]]
            counted = [step["expected"] for step in steps if step["op"] == "assert_node_count" and step["selector"].endswith("-quick-button")]
            self.assertEqual(counted[0], quick, path)
            self.assertEqual(counted[-1], quick, "the same again after a shorter window")
            self.assertIn({"op": "assert_not_exists", "selector": ".__azul-native-sidebar-collab"}, steps, path)
            self.assertIn({"op": "assert_response", "not_contains": "\"name\":\"Styles\""}, steps, path)
            device = json.loads((root / ("examples/azul-writer" if stem == "writer" else f"apps/{stem}") / "e2e" / f"{stem}_device.json").read_text(encoding="utf-8"))
            self.assertIn(f"az{stem}_device_diet", [test["name"] for test in device])


if __name__ == "__main__":
    unittest.main(verbosity=2)
