#!/usr/bin/env python3
"""Tests of scripts/ci/layout_audit.py: pure functions on small dumps (python3 -I scripts/ci/test_layout_audit.py)."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import layout_audit as la  # noqa: E402
import audit_compare as ac  # noqa: E402

SCALE = 2.625

# what `dumpsys window | grep ...` printed on the API 34 emulator (the app's bounds are the screen without the bars)
WINDOW_DUMP = """\
  overrideConfig={1.0 310mcc260mnc [en_US] ldltr sw411dp w411dp h818dp 420dpi nrml long port finger qwerty/v/v -nav/h winConfig={ mBounds=Rect(0, 0 - 1080, 2400) mAppBounds=Rect(0, 128 - 1080, 2274) mMaxBounds=Rect(0, 0 - 1080, 2400) mDisplayRotation=ROTATION_0 mWindowingMode=fullscreen} as.3 s.977 fontWeightAdjustment=0}
      overrideConfig={0.0 ?mcc0mnc winConfig={ mBounds=Rect(0, 0 - 0, 0) mAppBounds=null mMaxBounds=Rect(0, 0 - 0, 0) mDisplayRotation=undefined} ?fontWeightAdjustment}
      InsetsSource id=3 type=statusBars frame=[0,0][1080,128] visible=true flags=
      InsetsSource id=4 type=navigationBars frame=[0,2274][1080,2400] visible=true flags=
      InsetsSource id=5 type=ime frame=[0,2400][1080,2400] visible=false flags=
      InsetsSource id=6 type=displayCutout frame=[0,0][0,0] visible=true flags=
