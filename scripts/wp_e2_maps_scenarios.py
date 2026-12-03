#!/usr/bin/env python3
"""Writes AzMaps' scenario files, examples/azul-maps/e2e/*.json, from one description of the steps.

    python3 scripts/wp_e2_maps_scenarios.py [--check]

The files are what QA re-runs unchanged on every platform (scripts/ci/e2e_matrix.py: the desktop host, the Android emulator, the
iOS Simulator): the steps are written once here. ONE FILE PER TEST: the app of a file runs all its tests in one process, so a
test that follows another starts with the state the first left (a search typed, a sheet drawn up); a file of its own is a fresh
start. A `host` test resizes the window to an acceptance size of the brief (the desktop 1280x800, a Pixel 8, an iPhone 16 Pro, a
small phone, a phone on its side), the `device` test is the phone itself (no resize, no display preset); `only_on` says where each
runs. `--check` fails when a file on disk is not what this script writes (the generator is the source, the files are its output).

Every test is one picture set; the pictures are `take_screenshot` steps, numbered in capture order from 1 in each run of the app
(AZ_E2E_SHOT_DIR), and each test's `description` names them in that order.
"""
import json
import math
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "examples", "azul-maps", "e2e")

DESKTOPS = ["linux", "macos", "windows"]
PHONES = ["android", "ios"]


def op(name, **params):
    step = {"op": name}
    step.update(params)
    return step


def frames(n=2):
    return [op("wait_frame") for _ in range(n)]


def settle():
    return frames(2) + [op("wait_settled")]


def shot():
    return settle() + [op("take_screenshot")]


def click(selector):
    return [op("click", selector=selector)] + frames(2)


def type_search(text):
    """Focus the search field and type: the app searches once the typing has rested (the engine clock moves, then the geocoder worker
    answers in real time, then the window is rebuilt for the answer)."""
    return (
        click("#__azmaps_search")
        + [op("text_input", text=text), op("wait", ms=600, real=True), op("tick_ms", ms=300), op("wait", ms=900, real=True)]
        + frames(3)
        + [op("tick_ms", ms=200)]
        + frames(2)
    )


def results_in():
    """The search rested, the geocoder worker answered, the window was rebuilt for the answer (a chip is a search too)."""
    return [op("wait", ms=600, real=True), op("tick_ms", ms=300), op("wait", ms=900, real=True)] + frames(3) + [op("tick_ms", ms=200)] + frames(2)


def map_redrawn():
    """The map's tiles are drawn again in the other style a moment after the window is (the map's own render, not the window's)."""
    return [op("wait", ms=1500, real=True)] + frames(3)


def tiles():
    """The world's tiles ship in the binary; a network brings the finer ones: a real wait, short."""
    return [op("wait", ms=3000, real=True)] + frames(3)


def settings_page(window_width=None):
    """The gear opens azul-appkit's settings page in the window itself (a full-window view with an OK and a Cancel): a picture of it, then
    Cancel, which closes it on every device (a phone has no Escape). `window_width`, in a narrow window (a phone's): the dialog stacks (the
    options pane runs across the window, 200 px of a 360 px one when it stood beside the list) and the GPS source chooser, four choices in
    a row, is not offered (a phone has its own GPS)."""
    s = click("#__azmaps_settings") + [op("assert_exists", selector="#appkit-settings")]
    if window_width is not None:
        s += [op("assert_layout", selector="#appkit-settings-pane", property="width", expected=window_width - 20.0, tolerance=6.0),
              op("assert_not_exists", selector="#__azmaps_gps-source")]
    return (s + shot() + click("#appkit-settings-cancel")
            + [op("assert_not_exists", selector="#appkit-settings"), op("assert_exists", selector="#__azmaps_map")])


def window(name, width, height, preset):
    return [op("set_display_preset", preset=preset), op("resize", width=float(width), height=float(height))] + frames(3) + [op("wait_settled")]


def expire_notice():
    """The notice shows for 30 ticks of the app's 100 ms timer (3 s); the runner runs a timer once per `tick_ms`, so 32 steps of 100 ms."""
    return [op("tick_ms", ms=100) for _ in range(32)] + frames(2)


