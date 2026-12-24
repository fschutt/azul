#!/usr/bin/env python3
"""AzDrive end to end, headless, on a temporary Home folder with the sample files.

Walks Explorer's main flows through azul's debug server and asserts on the node tree, the
node layout, AzDrive's stdout markers and the files on disk:

     1. This PC: the drive tiles; the chrome on the sidebar family (src/ui_frame.rs) - the ribbon (no
        title row: its tab strip is the title bar; at This PC the File, Computer and View tabs), the
        window title (the path), the location in the File tab (no address row), the 18 px rail with
        its four quick-access buttons and the two status pies, the command line at the foot with the
        place's status, the source list from the rail's toggle (FAVORITES, LOCATIONS, CLOUD and their
        rows, This PC's row selected);
     1d. the sync pie's popover (a window of its own): nothing syncs, the drive's space; Escape;
     1b. the source list: a click on Documents goes there, a click on This PC comes back;
     2. open the Home drive (double-click its tile): the ribbon shows Home, Share, View;
     3. every layout (Ctrl+Shift+1..8; the icon layouts are azul's IconGrid, the others the
        folder's virtual view), then the ribbon's View > Layout gallery (Tiles, Details);
     4. sort: the Name header twice, then Size;
     5. into Documents; select (click, Ctrl+click, Shift+click), Home > Select all, Escape;
     6. type-ahead ("r" selects report.md);
     7. F2: rename notes.txt to todo.txt in place (the file on disk; End, Backspace over the
        whole name, typing), Home > Undo renames it back;
     8. Ctrl+Shift+N: a new folder (on disk), Escape keeps its name;
     9. Home > Copy / Paste into the new folder, again: the conflict dialog, "Keep both files";
    10. Delete: into the trash folder (on disk), Ctrl+Z brings it back;
    11. Backspace (up), Alt+Left (back), Alt+Right (forward);
    12. the panes: the preview comes for a file and goes for a folder, View > Preview pane
        off, its handle back (a text and an image preview), a thumbnail in the list and in Large icons,
        Navigation pane off / on (the source list open / the rail), the Details pane in the preview
        pane's place (they share the right side) and off, Alt+P: the preview pane again;
    13. Properties (Alt+Enter) in the in-window sheet, OK;
    14. View > Options: the backstage with the Options (its own title row), Escape;
    15. flora + dark: a screenshot;
    16. Ctrl+A / Ctrl+C with the content pane focused;
    17. the looks: This PC, Documents in Details and in Large icons, in flat and flora, by day
        and at night (17-<theme>-<mode>-<view>.png);
    18 to 25. (not in this file: they described the old chrome and were taken out when AzDrive moved to the sidebar family;
        the file's earlier version, in git, has them. Where their flows are covered now: the location's parents and its pen are
        apps/drive/e2e/redesign.json (azdrive_a_folder_row_of_the_sidebar_navigates_and_a_parent_of_the_location_goes_back,
        azdrive_the_pen_edits_the_location_and_the_list_narrows); the search view is redesign.json
        (azdrive_a_search_typed_in_the_command_line_opens_the_search_view), redesign_quick.json (the rail's Search button) and
        redesign_sizes.json (the grouped results at the text size 2.0); the folder sync's engine is apps/drive/e2e/sync
        (scripts/e2e_sync.sh). No scenario covers the dots menu (a native popover: ui_more_test), a folder of 3,000 files (the
        tests of listing.rs), the index, saved searches (find_tests.rs), location tabs (the tests of location_tabs.rs), Quick Look
        and the palette, a cloud drive's index and the sync's own windows (the pairing sheet, the popover).)

The source list shows the sample's Documents, Pictures and Music too (FAVORITES), and the path bar
the open folder's trail: a folder's ITEM is found through its name label (`item_node`), in
whichever DOM holds it - the folder's rows are a virtual view, a DOM of its own.

Usage (from the azul repository, after building libazul with the debug server and the test hooks,
`--features build-dll,test-hooks` - its keyring file AZ_KEYRING_FILE needs them -, and AzDrive with
`--features test-hooks`):

    python3 scripts/azdrive_e2e.py [--bin target/release/AzDrive] [--debug-port 8781]
        [--timeout 240] [--out /tmp/azdrive-shots] [--keep-logs]

Run it through the capped runner on a small machine:

    <scratchpad>/run_capped.sh --cap-mb 1500 --seconds 300 --log /tmp/azdrive-e2e.log -- \\
        python3 scripts/azdrive_e2e.py --bin target/release/AzDrive

Every op that changes state is followed by `wait_frame`s and an `until` on what it must cause;
every screenshot waits for the animations to finish (`settle`).
Every key_down has its key_up (the E2E key_up rule).
"""

import argparse
import calendar
import glob
import json
import zipfile
import os
import re
import shutil
import struct
import sys
import tempfile
import time
import zlib

import azlin_blake3
import azlin_e2e as e2e
import azlin_mock_stack
from azlin_e2e import Failure

# The key of the platform's shortcut modifier (KeyModifiers::primary_down):
# Cmd on macOS, Ctrl elsewhere.
PRIMARY = "meta" if sys.platform == "darwin" else "ctrl"

# AzDrive names its ids and classes with the app prefix `__azdrive_` (src/ids.rs, the wave-6
# prefix ruling); a binary built before that used `azdrive-<class>` and bare ids. The script
# finds out once which naming the window uses (NAMING) and asks C / I for every name.
NAMING = {"prefixed": True}


def C(name):
    """A class by its short name: `drive` -> `__azdrive_drive` (`azdrive-drive` before)."""
    if NAMING["prefixed"]:
        return "__azdrive_" + name.replace("-", "_")
    return "azdrive-" + name


def I(name):
    """An id by its short name: `rename-field` -> `__azdrive_rename_field` (bare before)."""
    if NAMING["prefixed"]:
        return "__azdrive_" + name.replace("-", "_")
    return name


# What AzDrive calls the computer it runs on (libs/appkit/src/this_computer.rs), in English.
THIS_COMPUTER = {"darwin": "This Mac", "win32": "This PC"}.get(sys.platform, "This computer")


def log(line):
    print("[azdrive-e2e] %s" % line, flush=True)


def norm(text):
    """A label as it reads: a large ribbon button sets a two-line label with no-break spaces
    between the words of a line."""
    return " ".join((text or "").replace(" ", " ").split())


# The location (layout/src/widgets/location_bar.rs), the sidebar (sidebar.rs) and the preview (preview.rs) by their
# widget classes: the rail, the open list, the toggle, a row's glyph; the pen, its field and the dots.
SIDE_TOGGLE = ".__azul-native-sidebar-toggle"
SIDE_RAIL = ".__azul-native-sidebar-rail"
SIDE_OPEN = ".__azul-native-sidebar-expanded"
SIDE_GLYPH = ".__azul-native-sidebar-status-icon"
LOCATION_PARENT = "__azul-native-location-crumb"
LOCATION_PEN = ".__azul-native-location-pen"
LOCATION_EDIT = ".__azul-native-location-edit"
LOCATION_MORE = ".__azul-native-location-more"
PREVIEW_PANE = ".__azul-native-preview-pane"
TITLEBAR = "__azul-native-titlebar"
# The ribbon's tab buttons and its tab content (layout/src/widgets/ribbon.rs): at rest the
# content is closed (height 0); a hover over a tab opens it, a double click locks it open.
RIBBON_TAB = "__azul-native-ribbon-tab"
RIBBON_CONTENT = "__azul-native-ribbon-content"


