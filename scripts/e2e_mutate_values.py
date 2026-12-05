"""
e2e_mutate_values.py: hostile-value variants of the careful corpus lines.

The hostile-input family in gen_e2e_cases.py probes every op argument at its
boundary values, but always from one small fixed fixture. A bug that only
shows when a junk value meets a real scenario (a CSS length of 1e+10 that
parses fine and then blows up in layout, scrolling or an animation) needs the
junk value inside the realistic scenarios too. So this module takes the lines
the other families already emitted, keeps each line's scenario, swaps ONE value
in it for a boundary or junk value and replaces the line's own oracle with a
survival oracle: the engine may refuse or clamp the value, but it must not
panic, must lay out finite numbers and must still settle and answer.

Everything is deterministic: choices come from a hash of the line text, never
from a random generator, so the corpus regenerates byte for byte.

gen_e2e_cases.py calls `generate(list(LINES), emit)` once, before it sorts.
"""

import hashlib
import re
from collections import Counter, defaultdict

# How many mutated lines to aim for in total, and how many variants (each from
# a different mutator) one original line may contribute at most.
TARGET = 6000
PER_LINE = 2

TAG = "mut/%s"
FAM = "j"
RANK = 70


def _h(*parts):
    """A stable integer hash of the given strings (Python's hash() is salted)."""
    return int(hashlib.sha1("\x1f".join(parts).encode("utf-8")).hexdigest()[:12], 16)


def norm(s):
    """The corpus's uniqueness key. Must stay identical to gen_e2e_cases.norm,
    which this module cannot import (it is the script that imports us)."""
    return re.sub(r"\s+", " ", re.sub(r"[^a-z0-9 ]", " ", s.lower())).strip()


# --------------------------------------------------------------------------
# The hostile values, per kind of slot
# --------------------------------------------------------------------------
NAN_NOTE = "(written as the JSON string \"%s\", which the harness reads as that float)"
FLOAT_JUNK = [
    "-1e9",
    "1e30",
    "1e39 (past f32::MAX: infinity once converted)",
    "NaN " + NAN_NOTE % "NaN",
    "inf " + NAN_NOTE % "inf",
    "-inf " + NAN_NOTE % "-inf",
]
CSS_LENGTH = ["1e+10px", "-1e+39px", "1e-45px", "0", "-0", "99999999999999999999%",
              "calc(1e308px * 1e308)"]
CSS_UNITLESS = ["1e+10", "-1e+39", "0", "-0", "calc(1e308 * 1e308)"]
CSS_TIME = ["1e+10ms", "-1e+39ms", "0ms"]
CSS_ANGLE = ["1e+30deg", "-1e+39deg"]
CSS_COLOR = ["#1234567", "rgb(1e10,-1e10,0)", "hsl(1e30deg, 1e10%, -50%)"]
TEXT_JUNK = [
    "\"\" (the empty string)",
    "a run of 2000 'x' characters",
    "\"a\\u0000b\\r\\n\\t\" (NUL and control characters)",
    "\"e\" followed by 200 U+0301 combining accents",
    "\"\\u202Eabc\U0001f468\u200d\U0001f469\u200d\U0001f467\u200d\U0001f466\" (a right-to-left "
    "override, then a family emoji ZWJ sequence)",
    "\"\\\\uD800\" (an escaped backslash in the JSON, so the engine receives the six characters of a "
    "lone surrogate escape; JSON cannot carry a real lone surrogate)",
    "\"\\n\\n\\n\\n\\n\\n\\n\\n\" (eight newlines and nothing else)",
]
INDEX_JUNK = ["0", "-1", "4294967295 (u32::MAX)", "18446744073709551615 (u64::MAX)"]
# Counts that size the mounted structure. Negative or u32::MAX counts cannot be
# built by the harness at all, so these stay buildable: nothing, one, and a
# large but finite count. Repetition counts ("500 times", "3 GC frames") are
# left alone: running a loop zero times only weakens the original test.
COUNT_JUNK = ["0", "1", "10000"]
MS_JUNK = ["0", "18446744073709551615 (u64::MAX)"]
SIZE_JUNK = ["0x0", "1x100000", "16384x16384"]
SIZE_NOTE = ("the engine may refuse a size it will not allocate (the step fails cleanly under "
             "may_refuse) or honour it; either is fine, a hang or a panic is not")


