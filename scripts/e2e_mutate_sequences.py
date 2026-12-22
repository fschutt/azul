#!/usr/bin/env python3
"""
e2e_mutate_sequences.py: hostile sequences and state fuzzing for the e2e corpus.

The hostile-input lines hand one op one junk VALUE. These hand the engine junk
STATE: every argument is valid, but the op runs in the wrong order, on a node
that is gone, with an id that was already given back, a thousand times in a
row, or in the middle of a gesture that still holds the node it touches. A
real app's callback does all of these by accident.

Every line names its exact sequence, so a red line points at the step that
broke. The oracle is the same everywhere: the hostile step carries
`may_refuse` (refusing is a right answer, a panic is not), then the window
renders, settles and keeps its managers consistent, and an ordinary follow-up
op still answers sane values. Where the right answer is not a matter of taste
(a deleted node is gone, a removed timer never fires again) the line asserts
it as well.

`generate(lines, emit)` is called by gen_e2e_cases.py with the corpus built so
far, so the mutation kind can branch off existing lines. The op list comes
from the same parse ops.rs is generated from, so a new `CallbackInfo` method
gets its lines without anyone touching this file.
"""

import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gen_callback_api_ops as _cbops  # noqa: E402

FAM = "k"
RANK = 75

# One document for every line, with a node of each kind the node-taking ops
# need. #p wraps everything an op is pointed at, so deleting #p kills a target
# through its parent; #u stays outside it, so the follow-up probe always has a
# live node to read.
FIX = ("mount (collapse_whitespace true) a div#root (400 x 300) holding a div#p and, after it, a "
       "div#u with the text \"other\"; #p holds a contenteditable p#t with the text \"hello world\", "
       "a scrollable div#s (overflow: auto, 200 x 60) holding 30 p elements of one line of text each, "
       "the last one p#last, an img#i (40 x 40), a video#v and a webview#w (100 x 60)")

# What a stale index may point at once the document is replaced: a different
# tree of the same size class, with #u kept so the probe still reads it.
REMOUNT = ("mount a different document in its place: a div#root holding a ul#n of 30 li elements "
           "each holding \"row\", and a div#u with the text \"other\"")

PROBE = ("get_node_text_content on #u answers \"other\", get_node_rect on #u answers numbers "
         "(`type` number, between -1e7 and 1e7 for x, y, width and height)")


def survives(probe=PROBE):
    """The tail every line ends with, worded like the hostile-input family."""
    return ("Then wait_frame, and assert the window still works: %s, the window settles "
            "(assert_idle_stable after a few wait_frame steps) and assert_manager_invariants holds"
            % probe)


REFUSE = "put `may_refuse` on %s: the engine may refuse it, never panic"

# ---------------------------------------------------------------------------
# The callback API ops, classified
# ---------------------------------------------------------------------------
NODE_TYPES = ("DomNodeId", "NodeId", "NodeHierarchyItemId")
QUERY_PREFIX = ("get_", "has_", "is_", "was_", "can_", "node_has", "had_", "inspect_",
                "find_", "take_screenshot")
# Pure formatting helpers read no engine state, so wrong order or repetition
# cannot hurt them; they would only pad the volume kind.
PURE = set("""compare_strings format_date format_datetime format_decimal format_integer format_list
format_time pluralize sort_strings strings_equal get_plural_category translate""".split())
# Ops that leave the single headless window or hand control to the OS.
OUT = {"close_window", "create_window", "begin_interactive_move", "raise_window"}


def load_ops():
    ops, _, _ = _cbops.classify(_cbops.parse_methods())
    out = []
    for o in ops:
        if _cbops.STAND_IN_ONLY.match(o["name"]) or o["name"] in OUT:
            continue
        fields = [f for f in o["fields"] if f is not None]
        out.append({"name": o["name"], "ret": (o.get("ret") or "()").strip(),
                    "fields": [(a, _cbops.last_segment(re.sub(r"^&", "", t.strip()))) for a, t, _ in fields]})
    assert len(out) > 300, "e2e_mutate_sequences: the callback op parse broke (%d ops)" % len(out)
    return out


def is_query(name):
    return name.startswith(QUERY_PREFIX)


def node_fields(op):
    return [a for a, t in op["fields"] if t in NODE_TYPES]


def target_of(name):
    """The fixture node an op is pointed at, by what the op works on."""
    if "media" in name:
        return "#v"
    if "webview" in name:
        return "#w"
    if name in ("change_node_image_rect", "update_image_callback"):
        return "#i"
    if "scroll" in name or "momentum" in name:
        return "#s"
    return "#t"


def deleted_answer(op):
    """What a query must answer about a node that no longer exists, or None
    when the return type has no single right answer for that."""
    if not is_query(op["name"]) or op["name"] in ("can_undo", "can_redo"):
        return None
    r = op["ret"]
    if r.startswith("Option") or "::Option" in r or r.startswith("azul_core::dom::OptionDom"):
        return "`result` is null (`type` null)"
    if r == "bool":
        return "`result` equals false"
    if r == "usize":
        return "`result` equals 0"
    if r.endswith("Vec"):
        return "`result` has `len` 0"
    if r == "f32":
        return "`result` is a number (`type` number, between -1e7 and 1e7)"
    return None


def other_args(op, skip):
    rest = [a for a, _ in op["fields"] if a != skip]
    if not rest:
        return ""
    return " and every other argument (%s) valid" % ", ".join("`%s`" % a for a in rest)


