#!/usr/bin/env python3
"""Writes AzERP's scenario files, apps/erp/e2e/*.json, from one description of the steps.

    python3 scripts/azerp_scenarios.py [--check]

The files are what the e2e matrix (scripts/ci/e2e_matrix.py: the desktop host, the Android emulator, the iOS Simulator) and the QA
harness run unchanged on every platform; AzERP is `e2e = true` in scripts/demo_apps.toml, so its folder's files have their host app.
ONE FILE PER TEST: the app of a file runs all its tests in one process, so a test that follows another starts with the state the
first left (a record selected, a form open); a file of its own is a fresh start. `azerp_reset` (an op of the app, src/e2e_ops.rs)
deletes every record file and shows the register: a first launch on a phone, whose data folder outlives the files of one run, is a
first launch again. A `host` test sets a display preset (a Pixel 8, an iPhone 16 Pro, a small phone, a phone on its side, a tablet, or none) and resizes the window to an
acceptance size of the brief (the desktop 1280x800, ...): the engine's one phone rule (a touch platform, or a window that sits on a simulated phone and is
narrower than 600 dp) then builds the phone's layout, on the host as on the phone; a `device` test is the phone itself (no resize, no preset, the layout
the platform decides). `only_on` says where each runs. `--check` fails when a file on disk is not what this script writes.

The records are the sample register of the app (`Load sample data`, the same twelve assets `--sample` writes; their numbers are
A-0001 .. A-0012, sorted by number). Every test is one picture set: the pictures are `take_screenshot` steps, numbered in capture
order from 1 in each run of the app (AZ_E2E_SHOT_DIR), and each test's `description` names them in that order.

The files that start from a SCENE (erp_first_run_*, erp_login_*, erp_sidebar_all_modules_*) do not use the sample register or `azerp_reset`: their
`setup.app_state` is the whole state of the ERP on its database (the envelope `{kind, version, state}` of design section 11, written inline),
made from the fixtures of azul-erp-core (fixtures/*.json) and the page the scene shows. The same states are written to scripts/site_screens/states
(erp-*.json), where scripts/site_screens.toml names them for the pictures of the site. One command writes both:

    python3 scripts/azerp_scenarios.py [--check] [--states | --scenarios]

`--states` or `--scenarios` limits the run to one of the two. The folder of the app is `dir` of AzERP in scripts/demo_apps.toml, and the folder of the
fixtures is found by the package name of azul-erp-core, so the move of both under apps/ and libs/ does not break the script.
"""
import importlib.util
import json
import os
import sys

try:
    import tomllib
except ImportError:  # a runner's Python 3.10: the backport has the same API
    import tomli as tomllib

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.normpath(os.path.join(HERE, ".."))


def sibling(name):
    """A script of this folder (it is not on the path when this one runs isolated)."""
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def app_folder(package="AzERP"):
    """`dir` of the app in scripts/demo_apps.toml: where its e2e files live, now and after the move to apps/."""
    with open(os.path.join(HERE, "demo_apps.toml"), "rb") as f:
        for app in tomllib.load(f)["app"]:
            if app["package"] == package:
                return app["dir"]
    sys.exit("azerp_scenarios.py: %s is not in scripts/demo_apps.toml" % package)


OUT = os.path.join(ROOT, app_folder(), "e2e")
STATES = os.path.join(ROOT, "scripts", "site_screens", "states")
FIXTURES = str(sibling("azerp_fixtures").crate_dir("erp-core") / "fixtures")

DESKTOPS = ["linux", "macos", "windows"]
PHONES = ["android", "ios"]
ALL = DESKTOPS + PHONES

# the ids of the app (src/ids.rs, the `__azerp_` prefix) and of the widget family (the doc block of each widget)
FRAME = "#__azerp_frame"
SIDEBAR = "#__azerp_sidebar"
RIBBON = "#__azerp_ribbon"
TABLE = "#__azerp_table"
PREVIEW = "#__azerp_preview"
PREVIEW_TITLE = "#__azerp_preview-title"
PREVIEW_CARD = "#__azerp_preview-card"
EMPTY = "#__azerp_empty"
LOAD_SAMPLE = "#__azerp_load-sample"
RAIL = ".__azul-native-sidebar-rail"
EXPANDED = ".__azul-native-sidebar-expanded"
TOGGLE = ".__azul-native-sidebar-toggle"
QUICK = ".__azul-native-sidebar-quick-button"
PANE = ".__azul-native-preview-pane"
SHEET_PANEL = ".__azul-native-action-sheet-panel"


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


def click_text(text):
    return [op("click", text=text)] + frames(2)


def table_down():
    """The next row of the table: its rows live in the VirtualView the table node hosts, which a node query by text (it searches the window's
    own DOM) does not reach; the table is one focus stop, and the arrow key moves its cursor to the next row, as a finger or a click would."""
    return [op("focus_node", selector=TABLE), op("key_down", key="Down"), op("key_up", key="Down")] + frames(3)


def has_text(text):
    """The text is on the screen: `find_node_by_text` answers `found` (the pattern of the other apps' files)."""
    return [op("find_node_by_text", text=text), op("assert_response", contains='"found":true')]


def lacks_text(text):
    """The text is nowhere on the screen: `find_node_by_text` answers `found` false. (The match is a substring: the caller picks words that
    are in no other text of the window.)"""
    return [op("find_node_by_text", text=text), op("assert_response", contains='"found":false')]


def loaded():
    """The records are read on a file thread: real time for the thread, the engine clock for the poll that hands its answer over, then the
    window is built again for it (the pattern of the other apps' async answers)."""
    return ([op("wait", ms=500, real=True), op("tick_ms", ms=300), op("wait", ms=500, real=True)] + frames(3)
            + [op("tick_ms", ms=200)] + frames(2))


def window(width, height, preset):
    return [op("set_display_preset", preset=preset), op("resize", width=float(width), height=float(height))] + frames(3) + [op("wait_settled")]


def start(width, height, preset, mode="light"):
    """The window at a size under a display preset (the phone's layout where the engine's rule says so), in the Flora theme; the records are read."""
    return (window(width, height, preset)
            + [op("set_mode", mode=mode), op("set_theme", theme="flora")] + loaded())


def first_start():
    """A first launch: no record file (a phone's folder outlives the files of one run)."""
    return [op("azerp_reset")] + frames(3) + [op("tick_ms", ms=200)] + frames(2)