# --------------------------------------------------------------------------
# Sites: where a value sits in a line, and what may replace it
# --------------------------------------------------------------------------
class Site:
    """One replaceable value in a line prefix. `start:end` is the span that is
    rewritten, `render(value)` the text that takes its place, `what` names the
    slot for the reader, `orig` is the value the original line used (None when
    the original left it implicit), `explicit` is True when the original line
    spelled the value out."""

    def __init__(self, start, end, what, orig, values, render, explicit=True, note=""):
        self.start, self.end = start, end
        self.what, self.orig, self.values = what, orig, values
        self.render, self.explicit, self.note = render, explicit, note


def _strip_after(text, end, pattern):
    """Extend `end` over an immediately following match of `pattern` (used to
    drop a parenthetical that describes the value being replaced)."""
    m = re.compile(pattern).match(text, end)
    return m.end() if m else end


def _lit(value):
    """The bare value as it goes into the scenario text. A value may carry an
    explanation in parentheses; that is said once, where the line names the
    swap, not repeated inside the scenario."""
    return value.split(" (")[0]


def _first_number_token(value):
    """The number in a CSS value worth replacing: the first one with a unit
    ("8px" in "0 0 8px black"), else the first bare one."""
    tokens = list(re.finditer(r"-?\d+(?:\.\d+)?(px|%|em|rem|ms|s|deg)?\b", value))
    with_unit = [t for t in tokens if t.group(1)]
    return (with_unit or tokens or [None])[0]


UNITLESS_PROPS = {"opacity", "flex-grow", "flex-shrink", "z-index", "font-weight", "line-height",
                  "order", "tab-size"}
COLORISH = re.compile(r"^(#[0-9a-fA-F]{3,8}|red|blue|green|black|white|grey|gray)\b")


def _css_number_values(prop, unit):
    if unit == "ms" or unit == "s":
        return CSS_TIME
    if unit == "deg":
        return CSS_ANGLE
    if not unit and prop in UNITLESS_PROPS:
        return CSS_UNITLESS
    return CSS_LENGTH


def sites_css_length(p):
    out = []
    # the override lines: "change its <prop> from A to B via set_node_css_override"
    for m in re.finditer(r"change its ([a-z-]+) from (.+?) to (.+?) via set_node_css_override", p):
        prop, to = m.group(1), m.group(3)
        if "color" in prop:
            continue      # a color, not a length: the color mutator owns it
        if prop == "transform":
            out.append(Site(m.start(3), m.end(3), "the %s value set by set_node_css_override" % prop, to,
                            ["scale(1e10)", "rotate(1e30deg)", "translate(1e30px, -1e30px)",
                             "matrix(1e30, 0, 0, 1e30, 0, 0)"], lambda v: v))
            continue
        t = _first_number_token(to)
        if not t or "PNG" in to:
            continue
        unit = t.group(1) or ""
        a, b = m.start(3) + t.start(), m.start(3) + t.end()
        out.append(Site(a, b, "the %s length/number inside the value set by set_node_css_override" % prop
                        if to != t.group(0) else "the %s value set by set_node_css_override" % prop,
                        t.group(0), _css_number_values(prop, unit), lambda v: v))
    # "override width to 320px", "override that re-sets padding to 0px"
    for m in re.finditer(r"override (?:that re-sets )?([a-z-]+) to (-?\d+(?:\.\d+)?(px|%)?)\b", p):
        out.append(Site(m.start(2), m.end(2), "the %s value of the override" % m.group(1), m.group(2),
                        _css_number_values(m.group(1), m.group(3) or ""), lambda v: v))
    # plain declarations in a stylesheet: "font-size: 24px", "-azul-scrollbar-fade-delay: 200ms"
    for m in re.finditer(r"(?<![\w-])(-?[a-z][a-z-]*): (-?\d+(?:\.\d+)?)(px|%|em|rem|ms|s|deg)?\b", p):
        out.append(Site(m.start(2), m.end(3) if m.group(3) else m.end(2),
                        "the %s value in the stylesheet" % m.group(1), m.group(2) + (m.group(3) or ""),
                        _css_number_values(m.group(1), m.group(3) or ""), lambda v: v))
    return out


