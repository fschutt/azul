#!/usr/bin/env python3
"""layout_audit.py: what the debug server's layout and accessibility dumps say about how an app fits a phone (standard library only).

    layout_audit.py DIR [portrait|landscape|landscape-unfolded ...]     re-reads the dumps mobile_e2e.py kept in DIR/logs and prints the report

The inputs are the dumps of ONE moment of ONE orientation (mobile_e2e.py writes them as logs/<name>-<orientation>.*):
    nodes-layout-<o>.json     `get_all_nodes_layout`: every DOM node's box in logical pixels (dp on Android)
    a11y-tree-<o>.json        `get_accessibility_tree`: role, name, clickable, bounds in DEVICE pixels, parent chain
    get_state-<o>.json        `get_state`: the window's logical size, its physical size, the pixel ratio
    scroll-states-<o>.json    `get_scroll_states`: every scroll container's offset, content size and container size (optional)
    dumpsys-window-<o>.txt    Android's `dumpsys window`: the status and navigation bars' frames, the app's bounds

What it lists, per orientation (every list names the node: tag#id.class, the role and the text the accessibility tree gives it, the box in dp):
    edge          boxes that cross the window's right or left edge (the page does not fit the width); what lies inside a sideways scroller that fits the window is not counted (it is listed as a scroller)
    bars          boxes of tappable or text nodes whose VISIBLE part lies under a system bar (a button no finger can reach, a text nobody can read). Visible = the box clipped by every ancestor that
                  clips its children or scrolls and by the root group (the window's content area, which the bars inset by default): a node below the fold of a scroll container is scroll content,
                  not under the bar (2 Dec 2026: the radio rows 'Option A / B' of the AzWidgets page, 22 and 5 dp 'under' the navigation bar, were a false positive of this check)
    small         tappable nodes smaller than 48 dp in either direction (Android's touch target guideline), without those inside a
                  large enough tappable parent (the finger lands on the parent anyway)
    cut text      text-bearing boxes that cross the window's edge or the edge of an ancestor that clips its children
    sideways      scroll containers whose content is wider than they are (`get_scroll_states`: the engine's own measure of a page
                  that does not fit the width), and the scroll offsets of the moment the boxes were read
    raw keys      nodes whose text is a localisation KEY instead of words (`azmeet-loading-key`: the bundle did not load)
What it can NOT say: a text clipped inside its own box. The debug server reports boxes, not glyph extents; it is listed under
`not_measured` in every report so nobody reads an empty list as "nothing is clipped".
"""
import json
import re
import sys
from pathlib import Path

MIN_TARGET_DP = 48.0
SLACK_DP = 1.0                       # a box this far over an edge is rounding, not overflow
MIN_UNDER_BAR_DP = 2.0               # a box this deep under a bar counts
# A sideways scroller that excuses its content is a ROW (chips, a strip of tabs, a carousel): at most this share of the window's height. A scroller taller than that which also scrolls
# sideways is the PAGE (or a big pane) whose content does not fit the width: that is the finding, not a reason to excuse it (2 Dec 2026: the AzWidgets page scrolled sideways by 195 dp
# and the audit said "0 boxes cross the right edge, 104 inside a sideways scroller", while e02 counted the same 104 as crossing).
SIDEWAYS_ROW_MAX_SHARE = 0.5
INTERACTIVE_ROLES = {"Button", "RadioButton", "CheckBox", "Switch", "Slider", "Link", "Tab", "ComboBox", "SpinButton",
                     "TextInput", "MultilineTextInput", "SearchInput", "MenuItem", "MenuItemCheckBox", "MenuItemRadio", "ToggleButton"}
TEXT_ROLES = {"Label", "Paragraph", "Heading", "StaticText", "Button", "Link", "Tab", "ListItem", "RadioButton", "CheckBox",
              "MenuItem", "Switch", "ComboBox"}
NOT_MEASURED = ["a text clipped inside its own box (a long word in a narrow button, an ellipsis): the debug server reports boxes, "
                "not glyph extents, so this needs an engine op that returns each text's laid-out size"]
LIST_LIMIT = 40
# a Fluent message id shown instead of its text: an app's own prefix (azmeet-...) with at least one dash, or any lower-case word chain with two
RAW_KEY = __import__("re").compile(r"^(?:az[a-z0-9]*(?:-[a-z0-9]+)+|[a-z][a-z0-9]*(?:-[a-z0-9]+){2,})$")


# ---- the system's own account of the bars -------------------------------------------------------------------------------------

INSET_LINE = re.compile(r"type=(statusBars|navigationBars|displayCutout)\b.*?frame=\[(-?\d+),(-?\d+)\]\[(-?\d+),(-?\d+)\](?:.*?visible=(true|false))?")
APP_BOUNDS = re.compile(r"mAppBounds=Rect\((-?\d+), (-?\d+) - (-?\d+), (-?\d+)\)")
MAX_BOUNDS = re.compile(r"mMaxBounds=Rect\((-?\d+), (-?\d+) - (-?\d+), (-?\d+)\)")


def parse_system_bars(text):
    """`dumpsys window` -> {"screen": (w, h) | None, "app": (l, t, r, b) | None, "bands": [{"name", "rect": (l, t, r, b)}]} in device
    pixels. The bands are the status and navigation bars the window system lists as visible inset sources; when it lists none
    (an older API), they are what lies outside the app's bounds (the system's `mAppBounds`) inside the screen."""
    screen = app = None
    for m in MAX_BOUNDS.finditer(text):
        l, t, r, b = (int(v) for v in m.groups())
        if r - l > 0 and b - t > 0:
            screen = (r - l, b - t)
            break
    for m in APP_BOUNDS.finditer(text):
        l, t, r, b = (int(v) for v in m.groups())
        if r - l > 0 and b - t > 0:
            app = (l, t, r, b)
            break
    bands, seen = [], set()
    for line in text.splitlines():
        m = INSET_LINE.search(line)
        if not m or m.group(6) == "false":
            continue
        name = m.group(1)
        rect = tuple(int(v) for v in m.groups()[1:5])
        if rect[2] - rect[0] <= 0 or rect[3] - rect[1] <= 0 or (name, rect) in seen:
            continue
        seen.add((name, rect))
        same = next((b for b in bands if b["rect"] == rect), None)
        if same:
            same["name"] += "+" + name                  # the status bar and the display cutout are often one strip
        else:
            bands.append({"name": name, "rect": rect})
    if not bands and screen and app:
        w, h = screen
        l, t, r, b = app
        for name, rect in (("top", (0, 0, w, t)), ("bottom", (0, b, w, h)), ("left", (0, t, l, b)), ("right", (r, t, w, b))):
            if rect[2] - rect[0] > 0 and rect[3] - rect[1] > 0:
                bands.append({"name": name, "rect": rect})
    return {"screen": screen, "app": app, "bands": bands}


