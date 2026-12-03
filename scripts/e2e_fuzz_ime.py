#!/usr/bin/env python3
"""
e2e_fuzz_ime.py: input-method composition lines for the e2e corpus.

An input method (Japanese, Chinese, Korean keyboards, dictation, the emoji
picker) does not type characters: it shows uncommitted text (the preedit) at
the caret, replaces it as the user goes on, and then commits or cancels it.
The ops are `ime_composition_update` (the preedit and the IME's caret inside
it), `ime_composition_commit` and `ime_composition_cancel`; the callback ops
`is_composing`, `get_composition_text` and `get_composition_cursor` read the
composition back.

Two kinds of line. The normal ones compose and commit on a known text at a
known caret and assert the exact text that results: the committed text lands
once, at the caret, and the preedit itself is never written. The hostile ones
run the steps in the wrong order, with junk text or offsets, a thousand times,
or with the document changing under the composition (the node deleted,
blurred, retyped, the window resized, a click, Enter or undo in between). The
oracle there is the same as for the other fuzz lines: the hostile step carries
`may_refuse` (refusing is a right answer, a panic is not), then the window
renders, settles and keeps its managers consistent, and a follow-up read is
sane. Every line closes the composition before the probe, so the probe can
insist it is closed.

All text is written JSON-escaped (\\u306b, not the character), because the
corpus key drops non-ASCII and two lines differing only in their text must
stay two lines.

`generate(lines, emit)` is called by gen_e2e_cases.py; `lines` is unused.
"""

import json

FAM = "k"
RANK = 76

IME_OPS = ["ime_composition_update", "ime_composition_commit", "ime_composition_cancel"]
READERS = ["is_composing", "get_composition_text", "get_node_text_content"]


def q(s):
    """A string as the line writes it: JSON, ASCII only."""
    return json.dumps(s, ensure_ascii=True)


def nbytes(s):
    return len(s.encode("utf-8"))


def insert_at(text, byte, ins):
    b = text.encode("utf-8")
    return (b[:byte] + ins.encode("utf-8") + b[byte:]).decode("utf-8")


# (slug, text of #t, what it is, caret byte offsets on cluster boundaries)
FIXTURES = [
    ("ascii", "hello world", "11 bytes of ASCII", [0, 5, 11]),
    ("cjk", "\u65e5\u672c\u8a9e", "3 CJK characters, 9 bytes", [0, 3, 9]),
    ("emoji", "a\U0001F468\u200D\U0001F469\u200D\U0001F467b",
     "one family emoji ZWJ sequence of 18 bytes between two ASCII letters, 20 bytes", [0, 1, 19, 20]),
    ("rtl", "\u05e9\u05dc\u05d5\u05dd", "a Hebrew word of 4 letters, 8 bytes, in a dir=\"rtl\" paragraph",
     [0, 4, 8]),
    ("empty", "", "no text at all, 0 bytes", [0]),
]
FIX_BY = {f[0]: f for f in FIXTURES}


def fixture(slug):
    _, text, what, _ = FIX_BY[slug]
    rtl = " dir=\"rtl\"" if slug == "rtl" else ""
    return ("mount a div#root (400 x 300) holding, in this order, a contenteditable p#t%s with the text "
            "%s (%s), a div#u with the text \"other\" and a button#b with the text \"elsewhere\""
            % (rtl, q(text), what))


def setup(slug, caret):
    return ("%s, wait_frame, focus_node #t, place the caret with move_cursor {\"node_id\": \"#t\", "
            "\"cursor\": %d} and wait_frame" % (fixture(slug), caret))


def update(text, cursor=None):
    if cursor is None:
        return "ime_composition_update {\"text\": %s}" % q(text)
    return ("ime_composition_update {\"text\": %s, \"cursor_begin\": %s, \"cursor_end\": %s}"
            % (q(text), cursor[0], cursor[1]))


def commit(text):
    return "ime_composition_commit {\"text\": %s}" % q(text)


