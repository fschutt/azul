#!/usr/bin/env python3
"""Tests of scripts/site_screens.py: the scene data, the scenarios, the run of an app, the packing and the gate.

    python3 scripts/test_site_screens.py        (Python 3.11+ or tomli; the picture tests need Pillow)
"""
import concurrent.futures
import contextlib
import io
import json
import os
import pathlib
import stat
import sys
import tempfile
import textwrap
import threading
import unittest
import unittest.mock

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import site_screens as ss  # noqa: E402

try:
    from PIL import Image, ImageDraw
except ImportError:  # pragma: no cover
    Image = None

SMALL = textwrap.dedent("""
    schema = 1
    [platform.mobile]
    width = 40
    height = 88
    scale = 2
    preset = "pixel8"
    crop_top = 6
    crop_bottom = 4
    quality = 80
    max_bytes = 6000
    [platform.desktop]
    width = 120
    height = 70
    scale = 1
    quality = 80
    max_bytes = 6000
    [budget]
    app_bytes = 14000
    [look]
    theme = "flora"
    mode = "light"
    [[app]]
    package = "AzWriter"
    slug = "docs"
    name = "Azlin Docs"
    [[app.scene]]
    platform = "mobile"
    name = "Document"
    key = "document"
    alt = "A document on a phone."
    [[app.scene]]
    platform = "desktop"
    name = "Document"
    key = "document"
    alt = "A document."
    [[app.scene]]
    platform = "desktop"
    name = "Insert"
    key = "insert-tab"
    alt = "The Insert tab."
    steps = [ { op = "click", text = "INSERT" } ]
    args = ["--screen", "normal"]
""")


def small(text=SMALL):
    with tempfile.TemporaryDirectory() as d:
        path = pathlib.Path(d) / "scenes.toml"
        path.write_text(text, encoding="utf-8")
        return ss.load(path)


def broken(replace, by):
    return SMALL.replace(replace, by)


def picture(w, h, kind="app"):
    """A picture of an app (text-like marks on a flat ground), a blank one, or a noisy one that does not compress."""
    img = Image.new("RGB", (w, h), (244, 241, 233))
    if kind == "blank":
        return img
    draw = ImageDraw.Draw(img)
    if kind == "noise":
        pixels = img.load()
        state = 12345
        for y in range(h):
            for x in range(w):
                state = (state * 1103515245 + 12345) & 0x7FFFFFFF
                pixels[x, y] = (state & 255, (state >> 8) & 255, (state >> 16) & 255)
        return img
    for i in range(0, h - 6, 3):
        draw.rectangle([4, i + 1, 4 + (i * 7) % (w - 10), i + 2], fill=(30 + i * 5 % 160, 40 + i * 3 % 100, 90 + i % 90))
    draw.rectangle([0, 0, w, 3], fill=(20, 40, 110))
    return img


class Data(unittest.TestCase):
    def test_the_data_of_the_repository_is_fit(self):
        m = ss.load()
        self.assertEqual(ss.check_data(m), [])
        for app in m["app"]:
            for p in app.get("platforms", ss.PLATFORMS):
                self.assertTrue([s for s in app["scene"] if s["platform"] == p], "%s has no %s scene" % (app["slug"], p))

    def test_ids_files_and_sizes_are_derived(self):
        m = small()
        scenes = m["app"][0]["scene"]
        self.assertEqual([s["id"] for s in scenes], ["mobile-1", "desktop-1", "desktop-2"])
        self.assertEqual([s["file"] for s in scenes], ["mobile-1.webp", "desktop-1.webp", "desktop-2.webp"])
        # the picture is the window without the bands of the preset
        self.assertEqual((scenes[0]["window_width"], scenes[0]["window_height"]), (40, 88))
        self.assertEqual((scenes[0]["width"], scenes[0]["height"]), (40, 78))
        self.assertEqual((scenes[0]["pixel_width"], scenes[0]["pixel_height"]), (80, 156))
        self.assertEqual((scenes[1]["pixel_width"], scenes[1]["pixel_height"]), (120, 70))

    def test_a_filter_names_apps_platforms_and_scenes(self):
        m = small()
        self.assertIsNone(ss.parse_only(m, ""))
        self.assertEqual(ss.parse_only(m, "docs"), {("docs", "mobile-1"), ("docs", "desktop-1"), ("docs", "desktop-2")})
        self.assertEqual(ss.parse_only(m, "docs/desktop"), {("docs", "desktop-1"), ("docs", "desktop-2")})
        self.assertEqual(ss.parse_only(m, "docs/mobile-1, docs/desktop-2"), {("docs", "mobile-1"), ("docs", "desktop-2")})
        self.assertEqual([s["id"] for _, s in ss.scenes_of(m, ss.parse_only(m, "docs/desktop-2"))], ["desktop-2"])

    def test_a_filter_that_names_nothing_is_refused(self):
        m = small()
        for text, message in (("sheets", "no app has the slug 'sheets'"), ("docs/mobile-9", "'docs/mobile-9' names no scene")):
            with self.assertRaises(ss.DataError) as raised:
                ss.parse_only(m, text)
            self.assertIn(message, str(raised.exception))

    def test_an_option_is_taken_from_the_arguments_or_the_environment(self):
        argv = ["site_screens.py", "run", "--jobs", "3", "a"]
        self.assertEqual(ss.take_option(argv, "--jobs"), "3")
        self.assertEqual(argv, ["site_screens.py", "run", "a"])
        with unittest.mock.patch.dict(os.environ, {"SITE_SCREENS_ONLY": "docs"}):
            self.assertEqual(ss.take_option(argv, "--only", "SITE_SCREENS_ONLY"), "docs")
        self.assertIsNone(ss.take_option(argv, "--only"))

    def assert_refused(self, text, message):
        with self.assertRaises(ss.DataError) as raised:
            small(text)
        self.assertIn(message, str(raised.exception))

    def test_a_desktop_scene_may_take_a_preset_and_crops_of_its_own(self):
        m = small(broken('alt = "The Insert tab."', 'alt = "The Insert tab."\n    preset = "pixel8"\n    crop_top = 6\n    crop_bottom = 4'))
        scene = m["app"][0]["scene"][2]
        self.assertEqual((scene["preset"], scene["crop_top"], scene["crop_bottom"]), ("pixel8", 6, 4))
        self.assertEqual((scene["window_height"], scene["height"], scene["pixel_height"]), (70, 60, 60))
        self.assertEqual(m["app"][0]["scene"][1]["preset"], "off")

    def test_crops_without_a_preset_are_refused(self):
        self.assert_refused(broken('alt = "The Insert tab."', 'alt = "The Insert tab."\n    crop_top = 6'), "crops the bands of a preset, and the scene has none")

    def test_a_scene_preset_must_be_one_the_engine_has(self):
        self.assert_refused(broken('alt = "The Insert tab."', 'alt = "The Insert tab."\n    preset = "pixel9"'), "preset is one of")

    def test_the_environment_of_a_scene_is_a_table_of_strings_that_goes_to_the_run(self):
        self.assert_refused(broken('alt = "The Insert tab."', 'alt = "The Insert tab."\n    env = { A = 1 }'), "env is a table of strings")
        m = small(broken('alt = "A document on a phone."', 'alt = "A document on a phone."\n    env = { AZWRITER_FORM = "phone" }'))
        with tempfile.TemporaryDirectory() as d:
            ss.cmd_scenarios(m, d)
            plan = json.loads((pathlib.Path(d) / "plan.json").read_text())
        self.assertEqual(plan[0]["env"], {"AZWRITER_FORM": "phone"})
        self.assertEqual(plan[1]["env"], {})

    def test_a_scene_without_alt_text_is_refused(self):
        self.assert_refused(broken('alt = "A document."', ""), "needs a alt")

    def test_a_prelude_may_not_take_the_picture(self):
        text = broken('name = "Azlin Docs"', 'name = "Azlin Docs"\nprelude_mobile = [ { op = "take_screenshot" } ]')
        self.assert_refused(text, "the scenario takes the picture")

    def test_a_key_is_needed_lowercase_and_unique_on_its_platform(self):
        self.assert_refused(broken('key = "insert-tab"', 'key = "Chart Pane"'), "needs a key of lowercase words")
        self.assert_refused(broken('key = "insert-tab"\n', ""), "needs a key of lowercase words joined by dashes, not None")
        self.assert_refused(broken('key = "insert-tab"', 'key = "document"'), "the key document is used twice on desktop")

    def test_the_same_key_stands_on_both_platforms(self):
        m = small()
        self.assertEqual([s["key"] for s in m["app"][0]["scene"]], ["document", "document", "insert-tab"])

    def test_strip_is_true_unless_the_scene_says_otherwise(self):
        m = small(broken('name = "Insert"', 'name = "Insert"\nstrip = false'))
        self.assertEqual([s["strip"] for s in m["app"][0]["scene"]], [True, True, False])
        self.assert_refused(broken('name = "Insert"', 'name = "Insert"\nstrip = "no"'), "strip is true or false")

    def test_a_scene_may_not_take_its_own_picture(self):
        self.assert_refused(broken('{ op = "click", text = "INSERT" }', '{ op = "take_screenshot" }'), "the scenario's own")

    def test_an_app_needs_a_scene_on_each_platform_it_shows(self):
        text = broken('[[app.scene]]\nplatform = "mobile"\nname = "Document"\nkey = "document"\nalt = "A document on a phone."\n', "")
        self.assert_refused(text, "has no mobile scene")

    def test_an_app_may_show_the_desktop_only(self):
        text = broken('[[app.scene]]\nplatform = "mobile"\nname = "Document"\nkey = "document"\nalt = "A document on a phone."\n', "")
        m = small(text.replace('slug = "docs"', 'slug = "docs"\nplatforms = ["desktop"]'))
        self.assertEqual({s["platform"] for s in m["app"][0]["scene"]}, {"desktop"})

    def test_a_scene_of_a_platform_the_app_does_not_show_is_refused(self):
        self.assert_refused(broken('slug = "docs"', 'slug = "docs"\nplatforms = ["desktop"]'), "a mobile scene, and the app shows only desktop")

    def test_platforms_is_a_list_of_known_platforms(self):
        self.assert_refused(broken('slug = "docs"', 'slug = "docs"\nplatforms = ["tv"]'), "platforms is a list of mobile and desktop")

    def test_a_data_folder_that_is_not_there_is_refused(self):
        self.assert_refused(broken('args = ["--screen", "normal"]', 'args = ["--screen", "normal"]\ndata = "scripts/site_screens/samples/nothing-here"'), "data names scripts/site_screens/samples/nothing-here, which is not a folder")

    def test_a_slug_is_lowercase_words(self):
        self.assert_refused(broken('slug = "docs"', 'slug = "Docs_1"'), "is not lowercase words")

    def test_a_phone_that_is_taller_than_a_phone_is_refused(self):
        self.assert_refused(broken("height = 88", "height = 200"), "a phone is 1.78 to 2.22")

    def test_the_phone_of_the_repository_has_a_real_proportion(self):
        mobile = ss.load()["platform"]["mobile"]
        window = mobile["height"] / mobile["width"]
        picture = (mobile["height"] - mobile["crop_top"] - mobile["crop_bottom"]) / mobile["width"]
        self.assertTrue(ss.MOBILE_ASPECT[0] <= picture <= window <= ss.MOBILE_ASPECT[1], (picture, window))

    def test_a_preset_the_engine_does_not_know_is_refused(self):
        self.assert_refused(broken('preset = "pixel8"', 'preset = "pixel9"'), "preset is one of")

    def test_the_crop_of_the_phone_is_the_insets_of_its_preset(self):
        """The bands cut from a phone picture are the ones the engine leaves empty: the insets of the preset."""
        source = (ss.ROOT / "core" / "src" / "display_features.rs").read_text(encoding="utf-8")
        status = float(__import__("re").search(r"const ANDROID_STATUS: f32 = ([0-9.]+);", source).group(1))
        navigation = float(__import__("re").search(r"const ANDROID_NAVIGATION: f32 = ([0-9.]+);", source).group(1))
        mobile = ss.load()["platform"]["mobile"]
        self.assertEqual(mobile["preset"], "pixel8")
        # A picture under the bars keeps both bands: the app draws its own strip at the top and its last row at the foot.
        bands = (0, 0) if mobile.get("under_bars") else (status, navigation)
        self.assertEqual((mobile["crop_top"], mobile["crop_bottom"]), bands)

    def test_under_bars_goes_to_the_preset_step_and_only_when_it_is_asked_for(self):
        m = small(broken('preset = "pixel8"\ncrop_top = 6', 'preset = "pixel8"\nunder_bars = true\ncrop_top = 0'))
        app = m["app"][0]
        steps = ss.scenario(m, app, app["scene"][0])[0]["steps"]
        self.assertEqual(steps[0], {"op": "set_display_preset", "preset": "pixel8", "under_bars": True})
        plain = small()
        steps = ss.scenario(plain, plain["app"][0], plain["app"][0]["scene"][0])[0]["steps"]
        self.assertNotIn("under_bars", steps[0])

    def test_under_bars_needs_a_preset_and_a_boolean(self):
        self.assert_refused(broken('[platform.desktop]\nwidth = 120', '[platform.desktop]\nunder_bars = true\nwidth = 120'), "under_bars puts the window under the bars of a preset")
        self.assert_refused(broken('preset = "pixel8"\ncrop_top = 6', 'preset = "pixel8"\nunder_bars = "yes"\ncrop_top = 6'), "under_bars is true or false")

    def test_a_desktop_has_no_bands_to_crop(self):
        self.assert_refused(broken("[platform.desktop]\nwidth = 120", "[platform.desktop]\ncrop_top = 3\nwidth = 120"), "crops the bands of a preset, and it has none")

    def test_more_than_2x_is_refused(self):
        self.assert_refused(broken("scale = 2", "scale = 3"), "at most 2x")

    def test_the_budget_of_an_app_is_a_positive_number(self):
        self.assert_refused(broken('name = "Azlin Docs"', 'name = "Azlin Docs"\napp_bytes = 0'), "app_bytes is a positive whole number")

    def test_an_unknown_key_is_refused(self):
        self.assert_refused(broken('name = "Insert"', 'name = "Insert"\n    colour = "x"'), "unknown key colour")

    def test_an_app_for_phones_only_is_shown_by_its_simulator(self):
        phone = SMALL + """
    [[app]]
    package = "AzCompanion"
    bin = "companion_sim"
    slug = "companion"
    name = "AzCompanion"
    platforms = ["mobile"]
    [[app.scene]]
    platform = "mobile"
    name = "Remote"
    key = "touchpad"
    alt = "The remote."
    own_shot = "b2-remote-buttons"
    args = ["--device", "android-l"]
"""
        m = small(phone)
        self.assertEqual(ss.check_data(m), [])
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()):
            bins, out, shots = (pathlib.Path(d) / n for n in ("bins", "out", "shots"))
            bins.mkdir()
            tool = bins / "companion_sim"
            tool.write_text('#!/bin/sh\necho "$@" "e2e=$AZ_E2E"\n', encoding="utf-8")
            tool.chmod(0o755)
            ss.cmd_scenarios(m, out)
            item = next(i for i in json.loads((out / "plan.json").read_text(encoding="utf-8")) if i["slug"] == "companion")
            said = ss.run_once(item, bins, out, shots)["text"]
        # no window, no data folder and no scenario: the simulator has a list of scenes of its own
        self.assertIn("--device android-l --lang en --scenes b2-remote-buttons --shots ", said)
        self.assertTrue(said.strip().endswith("e2e="), said)
        # without its simulator such an app has no picture
        self.assertEqual(ss.check_data(small(phone.replace('own_shot = "b2-remote-buttons"', ""))), ["AzCompanion is not built for linux, where the pictures are taken"])

    def test_a_scene_of_a_simulator_has_no_steps_and_no_content(self):
        self.assert_refused(broken('name = "Insert"', 'name = "Insert"\n    own_shot = "b2"'), "an own_shot scene is set by the program")
        self.assert_refused(broken('key = "document"', 'key = "document"\n    own_shot = "B 2"'), "own_shot is the name of a scene of the program")

    def test_an_app_that_is_not_in_the_demo_list_is_named(self):
        m = small(broken('package = "AzWriter"', 'package = "AzNothing"'))
        self.assertEqual(ss.check_data(m), ["AzNothing is not in scripts/demo_apps.toml"])