ORIGIN_SLACK_PX = 4


def window_origin(bars, width_px, height_px):
    """The window's top-left corner in SCREEN pixels, (x, y), when the system has put a window that is smaller than the screen beside a band. The
    bands of `dumpsys window` are in screen pixels and the boxes of the audit in the window's own, so a band that lies before the window starts must not
    be compared with window x = 0: the Pixel 6 emulator in landscape letterboxes the window beside the 128 px display cutout (a black band at the left,
    window 2272 px of 2400, engine insets left=0), and every node at x < 49 dp was reported under the cutout bar (WP-E1, 2026-11-28). Only a band that
    touches the left (or top) edge of the screen and is exactly as wide (or tall) as the screen is larger than the window explains an offset; anything else,
    a window as big as the screen (edge to edge) included, leaves the origin at (0, 0)."""
    screen = (bars or {}).get("screen")
    if not screen or width_px <= 0 or height_px <= 0:
        return 0, 0
    origin = [0, 0]
    for axis, (size, window) in enumerate(((screen[0], width_px), (screen[1], height_px))):
        delta = size - window
        if delta <= ORIGIN_SLACK_PX:
            continue
        for band in (bars or {}).get("bands") or []:
            l, t, r, b = band["rect"]
            touches_start = (l == 0 and (r - l) < size) if axis == 0 else (t == 0 and (b - t) < size)
            spans_other_axis = (b - t) >= screen[1] - ORIGIN_SLACK_PX if axis == 0 else (r - l) >= screen[0] - ORIGIN_SLACK_PX
            extent = (r - l) if axis == 0 else (b - t)
            if touches_start and spans_other_axis and abs(extent - delta) <= ORIGIN_SLACK_PX:
                origin[axis] = extent
                break
    return origin[0], origin[1]


# ---- reading the dumps ----------------------------------------------------------------------------------------------------------

def layout_nodes(answer):
    """The node dicts of a `get_all_nodes_layout` answer (empty when it is not one)."""
    data = (answer or {}).get("data") or {}
    value = data.get("value") if isinstance(data, dict) else None
    return (value or {}).get("nodes") or []


def a11y_nodes(answer):
    data = (answer or {}).get("data") or {}
    value = data.get("value") if isinstance(data, dict) else None
    return (value or {}).get("nodes") or []


def html_clips(html_answer):
    """The ids of the nodes whose style says `overflow-x: hidden | clip` (what they hide cannot be reached), from the engine's pretty-printed DOM (`get_html_string`: one tag per line,
    `data-az-node-id` and `style` on it). The accessibility export's `clips_children` is set for scroll containers only, so a box with `overflow: hidden` (a slider's track) is known from here."""
    value = (((html_answer or {}).get("data") or {}).get("value") or {}) if isinstance(html_answer, dict) else {}
    text = value.get("html") or ""
    pat = re.compile(r'data-az-node-id="(\d+)"[^>]*?style="([^"]*)"')
    out = set()
    for line in text.split("\n"):
        m = pat.search(line)
        if m and re.search(r"overflow-x:\s*(hidden|clip)\b", m.group(2)):
            out.add(int(m.group(1)))
    return out


def html_parents(html_answer):
    """{node id: parent node id (None for the root)} from the engine's pretty-printed DOM (`get_html_string`: one tag per line, indented by its depth,
    `data-az-node-id` on the tag): which node lies inside which, for the dumps that carry no parent (`get_all_nodes_layout`). A tag line starts the node,
    a closing tag or a line of text is skipped; the indentation alone decides the nesting."""
    value = (((html_answer or {}).get("data") or {}).get("value") or {}) if isinstance(html_answer, dict) else {}
    text = value.get("html") or ""
    pat = re.compile(r'<[A-Za-z][\w-]*\s+data-az-node-id="(\d+)"')
    parents, stack = {}, []
    for line in text.split("\n"):
        stripped = line.lstrip()
        if not stripped.startswith("<") or stripped.startswith("</"):
            continue
        m = pat.match(stripped)
        if not m:
            continue
        depth = len(line) - len(stripped)
        while stack and stack[-1][0] >= depth:
            stack.pop()
        node = int(m.group(1))
        parents[node] = stack[-1][1] if stack else None
        stack.append((depth, node))
    return parents


def window_state(answer):
    return (answer or {}).get("window_state") or {}


def scroll_states(answer):
    data = (answer or {}).get("data") or {}
    value = data.get("value") if isinstance(data, dict) else None
    return (value or {}).get("scroll_states") or []


def _name(node):
    tag = node.get("tag") or "?"
    ident = f"#{node['id']}" if node.get("id") else ""
    classes = "".join("." + c for c in (node.get("classes") or [])[:3])
    return f"{tag}{ident}{classes}"


def _rect_dp(r):
    return (r["x"], r["y"], r["x"] + r["width"], r["y"] + r["height"])


def _inside(inner, outer, slack=SLACK_DP):
    return (inner[0] >= outer[0] - slack and inner[1] >= outer[1] - slack and inner[2] <= outer[2] + slack and inner[3] <= outer[3] + slack)


# past this much (dp) the accessibility box is LONGER than the border box on an axis: layout rounding is below it
GROWN_BY_DP = 0.05


