#!/usr/bin/env python3
"""Tests of scripts/ci/android_tap_probe.py (python3 -I scripts/ci/test_android_tap_probe.py): its pure parts, and the whole flow against a fake phone."""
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
        self.assertIsNone(p.swipe_for(H * 0.36, W, H))
        self.assertIsNone(p.swipe_for(H * 0.79, W, H))

    def test_a_node_under_the_pages_header_is_not_in_the_band(self):
        # the header (title, mode and theme rows) covers the top of the screen: a tap there presses the header
        self.assertIsNotNone(p.swipe_for(H * 0.20, W, H))
        self.assertIsNotNone(p.swipe_for(H * 0.90, W, H), "and the strip above the navigation bar")

    def test_a_node_below_the_band_is_dragged_up_and_one_above_it_down(self):
        x1, y1, x2, y2, ms = p.swipe_for(2300, W, H)
        self.assertEqual(x1, x2)
        self.assertGreater(y1, y2, "the finger moves up: the page scrolls forward")
        x1, y1, x2, y2, ms = p.swipe_for(100, W, H)
        self.assertLess(y1, y2, "the finger moves down: the page scrolls back")
        self.assertGreaterEqual(ms, 500, "slow enough not to fling the node past the band")

    def test_a_swipe_stays_on_the_screen_in_both_orientations(self):
        for w, h in ((1080, 2400), (2400, 1080)):
            for y in (None, h * 0.95, h * 0.02, h * 6):
                x1, y1, x2, y2, _ms = p.swipe_for(y, w, h)
                for x_, y_ in ((x1, y1), (x2, y2)):
                    self.assertTrue(0 < x_ < w and 0 < y_ < h, f"{(x_, y_)} on {w}x{h}")

    def test_a_node_nobody_knows_is_somewhere_further_down(self):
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


def answer(*nodes):
    """The debug server's get_accessibility_tree answer for nodes (name, hidden, box)."""
    return {"status": "ok", "data": {"value": {"nodes": [{"name": n, "hidden": h, "bounds": list(b), "role": "Button"} for n, h, b in nodes]}}}


class TreeTests(unittest.TestCase):
    NODES = p.tree_nodes(answer(
        ("Open popover", False, (40, 1580, 400, 1700)),
        ("Open popover (hidden twin)", True, (40, 100, 400, 200)),
        ("Rename file…", False, (40, 9000, 400, 9120)),
        ("", False, (0, 0, 1080, 2400)),
    ))

    def test_the_tree_is_read_as_name_hidden_box(self):
        self.assertEqual(self.NODES[0], ("Open popover", False, (40.0, 1580.0, 400.0, 1700.0)))
        self.assertEqual(len(self.NODES), 4)

    def test_nodes_without_a_box_and_an_answer_without_a_tree_are_skipped(self):
        self.assertEqual(p.tree_nodes({"data": {"value": {"nodes": [{"name": "x"}, {"name": "y", "bounds": [1, 2]}]}}}), [])
        self.assertEqual(p.tree_nodes({"status": "error"}), [])
        self.assertEqual(p.tree_nodes(None), [])

    def test_a_named_node_is_found_with_its_centre_in_device_px(self):
        self.assertEqual(p.find_in_tree(self.NODES, p.POPOVER_BUTTON), ("Open popover", 220, 1640))

    def test_a_hidden_node_is_not_there(self):
        self.assertIsNone(p.find_in_tree(self.NODES, ("hidden twin",)))

    def test_a_node_scrolled_out_of_the_window_counts_only_without_a_window(self):
        self.assertEqual(p.find_in_tree(self.NODES, p.RENAME_BUTTON), ("Rename file…", 220, 9060), "where to swipe to")
        self.assertIsNone(p.find_in_tree(self.NODES, p.RENAME_BUTTON, (W, H)), "not on the screen")
        self.assertIsNotNone(p.find_in_tree(self.NODES, p.POPOVER_BUTTON, (W, H)))

    def test_the_exact_name_comes_before_a_substring(self):
        nodes = p.tree_nodes(answer(("Rename file…", False, (0, 10, 100, 50)), ("Rename", False, (0, 60, 100, 100))))
        self.assertEqual(p.find_in_tree(nodes, ("Rename",))[0], "Rename")