RUNNER = textwrap.dedent("""\
    pub enum DebugEvent {
        /// A click
        Click {
            #[serde(default)]
            x: Option<f32>,
            #[serde(default)]
            y: Option<f32>,
            #[serde(default)]
            selector: Option<String>,
            #[serde(default)]
            text: Option<String>,
        },
        KeyDown {
            key: String,
            #[serde(default)]
            modifiers: Option<Modifiers>,
        },
        WaitFrame,
        TakeScreenshot,
        SetDisplayPreset {
            preset: String,
        },
        Resize {
            width: f32,
            height: f32,
        },
        DpiChanged {
            dpi: u32,
        },
        SetMode {
            mode: String,
        },
        SetTheme {
            theme: String,
        },
        WaitSettled {
            #[serde(default)]
            timeout_ms: Option<u64>,
        },
    }
    fn assertions(op: &str) { match op { "assert_exists" => (), _ => () } }
""")


class Lint(unittest.TestCase):
    def schema(self):
        with tempfile.TemporaryDirectory() as d:
            path = pathlib.Path(d) / "full.rs"
            path.write_text(RUNNER, encoding="utf-8")
            return ss.op_schema(path)

    def test_the_ops_and_their_fields_are_read_from_the_runner(self):
        ops, quoted = self.schema()
        self.assertEqual(ops["click"], {"x": True, "y": True, "selector": True, "text": True})
        self.assertEqual(ops["key_down"], {"key": False, "modifiers": True})
        self.assertEqual(ops["wait_frame"], {})
        self.assertIn("assert_exists", quoted)

    def test_a_good_step_has_no_problem(self):
        schema = self.schema()
        for step in ({"op": "click", "selector": "#a"}, {"op": "click", "x": 1.0, "y": 2.0}, {"op": "key_down", "key": "n"},
                     {"op": "wait_frame"}, {"op": "assert_exists", "selector": "#a"}):
            self.assertEqual(ss.lint_step(step, schema), [], step)

    def test_a_typo_in_an_op_or_a_field_is_named(self):
        schema = self.schema()
        self.assertEqual(ss.lint_step({"op": "clik", "selector": "#a"}, schema), ["the op 'clik' is not one of the runner's"])
        self.assertIn("takes no field 'selecter'", ss.lint_step({"op": "click", "selecter": "#a"}, schema)[0])
        self.assertIn("the op key_down needs the field 'key'", ss.lint_step({"op": "key_down"}, schema))

    def test_a_click_needs_a_target(self):
        self.assertEqual(ss.lint_step({"op": "click"}, self.schema()), ["the op click needs a selector, a text, a node_id or x and y"])
        self.assertEqual(ss.lint_step({"op": "click", "x": 1.0}, self.schema()), ["the op click needs a selector, a text, a node_id or x and y"])

    @unittest.skipUnless(ss.E2E_SOURCE.is_file(), "the runner's source is not in this tree")
    def test_a_wait_may_ask_for_the_wall_clock(self):
        schema = ss.op_schema()
        self.assertEqual(ss.lint_step({"op": "wait", "ms": 1500, "real": True}, schema), [])
        self.assertEqual(len(ss.lint_step({"op": "wait", "ms": 1500, "fast": True}, schema)), 1)

    @unittest.skipUnless(ss.E2E_SOURCE.is_file(), "the runner's source is not in this tree")
    def test_a_step_that_waits_for_its_node_may_name_its_timeout(self):
        schema = ss.op_schema()
        for op in ("click", "double_click", "focus_node", "scroll_into_view", "get_node_layout", "delete_node"):
            self.assertEqual(ss.lint_step({"op": op, "selector": "#a", "timeout_ms": 8000}, schema), [], op)
        # an op that waits for no node takes no timeout
        self.assertEqual(len(ss.lint_step({"op": "key_down", "key": "n", "timeout_ms": 8000}, schema)), 1)
        # the table of the runner is read whole: every op of it takes the field
        text = ss.E2E_SOURCE.read_text(encoding="utf-8")
        table = text[text.index("pub static OPS_WAITING_FOR_TARGET"):]
        table = table[:table.index("];")]
        waiting = [line.split('"')[1] for line in table.split("\n") if line.strip().startswith('("')]
        self.assertGreaterEqual(len(waiting), 10)
        for op in waiting:
            self.assertIn("timeout_ms", schema[0][op], op)

    def test_a_runner_source_without_the_table_of_waiting_ops_is_an_error_not_a_quiet_loss_of_the_field(self):
        with tempfile.TemporaryDirectory() as folder:
            source = pathlib.Path(folder) / "full.rs"
            source.write_text("pub enum DebugEvent {\n    Click {\n        selector: Option<String>,\n    },\n}\n", encoding="utf-8")
            # a source that is not the runner's own: no table, no field, no error
            self.assertIn("click", ss.op_schema(source)[0])
            with unittest.mock.patch.object(ss, "E2E_SOURCE", source):
                with self.assertRaises(ValueError) as caught:
                    ss.op_schema(source)
            self.assertIn("OPS_WAITING_FOR_TARGET", str(caught.exception))

    def test_the_table_of_waiting_ops_is_read_when_its_closing_bracket_is_not_on_a_line_of_its_own(self):
        with tempfile.TemporaryDirectory() as folder:
            source = pathlib.Path(folder) / "full.rs"
            source.write_text(
                "pub enum DebugEvent {\n    Click {\n        selector: Option<String>,\n    },\n}\n"
                'pub static OPS_WAITING_FOR_TARGET: &[(&str, &str, TargetFinder)] = &[("click", "selector", TargetFinder::ClickPosition)];\n',
                encoding="utf-8",
            )
            self.assertIn("timeout_ms", ss.op_schema(source)[0]["click"])

    def test_the_steps_of_a_scene_are_linted_with_their_place(self):
        m = small(broken('{ op = "click", text = "INSERT" }', '{ op = "clik", text = "INSERT" }'))
        errors = ss.lint_steps(m, self.schema())
        self.assertEqual(errors, ["docs desktop-2: step 1: the op 'clik' is not one of the runner's"])

    @unittest.skipUnless(ss.E2E_SOURCE.is_file(), "the runner's source is not in this tree")
    def test_the_ops_of_the_apps_are_known(self):
        ops, quoted = ss.op_schema()
        self.assertIn("azmeet_open_room", quoted)
        self.assertEqual(ss.lint_step({"op": "azmeet_open_room", "room": "design"}, (ops, quoted)), [])
        self.assertEqual(ss.lint_step({"op": "azmeet_open_rooms"}, (ops, quoted)), ["the op 'azmeet_open_rooms' is not one of the runner's"])

    @unittest.skipUnless(ss.E2E_SOURCE.is_file(), "the runner's source is not in this tree")
    def test_the_scenes_of_the_repository_and_the_script_use_ops_the_runner_has(self):
        schema = ss.op_schema()
        self.assertIsNotNone(schema)
        self.assertEqual(ss.lint_steps(ss.load(), schema), [])