class Drive(e2e.App):
    """AzDrive under its debug server: the shared driver (`scripts/azlin_e2e.py`) with AzDrive's
    own reading of the window - two frames after an op, the texts of the text nodes, "has" as
    laid out with a size - its ribbon and the folder's rows in their virtual view's DOM."""

    def frame(self, n=2):
        super().frame(n)

    def texts(self, every_dom=False):
        if every_dom:
            return super().texts(every_dom)
        return [n.get("text") for n in self.hierarchy() if n.get("text")]

    def has(self, selector, every_dom=False):
        if every_dom:
            return super().has(selector, every_dom)
        answer = self.op("get_node_layout", selector=selector)
        if not isinstance(answer, dict) or answer.get("status") == "error":
            return False
        value = (answer.get("data") or {}).get("value") or {}
        rect = value.get("rect") or {}
        return rect.get("width", 0) > 0 and rect.get("height", 0) > 0

    def hierarchy_of(self, dom):
        """The nodes of DOM `dom` of the window (a virtual view's rows are a DOM of their own)."""
        answer = self.op("get_node_hierarchy", dom_id=dom)
        return [d for d in e2e.dicts(answer) if "index" in d and "type" in d]

    def doms(self):
        """The window's DOMs, the virtual views' first (their rows are the folder's items)."""
        return sorted(set(self.dom_ids()), key=lambda d: (d == 0, d))

    def press(self, op, dom, node, what):
        """`op` (click, double_click) on `node` of DOM `dom`, or the nearest ancestor of it that
        has a box (an inline label has none)."""
        parents = {n["index"]: n.get("parent") for n in self.hierarchy_of(dom)}
        at = node
        while isinstance(at, int) and at >= 0:
            answer = self.op(op, node_id=at, dom_id=dom, button="left")
            if isinstance(answer, dict) and answer.get("status") != "error":
                self.frame()
                return
            at = parents.get(at)
        raise Failure("%s on %s: no node from it up has a box" % (op, what))

    # ---- the ribbon ----

    def ribbon_texts(self, limit=40):
        """What the ribbon says now (the texts of its nodes), for the message of a wait that found
        none of what it looked for."""
        nodes, inside = self._within("#" + I("ribbon"))
        return [norm(n.get("text")) for n in nodes if norm(n.get("text")) and inside(n)][:limit]

    def until(self, what, check, interval=0.25):
        """`App.until`; a wait for a part of the ribbon that times out says what the ribbon holds."""
        try:
            return super().until(what, check, interval)
        except Failure as failure:
            if "ribbon" not in what:
                raise
            try:
                held = self.ribbon_texts()
            except (OSError, ValueError, KeyError):
                held = ["(the ribbon could not be read)"]
            raise Failure("%s [the ribbon holds: %s]" % (failure, held)) from failure

    def ribbon_node(self, label, prefix=False):
        """The node of the ribbon's control or tab labelled `label` (`prefix`: a label starting
        with it, as the Undo button names what it undoes), or None. Only a node with a box: the
        closed File menu's DOM is in the ribbon too (its Frequent places hold a "Home"), without
        one - a click there climbed to the File button and opened the menu."""
        nodes, inside = self._within("#" + I("ribbon"))
        for n in nodes:
            text = norm(n.get("text"))
            if not text or not inside(n):
                continue
            if text == label or (prefix and text.startswith(label)):
                node = n.get("parent", n["index"])
                rect = (self.value("get_node_layout", node_id=node) or {}).get("rect") or {}
                if rect.get("width"):
                    return node
        return None

    # The tab whose content the last `tab()` opened.
    open_tab = None

    def ribbon(self, label, prefix=False):
        """Clicks the ribbon's control `label` once it shows (its tab must be the active one).
        A control of the tab content is clicked with the content open: a click elsewhere (the
        source list) closes content the hover opened, and the closed content is zero high
        while its controls keep their boxes - a click on one lands on what lies beneath."""
        node = self.until('the ribbon\'s "%s"' % label,
                          lambda: self.ribbon_node(label, prefix))
        if self.open_tab and self.in_content(node) and not self.content_shows():
            self.content_open(self.open_tab)
            node = self.until('the ribbon\'s "%s"' % label,
                              lambda: self.ribbon_node(label, prefix))
        self.settle(limit=2.0)
        self.press("click", 0, node, 'the ribbon\'s "%s"' % label)

    def in_content(self, node):
        """Whether `node` lies in the ribbon's tab content (not a tab or the File button)."""
        nodes, inside = self._within("." + RIBBON_CONTENT)
        found = next((n for n in nodes if n["index"] == node), None)
        return found is not None and inside(found)

    def tab(self, name):
        """Clicks the ribbon's tab `name` (Home, Share, View, Computer) and waits for the app to
        take it - and for its content to show: the pointer stays on the tab, which opens it; if
        it does not open by itself, a double click on the tab locks it open."""
        before = self.count("AZDRIVE_RIBBON_TAB", re.escape(name))
        self.ribbon(name)
        # A click on the tab the ribbon shows already (a place whose tabs start with it, the
        # content locked open) switches nothing and the app hears nothing: its content counts.
        end = time.time() + 2.0
        while time.time() < end and self.count("AZDRIVE_RIBBON_TAB", re.escape(name)) <= before:
            self.frame(1)
            time.sleep(0.05)
        self.content_open(name)
        self.open_tab = name

    def content_shows(self):
        """Whether the ribbon's tab content is open (laid out with a height)."""
        return self.has("." + RIBBON_CONTENT)

    def content_open(self, name):
        """The tab content of tab `name` shows: open already, open after the hover delay, or
        locked open by a double click on the tab."""
        end = time.time() + 1.0
        while time.time() < end:
            if self.content_shows():
                return
            self.frame(1)
            time.sleep(0.05)
        node = self.until("the %s tab" % name, lambda: self.ribbon_node(name))
        self.press("double_click", 0, node, "the %s tab" % name)
        self.until("the %s tab's content locked open" % name, self.content_shows)

    def screenshot(self, path):
        """Waits for the animations first (the details pane slides its rows in)."""
        self.settle()
        super().screenshot(path)


# Explorer's layout keys: Ctrl+Shift+<digit> (the ribbon's View > Layout gallery shows four of
# the eight at a time; the keys reach every layout).
LAYOUTS = [
    ("1", "extra_large_icons"),
    ("2", "large_icons"),
    ("3", "medium_icons"),
    ("4", "small_icons"),
    ("5", "list"),
    ("7", "tiles"),
    ("8", "content"),
    ("6", "details"),
]


# The icon layouts are azul's IconGrid (layout/src/widgets/icon_grid.rs): its items, their
# labels and the boxes of their icons or thumbnails carry the widget's classes.
GRID_ITEM = "__azul-native-icon-grid-item"
GRID_LABEL = "__azul-native-icon-grid-label"
GRID_THUMB = "__azul-native-icon-grid-thumb"


def item_labels(app):
    """(dom, node, name) of every item label the window shows: the folder view's rows (its
    virtual view's DOM) or the IconGrid's labels, in document order."""
    found = []
    for dom in app.doms():
        nodes = app.hierarchy_of(dom)
        by_index = {n["index"]: n for n in nodes}
        for n in nodes:
            classes = n.get("classes") or []
            if C("name") in classes or GRID_LABEL in classes:
                # A search's result marks the terms in its name: the name is its spans' texts
                # (each span holds a text node).
                def texts_under(i):
                    node = by_index.get(i, {})
                    if node.get("text"):
                        return [node["text"]]
                    return [t for c in node.get("children") or [] for t in texts_under(c)]

                name = "".join(texts_under(n["index"]))
                if name:
                    found.append((dom, n["index"], name))
    return found


def item_count(app):
    """How many of the folder's items the view holds (its rows, or the IconGrid's)."""
    count = 0
    for dom in app.doms():
        count += sum(1 for n in app.hierarchy_of(dom)
                     if C("item") in (n.get("classes") or [])
                     or GRID_ITEM in (n.get("classes") or []))
    return count


def item_names(app):
    """The names of the folder's items the view holds, in the order it shows them."""
    return [name for _, _, name in item_labels(app)]


def item_node(app, name):
    """(dom, node) of the label of the folder's item `name` - never a ribbon control, a crumb or
    a source list row showing the same text ("New folder" is a ribbon button too)."""
    for dom, node, label in item_labels(app):
        if label == name:
            return (dom, node)
    return None


def thumbnail_drawn(app):
    """Whether a picture shows as a thumbnail: a hand-built cell's (`__azdrive_thumbnail`), or
    an image in an IconGrid item's icon box."""
    for dom in app.doms():
        nodes = app.hierarchy_of(dom)
        if any(C("thumbnail") in (n.get("classes") or []) for n in nodes):
            return True
        by_index = {n["index"]: n for n in nodes}
        for n in nodes:
            if GRID_THUMB in (n.get("classes") or []):
                for child in n.get("children") or []:
                    kind = str(by_index.get(child, {}).get("type") or "").lower()
                    if "image" in kind or kind == "img":
                        return True
    return False


def open_item(app, name):
    """Double-clicks the folder's item `name`."""
    dom, node = app.until('the item "%s"' % name, lambda: item_node(app, name))
    app.settle(limit=2.0)
    app.press("double_click", dom, node, 'the item "%s"' % name)