def _with_grown_axes(border, content):
    """`border` with each axis on which the accessibility box passes beyond it taken from the accessibility box: the engine's touch hit-slop
    publishes an interactive node smaller than the platform's floor at the floor's size round its centre (`layout::hit_slop`), and a finger
    is heard from that far. The content box of an ordinary node lies inside the border box on both axes: nothing changes."""
    l, t, r, b = border
    cl, ct, cr, cb = content
    if cl < l - GROWN_BY_DP or cr > r + GROWN_BY_DP:
        l, r = min(l, cl), max(r, cr)
    if ct < t - GROWN_BY_DP or cb > b + GROWN_BY_DP:
        t, b = min(t, ct), max(b, cb)
    return (l, t, r, b)


def _entry(layout, a11y, rect, why, section=""):
    l, t, r, b = rect
    out = {"node": _name(layout) if layout else (a11y or {}).get("html_tag") or (a11y or {}).get("role") or "?",
           "x": round(l, 1), "y": round(t, 1), "w": round(r - l, 1), "h": round(b - t, 1), "why": why}
    if section:
        out["section"] = section
    if a11y:
        out["role"] = a11y.get("role")
        if a11y.get("name"):
            out["text"] = str(a11y["name"])[:60]
    return out


WIDGET_CLASS = __import__("re").compile(r"__azul-native-([a-z0-9-]+)")


def widget_of(entry):
    """The widget a listed node belongs to: the name in its `__azul-native-<widget>` class, else its tag."""
    node = entry.get("node", "")
    m = WIDGET_CLASS.search(node)
    return m.group(1) if m else (__import__("re").split(r"[.#]", node)[0] or "?")


def by_widget(entries):
    """{widget: how many of the entries} the most frequent first: what to fix first when one widget causes most of a list."""
    counts = {}
    for e in entries:
        w = widget_of(e)
        counts[w] = counts.get(w, 0) + 1
    return dict(sorted(counts.items(), key=lambda kv: (-kv[1], kv[0])))


def _outer(entries):
    """The entries that are not inside another entry's box: the offender, not every node inside it."""
    boxes = [(e, (e["x"], e["y"], e["x"] + e["w"], e["y"] + e["h"])) for e in entries]
    keep = []
    for e, box in boxes:
        area = (box[2] - box[0]) * (box[3] - box[1])
        contained = any(o is not e and _inside(box, ob) and (ob[2] - ob[0]) * (ob[3] - ob[1]) > area + 1.0 for o, ob in boxes)
        if not contained:
            keep.append(e)
    return keep


# ---- the audit --------------------------------------------------------------------------------------------------------------------

