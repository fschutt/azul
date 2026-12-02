#!/usr/bin/env python3
"""Tests of the pure parts of scripts/ci/android_tap_probe.py (python3 -I scripts/ci/test_android_tap_probe.py)."""
import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import android_tap_probe as p  # noqa: E402

W, H = 1080, 2400

PAGE = (
    '<node text="Popover (click outside, Escape or × closes it)" bounds="[40,1500][1040,1560]"/>'
    '<node text="Open popover" bounds="[40,1580][400,1700]"/>'
    '<node text="Rename file…" bounds="[40,2000][400,2120]"/>'
)
DIALOG = (
    '<node text="Rename “report.pdf”" bounds="[80,900][1000,980]"/>'
    '<node text="Rename" bounds="[600,1300][1000,1400]"/>'
    '<node text="Cancel" bounds="[100,1300][500,1400]"/>'
)


class SwipeTests(unittest.TestCase):
    def test_a_node_in_the_band_needs_no_swipe(self):
        self.assertIsNone(p.swipe_for(1200, W, H))
        self.assertIsNone(p.swipe_for(H * 0.15, W, H))
        self.assertIsNone(p.swipe_for(H * 0.85, W, H))

    def test_a_node_below_the_band_is_dragged_up_and_one_above_it_down(self):
        x1, y1, x2, y2, ms = p.swipe_for(2300, W, H)
        self.assertEqual(x1, x2)
        self.assertGreater(y1, y2, "the finger moves up: the page scrolls forward")
        x1, y1, x2, y2, ms = p.swipe_for(100, W, H)
        self.assertLess(y1, y2, "the finger moves down: the page scrolls back")
        self.assertGreaterEqual(ms, 500, "slow enough not to fling the node past the band")

    def test_a_swipe_stays_on_the_screen_in_both_orientations(self):
        for w, h in ((1080, 2400), (2400, 1080)):
            for y in (None, h * 0.95, h * 0.02):
                x1, y1, x2, y2, _ms = p.swipe_for(y, w, h)
                for x_, y_ in ((x1, y1), (x2, y2)):
                    self.assertTrue(0 < x_ < w and 0 < y_ < h, f"{(x_, y_)} on {w}x{h}")

    def test_a_node_the_dump_does_not_show_is_somewhere_further_down(self):
        _x1, y1, _x2, y2, _ms = p.swipe_for(None, W, H)
        self.assertGreater(y1, y2)

    def test_a_farther_node_gets_a_longer_but_capped_drag(self):
        near = p.swipe_for(H * 0.90, W, H)
        far = p.swipe_for(H * 5, W, H)
        self.assertGreater(near[1] - near[3], 0)
        self.assertLessEqual(far[1] - far[3], H * 0.40 + 1)


class DumpTests(unittest.TestCase):
    def test_the_popover_button_is_found_by_its_label(self):
        label, x, y = p.find_label(PAGE, p.POPOVER_BUTTON)
        self.assertEqual((label, x, y), ("Open popover", 220, 1640))

    def test_the_label_above_the_popover_is_a_place_to_tap_outside_it(self):
        label, _x, y = p.find_label(PAGE, p.POPOVER_LABEL)
        self.assertTrue(label.startswith("Popover (click outside"))
        self.assertLess(y, p.find_label(PAGE, p.POPOVER_BUTTON)[2], "above the button")

    def test_the_rename_button_is_not_the_dialog_and_the_dialog_is_not_the_button(self):
        self.assertTrue(p.has_label(PAGE, p.RENAME_BUTTON))
        self.assertFalse(p.has_label(PAGE, p.RENAME_TITLE), "the closed page has the invoker's label, not the dialog's title")
        self.assertTrue(p.has_label(DIALOG, p.RENAME_TITLE))
        self.assertFalse(p.has_label(DIALOG, p.RENAME_BUTTON))

    def test_the_popovers_text_is_in_the_dump_only_while_it_is_open(self):
        self.assertFalse(p.has_label(PAGE, p.POPOVER_BODY))
        self.assertTrue(p.has_label(PAGE + '<node text="A non-modal dialog below its button." bounds="[40,1710][1040,1790]"/>', p.POPOVER_BODY))


class ClassifyTests(unittest.TestCase):
    def test_engine_and_screen_agreeing_is_open(self):
        self.assertEqual(p.classify(1, 1, True)[0], "open")

    def test_open_in_the_engine_but_not_on_the_screen_is_the_paint_candidate(self):
        self.assertEqual(p.classify(1, 1, False)[0], "C")

    def test_open_at_first_and_closed_later_is_a_dismiss_after_the_tap(self):
        self.assertEqual(p.classify(1, 0, False)[0], "B-late")

    def test_never_seen_open_is_the_tap_that_did_not_arrive_or_one_pass_open_close(self):
        self.assertEqual(p.classify(0, 0, False)[0], "A/B")

    def test_opened_after_the_first_look_is_late(self):
        self.assertEqual(p.classify(0, 1, True)[0], "open", "it is open when the screen shows it")
        self.assertEqual(p.classify(0, 2, False)[0], "C")

    def test_no_answer_is_a_question_mark_not_a_verdict(self):
        self.assertEqual(p.classify(None, 1, True)[0], "?")
        self.assertEqual(p.classify(1, None, True)[0], "?")


