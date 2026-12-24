#!/usr/bin/env python3
"""Tests of scripts/ci/app_scenes.py with a stand-in for an app. Standard library only."""

import importlib.util
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest
import unittest.mock

ROOT = pathlib.Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("app_scenes", ROOT / "scripts/ci/app_scenes.py")
scenes = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(scenes)

APP = """#!{python}
import json, os, pathlib, sys
seen = dict(args=sys.argv[1:], form=os.environ.get("AZ_FORM"), here=pathlib.Path("apps/x/e2e").is_dir(), tests=json.load(open(os.environ["AZ_E2E"])), backend=os.environ["AZ_BACKEND"], data="AZLIN_DATA" in os.environ)
pathlib.Path({folder!r}, "seen.json").write_text(json.dumps(seen))
print(pathlib.Path({folder!r}, "says").read_text())
sys.exit(int(pathlib.Path({folder!r}, "code").read_text()))
"""


class AppScenes(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.dir = pathlib.Path(self.folder.name).resolve()
        for name in ("apps/x/e2e", "examples", "bins", "out/logs"):
            (self.dir / name).mkdir(parents=True)
        app = self.dir / "bins/AzX"
        app.write_text(APP.format(python=sys.executable, folder=str(self.dir)))
        app.chmod(0o755)
        (self.dir / "apps/x/e2e/x_phone.json").write_text(json.dumps([{"name": "one", "only_on": ["android"], "steps": [{"op": "open", "file": "${REPO}/a"}]}]))

    def tearDown(self):
        self.folder.cleanup()

    def run_it(self, line, says, code=0):
        (self.dir / "says").write_text(says)
        (self.dir / "code").write_text(str(code))
        return scenes.run(scenes.Row(line, 1), "apps/x/e2e/x_phone.json", self.dir / "bins", self.dir / "out", self.dir)

    def test_each_word_of_a_result(self):
        line = "AzX | azlin-x | apps/x/e2e/*.json | | | -"
        self.assertEqual(self.run_it(line, "test result: ok. 2 passed; 0 failed; 0 skipped")[:3], ("ok", 2, 0))
        self.assertEqual(self.run_it(line, "test result: ok. 0 passed; 0 failed; 1 skipped")[:3], ("skipped", 0, 0))
        self.assertEqual(self.run_it(line, "test result: ok. 2 passed; 0 failed; 0 skipped", 139)[0], "RED")
        self.assertEqual(self.run_it(line, "test result: ok. 0 passed; 0 failed; 1 skipped", 139)[0], "RED")
        self.assertEqual(self.run_it(line, "test result: FAILED. 0 passed; 0 failed; 0 xfailed; 1 xpassed; 0 skipped", 1)[0], "RED")
        self.assertEqual(self.run_it(line, "the program says nothing")[0], "RED")
        word, passed, failed, _, why = self.run_it(line, "\x1b[31m  step 3: click → FAILED: no node\ntest result: \x1b[31mFAILED\x1b[0m. 1 passed; 1 failed;", 1)
        self.assertEqual((word, passed, failed, why), ("RED", 1, 1, ["step 3: click → FAILED: no node"]))

    def test_an_app_is_started_as_its_row_says(self):
        self.run_it("AzX | azlin-x | apps/x/e2e/*.json | --data {data}/x --size 1x2 | AZ_FORM=phone AZLIN_DATA= | -", "")
        seen = json.loads((self.dir / "seen.json").read_text())
        self.assertEqual(seen["args"], ["--data", str(self.dir / "out/data/AzX-x_phone/x"), "--size", "1x2"])
        self.assertEqual((seen["form"], seen["backend"], seen["here"], seen["data"]), ("phone", "headless", True, False))
        self.assertEqual(seen["tests"][0]["only_on"], ["android"])

    def test_a_phones_file_gets_the_display_of_a_phone_on_a_desktop(self):
        self.run_it("AzX | azlin-x | apps/x/e2e/*.json | | | pixel8", "")
        test = json.loads((self.dir / "seen.json").read_text())["tests"][0]
        self.assertIn("linux", test["only_on"])
        self.assertEqual([step["op"] for step in test["steps"]], ["resize", "set_display_preset", "open"])
        self.assertEqual(test["steps"][2]["file"], f"{self.dir}/a")

    def test_a_program_without_test_hooks_is_told_apart(self):
        (self.dir / "a").write_bytes(b"x" * 100 + b"AZLIN-BUILD-MARKER:test-hooks")
        (self.dir / "b").write_bytes(b"x" * 100)
        self.assertEqual([scenes.has_test_hooks(self.dir / name) for name in "ab"], [True, False])

    def seen(self, lines, right="", every_scene=True, scene="x"):
        """(label, word, why) of the interface gate for a program that saw `lines`."""
        gate = scenes.interface_gate
        file = self.dir / "out/seen.jsonl"
        file.write_text("".join(json.dumps({"test": "t", "at": "p.a < body", **line}) + "\n" for line in lines))
        with unittest.mock.patch.object(gate, "RIGHT", self.dir / "right.txt"):
            gate.RIGHT.write_text(right)
            return [(label, word, why) for label, word, _, _, why in gate.verdicts([("AzX", scene, file)], self.dir / "out", every_scene)]

    def test_what_can_be_selected_and_what_the_pointer_says(self):
        frame = {"is": "text", "can_be_selected": "no", "words": "Inbox"}
        letter = {"is": "text", "can_be_selected": "yes", "words": "Dear Ada"}
        self.assertEqual(self.seen([frame, letter, {"is": "pressable", "pointer": "hand", "words": "Send"}, {"is": "pressable", "pointer": "own", "words": ""}]), [("interface/AzX", "ok", [])])
        self.assertIn("frame: every word", self.seen([letter])[0][2][0])
        for line, fault in (({"is": "text", "can_be_selected": "on_a_control", "words": "Send"}, "caption"), ({"is": "pressable", "pointer": "default", "words": "Send"}, "pointer"),
                            ({"is": "selection", "can_be_selected": "no", "words": "Send"}, "selected"), ({"is": "switched_off", "pointer": "hand", "words": "Send"}, "off")):
            [(label, word, why)] = self.seen([frame, line, line])
            self.assertEqual((label, word, len(why)), ("interface/AzX", "RED", 1))
            self.assertTrue(why[0].startswith(f"{fault}: 'Send' "), why)
            self.assertEqual(self.seen([frame, line], f"AzX | {fault} | Send | p.a* | it is right"), [("interface/AzX", "ok", [])])

    def test_the_top_of_a_window_moves_it(self):
        frame = {"is": "text", "can_be_selected": "no", "words": "Inbox"}
        right = [frame, {"is": "top", "free": 640, "of": 1180}, {"is": "top", "free": 95, "of": 360}, {"is": "dead", "by": "no_drag", "wide": 8, "words": ""}]
        self.assertEqual(self.seen(right), [("interface/AzX", "ok", [])])
        for line, says in (({"is": "top", "free": 60, "of": 1180}, "top: '60 of 1180 px' leaves too little"), ({"is": "dead", "by": "text", "wide": 48, "words": "Inbox"}, "dead: 'Inbox' "),
                           ({"is": "covered", "what": "letters", "words": "Settings"}, "covered: 'Settings' lies below"),
                           ({"is": "covered", "what": "scrolled", "words": "Settings"}, "scrolled: 'Settings' passes below")):
            [(_, word, [why])] = self.seen([frame, line])
            self.assertEqual((word, why.startswith(says)), ("RED", True), why)
        self.assertEqual([(word, len(why)) for _, word, why in self.seen([frame], scene="frame/AzX/desktop")], [("RED", 1)])
        self.assertEqual(self.seen([frame, right[1]], scene="frame/AzX/desktop"), [("interface/AzX", "ok", [])])
        self.assertEqual(self.seen([frame], scene="frame/AzX/phone"), [("interface/AzX", "ok", [])])

    def test_a_line_of_the_list_that_fits_nothing_is_red(self):
        frame = {"is": "text", "can_be_selected": "no", "words": "Inbox"}
        found = self.seen([frame], "AzX | pointer | Gone | * | it was right")
        self.assertEqual([(label, word) for label, word, _ in found], [("interface/AzX", "ok"), ("interface/right", "RED")])
        self.assertEqual(len(self.seen([frame], "AzX | pointer | Gone | * | it was right", every_scene=False)), 1)
        with self.assertRaises(SystemExit):
            self.seen([frame], "AzX | pointer | Gone | *")

    def test_every_program_has_a_frame_scene(self):
        table = scenes.rows("AzX | azlin-x | a/*.json | --sample | | -\nAzX | azlin-x | b/*.json | | AZX_FORM=phone TZ=UTC | -\nAzX | azlin-x | c/*.json | --sample | | pixel8\nAzY | azlin-y | - | | AZY_FORM=phone TZ=UTC | -\n")
        found = scenes.interface_gate.starts(table)
        self.assertEqual((found["AzX"].files, found["AzY"].environment, table[3].environment), ("a/*.json", {"TZ": "UTC"}, {"AZY_FORM": "phone", "TZ": "UTC"}))
        steps = scenes.interface_gate.frame_scene("phone")[0]["steps"]
        self.assertEqual([step["op"] for step in steps[:2]], ["resize", "set_display_preset"])
        self.assertEqual(sum(step["op"] == "mouse_down" for step in steps), 2)

    def test_the_first_start_is_the_one_of_a_person(self):
        table = scenes.rows("AzX | azlin-x | a/*.json | --sample --size 1x2 | AZX_FORM=phone | -\nAzX | azlin-x | b/*.json | --data {data}/x --sample | AZX_FORM=desktop AZX_SAMPLE_MAIL=1 TZ=UTC | -\n- | - | c/*.json | | | -\n")
        start = scenes.first_start
        self.assertEqual(list(start.starts(table)), ["AzX"])
        row = start.starts(table)["AzX"]
        self.assertEqual((start.arguments(row, "/d"), start.environment(row)), (["--data", "/d/x"], {"TZ": "UTC"}))

    def test_only_letters_that_can_be_seen_count(self):
        text = {"type": "text", "x": 10, "y": 10, "width": 50, "height": 20, "color": "#000000ff", "glyph_count": 7}
        unseen = [text | {"type": "rect"}, text | {"color": "#00000000"}, text | {"x": 500}, text | {"y": -20}, text | {"width": 0}, text | {"glyph_count": None}]
        self.assertEqual(scenes.first_start.painted([text, *unseen, text], 411, 915), 14)

    def test_an_empty_window_is_red(self):
        row = scenes.Row("AzX | azlin-x | - | | | -", 1)
        for letters, word in ((0, "RED"), (3, "RED"), (34, "ok")):
            with unittest.mock.patch.object(scenes.first_start, "look", lambda *_, n=letters: (pathlib.Path(_[3]).write_text(""), (n, ""))[1]):
                self.assertEqual(scenes.run_first_start(row, "phone", self.dir / "bins", self.dir / "out", self.dir)[:3], (word, int(word == "ok"), int(word == "RED")))

    def test_a_star_stays_in_its_folder(self):
        self.assertTrue(scenes.fits("apps/x/e2e/*_phone.json", "apps/x/e2e/a_phone.json"))
        self.assertFalse(scenes.fits("apps/x/e2e/*.json", "apps/x/e2e/host/a.json"))

    def test_every_scenario_file_of_the_repository_has_a_row(self):
        table = scenes.rows(scenes.LIST.read_text(encoding="utf-8"))
        listed = subprocess.run(["git", "ls-files", "apps", "examples"], cwd=ROOT, stdout=subprocess.PIPE, text=True, check=True).stdout.splitlines()
        files = [file for file in listed if file.endswith(".json") and file.split("/")[2].startswith("e2e") and not file.split("/")[2].endswith("_files")]
        self.assertGreater(len(files), 400)
        self.assertEqual([file for file in files if not any(scenes.fits(row.files, file) for row in table)], [])



class EditingScenes(unittest.TestCase):
    """scripts/ci/editing: the scenes of a text, written once, for every program that has one."""

    @staticmethod
    def cases(programs, steps, kinds="text"):
        with tempfile.TemporaryDirectory() as folder:
            folder = pathlib.Path(folder)
            (folder / "programs.txt").write_text(programs)
            (folder / "scenes.txt").write_text(f"== one | {kinds} | it holds\n{steps}\n")
            return scenes.editing_scenes.all_cases(folder)

    TEXT = "== T | AzX | azlin-x | | | {kinds}\ntext doc\nstart: click #doc\n"

    def steps(self, steps, kinds="text", more=""):
        [(_, _, tests)] = self.cases(self.TEXT.format(kinds=kinds) + more, steps, kinds)
        return tests[-1]["steps"]

    def test_every_program_has_its_scenes(self):
        cases = scenes.editing_scenes.all_cases()
        names = {(text.name, scene.name) for text, scene, _ in cases}
        self.assertEqual(len(names), len(cases))
        for name in ("AzWriter", "AzNotes", "AzShow", "AzMail", "AzWidgets"):
            self.assertIn((name, "list_typed"), names)
        self.assertNotIn(("AzWidgets-field", "list_typed"), names)
        self.assertIn(("AzWidgets-field", "chinese"), names)

    def test_letters_come_without_a_frame_between_them(self):
        ops = [step.get("text") or step["op"] for step in self.steps('type "ab "\nkey ctrl+shift+z')]
        at = ops.index("a")
        self.assertEqual(ops[at:at + 5], ["a", "b", " ", "key_down", "key_up"])

    def test_a_key_lets_go_of_everything_it_held(self):
        steps = self.steps("key ctrl+shift+z")
        down = next(step for step in steps if step["op"] == "key_down")
        self.assertEqual(down["modifiers"], {"primary": True, "shift": True})
        self.assertIn({"op": "key_up", "key": "z"}, steps)

    def test_a_line_is_looked_up_from_the_line_the_scenes_begin_with(self):
        steps = self.steps("line 1 bullet: two", more="first 3\n")
        self.assertIn({"op": "assert_text", "selector": "#doc-4", "expected": "two"}, steps)
        self.assertIn({"op": "assert_exists", "selector": "#doc-4.__azul-rte-bullet"}, steps)

    def test_a_field_has_one_line_and_no_kinds(self):
        steps = self.steps("line 0 p: two", "field")
        self.assertIn({"op": "assert_text", "selector": "#doc", "expected": "two"}, steps)
        self.assertNotIn("assert_exists", [step["op"] for step in steps])

    def test_a_button_is_pressed_at_its_icon_or_where_the_program_has_it(self):
        icons = scenes.editing_scenes.ICONS
        self.assertIn({"op": "click", "text": icons["format_bold"]}, self.steps("press Bold"))
        steps = self.steps("press Bold", more="Bold = icon more_horiz; text Bold; #bold\n")
        clicks = [step for step in steps if step["op"] == "click"][1:]
        self.assertEqual(clicks, [{"op": "click", "text": icons["more_horiz"]}, {"op": "click", "text": "Bold"}, {"op": "click", "selector": "#bold"}])
        self.assertEqual(self.cases(self.TEXT.format(kinds="text") + "Bold = -\n", "press Bold"), [])
        for wrong in ("press Bald", "press Bold"):
            with self.assertRaises(SystemExit):
                self.steps(wrong, more="Bold = icon nothing\n")

    def test_the_known_reds_are_scenes_and_say_why(self):
        known = scenes.editing_scenes.known_reds()
        names = {f"{text.name}/{scene.name}" for text, scene, _ in scenes.editing_scenes.all_cases()}
        self.assertEqual([case for case in known if case not in names], [])

    def test_only_the_same_red_is_a_known_one(self):
        known = {"T/one": ("expected a, got b", "the letter is lost")}
        is_known = lambda *steps, case="T/one": scenes.editing_scenes.is_known(known, case, list(steps))  # noqa: E731
        step = "step 7: assert_text \u2192 FAILED: text mismatch: expected a, got b"
        self.assertTrue(is_known(step))
        self.assertFalse(is_known(step, case="T/two"))
        self.assertFalse(is_known("step 7: assert_text \u2192 FAILED: text mismatch: expected a, got c"))
        self.assertFalse(is_known(step, "thread 'main' panicked at x.rs"))
        self.assertFalse(is_known("AzX: it is not in --bins"))
        self.assertFalse(is_known())
        known["T/one"] = ("sometimes expected a, got b", "the letter is lost now and then")
        self.assertTrue(is_known(step))
        known["T/one"] = ("expected a, got", "the letter is lost")
        self.assertTrue(is_known("step 7: assert_text \u2192 FAILED: text mismatch: expected a, got "))
        self.assertFalse(is_known(step))

    def test_a_program_that_ended_by_itself_is_ended_quietly_and_no_port_comes_twice(self):
        running = scenes.editing_scenes.Running()
        self.assertEqual(len({running.port() for _ in range(20)}), 20)
        going = running.start([sys.executable, "-c", "pass"])
        going.wait()
        running.end(going)
        waits = running.start([sys.executable, "-c", "import time; time.sleep(60)"])
        running.end_all()
        self.assertIsNotNone(waits.poll())
        self.assertEqual(running.going, set())

    def test_a_scene_that_cannot_be_there_says_why(self):
        self.assertEqual(self.cases(self.TEXT.format(kinds="text") + "not one: it has none\n", "type a"), [])
        for wrong in ("not two: it has none\n", "words\n"):
            with self.assertRaises(SystemExit):
                self.cases(self.TEXT.format(kinds="text") + wrong, "type a")
        for wrong in ("tipe a", "line 0 h7: a", "back"):
            with self.assertRaises(SystemExit):
                self.cases(self.TEXT.format(kinds="text"), wrong)

    def test_a_text_in_a_window_of_its_own(self):
        [(_, _, tests)] = self.cases(self.TEXT.format(kinds="text") + "window w-\nhere: click #doc\n", "type a")
        self.assertEqual([test.get("window") for test in tests], [None, "w-"])

    def test_the_table(self):
        cases = self.cases(self.TEXT.format(kinds="text"), "type a")
        self.assertEqual(scenes.editing_scenes.table(cases, {"T/one": "ok"}).split(), ["T", "one", "ok"])
        self.assertEqual(scenes.editing_scenes.table(cases, {}).split(), ["T", "one", "-"])

    def test_the_answer_of_a_run_over_the_debug_server(self):
        answer = {"status": "ok", "data": {"value": {"results": [{"name": "a", "step_count": 1, "steps": [{"step_index": 0, "status": "pass"}]}]}}}
        self.assertEqual(len(scenes.editing_scenes.results(answer)), 1)


if __name__ == "__main__":
    os.chdir(ROOT)
    unittest.main()