def audit(layout_answer, a11y_answer, state_answer, bars, orientation, scroll_answer=None, html_answer=None):
    """The lists described in the module's docstring for one moment. `bars` is parse_system_bars()'s answer (or None)."""
    nodes = layout_nodes(layout_answer)
    a11y = a11y_nodes(a11y_answer)
    state = window_state(state_answer)
    scale = float(state.get("hidpi_factor") or 0.0) or 1.0
    width_dp = float(state.get("logical_width") or 0.0)
    height_dp = float(state.get("logical_height") or 0.0)
    result = {"orientation": orientation, "window_dp": [round(width_dp, 1), round(height_dp, 1)], "pixels_per_dp": scale,
              "nodes": len(nodes), "a11y_nodes": len(a11y), "not_measured": NOT_MEASURED}
    if not nodes or width_dp <= 0:
        result["error"] = "no layout dump or no window size: nothing to audit"
        return result

    by_dom = {n.get("node_id"): n for n in a11y if n.get("node_id") is not None and n.get("dom_id") in (0, None)}
    by_id = {n.get("id"): n for n in a11y}
    layout_by_id = {n.get("node_id"): n for n in nodes}

    def box_of(a):
        """The node's box in dp (l, t, r, b): the BORDER box of its layout node when that contains the accessibility box, else the accessibility
        box. The accessibility export is the CONTENT box (position + padding + border inwards: a 48 x 48 dp key is 22 x 34 there), a person's
        finger lands on the border box. None when the node has no box."""
        b = a.get("bounds")
        content = tuple(v / scale for v in b) if b else None
        lay = layout_by_id.get(a.get("node_id"))
        r = lay.get("rect") if lay else None
        if r and r.get("width", 0) > 0 and r.get("height", 0) > 0:
            border = _rect_dp(r)
            if content is None or _inside(content, border, slack=2.0):
                return border
        return content

    def target_of(a):
        """The box a finger is heard from: `box_of`, grown on the axes where the engine's touch hit-slop published a longer accessibility box
        (a key 47.2 dp tall is 48 dp tall to a finger). Only the touch-target judgement uses it: the bars and the edges are about where a node is
        DRAWN."""
        box = box_of(a)
        b = a.get("bounds")
        if box and b:
            return _with_grown_axes(box, tuple(v / scale for v in b))
        return box

    # -- the VISIBLE part of a box: clipped by every ancestor that clips its children or scrolls (any axis), and by the root group (the window's content area)
    all_scrollers = {st.get("node_id") for st in scroll_states(scroll_answer) if st.get("node_id") is not None}

    def is_root_group(n):
        up = by_id.get(n.get("parent"))
        return up is None or up.get("role") == "Window"

    def is_clipper(n):
        return bool(n.get("clips_children")) or n.get("node_id") in all_scrollers or is_root_group(n)

    def visible_box(a, full):
        """`full` clipped by the boxes of the ancestors that clip; None when nothing of it is visible"""
        l, t, r, b = full
        parent, hops = by_id.get(a.get("parent")), 0
        while parent is not None and hops < 128:
            if parent.get("role") != "Window" and is_clipper(parent):
                pb = box_of(parent)
                if pb and pb[2] > pb[0] and pb[3] > pb[1]:
                    l, t, r, b = max(l, pb[0]), max(t, pb[1]), min(r, pb[2]), min(b, pb[3])
                    if r - l <= 0 or b - t <= 0:
                        return None
            parent, hops = by_id.get(parent.get("parent")), hops + 1
        return (l, t, r, b)

    # -- the box as far as it is visible INSIDE the window: clipped by an ancestor whose style says overflow-x: hidden, that does not scroll sideways (what it hides cannot be reached) and lies inside the
    # window itself (a card, a slider's track). A clip at the window's own edge (the page's scroll container) is not a hiding place: that the content is cut there IS the finding. (2 Dec 2026: the 400 x 4 dp
    # fill bars of three sliders, laid out at x -276 inside the overflow: hidden track, were counted as boxes crossing the left edge.)
    x_scrollers = {st.get("node_id") for st in scroll_states(scroll_answer) if st.get("max_scroll_x", 0.0) > SLACK_DP}
    css_clips = html_clips(html_answer)

    def edge_box(info, box):
        if not info:
            return box
        l, t, r, b = box
        parent, hops = by_id.get(info.get("parent")), 0
        while parent is not None and hops < 128:
            if parent.get("node_id") in css_clips and parent.get("node_id") not in x_scrollers and parent.get("role") != "Window":
                pb = box_of(parent)
                if pb and pb[2] > pb[0] and pb[3] > pb[1]:
                    # each side on its own: a track that ends past the window's right edge still hides what lies left of ITS left edge
                    if pb[0] >= SLACK_DP:
                        l = max(l, pb[0])
                    if pb[2] <= width_dp - SLACK_DP:
                        r = min(r, pb[2])
                    if r - l <= 0:
                        return None
            parent, hops = by_id.get(parent.get("parent")), hops + 1
        return (l, t, r, b)

    # -- the SECTION of the page a node belongs to: the card on its way up that sits directly in the page's scroll container (the OUTERMOST ancestor that clips its children), named by the
    # first heading or text in it. 2 Dec 2026: main asked for "the section of the page each finding belongs to" and it was dug out by hand; now every edge finding says it.
    section_cache = {}

    def first_named(card):
        stack = [card]
        while stack:
            x = stack.pop(0)
            if x is not card and x.get("name") and x.get("role") in ("Heading", "Label", "Paragraph", "StaticText"):
                return str(x["name"])[:48]
            stack = [by_id[c] for c in (x.get("children") or []) if c in by_id] + stack
        return str(card.get("name") or "")[:48]

    def section_of(info):
        if not info:
            return ""
        chain, cur, hops = [], info, 0
        while cur is not None and hops < 128:
            chain.append(cur)
            cur, hops = by_id.get(cur.get("parent")), hops + 1
        for i in range(len(chain) - 1, 0, -1):               # from the top down: the first ancestor that clips its children is the page's scroll container
            if chain[i].get("clips_children") and chain[i].get("role") != "Window":
                card = chain[i - 1]
                key = card.get("id")
                if key not in section_cache:
                    section_cache[key] = first_named(card)
                return section_cache[key]
        return ""

    # -- the scroll containers whose content is wider than they are and that fit the window themselves (a chips row, a strip of tabs): what lies inside one and passes
    # its edge is scrolled content, reached by scrolling, not a box that does not fit the window. (The first AzMaps audit counted the chips row's children as crossing.)
    scroller_ids = set()
    for st in scroll_states(scroll_answer):
        lay = layout_by_id.get(st.get("node_id"))
        r = lay.get("rect") if lay else None
        if (st.get("max_scroll_x", 0.0) > SLACK_DP and r and r.get("width", 0) > 0 and r["x"] >= -SLACK_DP and r["x"] + r["width"] <= width_dp + SLACK_DP
                and r.get("height", 0) <= SIDEWAYS_ROW_MAX_SHARE * height_dp):
            scroller_ids.add(st.get("node_id"))
    scroller_boxes = [_rect_dp(layout_by_id[i]["rect"]) for i in scroller_ids]

    def in_scroller(info, box):
        """True when the node lies inside a sideways scroller: an accessibility ancestor IS one, or its box starts inside a scroller's box and within its height."""
        hops, parent = 0, by_id.get(info.get("parent")) if info else None
        while parent is not None and hops < 64:
            if parent.get("node_id") in scroller_ids and parent.get("dom_id") in (0, None):
                return True
            parent, hops = by_id.get(parent.get("parent")), hops + 1
        return any(box[0] >= l - SLACK_DP and box[0] < r and box[1] >= t - SLACK_DP and box[3] <= b + SLACK_DP for l, t, r, b in scroller_boxes)

    # -- the window's edges (every DOM node of the layout)
    right, left, scrolled = [], [], {"right": 0, "left": 0}
    for n in nodes:
        r = n.get("rect")
        if not r or r.get("width", 0) <= 0 or r.get("height", 0) <= 0:
            continue
        box = _rect_dp(r)
        info = by_dom.get(n.get("node_id"))
        if info and info.get("hidden"):
            continue
        box = edge_box(info, box)
        if box is None:
            continue
        if box[0] < width_dp and box[2] > width_dp + SLACK_DP:
            if in_scroller(info, box):
                scrolled["right"] += 1
            else:
                right.append(_entry(n, info, box, f"right edge at {width_dp:.0f}: box ends at {box[2]:.0f}", section_of(info)))
        if box[2] > 0 and box[0] < -SLACK_DP:
            if in_scroller(info, box):
                scrolled["left"] += 1
            else:
                left.append(_entry(n, info, box, f"left edge at 0: box starts at {box[0]:.0f}", section_of(info)))
    for name, found in (("right", right), ("left", left)):
        found.sort(key=lambda e: (-e["w"], e["y"]))
        outer = _outer(found)
        sections = {}
        for e in outer:
            if e.get("section"):
                sections[e["section"]] = sections.get(e["section"], 0) + 1
        result[f"edge_{name}"] = {"count": len(found), "outer": len(outer), "top": outer, "by_widget": by_widget(outer), "by_section": sections, "in_sideways_scrollers": scrolled[name]}

    # -- under the bars (the a11y tree: device pixels)
    bands = (bars or {}).get("bands") or []
    origin_x, origin_y = window_origin(bars, width_dp * scale, height_dp * scale)
    under = {"tappable": [], "text": [], "boxes": 0}
    clipped_away = {"tappable": 0, "text": 0}       # in a bar's band by their laid-out box, but clipped away by a scroll container / the content area: below the fold, not under the bar

    def band_rect(band):
        return tuple((v - o) / scale for v, o in zip(band["rect"], (origin_x, origin_y, origin_x, origin_y)))    # the bars are in screen pixels, the boxes in the window's dp

    for a in a11y:
        if a.get("hidden") or a.get("dom_id") not in (0, None):
            continue
        full = box_of(a)
        if not full or full[2] - full[0] <= 0 or full[3] - full[1] <= 0:
            continue
        role = a.get("role")
        tappable = bool(a.get("clickable")) or role in INTERACTIVE_ROLES
        texty = bool(a.get("name")) and role in TEXT_ROLES
        box = visible_box(a, full)
        if box is None:
            # nothing of it is visible: say so when its laid-out box would have counted as under a bar
            for band in bands:
                bl, bt, br, bb = band_rect(band)
                if min(full[2], br) - max(full[0], bl) >= MIN_UNDER_BAR_DP and min(full[3], bb) - max(full[1], bt) >= MIN_UNDER_BAR_DP:
                    if tappable:
                        clipped_away["tappable"] += 1
                    elif texty:
                        clipped_away["text"] += 1
                    break
            continue
        for band in bands:
            bl, bt, br, bb = band_rect(band)
            dx = min(box[2], br) - max(box[0], bl)
            dy = min(box[3], bb) - max(box[1], bt)
            if dx >= MIN_UNDER_BAR_DP and dy >= MIN_UNDER_BAR_DP:
                depth = dy if (br - bl) >= (bb - bt) else dx          # a bar along the top or bottom is entered from the side of its height
                entry = _entry(layout_by_id.get(a.get("node_id")), a, box, f"{depth:.0f} dp under the {band['name']} bar")
                if tappable:
                    under["tappable"].append(entry)
                elif texty:
                    under["text"].append(entry)
                else:
                    under["boxes"] += 1
                break
    result["under_bars"] = {"bands_px": [{"name": b["name"], "rect": list(b["rect"])} for b in bands], "window_origin_px": [origin_x, origin_y],
                            "tappable": {"count": len(under["tappable"]), "top": under["tappable"]},
                            "text": {"count": len(under["text"]), "top": under["text"]},
                            "other_boxes": under["boxes"], "clipped_away": clipped_away}

    # -- touch targets
    small, tappable_count, covered, unknown = [], 0, 0, 0
    for a in a11y:
        role = a.get("role")
        if a.get("hidden") or a.get("disabled") or a.get("dom_id") not in (0, None):
            continue
        if not (a.get("clickable") or role in INTERACTIVE_ROLES):
            continue
        box = target_of(a)
        if not box:
            unknown += 1
            continue
        tappable_count += 1
        w, h = box[2] - box[0], box[3] - box[1]
        if w <= 0 or h <= 0 or min(w, h) >= MIN_TARGET_DP - 0.5:      # half a dp of layout rounding
            continue
        # a larger tappable ancestor takes the finger anyway
        parent, big_parent = by_id.get(a.get("parent")), False
        while parent is not None:
            pbox = target_of(parent)
            if pbox and (parent.get("clickable") or parent.get("role") in INTERACTIVE_ROLES):
                if min(pbox[2] - pbox[0], pbox[3] - pbox[1]) >= MIN_TARGET_DP:
                    big_parent = True
                    break
            parent = by_id.get(parent.get("parent"))
        if big_parent:
            covered += 1
            continue
        small.append(_entry(layout_by_id.get(a.get("node_id")), a, box, f"{w:.0f} x {h:.0f} dp"))
    small.sort(key=lambda e: (min(e["w"], e["h"]), e["y"]))
    roles = {}
    for e in small:
        roles[e.get("role") or "?"] = roles.get(e.get("role") or "?", 0) + 1
    result["small_targets"] = {"tappable": tappable_count, "no_bounds": unknown, "small": len(small), "inside_a_large_parent": covered,
                               "by_role": roles, "by_widget": by_widget(small), "top": small}

    # -- scroll containers wider than they are, and where every scroller stood when the boxes were read
    sideways, offsets = [], []
    for st in scroll_states(scroll_answer):
        lay = layout_by_id.get(st.get("node_id"))
        if abs(st.get("scroll_x", 0.0)) > 0.5 or abs(st.get("scroll_y", 0.0)) > 0.5:
            offsets.append({"node": _name(lay) if lay else f"node {st.get('node_id')}", "scroll_x": round(st.get("scroll_x", 0.0), 1),
                            "scroll_y": round(st.get("scroll_y", 0.0), 1)})
        if st.get("max_scroll_x", 0.0) > SLACK_DP:
            sideways.append({"node": _name(lay) if lay else f"node {st.get('node_id')}", "container_w": round(st.get("container_width", 0.0), 1),
                             "container_h": round(st.get("container_height", 0.0), 1), "content_w": round(st.get("content_width", 0.0), 1),
                             "max_scroll_x": round(st["max_scroll_x"], 1)})
    sideways.sort(key=lambda e: -e["max_scroll_x"])
    # a ROW that scrolls sideways (chips, a strip of tabs) is by design; a tall one is the page or a big pane: that is the finding (SIDEWAYS_ROW_MAX_SHARE)
    page_level = [e for e in sideways if e.get("container_h", 0.0) > SIDEWAYS_ROW_MAX_SHARE * height_dp]
    result["sideways_scroll"] = {"count": len(sideways), "page_level": len(page_level), "rows": len(sideways) - len(page_level), "top": sideways,
                                 "scrollers": len(scroll_states(scroll_answer)), "offset_at_reading": offsets}

    # -- text-bearing boxes that cross the window or a clipping ancestor
    cut = []
    for a in a11y:
        b = a.get("bounds")
        if not b or a.get("hidden") or not a.get("name") or a.get("role") not in TEXT_ROLES or a.get("dom_id") not in (0, None):
            continue
        box = tuple(v / scale for v in b)
        if box[2] - box[0] <= 0:
            continue
        why = None
        inside_scroller = in_scroller(a, box)
        if box[2] > width_dp + SLACK_DP and box[0] < width_dp and not inside_scroller:
            why = f"crosses the window's right edge ({box[2]:.0f} > {width_dp:.0f})"
        elif box[0] < -SLACK_DP and box[2] > 0 and not inside_scroller:
            why = f"crosses the window's left edge ({box[0]:.0f} < 0)"
        else:
            parent = by_id.get(a.get("parent"))
            while parent is not None and why is None:
                pb = parent.get("bounds")
                # a sideways scroller clips its children by design: its edge is not a cut
                if parent.get("clips_children") and pb and parent.get("node_id") not in scroller_ids:
                    pbox = tuple(v / scale for v in pb)
                    if box[2] > pbox[2] + SLACK_DP and box[0] < pbox[2]:
                        why = f"crosses the right edge of a clipping parent ({box[2]:.0f} > {pbox[2]:.0f})"
                    elif box[0] < pbox[0] - SLACK_DP and box[2] > pbox[0]:
                        why = f"crosses the left edge of a clipping parent ({box[0]:.0f} < {pbox[0]:.0f})"
                parent = by_id.get(parent.get("parent"))
        if why:
            cut.append(_entry(layout_by_id.get(a.get("node_id")), a, box, why))
    cut.sort(key=lambda e: (e["y"], e["x"]))
    result["cut_text"] = {"count": len(cut), "top": cut, "by_widget": by_widget(cut)}

    # -- text that is a localisation key
    raw, seen_text = [], {}
    for a in a11y:
        name = a.get("name")
        if a.get("hidden") or a.get("dom_id") not in (0, None) or not isinstance(name, str) or not RAW_KEY.match(name.strip()):
            continue
        b = a.get("bounds")
        box = tuple(v / scale for v in b) if b else (0.0, 0.0, 0.0, 0.0)
        entry = _entry(layout_by_id.get(a.get("node_id")), a, box, "the text is a message id, not words")
        # a button, its paragraph and the paragraph's text leaf carry one text: one entry, the first that has a box on the screen
        at = seen_text.get(name)
        if at is None:
            seen_text[name] = len(raw)
            raw.append(entry)
        elif raw[at]["w"] == 0 and entry["w"] > 0:
            raw[at] = entry
    result["raw_keys"] = {"count": len(raw), "top": raw}
    result["a11y_units"] = a11y_units(a11y, layout_by_id, scale, width_dp, bars)
    return result