def select_item(app, name):
    """Clicks the folder's item `name` (its name label, never the source list's or the path
    bar's row of the same name)."""
    dom, node = app.until('the item "%s"' % name, lambda: item_node(app, name))
    app.settle(limit=2.0)
    app.press("click", dom, node, 'the item "%s"' % name)


def texts_in_view(app):
    """Every text of the folder view's virtual view (its rows: names, sizes, dates)."""
    out = []
    for dom in app.doms():
        if dom == 0:
            continue
        out.extend(n.get("text") for n in app.hierarchy_of(dom) if n.get("text"))
    return out


def node_by_id(app, dom_id):
    """The node of the window whose DOM id is `dom_id`, or None."""
    for n in app.hierarchy():
        if n.get("id") == dom_id:
            return n
    return None


def rect_of(app, selector):
    """The laid-out rect ({x, y, width, height}) of the node `selector` names."""
    rect = (app.value("get_node_layout", selector=selector) or {}).get("rect") or {}
    return {k: float(rect.get(k, 0)) for k in ("x", "y", "width", "height")}


def classes_of(app, dom_id):
    """The classes of the node whose DOM id is `dom_id` (none when it is not there)."""
    return (node_by_id(app, dom_id) or {}).get("classes") or []


def focused_id(app):
    """The DOM id of the node with the keyboard (the debug server's `get_focus_state`, whose
    selector carries `#<id>`), or None."""
    for d in e2e.dicts(app.op("get_focus_state")):
        node = d.get("focused_node")
        if isinstance(node, dict):
            m = re.search(r"#([A-Za-z0-9_-]+)", node.get("selector") or "")
            return m.group(1) if m else None
    return None


def focused_selector(app):
    """The selector of the node with the keyboard (classes and id), or ""."""
    for d in e2e.dicts(app.op("get_focus_state")):
        node = d.get("focused_node")
        if isinstance(node, dict):
            return node.get("selector") or ""
    return ""


def focus_search_box(app):
    """Ctrl+F: the command line at the window's foot takes the keyboard with a `?` in it (what is
    typed next is searched; a click on the line when the key did not - said in the log, it is the
    step's input that matters here)."""
    app.key("f", primary=True)
    for _ in range(8):
        if "text-input" in focused_selector(app):
            return
        app.frame()
    log("Ctrl+F did not focus the command line; clicking it")
    app.click(selector="#" + I("command-bar-input"))
    app.until("the command line has the keyboard", lambda: "text-input" in focused_selector(app))


def pane_title(app):
    """The title of the preview's pane at the window's right ("Preview", or "Details" while the
    details pane takes its place); empty while no pane is open."""
    texts = [t.strip() for t in app.texts_within(".__azul-native-preview-header") if t and t.strip()]
    return texts[0] if texts else ""


def side_open(app):
    """The source list open: the rail's toggle opens it (nothing to do while it is open)."""
    if not app.has(SIDE_OPEN):
        app.click(selector=SIDE_TOGGLE)
        app.until("the source list", lambda: app.has(SIDE_OPEN))


def side_row(app, label, double=False):
    """A click on the source list's row `label`: the list is opened first and stays open. (The rows
    carry no DOM id, a row is found by its words.)"""
    side_open(app)
    app.click_exact(label, double=double)


def sync_words(app):
    """What the sync popover says: a click on the first status pie of the sidebar (the sync) opens
    it (a window of its own beside the pie), Escape closes it."""
    before = len(app.window_ids())
    app.click(selector=".__azul-native-sidebar-status")
    pop = e2e.modal_window(app)
    pop.until("the sync popover", lambda: pop.has("#" + I("sync-popover")))
    words = " ".join(t for t in pop.texts() if t)
    pop.key("escape")
    app.until("the sync popover closed", lambda: len(app.window_ids()) <= before)
    return words


def close_search_view(app):
    """Escape in the search box clears its text (the view stays), Escape again closes the view;
    the folder's own rows show again."""
    focus_search_box(app)
    app.after("Escape clears the search", "AZDRIVE_SEARCH_CLEARED", r".*",
              lambda: app.key("escape"))
    app.after("Escape closes the search view", "AZDRIVE_SEARCH_CLOSED", r".*",
              lambda: app.key("escape"))


def write_png(path, width, height):
    """A `width` x `height` RGB picture (a colour ramp) as a PNG file. The sample's own picture
    is square, and a square picture cannot show whether a thumbnail keeps its proportions."""
    rows = b"".join(
        b"\x00" + bytes(v for x in range(width)
                        for v in (x * 255 // max(width - 1, 1), y * 255 // max(height - 1, 1), 160))
        for y in range(height))

    def chunk(kind, data):
        return (struct.pack(">I", len(data)) + kind + data
                + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF))

    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n"
                + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(rows))
                + chunk(b"IEND", b""))


# The non-square pictures in Home's Pictures folder: (name, width, height).
WIDE_PICTURE = ("panorama.png", 96, 48)
TALL_PICTURE = ("tower.png", 48, 96)


def thumbnail_sizes(app):
    """(width, height) of every picture the rows draw in an icon's place (`__azdrive_thumbnail`),
    in whichever DOM holds the rows."""
    sizes = []
    for dom in app.doms():
        for n in app.hierarchy_of(dom):
            if C("thumbnail") not in (n.get("classes") or []):
                continue
            answer = app.op("get_node_layout", node_id=n["index"], dom_id=dom)
            if not isinstance(answer, dict) or answer.get("status") == "error":
                continue
            rect = ((answer.get("data") or {}).get("value") or {}).get("rect") or {}
            sizes.append((float(rect.get("width", 0)), float(rect.get("height", 0))))
    return sizes


def check_thumbnails_whole(app, icon_px, layout):
    """The wide and the tall picture of the rows fill their `icon_px` icon square on the longer
    side and keep their proportions: the 2:1 picture is twice as wide as tall, the 1:2 one twice
    as tall as wide
    (Chrome's sizes for the same `<img>` under max-width / max-height). A sliver one or two
    pixels wide is the failure this guards."""
    def whole():
        sizes = thumbnail_sizes(app)
        if len(sizes) < 3:
            return None
        return sizes
    sizes = app.until("the %s pictures laid out" % layout, whole)
    for w, h in sizes:
        # No picture outgrows its square; a smaller one (the 16 px picture in List's 18 px
        # square) keeps its own size, as max-width / max-height never scale up.
        if max(w, h) > icon_px + 1.0 or min(w, h) < 2.0:
            raise Failure("%s: a thumbnail drawn %.1fx%.1f in a %.0f px icon square (all: %s)"
                          % (layout, w, h, icon_px, sizes))
    wide = [(w, h) for w, h in sizes if w >= 1.8 * h]
    tall = [(w, h) for w, h in sizes if h >= 1.8 * w]
    if not wide or not tall:
        raise Failure("%s: the wide and the tall picture do not keep their proportions: %s"
                      % (layout, sizes))
    for w, h in wide + tall:
        if abs(max(w, h) - icon_px) > 1.0 or min(w, h) < icon_px / 2.0 - 1.0:
            raise Failure("%s: the %.1fx%.1f picture does not fill its %.0f px icon square on its "
                          "longer side (all: %s)" % (layout, w, h, icon_px, sizes))
    log("%s: the pictures drawn whole: %s" % (layout, sizes))