CANCEL = "ime_composition_cancel"

CLOSED = ("is_composing answers false (`result` equals false) and get_composition_text answers null "
          "(`result` is `type` null)")


def text_is(expected):
    return "get_node_text_content on #t is exactly %s" % q(expected)


def probe():
    return "get_node_text_content on #u answers \"other\""


def survives():
    return ("Then wait_frame, and assert the window still works: %s, the window settles "
            "(assert_idle_stable after a few wait_frame steps) and assert_manager_invariants holds"
            % probe())


def refuse(what):
    return "put `may_refuse` on %s: the engine may refuse it, never panic" % what


# Preedit runs an IME sends while the user types one word: each one replaces
# the last. Hiragana, so none of them is ever the committed (kanji) text.
PREEDITS = [
    ("one-step", ["\u306b"]),
    ("growing", ["\u306b", "\u306b\u307b", "\u306b\u307b\u3093"]),
    ("shrinking", ["\u306b\u307b\u3093", "\u306b\u307b", "\u306b"]),
]
COMMITS = [
    ("kanji", "\u65e5\u672c"),
    ("ascii", "x"),
    ("emoji", "\U0001F44D"),
    ("hangul", "\ud55c"),
]


def steps_of(preedits):
    """Each preedit, then the readers that say it is shown and not written."""
    out = []
    for i, p in enumerate(preedits):
        out.append("send %s and wait_frame, then assert is_composing answers true and "
                   "get_composition_text answers %s%s"
                   % (update(p), q(p), "" if i else " (the first update opened the composition)"))
    return ", ".join(out)


# ---------------------------------------------------------------------------
# Normal compositions: the exact text after a commit or a cancel
# ---------------------------------------------------------------------------
def normal(emit):
    n = 0
    for slug, text, _, carets in FIXTURES:
        for caret in carets:
            for pslug, preedits in PREEDITS:
                for cslug, ctext in COMMITS:
                    emit("fuzz/ime-normal",
                         "%s, then %s; while composing, %s (the preedit is shown, never written). Then "
                         "send %s and wait_frame, and assert %s (the original text with %s inserted "
                         "once, at byte %d), %s, and no preedit text appears in #t. %s"
                         % (setup(slug, caret), steps_of(preedits), text_is(text), commit(ctext),
                            text_is(insert_at(text, caret, ctext)), q(ctext), caret, CLOSED,
                            survives()),
                         op=["mount", "focus_node", "wait_frame"] + IME_OPS[:2],
                         cb=READERS + ["move_cursor"], fam=FAM, rank=RANK)
                    n += 1
                emit("fuzz/ime-normal",
                     "%s, then %s; then send %s and wait_frame, and assert %s (a cancelled composition "
                     "inserts nothing) and %s. %s"
                     % (setup(slug, caret), steps_of(preedits), CANCEL, text_is(text), CLOSED,
                        survives()),
                     op=["mount", "focus_node", "wait_frame", IME_OPS[0], IME_OPS[2]],
                     cb=READERS + ["move_cursor"], fam=FAM, rank=RANK)
                n += 1
    return n


# ---------------------------------------------------------------------------
# Steps in the wrong order: every outcome is still exact
# ---------------------------------------------------------------------------
P1, P2, X, Y = "\u304b\u306a", "\u3072\u3089", "\u6f22", "\u5b57"