# ---------------------------------------------------------------------------
# Kind 1: use after delete
# ---------------------------------------------------------------------------
# A callback that held on to a node id across a delete is the commonest stale
# state an app produces. The index is read BEFORE the delete and passed as a
# number, because a selector that matches nothing is refused by the harness
# before the engine ever sees the call.
def use_after_delete(emit, ops):
    n = 0
    for op in ops:
        for field in node_fields(op):
            name, tgt = op["name"], target_of(op["name"])
            call = "call `%s` with `%s` = that saved index%s" % (name, field, other_args(op, field))
            ans = deleted_answer(op)
            gone = ("; unless it was refused, assert_response on its answer: %s" % ans) if ans else ""
            variants = [
                ("same-frame", "read %s's node index with get_node_hierarchy, delete_node %s, and in "
                 "the very next step with no wait_frame in between %s" % (tgt, tgt, call),
                 "%s, then assert_node_count on \"%s\" is 0 (the call must not bring it back)%s"
                 % (REFUSE % "that call", tgt, gone)),
                ("next-frame", "read %s's node index with get_node_hierarchy, delete_node %s, "
                 "wait_frame, then %s" % (tgt, tgt, call),
                 "%s, then assert_node_count on \"%s\" is 0 (the call must not bring it back)%s"
                 % (REFUSE % "that call", tgt, gone)),
                ("parent-deleted", "read %s's node index with get_node_hierarchy, delete_node #p "
                 "(its parent), wait_frame, then %s" % (tgt, call),
                 "%s, then assert_node_count on \"#p %s\" and on \"%s\" are both 0%s"
                 % (REFUSE % "that call", tgt, tgt, gone)),
                ("remounted", "read %s's node index with get_node_hierarchy, %s, wait_frame, then "
                 "%s (the index now names a node of the new tree, or none)" % (tgt, REMOUNT, call),
                 "%s, then assert_node_count on \"li\" is still 30" % (REFUSE % "that call")),
            ]
            for slug, seq, check in variants:
                emit("fuzz/use-after-delete", "%s, wait_frame, %s; %s. %s"
                     % (FIX, seq, check, survives()), cb=name, fam=FAM, rank=RANK)
                n += 1
    return n


# ---------------------------------------------------------------------------
# Kind 2: double operations and teardown without setup
# ---------------------------------------------------------------------------
# (slug, steps that put the thing in place, or None when there is nothing to
#  set up, the teardown, an assertion that holds once it is torn down, the
#  callback op / debug op names it drives)
PAIRS = [
    ("frame-tap", None, "call `clear_frame_tap`", None, ["clear_frame_tap"], []),
    ("stop-propagation", None, "call `stop_propagation`", None, ["stop_propagation"], []),
    ("stop-immediate", None, "call `stop_immediate_propagation`", None,
     ["stop_immediate_propagation"], []),
    ("seat-focus", "call `set_focus_for_seat` with seat_id 2 and target \"#t\"",
     "call `clear_focus_for_seat` with seat_id 2",
     "call `get_focused_node_for_seat` with seat_id 2 and assert its `result` is null",
     ["set_focus_for_seat", "clear_focus_for_seat", "get_focused_node_for_seat"], []),
    ("scroll-gesture", "send `wheel` over #s with delta_y 120", "call `settle_scroll_gesture`",
     "call `get_scroll_offset_for_node` on #s and assert `result.y` is a number between -1e7 and 1e7",
     ["settle_scroll_gesture", "get_scroll_offset_for_node"], ["wheel"]),
    ("structural-undo", "call `insert_text` on #t with text \"abc\"", "call `undo_structural_edit`",
     None, ["insert_text", "undo_structural_edit"], []),
    ("structural-redo", None, "call `redo_structural_edit`",
     "assert get_node_text_content on #t answers \"hello world\" (there was nothing to redo)",
     ["redo_structural_edit", "get_node_text_content"], []),
    ("cursor-blink", "focus_node #t and call `start_cursor_blink_timer`",
     "call `stop_cursor_blink_timer`", None,
     ["start_cursor_blink_timer", "stop_cursor_blink_timer"], ["focus_node"]),
    ("cursor-blink-reset", None, "call `reset_cursor_blink`", None, ["reset_cursor_blink"], []),
    ("pointer-capture", "call `capture_pointer` on #t", "call `release_pointer_capture`", None,
     ["capture_pointer", "release_pointer_capture"], []),
    ("tooltip", "call `show_tooltip` with text \"tip\"", "call `hide_tooltip`", None,
     ["show_tooltip", "hide_tooltip"], []),
    ("editor-reset", "focus_node #t and text_input \"abc\"",
     "call `reset_editor_content` on #t with caret_at_end true", None,
     ["reset_editor_content"], ["focus_node", "text_input"]),
    ("selection-id", "call `add_cursor` on #t with cursor {byte: 2} and keep the id it answers",
     "call `remove_selection_by_id` with that id",
     "assert the last `remove_selection_by_id` answers `result` false (the id was already gone)",
     ["add_cursor", "remove_selection_by_id"], []),
    ("notification", "call `post_notification` with {id: \"n1\", title: \"t\"}",
     "call `withdraw_notification` with id \"n1\"",
     "assert_notification with id \"n1\" reports count 1 (withdrawing never posts)",
     ["post_notification", "withdraw_notification"], []),
    ("remote-selection", "call `set_remote_selections` for owner 7 with the one range "
     "{node: \"#t\", start_byte: 0, end_byte: 5}", "call `clear_remote_selections` for owner 7", None,
     ["set_remote_selections", "clear_remote_selections"], []),
    ("owner-color", "call `set_selection_owner_color` for owner 7 to \"#ff0000\"",
     "call `clear_selection_owner_color` for owner 7", None,
     ["set_selection_owner_color", "clear_selection_owner_color"], []),
    ("focus", "focus_node #t", "call `clear_focus`",
     "call `get_focused_node` and assert its `result` is null",
     ["clear_focus", "get_focused_node"], ["focus_node"]),
    ("media", "call `media_play` on #v", "call `media_pause` on #v",
     "call `is_media_playing` on #v and assert its `result` equals false",
     ["media_play", "media_pause", "is_media_playing"], []),
    ("pointer-lock", "call `set_pointer_lock` with locked true", "call `set_pointer_lock` with locked false",
     None, ["set_pointer_lock"], []),
    ("soft-keyboard", "call `request_soft_keyboard` with visible true",
     "call `request_soft_keyboard` with visible false",
     "call `get_keyboard_inset` and assert `result` is a number between 0 and 1e7",
     ["request_soft_keyboard", "get_keyboard_inset"], []),
    ("transient", "call `set_transient_window_open` on #u with open true",
     "call `set_transient_window_open` on #u with open false",
     "call `is_transient_window_open` on #u and assert its `result` equals false",
     ["set_transient_window_open", "is_transient_window_open"], []),
    ("audio-takeover", "call `set_system_audio_takeover` with active true",
     "call `set_system_audio_takeover` with active false", None, ["set_system_audio_takeover"], []),
    ("timer", "add_timer with timer_id 256, interval_ms 50, on the text node of #u and text \"tick\"",
     "remove_timer with timer_id 256",
     "read get_node_text_content on #u, tick_ms 200, and assert it answers that same text "
     "(a removed timer never fires again)", ["get_node_text_content"], ["add_timer", "remove_timer"]),
    ("image-cache", "snapshot_resources as \"base\", then add_image_to_cache with css_id \"bg\" "
     "(8 x 8, red)", "remove_image_from_cache with css_id \"bg\"",
     "after 3 more wait_frame steps assert_resource_counts against \"base\" reports images eq",
     [], ["add_image_to_cache", "remove_image_from_cache", "snapshot_resources"]),
    ("unmount", None, "unmount",
     "mount the fixture document again and assert_node_count on \"#u\" is 1", [], ["unmount"]),
    ("inserted-node", "insert_node a div with id \"x\" under #root, wait_frame and read #x's node "
     "index with get_node_hierarchy", "delete_node by #x's saved node index",
     "assert_node_count on \"#x\" is 0", [], ["insert_node", "delete_node"]),
    ("touch", "touch_start id 1 at the centre of #t", "touch_end id 1", None, [],
     ["touch_start", "touch_end"]),
    ("mouse", "mouse_down at the centre of #t", "mouse_up at the centre of #t",
     "call `get_current_mouse_state` and assert its answer reports no button held", ["get_current_mouse_state"],
     ["mouse_down", "mouse_up"]),
    ("text-drag", "mouse_down on the first character of #t, then mouse_move to its last character",
     "mouse_up over the last character of #t", None, [], ["mouse_down", "mouse_move", "mouse_up"]),
    ("key", "focus_node #t and key_down \"a\"", "key_up \"a\"",
     "call `get_current_keyboard_state` and assert its answer reports no key held",
     ["get_current_keyboard_state"], ["focus_node", "key_down", "key_up"]),
    ("pen", "pen_down at the centre of #t with pressure 0.5", "pen_up at the centre of #t",
     "call `is_pen_in_contact` and assert its `result` equals false", ["is_pen_in_contact"],
     ["pen_down", "pen_up"]),
    ("window-focus", "focus (the window)", "blur (the window)", "assert_window_state focused is false",
     [], ["focus", "blur"]),
    ("app-undo", "set_app_state {\"n\": 1}, commit_undo_snapshot, set_app_state {\"n\": 2}",
     "undo_app_state", None, [], ["set_app_state", "commit_undo_snapshot", "undo_app_state"]),
    ("app-redo", None, "redo_app_state", None, [], ["redo_app_state"]),
    ("text-undo", "focus_node #t and text_input \"abc\"",
     "the undo shortcut on #t (key_down \"z\" with the ctrl modifier, cmd on macOS, then key_up \"z\")",
     "assert get_node_text_content on #t answers \"hello world\" (undoing past the first edit "
     "leaves the original text)", ["get_node_text_content"], ["focus_node", "text_input", "key_down"]),
    ("text-redo", None, "focus_node #t and the redo shortcut (key_down \"z\" with ctrl and shift, cmd "
     "and shift on macOS, then key_up \"z\")",
     "assert get_node_text_content on #t answers \"hello world\" (there was nothing to redo)",
     ["get_node_text_content"], ["focus_node", "key_down"]),
]
# Every op whose name says it tears something down must have a row above, so
# a new one cannot slip past this kind unnoticed.
TEARDOWN_RE = re.compile(r"^(remove_|clear_|stop_|release_|withdraw_|hide_|undo_|redo_|cancel_|"
                         r"settle_|reset_)")