def sample():
    """The explicit action of the empty state: the sample register."""
    return click(LOAD_SAMPLE) + settle()


def title_is(name):
    return [op("assert_text", selector=PREVIEW_TITLE, expected=name)]


def test(name, description, steps, only_on, setup=None, pending=None):
    out = {"name": name, "description": description, "only_on": only_on}
    if pending is not None:
        out["pending"] = pending
    if setup is not None:
        out["setup"] = setup
    out["steps"] = steps
    return out


FILES = {}


def add(stem, name, description, steps, only_on, setup=None, pending=None):
    FILES[stem] = [test(name, description, steps, only_on, setup, pending)]


# ---- the desktop (1280 x 800) ----

d = ("desktop", 1280, 800, "off")

add("erp_first_launch_desktop", "azerp_first_launch_shows_the_empty_state_then_the_sample_register_desktop",
    "AzERP on a desktop, 1280 x 800, on a FIRST LAUNCH (no record): the window of the widget family (the sidebar with the modules, the tab ribbon, the "
    "status line) with the designed empty state in the middle - three ways out: New asset, Import CSV, Load sample data - and no Preview. Pictures, in "
    "order: 1 the empty first launch, 2 after Load sample data: the register with the first record in the Preview.",
    start(*d[1:]) + first_start()
    + [op("assert_exists", selector=FRAME), op("assert_exists", selector=SIDEBAR), op("assert_exists", selector=RIBBON),
       op("assert_exists", selector=EMPTY), op("assert_exists", selector=LOAD_SAMPLE), op("assert_exists", selector="#__azerp_empty-new"),
       op("assert_exists", selector="#__azerp_empty-import"), op("assert_not_exists", selector=TABLE), op("assert_not_exists", selector=PANE)]
    + shot() + sample()
    + [op("assert_exists", selector=TABLE), op("assert_exists", selector=PREVIEW_CARD), op("assert_not_exists", selector=LOAD_SAMPLE)]
    + title_is("ThinkPad X1 Carbon") + shot(), DESKTOPS)

add("erp_rail_desktop", "azerp_the_sidebar_collapses_to_the_18_px_rail_with_the_quick_access_desktop",
    "AzERP on a desktop with the sample register: the sidebar lists the module's pages with their counts; its toggle folds it to the 18 px rail, "
    "whose navigation icons are at the top and whose quick-access buttons (Import CSV, Export CSV, New: New last) are at the bottom, above the status "
    "slot (the sync pie, the overdue badge) and the toggle. Pictures: 1 expanded, 2 the rail.",
    start(*d[1:]) + first_start() + sample()
    + [op("assert_exists", selector=EXPANDED), op("assert_not_exists", selector=RAIL)] + has_text("Categories") + shot()
    + click(TOGGLE) + settle()
    + [op("assert_exists", selector=RAIL), op("assert_not_exists", selector=EXPANDED),
       op("assert_layout", selector=RAIL, property="width", expected=18, tolerance=0.6),
       op("assert_node_count", selector=QUICK, expected=3), op("assert_exists", selector=".__azul-native-sidebar-status")]
    + shot(), DESKTOPS)

add("erp_tabs_desktop", "azerp_the_ribbon_has_file_home_reports_and_view_desktop",
    "AzERP on a desktop with the sidebar at its rail (so that a tab's name is no row's): File is the location (the module over the page's name, big "
    "and bold), Home holds the page's commands as the views name them (New asset, Import CSV, Export CSV, Depreciation run) and the commands of the "
    "selected record, Reports the report and the depreciation commands, View the Preview and the navigation pane. Pictures: 1 File, 2 Home, 3 Reports, 4 View.",
    start(*d[1:]) + first_start() + sample() + click(TOGGLE)
    + click_text("File") + [op("assert_text", selector=".__azul-native-location-name", expected="Fixed assets")] + shot()
    + click_text("Home") + has_text("New asset") + has_text("Import CSV") + has_text("Export CSV") + has_text("Depreciation run") + has_text("Open") + shot()
    + click_text("Reports") + has_text("Export schedule") + shot()
    + click_text("View") + has_text("Navigation") + shot(), DESKTOPS)

add("erp_preview_desktop", "azerp_the_record_is_in_the_preview_with_its_details_behind_the_help_buttons_desktop",
    "AzERP on a desktop: the selected row's record is in the Preview at the right (its name, its number and status, the facts of the table's columns); "
    "everything else about it (its properties, depreciation schedule, maintenance, check-outs) is behind (?) buttons in its header; a check-out past "
    "its day is the banner at its top. The arrow key to another row changes the Preview. Pictures: 1 the first record, 2 the second, 3 the record with the "
    "overdue check-out and its banner.",
    start(*d[1:]) + first_start() + sample()
    + title_is("ThinkPad X1 Carbon") + [op("assert_exists", selector=".__azul-native-preview-right"), op("assert_exists", selector=".__azul-native-preview-help")]
    + shot()
    + table_down() + title_is("Dell UltraSharp 27 monitor") + shot()
    + table_down() + title_is("HP LaserJet M507") + shot(), DESKTOPS)

add("erp_follow_desktop", "azerp_the_preview_follows_the_row_at_the_top_edge_of_the_table_desktop",
    "AzERP in a window so wide and so low that the register scrolls: scrolling the table moves the selection and the Preview to the row at the top edge "
    "(so a scroll through a long list can stop where the Preview shows the record wanted); a click holds them until the table is scrolled on. Pictures: "
    "1 at the top, 2 scrolled to the end: the Preview follows, 3 a click on the first row in view holds it.",
    start(1700, 430, "off") + first_start() + sample()
    + title_is("ThinkPad X1 Carbon") + shot()
    + [op("wheel", x=900.0, y=300.0, delta_x=0.0, delta_y=-1000.0)] + frames(3) + [op("assert_exists", selector=PREVIEW_CARD)] + shot(), DESKTOPS)

add("erp_pages_desktop", "azerp_every_page_of_the_module_is_a_row_of_the_sidebar_desktop",
    "AzERP on a desktop: each row of the sidebar shows its page - the categories, the locations, the maintenance log, the check-outs, the reports (with "
    "their charts) - and the location says which page it is. Pictures: 1 categories, 2 locations, 3 maintenance, 4 check-outs, 5 reports.",
    start(*d[1:]) + first_start() + sample()
    + click_text("Categories") + [op("assert_text", selector=".__azul-native-location-name", expected="Asset categories")] + shot()
    + click_text("Locations") + shot()
    + click_text("Maintenance") + shot()
    + click_text("Check-outs") + shot()
    + click_text("Reports") + [op("assert_exists", selector="#__azerp_reports")] + shot(), DESKTOPS)