def order_cases(text, caret):
    """(slug, steps, the text #t holds at the end, a note on why)"""
    ins = lambda s: insert_at(text, caret, s)  # noqa: E731
    return [
        ("commit-without-start",
         "send %s with no composition open" % commit(X), ins(X),
         "an IME may commit a key directly, so the commit inserts"),
        ("cancel-without-start",
         "send %s with no composition open" % CANCEL, text, "there was nothing to cancel"),
        ("update-after-commit",
         "send %s, wait_frame, %s, wait_frame, then %s, wait_frame, assert is_composing answers true "
         "and get_composition_text answers %s (a new composition), then %s"
         % (update(P1), commit(X), update(P2), q(P2), CANCEL), ins(X),
         "the second composition was cancelled, so only the first commit is in the text"),
        ("start-twice",
         "send the opening %s twice in a row with a wait_frame after each, assert is_composing "
         "answers true and get_composition_text answers %s (the second is an update, not a second "
         "composition), then %s" % (update(P1), q(P1), commit(X)), ins(X),
         "one composition, one commit"),
        ("cancel-twice",
         "send %s, wait_frame, %s, wait_frame, then %s again" % (update(P1), CANCEL, CANCEL), text,
         "the second cancel has nothing to cancel"),
        ("commit-twice",
         "send %s, wait_frame, %s, wait_frame, then %s" % (update(P1), commit(X), commit(Y)),
         ins(X + Y), "the second commit inserts directly after the first"),
        ("commit-empty",
         "send %s, wait_frame, then %s" % (update(P1), commit("")), text,
         "an empty commit ends the composition inserting nothing"),
        ("update-empty",
         "send %s, wait_frame, then %s (an empty preedit cancels), wait_frame, assert is_composing "
         "answers false, then %s" % (update(P1), update(""), CANCEL), text,
         "an empty preedit is a cancel"),
        ("cancel-then-commit",
         "send %s, wait_frame, %s, wait_frame, then %s" % (update(P1), CANCEL, commit(X)), ins(X),
         "the commit after the cancel inserts on its own"),
        ("commit-then-cancel",
         "send %s, wait_frame, %s, wait_frame, then %s" % (update(P1), commit(X), CANCEL), ins(X),
         "the cancel after the commit has nothing left to cancel"),
        ("same-frame",
         "send %s and %s with no wait_frame in between" % (update(P1), commit(X)), ins(X),
         "a composition opened and committed in one frame still lands once"),
        ("commit-the-preedit",
         "send %s, wait_frame, then %s (the preedit itself)" % (update(P1), commit(P1)), ins(P1),
         "the committed text lands once even though it equals the preedit shown"),
        ("cancel-after-text-input",
         "send text_input {\"text\": %s}, wait_frame, then %s, wait_frame, %s" % (q(Y), update(P1), CANCEL),
         ins(Y), "typed text stays, the cancelled preedit does not"),
    ]


def order(emit):
    n = 0
    for slug, text, _, carets in FIXTURES:
        for caret in carets:
            for cslug, steps, expected, why in order_cases(text, caret):
                emit("fuzz/ime-order",
                     "%s, then %s; %s. Then wait_frame and assert %s (%s) and %s. %s"
                     % (setup(slug, caret), steps, refuse("every ime_composition step"),
                        text_is(expected), why, CLOSED, survives()),
                     op=["mount", "focus_node", "wait_frame"] + IME_OPS
                     + (["text_input"] if "text_input" in steps else []),
                     cb=READERS + ["move_cursor"], fam=FAM, rank=RANK)
                n += 1
    return n