def press(key):
    """A key down and up on the window: with nothing focused the window's own key handler hears it (the system's Back arrives as an Escape)."""
    return [op("key_down", key=key), op("key_up", key=key)] + frames(2)


def grip_keys(*keys):
    """The keys on the focused grip of the sheet: the same detents a drag settles on, on any device."""
    out = [op("focus_node", selector=".__azul-native-bottom-sheet-grip")] + frames(1)
    for key in keys:
        out += [op("key_down", key=key), op("key_up", key=key)] + frames(2)
    return out


# ---- the desktop ----

def desktop_steps():
    s = [op("set_mode", mode="light")] + tiles()
    s += [op("assert_exists", selector="#__azmaps_map"), op("assert_exists", selector="#__azmaps_panel"),
          op("assert_exists", selector="#__azmaps_search"), op("assert_exists", selector="#__azmaps_chip-0"),
          op("assert_exists", selector="#__azmaps_zoom-in"), op("assert_exists", selector="#__azmaps_zoom-out"),
          op("assert_exists", selector="#__azmaps_locate"), op("assert_exists", selector="#__azmaps_layers"),
          op("assert_not_exists", selector="#__azmaps_sheet")]
    s += shot()                                                   # 1 first look: the panel, the chips, the keys
    s += type_search("Stuttgart") + [op("assert_exists", selector="#__azmaps_results")] + shot()          # 2 results
    s += click("#__azmaps_suggestion-0") + [op("assert_exists", selector="#__azmaps_place")] + tiles() + shot()  # 3 the place (the map flew there: its tiles)
    # 3b Share: the system's share sheet takes the link where the platform has one, and a scripted run records the share (no sheet is drawn);
    # a desktop with no sheet copies the link and says so (ui::on_place_share)
    s += click("#__azmaps_place-share") + [op("assert_shared", title="Stuttgart", text="openstreetmap.org/?mlat=48.7")] + shot()
    s += click("#__azmaps_place-route") + [op("assert_exists", selector="#__azmaps_travel")] + shot()  # 4 the way
    s += click("#__azmaps_back") + click("#__azmaps_back") + [op("assert_exists", selector="#__azmaps_chips")]
    s += click("#__azmaps_chip-0") + results_in() + [op("assert_exists", selector="#__azmaps_results")] + shot()   # 5 a chip's search
    s += [op("set_mode", mode="dark")] + map_redrawn() + shot()   # 6 dark
    # the map is drawn in the light style again (its tiles are fetched in it, a gray ground until they are in): wait, then fold the panel
    s += [op("set_mode", mode="light")] + tiles() + click("#__azmaps_panel-toggle") + [op("assert_exists", selector="#__azmaps_panel-show")] + shot()  # 7 folded
    s += click("#__azmaps_panel-show") + [op("assert_exists", selector="#__azmaps_panel")]
    s += settings_page()                                          # 8 the settings page
    return s


def desktop_file():
    desc = ("AzMaps on a desktop, 1280 x 800: the map fills the window, the panel at the left (search, chips, then the results, the place, "
            "the way), the zoom, locate and map-style keys at the right. Pictures, in order: 1 first look, 2 the results of 'Stuttgart', 3 the "
            "place, 3b Share (a scripted run records the share: no sheet is drawn), 4 the way (Route), 5 a chip's search, 6 dark, 7 the panel folded away to its search key, "
            "8 the settings page (the gear). (The map styles' popover is a window of its own: the host's picture is of the main window, so no step opens it.)")
    return [{
        "name": "azul_maps_desktop_panel_search_place_way",
        "description": desc,
        "only_on": DESKTOPS,
        "steps": window("desktop", 1280, 800, "off") + desktop_steps(),
    }]


# ---- the phone ----

def sheet_at(height, root_top, root_height, tolerance=1.5):
    """The sheet's own box when it is `height` tall in a root `root_height` tall that starts `root_top` under the window's top: it
    lies on the root's lower edge, so its top edge is `root_height - height` under the root's top."""
    return [op("assert_layout", selector="#__azmaps_sheet", property="y", expected=root_top + root_height - height, tolerance=tolerance),
            op("assert_layout", selector="#__azmaps_sheet", property="height", expected=height, tolerance=tolerance)]