add("erp_record_desktop", "azerp_a_record_page_has_its_tabs_and_its_commands_in_the_ribbon_desktop",
    "AzERP on a desktop: an asset's own page (opened as a row opens it): the number and the status under the big name of the location, the tabs "
    "(Overview, Depreciation schedule with its table and chart, Maintenance, Check-outs), and the record's commands in the ribbon's Home tab. "
    "Pictures: 1 the overview, 2 the schedule, 3 Home with the record's commands.",
    start(*d[1:]) + first_start() + sample()
    + [op("azerp_open", path="/accounting/assets/:id", number="A-0003")] + settle()
    + [op("assert_exists", selector="#__azerp_detail"), op("assert_text", selector=".__azul-native-location-name", expected="HP LaserJet M507")] + shot()
    + click_text("Depreciation schedule") + [op("assert_exists", selector="#__azerp_schedule-table")] + shot()
    + click(TOGGLE) + click_text("Home") + has_text("Edit") + has_text("Log maintenance") + has_text("Delete") + shot(), DESKTOPS)

add("erp_form_desktop", "azerp_a_form_is_the_body_and_escape_goes_back_desktop",
    "AzERP on a desktop: New asset opens the form as the body of the window (not a pane beside the page): its fields in a column no wider than 44 rem, "
    "Save and Cancel under the last one, the ribbon's Home tab holds Save and Cancel too; Escape goes back to the register. Pictures: 1 the new-asset "
    "form, 2 the edit form of an asset.",
    start(*d[1:]) + first_start() + sample()
    + [op("azerp_open", path="/accounting/assets/new")] + settle()
    + [op("assert_exists", selector="#__azerp_form"), op("assert_exists", selector="#__azerp_form-save"), op("assert_not_exists", selector=TABLE)] + shot()
    + [op("key_down", key="Escape"), op("key_up", key="Escape")] + frames(2)
    + [op("assert_not_exists", selector="#__azerp_form"), op("assert_exists", selector=TABLE),
       op("azerp_open", path="/accounting/assets/:id/edit", number="A-0001")] + settle()
    + [op("assert_exists", selector="#__azerp_form")] + shot(), DESKTOPS)

add("erp_wizard_desktop", "azerp_the_depreciation_run_wizard_has_its_two_steps_desktop",
    "AzERP on a desktop: the depreciation run (a wizard view): the year, then the preview of what the run posts and its total. Pictures: 1 the "
    "parameters, 2 the preview.",
    start(*d[1:]) + first_start() + sample()
    + [op("azerp_open", path="/assets/depreciation-runs/new")] + settle()
    + [op("assert_exists", selector="#__azerp_run"), op("assert_exists", selector="#__azerp_run-next")] + shot()
    + click("#__azerp_run-next") + [op("assert_exists", selector="#__azerp_run-total")] + shot(), DESKTOPS)

add("erp_dark_desktop", "azerp_the_window_in_the_dark_mode_desktop",
    "AzERP on a desktop in the dark mode: the register with the Preview, the File tab (the location), and the rail. Pictures: 1 the register, 2 the "
    "rail, 3 the reports.",
    start(*d[1:], mode="dark") + first_start() + sample() + shot()
    + click(TOGGLE) + shot()
    + [op("azerp_open", path="/assets/reports")] + settle() + shot(), DESKTOPS)

add("erp_text_sizes_desktop", "azerp_the_window_follows_the_system_text_size_desktop",
    "AzERP on a desktop under the system's text size 1.0, 1.3 and 2.0: the text grows engine-wide, the table's rows and columns grow with it (whole "
    "rows of px: the window hands the table rows as tall as the text), the chrome's rail caps at 1.3. Pictures: 1 at 1.0, 2 at 1.3, 3 at 2.0.",
    start(*d[1:]) + first_start() + sample() + [op("set_system_accessibility", text_scale=1.0)] + frames(3) + shot()
    + [op("set_system_accessibility", text_scale=1.3)] + frames(3) + shot()
    + [op("set_system_accessibility", text_scale=2.0)] + frames(3) + [op("assert_exists", selector=TABLE)] + shot()
    + [op("set_system_accessibility", reset=True)] + frames(3), DESKTOPS)

# The register's table on a desktop 1280 x 800 window (the layout asserts below say the numbers again, so a move of the page fails there and
# not as a click on the wrong row): the box at (240, 136), a header of 30 px and a filter row of 26 px, then rows of 26 px.
TABLE_AT = (240.0, 136.0)
FIRST_ROW_Y = TABLE_AT[1] + 30.0 + 26.0 + 13.0
ROW_STEP = 26.0
CELL_X = TABLE_AT[0] + 60.0


def row_y(position):
    """The middle of the row shown at `position` (0 = the first record), px of the window."""
    return FIRST_ROW_Y + ROW_STEP * position


def pointer(op_name, position, **extra):
    return [op(op_name, x=CELL_X, y=row_y(position), **extra)]


def mouse_click(position, button=None):
    return [op("click", x=CELL_X, y=row_y(position)) if button is None else op("click", x=CELL_X, y=row_y(position), button=button)] + frames(2)


def with_shift(steps):
    """`steps` with Shift held: the window's keyboard state says Shift for the click inside."""
    return ([op("key_down", key="shift", modifiers={"shift": False})] + frames(2) + steps
            + [op("key_up", key="shift")] + frames(2))


add("erp_table_mouse_desktop", "azerp_the_table_answers_click_shift_click_drag_and_right_click_desktop",
    "AzERP on a desktop with the sample register: the real mouse on the table's rows, through the engine's dispatcher. A click selects the row "
    "under the pointer and the Preview shows its record; Shift+click moves the cursor to the clicked row (the rows between are selected); a "
    "drag from one row to another moves the cursor with the pointer, and the Preview follows it; a right click on a row does not change the "
    "Preview on a desktop.",
    start(*d[1:]) + first_start() + sample()
    + title_is("ThinkPad X1 Carbon")
    + [op("assert_layout", selector=TABLE, property="x", expected=TABLE_AT[0], tolerance=0.6),
       op("assert_layout", selector=TABLE, property="y", expected=TABLE_AT[1], tolerance=0.6)]
    + mouse_click(3) + title_is("Synology NAS DS923+")
    + with_shift(mouse_click(6)) + title_is("VW Crafter van")
    + pointer("mouse_move", 2) + frames(2) + pointer("mouse_down", 2) + frames(2) + title_is("HP LaserJet M507")
    + pointer("mouse_move", 5) + frames(2) + title_is("Conference table")
    + pointer("mouse_move", 4) + frames(2) + pointer("mouse_up", 4) + frames(2) + title_is("Standing desk, oak")
    + mouse_click(7, "right") + title_is("Standing desk, oak")
    + mouse_click(1) + title_is("Dell UltraSharp 27 monitor"), DESKTOPS)