def doubles(emit, ops):
    named = {c for row in PAIRS for c in row[4]}
    missing = [o["name"] for o in ops if TEARDOWN_RE.match(o["name"]) and o["name"] not in named]
    assert not missing, ("e2e_mutate_sequences: teardown op(s) %s have no PAIRS row; add one "
                         "(setup None is fine)" % missing)
    n = 0
    for slug, setup, down, after, cbs, dops in PAIRS:
        tail = ("; then %s" % after) if after else ""
        seqs = [("never-started", "%s without anything set up first" % down)]
        if setup:
            seqs += [
                ("twice-same-frame", "%s, wait_frame, then %s twice in a row with no wait_frame in "
                 "between" % (setup, down)),
                ("twice-across-frames", "%s, wait_frame, %s, wait_frame, then %s again"
                 % (setup, down, down)),
                ("cycle", "%s, %s, %s again, then %s once more and %s twice"
                 % (setup, down, down, setup, down)),
                ("twenty", "%s, wait_frame, then %s 20 times in a row" % (setup, down)),
            ]
        else:
            seqs += [("twice", "%s twice in a row with no wait_frame in between" % down),
                     ("twenty", "%s 20 times in a row, with a wait_frame after each" % down)]
        for vslug, seq in seqs:
            emit("fuzz/double", "%s, wait_frame, then %s; %s%s. %s"
                 % (FIX, seq, REFUSE % "every one of those teardown steps", tail, survives()),
                 cb=cbs, op=dops, fam=FAM, rank=RANK)
            n += 1
    return n