def phone_steps(root_top=None, root_height=None, width=None):
    """The walk of a phone upright. `root_top` / `root_height`: where the window's root starts and how tall it is when a display
    preset stands for the bars (a host test), None on a device (its own bars): with them the boxes of the bar and the sheet are
    asserted, which is what keeps a full sheet from reaching over the search bar."""
    boxes = root_top is not None
    s = [op("set_mode", mode="light")] + tiles()
    s += [op("assert_exists", selector="#__azmaps_map"), op("assert_exists", selector="#__azmaps_sheet"),
          op("assert_exists", selector="#__azmaps_search-bar"), op("assert_exists", selector="#__azmaps_chips"),
          op("assert_exists", selector="#__azmaps_layers"), op("assert_exists", selector="#__azmaps_locate"),
          op("assert_not_exists", selector="#__azmaps_panel")]
    if boxes:
        # the bar starts 8 px under the root's top on a device and under the window controls (44 px) on a host window: both pass
        s += [op("assert_layout", selector="#__azmaps_search-bar", property="y", expected=root_top + 26.0, tolerance=20.0)]
        s += sheet_at(168.0, root_top, root_height)
    s += shot()                                                   # 1 first look: the bar, the chips, the sheet at its peek
    s += type_search("Stuttgart") + [op("assert_exists", selector="#__azmaps_results")] + shot()      # 2 results
    s += click("#__azmaps_suggestion-0") + [op("assert_exists", selector="#__azmaps_place")] + tiles() + shot()  # 3 the place at its peek
    s += grip_keys("Up") + shot()                                 # 4 half
    if boxes:
        s += sheet_at(root_height / 2.0, root_top, root_height)
    s += grip_keys("Up") + shot()                                 # 5 full
    if boxes:
        # the full sheet leaves the search bar in sight: the top (8 px on a device, 44 under a host window's controls), the bar's 56
        # and 8 px twice (ui::Frame::top_room) under the root's top: 80 or 116 px
        s += sheet_at(root_height - 98.0, root_top, root_height, tolerance=20.0)
    s += grip_keys("Down", "Down") + [op("assert_exists", selector="#__azmaps_place-route")]
    s += click("#__azmaps_place-route") + [op("assert_exists", selector="#__azmaps_travel")] + shot()  # 6 the way
    s += click("#__azmaps_back") + click("#__azmaps_back") + click("#__azmaps_chip-0") + results_in()
    s += [op("assert_exists", selector="#__azmaps_results")] + shot()                                # 7 a chip's search
    s += [op("set_mode", mode="dark")] + map_redrawn() + shot()                                      # 8 dark
    s += [op("set_mode", mode="light")]
    s += settings_page(width)                                                                        # 9 the settings page
    return s


def back_steps(root_top=None, root_height=None):
    """Back (an Escape; the system's Back on a phone arrives as one) steps out one thing at a time: in the search field the results close,
    the field lets go; then the way to its place, the place to the search, the search's text, and (a phone) the sheet drawn up; each step
    claims the key."""
    s = [op("set_mode", mode="light")] + tiles()
    # in the search field: the list of results closes first, then the field lets go of the focus, then the search's text goes
    s += type_search("Stuttgart") + [op("assert_exists", selector="#__azmaps_results")]
    s += press("Escape") + [op("assert_not_exists", selector="#__azmaps_results"), op("assert_exists", selector="#__azmaps_search-clear")]
    s += press("Escape") + [op("assert_exists", selector="#__azmaps_search-clear")]       # the field lets go of the focus, the text stays
    s += press("Escape") + [op("assert_not_exists", selector="#__azmaps_search-clear")]    # the next one takes the text
    s += type_search("Stuttgart") + click("#__azmaps_suggestion-0") + [op("assert_exists", selector="#__azmaps_place")]
    s += click("#__azmaps_place-route") + [op("assert_exists", selector="#__azmaps_travel")]
    s += press("Escape") + [op("assert_exists", selector="#__azmaps_place"), op("assert_not_exists", selector="#__azmaps_travel")]
    s += press("Escape") + [op("assert_exists", selector="#__azmaps_chips"), op("assert_not_exists", selector="#__azmaps_place"),
                            op("assert_exists", selector="#__azmaps_search-clear")]
    s += press("Escape") + [op("assert_not_exists", selector="#__azmaps_search-clear")]
    if root_top is not None:
        # Route drew the sheet up to half; with nothing else left Back brings it down to its peek
        s += sheet_at(root_height / 2.0, root_top, root_height)
        s += press("Escape") + sheet_at(168.0, root_top, root_height)
    return s