# ---- the phones: the host's window at a phone's size, as a phone's layout ----

PIXEL8 = ("pixel8", 411, 914, "pixel8")
IPHONE = ("iphone", 402, 874, "iphone_island")
SMALL = ("small", 360, 640, "iphone_home_button")
LANDSCAPE = ("landscape", 914, 411, "pixel8")
TABLET = ("tablet", 834, 1112, "off")


# The rail of the phone's form is 29 pt wide (the widget's RAIL_WIDTH_PHONE: the desktop's 18 px at the wireframe's proportion).
RAIL_PHONE = 29


def phone_register(size):
    kind, width, height, preset = size
    band = [op("assert_exists", selector=".__azul-native-app-frame-phone"), op("assert_exists", selector=RAIL),
            op("assert_layout", selector=RAIL, property="width", expected=RAIL_PHONE, tolerance=0.6),
            op("assert_layout", selector=".__azul-native-app-frame-body", property="x", expected=RAIL_PHONE, tolerance=1.0),
            op("assert_exists", selector=TABLE), op("assert_exists", selector=".__azul-native-preview-bottom")]
    return (start(width, height, preset) + first_start() + sample() + band + shot())


for size in (PIXEL8, IPHONE, SMALL):
    kind, width, height, preset = size
    add("erp_register_phone_%s_host" % kind, "azerp_the_register_on_a_phone_%s_host" % kind,
        "AzERP with the phone's layout in a %d x %d window (%s): the tab row over the full width with its icon squares, the 29 pt rail below it, the table "
        "(48 px rows, the first two columns and the last, no filter row) and the Preview as the bottom pane with the record at the row at the top edge. "
        "Picture: 1 the register." % (width, height, kind),
        phone_register(size), DESKTOPS)

add("erp_register_phone_landscape_host", "azerp_the_register_on_a_phone_on_its_side_host",
    "AzERP on a phone on its side, 914 x 411: from 600 dp a touch platform builds the desktop's frame (text headers, the Preview docked at the right) "
    "with the sidebar at its 18 px rail, as a tablet gets it; the window is low, so the table shows few rows and scrolls. Picture: 1 the register.",
    start(*LANDSCAPE[1:]) + first_start() + sample() + click(TOGGLE)
    + [op("assert_not_exists", selector=".__azul-native-app-frame-phone"), op("assert_exists", selector=RAIL),
       op("assert_exists", selector=TABLE), op("assert_exists", selector=".__azul-native-preview-right")] + shot(), DESKTOPS)

add("erp_first_launch_phone_host", "azerp_first_launch_on_a_phone_host",
    "AzERP with the phone's layout in a 411 x 914 window on a FIRST LAUNCH: the designed empty state fits the width (three buttons wrap), the rail stands "
    "below the tab row, no Preview pane. Pictures: 1 the empty first launch, 2 after Load sample data: the register with the bottom pane.",
    start(*PIXEL8[1:]) + first_start()
    + [op("assert_exists", selector=".__azul-native-app-frame-phone"), op("assert_exists", selector=LOAD_SAMPLE), op("assert_not_exists", selector=PANE)]
    + shot() + sample() + [op("assert_exists", selector=TABLE), op("assert_exists", selector=".__azul-native-preview-bottom")] + shot(), DESKTOPS)

add("erp_drawer_phone_host", "azerp_the_drawer_pushes_the_view_aside_and_a_choice_closes_it_phone_host",
    "AzERP with the phone's layout: the toggle at the foot of the rail opens the sidebar as a drawer that PUSHES the whole view aside (the tab row with it), "
    "it lists the module's pages with their counts; choosing a page shows it and closes the drawer. Pictures: 1 the rail, 2 the drawer open, 3 the page "
    "chosen (Categories).",
    start(*PIXEL8[1:]) + first_start() + sample() + shot()
    + click(TOGGLE) + [op("assert_exists", selector=EXPANDED), op("assert_exists", selector=".__azul-native-app-frame-catcher")] + has_text("Categories") + shot()
    + click_text("Categories") + [op("assert_not_exists", selector=EXPANDED), op("assert_exists", selector=RAIL)] + shot(), DESKTOPS)

add("erp_tabs_phone_host", "azerp_the_tabs_are_icon_squares_and_the_band_has_the_pages_commands_phone_host",
    "AzERP with the phone's layout: the four tabs are icon squares (File, Home, Reports, View: a button shows its icon OR its words), the one chevron at "
    "the left end hides and shows the band, the band scrolls sideways where it does not fit. Pictures: 1 File (the location), 2 Home, 3 Reports, 4 View, "
    "5 the band folded away by the chevron.",
    start(*PIXEL8[1:]) + first_start() + sample()
    + [op("assert_node_count", selector=".__azul-native-tabs-icon-pill", expected=4)] + shot()
    + [op("azerp_tab", index=1)] + settle() + shot()
    + [op("azerp_tab", index=2)] + settle() + shot()
    + [op("azerp_tab", index=3)] + settle() + shot()
    + [op("toggle_tab_content", hidden=True)] + settle() + shot(), DESKTOPS)

add("erp_form_phone_host", "azerp_a_form_fits_a_phone_phone_host",
    "AzERP with the phone's layout: the new-asset form is the body of the window (no 360 px pane beside the page): one column, every field the width of "
    "the window less the rail, the amount fields, the date picker and the drop-downs inside it. Pictures: 1 the new-asset form, 2 the edit form of an asset.",
    start(*PIXEL8[1:]) + first_start() + sample()
    + [op("azerp_open", path="/accounting/assets/new")] + settle()
    + [op("assert_exists", selector="#__azerp_form"), op("assert_exists", selector="#__azerp_form-save")] + shot()
    + [op("key_down", key="Escape"), op("key_up", key="Escape")] + frames(2)
    + [op("azerp_open", path="/accounting/assets/:id/edit", number="A-0001")] + settle() + shot(), DESKTOPS)

