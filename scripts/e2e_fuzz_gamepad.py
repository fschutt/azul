#!/usr/bin/env python3
"""
e2e_fuzz_gamepad.py: gamepad lines for the e2e corpus, careful and hostile.

The headless runner has a scripted controller backend: `gamepad_connect`,
`gamepad_disconnect`, `gamepad_button` and `gamepad_axis` park a whole pad
snapshot in the app's gamepad queue, where gilrs / GCController / InputDevice
park theirs, and the runner's next event pass folds it into the gamepad
manager. Everything after the queue is the engine's own code: the manager's
change detection, `DeviceConnected` / `DeviceDisconnected` / `GamepadInput`,
the D-pad's spatial focus move, and the readers `get_gamepad_state` and
`get_primary_gamepad`.

Two kinds of line:

  * careful ("fuzz/gamepad-<kind>"): a pad does what a pad does, and the line
    asserts the exact answer (the button's bit, the axis value, which node
    the D-pad focused, which pad is primary);
  * hostile: an event for a pad that never connected, an unplug twice, an id
    at or past the u32 edge, 64 pads at once, a button bit nothing names or
    no u32 holds, an axis at NaN / infinity / past f32, a thousand events in
    one frame, events across a resize or a document swap, a reader asked
    about a pad that is gone. The hostile step carries `may_refuse` (refusing
    is a right answer, a panic is not); then the window renders, settles,
    keeps its managers consistent, and a D-pad press still moves focus.

`generate(lines, emit)` emits fam="k", rank=77, tags "fuzz/gamepad-<kind>".
`lines` is the corpus so far; this family does not branch off it.
"""

import re

FAM = "k"
RANK = 77

# A 3 x 3 grid of focusable boxes, so the D-pad has a neighbour in every
# direction from the middle, plus #u outside the grid for the probe.
FIX = ("mount a div#root (400 x 300) holding a div#grid (display: grid, three 60px columns, "
       "three 40px rows, no gap) of nine focusable boxes (tabindex 0) div#n1 to div#n9 in "
       "reading order (#n1 #n2 #n3 on the top row, #n5 in the middle), each holding its own "
       "id as text, and after the grid a div#u with the text \"other\"")

# A different document of the same kind, for the swap lines: the grid is gone,
# #u stays so the probe still reads it.
REMOUNT = ("mount a different document in its place: a div#root holding a div#row (display: "
           "flex) of two focusable boxes div#m1 and div#m2 (tabindex 0, 60 x 40 each) and a "
           "div#u with the text \"other\"")

REFUSE = "put `may_refuse` on %s: the engine may refuse it, never panic"

BUTTONS = ["south", "east", "north", "west", "left_bumper", "right_bumper", "left_trigger",
           "right_trigger", "select", "start", "mode", "left_thumb", "right_thumb", "dpad_up",
           "dpad_down", "dpad_left", "dpad_right", "misc1", "paddle1", "paddle2", "paddle3",
           "paddle4", "touchpad"]
AXES = ["left_stick_x", "left_stick_y", "right_stick_x", "right_stick_y", "left_z", "right_z"]
U32_MAX = 4294967295
U64_MAX = 18446744073709551615


# The pad the follow-up uses: inside the u32 range, and no id any line below
# connects, so its press is always a fresh edge.
FRESH_PAD = 4000000001


def dpad_still_works():
    """The follow-up that proves the gamepad path still runs end to end. It
    mounts the fixture again first, so it holds after lines that deleted,
    hid or replaced the grid."""
    return ("mount the fixture document again, wait_frame, focus_node #n5, gamepad_connect id %d, "
            "wait_frame, gamepad_button id %d \"dpad_right\" pressed true, wait_frame, call "
            "`get_focused_node` and assert its `result.selector` contains \"#n6\" (a fresh pad's "
            "D-pad press still moves focus one box right)" % (FRESH_PAD, FRESH_PAD))


def survives():
    """The tail every hostile line ends with."""
    return ("Then wait_frame, and assert the window still works: get_node_text_content on #u "
            "answers \"other\", call `get_primary_gamepad` and assert its `result` is null or an "
            "object, the window settles (assert_idle_stable after a few wait_frame steps), "
            "assert_manager_invariants holds, and finally %s" % dpad_still_works())


def state_is_sane(pad):
    return ("call `get_gamepad_state` with id %s and assert its `result` is null or an object "
            "whose `connected` has `type` bool and whose `buttons` is a number between 0 and %d"
            % (pad, U32_MAX))