def sites_css_color(p):
    out = []
    for m in re.finditer(r"#[0-9a-fA-F]{6}\b", p):
        out.append(Site(m.start(), m.end(), "the color", m.group(0), CSS_COLOR, lambda v: v))
    for m in re.finditer(r"change its ([a-z-]*color) from (.+?) to (.+?) via set_node_css_override", p):
        c = COLORISH.match(m.group(3))
        if c and not m.group(3).startswith("#"):
            a = m.start(3)
            out.append(Site(a, a + c.end(), "the %s value set by set_node_css_override" % m.group(1),
                            c.group(0), CSS_COLOR, lambda v: v))
    for m in re.finditer(r"\ba red stretched flexbox\b", p):
        out.append(Site(m.start(), m.end(), "the flexbox's red background-color", "red", CSS_COLOR,
                        lambda v: "a stretched flexbox with background-color %s" % v))
    return out


TEXT_SLOT = re.compile(
    r"(holding (?:the single line |the Hebrew word )?|with the text |text_input |insert_text "
    r"|typ(?:e|es|ing) |\"text\": |font-family from \"[^\"]*\" to )\"([^\"]*)\"")


def sites_text(p):
    out = []
    for m in TEXT_SLOT.finditer(p):
        lead = m.group(1)
        # "holding the single line" claims a shape the junk text no longer has
        keep = re.sub(r"the single line |the Hebrew word ", "", lead)
        end = _strip_after(p, m.end(), r" \([^()]*(?:\([^()]*\)[^()]*)*\)")
        end = _strip_after(p, end, r" so it wraps onto at least two visual lines")
        what = "the font-family name" if lead.startswith("font-family") else "the text"
        out.append(Site(m.start(), end, what, "\"%s\"" % m.group(2), TEXT_JUNK,
                        lambda v, keep=keep: keep + _lit(v)))
    return out


def sites_index(p):
    out = []
    nbytes = re.search(r"\((\d+) bytes", p)
    extra = []
    if nbytes:
        extra = ["%d (one past the end of the %s-byte text)" % (int(nbytes.group(1)) + 1, nbytes.group(1))]
    for m in re.finditer(r"\"cursor\": (\d+)", p):
        out.append(Site(m.start(1), m.end(1), "the \"cursor\" byte offset", m.group(1),
                        INDEX_JUNK + extra, _lit))
    for m in re.finditer(r"\b(byte|offset|index) (\d+)\b", p):
        out.append(Site(m.start(2), m.end(2), "the %s" % m.group(1), m.group(2), INDEX_JUNK + extra,
                        _lit))
    for m in re.finditer(r"\b(\d+)(-row| rows| columns| sibling| nested)\b", p):
        out.append(Site(m.start(1), m.end(1), "the%s count" % m.group(2).replace("-", " "),
                        m.group(1), COUNT_JUNK, lambda v: v))
    for m in re.finditer(r"\b(\d+) ?ms\b", p):
        out.append(Site(m.start(1), m.end(1), "the millisecond duration", m.group(1) + "ms",
                        MS_JUNK, _lit))
    return out


# Actions whose value the original line leaves implicit. The hostile value is
# pinned onto the action with a short parenthetical.
COORD_HOOKS = [
    # "from a click callback" names how a CallbackInfo method is reached, not a click to aim:
    # a hostile position there only misses the button, so those lines keep their click. Their
    # method's own arguments get the hostile values in the [edge/api] lines.
    (r"\bclick\b(?! callback)", "the click position", "(the click delivered at x = {v}, y = {v})"),
    (r"\b(?<!horizontal )wheel scroll\b", "the wheel delta_y", "(with delta_y = {v})"),
    (r"\bhorizontal wheel scroll\b", "the wheel delta_x", "(with delta_x = {v})"),
    (r"\bmouse_move\b", "the mouse_move position", "(to x = {v}, y = {v})"),
    (r"press and drag|press-drag-release|scrollbar-thumb drag|drag the scrollbar thumb|node drag"
     r"|text-selection drag|drag-select", "the drag's target position",
     "(the drag's mouse_move going to x = {v}, y = {v})"),
    (r"instant scroll|smooth scroll|momentum scroll|animated scroll|scroll a virtual-view list"
     r"|scroll_node_by|flick", "the scroll delta", "(by delta_y = {v})"),
    (r"\bpinch\b", "the pinch scale", "(with scale = {v})"),
]