class WitnessTests(unittest.TestCase):
    OPEN = '<node text="A non-modal dialog below its button." bounds="[40,1710][1040,1790]"/>'

    def test_a_text_that_appears_in_the_dump_after_the_tap_is_shown(self):
        self.assertTrue(p.shown_after(PAGE, PAGE + self.OPEN, p.POPOVER_BODY, 0.0))

    def test_no_new_text_and_no_new_picture_is_not_shown(self):
        self.assertFalse(p.shown_after(PAGE, PAGE, p.POPOVER_BODY, 0.0))

    def test_a_text_that_is_in_the_dump_before_the_tap_proves_nothing_the_picture_decides(self):
        both = PAGE + self.OPEN
        self.assertFalse(p.shown_after(both, both, p.POPOVER_BODY, 0.0), "the dump has it closed too and the picture did not change")
        self.assertTrue(p.shown_after(both, both, p.POPOVER_BODY, 0.30), "the picture changed")
        self.assertFalse(p.shown_after(both, both, p.POPOVER_BODY, None), "no picture, no witness")

    def test_a_closed_popup_is_out_of_the_dump_or_the_picture_changed(self):
        self.assertTrue(p.gone_after(PAGE, p.POPOVER_BODY, 0.0))
        self.assertFalse(p.gone_after(PAGE + self.OPEN, p.POPOVER_BODY, 0.0))
        self.assertTrue(p.gone_after(PAGE + self.OPEN, p.POPOVER_BODY, 0.30), "the text stays in the dump of this page; the picture says it closed")


class AnswerTests(unittest.TestCase):
    def test_the_count_is_read_wherever_the_server_nests_it(self):
        two = [{"shown": "overlay"}, {"shown": "overlay"}]
        self.assertEqual(p.popup_count({"status": "ok", "data": {"popup_count": 2, "popups": two}}), 2)
        self.assertEqual(p.popup_count({"popup_count": 0, "popups": []}), 0)

    def test_a_popup_that_is_always_open_is_not_what_a_tap_opened(self):
        # AzWidgets' 'Tools' panel is an inline popup the whole time: popup_count 1 at the start, nothing opened by any tap
        answer = {"status": "ok", "data": {"popup_count": 1, "popups": [{"shown": "inline", "title": "Tools"}]}}
        self.assertEqual(p.popup_count(answer), 0)
        both = {"data": {"popup_count": 2, "popups": [{"shown": "inline"}, {"shown": "overlay"}]}}
        self.assertEqual(p.popup_count(both), 1)

    def test_an_answer_without_a_list_falls_back_to_the_number(self):
        self.assertEqual(p.popup_count({"popup_count": 3}), 3)

    def test_no_answer_is_none_not_zero(self):
        self.assertIsNone(p.popup_count({"status": "error"}))
        self.assertIsNone(p.popup_count({"error": "refused"}))
        self.assertIsNone(p.popup_count(None))

    def test_the_engine_lines_are_the_ones_about_touches_and_popups(self):
        log = "\n".join([
            "12-02 10:00:00.000 1 1 D azul: [Android] motion Down at (10.0, 20.0) -> DoNothing",
            "12-02 10:00:00.001 1 1 D azul: [layout] 4 nodes",
            "12-02 10:00:00.002 1 1 D azul: [transient] the parent dismissed its popups (press=true escape=false deactivation=false)",
        ])
        lines = p.engine_lines(log)
        self.assertEqual(len(lines), 2)
        self.assertIn("motion", lines[0])
        self.assertIn("dismissed", lines[1])