TOUCH_FLOOR_DP = 48.0           # the platform's touch target floor on Android (iOS: 44 pt): layout/src/managers/a11y.rs touch_target_bounds publishes an interactive node smaller than it at the floor's size


def ui_root_bounds(xml_text, package):
    """The bounds [x0, y0, x1, y1] (SCREEN pixels) of the largest node of `package` in a `uiautomator dump`: the app's root as the system's accessibility services see it (the witness for the
    tree's view-local boxes: scripts/android/AzulAccessibilityBridge.java adds the host's location on the screen), or None."""
    best = None
    for m in re.finditer(r'<node\b[^>]*?\bpackage="([^"]*)"[^>]*?\bbounds="\[(-?\d+),(-?\d+)\]\[(-?\d+),(-?\d+)\]"', xml_text or ""):
        if m.group(1) != package:
            continue
        b = [int(m.group(i)) for i in range(2, 6)]
        area = (b[2] - b[0]) * (b[3] - b[1])
        if best is None or area > best[0]:
            best = (area, b)
    return best[1] if best else None


def _grown_by_the_floor(box_dp, layout_rect):
    """True when `box_dp` (l, t, r, b) is the layout node's box grown by the touch target floor: on each axis it is not longer than the node's (+ 2 dp), or the node is shorter than the floor and the box is
    the floor long, centred on the node (+- 2 dp)."""
    for lo, hi, start, length in ((0, 2, layout_rect["x"], layout_rect["width"]), (1, 3, layout_rect["y"], layout_rect["height"])):
        got = box_dp[hi] - box_dp[lo]
        if got <= length + 2.0 and box_dp[lo] >= start - 2.0:
            continue
        centre_got, centre_is = (box_dp[lo] + box_dp[hi]) / 2.0, start + length / 2.0
        if length < TOUCH_FLOOR_DP and abs(got - TOUCH_FLOOR_DP) <= 1.5 and abs(centre_got - centre_is) <= 2.0:
            continue
        return False
    return True