def sites_coord(p):
    out = []
    # explicit scale factors: "change the DPI scale from 1.0 to 2.0"
    for m in re.finditer(r"scale from (\d+(?:\.\d+)?) to (\d+(?:\.\d+)?)", p):
        out.append(Site(m.start(2), m.end(2), "the target DPI scale factor", m.group(2),
                        ["0", "-1", "1e-45 (the smallest subnormal)"] + FLOAT_JUNK[2:], _lit))
    for m in re.finditer(r"\bat \((-?\d+(?:\.\d+)?), (-?\d+(?:\.\d+)?)\)", p):
        out.append(Site(m.start(), m.end(), "the position", m.group(0)[3:], FLOAT_JUNK,
                        lambda v: "at x = %s, y = %s" % (_lit(v), _lit(v))))
    for pat, what, tpl in COORD_HOOKS:
        m = re.search(pat, p)
        if m:
            out.append(Site(m.end(), m.end(), what, None, FLOAT_JUNK,
                            lambda v, tpl=tpl: " " + tpl.format(v=_lit(v)), explicit=False))
    return out


def sites_size(p):
    out = []
    for m in re.finditer(r"\b(resized? (?:back )?to |resized to |window starts at |starts at )(\d+)x(\d+)", p):
        end = _strip_after(p, m.end(), r" \([^)]*\)")
        lead = m.group(1)
        out.append(Site(m.start(), end, "the window size", "%sx%s" % (m.group(2), m.group(3)),
                        SIZE_JUNK, lambda v, lead=lead: lead + v, note=SIZE_NOTE))
    for m in re.finditer(r"\ba (\d+)x(\d+) embedded PNG\b", p):
        out.append(Site(m.start(), m.end(), "the embedded image size", "%sx%s" % m.groups(),
                        SIZE_JUNK, lambda v: "a %s embedded PNG" % v, note=SIZE_NOTE))
    for m in re.finditer(r"\bresize the window\b(?! to)", p):
        out.append(Site(m.end(), m.end(), "the size the window is resized to", None, SIZE_JUNK,
                        lambda v: " to %s" % v, explicit=False, note=SIZE_NOTE))
    for m in re.finditer(r"\ban image node\b", p):
        out.append(Site(m.end(), m.end(), "the image's pixel size", None, SIZE_JUNK,
                        lambda v: " (its image %s pixels)" % v, explicit=False, note=SIZE_NOTE))
        break
    return out


MUTATORS = [
    ("css-length", sites_css_length),
    ("css-color", sites_css_color),
    ("text", sites_text),
    ("index", sites_index),
    ("coord", sites_coord),
    ("size", sites_size),
]


# --------------------------------------------------------------------------
# Splitting a line into its scenario and its oracle
# --------------------------------------------------------------------------
# The scenario is everything before the first assertion. The mutated value
# must sit in there: a value inside the original oracle is not an input.
ORACLE_START = re.compile(r"[,;:.]?\s+(?:and\s*,?\s+)?(?:then\s+)?(?:assert|verify)\b(?!_)")


def scenario(body):
    m = ORACLE_START.search(body)
    pre = body[:m.start()] if m else body
    pre = re.sub(r"(?:[\s,;:\u2014]|\band\b|\bthen\b)+$", "", pre)
    return pre


def probe_node(pre):
    """The node whose rect the survival oracle reads: a named element the
    scenario does not delete, else the body."""
    if re.search(r"unmount", pre):
        # nothing is left to measure, so the oracle mounts its own probe first
        return ("#probe, a div (50 x 50) the test mounts for it (mount, then wait_frame) once the "
                "scenario is done")
    if not re.search(r"delete|unmount|remove|rebuild|replace the whole", pre):
        for m in re.finditer(r"#([a-z][\w-]*)", pre):
            if not re.fullmatch(r"[0-9a-fA-F]{3,8}", m.group(1)):
                return "#" + m.group(1)
    return "the body element (selector `body`)"