# ---------------------------------------------------------------------------
# Kind 3: stale ids
# ---------------------------------------------------------------------------
# An id the engine handed out, then took back, then got handed in again.
# (slug, sequence, what must hold, callback ops, debug ops)
STALE = [
    ("timer-removed", "add_timer with timer_id 256 (interval_ms 50, on the text node of #u, text "
     "\"a\"), add_timer with timer_id 257 (interval_ms 50, on the text node of #t, text \"b\"), "
     "wait_frame, remove_timer 256, wait_frame, then remove_timer "
     "256 again", "tick_ms 200 and assert get_node_text_content on #t has changed since before the "
     "tick (timer 257 still fires: removing a stale id must not remove a live one)",
     [], ["add_timer", "remove_timer"]),
    ("timer-reused", "add_timer with timer_id 256 (interval_ms 100, on the text node of #u, text "
     "\"a\"), wait_frame, remove_timer 256, then add_timer 256 again with the same arguments",
     "call `get_timer_ids` and assert its answer names 256 exactly once",
     ["get_timer_ids"], ["add_timer", "remove_timer"]),
    ("timer-duplicate", "add_timer with timer_id 256 (interval_ms 100, on the text node of #u, text "
     "\"a\") twice in a row with no wait_frame in between",
     "call `get_timer_ids` and assert its answer names 256 exactly once",
     ["get_timer_ids"], ["add_timer"]),
    ("timer-node-deleted", "add_timer with timer_id 256 (interval_ms 50, on the text node of #t, "
     "text \"a\"), wait_frame, delete_node #t, wait_frame, tick_ms 200, then remove_timer 256",
     "assert_node_count on \"#t\" is 0 (the timer must not write a deleted node back)",
     [], ["add_timer", "delete_node", "remove_timer"]),
    ("timer-get-removed", "add_timer with timer_id 256 (interval_ms 50, on the text node of #u, text "
     "\"a\"), wait_frame, remove_timer 256, wait_frame, then call `get_timer` with timer_id 256",
     "unless refused, assert_response on its `result` is null", ["get_timer"],
     ["add_timer", "remove_timer"]),
    ("image-removed-then-used", "add_image_to_cache with css_id \"bg\" (8 x 8, red), set_node_css_override "
     "background-image to url(\"bg\") on #u, wait_frame, remove_image_from_cache \"bg\", wait_frame, "
     "then set_node_css_override background-image to url(\"bg\") on #t",
     "the frame still renders (a missing image paints nothing, it does not fail the frame)",
     [], ["add_image_to_cache", "remove_image_from_cache", "set_node_css_override"]),
    ("image-removed-twice-readded", "add_image_to_cache \"bg\" (8 x 8, red), remove_image_from_cache "
     "\"bg\", remove_image_from_cache \"bg\", then add_image_to_cache \"bg\" (8 x 8, blue)",
     "set_node_css_override background-image url(\"bg\") on #u renders and the image counter "
     "(assert_resource_counts against a snapshot taken before the first add) is ge",
     [], ["add_image_to_cache", "remove_image_from_cache", "set_node_css_override"]),
]
for _api in ("add_cursor", "add_selection_range"):
    _arg = ("cursor {byte: 2}" if _api == "add_cursor"
            else "range {start: {byte: 0}, end: {byte: 5}}")
    STALE += [
        ("%s-removed-twice" % _api, "call `%s` on #t with %s and keep the id, call "
         "`remove_selection_by_id` with it, then call it again with the same id" % (_api, _arg),
         "the second `remove_selection_by_id` answers `result` false",
         [_api, "remove_selection_by_id"], []),
        ("%s-removed-after-new" % _api, "call `%s` on #t with %s and keep the id as A, call "
         "`remove_selection_by_id` with A, call `%s` again and keep that id as B, then call "
         "`remove_selection_by_id` with A" % (_api, _arg, _api),
         "the last call answers `result` false and `get_selection_count` still counts B (B "
         "survives the stale removal: at least 1)",
         [_api, "remove_selection_by_id", "get_selection_count"], []),
        ("%s-node-deleted" % _api, "call `%s` on #t with %s and keep the id, delete_node #t, "
         "wait_frame, then call `remove_selection_by_id` with that id" % (_api, _arg),
         "assert_node_count on \"#t\" is 0", [_api, "remove_selection_by_id"], ["delete_node"]),
        ("%s-remounted" % _api, "call `%s` on #t with %s and keep the id, %s, wait_frame, then call "
         "`remove_selection_by_id` with that id" % (_api, _arg, REMOUNT),
         "call `get_selection_ranges` and assert it answers an array",
         [_api, "remove_selection_by_id", "get_selection_ranges"], ["mount"]),
    ]
for _sim, _extra in (("simulate_webview_navigation", "url \"https://example.invalid/b\""),
                     ("simulate_webview_load_finished", "no url"),
                     ("simulate_webview_title", "title \"t\""),
                     ("simulate_webview_load_failed", "reason \"timeout\"")):
    STALE += [
        ("%s-node-deleted" % _sim, "read #w's webview id with list_webviews, delete_node #w, "
         "wait_frame, then %s with that webview id and %s" % (_sim, _extra),
         "list_webviews answers no view for the deleted node (`assert_node_count` on \"#w\" is 0)",
         [], ["list_webviews", "delete_node", _sim]),
        ("%s-remounted" % _sim, "read #w's webview id with list_webviews, %s, wait_frame, then %s "
         "with that webview id and %s" % (REMOUNT, _sim, _extra),
         "list_webviews answers an empty list (the new document has no webview)",
         [], ["list_webviews", "mount", _sim]),
    ]
    STALE.append(("%s-twice" % _sim, "%s twice in a row on #w's webview id with %s" % (_sim, _extra),
                  "list_webviews still answers exactly one view", [], ["list_webviews", _sim]))