def run(args, logs):
    binary = e2e.find_binary("AzDrive", args.bin, "AZDRIVE_BIN")
    log("AzDrive: %s" % binary)
    log("logs and data: %s" % logs)
    out = args.out or os.path.join(logs, "shots")
    os.makedirs(out, exist_ok=True)

    # --skip 1,1c,19: the steps (the numbers of this file's header) a run leaves out
    skipped = {step.strip() for step in args.skip.split(",") if step.strip()}

    def want(step):
        if step in skipped:
            log("skipped step %s" % step)
            return False
        return True

    # --keep-going: a step that fails is noted and the next one runs (what a failed step left behind may
    # fail the steps after it too: the first failure is the cause)
    failures = []

    home = os.path.join(logs, "home")
    os.makedirs(home)
    # Step 20's big folder: 3,000 files of five bytes each.
    big = os.path.join(home, "Big")
    os.makedirs(big)
    for i in range(3000):
        with open(os.path.join(big, "file-%05d.txt" % i), "wb") as f:
            f.write(b"hello")
    # Step 20's recount: a folder of 17 files (6 more are written while Home shows).
    os.makedirs(os.path.join(home, "Counted"))
    for i in range(17):
        with open(os.path.join(home, "Counted", "c-%02d.txt" % i), "wb") as f:
            f.write(b"x")
    # Step 21's search: a name three folders down, a word on the third line of another file.
    os.makedirs(os.path.join(home, "Find", "deep", "er"))
    with open(os.path.join(home, "Find", "deep", "er", "needle-report.txt"), "wb") as f:
        f.write(b"nothing to see here\n")
    with open(os.path.join(home, "Find", "plan.md"), "wb") as f:
        f.write(b"# Plan\n\nthe zebra-quartz line\n")
    with open(os.path.join(home, "Find", "other.txt"), "wb") as f:
        f.write(b"nothing either\n")
    # Step 12's thumbnails: a wide and a tall picture beside the sample's square one.
    os.makedirs(os.path.join(home, "Pictures"))
    for name, width, height in (WIDE_PICTURE, TALL_PICTURE):
        write_png(os.path.join(home, "Pictures", name), width, height)
    # Step 22's index: a Word document (a zip of XML, deflated: binary to the walk) holding a
    # word no other file holds.
    with zipfile.ZipFile(os.path.join(home, "Find", "Minutes.docx"), "w",
                         zipfile.ZIP_DEFLATED) as docx:
        docx.writestr("[Content_Types].xml", "<Types/>")
        docx.writestr(
            "word/document.xml",
            '<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.'
            'openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Narwhal '
            'tusk minutes</w:t></w:r></w:p></w:body></w:document>')
    cache = os.path.join(logs, "cache")
    # Every setting is a switch (src/args.rs); only the engine's AZ_BACKEND / AZ_DEBUG are
    # variables (the shared driver sets them).
    switches = [
        "--sample", "--screen", "this-pc", "--theme", "flat", "--mode", "light",
        "--language", "en",  # the clicks read English words (the system may be German)
        "--home", home,
        "--downloads", os.path.join(logs, "downloads"),
        "--data-dir", os.path.join(logs, "data"),  # the data tree (azul-appkit's data root)
        "--drives", os.path.join(logs, "config", "drives.json"),
        "--dialogs", "inline",
        "--cache-dir", cache,  # a cloud drive's last listing, the drives' indexes
    ]
    app = Drive("azdrive", binary, switches, args.debug_port, logs, args.timeout)
    docs = os.path.join(home, "Documents")
    stack = None
    try:
        # 1. This PC: the setup every step needs, then the window on the sidebar family (src/ui_frame.rs).
        app.until("the This PC view", lambda: app.printed("AZDRIVE_PLACE", r"this-pc"))
        app.until("the debug server", lambda: app.op("get_dom_tree"))
        app.must("resize", width=1280.0, height=800.0)
        app.frame(3)
        app.until("the drive tiles", lambda: app.nodes_with_class("__azdrive_drive") or
                  app.nodes_with_class("azdrive-drive"))
        NAMING["prefixed"] = bool(app.nodes_with_class("__azdrive_drive"))
        log("names: %s" % ("__azdrive_ prefixed" if NAMING["prefixed"] else "unprefixed (older build)"))

        if want("1"):
            try:
                # The ribbon over the content, its tab strip the title bar (no title row); its first tab,
                # File, is the location; at This PC the Computer and View tabs follow.
                app.until("the ribbon", lambda: app.has("#" + I("ribbon")))
                for tab in ("File", "Computer", "View"):
                    app.until("the ribbon's %s tab" % tab, lambda: app.ribbon_node(tab) is not None)
                if app.ribbon_node("Home") is not None or app.ribbon_node("Share") is not None:
                    raise Failure("This PC shows Home / Share: Windows 8 shows Computer and View there")
                app.until("the window title is the path",
                          lambda: app.printed("AZDRIVE_TITLE", re.escape(THIS_COMPUTER + " - AzDrive")))
                # The location: This PC has no parent, so its name stands alone; there is no address row.
                app.until("the location", lambda: app.has(".__azul-native-location"))
                app.until("the location's name", lambda: app.has(".__azul-native-location-name"))
                if app.nodes_with_class("__azul-native-address-bar"):
                    raise Failure("an address row shows (the location is the File tab now)")
                # The sidebar starts as the 18 px rail with its quick-access strip (Search, Undo, Paste, New folder).
                app.until("the rail", lambda: app.has(".__azul-native-sidebar-rail"))
                rail = rect_of(app, ".__azul-native-sidebar-rail")
                if abs(rail["width"] - 18.0) > 1.5:
                    raise Failure("the rail is %s px wide, not 18" % rail["width"])
                buttons = app.nodes_with_class("__azul-native-sidebar-quick-button")
                if len(buttons) != 4:
                    raise Failure("the rail's quick-access strip has %d buttons, not Search, Undo, Paste "
                                  "and New folder" % len(buttons))
                if len(app.nodes_with_class("__azul-native-sidebar-status")) < 2:
                    raise Failure("the rail shows fewer than the two status pies (the sync, the space)")
                # The foot is the command line: the place's status, the field.
                app.until("the command line", lambda: app.has("#__azdrive_command_bar"))
                app.until("its status counts the drives", lambda: app.shows(" drives"))
                # The toggle opens the source list: its sections, the places that are always there, the
                # sample's standard folders in Home (FAVORITES), the drives.
                app.click(selector=".__azul-native-sidebar-toggle")
                app.until("the source list", lambda: app.has(".__azul-native-sidebar-expanded"))
                for title in ("Favorites", "Locations", "Cloud"):
                    app.until("the section title %s" % title, lambda: app.exact(title) is not None)
                for row in ("Quick access", THIS_COMPUTER, "Home", "Azlin", "Add drive\u2026", "Documents",
                            "Pictures", "Music"):
                    app.until("the source list's %s" % row, lambda: app.exact(row) is not None)
                if not app.nodes_with_class("__azul-native-sidebar-selected"):
                    raise Failure("no row of the source list is the selected one (This PC)")
                app.until("This PC's groups", lambda: app.shows("Devices and drives"))
                if not app.has("#" + I("leaf")) and not app.has("#" + I("content")):
                    raise Failure("the content is not laid out")
                app.screenshot(os.path.join(out, "01-this-pc.png"))
                app.click(selector=".__azul-native-sidebar-toggle")
                app.until("the rail again", lambda: app.has(".__azul-native-sidebar-rail"))
                log("1. This PC: drive tiles, the ribbon (File, Computer, View; no title row), the window "
                    "title, the location in the File tab, no address row, the 18 px rail with its four "
                    "quick-access buttons and the two pies, the command line, the source list from the toggle")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("1", str(e)))
                log("FAILED step 1: %s" % e)

        # 1c (the tab area's hover reveal) is gone: the band under the tabs is always open.

        if want("1d"):
            try:
                # 1d. The pies' popover: a click on the sync pie opens it beside the pie (a window of its
                # own) with the sync's state and the drive's space; Escape closes it.
                windows_before = len(app.window_ids())
                app.click(selector=".__azul-native-sidebar-status")
                pop = e2e.modal_window(app)
                pop.until("the sync popover", lambda: pop.has("#" + I("sync-popover")))
                pop.until("its words: sync inactive here",
                          lambda: any("Sync inactive here" in t for t in pop.texts()))
                pop.until("the drive's space", lambda: any(" used of " in t for t in pop.texts()))
                pop.key("escape")
                app.until("the popover closed", lambda: len(app.window_ids()) <= windows_before)
                log("1d. the sync pie opened its popover (nothing syncs, the drive's space); Escape "
                    "closed it")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("1d", str(e)))
                log("FAILED step 1d: %s" % e)

        if want("1b"):
            try:
                # 1b. The source list from the toggle: a click goes, the keys walk the rows (roving focus),
                # Left and Right close and open what has a triangle.
                app.click(selector=".__azul-native-sidebar-toggle")
                app.until("the source list", lambda: app.has(".__azul-native-sidebar-expanded"))
                app.after("Documents from the source list", "AZDRIVE_PLACE", r"home Documents/",
                          lambda: app.click(text="Documents"))
                app.until("the location names Documents",
                          lambda: app.exact("Documents") is not None and app.has(".__azul-native-location-name"))
                app.after("This PC from the source list", "AZDRIVE_PLACE", r"this-pc",
                          lambda: app.click(text=THIS_COMPUTER))
                if app.printed("AZDRIVE_SELECTED", r"[1-9].*"):
                    raise Failure("a click in the source list selected items of the content")
                app.click(selector=".__azul-native-sidebar-toggle")
                app.until("the rail again", lambda: app.has(".__azul-native-sidebar-rail"))
                log("1b. the source list: a click went to Documents and back to This PC")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("1b", str(e)))
                log("FAILED step 1b: %s" % e)

        if want("2"):
            try:
                # 2. The Home drive.
                # On the tile's icon: its centre is the capacity bar, a ProgressBar, which is a
                # VirtualView of its own DOM - and a Hover event aimed into a child DOM does not
                # bubble out to the tile in the parent DOM (engine, reported to HEADLESS6).
                tile = app.nodes_with_class(C("drive"))[0]
                r = app.value("get_node_layout", node_id=tile)["rect"]
                listed = app.after("the Home drive's listing", "AZDRIVE_LISTED", r"home / \d+",
                                   lambda: (app.must("double_click", x=r["x"] + 24.0,
                                                     y=r["y"] + r["height"] / 2.0), app.frame()))
                log("2. opened the Home drive (%s)" % listed)
                for tab in ("Home", "Share", "View"):
                    app.until("the ribbon's %s tab" % tab, lambda: app.ribbon_node(tab) is not None)
                app.until("the window title is Home's path",
                          lambda: app.printed("AZDRIVE_TITLE", re.escape("Home - AzDrive")))
                app.until("Documents in the view", lambda: "Documents" in item_names(app))
                if ".hidden-settings" in item_names(app):
                    raise Failure("a hidden item shows while Hidden items is off")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("2", str(e)))
                log("FAILED step 2: %s" % e)

        if want("3"):
            try:
                # 3. Every layout (Ctrl+Shift+1..8), then the ribbon's Layout gallery.
                for digit, name in LAYOUTS:
                    app.after("the layout %s" % name, "AZDRIVE_LAYOUT", re.escape(name),
                              lambda: app.key(digit, primary=True, shift=True))
                    app.until("the %s view" % name, lambda: C("layout-" + name) in app.classes())
                    app.until("the items of %s" % name, lambda: item_count(app) >= 5)
                    if name in ("large_icons", "tiles"):
                        app.screenshot(os.path.join(out, "03-%s.png" % name))
                app.tab("View")
                # The gallery shows the row of four holding the current layout (Details: List, Details,
                # Tiles, Content).
                app.after("Tiles from the Layout gallery", "AZDRIVE_LAYOUT", r"tiles",
                          lambda: app.ribbon("Tiles"))
                app.after("Details from the Layout gallery", "AZDRIVE_LAYOUT", r"details",
                          lambda: app.ribbon("Details"))
                app.after("Large icons (Ctrl+Shift+2)", "AZDRIVE_LAYOUT", r"large_icons",
                          lambda: app.key("2", primary=True, shift=True))
                app.until("the icon grid (azul's IconGrid)", lambda: app.has("#" + I("icon-grid")))
                app.until("the grid's items", lambda: len(app.nodes_with_class(GRID_ITEM)) >= 5)
                app.after("back to Details", "AZDRIVE_LAYOUT", r"details",
                          lambda: app.key("6", primary=True, shift=True))
                app.until("the folder's rows (a virtual view)", lambda: app.has("#" + I("folder-rows")))
                log("3. all eight layouts render the folder (the icon layouts on azul's IconGrid, the "
                    "others a virtual view); View > Layout switches them")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("3", str(e)))
                log("FAILED step 3: %s" % e)

        if want("4"):
            try:
                # 4. Sort by the Name header (twice: descending), then by Size.
                app.until("the Details header", lambda: app.has("#" + I("details-header")))
                before = item_names(app)
                app.after("sort by name, descending", "AZDRIVE_SORT", r"Name desc",
                          lambda: app.click_exact("Name"))
                app.until("the reversed order",
                          lambda: [n for n in item_names(app)] == list(reversed(before)) or
                          item_names(app)[0] == sorted(before, key=str.lower)[-1])
                app.after("sort by name, ascending", "AZDRIVE_SORT", r"Name asc",
                          lambda: app.click_exact("Name"))
                app.after("sort by size", "AZDRIVE_SORT", r"Size asc", lambda: app.click_exact("Size"))
                # The group is non-capturing: `printed` is re.findall, which answers tuples for a
                # pattern with groups of its own, so "desc" could never have matched.
                app.after("sort by name again", "AZDRIVE_SORT", r"Name (?:asc|desc)",
                          lambda: app.click_exact("Name"))
                if app.printed("AZDRIVE_SORT", r"Name (?:asc|desc)")[-1] == "Name desc":
                    app.after("sort by name, ascending", "AZDRIVE_SORT", r"Name asc",
                              lambda: app.click_exact("Name"))
                log("4. the Name and Size headers sort (a second click reverses)")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("4", str(e)))
                log("FAILED step 4: %s" % e)

        if want("5"):
            try:
                # 5. Documents; selection.
                app.after("the Documents listing", "AZDRIVE_LISTED", r"home Documents/ \d+",
                          lambda: open_item(app, "Documents"))
                app.until("notes.txt", lambda: "notes.txt" in item_names(app))
                app.after("one selected", "AZDRIVE_SELECTED", r"1 Documents/notes\.txt",
                          lambda: select_item(app, "notes.txt"))
                app.after("Ctrl+click", "AZDRIVE_SELECTED", r"2 .*", lambda: (
                    app.op("key_down", key=PRIMARY, modifiers={PRIMARY: True}),
                    select_item(app, "report.md"),
                    app.op("key_up", key=PRIMARY, modifiers={PRIMARY: False})))
                app.after("Shift+click", "AZDRIVE_SELECTED", r"3 .*", lambda: (
                    app.op("key_down", key="shift", modifiers={"shift": True}),
                    select_item(app, "data.csv"),
                    app.op("key_up", key="shift", modifiers={"shift": False})))
                app.after("Escape", "AZDRIVE_SELECTED", r"0 -", lambda: app.key("escape"))
                app.tab("Home")
                app.after("Home > Select all", "AZDRIVE_SELECTED", r"3 .*",
                          lambda: app.ribbon("Select all"))
                app.after("Escape", "AZDRIVE_SELECTED", r"0 -", lambda: app.key("escape"))
                log("5. click, Ctrl+click, Shift+click, Home > Select all and Escape select as Explorer "
                    "does")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("5", str(e)))
                log("FAILED step 5: %s" % e)

        if want("6"):
            try:
                # 6. Type-ahead.
                app.after("type-ahead r", "AZDRIVE_SELECTED", r"1 Documents/report\.md",
                          lambda: app.key("r"))
                log("6. typing r selects report.md")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("6", str(e)))
                log("FAILED step 6: %s" % e)

        if want("7"):
            try:
                # 7. F2: rename in place; Home > Undo.
                app.after("notes.txt selected", "AZDRIVE_SELECTED", r"1 Documents/notes\.txt",
                          lambda: select_item(app, "notes.txt"))
                app.after("the rename field", "AZDRIVE_RENAMING", r"Documents/notes\.txt",
                          lambda: app.key("f2"))
                app.until("the rename field laid out",
                          lambda: app.has("#" + I("rename-field"), every_dom=True))
                # The field is in its row, in the virtual view's DOM (a tuple: DOM 0 is falsy).
                def rename_dom():
                    for d in app.doms():
                        if app._has_in("#" + I("rename-field"), d):
                            return (d,)
                    return None
                (field_dom,) = app.until("the rename field's DOM", rename_dom)
                app.must("focus_node", selector="#" + I("rename-field"), dom_id=field_dom)
                app.frame()
                app.key("end")
                for _ in range(len("notes.txt")):
                    app.key("backspace")
                app.must("text_input", text="todo.txt")
                app.frame()
                app.after("the rename", "AZDRIVE_DONE", r"renamed Documents/todo\.txt",
                          lambda: app.key("enter"))
                app.until("todo.txt on disk", lambda: os.path.isfile(os.path.join(docs, "todo.txt")))
                if os.path.exists(os.path.join(docs, "notes.txt")):
                    raise Failure("notes.txt is still there after the rename")
                app.ribbon("Undo rename", prefix=True)
                app.until("notes.txt back on disk (Undo)",
                          lambda: os.path.isfile(os.path.join(docs, "notes.txt")))
                log("7. F2 renamed notes.txt to todo.txt on disk; Home > Undo renamed it back")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("7", str(e)))
                log("FAILED step 7: %s" % e)

        if want("8"):
            try:
                # 8. A new folder.
                app.after("a new folder", "AZDRIVE_DONE", r"created Documents/New folder/",
                          lambda: app.key("n", primary=True, shift=True))
                app.until("the new folder on disk", lambda: os.path.isdir(os.path.join(docs, "New folder")))
                app.until("its rename field", lambda: app.has("#" + I("rename-field"), every_dom=True))
                app.key("escape")
                app.until("the field gone", lambda: not app.has("#" + I("rename-field"), every_dom=True))
                log("8. Ctrl+Shift+N made New folder on disk; Escape kept its name")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("8", str(e)))
                log("FAILED step 8: %s" % e)

        if want("9"):
            try:
                # 9. Copy / paste; a conflict; Keep both.
                app.after("notes.txt selected", "AZDRIVE_SELECTED", r"1 Documents/notes\.txt",
                          lambda: select_item(app, "notes.txt"))
                app.after("Home > Copy", "AZDRIVE_CLIPBOARD", r"copy 1", lambda: app.ribbon("Copy"))
                # The item, not the ribbon's "New folder" button.
                app.after("into New folder", "AZDRIVE_LISTED", r"home Documents/New folder/ \d+",
                          lambda: open_item(app, "New folder"))
                target = os.path.join(docs, "New folder")
                app.after("Home > Paste", "AZDRIVE_TRANSFER", r"\d+ done 1",
                          lambda: app.ribbon("Paste"))
                app.until("the copy on disk", lambda: os.path.isfile(os.path.join(target, "notes.txt")))
                app.after("the conflict", "AZDRIVE_TRANSFER", r"\d+ conflict 1",
                          lambda: app.ribbon("Paste"))
                app.until("the conflict dialog", lambda: app.has("#" + I("conflict")))
                app.screenshot(os.path.join(out, "09-conflict.png"))
                app.after("keep both", "AZDRIVE_TRANSFER", r"\d+ done 1",
                          lambda: (app.must("click", selector="#" + I("conflict-keep-both")), app.frame()))
                app.until("notes (2).txt on disk", lambda: os.path.isfile(os.path.join(target, "notes (2).txt")))
                log("9. Home > Copy / Paste copied into New folder; a second paste asked, Keep both made "
                    "notes (2).txt")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("9", str(e)))
                log("FAILED step 9: %s" % e)

        if want("10"):
            try:
                # 10. Delete into the trash; Ctrl+Z.
                app.after("notes (2).txt selected", "AZDRIVE_SELECTED", r"1 .*notes \(2\)\.txt",
                          lambda: select_item(app, "notes (2).txt"))
                app.after("the delete", "AZDRIVE_DELETED", r"1", lambda: app.key("delete"))
                app.until("notes (2).txt gone", lambda: not os.path.exists(os.path.join(target, "notes (2).txt")))
                trashed = glob.glob(os.path.join(home, ".azdrive-trash", "*", "Documents", "New folder", "notes (2).txt"))
                if not trashed:
                    raise Failure("the deleted file is not in the trash folder")
                app.key("z", primary=True)
                app.until("notes (2).txt back (Ctrl+Z)",
                          lambda: os.path.isfile(os.path.join(target, "notes (2).txt")))
                log("10. Delete moved the file into .azdrive-trash; Ctrl+Z brought it back")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("10", str(e)))
                log("FAILED step 10: %s" % e)

        if want("11"):
            try:
                # 11. Up, Back, Forward.
                app.after("Backspace (up)", "AZDRIVE_PLACE", r"home Documents/", lambda: app.key("backspace"))
                app.after("Alt+Left (back)", "AZDRIVE_PLACE", r"home Documents/New folder/",
                          lambda: app.key("left", alt=True))
                app.after("Alt+Right (forward)", "AZDRIVE_PLACE", r"home Documents/",
                          lambda: app.key("right", alt=True))
                log("11. Backspace went up, Alt+Left back, Alt+Right forward")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("11", str(e)))
                log("FAILED step 11: %s" % e)

        if want("12"):
            try:
                # 12. The pane beside the files comes for one file that it can show and goes for a folder (Auto, the
                # start). The preview and the details share it, so the details' switch takes the preview away.
                side_open(app)
                app.after("a text preview", "AZDRIVE_PREVIEW", r"text Documents/notes\.txt",
                          lambda: select_item(app, "notes.txt"))
                app.until("the preview came by itself", lambda: pane_title(app) == "Preview")
                app.after("the preview goes for a folder", "AZDRIVE_PANES", r"true false false auto",
                          lambda: select_item(app, "New folder"))
                app.until("no preview for a folder", lambda: not app.has(PREVIEW_PANE))
                app.after("the preview comes again", "AZDRIVE_PANES", r"true true false auto",
                          lambda: select_item(app, "notes.txt"))
                app.tab("View")
                app.after("the preview pane off", "AZDRIVE_PANES", r"true false false off",
                          lambda: app.ribbon("Preview pane"))
                app.until("no preview pane", lambda: not app.has(PREVIEW_PANE))
                app.after("the handle brings it back", "AZDRIVE_PANES", r"true true false auto",
                          lambda: app.click(selector="#" + I("preview-handle")))
                app.until("the preview pane laid out again", lambda: pane_title(app) == "Preview")
                app.until("the text in the preview", lambda: app.has("#" + I("preview-text")))
                app.after("up to Home", "AZDRIVE_PLACE", r"home /", lambda: app.key("backspace"))
                app.after("Pictures", "AZDRIVE_LISTED", r"home Pictures/ \d+",
                          lambda: open_item(app, "Pictures"))
                # The list shows its pictures as thumbnails in their icons' place: the pictures in view
                # get one as soon as the folder lists them.
                app.until("a thumbnail in the list",
                          lambda: app.count("AZDRIVE_THUMBNAIL", r"Pictures/gradient\.png") > 0)
                app.until("the thumbnail drawn in the list", lambda: thumbnail_drawn(app))
                for name, _, _ in (WIDE_PICTURE, TALL_PICTURE):
                    app.until("a thumbnail of %s" % name,
                              lambda: app.count("AZDRIVE_THUMBNAIL", r"Pictures/" + re.escape(name)) > 0)
                check_thumbnails_whole(app, 16.0, "Details")
                app.after("List", "AZDRIVE_LAYOUT", r"list", lambda: app.key("5", primary=True, shift=True))
                check_thumbnails_whole(app, 18.0, "List")
                app.screenshot(os.path.join(out, "12-list-thumbnails.png"))
                app.after("Details again", "AZDRIVE_LAYOUT", r"details",
                          lambda: app.key("6", primary=True, shift=True))
                app.after("another picture's preview", "AZDRIVE_PREVIEW", r"image Pictures/tower\.png",
                          lambda: select_item(app, "tower.png"))
                app.after("an image preview", "AZDRIVE_PREVIEW", r"image Pictures/gradient\.png",
                          lambda: select_item(app, "gradient.png"))
                app.until("the image in the preview", lambda: app.has("#" + I("preview-image")))
                app.screenshot(os.path.join(out, "12-preview.png"))
                # Large icons (the IconGrid) show the same thumbnail at once: it is made once.
                app.after("Large icons", "AZDRIVE_LAYOUT", r"large_icons",
                          lambda: app.key("2", primary=True, shift=True))
                app.until("the thumbnail drawn", lambda: thumbnail_drawn(app))
                app.screenshot(os.path.join(out, "12-thumbnails.png"))
                app.after("back to Details", "AZDRIVE_LAYOUT", r"details",
                          lambda: app.key("6", primary=True, shift=True))
                app.after("the navigation pane off", "AZDRIVE_PANES", r"false true false auto",
                          lambda: app.ribbon("Navigation pane"))
                app.until("no tree", lambda: not app.has(SIDE_OPEN))
                app.after("the navigation pane on", "AZDRIVE_PANES", r"true true false auto",
                          lambda: app.ribbon("Navigation pane"))
                app.until("the tree back", lambda: app.has(SIDE_OPEN))
                app.after("the details pane in the preview pane's place", "AZDRIVE_PANES",
                          r"true false true auto", lambda: app.ribbon("Details pane"))
                app.until("the details pane laid out", lambda: pane_title(app) == "Details")
                app.until("no preview pane", lambda: pane_title(app) != "Preview")
                app.after("the details pane off", "AZDRIVE_PANES", r"true false false off",
                          lambda: app.ribbon("Details pane"))
                app.until("no details pane", lambda: not app.has(PREVIEW_PANE))
                app.after("Alt+P: the preview pane again", "AZDRIVE_PANES", r"true true false auto",
                          lambda: app.key("p", alt=True))
                app.until("the preview pane back", lambda: app.has(PREVIEW_PANE))
                log("12. View: Preview pane (text and image), the thumbnail in Large icons, Navigation "
                    "pane, the Details pane in the preview's place, Alt+P")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("12", str(e)))
                log("FAILED step 12: %s" % e)

        if want("13"):
            try:
                # 13. Properties.
                app.after("gradient.png selected", "AZDRIVE_SELECTED", r"1 Pictures/gradient\.png",
                          lambda: select_item(app, "gradient.png"))
                app.after("Properties", "AZDRIVE_DONE", r"properties 1", lambda: app.key("enter", alt=True))
                app.until("the Properties sheet", lambda: app.has("#" + I("properties")))
                app.until("its title", lambda: app.shows("gradient.png Properties"))
                app.screenshot(os.path.join(out, "13-properties.png"))
                app.click_exact("OK")
                app.until("the sheet closed", lambda: not app.has("#" + I("properties")))
                log("13. Alt+Enter opened Properties; OK closed it")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("13", str(e)))
                log("FAILED step 13: %s" % e)

        if want("13b"):
            try:
                # 13b. A WAV previews (and could play through azul's AudioSink).
                app.after("up to Home", "AZDRIVE_PLACE", r"home /", lambda: app.key("backspace"))
                app.after("Music", "AZDRIVE_LISTED", r"home Music/ \d+",
                          lambda: open_item(app, "Music"))
                app.after("an audio preview", "AZDRIVE_PREVIEW", r"audio Music/chime\.wav", lambda: select_item(app, "chime.wav"))
                app.until("the sound's preview", lambda: app.has("#" + I("preview-audio")))
                app.until("its Play button", lambda: app.has("#" + I("preview-play")))
                log("13b. chime.wav previews as a sound with Play")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("13b", str(e)))
                log("FAILED step 13b: %s" % e)

        if want("14"):
            try:
                # 14. View > Options: the backstage and the Options, with a title row of their own (the
                # ribbon, whose tabs are the title bar, is not there).
                app.tab("View")
                app.ribbon("Options")
                app.until("the Options", lambda: app.has("#" + I("settings")))
                app.screenshot(os.path.join(out, "14-options.png"))
                if NAMING["prefixed"]:
                    # The Options are azul-appkit's page: Appearance saves the theme into the data
                    # tree (drive/settings.json), so it is there on the next start.
                    app.click_exact("General")
                    app.until("the General options", lambda: app.shows("Design"))
                    app.after("the theme saved", "AZDRIVE_SETTINGS_SAVED", r"drive/settings\.json",
                              lambda: app.click_exact("Flora"))
                    saved = os.path.join(logs, "data", "drive", "settings.json")
                    app.until("flora in the settings file",
                              lambda: os.path.isfile(saved) and '"flora"' in open(saved).read())
                    app.click_exact("Flat")
                    app.until("flat in the settings file", lambda: '"flat"' in open(saved).read())
                app.key("escape")
                app.until("the backstage closed", lambda: not app.has("#" + I("settings")))
                app.until("the ribbon back", lambda: app.has("#" + I("ribbon")))
                log("14. View > Options opened the Options (the theme saved into the data tree); Escape "
                    "closed them")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("14", str(e)))
                log("FAILED step 14: %s" % e)

        if want("15"):
            try:
                # 15. Flora, dark.
                app.must("set_theme", theme="flora")
                app.must("set_mode", mode="dark")
                app.frame(4)
                app.screenshot(os.path.join(out, "15-flora-dark.png"))
                log("15. flora + dark")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("15", str(e)))
                log("FAILED step 15: %s" % e)

        if want("16"):
            try:
                # 16. The editing keys with the content pane focused (a click focuses it): Ctrl+A,
                # Ctrl+C reach Explorer's keyboard.
                app.after("up to Home", "AZDRIVE_PLACE", r"home /", lambda: app.key("backspace"))
                app.after("an item selected", "AZDRIVE_SELECTED", r"1 Documents/",
                          lambda: select_item(app, "Documents"))
                app.after("Ctrl+A", "AZDRIVE_SELECTED", r"[2-9] .*", lambda: app.key("a", primary=True))
                app.after("Ctrl+C", "AZDRIVE_CLIPBOARD", r"copy [2-9]", lambda: app.key("c", primary=True))
                app.key("escape")
                log("16. Ctrl+A and Ctrl+C reach Explorer's keyboard while the content pane has focus")
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("16", str(e)))
                log("FAILED step 16: %s" % e)

        if want("17"):
            try:
                # 17. The looks the design is judged by: This PC, Documents in Details and in Large
                # icons - in flat (Office 2010) and flora (the website), by day and at night.
                for theme in ("flat", "flora"):
                    for mode in ("light", "dark"):
                        app.must("set_theme", theme=theme)
                        app.must("set_mode", mode=mode)
                        app.frame(4)
                        look = "%s-%s" % (theme, mode)
                        app.after("This PC (%s)" % look, "AZDRIVE_PLACE", r"this-pc",
                                  lambda: side_row(app, THIS_COMPUTER))
                        app.until("the drive tiles (%s)" % look, lambda: app.nodes_with_class(C("drive")))
                        app.screenshot(os.path.join(out, "17-%s-this-pc.png" % look))
                        app.after("Documents (%s)" % look, "AZDRIVE_LISTED", r"home Documents/ \d+",
                                  lambda: side_row(app, "Documents"))
                        app.after("Details (%s)" % look, "AZDRIVE_LAYOUT", r"details",
                                  lambda: app.key("6", primary=True, shift=True))
                        app.until("the Details header (%s)" % look,
                                  lambda: app.has("#" + I("details-header")))
                        app.screenshot(os.path.join(out, "17-%s-details.png" % look))
                        app.after("Large icons (%s)" % look, "AZDRIVE_LAYOUT", r"large_icons",
                                  lambda: app.key("2", primary=True, shift=True))
                        app.until("the icon grid (%s)" % look, lambda: app.has("#" + I("icon-grid")))
                        app.screenshot(os.path.join(out, "17-%s-large-icons.png" % look))
                app.must("set_theme", theme="flat")
                app.must("set_mode", mode="light")
                app.after("Details", "AZDRIVE_LAYOUT", r"details",
                          lambda: app.key("6", primary=True, shift=True))
                log("17. This PC, Details and Large icons in flat and flora, light and dark: %s" % out)
            except Failure as e:
                if not args.keep_going:
                    raise
                failures.append(("17", str(e)))
                log("FAILED step 17: %s" % e)

        if failures:
            log("FAILED steps: %s" % ", ".join("%s (%s)" % (step, why[:120]) for step, why in failures))
            return False
        log("PASS: AzDrive browsed, laid out, sorted, selected, renamed, created, copied, "
            "resolved a conflict, deleted and undid, walked the history, toggled the panes, "
            "showed Properties and the Options and took the editing keys")
        return True
    except Failure:
        for name, path in (("stdout", app.out_path), ("stderr", app.err_path)):
            print("\n----- azdrive %s (tail) -----\n%s" % (name, e2e.tail(path)))
        raise
    finally:
        app.stop()
        if stack is not None:
            stack.stop()