# What a line names, read off its own text so the coverage counts cannot drift
# from what the line asks for.
DEBUG_OPS = ["gamepad_connect", "gamepad_disconnect", "gamepad_button", "gamepad_axis",
             "focus_node", "mount", "unmount", "resize", "dpi_changed", "delete_node",
             "set_node_css_override", "key_down", "key_up", "mouse_down", "mouse_up",
             "snapshot_resources"]
API_OPS = ["get_gamepad_state", "get_primary_gamepad", "get_focused_node", "play_haptic",
           "play_haptic_request"]


def named(names, text):
    return [o for o in names if re.search(r"(?<![a-z_])%s(?![a-z_])" % o, text)]


def put(emit, kind, body):
    """One line: the fixture, then `body`. The fixture's own "mount" is not
    counted; every other op is counted where the body names it."""
    emit("fuzz/gamepad-%s" % kind, "%s, wait_frame, then %s" % (FIX, body),
         cb=named(API_OPS, body), op=named(DEBUG_OPS, body), fam=FAM, rank=RANK)


def careful(emit, kind, text):
    put(emit, kind, text)


def hostile(emit, kind, seq, refused_what, check):
    """`seq` the exact sequence, `refused_what` which steps carry may_refuse,
    `check` what must hold besides survival (or None)."""
    mid = ("; then %s" % check) if check else ""
    put(emit, kind, "%s; %s%s. %s" % (seq, REFUSE % refused_what, mid, survives()))


# ---------------------------------------------------------------------------
# careful: what a pad does, with the exact answer
# ---------------------------------------------------------------------------
def normal(emit):
    n = 0
    for pad in (0, 1, 7, U32_MAX):
        careful(emit, "connect",
                "gamepad_connect id %d, wait_frame, call `get_gamepad_state` with id %d and assert "
                "`result.connected` equals true, `result.buttons` equals 0, `result.left_stick_x` "
                "equals 0 and `result.battery` equals -1 (not reported); then call "
                "`get_primary_gamepad` and assert `result.id` equals %d" % (pad, pad, pad))
        n += 1
    for battery in ("0", "0.25", "1"):
        careful(emit, "connect",
                "gamepad_connect id 2 with battery %s, wait_frame, call `get_gamepad_state` with "
                "id 2 and assert `result.battery` equals %s" % (battery, battery))
        n += 1
    careful(emit, "connect",
            "call `get_gamepad_state` with id 5 before any pad connected and assert its `result` "
            "is null (`type` null); call `get_primary_gamepad` and assert its `result` is null too")
    n += 1
    for i, b in enumerate(BUTTONS):
        careful(emit, "button",
                "gamepad_connect id 0, wait_frame, gamepad_button id 0 \"%s\" pressed true, "
                "wait_frame, call `get_gamepad_state` with id 0 and assert `result.buttons` equals "
                "%d and `result.pressed` has `len` 1 and `result.pressed[0]` equals \"%s\"; then "
                "gamepad_button id 0 \"%s\" pressed false, wait_frame, and assert "
                "`get_gamepad_state` id 0 answers `result.buttons` equal to 0"
                % (b, 1 << i, b, b))
        careful(emit, "button-bit",
                "gamepad_connect id 0, wait_frame, gamepad_button id 0 with `button` the bit index "
                "%d (a number, not a name) pressed true, wait_frame, call `get_gamepad_state` with "
                "id 0 and assert `result.pressed[0]` equals \"%s\" and `result.buttons` equals %d"
                % (i, b, 1 << i))
        n += 2
    for a in AXES:
        for v in ("-1", "-0.5", "0", "0.5", "1"):
            careful(emit, "axis",
                    "gamepad_connect id 0, gamepad_button id 0 \"south\" pressed true, wait_frame, "
                    "gamepad_axis id 0 \"%s\" value %s, wait_frame, call `get_gamepad_state` with "
                    "id 0 and assert `result.%s` equals %s and `result.buttons` still equals 1 (the "
                    "axis report keeps the held button)" % (a, v, a, v))
            n += 1
    careful(emit, "disconnect",
            "gamepad_connect id 3, gamepad_button id 3 \"east\" pressed true, wait_frame, "
            "gamepad_disconnect id 3, wait_frame, call `get_gamepad_state` with id 3 and assert "
            "`result.connected` equals false and `result.buttons` equals 0 (the slot is kept, an "
            "unplug reports nothing held), then call `get_primary_gamepad` and assert its `result` "
            "is null")
    careful(emit, "primary",
            "gamepad_connect id 9, gamepad_connect id 1, wait_frame, call `get_primary_gamepad` and "
            "assert `result.id` equals 9 (the first connected in arrival order, not the lowest "
            "id); gamepad_disconnect id 9, wait_frame, and assert `get_primary_gamepad` now answers "
            "`result.id` equal to 1")
    careful(emit, "two-pads",
            "gamepad_connect id 0 and id 1, gamepad_button id 0 \"south\" pressed true, "
            "gamepad_button id 1 \"east\" pressed true, gamepad_axis id 1 \"right_z\" value 0.75, "
            "wait_frame, then assert `get_gamepad_state` id 0 answers `result.buttons` equal to 1 "
            "and `result.right_z` equal to 0, and `get_gamepad_state` id 1 answers `result.buttons` "
            "equal to 2 and `result.right_z` equal to 0.75 (the pads never share state)")
    careful(emit, "reconnect",
            "gamepad_connect id 4, gamepad_button id 4 \"north\" pressed true, wait_frame, "
            "gamepad_disconnect id 4, wait_frame, gamepad_connect id 4, wait_frame, call "
            "`get_gamepad_state` with id 4 and assert `result.connected` equals true and "
            "`result.buttons` equals 0, and `get_primary_gamepad` answers `result.id` equal to 4")
    careful(emit, "same-frame",
            "with no wait_frame in between: gamepad_connect id 6, gamepad_button id 6 \"west\" "
            "pressed true, gamepad_axis id 6 \"left_stick_y\" value -1; then wait_frame and assert "
            "`get_gamepad_state` id 6 answers `result.connected` true, `result.buttons` equal to 8 "
            "and `result.left_stick_y` equal to -1 (each report builds on the one before it)")
    n += 5
    n += dpad(emit)
    return n