STALE += [
    ("notification-reposted", "call `post_notification` with {id: \"n1\", title: \"t\"}, call "
     "`withdraw_notification` \"n1\" twice, then post \"n1\" again",
     "assert_notification with id \"n1\" reports count 2", ["post_notification",
                                                           "withdraw_notification"], []),
    ("notification-never-posted", "call `withdraw_notification` with id \"never-posted\"",
     "assert_notification with id \"never-posted\" reports count 0",
     ["withdraw_notification"], []),
    ("doc-edit-applied-twice", "focus_node #t, text_input \"abc\", call `get_document_edit_clone` "
     "and keep the id of its edit, then call `mark_document_edit_applied` with that id twice",
     "call `get_unsynced_text_edits` and assert it answers an array",
     ["get_document_edit_clone", "mark_document_edit_applied", "get_unsynced_text_edits"], []),
    ("doc-edit-applied-unknown", "call `mark_document_edit_applied` with id 424242 (an id no edit "
     "ever had) before any edit", "call `get_unsynced_text_edits` and assert it has `len` 0",
     ["mark_document_edit_applied", "get_unsynced_text_edits"], []),
    ("revision-synced-backwards", "focus_node #t, text_input \"a\", read `get_document_text_revision` "
     "as R1, text_input \"b\", read it as R2, call `mark_text_revision_synced` with R2, then with R1",
     "`get_document_text_revision` answers a number at least R2 (marking an old revision never "
     "rewinds it)", ["get_document_text_revision", "mark_text_revision_synced"], []),
    ("revision-synced-future", "call `mark_text_revision_synced` with 18446744073709551615 (a "
     "revision never reached), then focus_node #t and text_input \"a\"",
     "call `get_unsynced_text_edits` and assert it answers an array",
     ["mark_text_revision_synced", "get_unsynced_text_edits"], []),
    ("seat-released", "mouse_down with seat 3 at the centre of #t, mouse_up with seat 3, wait_frame, "
     "then call `get_pointer_seat_state` with seat_id 3",
     "unless refused, its answer reports no button held", ["get_pointer_seat_state"],
     ["mouse_down", "mouse_up"]),
    ("seat-focus-node-deleted", "call `set_focus_for_seat` with seat_id 2 and target \"#t\", "
     "wait_frame, delete_node #t, wait_frame, then call `get_focused_node_for_seat` with seat_id 2",
     "its `result` is null or names a node other than the deleted #t",
     ["set_focus_for_seat", "get_focused_node_for_seat"], ["delete_node"]),
    ("font-hash-after-remount", "call `get_loaded_fonts` and keep the hash of its first font, %s, "
     "wait_frame, then call `get_loaded_font_bytes` with that hash" % REMOUNT,
     "unless refused, its `result` is null or a non-empty byte string",
     ["get_loaded_fonts", "get_loaded_font_bytes"], ["mount"]),
    ("route-param-after-switch", "call `switch_route` with pattern \"/a/:id\" and params {\"id\": \"7\"}, "
     "then `switch_route` with pattern \"/b\" and no params, then call `get_route_param` with key \"id\"",
     "its `result` is an empty string (the param belonged to the old route)",
     ["switch_route", "get_route_param"], []),
    ("hotkey-settled-twice", "global_hotkey \"Ctrl+Shift+K\", global_hotkey_settle it as \"failed\", "
     "then global_hotkey_settle it as \"active\"",
     "assert_global_hotkeys lists \"Ctrl+Shift+K\" exactly once (count 1)", [],
     ["global_hotkey", "global_hotkey_settle"]),
    ("hotkey-answer-after-settle", "global_hotkey \"Ctrl+Shift+K\", global_hotkey_settle it as "
     "\"active\", then global_hotkey_answer it with \"denied\"",
     "assert_global_hotkeys lists \"Ctrl+Shift+K\" exactly once (count 1)", [],
     ["global_hotkey", "global_hotkey_settle", "global_hotkey_answer"]),
    ("hotkey-registered-twice", "global_hotkey \"Ctrl+Shift+K\" twice in a row",
     "assert_global_hotkeys lists \"Ctrl+Shift+K\" exactly once (count 1)", [], ["global_hotkey"]),
    ("hotkey-unmounted", "global_hotkey \"Ctrl+Shift+K\", unmount, then global_hotkey_settle it as "
     "\"active\" and mount the fixture document again", "assert_global_hotkeys answers (`count` "
     "at most 1)", [], ["global_hotkey", "unmount", "global_hotkey_settle"]),
    ("touch-id-reused", "touch_start id 1 on #t, touch_end id 1, touch_move id 1 to the centre of #u, "
     "then touch_end id 1 again", "call `get_coalesced_touches` and assert it answers an array",
     ["get_coalesced_touches"], ["touch_start", "touch_end", "touch_move"]),
    ("hit-test-after-remount", "mouse_move to the centre of #t, wait_frame, %s, then call "
     "`get_hit_test_frame` with frames_ago 1" % REMOUNT,
     "unless refused, its answer is null or an object", ["get_hit_test_frame"],
     ["mouse_move", "mount"]),
    ("hovered-after-delete", "mouse_move to the centre of #t, wait_frame, delete_node #p, then call "
     "`get_hovered_nodes_frames_ago` with frames_ago 1",
     "its answer is an array", ["get_hovered_nodes_frames_ago"], ["mouse_move", "delete_node"]),
]


def stale_ids(emit):
    n = 0
    for slug, seq, check, cbs, dops in STALE:
        # a check that is already an op reads as one; a bare claim gets "assert that"
        if not check.startswith(("call ", "tick_ms", "assert", "set_node", "read ")):
            check = "assert that " + check
        emit("fuzz/stale-id", "%s, wait_frame, then %s; %s, then %s. %s"
             % (FIX, seq, REFUSE % "every step that hands back an id", check, survives()),
             cb=cbs, op=dops, fam=FAM, rank=RANK)
        n += 1
    return n


# ---------------------------------------------------------------------------
# Kind 4: repetition and volume
# ---------------------------------------------------------------------------
# One op over and over. 20 is unrolled by the test writer, so it runs today;
# 1000 is the volume a runaway callback produces and waits for a loop step.
COUNTS = [(20, 8 << 20), (1000, 64 << 20)]
MODES = [("in one frame", "with no wait_frame in between"),
         ("frame by frame", "with a wait_frame after each")]