# ---------------------------------------------------------------------------
# The document changes under an open composition
# ---------------------------------------------------------------------------
# (slug, the step between the update and the end, exact: the text is the
#  normal outcome regardless, extra assertion, debug ops, callback ops)
DISRUPT = [
    ("delete", "delete_node #t", False, "assert_node_count on \"#t\" is 0", ["delete_node"], []),
    ("remount", "mount a different document in its place: a div#root holding a contenteditable p#t2 "
     "with the text \"fresh\" and a div#u with the text \"other\"", False,
     "get_node_text_content on #t2 answers a string that holds no preedit text", ["mount"], []),
    ("clear-focus", "call `clear_focus` (the field loses DOM focus)", False, None, [], ["clear_focus"]),
    ("focus-elsewhere", "focus_node #b", False, None, ["focus_node"], []),
    ("window-blur", "send `blur` (the window loses focus)", False, None, ["blur"], []),
    ("text-replaced", "set_node_text on #t to \"replaced\"", False,
     "get_node_text_content on #t contains \"replaced\"", ["set_node_text"], []),
    ("resize", "resize the window to 200 x 150", True, None, ["resize"], []),
    ("resize-tiny", "resize the window to 1 x 1, wait_frame, then back to 400 x 300", True, None,
     ["resize"], []),
    ("dpi", "dpi_changed to 192, wait_frame, then back to 96", True, None, ["dpi_changed"], []),
    ("css-override", "set_node_css_override on #t with font-size 40px", True, None,
     ["set_node_css_override"], []),
    ("class-change", "set_node_classes on #t to [\"x\"]", True, None, ["set_node_classes"], []),
    ("wheel", "mouse_move over #root and send `wheel` with delta_y 120", True, None,
     ["mouse_move", "wheel"], []),
    ("click-elsewhere", "click on #b", False, None, ["click"], []),
    ("click-inside", "click in the middle of #t (the caret moves under the composition)", False, None,
     ["click"], []),
    ("enter", "key_down {\"key\": \"Enter\"} then key_up {\"key\": \"Enter\"}", False, None,
     ["key_down", "key_up"], []),
    ("backspace", "key_down {\"key\": \"Backspace\"} then the matching key_up", False, None,
     ["key_down", "key_up"], []),
    ("arrow-left", "key_down {\"key\": \"Left\"} then the matching key_up", False, None,
     ["key_down", "key_up"], []),
    ("undo-key", "press primary+z (undo: key_down {\"key\": \"z\", \"modifiers\": {\"primary\": true}} "
     "then the matching key_up)", False, None, ["key_down", "key_up"], []),
    ("select-all", "press primary+a (key_down {\"key\": \"a\", \"modifiers\": {\"primary\": true}} then "
     "the matching key_up)", False, None, ["key_down", "key_up"], []),
    ("text-input", "text_input {\"text\": \"q\"}", False,
     "get_node_text_content on #t contains \"q\" exactly once", ["text_input"], []),
    ("paste", "paste {\"text\": \"pp\"}", False, "get_node_text_content on #t contains \"pp\" exactly once",
     ["paste"], []),
    ("move-cursor", "move the caret to byte 0 with move_cursor {\"node_id\": \"#t\", \"cursor\": 0}",
     False, None, [], ["move_cursor"]),
]
ENDINGS = [
    ("commit", commit(X), X),
    ("cancel", CANCEL, None),
    ("update-commit", "%s then %s" % (update(P2), commit(X)), X),
]


def disrupt(emit):
    n = 0
    for slug in ("ascii", "cjk"):
        _, text, _, carets = FIX_BY[slug]
        caret = carets[-1]
        for dslug, step, exact, extra, dops, dcbs in DISRUPT:
            for eslug, ending, committed in ENDINGS:
                if exact:
                    outcome = text_is(insert_at(text, caret, committed) if committed else text)
                else:
                    outcome = ("get_node_text_content on #t (while #t exists) contains %s at most once"
                               % q(committed) if committed else
                               "nothing was inserted by the composition")
                checks = [outcome, "neither preedit (%s, %s) appears in the text of #t or #u"
                          % (q(P1), q(P2))]
                if extra:
                    checks.append(extra)
                emit("fuzz/ime-disrupt",
                     "%s, then send %s and wait_frame, then %s while the composition is open, wait_frame, "
                     "then %s; %s. Then wait_frame and assert %s, and %s. %s"
                     % (setup(slug, caret), update(P1), step, ending,
                        refuse("the step that changes the document and on every ime_composition step "
                               "after it"),
                        ", ".join(checks), CLOSED, survives()),
                     op=["mount", "focus_node", "wait_frame"] + IME_OPS + dops,
                     cb=READERS + ["move_cursor"] + dcbs, fam=FAM, rank=RANK)
                n += 1
    return n