DIRS = [("dpad_up", "#n2"), ("dpad_down", "#n8"), ("dpad_left", "#n4"), ("dpad_right", "#n6")]
EDGES = [("#n2", "dpad_up"), ("#n8", "dpad_down"), ("#n4", "dpad_left"), ("#n6", "dpad_right")]


def dpad(emit):
    n = 0
    for b, target in DIRS:
        careful(emit, "dpad",
                "focus_node #n5, gamepad_connect id 0, wait_frame, gamepad_button id 0 \"%s\" "
                "pressed true, wait_frame, call `get_focused_node` and assert its "
                "`result.selector` contains \"%s\"" % (b, target))
        careful(emit, "dpad-held",
                "focus_node #n5, gamepad_connect id 0, wait_frame, gamepad_button id 0 \"%s\" "
                "pressed true, wait_frame, then while it is still held gamepad_axis id 0 "
                "\"left_stick_x\" value 0.3, wait_frame, gamepad_axis id 0 \"left_stick_x\" value "
                "0.6, wait_frame, and assert `get_focused_node` answers `result.selector` "
                "containing \"%s\" (a held button moves focus once, not once per report)"
                % (b, target))
        careful(emit, "dpad-repress",
                "focus_node #n5, gamepad_connect id 0, wait_frame, gamepad_button id 0 \"%s\" "
                "pressed true, wait_frame, gamepad_button id 0 \"%s\" pressed false, wait_frame, "
                "focus_node #n5 again, gamepad_button id 0 \"%s\" pressed true, wait_frame, and "
                "assert `get_focused_node` answers `result.selector` containing \"%s\" (a release "
                "and a new press is a new move)" % (b, b, b, target))
        n += 3
    for start, b in EDGES:
        careful(emit, "dpad-edge",
                "focus_node %s, gamepad_connect id 0, wait_frame, gamepad_button id 0 \"%s\" "
                "pressed true, wait_frame, then assert `get_focused_node` answers "
                "`result.selector` containing \"%s\" (no box lies that way, so focus stays)"
                % (start, b, start))
        n += 1
    careful(emit, "dpad-diagonal",
            "focus_node #n5, gamepad_connect id 0, wait_frame, then with no wait_frame in between "
            "gamepad_button id 0 \"dpad_up\" pressed true and gamepad_button id 0 \"dpad_right\" "
            "pressed true, wait_frame, and assert `get_focused_node` answers `result.selector` "
            "containing \"#n2\" (both went down in one pass: vertical wins)")
    careful(emit, "dpad-two-pads",
            "focus_node #n5, gamepad_connect id 0 and id 1, wait_frame, gamepad_button id 1 "
            "\"dpad_left\" pressed true, wait_frame, and assert `get_focused_node` answers "
            "`result.selector` containing \"#n4\" (any pad's D-pad navigates)")
    careful(emit, "dpad-face",
            "focus_node #n5, gamepad_connect id 0, wait_frame, gamepad_button id 0 \"south\" "
            "pressed true, wait_frame, and assert `get_focused_node` still answers "
            "`result.selector` containing \"#n5\" (a face button moves nothing)")
    careful(emit, "dpad-stick",
            "focus_node #n5, gamepad_connect id 0, wait_frame, gamepad_axis id 0 \"left_stick_x\" "
            "value 1, wait_frame, and assert `get_focused_node` still answers `result.selector` "
            "containing \"#n5\" (the stick is not bound to focus)")
    n += 4
    for pattern in ("impact_light", "success", "error", "rise"):
        careful(emit, "haptic",
                "gamepad_connect id 0, wait_frame, call `play_haptic` with pattern \"%s\" and "
                "target {gamepad: 0}, wait_frame, and assert `get_gamepad_state` id 0 still answers "
                "`result.connected` true (a rumble request changes no pad state)" % pattern)
        n += 1
    return n