PICTURES = "1 first look, 2 the results of 'Stuttgart', 3 the place at the sheet's peek, 4 half, 5 full, 6 the way, 7 a chip's search, 8 dark, 9 the settings page (the gear)"

# tag, width, height, display preset, (status bar, navigation bar) the preset stands for
UPRIGHT = [
    ("pixel8", 411, 914, "pixel8", 48.0, 24.0),
    ("iphone", 402, 874, "iphone_island", 59.0, 34.0),
    ("small", 360, 640, "off", 0.0, 0.0),
]


def phone_files():
    out = {}
    for tag, w, h, preset, top, bottom in UPRIGHT:
        out[f"maps_phone_{tag}.json"] = [{
            "name": f"azul_maps_phone_{tag}_search_place_way_host",
            "description": f"AzMaps in a {w} x {h} window ({preset}), as a phone shows it: the search bar and the chips on top of the map, "
                           f"the sheet from the bottom (peek, half, full). Pictures, in order: {PICTURES}.",
            "only_on": DESKTOPS,
            "steps": window(tag, w, h, preset) + phone_steps(root_top=top, root_height=h - top - bottom, width=float(w)),
        }]
    out["maps_back_phone.json"] = [{
        "name": "azul_maps_back_steps_out_one_view_at_a_time_phone_host",
        "description": "Back (an Escape; the system's Back arrives as one) in a Pixel 8 sized window: the way goes to its place, the place to the "
                       "search, the search's text goes, the sheet drawn up comes down (no pictures).",
        "only_on": DESKTOPS,
        "steps": window("pixel8", 411, 914, "pixel8") + back_steps(root_top=48.0, root_height=914.0 - 48.0 - 24.0),
    }]
    out["maps_phone_landscape.json"] = [{
        "name": "azul_maps_phone_landscape_search_place_way_host",
        "description": "AzMaps in a 914 x 411 window (pixel8, turned on its side): wide, so the panel at the left, as on a desktop. Pictures, "
                       "in order: 1 first look, 2 the results of 'Stuttgart', 3 the place, 3b Share, 4 the way, 5 a chip's search, 6 dark, 7 the "
                       "panel folded away, 8 the settings page.",
        "only_on": DESKTOPS,
        "steps": window("landscape", 914, 411, "pixel8") + desktop_steps(),
    }]
    # The ghosts of the Android audit (the buttons of the title drawn twice on the device, once at the place the first layout gave
    # them): the engine's own soundness check - every pixel that differs from a full repaint lies inside the frame's damage.
    out["maps_phone_insets.json"] = [{
        "name": "azul_maps_phone_insets_arriving_leave_no_stale_pixels_host",
        "description": "The system's insets arrive after the first frame (a display preset stands for them): the layout MOVES with them (the "
                       "sheet's box lies on the lower edge of the root before and after, 24 px higher once the navigation bar is there, and the "
                       "search bar stands 48 px lower under the status bar: a pass by absence, no layout between the snapshot and the "
                       "assert, fails the second boxes), and everything that moved is repainted where it was and where it is, nothing is left "
                       "of the first layout (no pictures).",
        "only_on": DESKTOPS,
        "steps": [op("resize", width=411.0, height=914.0), op("set_display_preset", preset="off")] + settle()
                 # before: the root is the window; the bar stands under the window's controls (44) or 8 px under the top
                 + sheet_at(168.0, 0.0, 914.0)
                 + [op("assert_layout", selector="#__azmaps_search-bar", property="y", expected=26.0, tolerance=19.0)]
                 + [op("snapshot_frame", **{"as": "first_layout"}), op("set_display_preset", preset="pixel8")] + settle()
                 # after: the root starts under the status bar (48) and ends over the navigation bar (24)
                 + sheet_at(168.0, 48.0, 914.0 - 48.0 - 24.0)
                 + [op("assert_layout", selector="#__azmaps_search-bar", property="y", expected=74.0, tolerance=19.0)]
                 + [op("assert_damage_covers_changes", vs="first_layout")],
    }]
    out["maps_phone_device.json"] = [{
        "name": "azul_maps_phone_search_place_way_device",
        "description": "AzMaps on the phone itself (the window is the phone's, upright: no resize, no display preset). Pictures, in order: "
                       + PICTURES + ". The field keeps the focus while the results are picked, so the system's keyboard is up in pictures 2 to 5: "
                       "the sheet stands on it (the layout lifts it by the keyboard's inset) and the engine's frame does not contain the system's "
                       "keyboard, so the map shows in its place; the screen of the device shows the keyboard there.",
        "only_on": PHONES,
        "steps": phone_steps(),
    }]
    return out