SURVIVES = ("put `\"may_refuse\": true` on the step that takes the hostile value: the engine may "
            "refuse the value or clamp it, never panic%s. A later step whose arguments (a cursor, a "
            "range, a size) no longer fit after the swap may carry `\"may_refuse\": true` too. Do not keep the original line's assertions "
            "about that step; instead, after it, wait_frame and assert the window still works: "
            "wait_frame renders, get_node_rect on %s answers numbers (`type` number, between -1e7 "
            "and 1e7 for x, y, width and height), the window settles (assert_idle_stable after a few "
            "wait_frame steps), assert_manager_invariants holds, and an ordinary follow-up op still "
            "works: a mouse_move to (10, 10) followed by wait_frame renders a frame")


def build(pre, site, value):
    new_pre = pre[:site.start] + site.render(value) + pre[site.end:]
    if site.orig is None:
        swap = "%s, which the original line left at an ordinary value, is %s" % (site.what, value)
    else:
        swap = "%s `%s` is replaced by %s" % (site.what, site.orig, value)
    note = "; " + site.note if site.note else ""
    return "%s; HOSTILE VALUE: %s; %s" % (new_pre, swap, SURVIVES % (note, probe_node(new_pre)))


# --------------------------------------------------------------------------
# Selection and emission
# --------------------------------------------------------------------------
STATS = {"mutator": Counter(), "family": Counter(), "candidates": 0, "collisions": 0}


def _line_text(t):
    """The emitted line inside a LINES tuple, whatever its position."""
    for x in t:
        if isinstance(x, str) and x.startswith("["):
            return x
    raise ValueError("no line text in %r" % (t,))


def candidates(line):
    """[(mutator name, sites)] for one original line, explicit mutators first,
    at most PER_LINE of them."""
    tag = line[1:line.index("]")]
    body = line[line.index("] ") + 2:]
    pre = scenario(body)
    found = []
    for name, fn in MUTATORS:
        ss = [s for s in fn(pre) if s.start >= 0]
        if ss:
            explicit = [s for s in ss if s.explicit]
            found.append((not explicit, _h(line, name), name, explicit or ss))
    found.sort()
    return tag, body, pre, [(name, ss) for _, _, name, ss in found[:PER_LINE]]


def generate(lines, emit):
    seen = {norm(_line_text(t)) for t in lines}
    per_tag = defaultdict(list)
    for t in lines:
        line = _line_text(t)
        tag = line[1:line.index("]")]
        # A callback/ line's click only reaches its CallbackInfo method: a hostile position
        # misses the button and tests nothing the [edge/input] lines do not. The method's own
        # arguments get their hostile values in the [edge/api] lines.
        if tag.startswith(("edge/", "mut/", "callback/")):
            continue
        tag, body, pre, picks = candidates(line)
        for k, (name, ss) in enumerate(picks):
            # lines that spell the value out come before lines where it is pinned on
            per_tag[tag].append((not ss[0].explicit, k, _h(line, name, "order"), line, body, pre,
                                 name, ss))
    STATS["candidates"] = sum(len(v) for v in per_tag.values())

    # A per-tag cap, raised until the total reaches TARGET, so a small tag
    # keeps all its variants and a big one cannot crowd the rest out.
    sizes = sorted(len(v) for v in per_tag.values())
    cap = 0
    while cap < (sizes[-1] if sizes else 0) and sum(min(s, cap + 1) for s in sizes) <= TARGET:
        cap += 1

    for tag in sorted(per_tag):
        chosen = sorted(per_tag[tag])[:cap]
        for _, _, _, line, body, pre, name, ss in chosen:
            site = ss[_h(line, name, "site") % len(ss)]
            n = len(site.values)
            first = _h(line, name, "value") % n
            for i in range(n):
                value = site.values[(first + i) % n]
                text = build(pre, site, value)
                key = norm("[%s] %s" % (TAG % tag, text))
                if key not in seen:
                    break
                STATS["collisions"] += 1
            else:
                continue
            seen.add(key)
            cb = re.search(r"CallbackInfo::([a-z_0-9]+)", pre)
            emit(TAG % tag, text, cb=cb.group(1) if cb else None, fam=FAM, rank=RANK)
            STATS["mutator"][name] += 1
            STATS["family"][tag.split("/")[0]] += 1
    return STATS