class StandInService(unittest.TestCase):
    def test_it_answers_200_to_the_health_check(self):
        import urllib.request
        with ss.stand_in_service() as url:
            self.assertTrue(url.startswith("http://127.0.0.1:"))
            with urllib.request.urlopen(url + "/health", timeout=5) as answer:
                self.assertEqual(answer.status, 200)

    def test_a_new_room_comes_back_with_a_code_and_a_link(self):
        import urllib.request
        with ss.stand_in_service() as url:
            request = urllib.request.Request(url + "/rooms", data=b'{"room": "abc", "kind": "chat", "invite_key": "key1"}', method="POST")
            with urllib.request.urlopen(request, timeout=5) as answer:
                got = json.loads(answer.read())
        self.assertEqual((got["room"], got["code"], got["link"], got["kind"], got["invite_key"]), ("abc", ss.STAND_IN_CODE, "azlin://meet/abc", "chat", "key1"))

    def test_a_room_that_was_given_is_read_again_by_its_id_its_code_and_its_sync(self):
        import urllib.error, urllib.request
        with ss.stand_in_service() as url:
            request = urllib.request.Request(url + "/rooms", data=b'{"room": "abc", "invite_key": "key1"}', method="POST")
            urllib.request.urlopen(request, timeout=5).read()
            by_id = json.loads(urllib.request.urlopen(url + "/rooms/abc?format=json", timeout=5).read())
            by_code = json.loads(urllib.request.urlopen(url + "/rooms/" + ss.STAND_IN_CODE, timeout=5).read())
            sync = json.loads(urllib.request.urlopen(url + "/rooms/abc/sync?for=d&after=0", timeout=5).read())
            with self.assertRaises(urllib.error.HTTPError) as gone:
                urllib.request.urlopen(url + "/rooms/other/sync", timeout=5)
        self.assertEqual((by_id["room"], by_code["room"], sync["room"]["invite_key"]), ("abc", "abc", "key1"))
        self.assertEqual((sync["members_rev"], sync["now"] > 0, "members" in sync, "messages" in sync), (0, True, False, False))
        self.assertEqual(gone.exception.code, 404)
        gone.exception.close()

    def test_a_join_is_answered_as_a_member(self):
        import urllib.request
        with ss.stand_in_service() as url:
            request = urllib.request.Request(url + "/rooms/abc/members/dev1", data=b'{"sig": "s"}', method="PUT")
            self.assertEqual(json.loads(urllib.request.urlopen(request, timeout=5).read()), {"state": "member"})

    def test_the_peers_of_a_room_are_none(self):
        import urllib.request
        with ss.stand_in_service() as url:
            request = urllib.request.Request(url + "/rooms/abc/peers", data=b'{"node_id": "n"}', method="POST")
            with urllib.request.urlopen(request, timeout=5) as answer:
                self.assertEqual(json.loads(answer.read()), {"peers": []})

    def test_it_is_gone_when_the_run_is_over(self):
        import urllib.error, urllib.request
        with ss.stand_in_service() as url:
            pass
        with self.assertRaises(urllib.error.URLError):
            urllib.request.urlopen(url + "/health", timeout=2)

    def test_its_address_takes_the_place_of_the_word_in_the_args(self):
        plan = [{"args": ["--worker", "{service}", "--name", "Alex"]}, {"args": ["--sample"]}]
        out = ss.with_service(plan, "http://127.0.0.1:9")
        self.assertEqual(out[0]["args"], ["--worker", "http://127.0.0.1:9", "--name", "Alex"])
        self.assertEqual(out[1]["args"], ["--sample"])
        self.assertEqual(plan[0]["args"][1], "{service}")
        self.assertEqual(out[0]["env"], {"AZ_E2E_ALLOW_HTTP": "http://127.0.0.1:*"}, "a scripted run answers no other request")
        self.assertEqual(out[1]["env"], {})


class DataFolder(unittest.TestCase):
    def test_without_a_parent_the_data_folder_is_a_temporary_one_and_is_gone_afterwards(self):
        with unittest.mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop(ss.DATA_PARENT_ENV, None)
            with ss.data_folder() as folder:
                self.assertTrue(pathlib.Path(folder).is_dir())
                self.assertIn("Azlin-", folder)
        self.assertFalse(pathlib.Path(folder).exists())

    def test_with_a_parent_the_data_folder_is_azlin_in_it_and_is_empty_each_time(self):
        with tempfile.TemporaryDirectory() as parent, unittest.mock.patch.dict(os.environ, {ss.DATA_PARENT_ENV: parent}):
            with ss.data_folder() as folder:
                self.assertEqual(folder, str(pathlib.Path(parent) / "Azlin"))
                (pathlib.Path(folder) / "left.txt").write_text("x")
            self.assertFalse((pathlib.Path(parent) / "Azlin").exists())
            with ss.data_folder() as again:
                self.assertEqual(list(pathlib.Path(again).iterdir()), [])

    def test_a_scene_in_the_documents_has_its_data_there_and_leaves_a_folder_it_did_not_make(self):
        with tempfile.TemporaryDirectory() as home, unittest.mock.patch.dict(os.environ, {ss.DATA_PARENT_ENV: home + "/parent", "HOME": home}):
            place = pathlib.Path(home) / "Documents" / "Azlin"
            with ss.data_folder(documents=True) as folder:
                self.assertEqual(folder, str(place))
                self.assertTrue(place.is_dir())
            self.assertFalse(place.exists())
            place.mkdir()
            (place / "mine.txt").write_text("x")
            with self.assertRaises(FileExistsError):
                with ss.data_folder(documents=True):
                    pass
            self.assertTrue((place / "mine.txt").is_file())

    def test_a_worker_of_a_pool_has_a_folder_of_its_own(self):
        names = []
        with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
            names.append(pool.submit(ss.data_slot_name).result())
        names.append(ss.data_slot_name())
        self.assertEqual(names, ["Azlin", "Azlin"])
        seen = set()
        with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
            barrier = threading.Barrier(3)

            def name():
                barrier.wait(timeout=10)
                return ss.data_slot_name()

            for future in [pool.submit(name) for _ in range(3)]:
                seen.add(future.result())
        self.assertEqual(seen, {"Azlin", "Azlin2", "Azlin3"})


class DataWord(unittest.TestCase):
    def test_the_data_folder_takes_the_place_of_the_word_in_the_args(self):
        self.assertEqual(ss.with_data(["--home", "{data}/drive-home", "--open", "Home"], "/tmp/Azlin-x"), ["--home", "/tmp/Azlin-x/drive-home", "--open", "Home"])

    def test_args_without_the_word_stay_as_they_are(self):
        self.assertEqual(ss.with_data(["--sample"], "/tmp/Azlin-x"), ["--sample"])

    def test_every_azdrive_scene_has_an_empty_drives_file_of_its_own(self):
        m = ss.load()
        drive = next(app for app in m["app"] if app["slug"] == "drive")
        scenes = drive["scene"] + drive["hero_scene"]
        self.assertEqual(len(scenes), 6)
        for scene in scenes:
            args = scene.get("args", [])
            self.assertEqual(args.count("--drives"), 1, scene["id"])
            path = args[args.index("--drives") + 1]
            self.assertEqual(path, "{data}/drives.json", scene["id"])
            self.assertEqual(ss.with_data([path], "/tmp/Azlin-x"), ["/tmp/Azlin-x/drives.json"])


class Dump(unittest.TestCase):
    def ops(self, dump):
        m = small()
        app = m["app"][0]
        scene = [c for c in app["scene"] if c.get("steps")][0]
        return [(s["op"], s.get("text")) for s in ss.scenario(m, app, scene, dump)[0]["steps"]]

    def test_without_a_dump_the_scenario_only_takes_the_picture(self):
        ops = [op for op, _ in self.ops(None)]
        self.assertEqual(ops[-1], "take_screenshot")
        self.assertNotIn("get_accessibility_tree", ops)

    def test_a_dump_of_the_end_prints_the_window_before_the_picture(self):
        ops = [op for op, _ in self.ops("end")]
        self.assertEqual(ops[-5:], ["get_html_string", "print_response", "get_accessibility_tree", "print_response", "take_screenshot"])
        self.assertEqual(ops.count("get_accessibility_tree"), 1)

    def test_a_dump_of_the_steps_names_each_step_and_prints_the_tree_after_it(self):
        ops = self.ops("steps")
        marks = [text for op, text in ops if op == "print"]
        self.assertTrue(marks and marks[0].startswith("AFTER STEP 1: "))
        self.assertEqual([op for op, _ in ops].count("get_accessibility_tree"), len(marks) + 1)

    def test_the_files_of_an_open_step_are_named_from_the_root_of_the_repository(self):
        m = small(broken('steps = [ { op = "click", text = "INSERT" } ]', 'steps = [ { op = "simulate_open", files = ["scripts/site_screens/samples/docs.md"] } ]'))
        app = m["app"][0]
        steps = ss.scenario(m, app, app["scene"][2])[0]["steps"]
        files = [s["files"] for s in steps if s["op"] == "simulate_open"]
        self.assertEqual(files, [[str(ss.ROOT / "scripts/site_screens/samples/docs.md")]])

    def test_an_asking_op_is_followed_by_the_step_that_prints_its_answer(self):
        m = small(broken('steps = [ { op = "click", text = "INSERT" } ]', 'steps = [ { op = "list_popups" }, { op = "print_response" } ]'))
        app = m["app"][0]
        ops = [s["op"] for s in ss.scenario(m, app, app["scene"][2], "steps")[0]["steps"]]
        at = ops.index("list_popups")
        self.assertEqual(ops[at + 1], "print_response")

    def test_a_dump_that_is_not_known_is_refused(self):
        with self.assertRaises(SystemExit):
            ss.main(["site_screens.py", "list", "--dump", "all"])

    def test_the_ops_of_a_dump_are_ops_of_the_runner(self):
        schema = ss.op_schema()
        if schema is None:
            self.skipTest("the runner's source is not in this tree")
        m = small()
        for step in self.ops_full(m):
            self.assertEqual(ss.lint_step(step, schema), [], step)

    def ops_full(self, m):
        app = m["app"][0]
        return [s for scene in app["scene"] for s in ss.scenario(m, app, scene, "steps")[0]["steps"]]


class Explore(unittest.TestCase):
    def explore(self, packages):
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()):
            m = small()
            code = ss.cmd_explore(m, d, packages)
            plan = json.loads((pathlib.Path(d) / "plan.json").read_text()) if code == 0 else None
            files = {p["scenario"]: json.loads((pathlib.Path(d) / p["scenario"]).read_text()) for p in plan or []}
        return code, plan, files

    def test_an_app_with_a_phone_build_gets_a_scenario_for_each_platform(self):
        code, plan, files = self.explore(["AzMail"])
        self.assertEqual(code, 0)
        self.assertEqual([(p["slug"], p["scene"]) for p in plan], [("mail", "mobile"), ("mail", "desktop")])
        ops = [s["op"] for s in files["mail/mobile.json"][0]["steps"]]
        self.assertEqual(ops[-5:], ["get_html_string", "print_response", "get_accessibility_tree", "print_response", "take_screenshot"])
        self.assertEqual(plan[0]["args"][:3], ["--sample", "--size", "40x88"])

    def test_an_app_without_a_phone_build_gets_a_desktop_scenario_only(self):
        code, plan, _ = self.explore(["AzTerm"])
        self.assertEqual(code, 0)
        self.assertEqual([(p["slug"], p["scene"]) for p in plan], [("term", "desktop")])

    def test_an_app_that_is_not_built_for_linux_or_not_listed_is_named(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()), tempfile.TemporaryDirectory() as d:
            self.assertEqual(ss.cmd_explore(small(), d, ["AzNothing", "AzSelfTest"]), 1)
        self.assertIn("AzNothing is not in scripts/demo_apps.toml", err.getvalue())
        self.assertIn("AzSelfTest is not built for linux", err.getvalue())

    def test_an_app_with_a_command_line_of_its_own_gets_its_switches(self):
        _, plan, _ = self.explore(["AzCalendar", "AzTasks", "AzMail"])
        by_slug = {p["slug"]: p for p in plan if p["scene"] == "desktop"}
        # AzCalendar takes no --size (the scenario's resize steps give the window) and keeps its data in --data
        self.assertEqual(by_slug["calendar"]["args"], ["--sample", "--theme", "flora", "--mode", "light"])
        self.assertEqual(by_slug["calendar"]["data_switch"], "--data")
        self.assertEqual(by_slug["tasks"]["args"][:3], ["--sample", "--size", "120x70"])
        self.assertEqual(by_slug["tasks"]["data_switch"], "--data")
        self.assertEqual(by_slug["mail"]["data_switch"], "--data-dir")

    @unittest.skipUnless((ss.ROOT / "examples").is_dir(), "the apps' sources are not in this tree")
    def test_the_command_line_table_agrees_with_the_args_of_the_apps(self):
        listed = ss.demo_apps()
        for package, cli in ss.APP_CLI.items():
            source = (ss.ROOT / listed[package]["dir"] / "src" / "args.rs").read_text(encoding="utf-8")
            self.assertIn('"%s"' % cli["data"], source, package)
            for switch in cli["without"]:
                self.assertNotIn('"%s"' % switch, source, package)
            for switch in ("--size", "--theme", "--mode", "--sample"):
                if switch not in cli["without"]:
                    self.assertIn('"%s"' % switch, source, "%s takes %s" % (package, switch))

    def test_the_exploring_steps_are_ops_of_the_runner(self):
        schema = ss.op_schema()
        if schema is None:
            self.skipTest("the runner's source is not in this tree")
        _, _, files = self.explore(["AzMail"])
        for scenario in files.values():
            for step in scenario[0]["steps"]:
                self.assertEqual(ss.lint_step(step, schema), [], step)