# ---------------------------------------------------------------------------
# Junk preedit text
# ---------------------------------------------------------------------------
# (slug, how the line writes it)
JUNK = [
    ("empty", "\"\" (empty: it cancels)"),
    ("long-ascii", "a run of 2000 'x' characters"),
    ("long-cjk", "a run of 2000 \"\\u6f22\" characters (6000 bytes)"),
    ("controls", q("\u0000\u0007\u001b\n\t\r") + " (NUL, BEL, ESC, newline, tab, carriage return)"),
    ("nul", q("\u0000") + " (a single NUL)"),
    ("combining", "\"e\" followed by 50 combining acute accents (\"\\u0301\" 50 times, one cluster)"),
    ("lone-combining", q("\u0301") + " (a combining mark with nothing to combine with)"),
    ("zwj", q("\U0001F468\u200D\U0001F469\u200D\U0001F467\u200D\U0001F466")
     + " (a four-person family ZWJ emoji, one cluster of 25 bytes)"),
    ("zwj-run", "200 zero-width joiners (\"\\u200d\" 200 times) and nothing else"),
    ("rtl-override", q("\u202eabc\u202c") + " (a right-to-left override around \"abc\")"),
    ("bidi-mix", q("a\u05d0b\u05d1\u0661") + " (Latin, Hebrew and an Arabic-Indic digit interleaved)"),
    ("bom", q("\ufeff") + " (a byte-order mark)"),
    ("line-separator", q("\u2028\u2029") + " (the Unicode line and paragraph separators)"),
    ("noncharacter", q("\uffff\U0010FFFF") + " (two noncharacters)"),
]


def junk(emit):
    n = 0
    for slug in ("ascii", "cjk"):
        _, text, _, carets = FIX_BY[slug]
        caret = carets[-1]
        for jslug, jtext in JUNK:
            endings = [
                ("cancel", CANCEL, text_is(text) + " (cancelled, nothing inserted)"),
                ("commit-ok", commit("ok"), text_is(insert_at(text, caret, "ok"))
                 + " (the commit replaces the junk preedit)"),
                ("commit-same", "ime_composition_commit with that same text",
                 "get_node_text_content on #t answers a string"),
            ]
            for eslug, ending, check in endings:
                emit("fuzz/ime-junk",
                     "%s, then send ime_composition_update with text %s, wait_frame, then %s; %s. "
                     "Then wait_frame and assert %s and %s. %s"
                     % (setup(slug, caret), jtext, ending,
                        refuse("the ime_composition_update and on the step that ends it"),
                        check, CLOSED, survives()),
                     op=["mount", "focus_node", "wait_frame"] + IME_OPS,
                     cb=READERS + ["move_cursor"], fam=FAM, rank=RANK)
                n += 1
    return n


# ---------------------------------------------------------------------------
# The IME's caret inside the preedit, out of range or inside a character
# ---------------------------------------------------------------------------
CURSOR_TEXT = "\u00e9\u6f22\U0001F44D"  # 2 + 3 + 4 = 9 bytes
CURSORS = [
    ("start", (0, 0), "at the start"),
    ("end", (9, 9), "at the end"),
    ("whole", (0, 9), "selecting all of it"),
    ("inside-2byte", (1, 1), "inside the 2-byte character"),
    ("inside-3byte", (3, 4), "inside the 3-byte character"),
    ("inside-4byte", (6, 7), "inside the 4-byte emoji"),
    ("reversed", (9, 0), "begin after end"),
    ("past-end", (10, 10), "one byte past the end"),
    ("far-past-end", (100000, 100000), "far past the end"),
    ("minus-one", (-1, -1), "-1, the engine's own unset value"),
    ("negative", (-5, 3), "a negative begin"),
    ("i32-max", (2147483647, 2147483647), "at i32::MAX"),
    ("i32-min", (-2147483648, 0), "at i32::MIN"),
    ("past-i32", (0, 9000000000), "an end past i32 (the op saturates it)"),
]