# ---- the credit line ----

def credits_steps(phone):
    """The credit line at the map's lower edge takes two lines at most (a phone's window wraps the long credit: two lines of 10 px, not four);
    a tap on it opens the settings page at the Credits category, where every source stands in full; Cancel closes it."""
    s = [op("set_mode", mode="light")] + tiles()
    s += [op("assert_exists", selector="#__azmaps_map-credits")]
    if phone:
        s += [op("assert_layout", selector="#__azmaps_map-credits", property="height", expected=26.0, tolerance=10.0)]
    s += click("#__azmaps_map-credits") + [op("assert_exists", selector="#appkit-settings")] + shot()   # 1 the Credits page
    s += click("#appkit-settings-cancel") + [op("assert_not_exists", selector="#appkit-settings"), op("assert_exists", selector="#__azmaps_map")]
    return s


# ---- a dropped pin ----

def pin_steps():
    """A tap on the map drops a pin and opens its card (Route, Save, Share, delete); delete takes the pin and its card away."""
    s = [op("set_mode", mode="light")] + tiles()
    s += click("#__azmaps_map") + [op("assert_exists", selector="#__azmaps_place"), op("assert_exists", selector="#__azmaps_place-remove"),
                                    op("assert_exists", selector="#__azmaps_place-route"), op("assert_exists", selector="#__azmaps_place-share")]
    s += shot()                                                                                      # 1 the dropped pin's card
    s += click("#__azmaps_place-save") + [op("assert_exists", selector="#__azmaps_place")]
    s += click("#__azmaps_place-remove") + [op("assert_not_exists", selector="#__azmaps_place"), op("assert_exists", selector="#__azmaps_chips")]
    s += shot()                                                                                      # 2 the pin is gone: the search again
    return s


# ---- the map styles' key ----

def layers_steps():
    """The layers key opens the map styles' popover; a phone has ONE surface, so the engine shows it inside the window, over the map (QA's real
    touch on the key of the Android emulator opened nothing: picture and window unchanged). The popup count is the engine's own record: the
    menu's nodes are in the window's DOM open or not (a closed popup is a node nobody lays out), so open is `popup_count` 1 and a menu that
    has a box; a style row picks a style and closes the popover."""
    s = [op("set_mode", mode="light")] + tiles()
    s += [op("assert_exists", selector="#__azmaps_layers"), op("list_popups"), op("assert_response", contains='"popup_count":0')]
    s += click("#__azmaps_layers") + [op("list_popups"), op("assert_response", contains='"popup_count":1'),
                                       op("assert_layout", selector="#__azmaps_layers-menu", property="width", expected=180.0, tolerance=12.0),
                                       op("assert_exists", selector="#__azmaps_style-2")]
    s += shot()                                                                                      # 1 the styles' popover over the map
    s += click("#__azmaps_style-2") + [op("list_popups"), op("assert_response", contains='"popup_count":0')]
    s += map_redrawn() + shot()                                                                      # 2 the map in the colourful style
    return s


# ---- what the system asks AzMaps to open ----

def open_wait():
    """The system's request is delivered by the loop's own pass, not by the op: a few frames (AzWriter's open-with scenario waits six), then the
    window is settled."""
    return frames(6) + [op("wait_settled")]