# ==== 25. The folder sync ====

SYNC_DRIVE = "e2e-sync"
SYNC_BUCKET = "e2e-sync"
SYNC_NAME = "Sync drive"
# This computer's name in conflict copies (azcloud-kit's device_name: $AZCLOUD_DEVICE).
SYNC_DEVICE = "e2e-laptop"
# The Azlin drive unpaid past its grace (the mock token server's development sign-up).
PAID_NAME = "Unpaid drive"


def sync_drives_file(path, s3_url, extra=()):
    """A drives file with one S3 drive on the mock stack's S3 (its keys in the keyring file),
    and the drives-file entries `extra`."""
    os.makedirs(os.path.dirname(path), exist_ok=True)
    entry = {
        "id": SYNC_DRIVE,
        "name": SYNC_NAME,
        "location": {
            "kind": "s3",
            "endpoint": s3_url,
            "region": azlin_mock_stack.REGION,
            "bucket": SYNC_BUCKET,
            "path_style": True,
            "auth": {"type": "keyring"},
        },
    }
    with open(path, "w", encoding="utf-8") as f:
        json.dump({"format": "azul-storage.drives", "version": 1,
                   "drives": [entry] + list(extra)}, f)


def sync_keyring_file(path, extra=None):
    """The headless keyring (AZ_KEYRING_FILE) holding the drive's keys (and `extra` entries)."""
    secret = json.dumps({"access_key_id": azlin_mock_stack.ACCESS_KEY,
                         "secret_access_key": azlin_mock_stack.SECRET_KEY})
    entries = {"azul-storage/s3/" + SYNC_DRIVE: secret}
    entries.update(extra or {})
    with open(path, "w", encoding="utf-8") as f:
        json.dump(entries, f)