class Scenarios(unittest.TestCase):
    def test_a_scenario_sets_the_window_up_and_ends_with_one_picture(self):
        m = small()
        app = m["app"][0]
        steps = ss.scenario(m, app, app["scene"][0])[0]["steps"]
        self.assertEqual(steps[0], {"op": "set_display_preset", "preset": "pixel8"})
        self.assertEqual(steps[1], {"op": "resize", "width": 40, "height": 88})
        self.assertEqual(steps[2], {"op": "dpi_changed", "dpi": 192})
        self.assertEqual(steps[-1], {"op": "take_screenshot"})
        self.assertEqual([s["op"] for s in steps].count("take_screenshot"), 1)
        # settled before the picture
        self.assertEqual(steps[-2]["op"], "wait_settled")

    def test_an_app_state_scene_sets_the_refany_state_then_only_takes_a_picture(self):
        text = SMALL.replace(
            'alt = "A document on a phone."',
            'alt = "A document on a phone."\napp_state = { place = "home", entries = [{ name = "fake.txt" }] }',
        )
        m = small(text)
        app = m["app"][0]
        scenario = ss.scenario(m, app, app["scene"][0])[0]
        self.assertEqual(scenario["setup"], {
            "window_width": 40,
            "window_height": 88,
            "dpi": 192,
            "app_state": {"place": "home", "entries": [{"name": "fake.txt"}]},
        })
        # a phone scene sets the preset (the window's environment) over the state, then settles; a moment for what the state asks for in the background, and the picture
        self.assertEqual(scenario["steps"], [
            {"op": "set_display_preset", "preset": "pixel8"},
            {"op": "wait_frame"},
            {"op": "wait_frame"},
            {"op": "wait_settled", "timeout_ms": 3000},
            {"op": "wait", "ms": 1500, "real": True},
            {"op": "take_screenshot"},
        ])

    def test_an_app_state_scene_of_a_desktop_has_no_preset_to_set(self):
        text = SMALL.replace('alt = "A document."', 'alt = "A document."\napp_state = { place = "home" }')
        m = small(text)
        app = m["app"][0]
        scenario = ss.scenario(m, app, app["scene"][1])[0]
        self.assertEqual(scenario["setup"]["app_state"], {"place": "home"})
        self.assertEqual([s["op"] for s in scenario["steps"]], ["wait", "take_screenshot"])

    def test_an_app_state_scene_can_name_a_json_file_of_the_repository(self):
        text = SMALL.replace(
            'alt = "A document."',
            'alt = "A document."\napp_state_file = "scripts/site_screens/states/drive-connect.json"',
        )
        m = small(text)
        scene = m["app"][0]["scene"][1]
        expected = json.loads((ss.ROOT / "scripts/site_screens/states/drive-connect.json").read_text(encoding="utf-8"))
        self.assertEqual(scene["app_state"], expected)
        self.assertEqual(ss.scenario(m, m["app"][0], scene)[0]["setup"]["app_state"], expected)

    def test_an_app_state_file_that_is_missing_or_not_an_object_or_given_twice_is_refused(self):
        for line, words in (
            ('app_state_file = "scripts/site_screens/states/no-such-file.json"', "which is not a file of the repository"),
            ('app_state_file = "scripts/site_screens/samples/contacts.csv"', "is not JSON"),
            ('app_state_file = "scripts/site_screens/states/drive-connect.json"\napp_state = { place = "home" }', "one or the other"),
        ):
            text = SMALL.replace('alt = "A document."', 'alt = "A document."\n' + line)
            with self.assertRaises(ss.DataError) as raised:
                small(text)
            self.assertIn(words, str(raised.exception), line)

    def test_every_scene_of_azdrive_is_a_state_of_the_app_and_fits_its_window(self):
        m = ss.load()
        drive = next(app for app in m["app"] if app["slug"] == "drive")
        scenes = drive["scene"] + drive["hero_scene"]
        self.assertEqual(len(scenes), 6)
        for scene in scenes:
            state = scene["app_state"]
            self.assertEqual((state["kind"], state["version"]), ("azdrive", 1), scene["id"])
            self.assertNotIn("steps", scene, scene["id"])
            spec = m["platform"][scene["platform"]]
            window = state["state"]["window"]
            self.assertEqual((window["width"], window["height"]), (spec["width"], spec["height"]), scene["id"])
            self.assertEqual(state["state"]["form"], "phone" if scene["platform"] == "mobile" else "desktop", scene["id"])
            self.assertEqual(scene["args"].count("--cache-dir"), 1, scene["id"])
            self.assertEqual(scene["args"][scene["args"].index("--cache-dir") + 1], "{data}/cache", scene["id"])
            made = ss.scenario(m, drive, scene)[0]
            self.assertEqual(made["setup"]["app_state"], state, scene["id"])
            self.assertEqual(made["steps"][-1], {"op": "take_screenshot"}, scene["id"])

    def test_an_app_state_scene_cannot_hide_extra_steps_or_an_open_action(self):
        text = SMALL.replace(
            'alt = "A document on a phone."',
            'alt = "A document on a phone."\napp_state = { place = "home" }\nsteps = [ { op = "wait", ms = 1 } ]',
        )
        with self.assertRaises(ss.DataError) as raised:
            small(text)
        self.assertIn("it has no other steps", str(raised.exception))

    def test_a_desktop_scene_is_at_1x_and_its_steps_settle(self):
        m = small()
        app = m["app"][0]
        steps = ss.scenario(m, app, app["scene"][2])[0]["steps"]
        self.assertEqual(steps[0], {"op": "set_display_preset", "preset": "off"})
        self.assertEqual(steps[2], {"op": "dpi_changed", "dpi": 96})
        at = [s["op"] for s in steps].index("click")
        self.assertEqual([s["op"] for s in steps[at + 1:at + 4]], ["wait_frame", "wait_frame", "wait_settled"])

    def test_the_prelude_of_a_platform_comes_before_the_steps_of_the_scene(self):
        text = broken('name = "Azlin Docs"', 'name = "Azlin Docs"\nprelude_desktop = [ { op = "click", selector = ".quiet" } ]')
        m = small(text)
        app = m["app"][0]
        ops = lambda scene: [(s["op"], s.get("selector") or s.get("text")) for s in ss.scenario(m, app, scene)[0]["steps"] if s["op"] == "click"]
        self.assertEqual(ops(app["scene"][2]), [("click", ".quiet"), ("click", "INSERT")])
        self.assertEqual(ops(app["scene"][0]), [])

    def test_the_command_line_names_the_window_and_the_look(self):
        m = small()
        app = m["app"][0]
        self.assertEqual(ss.app_args(m, app, app["scene"][0]), ["--sample", "--size", "40x88", "--theme", "flora", "--mode", "light"])
        self.assertEqual(ss.app_args(m, app, app["scene"][2])[-2:], ["--screen", "normal"])

    def test_only_the_named_scenes_get_a_scenario(self):
        m = small()
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()):
            ss.cmd_scenarios(m, d, ss.parse_only(m, "docs/desktop-2"))
            plan = json.loads((pathlib.Path(d) / "plan.json").read_text())
            self.assertEqual([p["scene"] for p in plan], ["desktop-2"])
            self.assertEqual(sorted(p.name for p in (pathlib.Path(d) / "docs").iterdir()), ["desktop-2.json"])

    def test_the_scenario_files_and_the_plan_are_written(self):
        m = small()
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()):
            ss.cmd_scenarios(m, d)
            plan = json.loads((pathlib.Path(d) / "plan.json").read_text())
            self.assertEqual([p["scene"] for p in plan], ["mobile-1", "desktop-1", "desktop-2"])
            for item in plan:
                scenario = json.loads((pathlib.Path(d) / item["scenario"]).read_text())
                self.assertEqual(scenario[0]["name"], "site_docs_" + item["scene"])