# Debug ops with an exact end state to assert after the last repetition.
VOLUME_DEBUG = [
    ("set-node-text", "set_node_text on #t, each time to \"v<i>\" with i the repetition number",
     "assert get_node_text_content on #t answers the last value written", ["set_node_text"]),
    ("css-override", "set_node_css_override width on #u, alternating 10px and 20px and ending on 20px",
     "assert_layout width of #u is 20", ["set_node_css_override"]),
    ("css-override-distinct", "set_node_css_override on #u, each time a different property from "
     "width, height, color, background-color, opacity, padding-left, margin-left, border-top-width",
     "get_node_rect on #u answers numbers", ["set_node_css_override"]),
    ("classes", "set_node_classes on #u, alternating [\"a\"] and [\"b\"] and ending on [\"b\"]",
     "assert_dom contains `class=\"b\"`", ["set_node_classes"]),
    ("insert", "insert_node a span with class \"k\" under #u",
     "assert_node_count on \"#u span.k\" equals the number of repetitions", ["insert_node"]),
    ("insert-delete", "insert_node a span with id \"k\" under #u, then delete_node #k",
     "assert_node_count on \"#k\" is 0", ["insert_node", "delete_node"]),
    ("timer-add-remove", "add_timer with timer_id 256 (interval_ms 50, on the text node of #u, text "
     "\"a\") then remove_timer 256", "call `get_timer_ids` and assert its answer does not name 256",
     ["add_timer", "remove_timer"]),
    ("timer-distinct", "add_timer with timer_id 256 + i (interval_ms 1000, on the text node of #u, "
     "text \"a\")", "call `get_timer_ids` and assert its answer has `len` at least the number of "
     "repetitions", ["add_timer"]),
    ("resize", "resize alternating 200 x 150 and 400 x 300, ending on 400 x 300",
     "assert_window_state width is 400 and height is 300", ["resize"]),
    ("dpi", "dpi_changed alternating 192 and 96, ending on 96", "assert_window_state dpi is 96",
     ["dpi_changed"]),
    ("remount", "unmount then mount the fixture document again", "assert_node_count on \"#t\" is 1",
     ["unmount", "mount"]),
    ("focus-toggle", "focus_node #t then focus_node #u", "call `get_focused_node` and assert its "
     "`result.selector` contains \"#u\"", ["focus_node"]),
    ("typing", "focus_node #t once before the loop, then text_input \"x\" each time",
     "assert get_node_text_length on #t answers 11 plus the number of repetitions",
     ["focus_node", "text_input"]),
    ("scroll-by", "scroll_node_by on #s with delta_y 7", "call `get_scroll_offset_for_node` on #s "
     "and assert `result.y` is a number between 0 and 1e7 (clamped to the content)",
     ["scroll_node_by"]),
    ("image-cache", "add_image_to_cache \"bg\" (8 x 8, red) then remove_image_from_cache \"bg\"",
     "assert_resource_counts against \"base\" reports images eq", ["add_image_to_cache",
                                                                   "remove_image_from_cache"]),
    ("undo-snapshot", "set_app_state {\"n\": i} then commit_undo_snapshot",
     "assert_app_state n equals the last i", ["set_app_state", "commit_undo_snapshot"]),
    ("click", "click on the centre of #t", "assert get_node_text_content on #t answers \"hello world\"",
     ["click"]),
    ("mouse-move", "mouse_move alternating the centres of #t and #u",
     "call `get_hovered_nodes` and assert it answers an array", ["mouse_move"]),
    ("key-tab", "key_down \"Tab\" then key_up \"Tab\"",
     "call `get_focused_node` and assert it answers null or a node", ["key_down", "key_up"]),
    ("wheel", "wheel over #s with delta_y 40 alternating sign", "call "
     "`get_scroll_offset_for_node` on #s and assert `result.y` is a number between 0 and 1e7",
     ["wheel"]),
]


def volume(emit, ops):
    n = 0
    for count, mem in COUNTS:
        mb = mem >> 20
        oracle = ("then assert_resource_counts against \"base\" reports fonts le, parsed_fonts le and "
                  "images le, assert_memory_growth against \"base\" is at most %d MiB (%d bytes)"
                  % (mb, mem))
        for mslug, mtext in MODES:
            for slug, act, end, dops in VOLUME_DEBUG:
                emit("fuzz/volume", "%s, wait_frame, snapshot_resources as \"base\", then %d times %s: "
                     "%s; %s, %s, %s. %s"
                     % (FIX, count, mtext, act, REFUSE % "every repetition", oracle, end, survives()),
                     op=dops, fam=FAM, rank=RANK)
                n += 1
            for op in ops:
                name = op["name"]
                if is_query(name) or name in PURE:
                    continue
                nf = node_fields(op)
                on = (" on %s" % target_of(name)) if nf else ""
                emit("fuzz/volume", "%s, wait_frame, snapshot_resources as \"base\", then call `%s`%s "
                     "with the same valid arguments %d times %s; %s, %s. %s"
                     % (FIX, name, on, count, mtext, REFUSE % "every call", oracle, survives()),
                     cb=name, fam=FAM, rank=RANK)
                n += 1
    return n