# ---------------------------------------------------------------------------
# hostile: wrong order, wrong ids, junk values, volume
# ---------------------------------------------------------------------------
def never_connected(emit):
    n = 0
    seqs = [
        ("button", "gamepad_button id 11 \"south\" pressed true for a pad that never connected"),
        ("dpad", "focus_node #n5, then gamepad_button id 11 \"dpad_right\" pressed true for a pad "
         "that never connected"),
        ("release", "gamepad_button id 11 \"east\" pressed false for a pad that never connected"),
        ("axis", "gamepad_axis id 11 \"left_stick_x\" value 0.5 for a pad that never connected"),
        ("disconnect", "gamepad_disconnect id 11 for a pad that never connected"),
        ("then-connect", "gamepad_button id 11 \"start\" pressed true for a pad that never "
         "connected, wait_frame, then gamepad_connect id 11"),
    ]
    for slug, seq in seqs:
        hostile(emit, "never-connected", seq, "every gamepad step", state_is_sane(11))
        n += 1
    for frame in ("no wait_frame", "a wait_frame"):
        hostile(emit, "never-connected",
                "gamepad_connect id 0, then with %s in between gamepad_button id 12 \"dpad_down\" "
                "pressed true and gamepad_axis id 13 \"right_z\" value 1 (ids 12 and 13 never "
                "connected)" % frame, "every gamepad step",
                "call `get_gamepad_state` with id 0 and assert `result.connected` equals true and "
                "`result.buttons` equals 0 (reports for other ids never touch pad 0)")
        n += 1
    return n


def double_ops(emit):
    n = 0
    seqs = [
        ("disconnect-twice-same-frame", "gamepad_connect id 3, wait_frame, then gamepad_disconnect "
         "id 3 twice in a row with no wait_frame in between",
         "call `get_gamepad_state` with id 3 and assert `result.connected` equals false"),
        ("disconnect-twice-across-frames", "gamepad_connect id 3, wait_frame, gamepad_disconnect "
         "id 3, wait_frame, then gamepad_disconnect id 3 again",
         "call `get_gamepad_state` with id 3 and assert `result.connected` equals false"),
        ("connect-twice", "gamepad_connect id 3 twice in a row with no wait_frame in between",
         "call `get_gamepad_state` with id 3 and assert `result.connected` equals true"),
        ("connect-twice-held", "gamepad_connect id 3, gamepad_button id 3 \"south\" pressed true, "
         "wait_frame, then gamepad_connect id 3 again (a connect report for a pad already there)",
         "call `get_gamepad_state` with id 3 and assert `result.connected` equals true and "
         "`result.buttons` equals 0 (the new report holds nothing)"),
        ("connect-disconnect-same-frame", "gamepad_connect id 3 and gamepad_disconnect id 3 with no "
         "wait_frame in between",
         "call `get_gamepad_state` with id 3 and assert `result.connected` equals false"),
        ("cycle-20", "gamepad_connect id 3 then gamepad_disconnect id 3, 20 times in a row with "
         "no wait_frame in between, ending disconnected",
         "call `get_gamepad_state` with id 3 and assert `result.connected` equals false"),
        ("cycle-20-frames", "gamepad_connect id 3, wait_frame, gamepad_disconnect id 3, wait_frame, "
         "20 times over, ending disconnected",
         "call `get_gamepad_state` with id 3 and assert `result.connected` equals false"),
        ("reconnect-held", "gamepad_connect id 3, gamepad_button id 3 \"dpad_up\" pressed true, "
         "wait_frame, gamepad_disconnect id 3, gamepad_connect id 3 with no wait_frame in between",
         "call `get_gamepad_state` with id 3 and assert `result.connected` equals true and "
         "`result.buttons` equals 0"),
        ("press-after-disconnect", "gamepad_connect id 3, wait_frame, gamepad_disconnect id 3, "
         "wait_frame, then gamepad_button id 3 \"south\" pressed true (a report for an unplugged pad)",
         "call `get_primary_gamepad` and assert its `result` is null (an unplugged pad is never "
         "primary)"),
        ("axis-after-disconnect", "gamepad_connect id 3, wait_frame, gamepad_disconnect id 3, "
         "wait_frame, then gamepad_axis id 3 \"left_stick_y\" value 1",
         "call `get_primary_gamepad` and assert its `result` is null"),
        ("release-unpressed", "gamepad_connect id 3, wait_frame, then gamepad_button id 3 "
         "\"south\" pressed false 5 times in a row",
         "call `get_gamepad_state` with id 3 and assert `result.buttons` equals 0"),
        ("press-twice", "gamepad_connect id 3, wait_frame, then gamepad_button id 3 \"south\" "
         "pressed true twice in a row with no wait_frame in between",
         "call `get_gamepad_state` with id 3 and assert `result.buttons` equals 1"),
    ]
    for slug, seq, check in seqs:
        hostile(emit, "double", seq, "every gamepad step", check)
        n += 1
    return n