@unittest.skipIf(Image is None, "Pillow is not installed")
class Pictures(unittest.TestCase):
    def setUp(self):
        self.m = small()
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.shots = pathlib.Path(self.tmp.name) / "shots"
        self.out = pathlib.Path(self.tmp.name) / "out"

    def put(self, scene_id, img, name="shot-000.png"):
        folder = self.shots / "docs" / scene_id
        folder.mkdir(parents=True, exist_ok=True)
        img.save(folder / name)

    def put_all(self):
        self.put("mobile-1", picture(80, 176))
        self.put("desktop-1", picture(120, 70))
        self.put("desktop-2", picture(120, 70))

    def pack(self):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = ss.cmd_pack(self.m, self.shots, self.out)
        return code, out.getvalue(), err.getvalue()

    def check(self):
        err = io.StringIO()
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(err):
            code = ss.cmd_check(self.m, self.out)
        return code, err.getvalue()

    def test_good_pictures_are_packed_and_pass_the_gate(self):
        self.put_all()
        code, out, err = self.pack()
        self.assertEqual(code, 0, err)
        manifest = json.loads((self.out / "docs" / "screens.json").read_text())
        self.assertEqual([s["id"] for s in manifest["screens"]], ["mobile-1", "desktop-1", "desktop-2"])
        self.assertEqual((manifest["screens"][0]["pixel_width"], manifest["screens"][0]["pixel_height"]), (80, 156))
        for s in manifest["screens"]:
            self.assertEqual(s["bytes"], (self.out / "docs" / s["file"]).stat().st_size)
            with Image.open(self.out / "docs" / s["file"]) as img:
                self.assertEqual((img.format, img.size), ("WEBP", (s["pixel_width"], s["pixel_height"])))
        self.assertIn("bytes  all apps", out)
        self.assertEqual(self.check()[0], 0)

    def test_a_picture_of_the_wrong_size_names_its_scene(self):
        self.put_all()
        self.put("mobile-1", picture(40, 88), "shot-000.png")
        code, _, err = self.pack()
        self.assertEqual(code, 1)
        self.assertIn("docs mobile-1 (Document): the picture is 40x88 pixels, the window of the scene is 80x176", err)

    def test_a_blank_picture_names_its_scene(self):
        self.put_all()
        self.put("desktop-2", picture(120, 70, "blank"))
        code, _, err = self.pack()
        self.assertEqual(code, 1)
        self.assertIn("docs desktop-2 (Insert): the picture is blank", err)

    def test_a_picture_that_is_almost_one_color_is_blank(self):
        img = picture(120, 70, "blank")
        img.putpixel((3, 3), (0, 0, 0))
        self.put_all()
        self.put("desktop-1", img)
        code, _, err = self.pack()
        self.assertEqual(code, 1)
        self.assertIn("docs desktop-1 (Document): the picture is blank", err)

    def test_a_missing_picture_and_a_second_picture_name_their_scene(self):
        self.put("mobile-1", picture(80, 176))
        self.put("desktop-1", picture(120, 70))
        self.put("desktop-1", picture(120, 70), "shot-001.png")
        code, _, err = self.pack()
        self.assertEqual(code, 1)
        self.assertIn("docs desktop-1 (Document): 2 pictures in the run, one expected", err)
        self.assertIn("docs desktop-2 (Insert): 0 pictures in the run, one expected", err)

    def test_a_picture_over_its_byte_budget_fails(self):
        self.put_all()
        self.put("desktop-1", picture(120, 70, "noise"))
        self.m["platform"]["desktop"]["max_bytes"] = 2000
        code, _, err = self.pack()
        self.assertEqual(code, 1)
        self.assertIn("docs desktop-1 (Document):", err)
        self.assertIn("the budget of a desktop picture is 2000", err)

    def test_the_budget_of_an_app_fails_the_gate(self):
        self.put_all()
        self.assertEqual(self.pack()[0], 0)
        self.m["budget"]["app_bytes"] = 100
        code, err = self.check()
        self.assertEqual(code, 1)
        self.assertIn("docs: ", err)
        self.assertIn("the budget of this app is 100", err)

    def test_a_packed_folder_keeps_the_other_pictures_and_gets_its_manifest_when_complete(self):
        self.put_all()
        only = ss.parse_only(self.m, "docs/desktop")
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(ss.cmd_pack(self.m, self.shots, self.out, only), 0)
        self.assertTrue((self.out / "docs" / "desktop-1.webp").is_file())
        self.assertFalse((self.out / "docs" / "mobile-1.webp").exists())
        self.assertFalse((self.out / "docs" / "screens.json").exists(), "no manifest while a picture is missing")
        only = ss.parse_only(self.m, "docs/mobile-1")
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(ss.cmd_pack(self.m, self.shots, self.out, only), 0)
        manifest = json.loads((self.out / "docs" / "screens.json").read_text())
        self.assertEqual([e["id"] for e in manifest["screens"]], ["mobile-1", "desktop-1", "desktop-2"])
        self.assertEqual(self.check()[0], 0)

    def test_a_partial_check_holds_only_the_named_scenes(self):
        self.put_all()
        self.assertEqual(self.pack()[0], 0)
        (self.out / "docs" / "desktop-2.webp").write_bytes(b"not a picture")
        err = io.StringIO()
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(err):
            self.assertEqual(ss.cmd_check(self.m, self.out, ss.parse_only(self.m, "docs/mobile")), 0)
            self.assertEqual(ss.cmd_check(self.m, self.out, ss.parse_only(self.m, "docs/desktop-2")), 1)
        self.assertIn("docs desktop-2 (Insert)", err.getvalue())

    def test_the_manifest_carries_the_key_and_the_strip_flag(self):
        self.m = small(broken('name = "Insert"', 'name = "Insert"\nstrip = false'))
        self.put_all()
        self.assertEqual(self.pack()[0], 0)
        screens = json.loads((self.out / "docs" / "screens.json").read_text())["screens"]
        self.assertEqual([e["strip"] for e in screens], [True, True, False])
        self.assertEqual([e["key"] for e in screens], ["document", "document", "insert-tab"])
        screens[2]["key"] = "other"
        screens[0]["key"] = "extra"
        (self.out / "docs" / "screens.json").write_text(json.dumps({**json.loads((self.out / "docs" / "screens.json").read_text()), "screens": screens}))
        code, err = self.check()
        self.assertEqual(code, 1)
        self.assertIn("docs desktop-2 (Insert): screens.json says key = 'other', the data says 'insert-tab'", err)
        self.assertIn("docs mobile-1 (Document): screens.json says key = 'extra', the data says 'document'", err)

    def test_the_gate_names_what_the_manifest_gets_wrong(self):
        self.put_all()
        self.assertEqual(self.pack()[0], 0)
        path = self.out / "docs" / "screens.json"
        manifest = json.loads(path.read_text())
        manifest["screens"][1]["bytes"] += 1
        manifest["screens"][2]["alt"] = "Something else."
        path.write_text(json.dumps(manifest))
        code, err = self.check()
        self.assertEqual(code, 1)
        self.assertIn("docs desktop-1 (Document): screens.json says", err)
        self.assertIn("docs desktop-2 (Insert): screens.json says alt = 'Something else.'", err)

    def test_an_app_may_have_a_budget_of_its_own(self):
        self.put_all()
        self.assertEqual(self.pack()[0], 0)
        self.m["budget"]["app_bytes"] = 100
        self.assertEqual(self.check()[0], 1)
        self.m["app"][0]["app_bytes"] = 100000
        self.assertEqual(self.check()[0], 0)

    def test_the_gate_names_a_file_no_scene_owns_and_a_folder_no_app_owns(self):
        self.put_all()
        self.assertEqual(self.pack()[0], 0)
        (self.out / "docs" / "old-1.webp").write_bytes(b"x")
        (self.out / "stray").mkdir()
        code, err = self.check()
        self.assertEqual(code, 1)
        self.assertIn("docs/old-1.webp is in the tree but in no scene", err)
        self.assertIn("stray/ is in the tree but in no [[app]]", err)

    def test_a_missing_file_fails_the_gate(self):
        self.put_all()
        self.assertEqual(self.pack()[0], 0)
        (self.out / "docs" / "mobile-1.webp").unlink()
        code, err = self.check()
        self.assertEqual(code, 1)
        self.assertIn("docs mobile-1 (Document): no picture", err)

    def test_the_bands_of_the_preset_are_cut_from_the_picture(self):
        window = picture(80, 176)
        draw = ImageDraw.Draw(window)
        draw.rectangle([0, 0, 79, 11], fill=(255, 0, 0))       # the status bar band: 6 points at 2x
        draw.rectangle([0, 168, 79, 175], fill=(0, 0, 255))    # the gesture bar band: 4 points at 2x
        scene = self.m["app"][0]["scene"][0]
        cropped = ss.crop_bands(window, scene)
        self.assertEqual(cropped.size, (80, 156))
        self.assertNotIn((255, 0, 0), [cropped.getpixel((x, 0)) for x in range(80)])
        self.assertNotIn((0, 0, 255), [cropped.getpixel((x, 155)) for x in range(80)])
        self.assertIsNone(ss.crop_bands(picture(80, 156), scene))

    def test_the_contact_sheet_has_every_picture_of_an_app_in_a_row(self):
        self.put_all()
        self.assertEqual(self.pack()[0], 0)
        with contextlib.redirect_stdout(io.StringIO()):
            ss.cmd_contact(self.m, self.out, self.tmp.name + "/contact")
        with Image.open(self.tmp.name + "/contact/docs.png") as sheet:
            # three tiles of 900 points height: 40 x 80 phone, two 120 x 70 desktop pictures; 24 px gaps all round
            self.assertEqual(sheet.height, 900 + 48)
            self.assertGreater(sheet.width, 24 * 4)

    def test_a_transparent_render_is_flattened_to_white(self):
        img = Image.new("RGBA", (120, 70), (0, 0, 0, 0))
        flat = ss.flat_rgb(img)
        self.assertEqual((flat.mode, flat.getpixel((5, 5))), ("RGB", (255, 255, 255)))


@unittest.skipIf(Image is None, "Pillow is not installed")
class Runs(unittest.TestCase):
    """The run of an app, with a stand-in for the app: a script that writes the picture of its scene."""

    APP = textwrap.dedent("""\
        #!{python}
        import json, os, sys
        from PIL import Image, ImageDraw
        scenario = json.load(open(os.environ["AZ_E2E"]))
        assert os.environ["AZ_BACKEND"] == "headless"
        if "--fail" in sys.argv:
            print("the verdict of the failing step"); sys.exit(3)
        assert sys.argv[1] == "--data-dir", sys.argv
        size = sys.argv[sys.argv.index("--size") + 1].split("x")
        scale = [s for s in scenario[0]["steps"] if s["op"] == "dpi_changed"][0]["dpi"] // 96
        w, h = int(size[0]) * scale, int(size[1]) * scale
        img = Image.new("RGB", (w, h), (240, 240, 230))
        d = ImageDraw.Draw(img)
        for i in range(0, h - 6, 3):
            d.rectangle([3, i, 3 + (i * 5) % (w - 8), i + 1], fill=(30 + i * 5 % 160, 40 + i * 3 % 100, 90 + i % 90))
        img.save(os.path.join(os.environ["AZ_E2E_SHOT_DIR"], "shot-000.png"))
    """)

    def setUp(self):
        self.m = small()
        self.tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(lambda: __import__("shutil").rmtree(self.tmp, ignore_errors=True))
        self.bins = self.tmp / "bin"
        self.bins.mkdir()
        self.out = self.tmp / "scenarios"
        self.shots = self.tmp / "shots"
        with contextlib.redirect_stdout(io.StringIO()):
            ss.cmd_scenarios(self.m, self.out)

    def app(self, extra=""):
        path = self.bins / "AzWriter"
        path.write_text(self.APP.format(python=sys.executable) + extra, encoding="utf-8")
        path.chmod(path.stat().st_mode | stat.S_IXUSR)

    def run_all(self):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = ss.cmd_run(self.m, self.bins, self.out, self.shots)
        return code, out.getvalue(), err.getvalue()

    def test_every_scene_is_run_in_its_app_and_leaves_one_picture(self):
        self.app()
        code, out, err = self.run_all()
        self.assertEqual(code, 0, out + err)
        self.assertIn("scene docs mobile-1: exit 0, 1 picture(s)", out)
        for scene in ("mobile-1", "desktop-1", "desktop-2"):
            self.assertEqual(len(list((self.shots / "docs" / scene).glob("*.png"))), 1)
        # the pictures have the declared size, so they pack
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(ss.cmd_pack(self.m, self.shots, self.tmp / "packed"), 0)

    def test_scenes_run_at_the_same_time_and_report_in_the_order_of_the_plan(self):
        self.app()
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = ss.cmd_run(self.m, self.bins, self.out, self.shots, jobs=3)
        self.assertEqual(code, 0, out.getvalue() + err.getvalue())
        self.assertIn("3 scene(s)", out.getvalue())
        self.assertIn("with 3 job(s)", out.getvalue())
        for scene in ("mobile-1", "desktop-1", "desktop-2"):
            self.assertEqual(len(list((self.shots / "docs" / scene).glob("*.png"))), 1)

    def test_a_failing_scene_of_a_parallel_run_is_named(self):
        self.m["app"][0]["scene"][1]["args"] = ["--fail"]
        with contextlib.redirect_stdout(io.StringIO()):
            ss.cmd_scenarios(self.m, self.out)
        self.app()
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = ss.cmd_run(self.m, self.bins, self.out, self.shots, jobs=3)
        self.assertEqual(code, 1)
        self.assertEqual(err.getvalue().count("FAIL docs"), 1)
        self.assertIn("FAIL docs desktop-1: exit 3, 0 picture(s)", err.getvalue())

    def test_a_failing_scene_is_named_and_the_others_still_run(self):
        self.m["app"][0]["scene"][0]["args"] = ["--fail"]
        with contextlib.redirect_stdout(io.StringIO()):
            ss.cmd_scenarios(self.m, self.out)
        self.app()
        code, out, err = self.run_all()
        self.assertEqual(code, 1)
        self.assertIn("FAIL docs mobile-1: exit 3, 0 picture(s)", err)
        self.assertIn("the verdict of the failing step", out)
        self.assertIn("scene docs desktop-2: exit 0, 1 picture(s)", out)

    def test_a_scene_that_fails_once_fails_the_job_and_its_log_stays(self):
        # the stand-in fails its first run of the scene (a marker file outside the data folder) and would pass a second run:
        # there is no second run, the scene is red and the log of the one run is kept
        marker = self.tmp / "first-run-done"
        path = self.bins / "AzWriter"
        flaky = self.APP.format(python=sys.executable).replace(
            'if "--fail" in sys.argv:',
            'if "--once" in sys.argv and not os.path.exists(%r):\n    open(%r, "w").close(); print("no node yet"); sys.exit(3)\nif "--fail" in sys.argv:' % (str(marker), str(marker)), 1)
        path.write_text(flaky, encoding="utf-8")
        path.chmod(path.stat().st_mode | stat.S_IXUSR)
        self.m["app"][0]["scene"][1]["args"] = ["--once"]
        with contextlib.redirect_stdout(io.StringIO()):
            ss.cmd_scenarios(self.m, self.out)
        code, out, err = self.run_all()
        self.assertEqual(code, 1, out + err)
        self.assertIn("FAIL docs desktop-1: exit 3, 0 picture(s)", err)
        self.assertNotIn("retried", out)
        self.assertEqual(len(list((self.shots / "docs" / "desktop-1").glob("*.png"))), 0)
        log = (self.shots / "docs" / "desktop-1.log").read_text(encoding="utf-8")
        self.assertIn("no node yet", log)
        self.assertNotIn("second run", log)
        # the marker is there: the scene was started once and only once
        self.assertTrue(marker.exists())
        # a scene that passes is not marked
        self.assertIn("scene docs mobile-1: exit 0, 1 picture(s)", out)

    def test_a_scene_that_fails_fails_the_job(self):
        self.m["app"][0]["scene"][0]["args"] = ["--fail"]
        with contextlib.redirect_stdout(io.StringIO()):
            ss.cmd_scenarios(self.m, self.out)
        self.app()
        code, out, err = self.run_all()
        self.assertEqual(code, 1)
        self.assertNotIn("---- first run", out)
        self.assertIn("FAIL docs mobile-1: exit 3, 0 picture(s)", err)

    def test_a_scene_starts_from_the_files_of_its_data_folder(self):
        # the stand-in app writes its picture only when the file of the scene is in the data folder it was given
        path = self.bins / "AzWriter"
        path.write_text(self.APP.format(python=sys.executable).replace(
            'size = sys.argv', 'assert os.path.isfile(os.path.join(sys.argv[2], "meet", "rooms.json")), sys.argv\nsize = sys.argv', 1), encoding="utf-8")
        path.chmod(path.stat().st_mode | stat.S_IXUSR)
        sample = self.tmp / "sample-data"
        (sample / "meet").mkdir(parents=True)
        (sample / "meet" / "rooms.json").write_text("{}", encoding="utf-8")
        self.m["app"][0]["scene"][1]["data"] = str(sample)
        with contextlib.redirect_stdout(io.StringIO()):
            ss.cmd_scenarios(self.m, self.out)
        code, out, err = self.run_all()
        # the other scenes have no data folder and the stand-in refuses them
        self.assertEqual(code, 1)
        self.assertIn("scene docs desktop-1: exit 0, 1 picture(s)", out)
        self.assertIn("FAIL docs mobile-1: exit 1", err)

    def test_a_scene_that_names_the_service_gets_its_address(self):
        path = self.bins / "AzWriter"
        path.write_text(self.APP.format(python=sys.executable).replace(
            'size = sys.argv', 'assert sys.argv[sys.argv.index("--worker") + 1].startswith("http://127.0.0.1:"), sys.argv\nsize = sys.argv', 1), encoding="utf-8")
        path.chmod(path.stat().st_mode | stat.S_IXUSR)
        for scene in self.m["app"][0]["scene"]:
            scene["args"] = ["--worker", "{service}"]
        with contextlib.redirect_stdout(io.StringIO()):
            ss.cmd_scenarios(self.m, self.out)
        code, out, err = self.run_all()
        self.assertEqual(code, 0, out + err)

    def test_an_app_without_a_binary_is_named(self):
        code, _, err = self.run_all()
        self.assertEqual(code, 1)
        self.assertIn("FAIL docs mobile-1: no binary", err)

    def test_a_scene_that_never_takes_its_picture_is_named(self):
        self.app("")
        path = self.bins / "AzWriter"
        path.write_text(self.APP.format(python=sys.executable).replace('img.save(os.path.join(os.environ["AZ_E2E_SHOT_DIR"], "shot-000.png"))', "pass"), encoding="utf-8")
        code, _, err = self.run_all()
        self.assertEqual(code, 1)
        self.assertIn("FAIL docs desktop-1: exit 0, 0 picture(s)", err)