def cursors(emit):
    n = 0
    for slug in ("ascii", "cjk"):
        _, text, _, carets = FIX_BY[slug]
        caret = carets[-1]
        for cslug, (b, e), what in CURSORS:
            for eslug, ending, expected in [("commit", commit("z"), insert_at(text, caret, "z")),
                                             ("cancel", CANCEL, text)]:
                emit("fuzz/ime-cursor",
                     "%s, then send %s (the IME's caret %s of %s, 9 bytes), wait_frame, assert "
                     "get_composition_text answers %s and call get_composition_cursor (it answers null or "
                     "an object), then %s; %s. Then wait_frame and assert %s and %s. %s"
                     % (setup(slug, caret), update(CURSOR_TEXT, (b, e)), what, q(CURSOR_TEXT),
                        q(CURSOR_TEXT), ending, refuse("the ime_composition_update"), text_is(expected),
                        CLOSED, survives()),
                     op=["mount", "focus_node", "wait_frame"] + IME_OPS,
                     cb=READERS + ["move_cursor", "get_composition_cursor"], fam=FAM, rank=RANK)
                n += 1
    return n


# ---------------------------------------------------------------------------
# Volume: one IME step repeated with `"repeat": N`
# ---------------------------------------------------------------------------
COUNTS = [(100, 8 << 20), (1000, 64 << 20)]


def volume(emit):
    n = 0
    for slug in ("ascii", "cjk"):
        _, text, _, carets = FIX_BY[slug]
        caret = carets[-1]
        for count, mem in COUNTS:
            cases = [
                ("same-preedit", "send %s with \"repeat\": %d (one composition updated %d times), then %s"
                 % (update(P1), count, count, commit(X)), text_is(insert_at(text, caret, X))),
                ("commits", "send %s with \"repeat\": %d (%d compositions committed directly)"
                 % (commit("x"), count, count),
                 text_is(insert_at(text, caret, "x" * count))
                 if count <= 100 else
                 "get_node_text_content on #t is the original text with %d 'x' characters inserted at "
                 "byte %d (get_node_text_length grew by exactly %d)" % (count, caret, count)),
                ("cancels", "send %s, then %s with \"repeat\": %d" % (update(P1), CANCEL, count),
                 text_is(text)),
                ("empty-updates", "send %s with \"repeat\": %d" % (update(""), count), text_is(text)),
                ("empty-commits", "send %s, then %s with \"repeat\": %d" % (update(P1), commit(""), count),
                 text_is(text)),
                ("growing-preedit", "send ime_composition_update with \"repeat\": %d and a text of %d "
                 "\"\\u304b\" characters (the preedit an IME holds after %d keys), then %s"
                 % (count, count, count, commit(X)), text_is(insert_at(text, caret, X))),
            ]
            for vslug, steps, check in cases:
                emit("fuzz/ime-volume",
                     "%s, snapshot_resources as \"base\", then %s; %s. Then wait_frame and assert %s, "
                     "assert_resource_counts against \"base\" reports fonts le, parsed_fonts le and images "
                     "le, assert_memory_growth against \"base\" is at most %d MiB (%d bytes), and %s. %s"
                     % (setup(slug, caret), steps, refuse("every repetition"), check, mem >> 20, mem,
                        CLOSED, survives()),
                     op=["mount", "focus_node", "wait_frame", "snapshot_resources"] + IME_OPS,
                     cb=READERS + ["move_cursor"], fam=FAM, rank=RANK)
                n += 1
    return n


def generate(lines, emit):
    """Emits lines with fam="k", rank=76, tags "fuzz/ime-<kind>"."""
    del lines
    counts = {}
    counts["ime-normal"] = normal(emit)
    counts["ime-order"] = order(emit)
    counts["ime-disrupt"] = disrupt(emit)
    counts["ime-junk"] = junk(emit)
    counts["ime-cursor"] = cursors(emit)
    counts["ime-volume"] = volume(emit)
    return counts
