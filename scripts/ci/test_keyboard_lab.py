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