def azlin_session(bundle):
    """The keyring text of an Azlin drive's session (azcloud-kit's AzlinSession) from a sign-up's
    bundle."""
    creds = bundle["credentials"]
    expires = calendar.timegm(time.strptime(creds["expires_at"], "%Y-%m-%dT%H:%M:%SZ"))
    return json.dumps({
        "drive_id": bundle["drive"]["id"],
        "drive_token": bundle["drive_token"],
        "access_key_id": creds["access_key_id"],
        "secret_access_key": creds["secret_access_key"],
        "session_token": creds["session_token"],
        "expires_at": expires,
    })


def sync_meta(s3_root, bucket=SYNC_BUCKET):
    """The bucket's folder of the sync's bookkeeping (the whole drive syncs: prefix "")."""
    return os.path.join(s3_root, bucket, ".azlin")


def sync_index(s3_root, bucket=SYNC_BUCKET):
    with open(os.path.join(sync_meta(s3_root, bucket), "index.json"), "r",
              encoding="utf-8") as f:
        return json.load(f)


def other_device_writes(s3_root, key, data, device="e2e-desktop", bucket=SYNC_BUCKET):
    """Another device's commit of `key` = `data`: its blob (named by its BLAKE3) and the index
    one generation on, written into the mock S3's folder as that device's sync would."""
    meta = sync_meta(s3_root, bucket)
    digest = azlin_blake3.hex_digest(data)
    blob = os.path.join(meta, "blobs", digest[:2], digest)
    os.makedirs(os.path.dirname(blob), exist_ok=True)
    with open(blob, "wb") as f:
        f.write(data)
    index = sync_index(s3_root, bucket)
    now = int(time.time())
    index["generation"] += 1
    index["files"][key] = {"hash": digest, "size": len(data), "mtime": now,
                           "gen": index["generation"], "device": device}
    index["updated_at"] = now
    index["updated_by"] = device
    path = os.path.join(meta, "index.json")
    tmp = path + ".e2e-tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(json.dumps(index, indent=2) + "\n")
    os.replace(tmp, path)