def open_steps():
    """The e2e op `simulate_open` queues a request as a phone's shell reports it and the app's ONE open handler runs (WP-F's API): a `geo:` link
    with a position opens that place's card, a `geo:0,0?q=` link asks for a name (the search runs), a text with coordinates is a place too, and a
    link that is no place is refused with a notice, never dropped."""
    s = [op("set_mode", mode="light")] + tiles()
    s += [op("simulate_open", action="view", urls=["geo:48.7784,9.18?z=15"])] + open_wait()
    s += [op("assert_exists", selector="#__azmaps_place")] + shot()                                  # 1 the place a geo link names
    s += click("#__azmaps_back") + [op("assert_exists", selector="#__azmaps_chips")]
    s += [op("simulate_open", action="view", urls=["geo:0,0?q=Stuttgart"])] + open_wait() + results_in()
    s += [op("assert_exists", selector="#__azmaps_results")] + shot()                                # 2 a geo link that asks for a name: searched
    s += click("#__azmaps_search-clear") + [op("assert_not_exists", selector="#__azmaps_results")]
    s += [op("simulate_open", action="send", texts=["48.1372, 11.5756"])] + open_wait()
    s += [op("assert_exists", selector="#__azmaps_place")]                                           # a text with coordinates: a place
    s += click("#__azmaps_back") + [op("assert_exists", selector="#__azmaps_chips")]
    s += [op("simulate_open", action="view", urls=["https://example.org/"])] + open_wait()
    s += [op("assert_not_exists", selector="#__azmaps_place"), op("assert_exists", selector="#__azmaps_link-copied")]   # refused, with a notice
    return s


# ---- the system's text size ----

def grown(base, scale):
    """ui::Frame::grown: `base` px as it stands for lines of text under the text size `scale` (growth only, capped at 2.0, 0.6 of the
    text's growth), rounded half up as the app's f32::round does for these positive numbers."""
    scale = min(max(scale, 1.0), 2.0)
    return math.floor(base * (1.0 + 0.6 * (scale - 1.0)) + 0.5)


def text_size_steps(scale, phone, root_top=None, root_height=None, width=None):
    """The walk under the system text size `scale` (the e2e op `set_system_accessibility`: the layout reads it, the text grows with it, boxes in
    px do not): the first look, the results, the place, the way, the settings page. On a phone with its bars known (a host window) the bar's
    box and the sheet's peek are asserted: they are what the layout reserved for the text size (ui::Frame::bar_height / peek_height), so a
    full sheet leaves the bar in sight and the place's keys fit the peek. The size is put back at the end."""
    boxes = phone and root_top is not None
    s = [op("set_mode", mode="light")] + [op("set_system_accessibility", text_scale=scale)] + frames(3) + [op("wait_settled")] + tiles()
    s += [op("assert_exists", selector="#__azmaps_map"), op("assert_exists", selector="#__azmaps_search"),
          op("assert_exists", selector="#__azmaps_zoom-in")]
    if boxes:
        s += [op("assert_layout", selector="#__azmaps_search-bar", property="height", expected=float(grown(56.0, scale)), tolerance=2.0)]
        # the credit line follows the text size only to 1.3 times and takes two lines at most: about 30 px, not four or five lines of it
        s += [op("assert_layout", selector="#__azmaps_map-credits", property="height", expected=30.0, tolerance=10.0)]
    s += shot()                                                                                      # 1 first look
    s += type_search("Stuttgart") + [op("assert_exists", selector="#__azmaps_results")] + shot()     # 2 the results
    s += click("#__azmaps_suggestion-0") + [op("assert_exists", selector="#__azmaps_place")] + tiles() + shot()   # 3 the place
    if boxes:
        s += sheet_at(float(grown(168.0, scale)), root_top, root_height)
    s += click("#__azmaps_place-route") + [op("assert_exists", selector="#__azmaps_travel")] + shot()  # 4 the way
    # a phone's search bar (and its gear) goes while the sheet holds the way: back to the search first
    s += click("#__azmaps_back") + click("#__azmaps_back") + [op("assert_exists", selector="#__azmaps_search")]
    s += settings_page(width if boxes else None)                                                     # 5 the settings page
    s += [op("set_system_accessibility", reset=True)] + frames(2)
    return s


TEXT_PICTURES = "1 first look, 2 the results of 'Stuttgart', 3 the place, 4 the way, 5 the settings page"
TEXT_SCALES = [(1.3, "1_3"), (2.0, "2_0")]