def a11y_units(a11y, layout_by_id, scale, width_dp, bars):
    """WP-A11Y's E16 (master 3d2c8beee4, 3 Dec 2026): the accessibility tree is published at the density the layout was made with, in DEVICE pixels. Two questions: (1) the root group's
    bounds equal the window's (the system's app bounds): portrait [0, 128, 1080, 2274] on the Pixel 8 image for every app (before the fix an empty AzReader library was published at 1.0:
    [0, 48.8, 411.4, 866.3]); (2) a node's accessibility box divided by the density lies inside its layout node's BORDER box (the export is the content box inside it, inset by padding and
    border; a hit-slop grown box would lie outside it by the slop): the count of nodes that do not is the mixed-units count. -> {"root_bounds": [...] | None, "app_bounds": [...] | None,
    "root_matches_app": bool | None, "published_in_dp": bool, "compared": n, "outside": m, "outside_top": [...]}"""
    out = {"root_bounds": None, "app_bounds": None, "root_matches_app": None, "published_in_dp": False, "compared": 0, "outside": 0, "outside_top": [], "dp_like": 0, "grown_by_the_floor": 0}
    by_id = {n.get("id"): n for n in a11y}
    roots = []
    for n in a11y:
        up = by_id.get(n.get("parent"))
        if (up is None or up.get("role") == "Window") and n.get("bounds") and n.get("dom_id") in (0, None):
            roots.append(n)
    if roots:
        root = max(roots, key=lambda n: (n["bounds"][2] - n["bounds"][0]) * (n["bounds"][3] - n["bounds"][1]))
        out["root_bounds"] = [round(float(v), 1) for v in root["bounds"]]
        out["published_in_dp"] = bool(width_dp) and abs(float(root["bounds"][2]) - float(root["bounds"][0]) - width_dp) < 2.0 and scale > 1.01
    app = (bars or {}).get("app")
    if app:
        out["app_bounds"] = [round(float(v), 1) for v in app]
        if out["root_bounds"]:
            # the tree is VIEW-LOCAL (WP-A11Y): the left edge may be the window's own 0 in a letterboxed landscape window and the top may lie below the status bar: the width and the bottom edge must equal the app's
            rb, ab = out["root_bounds"], out["app_bounds"]
            out["root_matches_app"] = abs((rb[2] - rb[0]) - (ab[2] - ab[0])) <= 2.0 and abs(rb[3] - ab[3]) <= 2.0 and rb[1] >= ab[1] - 2.0
    outside = []
    for a in a11y:
        b, lay = a.get("bounds"), layout_by_id.get(a.get("node_id"))
        r = lay.get("rect") if lay else None
        if not b or not r or a.get("hidden") or a.get("dom_id") not in (0, None) or r.get("width", 0) <= 0 or r.get("height", 0) <= 0:
            continue
        if (b[2] - b[0]) <= 0 or (b[3] - b[1]) <= 0:
            continue
        out["compared"] += 1
        content = tuple(float(v) / scale for v in b)           # both are in SCREEN coordinates: the layout rects in dp (the body starts at y 48.8 under the status bar), the accessibility boxes in px
        if scale > 1.01 and r["width"] >= 8 and r["height"] >= 8:
            rw, rh = (content[2] - content[0]) / r["width"], (content[3] - content[1]) / r["height"]
            if abs(rw - 1.0 / scale) < 0.06 and abs(rh - 1.0 / scale) < 0.06:
                out["dp_like"] += 1                            # a box a density-th of its layout node's: published in dp, not in device pixels
        if not _inside(content, _rect_dp(r), slack=2.0):
            if _grown_by_the_floor(content, r):
                out["grown_by_the_floor"] = out.get("grown_by_the_floor", 0) + 1       # the touch target rule working (commit 927d6f9e45): by design
            else:
                outside.append(_entry(lay, a, content, f"accessibility box {[round(float(v), 1) for v in b]} px is larger than the layout node's box and not the floor's growth ({scale} px per dp)"))
    out["outside"] = len(outside)
    out["outside_top"] = outside[:8]
    return out