# ---------------------------------------------------------------------------
# Kind 5: interleaving
# ---------------------------------------------------------------------------
# A gesture is a span of time in which the engine holds a node (the press
# target, the selection anchor, the scrolling container). A mutation that
# lands inside that span is where dangling state comes from.
#   (slug, opening steps, middle steps or "", closing steps, debug ops)
GESTURES = [
    ("press", "mouse_down at the centre of #t", "", "mouse_up at the centre of #t",
     ["mouse_down", "mouse_up"]),
    ("text-drag", "mouse_down on the first character of #t",
     "mouse_move to the middle of #t's text", "mouse_move to its last character, then mouse_up there",
     ["mouse_down", "mouse_move", "mouse_up"]),
    ("key-held", "focus_node #t, then key_down \"a\"", "", "key_up \"a\"",
     ["focus_node", "key_down", "key_up"]),
    ("touch", "touch_start id 1 at the centre of #t", "touch_move id 1 by 20 px to the right",
     "touch_end id 1", ["touch_start", "touch_move", "touch_end"]),
    ("pen", "pen_down at the centre of #t with pressure 0.5", "pen_move 20 px to the right",
     "pen_up there", ["pen_down", "pen_move", "pen_up"]),
    ("smooth-scroll", "scroll_into_view #last with behavior smooth", "tick_ms 16 twice (the animated "
     "scroll is still under way)", "tick_ms 16 until get_animations answers no running animation",
     ["scroll_into_view", "tick_ms"]),
    ("wheel-scroll", "wheel over #s with delta_y 120", "tick_ms 16", "tick_ms 16 ten times",
     ["wheel", "tick_ms"]),
    ("thumb-drag", "mouse_down on #s's vertical scrollbar thumb", "mouse_move 20 px down",
     "mouse_move 20 px further down, then mouse_up", ["mouse_down", "mouse_move", "mouse_up"]),
    ("seat2-press", "mouse_down with seat 2 at the centre of #t", "",
     "mouse_up with seat 2 at the centre of #t", ["mouse_down", "mouse_up"]),
]
#   (slug, hostile step, what must hold afterwards, debug ops)
HOSTILE = [
    ("delete-target", "delete_node #t", "assert_node_count on \"#t\" is 0", ["delete_node"]),
    ("delete-parent", "delete_node #p", "assert_node_count on \"#p\" and on \"#t\" are both 0",
     ["delete_node"]),
    ("delete-container", "delete_node #s", "assert_node_count on \"#s\" is 0", ["delete_node"]),
    ("text-empty", "set_node_text #t to \"\"", "assert get_node_text_content on #t answers \"\"",
     ["set_node_text"]),
    ("text-shrink", "set_node_text #t to \"h\"", "assert get_node_text_content on #t answers \"h\"",
     ["set_node_text"]),
    ("text-grow", "set_node_text #t to a run of 2000 'x' characters",
     "assert get_node_text_length on #t answers 2000", ["set_node_text"]),
    ("display-none", "set_node_css_override display to none on #p", "get_node_rect on #u answers "
     "numbers", ["set_node_css_override"]),
    ("reclass", "set_node_classes #t to [\"gone\"]", "assert_dom contains `class=\"gone\"`",
     ["set_node_classes"]),
    ("insert-before", "insert_node a div with id \"n\" under #p at position 0 (every later node index "
     "shifts)", "assert_node_count on \"#n\" is 1", ["insert_node"]),
    ("remount", REMOUNT, "assert_node_count on \"li\" is 30", ["mount"]),
    ("unmount", "unmount, then mount the fixture document again", "assert_node_count on \"#t\" is 1",
     ["unmount", "mount"]),
    ("resize-small", "resize to 120 x 80", "assert_window_state width is 120", ["resize"]),
    ("dpi", "dpi_changed to 192", "assert_window_state dpi is 192", ["dpi_changed"]),
    ("blur", "blur (the window)", "assert_window_state focused is false", ["blur"]),
    ("focus-other", "focus_node #u", "call `get_focused_node` and assert `result.selector` contains "
     "\"#u\"", ["focus_node"]),
    ("scroll-jump", "scroll_node_to #s with y 100000", "call `get_scroll_offset_for_node` on #s and "
     "assert `result.y` is a number between 0 and 1e7", ["scroll_node_to"]),
    ("theme", "set_mode to dark", "call get_mode and assert its answer contains \"dark\"",
     ["set_mode", "get_mode"]),
]


def interleave(emit, ops):
    n = 0
    for gslug, opn, mid, close, gops in GESTURES:
        spots = [("after-start", "right after the opening step")]
        if mid:
            spots.append(("before-end", "after the middle step, just before the closing step"))
        for hslug, hstep, hcheck, hops in HOSTILE:
            for sslug, stext in spots:
                if sslug == "after-start":
                    seq = "%s, then %s, then %s%s" % (opn, hstep, ("%s, then " % mid) if mid else "",
                                                     close)
                else:
                    seq = "%s, then %s, then %s, then %s" % (opn, mid, hstep, close)
                emit("fuzz/interleave", "%s, wait_frame, then with no wait_frame between the gesture's "
                     "steps: %s (the hostile step, %s, lands %s); %s, and every gesture step after it "
                     "may be refused too; then %s. %s"
                     % (FIX, seq, hstep, stext, REFUSE % "that hostile step", hcheck, survives()),
                     op=gops + hops, fam=FAM, rank=RANK)
                n += 1
        # every node-taking callback mutator, pointed at the node the gesture holds
        for op in ops:
            name = op["name"]
            nf = node_fields(op)
            if not nf or is_query(name) or name in PURE:
                continue
            tgt = "#s" if gslug in ("smooth-scroll", "wheel-scroll", "thumb-drag") else target_of(name)
            call = "call `%s` with `%s` = \"%s\"%s" % (name, nf[0], tgt, other_args(op, nf[0]))
            seq = ("%s, then %s, then %s%s" % (opn, call, ("%s, then " % mid) if mid else "", close))
            emit("fuzz/interleave", "%s, wait_frame, then with no wait_frame between the gesture's "
                 "steps: %s; %s. %s" % (FIX, seq, REFUSE % "that call", survives()),
                 cb=name, op=gops, fam=FAM, rank=RANK)
            n += 1
    # A node that holds keyboard focus disappears, then the keyboard goes on.
    after_focus = [
        ("type", "text_input \"abc\"", ["text_input"]),
        ("key", "key_down \"a\" then key_up \"a\"", ["key_down", "key_up"]),
        ("tab", "key_down \"Tab\" then key_up \"Tab\"", ["key_down", "key_up"]),
        ("paste", "paste the text \"pasted\"", ["paste"]),
        ("backspace", "key_down \"Backspace\" then key_up \"Backspace\"", ["key_down", "key_up"]),
        ("select-all", "key_down \"a\" with the ctrl modifier (cmd on macOS) then key_up \"a\"",
         ["key_down", "key_up"]),
    ]
    removals = [
        ("delete", "delete_node #t", "assert_node_count on \"#t\" is 0, call `get_focused_node` and "
         "assert its `result` is null or a node other than #t", ["delete_node"]),
        ("delete-parent", "delete_node #p", "assert_node_count on \"#t\" is 0, call `get_focused_node` "
         "and assert its `result` is null or a node other than #t", ["delete_node"]),
        ("remount", REMOUNT, "assert_node_count on \"li\" is 30 and get_node_text_content on #u still "
         "answers \"other\"", ["mount"]),
        ("hide", "set_node_css_override display to none on #t", "call `get_focused_node` and assert "
         "it answers null or a node", ["set_node_css_override"]),
    ]
    for fslug, ftext, fops in after_focus:
        for rslug, rtext, rcheck, rops in removals:
            for frame in ("no wait_frame", "a wait_frame"):
                emit("fuzz/interleave", "%s, wait_frame, focus_node #t, then %s, then with %s in "
                     "between %s; %s, then %s. %s"
                     % (FIX, rtext, frame, ftext, REFUSE % "every step after the removal", rcheck,
                        survives()), op=["focus_node"] + fops + rops, fam=FAM, rank=RANK)
                n += 1
    return n