def text_files():
    out = {}
    for scale, tag in TEXT_SCALES:
        out[f"maps_text_desktop_{tag}.json"] = [{
            "name": f"azul_maps_text_size_{tag}_desktop_panel",
            "description": f"AzMaps on a desktop, 1280 x 800, with the system's text size at {scale}: the panel's text, the chips and the keys grow with "
                           f"it. Pictures, in order: {TEXT_PICTURES}.",
            "only_on": DESKTOPS,
            "steps": window("desktop", 1280, 800, "off") + text_size_steps(scale, phone=False),
        }]
        out[f"maps_text_pixel8_{tag}.json"] = [{
            "name": f"azul_maps_text_size_{tag}_phone_pixel8_host",
            "description": f"AzMaps in a Pixel 8 sized window (411 x 914) with the system's text size at {scale}: the search bar, the chips and the sheet's "
                           f"peek follow the text (the bar's and the peek's boxes are asserted). Pictures, in order: {TEXT_PICTURES}.",
            "only_on": DESKTOPS,
            "steps": window("pixel8", 411, 914, "pixel8") + text_size_steps(scale, phone=True, root_top=48.0, root_height=914.0 - 48.0 - 24.0, width=411.0),
        }]
        out[f"maps_text_device_{tag}.json"] = [{
            "name": f"azul_maps_text_size_{tag}_phone_device",
            "description": f"AzMaps on the phone itself with the text size overridden to {scale} (the platform's own size is what the harness sets, "
                           f"this file overlays the same through the engine). Pictures, in order: {TEXT_PICTURES}.",
            "only_on": PHONES,
            "steps": text_size_steps(scale, phone=True),
        }]
    return out