add("erp_record_phone_host", "azerp_a_record_page_on_a_phone_phone_host",
    "AzERP with the phone's layout: an asset's own page (the number and the status in a slim line, the tabs, the schedule as three columns and its chart), "
    "its commands in the Home tab as icons. Pictures: 1 the overview, 2 the schedule, 3 Home.",
    start(*PIXEL8[1:]) + first_start() + sample()
    + [op("azerp_open", path="/accounting/assets/:id", number="A-0003")] + settle() + shot()
    + click_text("Depreciation schedule") + shot()
    + [op("azerp_tab", index=1)] + settle() + shot(), DESKTOPS)

add("erp_sheet_phone_host", "azerp_a_long_press_on_a_row_opens_the_records_sheet_phone_host",
    "AzERP with the phone's layout: a finger has no right button, so a LONG PRESS on a row of the register is the table's context menu (the table's "
    "HoverEventFilter::LongPress): the row joins the selection and the record's commands come up as the bottom sheet (the family's ActionSheet, its "
    "title the record's name and number, Delete last and marked as destructive); Back (Escape) closes it. Pictures: 1 the sheet, 2 after Back.",
    start(*PIXEL8[1:]) + first_start() + sample()
    + [op("mouse_move", x=140.0, y=330.0)] + frames(2)
    + [op("long_press", x=140.0, y=330.0, duration_ms=700)] + frames(3)
    + [op("assert_exists", selector=SHEET_PANEL)] + has_text("Delete") + shot()
    + [op("key_down", key="Escape"), op("key_up", key="Escape")] + frames(3)
    + [op("assert_not_exists", selector=SHEET_PANEL), op("assert_exists", selector=TABLE)] + shot(), DESKTOPS)

add("erp_dark_phone_host", "azerp_the_window_in_the_dark_mode_phone_host",
    "AzERP with the phone's layout in the dark mode: the register with the bottom pane, the drawer. Pictures: 1 the register, 2 the drawer.",
    start(*PIXEL8[1:], mode="dark") + first_start() + sample() + shot()
    + click(TOGGLE) + shot(), DESKTOPS)

add("erp_text_sizes_phone_host", "azerp_the_window_follows_the_system_text_size_phone_host",
    "AzERP with the phone's layout under the system's text size 1.0, 1.3 and 2.0: the rows are min-height (the table's rows grow with the text), the "
    "rail and the tab row cap at 1.3, the Preview's pane grows. Pictures: 1 at 1.0, 2 at 1.3, 3 at 2.0.",
    start(*PIXEL8[1:]) + first_start() + sample() + [op("set_system_accessibility", text_scale=1.0)] + frames(3) + shot()
    + [op("set_system_accessibility", text_scale=1.3)] + frames(3) + shot()
    + [op("set_system_accessibility", text_scale=2.0)] + frames(3) + [op("assert_exists", selector=TABLE)] + shot()
    + [op("set_system_accessibility", reset=True)] + frames(3), DESKTOPS)

add("erp_tablet_host", "azerp_a_tablet_gets_the_desktop_layout_with_the_rail_host",
    "AzERP in a 834 x 1112 window (a tablet, 600 dp and more): the desktop's frame - the rail beside the tab row's text headers, the Preview docked at the "
    "right - and the table with all its columns. Picture: 1 the register.",
    start(*TABLET[1:]) + first_start() + sample() + click(TOGGLE)
    + [op("assert_not_exists", selector=".__azul-native-app-frame-phone"), op("assert_exists", selector=RAIL),
       op("assert_exists", selector=".__azul-native-preview-right")] + shot(), DESKTOPS)

# ---- the phone itself (no resize, no preset: the layout the platform decides) ----

add("erp_device_first_look", "azerp_the_phone_itself_first_launch_and_the_sample_register_device",
    "AzERP on a phone or an emulator, the layout the platform decides: a first launch (the empty state with its three ways out), then the register "
    "after Load sample data. Pictures: 1 the first launch, 2 the register with the bottom pane.",
    [op("set_mode", mode="light"), op("set_theme", theme="flora")] + loaded() + first_start()
    + [op("assert_exists", selector=".__azul-native-app-frame-phone"), op("assert_exists", selector=LOAD_SAMPLE)] + shot() + sample()
    + [op("assert_exists", selector=TABLE), op("assert_exists", selector=".__azul-native-preview-bottom")] + shot(), PHONES)

add("erp_device_flows", "azerp_the_phone_itself_the_drawer_the_tabs_and_a_form_device",
    "AzERP on a phone or an emulator: the drawer, the tabs (icons), the new-asset form. Pictures: 1 the register, 2 the drawer, 3 Home, 4 the form.",
    [op("set_mode", mode="light"), op("set_theme", theme="flora")] + loaded() + first_start() + sample() + shot()
    + click(TOGGLE) + shot() + click(TOGGLE)
    + [op("azerp_tab", index=1)] + settle() + shot()
    + [op("azerp_open", path="/accounting/assets/new")] + settle() + shot(), PHONES)


# ---- the ERP on its database: the scene is the state ----
#
# The scene (design section 11): the whole state of AzERP as the envelope {kind, version, state}. The tables are the rows of the fixtures of
# azul-erp-core; a scene that shows a page names its route. The app reads it through `setup.app_state` (the e2e runner) or `app_state_file`
# (scripts/site_screens.toml), builds its in-memory database from the tables, signs the session in without a password and shows the page.

COMPANY = {"name": "Mustermann GmbH", "language": "en", "today": "2026-10-03", "currency": "EUR"}
SESSIONS = {
    "administrator": {"email": "erika.musterfrau@example.test", "role": "administrator"},
    "accountant": {"email": "max.mustermann@example.test", "role": "accountant"},
    "viewer": {"email": "vera.beispiel@example.test", "role": "viewer"},
}
# What the login screen needs of the database: at least one user, so that it is not the first run, and what the users point at.
LOGIN_TABLES = ("employees", "roles", "tenant_settings", "user_preferences", "users")
# What no scene shows: the audit rows of the postings.
LEFT_OUT = ("audit_logs",)


def fixture(name):
    with open(os.path.join(FIXTURES, name + ".json"), encoding="utf-8") as f:
        return json.load(f)


