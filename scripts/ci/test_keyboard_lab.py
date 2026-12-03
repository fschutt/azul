#!/usr/bin/env python3
"""Tests of scripts/ci/keyboard_lab.py: the pure analysis of the keyboard lab (python3 -I scripts/ci/test_keyboard_lab.py)."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import keyboard_lab as kl  # noqa: E402

DUMP = """<?xml version='1.0' encoding='UTF-8' standalone='yes' ?><hierarchy rotation="0">
<node index="0" text="" resource-id="" class="android.view.View" content-desc="" focusable="false" clickable="false" bounds="[0,0][1080,2400]">
<node index="1" text="Full name" class="android.view.View" content-desc="" focusable="false" clickable="false" bounds="[48,1800][400,1850]"/>
<node index="2" text="Full name" class="android.widget.EditText" content-desc="" focusable="true" clickable="true" bounds="[48,1860][1032,1990]"/>
<node index="3" text="" class="android.view.View" content-desc="Password" focusable="true" clickable="true" bounds="[48,2100][1032,2230]"/>
<node index="4" text="Hidden" class="android.view.View" content-desc="" focusable="true" clickable="true" bounds="[0,0][0,0]"/>
</node></hierarchy>"""

IME = """    InsetsSource type=statusBars frame=[0,0][1080,128] visible=true
    InsetsSource type=ime frame=[0,1360][1080,2400] visible=true
    InsetsSource type=navigationBars frame=[0,2274][1080,2400] visible=true"""


class FieldTests(unittest.TestCase):
    def test_the_field_is_the_editable_node_not_the_label_above_it(self):
        self.assertEqual(kl.field_box(DUMP, "Full name"), (48, 1860, 1032, 1990))

    def test_a_name_in_the_content_description_is_found_too(self):
        self.assertEqual(kl.field_box(DUMP, "Password"), (48, 2100, 1032, 2230))

    def test_no_such_name_or_an_empty_box_is_no_field(self):
        self.assertIsNone(kl.field_box(DUMP, "Nothing"))
        self.assertIsNone(kl.field_box(DUMP, "Hidden"), "a node with an empty box is not on the screen")

    def test_the_centre_of_a_box(self):
        self.assertEqual(kl.centre((48, 1860, 1032, 1990)), (540, 1925))


class KeyboardTests(unittest.TestCase):
    def test_the_keyboard_box_is_the_visible_ime_inset(self):
        self.assertEqual(kl.ime_frame(IME), (0, 1360, 1080, 2400))

    def test_a_hidden_or_missing_keyboard_has_no_box(self):
        self.assertIsNone(kl.ime_frame(IME.replace("type=ime frame=[0,1360][1080,2400] visible=true", "type=ime frame=[0,1360][1080,2400] visible=false")))
        self.assertIsNone(kl.ime_frame("InsetsSource type=statusBars frame=[0,0][1080,128] visible=true"))
        self.assertIsNone(kl.ime_frame("InsetsSource type=ime frame=[0,0][0,0] visible=true"), "an inset of no height is no keyboard")

    def test_the_engines_ime_values_are_read_in_order(self):
        log = "\n".join([
            "I RustStdoutStderr: [ 1us] [INFO ] [azul::window] [Android] insets top=128 bottom=126 left=0 right=0 ime=0 (physical px)  (stub.rs:131)",
            "I RustStdoutStderr: [ 2us] [INFO ] [azul::window] [Android] insets top=128 bottom=126 left=0 right=0 ime=312 (physical px)  (stub.rs:131)",
            "I RustStdoutStderr: [ 3us] [INFO ] [azul::window] [Android] insets top=128 bottom=126 left=0 right=0 ime=1040 (physical px)  (stub.rs:131)",
            "I something else ime=9",
        ])
        self.assertEqual(kl.ime_values(log), [0, 312, 1040])


class EngineKeyboardTests(unittest.TestCase):
    def test_the_last_value_the_engine_heard_is_the_keyboard_from_the_screens_bottom_edge(self):
        self.assertEqual(kl.keyboard_from_engine([0, 312, 1040], (1080, 2400)), (0, 1360, 1080, 2400))

    def test_a_keyboard_that_left_again_is_the_last_one_it_was_up_with(self):
        self.assertEqual(kl.keyboard_from_engine([0, 1040, 0], (1080, 2400)), (0, 1360, 1080, 2400))

    def test_no_value_or_no_screen_is_no_keyboard(self):
        self.assertIsNone(kl.keyboard_from_engine([], (1080, 2400)))
        self.assertIsNone(kl.keyboard_from_engine([0, 0], (1080, 2400)))
        self.assertIsNone(kl.keyboard_from_engine([300], (0, 0)))


class FakeDevice:
    """A phone with a page that scrolls under a finger: the field's centre is at `y` on the screen (it moves with a swipe), the accessibility tree
    shows it only while it is on the screen. What `Lab` calls of `q.Android`: `sh`, `swipe`, `settle`, `dims`."""

    def __init__(self, y, width=1080, height=2400, dead_from_x=None, max_y=None):
        self.y, self.dims, self.swipes = y, (width, height), 0
        self.dead_from_x = dead_from_x      # a swipe that starts at or right of this x moves nothing (a margin that is no scroller)
        self.max_y = max_y                  # the page stands at its top: the field cannot go lower than this

    def sh(self, command, timeout=90):
        if not command.startswith("cat "):
            return ""
        if not (0 <= self.y <= self.dims[1]):
            return '<hierarchy><node class="android.view.View" bounds="[0,0][1080,2400]"/></hierarchy>'
        top, bottom = int(self.y) - 65, int(self.y) + 65
        return (f'<hierarchy><node class="android.widget.EditText" content-desc="Full name" text="" focusable="true" '
                f'bounds="[48,{top}][1032,{bottom}]"/></hierarchy>')

    def swipe(self, x1, y1, x2, y2, ms=350):
        self.swipes += 1
        if self.dead_from_x is not None and x1 >= self.dead_from_x:
            return
        self.y += y2 - y1               # the finger moves down: the page moves down with it
        if self.max_y is not None:
            self.y = min(self.y, self.max_y)

    def settle(self, seconds=2.0):
        pass


class LabTests(unittest.TestCase):
    def test_a_start_that_moves_nothing_is_changed_for_the_next_one(self):
        """The first start of the hunt is dead (x >= 0.45 of the width, like a margin that is no scroller): the hunt must find another."""
        dev = FakeDevice(y=3100, dead_from_x=0.45 * 1080)
        box, rounds = kl.Lab(dev, "Full name").put_field_low()
        self.assertIsNotNone(box, "the hunt gave up although the start at 30 % of the width scrolls")
        self.assertTrue(kl.LOW_FROM * 2400 <= kl.centre(box)[1] <= kl.LOW_TO * 2400)

    def test_a_field_of_the_first_screen_of_a_page_at_its_top_is_taken_where_it_is(self):
        dev = FakeDevice(y=0.55 * 2400, max_y=0.55 * 2400)
        box, rounds = kl.Lab(dev, "Full name").put_field_low()
        self.assertIsNotNone(box)
        self.assertLessEqual(rounds, 3)
        self.assertLessEqual(dev.swipes, 3)

    def test_a_failed_hunt_keeps_a_record_of_what_it_saw(self):
        dev = FakeDevice(y=-100000)
        lab = kl.Lab(dev, "Full name")
        lab.put_field_low()
        self.assertEqual(len(lab.hunt), kl.SCROLL_TRIES)
        self.assertEqual(lab.hunt[0]["nodes"], 1)
        self.assertTrue(lab.hunt[0]["moved"])
        self.assertFalse(lab.hunt[1]["moved"], "the page never moves: the record says so")
        self.assertIn("<hierarchy>", lab.last_xml)

    def test_a_field_below_the_fold_is_swiped_into_the_low_band(self):
        dev = FakeDevice(y=3100)
        box, swipes = kl.Lab(dev, "Full name").put_field_low()
        self.assertIsNotNone(box)
        self.assertLessEqual(swipes, 5)
        cy = kl.centre(box)[1]
        self.assertTrue(kl.LOW_FROM * 2400 <= cy <= kl.LOW_TO * 2400, cy)

    def test_a_field_high_on_the_screen_is_swiped_down_into_the_band(self):
        dev = FakeDevice(y=600)
        box, _ = kl.Lab(dev, "Full name").put_field_low()
        self.assertIsNotNone(box)
        self.assertTrue(kl.LOW_FROM * 2400 <= kl.centre(box)[1] <= kl.LOW_TO * 2400)

    def test_a_field_already_low_is_not_swiped(self):
        dev = FakeDevice(y=0.80 * 2400)
        box, swipes = kl.Lab(dev, "Full name").put_field_low()
        self.assertIsNotNone(box)
        self.assertEqual((swipes, dev.swipes), (0, 0))

    def test_a_page_without_the_field_gives_up_after_the_tries(self):
        dev = FakeDevice(y=-100000)
        box, swipes = kl.Lab(dev, "Full name").put_field_low()
        self.assertIsNone(box)
        self.assertEqual(swipes, kl.SCROLL_TRIES)


class FakeAndroid:
    """The whole `q.Android` surface `run` uses, over a fake phone: a tap into the field raises the keyboard, and the page then keeps the field where
    it was (`lifts` False: the state before the fix) or puts it above the keyboard (`lifts` True)."""

    lifts = False

    def __init__(self, run_, package, activity="", serial=""):
        self.y, self.dims, self.kb, self.log = 0.82 * 2400, (1080, 2400), False, []

    def adb(self, *args, timeout=90, binary=False):
        if args[:1] == ("install",):
            return "Performing Streamed Install\nSuccess"
        if args[:1] == ("logcat",) and "-d" in args:
            return "01-01 [Android] insets top=0 bottom=126 left=0 right=0 ime=1040 (physical px)  (x.rs:1)" if self.kb else ""
        return ""

    def sh(self, command, timeout=90):
        if command.startswith("cat "):
            top, bottom = int(self.y) - 65, int(self.y) + 65
            return (f'<hierarchy><node class="android.widget.EditText" content-desc="Full name" text="" focusable="true" '
                    f'bounds="[48,{top}][1032,{bottom}]"/></hierarchy>')
        if "type=ime" in command:
            return "InsetsSource type=ime frame=[0,1360][1080,2400] visible=true" if self.kb else "InsetsSource type=ime frame=[0,2400][1080,2400] visible=false"
        return ""

    def launch(self, cold=False):
        return ""

    def wait_for_front(self, timeout=40):
        return 1.5

    def settle(self, seconds=2.0):
        pass

    def capture(self, name):
        self.log.append(("capture", name))
        return None, 1080, 2400, name

    def swipe(self, x1, y1, x2, y2, ms=350):
        self.y += y2 - y1

    def tap(self, x, y):
        if abs(y - self.y) < 65:
            self.kb = True
            if self.lifts:
                self.y = 1360 - 80          # the page put the field above the keyboard

    def ime_shown(self):
        return self.kb

    def back(self):
        self.kb = False


class FakeRun:
    def __init__(self, out, platform, meta):
        pass


class RunTests(unittest.TestCase):
    def run_lab(self, lifts):
        import json
        import tempfile
        from unittest import mock
        FakeAndroid.lifts = lifts
        with tempfile.TemporaryDirectory() as out, \
                mock.patch.object(kl.q, "Android", FakeAndroid), mock.patch.object(kl.q, "Run", FakeRun), \
                mock.patch.object(kl.fa, "apk_identity", lambda apk: ("com.example.app", ".Main")):
            code = kl.main(["--out", out, "--apk", "app.apk", "--label", "Full name"])
            report = json.loads(open(out + "/keyboard-lab.json").read())
            markdown = open(out + "/keyboard-lab.md").read()
        return code, report, markdown

    def test_a_page_that_leaves_the_field_under_the_keyboard_is_the_finding(self):
        code, report, markdown = self.run_lab(lifts=False)
        self.assertEqual(code, 3)
        self.assertFalse(report["field_above_keyboard"])
        self.assertEqual(report["keyboard_box"], [0, 1360, 1080, 2400])
        self.assertEqual(report["keyboard_box_from"], "the window system's IME inset")
        self.assertIn("UNDER", report["verdict"])
        self.assertEqual(report["engine_heard_ime"], [1040])
        self.assertIn("NOT above the keyboard", markdown)

    def test_a_page_that_lifts_the_field_passes(self):
        code, report, markdown = self.run_lab(lifts=True)
        self.assertEqual(code, 0)
        self.assertTrue(report["field_above_keyboard"], report["verdict"])
        self.assertIn("ABOVE the keyboard", markdown)


class PlanTests(unittest.TestCase):
    def test_a_field_in_the_low_band_needs_no_swipe(self):
        self.assertEqual(kl.swipe_for(0.80 * 2400, 2400), 0)

    def test_a_field_high_on_the_screen_is_swiped_down_to_the_band_and_one_below_it_up(self):
        down = kl.swipe_for(1000, 2400)
        self.assertGreater(down, 0)
        self.assertAlmostEqual(1000 + down, kl.BAND * 2400, delta=1)
        up = kl.swipe_for(2300, 2400)
        self.assertLess(up, 0)
        self.assertAlmostEqual(2300 + up, kl.BAND * 2400, delta=1)


class VerdictTests(unittest.TestCase):
    def test_a_field_ending_above_the_keyboard_is_above_it(self):
        ok, text = kl.verdict((48, 1000, 1032, 1130), (0, 1360, 1080, 2400))
        self.assertTrue(ok, text)

    def test_a_field_under_the_keyboard_says_how_much_of_it_is_covered(self):
        ok, text = kl.verdict((48, 1860, 1032, 1990), (0, 1360, 1080, 2400))
        self.assertFalse(ok)
        self.assertIn("630 px", text)

    def test_no_keyboard_and_no_field_are_no_verdict_in_favour(self):
        self.assertFalse(kl.verdict((0, 0, 1, 1), None)[0])
        self.assertFalse(kl.verdict(None, (0, 1360, 1080, 2400))[0])


if __name__ == "__main__":
    unittest.main()