class ValueAndDiagnosisTests(unittest.TestCase):
    def test_the_text_run_inside_a_control_names_it_too(self):
        # the button has no name of its own, the text run in it carries the words as its value
        tree = {"data": {"value": {"nodes": [
            {"name": "", "value": "Open popover", "bounds": [40, 1580, 400, 1700], "hidden": False},
            {"name": "Rename file…", "value": "Rename file…", "bounds": [40, 1800, 400, 1900], "hidden": False},
        ]}}}
        nodes = p.tree_nodes(tree)
        self.assertEqual(p.find_in_tree(nodes, p.POPOVER_BUTTON), ("Open popover", 220, 1640))
        self.assertEqual([n[0] for n in nodes].count("Rename file…"), 1, "name and value alike: one row")

    def test_the_diagnosis_says_what_both_witnesses_hold(self):
        nodes = p.tree_nodes(answer(("OPEN POPOVER", False, (0, 0, 10, 10)), ("Mode", False, (0, 20, 10, 30)), ("x", True, (0, 40, 10, 50))))
        line = p.diagnosis(nodes, '<node text="Popover" bounds="[0,0][10,10]"/>', p.POPOVER_BUTTON)
        self.assertIn("tree 3 rows, 3 named, 1 hidden", line)
        self.assertIn("['OPEN POPOVER']", line, "case does not matter")
        self.assertIn("['Popover']", line.split("; dump", 1)[1], "the dump's label holds 'popover' too")

    def test_a_dump_that_is_empty_is_said_so(self):
        line = p.diagnosis([], "", p.RENAME_BUTTON)
        self.assertIn("tree 0 rows", line)
        self.assertIn("dump 0 bytes, 0 labels", line)


class ClassifyTests(unittest.TestCase):
    def test_engine_and_screen_agreeing_is_open(self):
        self.assertEqual(p.classify(1, 1, True)[0], "open")

    def test_open_in_the_engine_but_not_on_the_screen_is_the_paint_candidate(self):
        self.assertEqual(p.classify(1, 1, False)[0], "C")

    def test_open_at_first_and_closed_later_is_a_dismiss_after_the_tap(self):
        self.assertEqual(p.classify(1, 0, False)[0], "B-late")

    def test_never_seen_open_is_the_tap_that_did_not_arrive_or_one_pass_open_close(self):
        self.assertEqual(p.classify(0, 0, False)[0], "A/B")

    def test_opened_after_the_first_look_is_open_when_the_screen_shows_it(self):
        self.assertEqual(p.classify(0, 1, True)[0], "open")
        self.assertEqual(p.classify(0, 2, False)[0], "C")

    def test_no_answer_is_a_question_mark_not_a_verdict(self):
        self.assertEqual(p.classify(None, 1, True)[0], "?")
        self.assertEqual(p.classify(1, None, True)[0], "?")


class WitnessTests(unittest.TestCase):
    def test_a_text_that_appears_after_the_tap_is_shown(self):
        self.assertTrue(p.shown_after(False, True, 0.0))

    def test_no_new_text_and_no_new_picture_is_not_shown(self):
        self.assertFalse(p.shown_after(False, False, 0.0))

    def test_a_text_that_is_there_before_the_tap_proves_nothing_the_picture_decides(self):
        self.assertFalse(p.shown_after(True, True, 0.0), "the text is there closed too and the picture did not change")
        self.assertTrue(p.shown_after(True, True, 0.30), "the picture changed")
        self.assertFalse(p.shown_after(True, True, None), "no picture, no witness")

    def test_a_closed_popup_is_out_of_the_screen_or_the_picture_changed(self):
        self.assertTrue(p.gone_after(False, 0.0))
        self.assertFalse(p.gone_after(True, 0.0))
        self.assertTrue(p.gone_after(True, 0.30), "the text stays on this page; the picture says it closed")


class AnswerTests(unittest.TestCase):
    def test_the_count_is_read_wherever_the_server_nests_it(self):
        two = [{"shown": "overlay"}, {"shown": "overlay"}]
        self.assertEqual(p.popup_count({"status": "ok", "data": {"popup_count": 2, "popups": two}}), 2)
        self.assertEqual(p.popup_count({"popup_count": 0, "popups": []}), 0)

    def test_a_popup_that_is_always_open_is_not_what_a_tap_opened(self):
        # AzWidgets' 'Tools' panel is an inline popup the whole time: popup_count 1 at the start, nothing opened by any tap
        tools = {"status": "ok", "data": {"popup_count": 1, "popups": [{"shown": "inline", "title": "Tools"}]}}
        self.assertEqual(p.popup_count(tools), 0)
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