def write_network(path, words):
    """The headless network azul reads (AZ_NETWORK_STATE_FILE, at every query): words such as
    "cellular metered", "wifi constrained" or "wifi"."""
    tmp = path + ".e2e-tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(words + "\n")
    os.replace(tmp, path)


def write_battery(path, words):
    """The headless battery azul reads (AZ_BATTERY_STATE_FILE, at every query; the headless
    power follows it): words such as "battery 23 discharging", "charging 90" or
    "battery 8 discharging low-power serious"."""
    tmp = path + ".e2e-tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(words + "\n")
    os.replace(tmp, path)


def last_status(app, drive_id):
    """What drive `drive_id`'s status line said last (AZDRIVE_SYNC_STATUS), or None."""
    said = app.printed("AZDRIVE_SYNC_STATUS", re.escape(drive_id) + r" .*")
    return said[-1].split(" ", 1)[1] if said else None


def settled(status):
    """Whether a status line (its key form: azdrive-sync-status-...) says the drive synced: no
    pause for the network, no pass running."""
    return bool(status) and "metered" not in status and "syncing" not in status


def synced_setting(view, drive_id, name):
    """A synced drive's setting `name` as the view settings file keeps it (None: not there)."""
    try:
        with open(view, "r", encoding="utf-8") as f:
            settings = json.load(f)
    except (OSError, ValueError):
        return None
    for setup in settings.get("synced", []):
        if setup.get("drive_id") == drive_id:
            return setup.get(name)
    return None