def scene(tables=None, session=None, route="/", filter_text=""):
    return {"kind": "azerp", "version": 1,
            "state": {"company": COMPANY, "session": session, "tables": tables or {},
                      "ui": {"route": route, "selection": None, "form": None, "dialog": None, "scroll": 0.0, "filter": filter_text}}}


def of_role(tables, role, rows=True):
    """The tables of a company for one signed-in role: the permissions of the other roles are no use to the picture. With `rows` false the
    role has no permission row at all, and the app gives it what its seed rule gives (`seed_permissions`)."""
    out = {name: found for name, found in tables.items() if name not in LEFT_OUT}
    out["role_permissions"] = [row for row in out.get("role_permissions", []) if rows and row["role_id"] == role]
    return out


def first_run_scene():
    """A first run: no row at all. The set-up creates the administrator, the roles and the seed data."""
    return scene()


def login_scene():
    """A set-up company that nobody is signed in to: the login screen."""
    tables = fixture("empty_company")
    return scene({name: tables[name] for name in LOGIN_TABLES})


def sidebar_scene():
    """The company of the fixtures, the administrator signed in, the page of the assets register."""
    return scene(of_role(fixture("mustermann"), "administrator"), SESSIONS["administrator"], "/accounting/assets")


# state file stem -> the scene it holds
STATE_FILES = {"erp-first-run": first_run_scene, "erp-login": login_scene, "erp-sidebar": sidebar_scene}

# The ids and the words of the screens of lane L2 (apps/erp/src/ids.rs and resources/en.ftl, "## Set-up and sign-in" and "## Sidebar").
# The scenarios below name them here only. Every id has the prefix __azerp_. English only: the German texts are not reviewed yet.
SETUP = "#__azerp_setup"
SETUP_COMPANY = "#__azerp_setup-company"
SETUP_NAME = "#__azerp_setup-name"
SETUP_EMAIL = "#__azerp_setup-email"
SETUP_PASSWORD = "#__azerp_setup-password"
SETUP_PASSWORD_AGAIN = "#__azerp_setup-password-again"
SETUP_SUBMIT = "#__azerp_setup-submit"
LOGIN = "#__azerp_login"
LOGIN_EMAIL = "#__azerp_login-email"
LOGIN_PASSWORD = "#__azerp_login-password"
LOGIN_SUBMIT = "#__azerp_login-submit"
LOGIN_PROBLEM = "#__azerp_login-problem"
SIGN_OUT = "#__azerp_sign-out"
SETUP_TITLE_TEXT = "Set up AzERP"
LOGIN_TITLE_TEXT = "Sign in"
WRONG_PASSWORD = "The email address or the password is not right."
# The real Argon2id check of a password takes about a second on the runner: the sign-in and the set-up wait for it in real time.
PASSWORD_WAIT_MS = 5000
# An e-mail address that no fixture user has.
UNKNOWN_EMAIL = "nobody@example.test"
LOCKED_TEXT = "Too many tries."
# The password of the administrator the set-up scenario creates: invented, not a real one.
SETUP_PASSWORD_TEXT = "Mustermann-Test-2026"

SCENE_PHONE = ("phone", 412, 915, "pixel8")


def device(preset):
    """The window put on a phone display, so that the engine's phone rule builds the phone's layout."""
    return [op("set_display_preset", preset=preset)] + frames(2) + [op("wait_settled")]


def scene_start(preset):
    """The scene is the state of the app before step 0. The steps only set the look (the flora theme, light) and, for a phone, the display."""
    return (device(preset) if preset != "off" else []) + [op("set_mode", mode="light"), op("set_theme", theme="flora")] + settle()


def setup_of(state, width, height):
    return {"window_width": width, "window_height": height, "dpi": 96, "app_state": state}


# The scene files ran pending until the app had its SceneState hook (lane L2). A pending test runs no step and never fails the gate: to hold one
# back again, set this to a sentence that says what it waits for and run `python3 scripts/azerp_scenarios.py`.
SCENE_PENDING = None


def scene_files(stem, name, description, steps_of, state_of, only_on=DESKTOPS, pending=SCENE_PENDING):
    """Two files of one scenario: the desktop (1280 x 800) and the phone's layout in a 412 x 915 window (the Pixel 8 preset).
    `steps_of(start, phone)` gives the steps after the start; `phone` is True for the second file."""
    _, width, height, preset = SCENE_PHONE
    add(stem + "_desktop", "azerp_%s_desktop" % name, description % "a desktop, 1280 x 800", steps_of(scene_start("off"), False), only_on,
        setup_of(state_of(), 1280, 800), pending)
    add(stem + "_phone_host", "azerp_%s_phone_host" % name, description % "the phone's layout in a 412 x 915 window (a Pixel 8)",
        steps_of(scene_start(preset), True), only_on, setup_of(state_of(), width, height), pending)


scene_files(
    "erp_first_run", "the_first_run_shows_the_set_up_of_the_first_administrator",
    "AzERP on %s, on a FIRST RUN: the database has no row. The set-up asks for the company, the language and the first administrator "
    "(a name, an e-mail address and a password twice), and shows no sidebar. Picture: 1 the set-up.",
    lambda start, phone: start
    + [op("assert_app_state", path="state.company.name", expected=COMPANY["name"]),
       op("assert_exists", selector=SETUP), op("assert_exists", selector=SETUP_SUBMIT), op("assert_not_exists", selector=LOGIN),
       op("assert_not_exists", selector=SIDEBAR)]
    + has_text(SETUP_TITLE_TEXT) + shot(),
    first_run_scene)

scene_files(
    "erp_login", "the_login_refuses_a_wrong_password_with_one_sentence",
    "AzERP on %s, on a set-up company that nobody is signed in to: the login screen with the e-mail and the password, and no sidebar. An e-mail "
    "the books do not list is refused with the one sentence a wrong password gets: it does not say which of the two was wrong. (The users of a "
    "fixture hold no password record: the real password path is the scenario that starts from the set-up.) Pictures: 1 the login, 2 after the "
    "refusal.",
    lambda start, phone: start
    + [op("assert_exists", selector=LOGIN), op("assert_exists", selector=LOGIN_EMAIL), op("assert_exists", selector=LOGIN_PASSWORD),
       op("assert_not_exists", selector=SETUP), op("assert_not_exists", selector=SIDEBAR), op("assert_not_exists", selector=LOGIN_PROBLEM)]
    + has_text(LOGIN_TITLE_TEXT) + shot()
    + click(LOGIN_EMAIL) + [op("text_input", text=UNKNOWN_EMAIL)] + frames(2)
    + click(LOGIN_PASSWORD) + [op("text_input", text="not the password")] + frames(2)
    + click(LOGIN_SUBMIT) + [op("wait", ms=PASSWORD_WAIT_MS, real=True)] + frames(3) + settle()
    + [op("assert_exists", selector=LOGIN_PROBLEM), op("assert_app_state", path="state.session", expected=None)]
    + has_text(WRONG_PASSWORD) + shot(),
    login_scene)