# ---- the report -------------------------------------------------------------------------------------------------------------------

def _table(entries, columns):
    if not entries:
        return ["(none)", ""]
    shown, more = entries[:LIST_LIMIT], max(0, len(entries) - LIST_LIMIT)
    lines = ["| " + " | ".join(columns) + " |", "|" + "---|" * len(columns)]
    for e in shown:
        text = e.get("text", "")
        cells = {"node": e["node"], "role": e.get("role") or "", "text": text.replace("|", "/"), "x": e["x"], "y": e["y"], "w": e["w"], "h": e["h"], "why": e["why"],
                 "section": e.get("section", "")}
        lines.append("| " + " | ".join(str(cells[c]) for c in columns) + " |")
    return lines + ([f"... and {more} more (all of them are in layout-audit.json)"] if more else []) + [""]


def _top_widgets(counts, limit=14):
    items = list(counts.items())
    return ", ".join(f"{w} {n}" for w, n in items[:limit]) + (f", and {len(items) - limit} more" if len(items) > limit else "")


def report_markdown(audits, label=""):
    """One Markdown document for the audits of the orientations (a list of audit() results)."""
    out = [f"# Layout audit{': ' + label if label else ''}", ""]
    for a in audits:
        out += [f"## {a['orientation']}: window {a['window_dp'][0]} x {a['window_dp'][1]} dp ({a['pixels_per_dp']} device px per dp), "
                f"{a['nodes']} layout nodes, {a['a11y_nodes']} accessibility nodes", ""]
        if a.get("error"):
            out += [a["error"], ""]
            continue
        for side in ("right", "left"):
            e = a[f"edge_{side}"]
            out += [f"### Boxes crossing the {side} edge: {e['count']} ({e['outer']} outermost)", ""]
            if e.get("in_sideways_scrollers"):
                out += [f"Not counted: {e['in_sideways_scrollers']} boxes inside a scroll container that scrolls sideways (listed below) and passes its edge: scrolled content, not a page that does not fit.", ""]
            if e.get("by_widget"):
                out += ["by widget (outermost): " + _top_widgets(e["by_widget"]), ""]
            if e.get("by_section"):
                out += ["by section of the page (outermost boxes): " + ", ".join(f"{k} {v}" for k, v in sorted(e["by_section"].items(), key=lambda kv: -kv[1])), ""]
            out += _table(e["top"], ["section", "node", "role", "text", "x", "y", "w", "h", "why"])
        u = a["under_bars"]
        bands = ", ".join(f"{b['name']} {b['rect']}" for b in u["bands_px"]) or "none found"
        origin = u.get("window_origin_px") or [0, 0]
        letterbox = (f" The window starts at screen ({origin[0]}, {origin[1]}) px (the system letterboxes it beside a band): the bands are compared in the window's own coordinates."
                     if any(origin) else "")
        out += [f"### Under a system bar (bands in screen px: {bands})", "",
                f"tappable: {u['tappable']['count']}, text: {u['text']['count']}, other boxes: {u['other_boxes']}.{letterbox}", ""]
        ca = u.get("clipped_away") or {}
        if ca.get("tappable") or ca.get("text"):
            out += [f"Not counted: {ca.get('tappable', 0)} tappable and {ca.get('text', 0)} text nodes lie in a bar's band by their laid-out box but are clipped away by a scroll container "
                    "(below its fold): scroll content, not under the bar.", ""]
        out += _table(u["tappable"]["top"] + u["text"]["top"], ["node", "role", "text", "x", "y", "w", "h", "why"])
        s = a["small_targets"]
        out += [f"### Tappable nodes smaller than {MIN_TARGET_DP:.0f} dp: {s['small']} of {s['tappable']} "
                f"({s['inside_a_large_parent']} more sit inside a large tappable parent; {s['no_bounds']} have no box)",
                "", "by role: " + (", ".join(f"{r} {n}" for r, n in sorted(s["by_role"].items(), key=lambda kv: -kv[1])) or "none"), "",
                "by widget: " + (_top_widgets(s.get("by_widget") or {}) or "none"), ""]
        out += _table(s["top"], ["node", "role", "text", "x", "y", "w", "h"])
        c = a["cut_text"]
        out += [f"### Text-bearing boxes that cross an edge: {c['count']}", ""]
        if c.get("by_widget"):
            out += ["by widget: " + _top_widgets(c["by_widget"]), ""]
        out += _table(c["top"], ["node", "role", "text", "x", "y", "w", "h", "why"])
        rk = a["raw_keys"]
        out += [f"### Text that is a localisation key instead of words: {rk['count']}", ""]
        out += _table(rk["top"], ["node", "role", "text", "x", "y", "w", "h"])
        au = a.get("a11y_units")
        if au:
            verdict = "matches" if au["root_matches_app"] else ("DOES NOT match" if au["root_matches_app"] is False else "cannot be compared with")
            out += [f"### Accessibility tree units (device pixels, the window's own density): the root group {au['root_bounds']} {verdict} the app bounds {au['app_bounds']}"
                    + ("; it is published in dp (width = the window's dp width)" if au["published_in_dp"] else "")
                    + f"; {au.get('dp_like', 0)} boxes are a density-th of their layout node's size (published in dp); {au.get('grown_by_the_floor', 0)} of {au['compared']} are the touch target floor's growth of a small "
                    f"control to {TOUCH_FLOOR_DP:.0f} dp (by design); {au['outside']} are larger than their layout node otherwise (a composite widget's container, or the role on another node)", ""]
            out += _table(au["outside_top"], ["node", "role", "text", "x", "y", "w", "h", "why"])
        sw = a["sideways_scroll"]
        out += [f"### Scroll containers whose content is wider than the container: {sw['count']} of {sw['scrollers']} ({sw.get('page_level', sw['count'])} page-level: the page scrolls sideways; {sw.get('rows', 0)} rows by design)", ""]
        if sw["top"]:
            out += ["| node | container w x h (dp) | content w | scrolls sideways by |", "|---|---|---|---|"]
            out += [f"| {e['node']} | {e['container_w']} x {e['container_h']} | {e['content_w']} | {e['max_scroll_x']} |" for e in sw["top"][:LIST_LIMIT]] + [""]
        else:
            out += ["(none)", ""]
        out += ["Scroll offsets when the boxes were read: " + (", ".join(f"{o['node']} ({o['scroll_x']}, {o['scroll_y']})" for o in sw["offset_at_reading"]) or "all at the top"), "",
                "A box of a scrolling page passes under a bar while it scrolls; boxes of fixed parts (title, toolbars, bottom keys) must not lie under one.", ""]
        out += ["Not measured: " + "; ".join(a["not_measured"]), ""]
    return "\n".join(out) + "\n"