def edge_ids(emit):
    n = 0
    ops = [("connect", "gamepad_connect id %s"),
           ("disconnect", "gamepad_disconnect id %s"),
           ("button", "gamepad_button id %s \"south\" pressed true"),
           ("axis", "gamepad_axis id %s \"left_stick_x\" value 0.5")]
    for slug, op in ops:
        # u32::MAX is the last id the engine holds; past it the op refuses
        hostile(emit, "id-u32-max", "gamepad_connect id %d, wait_frame, then %s"
                % (U32_MAX, op % U32_MAX), "that last step", state_is_sane(U32_MAX))
        hostile(emit, "id-u64-max", "%s (past the u32 the engine's GamepadId holds, so the op "
                "refuses it)" % (op % U64_MAX), "that step",
                "call `get_primary_gamepad` and assert its `result` is null (nothing was "
                "reported)")
        hostile(emit, "id-u32-plus-one", "%s (one past the u32 range)" % (op % (U32_MAX + 1)),
                "that step", "call `get_gamepad_state` with id 0 and assert its `result` is null "
                "(the id was not wrapped onto pad 0)")
        n += 3
    hostile(emit, "id-reader", "gamepad_connect id 1, wait_frame, then call `get_gamepad_state` "
            "with id %d" % U64_MAX, "that call", None)
    hostile(emit, "id-reader", "gamepad_connect id 1, wait_frame, then call `get_gamepad_state` "
            "with id -1", "that call", None)
    hostile(emit, "id-reader", "call `play_haptic` with pattern \"impact_heavy\" and target "
            "{gamepad: %d} (no such pad)" % U32_MAX, "that call", None)
    hostile(emit, "id-reader", "gamepad_connect id 0, wait_frame, gamepad_disconnect id 0, then "
            "call `play_haptic` with pattern \"impact_heavy\" and target {gamepad: 0} (a rumble "
            "for an unplugged pad)", "that call", None)
    for req in ("{pattern: \"impact_heavy\", target: {gamepad: 0}, intensity: \"NaN\", "
                "duration_ms: 4294967295}",
                "{pattern: \"rise\", target: {gamepad: 0}, intensity: 1e39, duration_ms: 0}",
                "{pattern: \"fall\", target: {gamepad: 0}, intensity: -1}"):
        hostile(emit, "haptic", "gamepad_connect id 0, wait_frame, then call `play_haptic_request` "
                "with request %s" % req, "that call", None)
        n += 1
    return n + 4