class DebugLogTests(unittest.TestCase):
    ANSWER = {"status": "ok", "data": {"logs": [
        {"timestamp_us": 10, "level": "Debug", "category": "Input", "message": "[Android] motion Down at (10.0, 20.0) -> DoNothing"},
        {"timestamp_us": 11, "level": "Debug", "category": "Layout", "message": "4 nodes laid out"},
        {"timestamp_us": 12, "level": "Debug", "category": "Window", "message": "[transient] the parent dismissed its popups (press=true)"},
        {"timestamp_us": 13, "level": "Info", "category": "Callbacks", "message": "on_click ran"},
        "not a record",
    ]}}

    def test_the_lines_about_touches_callbacks_and_popups_are_kept_in_order(self):
        lines = p.debug_log_lines(self.ANSWER)
        self.assertEqual([l.split(" ", 1)[0] for l in lines], ["10", "12", "13"])
        self.assertIn("[Android] motion", lines[0])

    def test_no_answer_and_no_logs_are_no_lines(self):
        self.assertEqual(p.debug_log_lines({}), [])
        self.assertEqual(p.debug_log_lines(None), [])
        self.assertEqual(p.debug_log_lines({"data": {"logs": "x"}}), [])

    def test_only_the_newest_lines_up_to_the_limit_are_kept(self):
        many = {"data": {"logs": [{"timestamp_us": i, "level": "Debug", "category": "Input", "message": "motion"} for i in range(500)]}}
        lines = p.debug_log_lines(many, limit=50)
        self.assertEqual(len(lines), 50)
        self.assertTrue(lines[-1].startswith("499 "))


class FakePhone:
    """A phone whose AzWidgets page has the Popover and the Rename dialog and obeys what the test says about real taps (`opens`: the controls whose
    tap opens something). It answers what the probe asks: the debug server (`op`, `ready`), uiautomator (`sh`), taps, swipes, BACK, pictures.
    `blind`: uiautomator dumps nothing (an app that redraws all the time); `text_always_there`: the popover's text is in the tree closed too."""

    def __init__(self, opens=("popover", "rename"), blind=False, text_always_there=False, engine_scroll=True):
        self.opens, self.blind, self.text_always_there = opens, blind, text_always_there
        self.engine_scroll = engine_scroll
        self.engine_scrolls = 0
        self.open = None
        self.scroll = 0
        self.keyboard = False
        self.taps = []

    # the fakes of q.Android and Server
    def adb(self, *args, **_kw):
        return "Success" if args[:1] == ("install",) else ""

    def sh(self, command, **_kw):
        if command.startswith("pidof"):
            return "4242"
        if command.startswith("cat /sdcard/tap-probe-ui.xml"):
            return "" if self.blind else self.xml()
        return ""

    def open_debug_port(self, _port):
        pass

    def launch(self, cold=False):
        self.open, self.scroll = None, 0

    def swipe(self, _x1, y1, _x2, y2, _ms=350):
        self.scroll += 1 if y1 > y2 else -1

    def tap(self, x, y):
        self.taps.append((x, y))
        label = {1640: "popover", 1850: "rename", 1520: "outside"}.get(y)
        if label == "outside":
            self.open = None
        elif label in self.opens:
            self.open = label
            self.keyboard = label == "rename"

    def back(self):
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
        if op == "get_accessibility_tree":
            return answer(*self.nodes())
        if op == "scroll_into_view":
            self.engine_scrolls += 1
            self.scroll = max(self.scroll, 2) if self.engine_scroll else self.scroll
            return {"status": "ok"}
        return {}

    def ready(self, _seconds):
        return 2.0, {"status": "ok"}

    # the page: in view after two swipes (before that it is far below); an open popup adds its text
    def nodes(self):
        far = 0 if self.scroll >= 2 else 10000
        nodes = [("Popover (click outside, Escape or × closes it)", False, (40, 1500 + far, 1040, 1540 + far)),
                 ("Open popover", False, (40, 1580 + far, 400, 1700 + far)),
                 ("Rename file…", False, (40, 1800 + far, 400, 1900 + far))]
        if self.open == "popover" or self.text_always_there:
            hidden = self.open != "popover" and not self.text_always_there
            nodes.append(("A non-modal dialog below its button.", hidden, (40, 1710, 1040, 1790)))
        if self.open == "rename":
            nodes.append(("Rename “report.pdf”", False, (80, 900, 1000, 980)))
        return nodes

    def xml(self):
        return "".join(f'<node text="{n}" bounds="[{int(b[0])},{int(b[1])}][{int(b[2])},{int(b[3])}]"/>' for n, hidden, b in self.nodes() if not hidden and 0 < b[1] < 2400)