class FakePhone:
    """A phone whose AzWidgets page has the Popover and the Rename dialog and obeys what the test says about real taps (`opens`: the controls whose
    tap opens something; `dismisses`: a popup that closes again on its own after a tap). Only what the probe calls."""

    def __init__(self, opens=("popover", "rename"), dismisses=False):
        self.opens, self.dismisses = opens, dismisses
        self.open = None
        self.scroll = 0
        self.taps = []
        self.backs = 0
        self.keyboard = False

    # the fakes of q.Android and Server
    def adb(self, *args, **_kw):
        return "Success" if args[:1] == ("install",) else ""

    def sh(self, command, **_kw):
        return "4242" if command.startswith("pidof") else ""

    def launch(self, cold=False):
        self.open, self.scroll = None, 0

    def swipe(self, _x1, y1, _x2, y2, _ms=350):
        self.scroll += 1 if y1 > y2 else -1

    def tap(self, x, y):
        self.taps.append((x, y))
        label = {1640: "popover", 2040: "rename", 1520: "outside"}.get(y)
        if label == "outside":
            self.open = None
        elif label in self.opens:
            self.open = label
            self.keyboard = label == "rename"

    def back(self):
        self.backs += 1
        if self.keyboard:
            self.keyboard = False
        else:
            self.open = None

    def capture(self, name):
        sig = [200] * 300 if self.open is None else [30] * 300
        return sig, 1080, 2400, f"01-{name}.png"

    def op(self, op, timeout=0, **_kw):
        if op == "list_popups":
            popups = [{"shown": "inline", "title": "Tools"}] + ([] if self.open is None else [{"shown": "overlay", "title": self.open}])
            return {"status": "ok", "data": {"popup_count": len(popups), "popups": popups}}
        return {}

    def ready(self, _seconds):
        return 2.0, {"status": "ok"}

    # the dump: the page scrolls into view after two swipes; an open popup adds its text
    def dump(self, _dev, _out, _name):
        if self.scroll < 2:
            return '<node text="Overlays" bounds="[0,100][1080,160]"/>'
        page = ('<node text="Popover (click outside, Escape or × closes it)" bounds="[40,1500][1040,1540]"/>'
                '<node text="Open popover" bounds="[40,1580][400,1700]"/>'
                '<node text="Rename file…" bounds="[40,1980][400,2100]"/>')
        if self.open == "popover":
            page += '<node text="A non-modal dialog below its button." bounds="[40,1710][1040,1790]"/>'
        if self.open == "rename":
            page += '<node text="Rename “report.pdf”" bounds="[80,900][1000,980]"/><node text="Cancel" bounds="[100,1300][500,1400]"/>'
        return page


class WholeRunTests(unittest.TestCase):
    def run_probe(self, phone):
        sleeps = []
        with tempfile.TemporaryDirectory() as tmp:
            saved = (p.q.Android, p.Server, p.dump_ui, p.package_and_activity, p.time.sleep)
            p.q.Android = lambda run, pkg, act, serial: phone
            p.Server = lambda port: phone
            p.dump_ui = phone.dump
            p.package_and_activity = lambda apk: ("com.azul.AzWidgets", "")
            p.time.sleep = sleeps.append
            try:
                with contextlib.redirect_stdout(io.StringIO()):
                    code = p.main(["--out", tmp, "--apk", "x.apk", "--tag", "portrait"])
            finally:
                p.q.Android, p.Server, p.dump_ui, p.package_and_activity, p.time.sleep = saved
            steps = json.loads((Path(tmp) / "steps.json").read_text(encoding="utf-8"))
            popups = json.loads((Path(tmp) / "popups.json").read_text(encoding="utf-8"))
        self.assertEqual(code, 0, "a probe's answer is a result, not a failure")
        return {s["step"]: s for s in steps}, popups

    def test_a_phone_that_opens_both_on_a_tap_passes_every_step(self):
        steps, popups = self.run_probe(FakePhone())
        for name in ("find-popover-button", "popover-opens-on-a-real-tap", "a-real-tap-outside-closes-it", "back-closes-the-popover",
                     "find-rename-button", "dialog-opens-on-a-real-tap", "back-closes-the-dialog"):
            self.assertTrue(steps[name]["ok"], f"{name}: {steps[name]['note']}")
        self.assertIn("the first BACK took the keyboard down, the second closed it", steps["back-closes-the-dialog"]["note"])
        self.assertEqual(p.popup_count(popups["popover-button-tapped"]), 1, "the always-open 'Tools' panel is not counted")
        self.assertEqual(p.popup_count(popups["popover-before-the-tap"]), 0)

    def test_a_phone_where_a_tap_opens_nothing_says_a_or_b_and_does_not_go_on(self):
        steps, _popups = self.run_probe(FakePhone(opens=()))
        self.assertFalse(steps["popover-opens-on-a-real-tap"]["ok"])
        self.assertIn("A/B", steps["popover-opens-on-a-real-tap"]["note"])
        self.assertNotIn("a-real-tap-outside-closes-it", steps, "nothing to close")
        self.assertIn("A/B", steps["dialog-opens-on-a-real-tap"]["note"])

    def test_a_page_the_swipes_never_bring_the_control_to_says_so(self):
        phone = FakePhone()
        phone.dump = lambda _dev, _out, _name: '<node text="Overlays" bounds="[0,100][1080,160]"/>'
        steps, _popups = self.run_probe(phone)
        self.assertFalse(steps["find-popover-button"]["ok"])
        self.assertIn("24 real swipes", steps["find-popover-button"]["note"])


if __name__ == "__main__":
    unittest.main()