# ---------------------------------------------------------------------------
# Kind 6: reentrancy through the callbacks the harness can run
# ---------------------------------------------------------------------------
# The only app callbacks a scenario can arm are the canned timer callback
# (rewrites a text node on each expiry) and a webview's own callbacks (run
# when a simulated report lands). The hostile op lands in the frame in which
# that callback runs, so the callback acts on state the op just changed.
TIMER = ("add_timer with timer_id 256, interval_ms 50, on the text node of #t and text \"tick\", "
         "wait_frame")


def reentrant(emit):
    n = 0
    hostile = HOSTILE + [
        ("remove-timer", "remove_timer 256", "read get_node_text_content on #t, tick_ms 200, and assert "
         "it answers that same text (the removed timer never fires again)", ["remove_timer"]),
        ("readd-timer", "add_timer 256 again with interval_ms 10", "call `get_timer_ids` and assert "
         "its answer names 256 exactly once", ["add_timer"]),
        ("set-text", "set_node_text #t to \"mine\"", "assert get_node_text_content on #t answers a "
         "string", ["set_node_text"]),
    ]
    for hslug, hstep, hcheck, hops in hostile:
        for when, wtext in (("before-expiry", "tick_ms 40 (just before the timer's next expiry), "
                             "then %s, then tick_ms 20 so the timer fires on what the hostile step "
                             "left behind"),
                            ("same-frame", "tick_ms 50 and, in the very next step with no wait_frame "
                             "in between, %s (it lands in the frame the timer callback ran in), then "
                             "tick_ms 100")):
            emit("fuzz/reentrant", "%s, wait_frame, %s, then %s; %s, then %s. %s"
                 % (FIX, TIMER, wtext % hstep, REFUSE % "that hostile step", hcheck, survives()),
                 op=["add_timer", "tick_ms"] + hops, fam=FAM, rank=RANK)
            n += 1
    # a webview report arriving after the page around it changed
    reports = [("simulate_webview_navigation", "url \"https://example.invalid/b\""),
               ("simulate_webview_title", "title \"t\""),
               ("simulate_webview_load_finished", "no url"),
               ("simulate_webview_load_failed", "reason \"timeout\"")]
    for sim, extra in reports:
        for hslug, hstep, hcheck, hops in HOSTILE:
            emit("fuzz/reentrant", "%s, wait_frame, read #w's webview id with list_webviews, then %s, "
                 "and in the very next step with no wait_frame in between %s with that webview id "
                 "and %s; %s, then %s. %s"
                 % (FIX, hstep, sim, extra, REFUSE % "both steps", hcheck, survives()),
                 op=["list_webviews", sim] + hops, fam=FAM, rank=RANK)
            n += 1
    return n


# ---------------------------------------------------------------------------
# Kind 7: mutations of existing lines
# ---------------------------------------------------------------------------
# A deterministic sample of every other family's lines, each with one hostile
# step inserted into its own scenario. The original assertions assumed no
# hostile step, so they are replaced by the survival oracle.
PER_TAG = 6
SKIP_TAG = re.compile(r"^(edge|fuzz)/")
MUT_PROBE = ("get_node_rect on the outermost element the scenario mounted answers numbers (`type` "
             "number, between -1e7 and 1e7 for x, y, width and height)")
MUTATIONS = [
    ("branch-delete", "immediately before its last input, mutation or callback step, insert "
     "delete_node on the element that step acts on (when it acts on the window, on the innermost "
     "element the scenario mounted), reading that element's node index first",
     "every later step that names the deleted element",
     "assert_node_count on the deleted element's selector is 0"),
    ("branch-repeat", "take a snapshot_resources as \"base\" just before its last input, mutation or "
     "callback step, then issue that step 200 times in a row instead of once, with no wait_frame in "
     "between", "every repetition",
     "assert_memory_growth against \"base\" is at most 64 MiB (67108864 bytes) and "
     "assert_resource_counts against \"base\" reports fonts le and images le"),
]


def _text(l):
    return l[2] if isinstance(l, tuple) else l


def mutate_lines(emit, lines):
    by_tag = {}
    for l in lines:
        line = _text(l)
        tag = line[1:line.index("]")]
        if SKIP_TAG.match(tag):
            continue
        by_tag.setdefault(tag, []).append(line[line.index("] ") + 2:])
    n = 0
    for tag in sorted(by_tag):
        pool = by_tag[tag]
        step = max(1, len(pool) // PER_TAG)
        for body in pool[::step][:PER_TAG]:
            for slug, insert, refused, check in MUTATIONS:
                emit("fuzz/%s" % slug, "take this %s scenario: «%s». Build its fixture and "
                     "steps as written, but %s; %s, and on %s. Drop the scenario's own assertions "
                     "(they assume no hostile step); instead %s. %s"
                     % (tag, body.rstrip("."), insert, REFUSE % "the inserted step", refused, check,
                        survives(MUT_PROBE)), fam=FAM, rank=RANK)
                n += 1
    return n


def generate(lines, emit):
    """Emits lines with fam="k", rank=75, tags "fuzz/<kind>"."""
    ops = load_ops()
    counts = {}
    counts["use-after-delete"] = use_after_delete(emit, ops)
    counts["double"] = doubles(emit, ops)
    counts["stale-id"] = stale_ids(emit)
    counts["volume"] = volume(emit, ops)
    counts["interleave"] = interleave(emit, ops)
    counts["reentrant"] = reentrant(emit)
    counts["branch"] = mutate_lines(emit, list(lines))
    return counts