class WholeRunTests(unittest.TestCase):
    def run_probe(self, phone):
        with tempfile.TemporaryDirectory() as tmp:
            saved = (p.q.Android, p.Server, p.package_and_activity, p.time.sleep)
            p.q.Android = lambda run, pkg, act, serial: phone
            p.Server = lambda port: phone
            p.package_and_activity = lambda apk: ("com.azul.AzWidgets", "")
            p.time.sleep = lambda _s: None
            try:
                with contextlib.redirect_stdout(io.StringIO()):
                    code = p.main(["--out", tmp, "--apk", "x.apk", "--tag", "portrait"])
            finally:
                p.q.Android, p.Server, p.package_and_activity, p.time.sleep = saved
            steps = json.loads((Path(tmp) / "steps.json").read_text(encoding="utf-8"))
            popups = json.loads((Path(tmp) / "popups.json").read_text(encoding="utf-8"))
        self.assertEqual(code, 0, "a probe's answer is a result, not a failure")
        return {s["step"]: s for s in steps}, popups

    ALL = ("find-popover-button", "popover-opens-on-a-real-tap", "a-real-tap-outside-closes-it", "back-closes-the-popover",
           "find-rename-button", "dialog-opens-on-a-real-tap", "back-closes-the-dialog")

    def test_a_phone_that_opens_both_on_a_tap_passes_every_step(self):
        steps, popups = self.run_probe(FakePhone())
        for name in self.ALL:
            self.assertTrue(steps[name]["ok"], f"{name}: {steps[name]['note']}")
        self.assertIn("the first BACK took the keyboard down, the second closed it", steps["back-closes-the-dialog"]["note"])
        self.assertEqual(p.popup_count(popups["popover-button-tapped"]), 1, "the always-open 'Tools' panel is not counted")
        self.assertEqual(p.popup_count(popups["popover-before-the-tap"]), 0)

    def test_the_tree_is_enough_when_uiautomator_sees_nothing(self):
        steps, _popups = self.run_probe(FakePhone(blind=True))
        for name in self.ALL:
            self.assertTrue(steps[name]["ok"], f"{name}: {steps[name]['note']}")
        self.assertIn("engine tree yes", steps["popover-opens-on-a-real-tap"]["note"])

    def test_a_text_that_is_in_the_tree_closed_too_is_judged_by_the_picture(self):
        steps, _popups = self.run_probe(FakePhone(text_always_there=True))
        self.assertTrue(steps["popover-opens-on-a-real-tap"]["ok"], steps["popover-opens-on-a-real-tap"]["note"])
        self.assertIn("the picture is the witness", steps["popover-opens-on-a-real-tap"]["note"])

    def test_a_phone_where_a_tap_opens_nothing_says_a_or_b_and_does_not_go_on(self):
        steps, _popups = self.run_probe(FakePhone(opens=()))
        self.assertFalse(steps["popover-opens-on-a-real-tap"]["ok"])
        self.assertIn("A/B", steps["popover-opens-on-a-real-tap"]["note"])
        self.assertNotIn("a-real-tap-outside-closes-it", steps, "nothing to close")
        self.assertIn("A/B", steps["dialog-opens-on-a-real-tap"]["note"])

    def test_the_engine_moves_the_page_to_the_control_before_any_finger_swipe(self):
        phone = FakePhone()
        steps, _popups = self.run_probe(phone)
        self.assertGreaterEqual(phone.engine_scrolls, 2, "once per control")
        self.assertTrue(steps["find-popover-button"]["ok"])

    def test_a_phone_that_ignores_the_engines_scroll_still_gets_the_swipes(self):
        phone = FakePhone(engine_scroll=False)
        steps, _popups = self.run_probe(phone)
        for name in self.ALL:
            self.assertTrue(steps[name]["ok"], f"{name}: {steps[name]['note']}")

    def test_a_page_the_swipes_never_bring_the_control_to_says_so_and_says_why(self):
        phone = FakePhone()
        phone.nodes = lambda: [("Overlays", False, (0, 100, 1080, 160))]
        steps, _popups = self.run_probe(phone)
        self.assertFalse(steps["find-popover-button"]["ok"])
        self.assertIn("24 real swipes", steps["find-popover-button"]["note"])
        self.assertIn("tree 1 rows, 1 named", steps["find-popover-button"]["note"], "the diagnosis is in the step")


if __name__ == "__main__":
    unittest.main()