"""


def node(i, tag, x, y, w, h, node_id=None, ident=None, classes=()):
    return {"node_id": i if node_id is None else node_id, "tag": tag, "id": ident, "classes": list(classes), "rect": {"x": x, "y": y, "width": w, "height": h}}


def a11y(i, dom, role, name, x, y, w, h, clickable=False, parent=None, clips=False, hidden=False, disabled=False):
    return {"id": i, "node_id": dom, "dom_id": 0, "role": role, "name": name, "clickable": clickable, "focusable": clickable, "hidden": hidden,
            "disabled": disabled, "clips_children": clips, "parent": parent, "children": [],
            "bounds": [x * SCALE, y * SCALE, (x + w) * SCALE, (y + h) * SCALE]}


def answer(nodes):
    return {"status": "ok", "data": {"type": "x", "value": {"nodes": nodes}}}


STATE = {"status": "ok", "window_state": {"logical_width": 411.4, "logical_height": 914.3, "hidpi_factor": SCALE}}


class BarsTests(unittest.TestCase):
    def test_the_inset_sources_are_the_bands_and_the_zero_ones_are_not(self):
        got = la.parse_system_bars(WINDOW_DUMP)
        self.assertEqual(got["screen"], (1080, 2400))
        self.assertEqual(got["app"], (0, 128, 1080, 2274))
        self.assertEqual([(b["name"], b["rect"]) for b in got["bands"]],
                         [("statusBars", (0, 0, 1080, 128)), ("navigationBars", (0, 2274, 1080, 2400))])   # the cutout is empty, the ime is not visible

    def test_without_inset_sources_the_bands_are_what_lies_outside_the_app_bounds(self):
        got = la.parse_system_bars("  winConfig={ mBounds=Rect(0, 0 - 1080, 2400) mAppBounds=Rect(0, 128 - 1080, 2274) mMaxBounds=Rect(0, 0 - 1080, 2400) }")
        self.assertEqual([(b["name"], b["rect"]) for b in got["bands"]], [("top", (0, 0, 1080, 128)), ("bottom", (0, 2274, 1080, 2400))])

    def test_a_dump_without_anything_gives_no_bands(self):
        self.assertEqual(la.parse_system_bars("")["bands"], [])


# the Pixel 6 emulator in landscape (WP-E1, 2026-11-28): 2400 x 1080, the display cutout is a 128 px band at the left and the system puts the window (2272 px wide) beside it
LETTERBOX_DUMP = """\
  overrideConfig={1.0 winConfig={ mBounds=Rect(128, 0 - 2400, 1080) mAppBounds=Rect(128, 0 - 2400, 1080) mMaxBounds=Rect(0, 0 - 2400, 1080) }
      InsetsSource id=3 type=statusBars frame=[0,0][2400,63] visible=true flags=
      InsetsSource id=6 type=displayCutout frame=[0,0][128,1080] visible=true flags=
"""
LETTERBOX_STATE = {"status": "ok", "window_state": {"logical_width": 2272 / SCALE, "logical_height": 1080 / SCALE, "hidpi_factor": SCALE}}
EDGE_TO_EDGE_STATE = {"status": "ok", "window_state": {"logical_width": 2400 / SCALE, "logical_height": 1080 / SCALE, "hidpi_factor": SCALE}}


class LetterboxTests(unittest.TestCase):
    """The window beside the cutout: the bands are in screen pixels, the boxes in the window's own (a false positive of 8 + 5 nodes in AzReader)."""

    def setUp(self):
        self.bars = la.parse_system_bars(LETTERBOX_DUMP)

    def test_the_origin_is_the_width_of_the_band_that_explains_the_missing_pixels(self):
        self.assertEqual(la.window_origin(self.bars, 2272, 1080), (128, 0))

    def test_a_window_as_big_as_the_screen_has_no_origin(self):
        self.assertEqual(la.window_origin(self.bars, 2400, 1080), (0, 0))
        self.assertEqual(la.window_origin(self.bars, 2399, 1080), (0, 0))         # rounding

    def test_a_band_that_does_not_explain_the_difference_leaves_the_origin_alone(self):
        self.assertEqual(la.window_origin(self.bars, 2100, 1080), (0, 0))
        self.assertEqual(la.window_origin({"screen": None, "bands": []}, 2272, 1080), (0, 0))
        self.assertEqual(la.window_origin(None, 2272, 1080), (0, 0))

    def test_a_cutout_at_the_right_edge_does_not_move_the_window(self):
        right = {"screen": (2400, 1080), "bands": [{"name": "displayCutout", "rect": (2272, 0, 2400, 1080)}]}
        self.assertEqual(la.window_origin(right, 2272, 1080), (0, 0))              # the window is at the left, the band behind its end

    def test_a_node_at_the_left_edge_of_the_window_is_not_under_a_cutout_that_lies_beside_the_window(self):
        tree = [a11y(1, 1, "Button", "Back", 10, 100, 100, 50, clickable=True), a11y(2, 2, "Label", "Title", 12, 200, 80, 20)]
        r = la.audit(answer([node(1, "button", 10, 100, 100, 50)]), answer(tree), LETTERBOX_STATE, self.bars, "landscape")
        self.assertEqual(r["under_bars"]["window_origin_px"], [128, 0])
        self.assertEqual((r["under_bars"]["tappable"]["count"], r["under_bars"]["text"]["count"]), (0, 0))

    def test_the_same_nodes_ARE_under_the_cutout_when_the_window_is_edge_to_edge(self):
        tree = [a11y(1, 1, "Button", "Back", 10, 100, 100, 50, clickable=True), a11y(2, 2, "Label", "Title", 12, 200, 80, 20)]
        r = la.audit(answer([node(1, "button", 10, 100, 100, 50)]), answer(tree), EDGE_TO_EDGE_STATE, self.bars, "landscape")
        self.assertEqual(r["under_bars"]["window_origin_px"], [0, 0])
        self.assertEqual((r["under_bars"]["tappable"]["count"], r["under_bars"]["text"]["count"]), (1, 1))

    def test_the_status_bar_still_catches_a_node_at_the_top_of_a_letterboxed_window(self):
        tree = [a11y(1, 1, "Button", "Menu", 300, 5, 100, 40, clickable=True)]
        r = la.audit(answer([node(1, "button", 300, 5, 100, 40)]), answer(tree), LETTERBOX_STATE, self.bars, "landscape")
        self.assertEqual(r["under_bars"]["tappable"]["count"], 1)
        self.assertIn("statusBars", r["under_bars"]["tappable"]["top"][0]["why"])

    def test_the_report_says_where_the_window_starts(self):
        tree = [a11y(1, 1, "Button", "Back", 10, 100, 100, 50, clickable=True)]
        r = la.audit(answer([node(1, "button", 10, 100, 100, 50)]), answer(tree), LETTERBOX_STATE, self.bars, "landscape")
        self.assertIn("The window starts at screen (128, 0) px", la.report_markdown([r]))


class AuditTests(unittest.TestCase):
    def setUp(self):
        self.bars = la.parse_system_bars(WINDOW_DUMP)

    def run_audit(self, layout, tree):
        return la.audit(answer(layout), answer(tree), STATE, self.bars, "portrait")

    def test_a_box_over_the_right_edge_is_listed_once_with_its_text(self):
        layout = [node(0, "body", 0, 0, 411.4, 900), node(1, "div", 10, 100, 500, 40, ident="bar"), node(2, "button", 20, 100, 200, 40),
                  node(3, "p", 0, 300, 411.4, 20)]
        tree = [a11y(1, 1, "Group", None, 10, 100, 500, 40), a11y(2, 2, "Button", "Wide", 20, 100, 200, 40, clickable=True, parent=1)]
        r = self.run_audit(layout, tree)
        self.assertEqual(r["edge_right"]["count"], 1)
        self.assertEqual(r["edge_right"]["top"][0]["node"], "div#bar")
        self.assertEqual(r["edge_left"]["count"], 0)

    def scroll_answer(self, node_id, max_x):
        return {"status": "ok", "data": {"type": "x", "value": {"scroll_states": [{"node_id": node_id, "scroll_x": 0.0, "scroll_y": 0.0, "max_scroll_x": max_x, "max_scroll_y": 400.0}]}}}

    def test_the_page_scroller_that_scrolls_sideways_does_not_excuse_its_content(self):
        # the AzWidgets page (2 Dec 2026): the scroller is the page (704 dp of a 914 dp window) and scrolls sideways by 195 dp: the 400 dp dialog inside it IS an overflow
        layout = [node(1, "div", 0, 160, 411.4, 704.5), node(2, "div", 43, 300, 400, 231, classes=("__azul-native-message-box",))]
        tree = [a11y(1, 1, "Group", None, 0, 160, 411.4, 704.5, clips=True), a11y(2, 2, "Group", None, 43, 300, 400, 231, parent=1)]
        r = la.audit(answer(layout), answer(tree), STATE, self.bars, "portrait", self.scroll_answer(1, 195.3))
        self.assertEqual(r["edge_right"]["count"], 1)
        self.assertEqual(r["edge_right"]["in_sideways_scrollers"], 0)

    def test_a_strip_that_scrolls_sideways_still_excuses_its_content(self):
        layout = [node(1, "div", 42, 300, 327, 48), node(2, "button", 380, 302, 90, 44)]
        tree = [a11y(1, 1, "Group", None, 42, 300, 327, 48, clips=True), a11y(2, 2, "Button", "Far pill", 380, 302, 90, 44, clickable=True, parent=1)]
        r = la.audit(answer(layout), answer(tree), STATE, self.bars, "portrait", self.scroll_answer(1, 120.0))
        self.assertEqual(r["edge_right"]["count"], 0)
        self.assertEqual(r["edge_right"]["in_sideways_scrollers"], 1)

    def test_a_chips_row_that_scrolls_sideways_is_a_row_by_design_and_a_tall_scroller_is_the_page(self):
        # AzMaps (2 Dec 2026): the chips row (38 dp, content 456 dp in a 387 dp container) was reported as 'the page scrolls sideways'
        layout = [node(1, "div", 12, 120, 387.4, 38, ident="__azmaps_chips"), node(2, "div", 0, 160, 411.4, 700)]
        sc = {"status": "ok", "data": {"type": "x", "value": {"scroll_states": [
            {"node_id": 1, "scroll_x": 0.0, "scroll_y": 0.0, "max_scroll_x": 68.5, "max_scroll_y": 0.0, "container_width": 387.4, "container_height": 38.0, "content_width": 455.9},
            {"node_id": 2, "scroll_x": 0.0, "scroll_y": 0.0, "max_scroll_x": 195.3, "max_scroll_y": 5000.0, "container_width": 411.4, "container_height": 700.0, "content_width": 606.7}]}}}
        r = la.audit(answer(layout), answer([a11y(1, 1, "Group", None, 12, 120, 387.4, 38, clips=True)]), STATE, self.bars, "portrait", sc)
        sw = r["sideways_scroll"]
        self.assertEqual((sw["count"], sw["page_level"], sw["rows"]), (2, 1, 1))
        self.assertIn("1 page-level", la.report_markdown([r]))
        only_row = {"status": "ok", "data": {"type": "x", "value": {"scroll_states": sc["data"]["value"]["scroll_states"][:1]}}}
        r2 = la.audit(answer(layout), answer([]), STATE, self.bars, "portrait", only_row)
        self.assertEqual((r2["sideways_scroll"]["page_level"], r2["sideways_scroll"]["rows"]), (0, 1))

    def test_every_crossing_box_names_the_section_of_the_page_it_sits_in(self):
        # root group > the page's scroll container (clips) > cards, each named by its first heading
        layout = [node(1, "div", 0, 100, 411.4, 700), node(2, "div", 43, 300, 400, 231, classes=("__azul-native-message-box",)), node(3, "div", 42, 600, 460, 31, classes=("__azul-native-pagination",))]
        tree = [a11y(10, 1, "Group", None, 0, 100, 411.4, 700), a11y(11, 5, "Group", None, 0, 100, 411.4, 700, parent=10, clips=True),
                a11y(12, 6, "Group", None, 20, 280, 380, 270, parent=11), a11y(13, 7, "Heading", "Dialogs", 24, 282, 100, 20, parent=12), a11y(14, 2, "Group", None, 43, 300, 400, 231, parent=12),
                a11y(15, 8, "Group", None, 20, 580, 380, 60, parent=11), a11y(16, 9, "Heading", "Navigation", 24, 582, 100, 20, parent=15), a11y(17, 3, "Group", None, 42, 600, 460, 31, parent=15)]
        for n in tree:
            n["children"] = []
        for n in tree:                       # the children lists the real tree has
            if n["parent"] is not None:
                next(p for p in tree if p["id"] == n["parent"])["children"].append(n["id"])
        r = la.audit(answer(layout), answer(tree), STATE, self.bars, "portrait")
        sections = {e["node"]: e.get("section") for e in r["edge_right"]["top"]}
        self.assertEqual(sections["div.__azul-native-message-box"], "Dialogs")
        self.assertEqual(sections["div.__azul-native-pagination"], "Navigation")
        self.assertEqual(r["edge_right"]["by_section"], {"Dialogs": 1, "Navigation": 1})
        self.assertIn("by section of the page", la.report_markdown([r]))

    @staticmethod
    def html_with_hidden(*ids):
        lines = [f'<div data-az-node-id="{i}"  class="x"  style="display: flex;width: 200px;overflow-x: hidden;overflow-y: hidden;">' for i in ids] + ['<div data-az-node-id="99"  style="overflow-x: auto;">']
        return {"status": "ok", "data": {"type": "html", "value": {"html": "\n".join(lines)}}}

    def test_a_slider_fill_inside_an_overflow_hidden_track_does_not_cross_the_left_edge(self):
        # 2 Dec 2026: the 400 x 4 dp fill of a slider sits at x -276 inside its track (42..242, overflow-x: hidden): the part that shows lies inside the track
        layout = [node(1, "div", 42, 600, 200, 20), node(2, "div", -276, 633.8, 400, 4)]
        tree = [a11y(1, 1, "Slider", "Volume", 42, 600, 200, 20, parent=None), a11y(2, 2, "Group", None, -276, 633.8, 400, 4, parent=1)]
        with_css = la.audit(answer(layout), answer(tree), STATE, self.bars, "portrait", None, self.html_with_hidden(1))
        self.assertEqual(with_css["edge_left"]["count"], 0)
        without = la.audit(answer(layout), answer(tree), STATE, self.bars, "portrait")
        self.assertEqual(without["edge_left"]["count"], 1)                       # no DOM dump: nothing known about the clip, the box is listed as before

    def test_a_track_that_ends_past_the_right_edge_still_hides_what_lies_left_of_its_own_left_edge(self):
        layout = [node(1, "div", 221.7, 600, 200, 20), node(2, "div", -96.3, 633.8, 400, 4)]
        tree = [a11y(1, 1, "Slider", "Volume", 221.7, 600, 200, 20, parent=None), a11y(2, 2, "Group", None, -96.3, 633.8, 400, 4, parent=1)]
        r = la.audit(answer(layout), answer(tree), STATE, self.bars, "portrait", None, self.html_with_hidden(1))
        self.assertEqual(r["edge_left"]["count"], 0)
        self.assertEqual(r["edge_right"]["count"], 1)                            # the track itself is the finding: it ends at 421.7 in a 411.4 dp window

    def test_an_overflow_hidden_card_inside_the_window_hides_its_wide_child(self):
        layout = [node(1, "div", 24, 100, 363.4, 300), node(2, "div", 30, 120, 480, 40)]
        tree = [a11y(1, 1, "Group", None, 24, 100, 363.4, 300, parent=None), a11y(2, 2, "Group", None, 30, 120, 480, 40, parent=1)]
        self.assertEqual(la.audit(answer(layout), answer(tree), STATE, self.bars, "portrait", None, self.html_with_hidden(1))["edge_right"]["count"], 0)

    def test_html_clips_reads_hidden_and_not_auto(self):
        self.assertEqual(la.html_clips(self.html_with_hidden(5, 7)), {5, 7})            # overflow-x: auto (node 99) is a scroll container, not a hiding place
        self.assertEqual(la.html_clips(None), set())

    def test_a_box_exactly_at_the_edge_is_not_over_it(self):
        r = self.run_audit([node(0, "div", 0, 0, 411.4, 50), node(1, "div", 0, 60, 412.0, 50)], [])
        self.assertEqual(r["edge_right"]["count"], 0)          # 0.6 dp of rounding

    def test_children_inside_an_offender_are_counted_but_not_listed(self):
        layout = [node(0, "div", 10, 100, 500, 100), node(1, "div", 20, 110, 480, 20), node(2, "div", 30, 140, 470, 20)]
        r = self.run_audit(layout, [])
        self.assertEqual((r["edge_right"]["count"], r["edge_right"]["outer"]), (3, 1))

    def test_a_tappable_node_under_the_status_bar_is_listed_and_a_node_below_it_is_not(self):
        tree = [a11y(1, 1, "Button", "Menu", 10, 10, 100, 50, clickable=True), a11y(2, 2, "Button", "Fine", 10, 80, 100, 50, clickable=True),
                a11y(3, 3, "Label", "Clock", 300, 5, 60, 20), a11y(4, 4, "Group", None, 0, 0, 411.4, 30)]
        r = self.run_audit([node(1, "button", 10, 10, 100, 50), node(2, "button", 10, 80, 100, 50)], tree)
        under = r["under_bars"]
        self.assertEqual([e["text"] for e in under["tappable"]["top"]], ["Menu"])
        self.assertEqual([e["text"] for e in under["text"]["top"]], ["Clock"])
        self.assertEqual(under["other_boxes"], 1)                # the empty group behind the bar

    # ---- 2 Dec 2026: the radio rows 'Option A / B' of the AzWidgets page lay 22 and 5 dp 'under' the navigation bar: scroll content BELOW THE FOLD of the page's scroll container
    # (the root group ends at the bar's top, 866.3 dp; SIDEBAR's engine test layout/tests/safe_area_inset.rs pins that). A false positive of this check.

    NAV_TOP = 2274 / SCALE        # 866.29 dp: the top of the navigation bar, the bottom of the root group

    def page_tree(self, scroller_clips=True, root_bottom=None, row_y=881.8):
        """root group (to the bar's top unless root_bottom) > the page's scroll container (clips) > a radio group row at row_y"""
        rb = self.NAV_TOP if root_bottom is None else root_bottom
        return [a11y(1, 1, "Group", None, 0, 48.8, 411.4, rb - 48.8),
                a11y(2, 2, "Group", None, 24, 185.8, 363.4, 656.5, parent=1, clips=scroller_clips),
                a11y(3, 3, "RadioButton", "Option A", 45, row_y + 2, 75, 18, clickable=True, parent=2),
                a11y(4, 4, "Label", "Option A", 71, row_y + 2.5, 49, 17, parent=2)]

    def test_a_row_below_the_fold_of_a_scroll_container_is_not_under_the_bar(self):
        r = self.run_audit([node(1, "div", 0, 48.8, 411.4, 817.5), node(2, "div", 24, 185.8, 363.4, 656.5)], self.page_tree())
        u = r["under_bars"]
        self.assertEqual((u["tappable"]["count"], u["text"]["count"]), (0, 0))
        self.assertEqual(u["clipped_away"], {"tappable": 1, "text": 1})
        self.assertIn("clipped away by a scroll container", la.report_markdown([r]))

    def test_the_same_row_in_a_container_that_does_not_clip_is_still_under_the_bar(self):
        # no clip flag, not a scroller, and the root group reaches under the bar (an edge-to-edge window): the row is visible under the bar
        r = self.run_audit([node(1, "div", 0, 48.8, 411.4, 865.5)], self.page_tree(scroller_clips=False, root_bottom=914.3))
        u = r["under_bars"]
        self.assertEqual(u["tappable"]["count"], 1)
        self.assertEqual(u["clipped_away"], {"tappable": 0, "text": 0})
        self.assertIn("navigationBars", u["tappable"]["top"][0]["why"])

    def test_a_row_that_is_visible_inside_the_viewport_and_reaches_into_the_bar_is_reported_with_its_visible_depth(self):
        # the scroll container reaches under the bar (to 900 dp) and the row lies at 880..898: 18 dp... of which 880 - 866.3 = 13.7 .. all visible
        tree = [a11y(1, 1, "Group", None, 0, 48.8, 411.4, 865.5), a11y(2, 2, "Group", None, 24, 185.8, 363.4, 714.2, parent=1, clips=True),
                a11y(3, 3, "RadioButton", "Option A", 45, 880, 75, 18, clickable=True, parent=2)]
        r = self.run_audit([node(1, "div", 0, 48.8, 411.4, 865.5)], tree)
        self.assertEqual(r["under_bars"]["tappable"]["count"], 1)

    def test_a_scroller_named_by_get_scroll_states_clips_even_without_the_clip_flag(self):
        tree = self.page_tree(scroller_clips=False)
        scroll = {"status": "ok", "data": {"type": "x", "value": {"scroll_states": [{"node_id": 2, "scroll_x": 0.0, "scroll_y": 0.0, "max_scroll_x": 0.0, "max_scroll_y": 400.0}]}}}
        r = la.audit(answer([node(1, "div", 0, 48.8, 411.4, 817.5), node(2, "div", 24, 185.8, 363.4, 656.5)]), answer(tree), STATE, self.bars, "portrait", scroll)
        self.assertEqual(r["under_bars"]["tappable"]["count"], 0)
        self.assertEqual(r["under_bars"]["clipped_away"]["tappable"], 1)

    def test_the_navigation_bar_catches_a_box_that_reaches_into_it(self):
        bottom = 2274 / SCALE
        tree = [a11y(1, 1, "Button", "Save", 10, bottom - 20, 100, 50, clickable=True)]
        r = self.run_audit([node(1, "button", 10, bottom - 20, 100, 50)], tree)
        self.assertEqual(len(r["under_bars"]["tappable"]["top"]), 1)
        self.assertIn("navigationBars", r["under_bars"]["tappable"]["top"][0]["why"])

    def test_a_touch_target_under_48_dp_is_listed_unless_its_parent_is_large_and_tappable(self):
        tree = [a11y(1, 1, "Group", None, 0, 100, 411, 60, clickable=True), a11y(2, 2, "Button", "Inside", 10, 110, 30, 30, clickable=True, parent=1),
                a11y(3, 3, "CheckBox", "Alone", 10, 300, 14, 14, clickable=True), a11y(4, 4, "Button", "Big", 10, 400, 120, 48, clickable=True),
                a11y(5, 5, "Button", "Off", 10, 500, 20, 20, clickable=True, hidden=True), a11y(6, 6, "Button", "Gone", 10, 520, 20, 20, clickable=True, disabled=True)]
        r = self.run_audit([node(i, "x", 0, 0, 1, 1) for i in range(1, 7)], tree)
        small = r["small_targets"]
        self.assertEqual([e["text"] for e in small["top"]], ["Alone"])
        self.assertEqual((small["tappable"], small["small"], small["inside_a_large_parent"]), (4, 1, 1))     # Group, Inside, Alone, Big
        self.assertEqual(small["by_role"], {"CheckBox": 1})

    def test_a_text_that_crosses_the_window_or_a_clipping_parent_is_listed(self):
        tree = [a11y(1, 1, "Group", None, 0, 100, 300, 40, clips=True), a11y(2, 2, "Label", "Long label", 250, 100, 100, 20, parent=1),
                a11y(3, 3, "Paragraph", "Over the edge", 380, 200, 100, 20), a11y(4, 4, "Label", "Fits", 10, 300, 100, 20)]
        r = self.run_audit([node(i, "p", 0, 0, 1, 1) for i in range(1, 5)], tree)
        why = {e["text"]: e["why"] for e in r["cut_text"]["top"]}
        self.assertEqual(sorted(why), ["Long label", "Over the edge"])
        self.assertIn("clipping parent", why["Long label"])
        self.assertIn("window's right edge", why["Over the edge"])

    def test_one_text_is_one_entry_even_when_a_button_a_paragraph_and_a_leaf_carry_it(self):
        tree = [a11y(1, 1, "Button", "azmeet-join", 10, 100, 100, 16, clickable=True), a11y(2, 2, "Paragraph", "azmeet-join", 10, 100, 100, 16, parent=1),
                a11y(3, 3, "Label", "azmeet-join", 0, 0, 0, 0, parent=2), a11y(4, 4, "Label", "azmeet-new-meeting", 0, 0, 0, 0)]
        r = self.run_audit([node(i, "p", 0, 0, 1, 1) for i in range(1, 5)], tree)
        self.assertEqual(r["raw_keys"]["count"], 2)
        self.assertEqual([e["text"] for e in r["raw_keys"]["top"]], ["azmeet-join", "azmeet-new-meeting"])
        self.assertEqual(r["raw_keys"]["top"][0]["w"], 100.0)           # the first with a box

    def test_the_status_bar_and_the_cutout_of_one_strip_are_one_band(self):
        dump = ("InsetsSource id=1 type=statusBars frame=[0,0][1080,128] visible=true\n"
                "InsetsSource id=2 type=displayCutout frame=[0,0][1080,128] visible=true\n"
                "InsetsSource id=3 type=navigationBars frame=[0,2274][1080,2400] visible=true\n")
        bands = la.parse_system_bars(dump)["bands"]
        self.assertEqual([(b["name"], b["rect"]) for b in bands], [("statusBars+displayCutout", (0, 0, 1080, 128)), ("navigationBars", (0, 2274, 1080, 2400))])

    def test_a_key_is_judged_by_its_border_box_not_by_the_accessibility_content_box(self):
        # a 48 x 48 dp key: the layout rect is the border box, the accessibility export is the content box inside padding 12 / 6 and border 1
        layout = [node(1, "button", 100, 800, 48, 48)]
        tree = [a11y(1, 1, "Button", "Undo", 113, 807, 22, 34, clickable=True)]
        r = self.run_audit(layout, tree)
        self.assertEqual(r["small_targets"]["small"], 0)
        self.assertEqual(r["small_targets"]["tappable"], 1)

    def test_a_key_a_hair_under_48_dp_from_rounding_is_not_small(self):
        layout = [node(1, "button", 100, 800, 47.8, 48.0)]
        tree = [a11y(1, 1, "Button", "Key", 113, 807, 22, 34, clickable=True)]
        self.assertEqual(self.run_audit(layout, tree)["small_targets"]["small"], 0)

    def test_a_key_that_really_is_small_is_still_listed_with_its_border_box(self):
        layout = [node(1, "button", 100, 800, 30, 30)]
        tree = [a11y(1, 1, "Button", "Tiny", 106, 803, 16, 24, clickable=True)]
        r = self.run_audit(layout, tree)
        self.assertEqual([(e["w"], e["h"]) for e in r["small_targets"]["top"]], [(30.0, 30.0)])

    def test_a_key_the_engines_hit_slop_grew_to_48_dp_is_not_small(self):
        # a landscape calculator key: 108.4 x 47.24 dp drawn; the engine publishes it at the floor's height round its centre (48.0), the
        # accessibility content box is narrower than the border box (padding, border) and does not count
        layout = [node(1, "button", 361.0, 95.0, 108.4, 47.24)]
        tree = [a11y(1, 1, "Button", "Percent", 362.0, 94.62, 106.4, 48.0, clickable=True)]
        r = self.run_audit(layout, tree)
        self.assertEqual(r["small_targets"]["small"], 0)
        self.assertEqual(r["small_targets"]["tappable"], 1)

    def test_a_small_control_the_engine_grew_is_not_small_and_one_it_did_not_is(self):
        # a 36 x 20 dp switch track published at 48 x 48 (the hit-slop), and a 30 x 30 key whose box was NOT grown (an engine without it)
        layout = [node(1, "switch", 300.0, 500.0, 36.0, 20.0), node(2, "button", 100.0, 800.0, 30.0, 30.0)]
        tree = [a11y(1, 1, "Switch", "Alarm at 7:00", 294.0, 486.0, 48.0, 48.0, clickable=True),
                a11y(2, 2, "Button", "Tiny", 106.0, 803.0, 16.0, 24.0, clickable=True)]
        r = self.run_audit(layout, tree)
        self.assertEqual(r["small_targets"]["small"], 1)
        self.assertEqual([(e["w"], e["h"]) for e in r["small_targets"]["top"]], [(30.0, 30.0)])

    def test_the_border_box_is_used_for_the_bars_too(self):
        # the border box starts under the status strip, its content box starts below it
        layout = [node(1, "button", 10, 40, 48, 48)]
        tree = [a11y(1, 1, "Button", "Menu", 23, 53, 22, 34, clickable=True)]
        r = self.run_audit(layout, tree)
        self.assertEqual(r["under_bars"]["tappable"]["count"], 1)

    def test_a_layout_box_that_does_not_contain_the_accessibility_box_is_not_trusted(self):
        # a node inside a scrolled container: the two coordinate systems differ, the accessibility box (window space) is used
        layout = [node(1, "button", 10, 5000, 48, 48)]
        tree = [a11y(1, 1, "Button", "Scrolled", 23, 300, 22, 34, clickable=True)]
        r = self.run_audit(layout, tree)
        self.assertEqual([(e["w"], e["h"]) for e in r["small_targets"]["top"]], [(22.0, 34.0)])

    def test_a_text_that_is_a_message_id_is_listed(self):
        tree = [a11y(1, 1, "Label", "azmeet-loading-key", 10, 100, 200, 20), a11y(2, 2, "Label", "Loading this device's key...", 10, 130, 200, 20),
                a11y(3, 3, "Button", "menu-file-open", 10, 160, 100, 48, clickable=True), a11y(4, 4, "Label", "e-mail", 10, 220, 50, 20),
                a11y(5, 5, "Label", "Save-as", 10, 250, 50, 20)]
        r = self.run_audit([node(i, "p", 0, 0, 1, 1) for i in range(1, 6)], tree)
        self.assertEqual(sorted(e["text"] for e in r["raw_keys"]["top"]), ["azmeet-loading-key", "menu-file-open"])
        self.assertIn("texts are raw keys", la.summary_line(r))

    def test_the_lists_say_which_widget_causes_most_of_them(self):
        layout = [node(1, "button", 10, 10, 30, 30, classes=["__azul-native-button"]), node(2, "p", 10, 60, 30, 30, classes=["__azul-native-date-picker-day"]),
                  node(3, "p", 10, 100, 30, 30, classes=["__azul-native-date-picker-day"]), node(4, "div", 10, 140, 30, 30)]
        tree = [a11y(1, 1, "Button", "OK", 10, 10, 30, 30, clickable=True), a11y(2, 2, "Button", "1", 10, 60, 30, 30, clickable=True),
                a11y(3, 3, "Button", "2", 10, 100, 30, 30, clickable=True), a11y(4, 4, "Button", "x", 10, 140, 30, 30, clickable=True)]
        r = self.run_audit(layout, tree)
        self.assertEqual(r["small_targets"]["by_widget"], {"date-picker-day": 2, "button": 1, "div": 1})
        self.assertIn("by widget: date-picker-day 2, button 1, div 1", la.report_markdown([r]))

    def test_a_scroll_container_with_wider_content_is_the_page_that_scrolls_sideways(self):
        scroll = {"status": "ok", "data": {"type": "scroll_states", "value": {"scroll_states": [
            {"node_id": 27, "scroll_x": 0.0, "scroll_y": 4079.0, "content_width": 606.7, "content_height": 14189.0, "container_width": 411.4,
             "container_height": 702.5, "max_scroll_x": 195.3, "max_scroll_y": 13486.0},
            {"node_id": 28, "scroll_x": 0.0, "scroll_y": 0.0, "content_width": 327.4, "content_height": 15.0, "container_width": 327.4,
             "container_height": 15.0, "max_scroll_x": 0.0, "max_scroll_y": 0.0}]}}}
        r = la.audit(answer([node(27, "div", 0, 48, 411.4, 702.5, ident="page")]), answer([]), STATE, self.bars, "portrait", scroll)
        sw = r["sideways_scroll"]
        self.assertEqual((sw["count"], sw["scrollers"]), (1, 2))
        self.assertEqual(sw["top"][0]["node"], "div#page")
        self.assertEqual(sw["top"][0]["max_scroll_x"], 195.3)
        self.assertEqual([o["scroll_y"] for o in sw["offset_at_reading"]], [4079.0])      # the dump was not taken at the top
        self.assertIn("scroll containers are wider", la.summary_line(r))
        self.assertIn("the page scrolls sideways", la.report_markdown([r]))

    def test_without_scroll_states_the_list_is_empty_not_missing(self):
        r = self.run_audit([node(0, "div", 0, 0, 100, 100)], [])
        self.assertEqual(r["sideways_scroll"]["count"], 0)

    # AzMaps' chips row (run 46136628553): a 387 dp wide sideways scroller at x 12 with a 456 dp wide content: the fifth chip (x 378..468) and the text inside it (x 407..455, past the
    # scroller's edge) were counted as crossing the window's edge. They are scrolled content.
    CHIPS = [node(0, "body", 0, 0, 411.4, 900), node(26, "div", 12, 120, 387.4, 52, ident="__azmaps_chips"),
             node(30, "div", 378.5, 122.8, 89.4, 48.0), node(31, "button", 378.5, 122.8, 89.4, 48.0, ident="chip-4"), node(32, "p", 407.5, 139.8, 47.4, 14.0)]
    CHIPS_TREE = [a11y(26, 26, "Group", None, 12, 120, 387.4, 52, clips=True), a11y(30, 30, "Group", None, 378.5, 122.8, 89.4, 48.0, parent=26),
                  a11y(31, 31, "Button", "Hotels", 378.5, 122.8, 89.4, 48.0, clickable=True, parent=30), a11y(32, 32, "Paragraph", "Hotels", 407.5, 139.8, 47.4, 14.0, parent=31)]
    CHIPS_SCROLL = {"status": "ok", "data": {"type": "scroll_states", "value": {"scroll_states": [
        {"node_id": 26, "scroll_x": 0.0, "scroll_y": 0.0, "content_width": 455.9, "content_height": 52.0, "container_width": 387.4, "container_height": 52.0,
         "max_scroll_x": 68.5, "max_scroll_y": 0.0}]}}}

    def test_what_lies_inside_a_sideways_scroller_is_scrolled_content_not_a_page_that_does_not_fit(self):
        r = la.audit(answer(self.CHIPS), answer(self.CHIPS_TREE), STATE, self.bars, "portrait", self.CHIPS_SCROLL)
        self.assertEqual(r["edge_right"]["count"], 0)
        self.assertEqual(r["edge_right"]["in_sideways_scrollers"], 3)      # the group and the button start inside the scroller; the paragraph (it starts past the scroller's edge) by its accessibility parents
        self.assertEqual(r["cut_text"]["count"], 0)
        self.assertEqual(r["sideways_scroll"]["count"], 1)                 # it is still listed as the scroller it is
        self.assertIn("Not counted: 3 boxes inside a scroll container that scrolls sideways", la.report_markdown([r]))

    def test_the_same_boxes_without_the_scroll_states_are_still_listed(self):
        r = la.audit(answer(self.CHIPS), answer(self.CHIPS_TREE), STATE, self.bars, "portrait")
        self.assertGreaterEqual(r["edge_right"]["count"], 2)
        self.assertEqual(r["edge_right"]["in_sideways_scrollers"], 0)
        self.assertEqual(r["cut_text"]["count"], 2)                        # the button "Hotels" and its paragraph

    def test_a_box_that_crosses_the_edge_beside_a_scroller_is_still_listed(self):
        layout = self.CHIPS + [node(40, "button", 400, 130, 90, 30, ident="beside")]        # in the chips row's band but a sibling, not inside it: starts past the scroller's right edge (399.4)
        tree = self.CHIPS_TREE + [a11y(40, 40, "Button", "Beside", 400, 130, 90, 30, clickable=True, parent=None)]
        r = la.audit(answer(layout), answer(tree), STATE, self.bars, "portrait", self.CHIPS_SCROLL)
        self.assertEqual([e["node"] for e in r["edge_right"]["top"]], ["button#beside"])

    def test_a_scroller_that_does_not_fit_the_window_explains_nothing(self):
        wide = {"status": "ok", "data": {"type": "scroll_states", "value": {"scroll_states": [
            {"node_id": 26, "scroll_x": 0.0, "scroll_y": 0.0, "content_width": 900.0, "content_height": 52.0, "container_width": 600.0, "container_height": 52.0,
             "max_scroll_x": 300.0, "max_scroll_y": 0.0}]}}}
        layout = [node(0, "body", 0, 0, 411.4, 900), node(26, "div", 12, 120, 600, 52), node(30, "div", 378.5, 122.8, 89.4, 48.0)]
        r = la.audit(answer(layout), answer([]), STATE, self.bars, "portrait", wide)
        self.assertEqual(r["edge_right"]["in_sideways_scrollers"], 0)
        self.assertGreaterEqual(r["edge_right"]["count"], 1)               # the scroller itself ends at 612 dp: the page does not fit

    def test_without_a_layout_dump_it_says_so_instead_of_an_empty_list(self):
        r = la.audit(None, None, STATE, self.bars, "portrait")
        self.assertIn("error", r)
        self.assertIn("nothing to audit", la.summary_line(r))

    def test_the_report_names_what_it_cannot_measure(self):
        r = self.run_audit([node(0, "div", 0, 0, 100, 100)], [])
        text = la.report_markdown([r], "AzDemo")
        self.assertIn("# Layout audit: AzDemo", text)
        self.assertIn("Not measured: a text clipped inside its own box", text)
        self.assertIn("portrait: window 411.4 x 914.3 dp", text)


class A11yUnitsTests(unittest.TestCase):
    """WP-A11Y's E16 (master 3d2c8beee4, 3 Dec 2026): the accessibility tree is in DEVICE pixels at the density the layout was made with; the root group is the window's"""

    def setUp(self):
        self.bars = la.parse_system_bars(WINDOW_DUMP)             # the app's bounds: [0, 128, 1080, 2274]

    def test_a_tree_in_device_pixels_matches_the_window_and_its_layout(self):
        layout = [node(0, "body", 0, 48.76, 411.43, 817.52), node(1, "button", 20, 100, 200, 48)]
        tree = [a11y(0, 0, "Group", None, 0, 48.76, 411.43, 817.52), a11y(1, 1, "Button", "Go", 22, 102, 196, 44, clickable=True, parent=0)]
        r = la.audit(answer(layout), answer(tree), STATE, self.bars, "portrait")
        au = r["a11y_units"]
        self.assertTrue(au["root_matches_app"])
        self.assertFalse(au["published_in_dp"])
        self.assertEqual((au["compared"], au["outside"]), (2, 0))
        self.assertIn("the root group [0.0, 128.0, 1080.0, 2274.0] matches the app bounds [0.0, 128.0, 1080.0, 2274.0]", la.report_markdown([r]))

    def test_a_tree_published_in_dp_is_named_with_the_old_azreader_bounds(self):
        # an empty AzReader library before E16: the first layout of a window at 2.625 published at 1.0, [0, 48.8, 411.4, 866.3]
        layout = [node(0, "body", 0, 48.8, 411.4, 817.5), node(1, "button", 20, 100, 200, 48)]
        tree = [dict(a11y(0, 0, "Group", None, 0, 48.8, 411.4, 817.5), bounds=[0.0, 48.8, 411.4, 866.3]),
                dict(a11y(1, 1, "Button", "Go", 22, 102, 196, 44, clickable=True, parent=0), bounds=[22.0, 102.0, 218.0, 146.0])]
        r = la.audit(answer(layout), answer(tree), STATE, self.bars, "portrait")
        au = r["a11y_units"]
        self.assertFalse(au["root_matches_app"])
        self.assertTrue(au["published_in_dp"])
        self.assertEqual(au["root_bounds"], [0.0, 48.8, 411.4, 866.3])
        self.assertGreaterEqual(au["outside"], 1)                     # the button's box divided by 2.625 is a fraction of its place
        self.assertEqual(au["dp_like"], 2)                            # the root and the button: each a density-th of its layout node
        self.assertIn("DOES NOT match", la.report_markdown([r]))
        self.assertIn("published in dp", la.report_markdown([r]))

    def test_the_touch_target_floors_growth_is_by_design_and_other_larger_boxes_are_counted(self):
        # WP-A11Y (3 Dec 2026): layout/src/managers/a11y.rs touch_target_bounds publishes an interactive node smaller than the floor (48 dp) at the floor's size on the short axis, centred on the node
        layout = [node(0, "body", 0, 48.76, 411.43, 817.52), node(1, "button", 20, 100, 28, 28), node(2, "div", 20, 200, 28, 28)]
        tree = [a11y(0, 0, "Group", None, 0, 48.76, 411.43, 817.52), a11y(1, 1, "Button", "x", 10, 90, 48, 48, clickable=True, parent=0),
                a11y(2, 2, "Button", "y", 5, 180, 48, 70, clickable=True, parent=0)]               # the second: not centred, longer than the floor on one axis
        r = la.audit(answer(layout), answer(tree), STATE, self.bars, "portrait")
        au = r["a11y_units"]
        self.assertEqual((au["grown_by_the_floor"], au["outside"], au["dp_like"]), (1, 1, 0))

    def test_a_checkbox_and_a_slider_of_run_46999482836_are_the_floors_growth(self):
        self.assertTrue(la._grown_by_the_floor((25.5, 882.3, 73.5, 930.3), {"x": 42.0, "y": 898.8, "width": 15.0, "height": 15.0}))        # 15 x 15 -> 48 x 48 around its centre
        self.assertTrue(la._grown_by_the_floor((42.0, 679.8, 226.0, 727.8), {"x": 42.0, "y": 693.8, "width": 200.0, "height": 20.0}))        # 200 x 20 -> 184 x 48: the long axis shrank, never grew
        self.assertFalse(la._grown_by_the_floor((0.0, 0.0, 100.0, 100.0), {"x": 42.0, "y": 898.8, "width": 15.0, "height": 15.0}))

    def test_a_landscape_tree_is_view_local_and_matches_by_width_and_bottom(self):
        # run 46999482836: the root [0, 63, 2146, 1080] of a window letterboxed at x 128 against the app bounds [128, 0, 2274, 1080]
        au = la.a11y_units([dict(a11y(0, 0, "Group", None, 0, 24, 817.5, 388), bounds=[0.0, 63.0, 2146.0, 1080.0])], {}, SCALE, 865.5, {"app": (128, 0, 2274, 1080)})
        self.assertTrue(au["root_matches_app"])
        self.assertFalse(la.a11y_units([dict(a11y(0, 0, "Group", None, 0, 24, 817.5, 388), bounds=[0.0, 63.0, 817.5, 411.4])], {}, SCALE, 865.5, {"app": (128, 0, 2274, 1080)})["root_matches_app"])

    def test_the_uiautomator_witness_is_the_largest_node_of_the_apps_package(self):
        xml = ("<hierarchy><node index=\"0\" class=\"android.widget.FrameLayout\" package=\"com.azul.AzWidgets\" bounds=\"[128,0][2274,1080]\"><node class=\"android.view.View\" package=\"com.azul.AzWidgets\" "
               "bounds=\"[128,63][2274,1080]\"/></node><node class=\"x\" package=\"com.android.systemui\" bounds=\"[0,0][2400,1080]\"/></hierarchy>")
        self.assertEqual(la.ui_root_bounds(xml, "com.azul.AzWidgets"), [128, 0, 2274, 1080])
        self.assertIsNone(la.ui_root_bounds(xml, "com.azul.Other"))
        self.assertIsNone(la.ui_root_bounds("", "com.azul.AzWidgets"))


class WordsTests(unittest.TestCase):
    def tree(self, names):
        return answer([a11y(i + 1, i, "Label", n, 0, i * 20, 100, 20) for i, n in enumerate(names)])

    def test_a_language_that_arrived_changes_the_texts_of_the_same_nodes(self):
        en = self.tree(["File", "Edit", "Azul Widget Showcase", "Save"])
        de = self.tree(["Datei", "Bearbeiten", "Azul Widget Showcase", "Speichern"])
        w = la.compare_words(en, de)
        self.assertEqual((w["named"], w["changed"]), (4, 3))
        self.assertEqual(w["sample"][0], ("File", "Datei"))
        self.assertEqual(w["raw_keys_b"], [])

    def test_message_ids_in_the_second_language_are_named(self):
        en = self.tree(["File", "Loading"])
        de = self.tree(["azpaint-file", "azpaint-loading-key"])
        w = la.compare_words(en, de)
        self.assertEqual(w["raw_keys_b"], ["azpaint-file", "azpaint-loading-key"])

    def test_nothing_in_common_is_not_a_change(self):
        w = la.compare_words(answer([]), self.tree(["a"]))
        self.assertEqual((w["named"], w["changed"], w["share"]), (0, 0, 0.0))


class CompareTests(unittest.TestCase):
    def audit_of(self, tree, layout=None):
        bars = la.parse_system_bars(WINDOW_DUMP)
        return la.audit(answer(layout or [node(1, "button", 10, 10, 100, 50)]), answer(tree), STATE, bars, "portrait")

    def test_a_box_is_the_same_box_after_it_moved_down_the_page(self):
        b = [{"node": "button#a", "text": "Save", "x": 10.0, "y": 100.0, "w": 30.0, "h": 30.0}]
        a = [{"node": "button#a", "text": "Save", "x": 10.0, "y": 140.0, "w": 30.4, "h": 30.2}]
        self.assertEqual(ac.diff_lists(b, a), ([], []))

    def test_what_is_gone_and_what_is_new_are_told_apart(self):
        b = [{"node": "button#a", "text": "Save", "w": 30.0, "h": 30.0}, {"node": "p", "text": "Old", "w": 50.0, "h": 10.0}]
        a = [{"node": "button#a", "text": "Save", "w": 48.0, "h": 48.0}, {"node": "p", "text": "Old", "w": 50.0, "h": 10.0}]
        gone, new = ac.diff_lists(b, a)
        self.assertEqual([k for k, _n in gone], [("button#a", "Save", 30, 30)])
        self.assertEqual([k for k, _n in new], [("button#a", "Save", 48, 48)])

    def test_the_comparison_names_the_lists_and_the_fixed_box(self):
        before = {"AzPaint": {"portrait": self.audit_of([a11y(1, 1, "Button", "Undo", 10, 10, 30, 30, clickable=True)], [node(1, "button", 10, 10, 30, 30)])}}
        after = {"AzPaint": {"portrait": self.audit_of([a11y(1, 1, "Button", "Undo", 10, 80, 48, 48, clickable=True)], [node(1, "button", 10, 80, 48, 48)])}}
        text = ac.compare(before, after)
        self.assertIn("## AzPaint", text)
        self.assertIn("| tappable nodes under 48 dp | 1 | 0 |", text)
        self.assertIn("| tappable boxes under a bar | 1 | 0 |", text)
        self.assertIn("gone: ", text)


if __name__ == "__main__":
    unittest.main(verbosity=1)