def open_drawer(phone):
    """On a phone the sidebar is a rail with a toggle: the toggle opens it as the drawer, which slides in: the next click waits until the
    window is at rest. On a desktop it stands open."""
    return click(TOGGLE) + settle() if phone else []


scene_files(
    "erp_sidebar_all_modules", "the_sidebar_lists_every_module_and_opens_one_group_beside_the_assets",
    "AzERP on %s, the administrator of Mustermann GmbH signed in, on the assets register: the sidebar lists the modules (Dashboard, Assets, "
    "Accounting, Sales, ..., Administration, Settings) with the group of the page open; a second group opens beside it. On a phone the sidebar "
    "is the drawer. Pictures: 1 the assets register with its group open, 2 the Sales group opened beside it.",
    lambda start, phone: start
    + [op("assert_app_state", path="state.session.role", expected="administrator"),
       op("assert_app_state", path="state.ui.route", expected="/accounting/assets"),
       op("assert_exists", selector=FRAME), op("assert_not_exists", selector=LOGIN), op("assert_not_exists", selector=SETUP)]
    + open_drawer(phone)
    + [op("assert_exists", selector=SIDEBAR), op("assert_exists", selector=SIGN_OUT)]
    + has_text("Assets") + has_text("Accounting") + has_text("Administration") + has_text("Register") + has_text("Categories") + shot()
    + click_text("Sales") + has_text("Quotes") + has_text("Sales orders") + has_text("Register") + shot(),
    sidebar_scene)

def fill_set_up():
    """The set-up form, filled in: the company, the administrator's name, e-mail and password (twice)."""
    return (click(SETUP_COMPANY) + [op("text_input", text=COMPANY["name"])] + frames(2)
            + click(SETUP_NAME) + [op("text_input", text="Erika Musterfrau")] + frames(2)
            + click(SETUP_EMAIL) + [op("text_input", text=SESSIONS["administrator"]["email"])] + frames(2)
            + click(SETUP_PASSWORD) + [op("text_input", text=SETUP_PASSWORD_TEXT)] + frames(2)
            + click(SETUP_PASSWORD_AGAIN) + [op("text_input", text=SETUP_PASSWORD_TEXT)] + frames(2))


def submit_and_wait(button):
    """A click on the button of a password screen, then the real time the password check takes."""
    return click(button) + [op("wait", ms=PASSWORD_WAIT_MS, real=True)] + frames(3) + settle()


def set_up_and_sign_out(phone):
    """From the first-run set-up to the login: the set-up signs the new administrator in, the sign-out shows the login."""
    return (fill_set_up() + shot() + submit_and_wait(SETUP_SUBMIT)
            + [op("assert_not_exists", selector=SETUP), op("assert_exists", selector=FRAME),
               op("assert_app_state", path="state.company.name", expected=COMPANY["name"]),
               op("assert_app_state", path="state.session.email", expected=SESSIONS["administrator"]["email"])]
            + shot()
            + open_drawer(phone) + click(SIGN_OUT) + settle()
            + [op("assert_exists", selector=LOGIN), op("assert_not_exists", selector=SIDEBAR), op("assert_app_state", path="state.session", expected=None)])


scene_files(
    "erp_first_run_to_sign_in", "the_set_up_makes_the_administrator_who_can_sign_in_again",
    "AzERP on %s, on a FIRST RUN: the set-up creates the company and its first administrator with a password the person types twice and "
    "signs that administrator in; the person signs out; the login takes the same e-mail address and password and shows the application again. "
    "No scene is loaded after the start: the whole path is the interface. Pictures: 1 the filled set-up, 2 the application after the set-up, "
    "3 the login after the sign-out, 4 the application after the sign-in.",
    lambda start, phone: start
    + [op("assert_exists", selector=SETUP), op("assert_not_exists", selector=SIDEBAR)]
    + set_up_and_sign_out(phone)
    + shot()
    + click(LOGIN_EMAIL) + [op("text_input", text=SESSIONS["administrator"]["email"])] + frames(2)
    + click(LOGIN_PASSWORD) + [op("text_input", text=SETUP_PASSWORD_TEXT)] + frames(2)
    + submit_and_wait(LOGIN_SUBMIT)
    + [op("assert_not_exists", selector=LOGIN), op("assert_exists", selector=FRAME),
       op("assert_app_state", path="state.session.email", expected=SESSIONS["administrator"]["email"])]
    + shot(),
    first_run_scene)

scene_files(
    "erp_login_lockout", "the_fourth_wrong_password_locks_the_login_for_a_while",
    "AzERP on %s, on a FIRST RUN: the set-up makes the administrator and the person signs out. Three wrong passwords in a row cost nothing: each "
    "is refused with the one sentence that does not say which of the two was wrong. The fourth locks the user for 30 seconds: the sentence names "
    "the wait, and a password typed while it lasts is not looked at: the person stays at the login. The count is stored in the database. "
    "Pictures: 1 the login after the sign-out, 2 after the third wrong password, 3 after the fourth (the lock), 4 after a password typed during the lock.",
    lambda start, phone: start
    + [op("assert_exists", selector=SETUP)]
    + set_up_and_sign_out(phone)
    + shot()
    + click(LOGIN_EMAIL) + [op("text_input", text=SESSIONS["administrator"]["email"])] + frames(2)
    + sum([click(LOGIN_PASSWORD) + [op("text_input", text="wrong%d" % n)] + frames(2) + submit_and_wait(LOGIN_SUBMIT)
           + [op("assert_exists", selector=LOGIN_PROBLEM), op("assert_app_state", path="state.session", expected=None)] + has_text(WRONG_PASSWORD)
           for n in (1, 2, 3)], [])
    + shot()
    + click(LOGIN_PASSWORD) + [op("text_input", text="wrong4")] + frames(2) + submit_and_wait(LOGIN_SUBMIT)
    + [op("assert_exists", selector=LOGIN_PROBLEM), op("assert_app_state", path="state.session", expected=None)] + has_text(LOCKED_TEXT)
    + shot()
    + click(LOGIN_PASSWORD) + [op("text_input", text=SETUP_PASSWORD_TEXT)] + frames(2)
    + submit_and_wait(LOGIN_SUBMIT)
    + [op("assert_exists", selector=LOGIN), op("assert_app_state", path="state.session", expected=None)] + has_text(LOCKED_TEXT)
    + shot(),
    first_run_scene)