def many_pads(emit):
    n = 0
    for count in (64, 256):
        hostile(emit, "many-pads", "%d gamepad_connect steps with ids 0 through %d and no "
                "wait_frame in between" % (count, count - 1), "every connect",
                "call `get_primary_gamepad` and assert `result.id` equals 0, and "
                "`get_gamepad_state` id %d answers `result.connected` true" % (count - 1))
        hostile(emit, "many-pads", "%d gamepad_connect steps with ids 0 through %d, each followed "
                "by a wait_frame" % (count, count - 1), "every connect",
                "call `get_gamepad_state` with id %d and assert `result.connected` equals true"
                % (count // 2))
        hostile(emit, "many-pads", "%d gamepad_connect steps with ids 0 through %d, wait_frame, "
                "then %d gamepad_disconnect steps for the same ids with no wait_frame in between"
                % (count, count - 1, count), "every step",
                "call `get_primary_gamepad` and assert its `result` is null (every pad is unplugged)")
        hostile(emit, "many-pads", "%d gamepad_connect steps with ids 0 through %d, wait_frame, "
                "then gamepad_button \"dpad_right\" pressed true for each of those ids with no "
                "wait_frame in between (all presses in one pass)" % (count, count - 1),
                "every step", "call `get_gamepad_state` with id 63 and assert `result.buttons` "
                "equals 65536")
        hostile(emit, "many-pads", "%d gamepad_connect steps with ids spread over the u32 range "
                "(id i * 16777216 for i from 0 to %d), wait_frame, then gamepad_axis \"left_z\" "
                "value 1 for each of those ids" % (count, count - 1), "every step",
                "call `get_primary_gamepad` and assert `result.id` equals 0")
        n += 5
    return n


def junk_buttons(emit):
    n = 0
    # bits a u32 holds but no button names reach the engine
    for bit in range(len(BUTTONS), 32):
        hostile(emit, "button-unnamed", "gamepad_connect id 0, wait_frame, then gamepad_button "
                "id 0 with `button` the bit index %d (no button has it) pressed true"
                % bit, "that step",
                "call `get_gamepad_state` with id 0 and, unless the press was refused, assert "
                "`result.buttons` equals %d"
                % (1 << bit))
        n += 1
    junk = [("32", "the first bit past a u32"), ("63", "a u64's last bit"),
            ("4294967295", "u32::MAX as a bit index"), (str(U64_MAX), "u64::MAX as a bit index"),
            ("-1", "a negative index"), ("1.5", "a fractional index"), ("\"\"", "an empty name"),
            ("\"DPAD_UP\"", "a name in the wrong case"), ("\"jump\"", "a name no button has"),
            ("null", "null"), ("true", "a bool"), ("[0]", "an array")]
    for value, what in junk:
        hostile(emit, "button-junk", "gamepad_connect id 0, wait_frame, then gamepad_button id 0 "
                "with `button` %s (%s) pressed true" % (value, what), "that step",
                "call `get_gamepad_state` with id 0 and assert `result.buttons` equals 0 (a refused "
                "report changes nothing)")
        n += 1
    hostile(emit, "button-junk", "gamepad_connect id 0, wait_frame, then gamepad_button id 0 on "
            "every bit index from 0 to 31 pressed true with no wait_frame in between",
            "every step", "call `get_gamepad_state` with id 0 and assert `result.buttons` equals "
            "%d" % U32_MAX)
    hostile(emit, "button-junk", "focus_node #n5, gamepad_connect id 0, wait_frame, then press "
            "all four D-pad buttons on pad 0 with no wait_frame in between", "every step",
            "call `get_focused_node` and assert `result.selector` contains \"#n2\" (up wins over "
            "every other direction)")
    return n + 2


AXIS_JUNK = [("\"NaN\"", "NaN"), ("\"inf\"", "infinity"), ("\"-inf\"", "negative infinity"),
             ("1e39", "past f32::MAX: infinity once converted"), ("-1e39", "past -f32::MAX"),
             ("3.4e38", "near f32::MAX"), ("1.0000001", "just past 1"), ("-1.0000001", "just past -1"),
             ("2", "twice the range"), ("-2", "twice the range, negative"),
             ("1e-45", "the smallest subnormal"), ("-0.0", "negative zero")]


def junk_axes(emit):
    n = 0
    for a in AXES:
        for value, what in AXIS_JUNK:
            hostile(emit, "axis-junk", "gamepad_connect id 0, wait_frame, then gamepad_axis id 0 "
                    "\"%s\" value %s (%s)" % (a, value, what), "that step",
                    "call `get_gamepad_state` with id 0 and assert `result.connected` equals true "
                    "and `result.%s` is a number or one of \"NaN\", \"inf\", \"-inf\"" % a)
            n += 1
    for value, what in AXIS_JUNK[:5]:
        hostile(emit, "axis-junk", "gamepad_connect id 0, wait_frame, gamepad_axis id 0 "
                "\"left_stick_x\" value %s (%s), wait_frame, then the same report again (a stuck "
                "axis)" % (value, what), "both axis steps",
                "assert the window settles (assert_idle_stable within 5 frames: an unchanging "
                "stuck axis must not look like new input every frame)")
        hostile(emit, "battery-junk", "gamepad_connect id 0 with battery %s (%s)" % (value, what),
                "that step", state_is_sane(0))
        n += 2
    for value in ("-5", "2"):
        hostile(emit, "battery-junk", "gamepad_connect id 0 with battery %s (outside 0..1 and not "
                "the -1 of \"not reported\")" % value, "that step", state_is_sane(0))
        n += 1
    for name in ("\"throttle\"", "\"\"", "\"LEFT_STICK_X\"", "\"battery\""):
        hostile(emit, "axis-junk", "gamepad_connect id 0, wait_frame, then gamepad_axis id 0 with "
                "`axis` %s value 0.5 (no such axis)" % name, "that step",
                "call `get_gamepad_state` with id 0 and assert `result.left_stick_x` equals 0")
        n += 1
    return n


def volume(emit):
    n = 0
    for a in AXES:
        for value in ("0.5", "\"NaN\"", "1e39"):
            hostile(emit, "volume", "gamepad_connect id 0, wait_frame, snapshot_resources as "
                    "\"base\", then gamepad_axis id 0 \"%s\" value %s as ONE step with `repeat` "
                    "1000 (1000 identical reports before the next frame)" % (a, value),
                    "that step",
                    "assert_memory_growth against \"base\" is at most 8 MiB (8388608 bytes)")
            n += 1
    for a in ("left_stick_x", "right_z"):
        hostile(emit, "volume", "gamepad_connect id 0, wait_frame, then gamepad_axis id 0 \"%s\" "
                "value 0.25 as ONE step with `repeat` 1000 and `frame_each` true (a frame after "
                "every report)" % a, "that step",
                "call `get_gamepad_state` with id 0 and assert `result.%s` equals 0.25" % a)
        hostile(emit, "volume", "gamepad_connect id 0, wait_frame, then 1000 gamepad_axis id 0 "
                "\"%s\" steps with no wait_frame in between, the value alternating 1 and -1 and "
                "ending on -1" % a, "every step",
                "call `get_gamepad_state` with id 0 and assert `result.%s` equals -1 (the last "
                "report wins)" % a)
        n += 2
    hostile(emit, "volume", "focus_node #n4, gamepad_connect id 0, wait_frame, then gamepad_button "
            "id 0 \"dpad_right\" pressed true as ONE step with `repeat` 1000 (one press, then 999 "
            "reports of the same held button)", "that step",
            "call `get_focused_node` and assert `result.selector` contains \"#n5\" (the held button "
            "moved focus exactly once, not on to #n6)")
    hostile(emit, "volume", "gamepad_connect id 0 as ONE step with `repeat` 1000", "that step",
            "call `get_gamepad_state` with id 0 and assert `result.connected` equals true")
    hostile(emit, "volume", "gamepad_connect id 0, wait_frame, then gamepad_disconnect id 0 as ONE "
            "step with `repeat` 1000", "that step",
            "call `get_primary_gamepad` and assert its `result` is null")
    hostile(emit, "volume", "gamepad_connect id 0, wait_frame, then 1000 gamepad_button id 0 "
            "\"south\" steps with no wait_frame in between, alternating pressed true and false and "
            "ending released", "every step",
            "call `get_gamepad_state` with id 0 and assert `result.buttons` equals 0")
    hostile(emit, "volume", "focus_node #n1, gamepad_connect id 0, wait_frame, then 1000 "
            "gamepad_button id 0 \"dpad_right\" steps with a wait_frame after each, alternating "
            "pressed true and false", "every step",
            "call `get_focused_node` and assert `result.selector` contains \"#n3\" (focus walked "
            "right to the end of the row and stayed there)")
    return n + 5


def interleave(emit):
    n = 0
    during = [
        ("resize", "resize to 120 x 90", "resize back to 400 x 300 and assert the window renders"),
        ("resize-zero", "resize to 0 x 0", "resize back to 400 x 300 and assert the window renders"),
        ("dpi", "dpi_changed to 192", "dpi_changed back to 96 and assert the window renders"),
        ("remount", REMOUNT, "assert_node_count on \"#m1\" is 1 and call `get_focused_node` and "
         "assert its `result` is null or names a node of the new document"),
        ("unmount", "unmount", "mount the fixture document again and assert_node_count on \"#n5\" "
         "is 1"),
        ("delete-focused", "delete_node #n5 (the box that has focus)", "assert_node_count on "
         "\"#n5\" is 0"),
        ("delete-target", "delete_node #n6 (the box the D-pad would move to)", "assert_node_count on "
         "\"#n6\" is 0 and call `get_focused_node` and assert its `result` is null or a live node"),
        ("hide-grid", "set_node_css_override display to none on #grid", "call `get_focused_node` "
         "and assert it answers null or a node"),
        ("tab", "key_down \"Tab\" then key_up \"Tab\"", "call `get_focused_node` and assert it "
         "answers null or a node"),
        ("mouse-held", "mouse_down at the centre of #n1", "mouse_up at the centre of #n1 and assert "
         "`get_focused_node` answers null or a node"),
    ]
    events = [
        ("dpad", "gamepad_button id 0 \"dpad_right\" pressed true"),
        ("connect", "gamepad_connect id 21"),
        ("disconnect", "gamepad_disconnect id 0"),
        ("axis", "gamepad_axis id 0 \"left_stick_x\" value \"NaN\""),
    ]
    for dslug, dstep, dcheck in during:
        for eslug, estep in events:
            for order, text in (("before", "%s, then %s" % (dstep, estep)),
                                ("after", "%s, then %s" % (estep, dstep))):
                hostile(emit, "interleave", "focus_node #n5, gamepad_connect id 0, wait_frame, "
                        "then with no wait_frame in between %s" % text,
                        "every step after the first wait_frame", dcheck)
                n += 1
    return n


def stale_readers(emit):
    n = 0
    seqs = [
        ("disconnected", "gamepad_connect id 5, wait_frame, gamepad_disconnect id 5, wait_frame, "
         "then call `get_gamepad_state` with id 5",
         "unless it was refused, assert its `result` is null or an object whose `connected` "
         "equals false"),
        ("disconnected-same-frame", "gamepad_connect id 5, wait_frame, then gamepad_disconnect id 5 "
         "and in the very next step with no wait_frame in between call `get_gamepad_state` with "
         "id 5", "unless it was refused, assert its `result.connected` has `type` bool"),
        ("after-remount", "gamepad_connect id 5, wait_frame, %s, wait_frame, then call "
         "`get_gamepad_state` with id 5" % REMOUNT,
         "assert its `result.connected` equals true (a pad belongs to the app, not to the "
         "document)"),
        ("after-unmount", "gamepad_connect id 5, wait_frame, unmount, wait_frame, then call "
         "`get_gamepad_state` with id 5", "assert its `result.connected` equals true"),
        ("disconnected-primary", "gamepad_connect id 5, wait_frame, keep `get_primary_gamepad`'s "
         "`result.id`, gamepad_disconnect id 5, wait_frame, then call `get_gamepad_state` with that "
         "kept id", "unless it was refused, assert its `result` is null or an object whose "
         "`connected` equals false"),
        ("reconnected", "gamepad_connect id 5, wait_frame, gamepad_disconnect id 5, wait_frame, "
         "gamepad_connect id 5, wait_frame, then call `get_gamepad_state` with id 5",
         "assert its `result.connected` equals true"),
        ("other-id", "gamepad_connect id 5, wait_frame, gamepad_disconnect id 5, wait_frame, then "
         "call `get_gamepad_state` with id 6 (never seen)", "assert its `result` is null"),
        ("haptic-stale", "gamepad_connect id 5, wait_frame, gamepad_disconnect id 5, wait_frame, "
         "then call `play_haptic` with pattern \"warning\" and target {gamepad: 5}",
         "call `get_gamepad_state` with id 5 and assert `result.connected` equals false"),
    ]
    for slug, seq, check in seqs:
        hostile(emit, "stale-reader", seq, "the call on the stale id", check)
        n += 1
    return n


def generate(lines, emit):
    """Emits lines with fam="k", rank=77, tags "fuzz/gamepad-<kind>"."""
    del lines  # this family does not branch off the corpus
    counts = {}
    counts["normal"] = normal(emit)
    counts["never-connected"] = never_connected(emit)
    counts["double"] = double_ops(emit)
    counts["ids"] = edge_ids(emit)
    counts["many-pads"] = many_pads(emit)
    counts["buttons"] = junk_buttons(emit)
    counts["axes"] = junk_axes(emit)
    counts["volume"] = volume(emit)
    counts["interleave"] = interleave(emit)
    counts["stale"] = stale_readers(emit)
    return counts