class HiddenApps(unittest.TestCase):
    MAP = textwrap.dedent("""
        [[front_app]]
        name = "Workspace"
        package = "AzWorkspace"
        slug = "workspace"
        suite = true

        [[app_group]]
        title = "Tools"
        [[app_group.app]]
        package = "AzDocs"
        name = "Docs"
        [[app_group.app]]
        package = "AzMail"
        name = "Mail"
        linked = false
    """)

    def site_map(self, d):
        path = pathlib.Path(d) / "site_map.toml"
        path.write_text(self.MAP, encoding="utf-8")
        return path

    def test_the_apps_of_the_site_map_file_decide_which_apps_are_shown(self):
        with tempfile.TemporaryDirectory() as d:
            self.assertEqual(ss.shown_packages(self.site_map(d)), {"AzWorkspace", "AzDocs"})

    def test_the_scenes_of_a_hidden_app_make_no_site_picture(self):
        m = small()
        for app in m["app"]:
            app["package"] = "AzOther"
        m["app"][0]["package"] = "AzDocs"
        hidden = dict(m["app"][0], package="AzErp", slug="erp", name="Erp")
        m = dict(m, app=m["app"] + [hidden])
        with tempfile.TemporaryDirectory() as d:
            kept, left_out = ss.without_hidden_apps(m, self.site_map(d))
        self.assertEqual(left_out, ["erp"] + [a["slug"] for a in m["app"][1:-1]])
        self.assertEqual([a["slug"] for a in kept["app"]], [m["app"][0]["slug"]])
        self.assertFalse([1 for app, _ in ss.scenes_of(kept) if app["slug"] == "erp"])

    def test_the_scene_data_of_the_site_hides_the_apps_the_owner_hid(self):
        kept, left_out = ss.without_hidden_apps(ss.load())
        for slug in ("erp", "term", "maps", "news", "player"):
            self.assertIn(slug, left_out)
            self.assertNotIn(slug, [a["slug"] for a in kept["app"]])
        self.assertIn("docs", [a["slug"] for a in kept["app"]])


class LintAppOps(unittest.TestCase):
    def test_the_ops_of_an_app_are_known_whatever_its_constants_are_called(self):
        # AzCode names them STATE_OP, COMMAND_OP; AzMeet OP_LOAD_SAMPLE; AzContacts LOAD_SAMPLE.
        ops, quoted = ss.op_schema()
        for name in ("azcode_command", "azcode_wait_index", "azmeet_load_sample", "azcontacts_load_sample"):
            self.assertIn(name, quoted)

    def test_an_app_may_keep_its_ops_in_a_file_that_is_not_called_e2e_ops(self):
        # AzWorkspace: apps/workspace/src/ws_e2e.rs
        ops, quoted = ss.op_schema()
        self.assertIn("azworkspace_scene", quoted)

    def test_the_scenes_of_the_repository_pass_the_lint(self):
        m = ss.load()
        self.assertEqual(ss.lint_steps(m, ss.op_schema()), [])


class SceneOrder(unittest.TestCase):
    def test_a_phone_scene_after_a_desktop_scene_is_refused_like_the_deploy_gate_does(self):
        late = SMALL + """
    [[app.scene]]
    platform = "mobile"
    name = "Late"
    key = "late"
    alt = "A phone scene that follows the desktop ones."
"""
        with self.assertRaises(ss.DataError) as raised:
            small(late)
        self.assertIn("a phone scene after a desktop scene", str(raised.exception))

    def test_the_scenes_of_the_repository_list_the_phone_screens_first(self):
        # ss.load() raises on the first order problem
        ss.load()


# The heroes of the tests: two products of the data, over the one app of SMALL.
HEROES = SMALL + """
    [[app.hero_scene]]
    platform = "mobile"
    name = "Home"
    key = "home"
    env = { AZDOCS_FORM = "phone" }
    steps = [ { op = "wait", ms = 100 } ]
    [heroes]
    width = 300
    height = 190
    max_bytes = 20000
    total_bytes = 30000
    [[hero]]
    product = "workspace"
    desktop = "docs:document"
    phone = "docs:home"
    alt = "A document on a desktop and on a phone."
    [[hero]]
    product = "ui"
    desktop_file = "doc/storage_pages/img/overview.webp"
    phone = "docs:document"
    alt = "The overview of a cluster on a desktop and a document on a phone."
"""


def heroes_data(text=HEROES):
    with unittest.mock.patch.object(ss, "HERO_PRODUCTS", ("workspace", "ui")):
        return small(text)


class HeroData(unittest.TestCase):
    def test_the_data_of_the_repository_has_the_top_band_heroes_and_the_picture_of_ci_runs(self):
        m = ss.load()
        # the top-band heroes come first; the picture for a block further down follows
        self.assertEqual([ss.hero_name(h) for h in m["hero"]], ["workspace", "ci-runs"])
        self.assertEqual([h["product"] for h in m["hero"] if "name" not in h], list(ss.HERO_PRODUCTS))
        self.assertEqual([h["product"] for h in m["hero"] if "name" in h], ["ci"])
        self.assertEqual(ss.check_data(m), [])
        for hero in m["hero"]:
            self.assertEqual(len(hero["alt"].split()) <= ss.HERO_ALT_WORDS, True, ss.hero_name(hero))
            self.assertTrue(hero["alt"].endswith("."), ss.hero_name(hero))

    def test_the_sizes_and_budgets_of_the_heroes_of_the_repository(self):
        spec = ss.load()["heroes"]
        # about 40 to 70 KB for one picture; the page shows the picture at half its pixels
        self.assertEqual((spec["width"], spec["height"]), (1200, 760))
        self.assertLessEqual(spec["max_bytes"], 70000)
        self.assertLessEqual(spec["total_bytes"], 600000)
        self.assertLessEqual(spec["max_bytes"] * 3, spec["total_bytes"] + 3 * 70000 - 3 * spec["max_bytes"])

    def test_every_scene_of_a_hero_exists_and_is_on_the_platform_of_its_side(self):
        m = ss.load()
        for hero in m["hero"]:
            for side, platform in (("desktop", "desktop"), ("phone", "mobile")):
                if side in hero:
                    slug, _, key = hero[side].partition(":")
                    found = ss.hero_scene_of(m, slug, platform, key)
                    self.assertIsNotNone(found, "%s %s" % (hero["product"], hero[side]))

    def test_a_hero_scene_is_run_like_a_scene_and_is_not_one_of_the_pages(self):
        m = heroes_data()
        app = m["app"][0]
        self.assertEqual([s["id"] for s in app["scene"]], ["mobile-1", "desktop-1", "desktop-2"])
        self.assertEqual([s["id"] for s in app["hero_scene"]], ["hero-mobile-home"])
        self.assertEqual([s["id"] for _, s in ss.scenes_of(m)], ["mobile-1", "desktop-1", "desktop-2"])
        self.assertEqual([s["id"] for _, s in ss.scenes_of(m, heroes=True)], ["mobile-1", "desktop-1", "desktop-2", "hero-mobile-home"])
        hero_scene = app["hero_scene"][0]
        self.assertTrue(hero_scene["hero_only"])
        self.assertFalse(hero_scene["strip"])
        self.assertEqual((hero_scene["pixel_width"], hero_scene["pixel_height"]), (80, 156))

    def test_a_hero_scene_makes_a_scenario_and_a_plan_entry_and_no_picture_of_the_app(self):
        m = heroes_data()
        with tempfile.TemporaryDirectory() as d:
            with contextlib.redirect_stdout(io.StringIO()):
                ss.cmd_scenarios(m, d)
            plan = json.loads((pathlib.Path(d) / "plan.json").read_text())
            self.assertEqual([p["scene"] for p in plan], ["mobile-1", "desktop-1", "desktop-2", "hero-mobile-home"])
            self.assertEqual(plan[-1]["env"], {"AZDOCS_FORM": "phone"})
            scenario = json.loads((pathlib.Path(d) / plan[-1]["scenario"]).read_text())
            self.assertEqual(scenario[0]["name"], "site_docs_hero-mobile-home")
            self.assertEqual(scenario[0]["steps"][-1], {"op": "take_screenshot"})

    def test_a_hero_scene_may_be_on_a_platform_the_app_does_not_show(self):
        text = HEROES.replace('slug = "docs"', 'slug = "docs"\nplatforms = ["desktop"]').replace(
            '[[app.scene]]\nplatform = "mobile"\nname = "Document"\nkey = "document"\nalt = "A document on a phone."\n', "", 1)
        m = heroes_data(text.replace('phone = "docs:document"', 'phone = "docs:home"'))
        self.assertEqual([s["id"] for s in m["app"][0]["scene"]], ["desktop-1", "desktop-2"])
        self.assertEqual([s["id"] for s in m["app"][0]["hero_scene"]], ["hero-mobile-home"])

    def test_a_hero_scene_on_a_phone_needs_an_app_with_a_phone_build(self):
        m = heroes_data()
        listed = {"AzWriter": {"platforms": ["linux", "macos-arm64"]}}
        with unittest.mock.patch.object(ss, "demo_apps", return_value=listed), unittest.mock.patch.object(ss, "op_schema", return_value=None):
            m["app"][0]["platforms"] = ["desktop"]
            self.assertIn("AzWriter has no phone build, and a hero scene shows a phone", ss.check_data(m))
        listed["AzWriter"]["platforms"].append("android")
        with unittest.mock.patch.object(ss, "demo_apps", return_value=listed), unittest.mock.patch.object(ss, "op_schema", return_value=None):
            self.assertEqual(ss.check_data(m), [])

    def test_the_filter_heroes_names_the_scenes_the_heroes_are_made_from(self):
        m = heroes_data()
        got = ss.parse_only(m, "heroes")
        self.assertEqual(got, {("docs", "desktop-1"), ("docs", "mobile-1"), ("docs", "hero-mobile-home")})
        self.assertEqual(ss.parse_only(m, "docs/hero-mobile-home"), {("docs", "hero-mobile-home")})
        self.assertEqual(ss.parse_only(m, "docs/mobile"), {("docs", "mobile-1"), ("docs", "hero-mobile-home")})

    def test_the_scenes_of_the_heroes_of_the_repository_run_in_the_apps_the_job_builds(self):
        m = ss.load()
        slugs = {slug for slug, _ in ss.hero_scene_ids(m)}
        self.assertEqual(slugs, {"workspace", "drive"})

    def test_a_hero_scene_needs_a_name_and_a_key_but_no_alt_text(self):
        with self.assertRaises(ss.DataError) as raised:
            heroes_data(HEROES.replace('name = "Home"\n    key = "home"', 'key = "home"'))
        self.assertIn("hero scene hero-mobile-home needs a name", str(raised.exception))
        heroes_data()

    def test_a_key_is_unique_on_its_platform_over_the_scenes_and_the_hero_scenes(self):
        text = HEROES.replace('key = "home"', 'key = "document"')
        with self.assertRaises(ss.DataError) as raised:
            heroes_data(text)
        self.assertIn("the key document is used twice on mobile", str(raised.exception))

    def test_a_hero_names_a_product_of_the_site_once(self):
        for text, message in (
            (HEROES.replace('product = "ui"', 'product = "workspace"'), "hero workspace is listed twice"),
            (HEROES.replace('product = "ui"', 'product = "wiki"'), "the product is one of"),
        ):
            with self.assertRaises(ss.DataError) as raised:
                heroes_data(text)
            self.assertIn(message, str(raised.exception))

    def test_a_picture_besides_the_hero_has_a_name_that_starts_with_the_product(self):
        extra = """
    [[hero]]
    product = "ui"
    name = "ui-grid"
    desktop = "docs:document"
    phone = "docs:home"
    alt = "A second picture."
"""
        m = heroes_data(HEROES + extra)
        self.assertEqual([ss.hero_name(h) for h in m["hero"]], ["workspace", "ui", "ui-grid"])
        for name, message in (("grid", "starts with the product and a dash"), ("workspace-grid", "starts with the product and a dash"), ("ui", "hero ui is listed twice"), ("ui-Grid", "starts with the product and a dash")):
            with self.assertRaises(ss.DataError) as raised:
                heroes_data(HEROES + extra.replace("ui-grid", name))
            self.assertIn(message, str(raised.exception), name)

    def test_the_hero_of_a_product_is_needed_even_when_a_named_picture_of_it_exists(self):
        only_named = HEROES.replace('product = "ui"', 'product = "ui"\n    name = "ui-grid"')
        with self.assertRaises(ss.DataError) as raised:
            heroes_data(only_named)
        self.assertIn("the product ui has no [[hero]] of its own", str(raised.exception))

    def test_a_product_without_a_hero_is_named(self):
        with unittest.mock.patch.object(ss, "HERO_PRODUCTS", ("workspace", "ui", "sdk")):
            with self.assertRaises(ss.DataError) as raised:
                small(HEROES)
        self.assertIn("the product sdk has no [[hero]] of its own", str(raised.exception))

    def test_the_alt_text_is_one_sentence_of_at_most_32_words(self):
        long_text = " ".join(["word"] * 40) + "."
        for alt, message in (("", "needs an alt text"), (long_text, "one sentence of at most 32 words")):
            with self.assertRaises(ss.DataError) as raised:
                heroes_data(HEROES.replace("A document on a desktop and on a phone.", alt))
            self.assertIn(message, str(raised.exception))

    def test_each_side_is_a_scene_or_a_file_and_it_must_exist(self):
        for text, message in (
            (HEROES.replace('desktop = "docs:document"', 'desktop = "docs:nothing"'), "names no desktop scene"),
            (HEROES.replace('desktop = "docs:document"', 'desktop = "docs:document"\n    desktop_file = "doc/storage_pages/img/overview.webp"'), "one of them"),
            (HEROES.replace('phone = "docs:home"', ""), "the phone picture is a scene"),
            (HEROES.replace('desktop_file = "doc/storage_pages/img/overview.webp"', 'desktop_file = "doc/nothing.webp"'), "which is not a file of the repository"),
            (HEROES.replace('phone = "docs:home"', 'phone = "docs:document"\n    colour = "red"'), "has the unknown key colour"),
        ):
            with self.assertRaises(ss.DataError) as raised:
                heroes_data(text)
            self.assertIn(message, str(raised.exception))

    def test_the_sizes_and_budgets_are_whole_numbers(self):
        with self.assertRaises(ss.DataError) as raised:
            heroes_data(HEROES.replace("max_bytes = 20000", "max_bytes = 0"))
        self.assertIn("[heroes] needs a positive whole number max_bytes", str(raised.exception))

    def test_an_app_may_not_take_the_slug_of_the_hero_folder(self):
        with self.assertRaises(ss.DataError) as raised:
            small(SMALL.replace('slug = "docs"', 'slug = "heroes"'))
        self.assertIn("is the folder of the hero pictures", str(raised.exception))

    def test_a_scene_of_the_data_without_heroes_is_still_fit(self):
        self.assertEqual(small()["app"][0]["hero_scene"], [])