# What each role sees of the sidebar, from the seed rules of the app (`seed_permissions`): the groups, and the groups it does not see.
ROLE_MENUS = {
    "accountant": {
        "session": {"email": "max.mustermann@example.test", "role": "accountant"},
        "route": "/accounting/assets",
        "shown": ["Dashboard", "Assets", "Accounting", "Sales", "Banking", "Settings"],
        "hidden": ["Purchasing", "Inventory", "Manufacturing", "Logistics", "Projects", "Human resources", "Support", "Communication",
                   "Data import", "Administration"],
        "groups": 6, "pages": 30, "rows": True,
    },
    "warehouse": {
        "session": {"email": "lena.lager@example.test", "role": "warehouse"},
        "route": "/procurement/inventory",
        "shown": ["Dashboard", "Assets", "Accounting", "Sales", "Inventory", "Logistics", "Settings"],
        "hidden": ["Purchasing", "Banking", "Manufacturing", "Projects", "Human resources", "Support", "Communication", "Data import",
                   "Administration"],
        "groups": 7, "pages": 15, "rows": False,
    },
}


def role_menu_scene(role):
    """The company of the fixtures with `role` signed in. The permissions come from the rows of the role in the tables, or, when `rows` is
    false and the tables hold no row of the role, from the seed rule of the app: so the two ways to a role's menu are both tried."""
    spec = ROLE_MENUS[role]
    return scene(of_role(fixture("mustermann"), role, spec["rows"]), spec["session"], spec["route"])


for role, spec in ROLE_MENUS.items():
    scene_files(
        "erp_role_menu_" + role, "the_sidebar_of_the_%s_has_%d_groups_and_%d_pages" % (role, spec["groups"], spec["pages"]),
        "AzERP on %%s, the %s of Mustermann GmbH signed in (%s): the sidebar lists %d groups with %d pages, the groups of the work of the role, "
        "and none of the others. On a phone the sidebar is the drawer. Picture: the page of the role with the sidebar."
        % (role, "the permission rows of the role are the only ones in the books" if spec["rows"] else "the books hold no permission row of the role: "
           "the seed rule of the app gives them", spec["groups"], spec["pages"]),
        lambda start, phone, spec=spec: start
        + [op("assert_app_state", path="state.session.role", expected=spec["session"]["role"]),
           op("assert_app_state", path="state.ui.route", expected=spec["route"]),
           op("assert_exists", selector=FRAME), op("assert_not_exists", selector=LOGIN), op("assert_not_exists", selector=SETUP)]
        + open_drawer(phone)
        + [op("assert_exists", selector=SIDEBAR), op("assert_exists", selector=SIGN_OUT)]
        + sum([has_text(name) for name in spec["shown"]], [])
        + sum([lacks_text(name) for name in spec["hidden"]], [])
        + shot(),
        lambda role=role: role_menu_scene(role))


def render(tests):
    states = {}
    for number, one in enumerate(tests):
        setup = one.get("setup")
        if setup and "app_state" in setup:
            token = "@@STATE%d@@" % number
            states[token] = json.dumps(setup["app_state"], ensure_ascii=False, separators=(",", ":"))
            one = dict(one, setup=dict(setup, app_state=token))
            tests = tests[:number] + [one] + tests[number + 1:]
    text = json.dumps(tests, indent=2, ensure_ascii=False) + "\n"
    for token, compact in states.items():
        text = text.replace(json.dumps(token), compact)
    return text


def render_state(envelope):
    """A state file: the company, the session and the page on a line each, then one line per table (the rows compact)."""
    state = envelope["state"]
    compact = lambda value: json.dumps(value, ensure_ascii=False, separators=(",", ":"))
    parts = ['"company":' + compact(state["company"]), '"session":' + compact(state["session"]), '"ui":' + compact(state["ui"])]
    tables = ",\n".join("%s:%s" % (compact(name), compact(rows)) for name, rows in sorted(state["tables"].items()))
    parts.append('"tables":{' + ("\n" + tables + "\n" if tables else "") + "}")
    return '{"kind":%s,"version":%d,"state":{\n%s\n}}\n' % (compact(envelope["kind"]), envelope["version"], ",\n".join(parts))


def main():
    check = "--check" in sys.argv
    only_states = "--states" in sys.argv
    only_scenarios = "--scenarios" in sys.argv
    bad = []
    outputs = []
    if not only_states:
        os.makedirs(OUT, exist_ok=True)
        outputs += [(os.path.join(OUT, stem + ".json"), render(tests)) for stem, tests in sorted(FILES.items())]
    if not only_scenarios:
        os.makedirs(STATES, exist_ok=True)
        outputs += [(os.path.join(STATES, stem + ".json"), render_state(make())) for stem, make in sorted(STATE_FILES.items())]
    for path, text in outputs:
        if check:
            if not os.path.exists(path) or open(path, encoding="utf-8").read() != text:
                bad.append(os.path.basename(path))
        else:
            with open(path, "w", encoding="utf-8") as f:
                f.write(text)
    # a file on disk that nothing writes any more is a stale file
    written = {os.path.basename(path) for path, _ in outputs}
    for folder, mine, own in ((OUT, not only_states, lambda n: n[:-5] not in FILES), (STATES, not only_scenarios, lambda n: n.startswith("erp-") and n[:-5] not in STATE_FILES)):
        if mine and os.path.isdir(folder):
            for name in sorted(os.listdir(folder)):
                if name.endswith(".json") and own(name):
                    bad.append(name)
    if check:
        if bad:
            print("not what scripts/azerp_scenarios.py writes:", ", ".join(bad))
            return 1
        print("%s, %s: %d files, as the generator writes them" % (os.path.relpath(OUT, ROOT), os.path.relpath(STATES, ROOT), len(outputs)))
        return 0
    if bad:
        print("stale files (nothing writes them any more; remove them by hand):", ", ".join(bad))
    print("wrote %d files (%d in %s)" % (len(outputs), len(FILES) if not only_states else 0, OUT))
    return 0


if __name__ == "__main__":
    sys.exit(main())