def press_or_explain(app, out, selector, key, pattern, what, shot, question=None,
                     under=None, missed=None):
    """Clicks `selector` once it stands still and waits a few seconds for a new `<key>
    <pattern>` line. When none comes, the window is examined: a screenshot before
    (`<shot>-before.png`) and after (`<shot>-after.png`) the click, whether `question` (the
    dialog) and the node still show, the node's rect, what each DOM has at its centre, the
    scrollbars of `under` (the node the dialog lies over) - and whether a click at the node's
    left edge, or Enter on it, does what the click did not: that tells a click that missed the
    node from a node whose callback did nothing. When one of them did it, the notes go to
    `missed` and the step goes on - it still fails at its end with them, after the steps
    behind this one ran; otherwise it fails here. A click that missed before (the same `shot`)
    is only noted again, so a dozen misses do not use up the step's time."""
    tag = "[%s] " % shot
    again = missed is not None and any(m.startswith(tag) for m in missed)
    if not again:
        app.screenshot(os.path.join(out, shot + "-before.png"))
    before = app.count(key, pattern)
    came = lambda: app.count(key, pattern) > before
    app.click(selector=selector)
    end = time.time() + 4.0
    while time.time() < end:
        if came():
            return
        time.sleep(0.25)
    notes = [tag + "%s: no %s line after a click at the centre of %s" % (what, key, selector)]
    if not again:
        app.screenshot(os.path.join(out, shot + "-after.png"))
    if question:
        notes.append("%s shows: %s" % (question, app.has(question)))
    notes.append("%s shows: %s" % (selector, app.has(selector)))
    layout = app.op("get_node_layout", selector=selector)
    value = (layout.get("data") or {}).get("value") if isinstance(layout, dict) else None
    rect = (value or {}).get("rect") or {}
    notes.append("its rect: %s" % json.dumps(rect))
    if under and not again:
        bars = app.op("get_scrollbar_info", selector=under, orientation="both")
        notes.append("the scrollbars of %s: %s" % (
            under, json.dumps((bars or {}).get("data"))[:400]))
    if rect.get("width"):
        cx = rect["x"] + rect["width"] / 2.0
        cy = rect["y"] + rect["height"] / 2.0
        for dom in ([] if again else app.dom_ids()):
            hit = app.op("hit_test", x=cx, y=cy, dom_id=dom)
            notes.append("hit_test dom %s at (%.0f, %.0f): %s" % (
                dom, cx, cy, json.dumps((hit or {}).get("data"))[:160]))
        app.must("click", x=rect["x"] + 6.0, y=cy)
        app.frame(2)
        time.sleep(1.5)
        notes.append("a click at its left edge: %s" % ("did it" if came() else "nothing"))
    if not came():
        app.must("focus_node", selector=selector)
        app.frame(2)
        app.key("enter")
        time.sleep(1.5)
        notes.append("Enter on it: %s" % ("did it" if came() else "nothing"))
    if came() and missed is not None:
        log("NOTE: " + "; ".join(notes))
        missed.append("; ".join(notes))
        return
    raise Failure("; ".join(notes))


def read_file(path):
    try:
        with open(path, "rb") as f:
            return f.read()
    except OSError:
        return None




def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--bin")
    parser.add_argument("--debug-port", type=int, default=8781)
    parser.add_argument("--timeout", type=float, default=240)
    parser.add_argument("--out")
    parser.add_argument("--keep-logs", action="store_true")
    parser.add_argument("--keep-going", action="store_true",
                        help="note a failed step and run the next one (the report lists them all)")
    parser.add_argument("--skip", default="",
                        help="steps to leave out, numbered as in the header: 1c,12,19")
    args = parser.parse_args()
    logs = tempfile.mkdtemp(prefix="azdrive-e2e-")
    ok = False
    try:
        ok = run(args, logs)
    except Failure as e:
        log("FAIL: %s" % e)
    finally:
        if ok and not args.keep_logs and not args.out:
            shutil.rmtree(logs, ignore_errors=True)
        else:
            log("kept %s" % logs)
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