# An app that no page of /apps shows (the forge views): one app besides the one of SMALL, with a binary and a feature of its own.
PREVIEW_APP = """
    [[app]]
    package = "azul-forge-ui"
    bin = "forge-preview"
    features = ["preview"]
    slug = "forge"
    name = "Forge views"
    platforms = []
    sample = false
    [[app.hero_scene]]
    platform = "desktop"
    name = "Actions"
    key = "actions"
    args = ["--screen", "actions"]
    [[app.hero_scene]]
    platform = "mobile"
    name = "Actions"
    key = "actions"
    args = ["--screen", "actions"]
"""


def preview_data(extra=""):
    text = HEROES.replace("    [heroes]", PREVIEW_APP + "    [heroes]", 1) + extra
    return heroes_data(text)


class PreviewApp(unittest.TestCase):
    def test_an_app_with_no_page_has_hero_scenes_and_no_scene_of_the_pages(self):
        m = preview_data()
        app = m["app"][1]
        self.assertEqual(app["scene"], [])
        self.assertEqual([s["id"] for s in app["hero_scene"]], ["hero-desktop-actions", "hero-mobile-actions"])
        self.assertEqual(ss.scenes_of(m, None), [(m["app"][0], s) for s in m["app"][0]["scene"]])
        self.assertIn(("forge", "hero-mobile-actions"), [(a["slug"], s["id"]) for a, s in ss.scenes_of(m, heroes=True)])

    def test_the_list_names_the_package_and_the_plan_names_the_binary(self):
        m = preview_data()
        with tempfile.TemporaryDirectory() as d:
            with contextlib.redirect_stdout(io.StringIO()):
                ss.cmd_scenarios(m, d)
            plan = json.loads((pathlib.Path(d) / "plan.json").read_text())
        forge = [p for p in plan if p["slug"] == "forge"]
        self.assertEqual([p["scene"] for p in forge], ["hero-desktop-actions", "hero-mobile-actions"])
        for item in forge:
            self.assertEqual((item["package"], item["bin"]), ("azul-forge-ui", "forge-preview"))
            self.assertEqual(item["args"][-2:], ["--screen", "actions"])
            self.assertNotIn("--sample", item["args"])
        for item in plan:
            if item["slug"] == "docs":
                self.assertEqual(item["bin"], "AzWriter")

    def test_a_scene_runs_the_binary_of_its_app_not_the_package(self):
        with tempfile.TemporaryDirectory() as d:
            bins = pathlib.Path(d)
            item = {"item": None, "package": "azul-forge-ui", "bin": "forge-preview", "slug": "forge", "scene": "hero-mobile-actions",
                    "scenario": "x.json", "args": [], "data": None, "env": {}}
            result = ss.run_once(item, bins, pathlib.Path(d), pathlib.Path(d))
            self.assertEqual(result["problem"], "no binary %s" % (bins / "forge-preview"))

    def test_a_scene_starts_its_app_in_english_whatever_language_the_host_has(self):
        item = {"scenario": "x.json", "env": {}}
        host = {"LANG": "de_DE.UTF-8", "LC_ALL": "de_DE.UTF-8", "LANGUAGE": "de", "PATH": "/bin"}
        with tempfile.TemporaryDirectory() as d:
            env = ss.scene_env(item, pathlib.Path(d), pathlib.Path(d), base=host)
            self.assertEqual((env["LANG"], env["LC_ALL"], env["LANGUAGE"]), ("en_US.UTF-8", "en_US.UTF-8", "en_US:en"))
            self.assertEqual(env["PATH"], "/bin")
            item["env"] = {"LANG": "de_DE.UTF-8", "LC_ALL": "de_DE.UTF-8"}
            env = ss.scene_env(item, pathlib.Path(d), pathlib.Path(d), base=host)
            self.assertEqual((env["LANG"], env["LC_ALL"]), ("de_DE.UTF-8", "de_DE.UTF-8"))

    def test_the_features_are_the_features_of_the_packages_the_scenes_run(self):
        m = preview_data()
        wanted = sorted({(a["package"], f) for a, _ in ss.scenes_of(m, heroes=True) for f in a.get("features", [])})
        self.assertEqual(wanted, [("azul-forge-ui", "preview")])
        self.assertEqual(m["app"][0].get("features"), None)

    def test_an_app_is_built_by_its_cargo_package_and_named_by_its_identity(self):
        listed = {"AzWriter": {"package": "AzWriter", "cargo_package": "azlin-writer"}, "AzPlain": {"package": "AzPlain"}}
        with unittest.mock.patch.object(ss, "demo_apps", return_value=listed):
            self.assertEqual(ss.cargo_package_of("AzWriter"), "azlin-writer")
            self.assertEqual(ss.cargo_package_of("AzPlain"), "AzPlain")
            self.assertEqual(ss.cargo_package_of("azul-forge-ui"), "azul-forge-ui")

    def test_the_apps_of_the_pages_are_held_to_the_demo_list_and_this_one_is_not(self):
        m = preview_data()
        listed = {"AzWriter": {"platforms": ["linux", "macos-arm64", "android"]}}
        with unittest.mock.patch.object(ss, "demo_apps", return_value=listed), unittest.mock.patch.object(ss, "op_schema", return_value=None):
            self.assertEqual(ss.check_data(m), [])

    def test_an_app_with_no_platforms_may_not_have_scenes_for_the_pages(self):
        text = HEROES.replace("    [heroes]", PREVIEW_APP.replace('platforms = []', 'platforms = []\n    [[app.scene]]\n    platform = "desktop"\n    name = "A"\n    key = "a"\n    alt = "A."') + "    [heroes]", 1)
        with self.assertRaises(ss.DataError) as raised:
            heroes_data(text)
        self.assertIn("platforms is empty and the app has scenes for the pages", str(raised.exception))

    def test_an_app_with_no_platforms_needs_a_hero_scene(self):
        no_hero = PREVIEW_APP.split("    [[app.hero_scene]]")[0]
        with self.assertRaises(ss.DataError) as raised:
            heroes_data(HEROES.replace("    [heroes]", no_hero + "    [heroes]", 1))
        self.assertIn("platforms is empty and the app has no hero scene", str(raised.exception))

    def test_the_name_of_a_binary_and_of_a_feature_is_a_plain_word(self):
        for old, new, message in (
            ('bin = "forge-preview"', 'bin = "../forge"', "bin is the name of a binary of the package"),
            ('features = ["preview"]', 'features = []', "features is a list of names of features"),
            ('features = ["preview"]', 'features = ["a b"]', "features is a list of names of features"),
            ('features = ["preview"]', 'features = "preview"', "features is a list of names of features"),
        ):
            with self.assertRaises(ss.DataError) as raised:
                heroes_data(HEROES.replace("    [heroes]", PREVIEW_APP.replace(old, new) + "    [heroes]", 1))
            self.assertIn(message, str(raised.exception), new)

    def test_a_packed_tree_has_no_folder_for_an_app_with_no_page(self):
        m = preview_data()
        with tempfile.TemporaryDirectory() as d:
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(ss.cmd_check(m, d, only={("forge", "hero-mobile-actions")}), 0)

    def test_the_picture_of_a_named_hero_has_the_name_for_its_file_and_its_jitter(self):
        self.assertNotEqual(ss.hero_jitter("ci"), ss.hero_jitter("ci-runs"))
        self.assertEqual(ss.hero_name({"product": "ci"}), "ci")
        self.assertEqual(ss.hero_name({"product": "ci", "name": "ci-runs"}), "ci-runs")