def compare_words(tree_a, tree_b):
    """The texts of two accessibility trees of the same app in two languages, node by node (the DOM index): -> {"named": nodes with a text
    in both, "changed": how many differ, "share": changed / named, "sample": [(a, b), ...] the first changed pairs, "raw_keys_b": the texts of
    `tree_b` that are message ids}. A language that did arrive changes the texts of an app that registers a bundle; ids in the second tree mean
    the bundle did not load."""
    def names(tree):
        return {n.get("node_id"): str(n.get("name")) for n in a11y_nodes(tree)
                if n.get("node_id") is not None and n.get("name") and n.get("dom_id") in (0, None)}
    a, b = names(tree_a), names(tree_b)
    both = [k for k in a if k in b]
    changed = [(a[k], b[k]) for k in both if a[k] != b[k]]
    return {"named": len(both), "changed": len(changed), "share": (len(changed) / len(both)) if both else 0.0, "sample": changed[:8],
            "raw_keys_b": sorted({v for v in b.values() if RAW_KEY.match(v.strip())})}


def summary_line(a):
    """One line for a step's note: the counts of the lists."""
    if a.get("error"):
        return f"{a['orientation']}: {a['error']}"
    u = a["under_bars"]
    return (f"{a['orientation']} {a['window_dp'][0]:.0f}x{a['window_dp'][1]:.0f} dp: {a['edge_right']['count']} boxes cross the right edge "
            f"({a['edge_right']['outer']} outermost), {a['edge_left']['count']} the left, {u['tappable']['count']} tappable and {u['text']['count']} text boxes "
            f"under a bar, {a['small_targets']['small']} of {a['small_targets']['tappable']} tappable nodes under {MIN_TARGET_DP:.0f} dp, "
            f"{a['cut_text']['count']} text boxes cross an edge, {a['sideways_scroll']['count']} scroll containers are wider than they are, "
            f"{a['raw_keys']['count']} texts are raw keys")


def load_dir(logs_dir, orientation):
    """The four dumps of one orientation from a logs folder -> audit() input, or None when the layout dump is missing."""
    logs = Path(logs_dir)

    def js(name):
        p = logs / f"{name}-{orientation}.json"
        return json.loads(p.read_text(encoding="utf-8")) if p.exists() else None

    layout = js("nodes-layout")
    if layout is None:
        return None
    dump = logs / f"dumpsys-window-{orientation}.txt"
    bars = parse_system_bars(dump.read_text(encoding="utf-8", errors="replace")) if dump.exists() else None
    html = js("dom-html")
    if html is None and orientation == "portrait" and (logs / "dom.html.json").exists():
        html = json.loads((logs / "dom.html.json").read_text(encoding="utf-8"))
    return audit(layout, js("a11y-tree"), js("get_state"), bars, orientation, js("scroll-states"), html)


def main(argv):
    if not argv:
        print(__doc__)
        return 2
    logs = Path(argv[0])
    logs = logs / "logs" if (logs / "logs").is_dir() else logs
    known = ("portrait", "landscape", "landscape-unfolded", "portrait-text-2.0")        # the last two exist only when the run unfolded the tab content / audited at font scale 2.0
    orients = [a for a in argv[1:] if a in known] or list(known)
    audits = [x for x in (load_dir(logs, o) for o in orients) if x]
    if not audits:
        print(f"no nodes-layout-<orientation>.json in {logs}")
        return 1
    print(report_markdown(audits, logs.parent.name))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