def files():
    """File name -> the tests it holds."""
    out = {"maps_desktop.json": desktop_file()}
    out["maps_tablet.json"] = [{
        "name": "azul_maps_tablet_panel_search_place_way_host",
        "description": "AzMaps in an 834 x 1194 window (a tablet upright): wide, so the panel at the left as on a desktop. Pictures, in order: "
                       "1 first look, 2 the results of 'Stuttgart', 3 the place, 3b Share, 4 the way, 5 a chip's search, 6 dark, 7 the panel folded "
                       "away, 8 the settings page.",
        "only_on": DESKTOPS,
        "steps": window("tablet", 834, 1194, "off") + desktop_steps(),
    }]
    out["maps_credits_desktop.json"] = [{
        "name": "azul_maps_credit_line_opens_the_credits_page_desktop",
        "description": "A click on the credit line at the map's lower edge opens the settings page at the Credits category (every source in full); "
                       "Cancel closes it. Picture: 1 the Credits page.",
        "only_on": DESKTOPS,
        "steps": window("desktop", 1280, 800, "off") + credits_steps(phone=False),
    }]
    out["maps_credits_phone.json"] = [{
        "name": "azul_maps_credit_line_two_lines_and_the_credits_page_phone_host",
        "description": "In a Pixel 8 sized window the credit line takes two lines at most (the long credit is cut with an ellipsis); a tap on it opens "
                       "the settings page at the Credits category (every source in full); Cancel closes it. Picture: 1 the Credits page.",
        "only_on": DESKTOPS,
        "steps": window("pixel8", 411, 914, "pixel8") + credits_steps(phone=True),
    }]
    out["maps_pin_desktop.json"] = [{
        "name": "azul_maps_pin_dropped_saved_and_removed_desktop",
        "description": "A click on the map drops a pin and opens its card in the panel (Route, Save, Share, delete); Save keeps it, delete takes the "
                       "pin and its card away. Pictures, in order: 1 the dropped pin's card, 2 the search again.",
        "only_on": DESKTOPS,
        "steps": window("desktop", 1280, 800, "off") + pin_steps(),
    }]
    out["maps_pin_phone.json"] = [{
        "name": "azul_maps_pin_dropped_saved_and_removed_phone_host",
        "description": "A tap on the map of a Pixel 8 sized window drops a pin and opens its card in the sheet at its peek; Save keeps it, delete takes "
                       "the pin and its card away. Pictures, in order: 1 the dropped pin's card, 2 the search again.",
        "only_on": DESKTOPS,
        "steps": window("pixel8", 411, 914, "pixel8") + pin_steps(),
    }]
    out["maps_layers_phone.json"] = [{
        "name": "azul_maps_layers_key_opens_the_styles_inside_the_window_phone_host",
        "config": {"continue_on_failure": True},
        "description": "In a Pixel 8 sized window (one surface) a tap on the layers key opens the map styles' popover inside the window and a style "
                       "row picks a style and closes it. Pictures, in order: 1 the popover over the map, 2 the map in the colourful style.",
        "only_on": DESKTOPS,
        "steps": window("pixel8", 411, 914, "pixel8") + layers_steps(),
    }]
    out["maps_layers_device.json"] = [{
        "name": "azul_maps_layers_key_opens_the_styles_inside_the_window_phone_device",
        "config": {"continue_on_failure": True},
        "description": "On the phone itself a tap on the layers key opens the map styles' popover inside the window and a style row picks a style "
                       "and closes it. Pictures, in order: 1 the popover over the map, 2 the map in the colourful style. It failed on a device until "
                       "the engine's layout pass noticed a popup that had just opened (QA's run 46970788738: popup_count 1 but every node of the "
                       "menu without a rect); it passes with that fix (run 46978704115, the Pixel 8 image).",
        "only_on": PHONES,
        "steps": layers_steps(),
    }]
    # The e2e op simulate_open queues a request and the loop's own pass runs the app's handler: on a phone's shell, and on the headless window of a
    # desktop host since 5e1c6305e1 (it pumped the open queue not at all before: run 46993007871 saw no handler run).
    open_text = ("The system's open request (the e2e op simulate_open) opens a place from a geo: link, searches the name a geo:0,0?q= link asks "
                 "for, takes coordinates sent as a text for a place and refuses a link that is no place with a notice. Pictures, in order: 1 the "
                 "place a geo link names, 2 the results of the name a link asks for.")
    out["maps_open_phone.json"] = [{
        "name": "azul_maps_open_geo_links_and_texts_phone_host",
        "description": "In a Pixel 8 sized window. " + open_text,
        "only_on": DESKTOPS,
        "steps": window("pixel8", 411, 914, "pixel8") + open_steps(),
    }]
    out["maps_open_device.json"] = [{
        "name": "azul_maps_open_geo_links_and_texts_phone_device",
        "description": "On the phone itself. " + open_text,
        "only_on": PHONES,
        "steps": open_steps(),
    }]
    out.update(text_files())
    out["maps_search_limit.json"] = [{
        "name": "azul_maps_search_takes_at_most_256_characters_desktop",
        "description": "A text longer than the search takes (300 characters, a paste) is refused with a notice, not searched (no pictures).",
        "only_on": DESKTOPS,
        "steps": window("desktop", 1280, 800, "off") + [op("set_mode", mode="light")] + click("#__azmaps_search")
                 + [op("text_input", text="x" * 300)] + frames(3) + [op("assert_exists", selector="#__azmaps_link-copied")],
    }]
    out["maps_back_desktop.json"] = [{
        "name": "azul_maps_back_steps_out_one_view_at_a_time_desktop",
        "description": "Back (an Escape) in a 1280 x 800 window: the way goes to its place, the place to the search, the search's text goes "
                       "(no pictures).",
        "only_on": DESKTOPS,
        "steps": window("desktop", 1280, 800, "off") + back_steps(),
    }]
    out.update(phone_files())
    return out


def main():
    check = "--check" in sys.argv
    bad = 0
    os.makedirs(OUT, exist_ok=True)
    made = files()
    for name, tests in made.items():
        text = json.dumps(tests, indent=2, ensure_ascii=False) + "\n"
        path = os.path.join(OUT, name)
        if check:
            have = open(path, encoding="utf-8").read() if os.path.exists(path) else None
            if have != text:
                print("%s differs from what the generator writes" % path)
                bad = 1
        else:
            with open(path, "w", encoding="utf-8") as f:
                f.write(text)
            print("wrote %s (%d tests)" % (path, len(tests)))
    # a file of the folder the generator does not write is a file nobody keeps up
    for name in sorted(os.listdir(OUT)):
        if name.endswith(".json") and name not in made:
            print("%s is not written by the generator (list it for the cleanup, or add it here)" % os.path.join(OUT, name))
            bad = 1
    return bad


if __name__ == "__main__":
    sys.exit(main())