class HeroLayout(unittest.TestCase):
    CANVAS = (1200, 760)

    def boxes(self, product, desk=(1280, 800), phone=(412, 891)):
        return ss.hero_layout(product, self.CANVAS, desk, phone)

    def test_the_two_windows_keep_the_proportion_of_their_pictures(self):
        for product in ss.HERO_PRODUCTS:
            d, p = self.boxes(product)
            self.assertAlmostEqual(d[2] / d[3], 1280 / 800, delta=0.01)
            self.assertAlmostEqual(p[2] / p[3], 412 / 891, delta=0.01)

    def test_the_desktop_is_wider_and_the_phone_is_in_front_over_its_right_edge(self):
        for product in ss.HERO_PRODUCTS:
            d, p = self.boxes(product)
            self.assertGreater(d[2], 2 * p[2])
            self.assertGreater(p[0], d[0] + d[2] // 2)
            self.assertLess(p[0], d[0] + d[2])
            overlap = d[0] + d[2] - p[0]
            self.assertGreater(overlap, p[2] // 5, product)
            self.assertLess(overlap, p[2] // 2, product)

    def test_the_phone_is_lower_than_the_desktop_and_both_stay_in_the_canvas(self):
        for product in ss.HERO_PRODUCTS:
            for desk in ((1280, 800), (1100, 570)):
                d, p = self.boxes(product, desk)
                self.assertGreater(p[1], d[1], product)
                self.assertGreater(p[1] + p[3], d[1] + d[3], product)
                for x, y, w, h in (d, p):
                    self.assertGreaterEqual(x, 0)
                    self.assertGreaterEqual(y, 0)
                    self.assertLessEqual(x + w, self.CANVAS[0])
                    self.assertLessEqual(y + h, self.CANVAS[1])

    def test_a_product_moves_the_two_a_little_and_the_same_way_every_time(self):
        # every product with a composed picture, the top-band ones and the ones of a block further down
        products = ss.HERO_PRODUCTS + ss.HERO_BLOCK_PRODUCTS
        first = [self.boxes(p) for p in products]
        self.assertEqual(first, [self.boxes(p) for p in products])
        self.assertGreater(len(set(first)), 1)
        limit = round(self.CANVAS[0] * ss.HERO_JITTER)
        base = ss.hero_layout("none", self.CANVAS, (1280, 800), (412, 891))
        for p in products:
            d, ph = self.boxes(p)
            self.assertLessEqual(abs(d[0] - base[0][0]), 2 * limit)
            self.assertLessEqual(abs(ph[0] - base[1][0]), 2 * limit)


@unittest.skipIf(Image is None, "Pillow is not installed")
class HeroPictures(unittest.TestCase):
    def setUp(self):
        self.m = heroes_data()
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.shots = pathlib.Path(self.tmp.name) / "shots"
        self.out = pathlib.Path(self.tmp.name) / "heroes"

    def put(self, scene_id, img):
        folder = self.shots / "docs" / scene_id
        folder.mkdir(parents=True, exist_ok=True)
        img.save(folder / "shot-000.png")

    def put_all(self):
        self.put("mobile-1", picture(80, 176))
        self.put("desktop-1", picture(120, 70))
        self.put("desktop-2", picture(120, 70))
        self.put("hero-mobile-home", picture(80, 176))

    def heroes(self):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = ss.cmd_heroes(self.m, self.shots, self.out)
        return code, out.getvalue(), err.getvalue()

    def test_a_picture_of_each_product_and_its_manifest_are_written(self):
        self.put_all()
        code, out, err = self.heroes()
        self.assertEqual(code, 0, err)
        manifest = json.loads((self.out / "heroes.json").read_text())
        self.assertEqual([e["product"] for e in manifest["heroes"]], ["workspace", "ui"])
        self.assertEqual([e["name"] for e in manifest["heroes"]], ["workspace", "ui"])
        for e in manifest["heroes"]:
            path = self.out / e["file"]
            self.assertEqual(e["bytes"], path.stat().st_size)
            self.assertLessEqual(e["bytes"], 20000)
            self.assertEqual((e["width"], e["height"]), (300, 190))
            with Image.open(path) as img:
                self.assertEqual((img.format, img.size), ("WEBP", (300, 190)))
        self.assertEqual(manifest["heroes"][0]["alt"], "A document on a desktop and on a phone.")
        self.assertIn("site heroes ok: 2 pictures", out)

    def test_a_picture_besides_the_hero_of_its_product_is_a_file_of_its_name(self):
        self.m = heroes_data(HEROES + """
    [[hero]]
    product = "ui"
    name = "ui-grid"
    desktop = "docs:document"
    phone = "docs:home"
    alt = "A second picture of the framework."
""")
        self.put_all()
        code, out, err = self.heroes()
        self.assertEqual(code, 0, err)
        manifest = json.loads((self.out / "heroes.json").read_text())
        self.assertEqual([(e["product"], e["name"], e["file"]) for e in manifest["heroes"]],
                         [("workspace", "workspace", "workspace.webp"), ("ui", "ui", "ui.webp"), ("ui", "ui-grid", "ui-grid.webp")])
        self.assertTrue((self.out / "ui-grid.webp").is_file())
        self.assertIn("site heroes ok: 3 pictures", out)
        # the two pictures of one product do not stand alike
        self.assertNotEqual((self.out / "ui.webp").read_bytes(), (self.out / "ui-grid.webp").read_bytes())

    def test_the_corners_are_transparent_and_the_windows_are_not(self):
        self.put_all()
        self.assertEqual(self.heroes()[0], 0)
        with Image.open(self.out / "workspace.webp") as img:
            alpha = img.convert("RGBA").getchannel("A")
            self.assertLess(alpha.getpixel((0, 0)), 16)
            self.assertLess(alpha.getpixel((299, 189)), 16)
            d, p = ss.hero_layout("workspace", (300, 190), (120, 70), (80, 156))
            self.assertEqual(alpha.getpixel((d[0] + d[2] // 2, d[1] + d[3] // 2)), 255)
            self.assertEqual(alpha.getpixel((p[0] + p[2] // 2, p[1] + p[3] // 2)), 255)

    def test_the_phone_is_in_front_of_the_desktop_where_they_overlap(self):
        # a desktop of one color and a phone of another: the overlap shows the phone
        self.put("desktop-1", Image.new("RGB", (120, 70), (250, 10, 10)))
        self.put("mobile-1", Image.new("RGB", (80, 156), (10, 10, 250)))
        self.put("hero-mobile-home", Image.new("RGB", (80, 156), (10, 10, 250)))
        img = ss.compose_hero("workspace", Image.new("RGB", (1280, 800), (250, 10, 10)), Image.new("RGB", (412, 891), (10, 10, 250)), (1200, 760))
        d, p = ss.hero_layout("workspace", (1200, 760), (1280, 800), (412, 891))
        inside = img.getpixel((p[0] + 6, p[1] + p[3] // 2))
        self.assertGreater(inside[2], 200)
        self.assertLess(inside[0], 60)
        self.assertGreater(img.getpixel((d[0] + 40, d[1] + d[3] // 2))[0], 200)

    def test_the_same_pictures_give_the_same_bytes(self):
        self.put_all()
        self.assertEqual(self.heroes()[0], 0)
        first = (self.out / "workspace.webp").read_bytes()
        self.assertEqual(self.heroes()[0], 0)
        self.assertEqual(first, (self.out / "workspace.webp").read_bytes())

    def test_a_missing_picture_names_the_hero_and_the_scene(self):
        self.put("mobile-1", picture(80, 176))
        self.put("desktop-1", picture(120, 70))
        code, _, err = self.heroes()
        self.assertEqual(code, 1)
        self.assertIn("hero workspace: docs hero-mobile-home (Home): 0 pictures in the run, one expected", err)
        self.assertFalse((self.out / "heroes.json").exists())

    def test_a_picture_of_the_wrong_size_or_a_blank_one_names_the_hero(self):
        self.put_all()
        self.put("desktop-1", picture(60, 35))
        self.put("mobile-1", Image.new("RGB", (80, 176), (244, 241, 233)))
        code, _, err = self.heroes()
        self.assertEqual(code, 1)
        self.assertIn("hero workspace: docs desktop-1 (Document): the picture is 60x35 pixels", err)
        self.assertIn("hero ui: docs mobile-1 (Document): the picture is blank", err)

    def test_a_picture_over_the_budget_fails_the_gate_at_the_lowest_quality(self):
        self.put_all()
        self.m["heroes"]["max_bytes"] = 100
        code, out, err = self.heroes()
        self.assertEqual(code, 1)
        self.assertIn("over the budget", out)
        self.assertIn("a hero picture is 100", err)

    def test_the_quality_is_the_best_one_that_fits(self):
        noisy = picture(1200, 760, "noise").convert("RGBA")
        with tempfile.TemporaryDirectory() as d:
            target = pathlib.Path(d) / "a.webp"
            size_high, q_high = ss.save_hero(noisy, target, 10**9)
            self.assertEqual(q_high, ss.HERO_QUALITY_START)
            noisy.save(target, "WEBP", quality=60, alpha_quality=60, method=6)
            budget = target.stat().st_size
            size, quality = ss.save_hero(noisy, target, budget)
            self.assertLessEqual(size, budget)
            self.assertLess(quality, ss.HERO_QUALITY_START)
            self.assertGreaterEqual(quality, 60)
            # a budget no quality reaches leaves the picture at the lowest quality and says so
            size, quality = ss.save_hero(noisy, target, 10)
            self.assertIsNone(quality)
            self.assertGreater(size, 10)

    def test_the_six_together_have_a_budget(self):
        self.put_all()
        self.m["heroes"]["total_bytes"] = 100
        code, _, err = self.heroes()
        self.assertEqual(code, 1)
        self.assertIn("together, the budget is 100", err)

    def test_the_gate_names_a_file_no_hero_owns_and_a_manifest_that_lies(self):
        self.put_all()
        self.assertEqual(self.heroes()[0], 0)
        (self.out / "extra.webp").write_bytes(b"x")
        manifest = json.loads((self.out / "heroes.json").read_text())
        manifest["heroes"][0]["alt"] = "Something else."
        (self.out / "heroes.json").write_text(json.dumps(manifest))
        err = io.StringIO()
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(err):
            code = ss.cmd_check_heroes(self.m, self.out)
        self.assertEqual(code, 1)
        self.assertIn("heroes/extra.webp is in the folder but in no hero", err.getvalue())
        self.assertIn("hero workspace: heroes.json says alt = 'Something else.'", err.getvalue())

    def test_the_gate_of_the_apps_leaves_the_hero_folder_alone(self):
        # the pictures of the apps and the heroes ride in one artifact: site-screens/heroes/
        self.put_all()
        tree = pathlib.Path(self.tmp.name) / "tree"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(ss.cmd_pack(self.m, self.shots, tree), 0)
            self.assertEqual(ss.cmd_heroes(self.m, self.shots, tree / "heroes"), 0)
        err = io.StringIO()
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(err):
            self.assertEqual(ss.cmd_check(self.m, tree), 0, err.getvalue())

    def test_the_picture_of_a_file_is_the_file_as_it_is(self):
        self.put_all()
        got, problem = ss.hero_source(self.m, self.m["hero"][1], "desktop", self.shots)
        self.assertIsNone(problem)
        with Image.open(ss.ROOT / "doc/storage_pages/img/overview.webp") as raw:
            self.assertEqual(got.size, raw.size)


class German(unittest.TestCase):
    """The second run: the same scenes with the apps in German, the pictures beside the English ones."""

    def test_a_german_run_starts_the_apps_in_german_and_names_the_files(self):
        data = small()
        m = ss.in_language(data, "de")
        for _, scene in ss.scenes_of(m, heroes=True):
            self.assertEqual(scene["env"]["LC_ALL"], "de_DE.UTF-8")
            self.assertTrue(scene["file"].endswith(".de.webp"), scene["file"])
        self.assertFalse(any(s["file"].endswith(".de.webp") for _, s in ss.scenes_of(data)), "the English data stays")
        with self.assertRaises(ss.DataError):
            ss.in_language(data, "xx")

    def test_a_word_of_the_app_has_its_german_and_the_sample_content_has_not(self):
        step = {"op": "click", "text": "HOME", "text_de": "START"}
        self.assertEqual(ss.spoken(step), {"op": "click", "text": "HOME"})
        self.assertEqual(ss.spoken(step, "de"), {"op": "click", "text": "START"})
        self.assertEqual(ss.spoken({"op": "click", "text": "Rent"}, "de"), {"op": "click", "text": "Rent"})
        self.assertEqual(ss.lint_step({"op": "click", "text_de": "START"}, ({"click": {}}, set())), ["a text in another language needs the English `text` beside it"])


class HeroJob(unittest.TestCase):
    def test_the_job_makes_the_heroes_after_the_pictures_into_the_folder_of_the_artifact(self):
        text = (ss.ROOT / "scripts" / "ci" / "site_screens_job.sh").read_text()
        self.assertIn('python3 scripts/site_screens.py heroes "$WORK/shots" "$OUT/heroes"', text)
        self.assertLess(text.index("site_screens.py pack"), text.index("site_screens.py heroes"))
        # a partial run makes them only when it names them
        self.assertIn('*",heroes,"*', text)


if __name__ == "__main__":
    unittest.main()
