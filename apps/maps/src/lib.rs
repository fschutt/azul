//! AzMaps: the `MapWidget` (layout/src/widgets/map.rs) in an app - the map is
//! the window, everything else floats on it ([`ui`]).
//!
//! ```text
//!  a desktop, a tablet, a phone on its side         a phone upright
//! +--------------------------------------------+   +-------------------------+
//! | +-panel-----------+                  [+][-] |   | ( search places  [x][mic] )
//! | | ( search  [<] ) |                  [ o ]  |   | [Food] [Coffee] [Fuel] ...
//! | | [Food] [Fuel]   |                  [ = ]  |   |                  [ o ]  |
//! | | results, a      |                         |   |  the map         [ = ]  |
//! | | place, the way  |   the map               |   | +-sheet-----------+     |
//! | +-----------------+                         |   | | ---  a place     |     |
//! +--------------------------------------------+   +-+------------------+-----+
//! ```
//!
//! No ribbon, no tab row: the map fills the window. The panel (a phone upright: the search bar
//! and the sheet) holds three views ([`flow::Panel`]): the search - the field, the chips, the
//! results of what was typed, then the recent and the saved places - one place - its name,
//! Route, Save, Share - and the way - both ends, the modes, the summary, the steps. A click on
//! the map drops a pin and shows it as a place (the pins are the RECENT places); a result of the
//! search shows its place; Route on a place shows the way to it. The travel panel takes a
//! start (empty: where you are, once the location is known) and a destination, each a place name
//! picked from the typeahead's suggestions (`places.rs`, searched on the geocoder worker once the
//! typing rests) or `lat, lon`, a mode (drive, walk, cycle, public transport), and draws the way
//! between them: the straight line with its distance at once, then the road route the route
//! worker works out on the routing tiles (`--routing`, ROUTING.md), or its estimate without them.
//! The search field and the destination's field are one text: the search is a search for the
//! destination.
//!
//! Pins are kept in the data tree (`maps/pins.json`, through azlin-appkit's
//! file jobs on a Thread); the last viewport, the panel's fold and the map style in settings.json.
//! azlin-appkit gives the switches (`--theme`, `--mode`, `--size`, `--shot`,
//! `--data-dir`) and the settings page (the gear, Mod+,). Arrows pan, `+` /
//! `-` zoom (not while a travel field is being typed in). The tiles come from
//! `--tiles <url template>`, else `AZMAPS_TILES`, else the shared Azlin
//! config's `endpoints.tiles` (a local tile server for an offline run), else
//! the map widget's own (OpenFreeMap's public planet tiles). Downloaded tiles
//! are kept in the data folder (`maps/tiles/`) as long as the tile server says
//! they are fresh, so a restart shows them without a download; the world at
//! zoom 0 and 1 ships in the binary (`assets/seed/`), so the map shows the
//! world before any download and offline.
//!
//! stdout, for scripts (`scripts/azmaps_e2e.py`): `AZMAPS_VIEW <lat> <lon>
//! <zoom>` on every viewport change, `AZMAPS_PINS <n>` when the pins change,
//! `AZMAPS_PINS_LOADED <n>` / `AZMAPS_PINS_SAVED <n>` / `AZMAPS_PINS_ERROR`,
//! `AZMAPS_PLACE <index>` when a place's card opens, `AZMAPS_TRAVEL <mode>
//! <from> <to>` when the travel panel changes, `AZMAPS_SUGGEST <from|to> <n>
//! <compute_ms>` when the typeahead's suggestions come back from the geocoder
//! worker, `AZMAPS_ROUTE <mode> <km>
//! <minutes> <compute_ms>` when its route comes back from the route worker,
//! `AZMAPS_PANEL open|closed` (the desktop panel folded or shown), `AZMAPS_CHIP <n> <words>`, `AZMAPS_SHARE <link>`,
//! `AZMAPS_STYLE <key>` (the layers' menu), `AZMAPS_LIMIT search|source|pins <max>` (a text longer than the search or the GPS source's field takes was refused; the oldest dropped pins were cut). With `--stats` (`args.rs`): `AZMAPS_LAYOUT
//! <n> <us>` for every window rebuild (how long `layout` took), `AZMAPS_PAN
//! map <us>` for every step of a pan (how long AzMaps took for it), and the map widget's `AZ_MAP_TILES` /
//! `AZ_MAP_RENDER` / `AZ_MAP_TILE` counters.
//!
//! A navigator too: public transport journeys (`transit_panel.rs`, Transitous), turn-by-turn
//! navigation of a road route with spoken prompts, re-routing and arrival (`drive_ui.rs`,
//! `navigate.rs`, `voice.rs`), the position from the platform or an external GPS receiver
//! (`location.rs`), saved places in GeoJSON lists with imports from GPX, KML, CSV and Google
//! Takeout (`lists_ui.rs`, `saved.rs`, `import/`), and one cache of every online answer so that
//! a route, a journey or a place asked again needs no network (`services.rs`). More stdout for
//! scripts (`scripts/azmaps_nav_e2e.py`): `AZMAPS_SUGGEST_SOURCE <end> <n>
//! local|online|offline`, `AZMAPS_ROUTE_ORIGIN <mode> online|offline`, `AZMAPS_JOURNEYS <n>
//! <departure> <arrival> <changes> <origin>` and `AZMAPS_LEG <kind> <line>`, `AZMAPS_NAV_START`,
//! `AZMAPS_NAV <next step> <to it m> <left m> <state> <lat,lon>`, `AZMAPS_SAY <text>`,
//! `AZMAPS_REROUTE` / `AZMAPS_REROUTED <n> <points> <origin>`, `AZMAPS_ARRIVED`,
//! `AZMAPS_GPS <lat,lon> <quality>`, `AZMAPS_LISTS <lists> <places>`, `AZMAPS_IMPORTED <lists>
//! <places> <placed> <review>`.
//!
//! Nothing here blocks the UI thread: the tiles are fetched, decoded AND drawn
//! on the map's workers, the pins file and settings.json go through
//! azlin-appkit's file thread, a route is worked out on the route worker
//! (`route.rs`), a place name is looked up on the geocoder worker
//! (`geocode.rs`). A keystroke in a travel field is the field's own edit: the
//! window is rebuilt only for the suggestions that come back. A pan or a zoom
//! does not rebuild the window: what AzMaps puts at places (the pins, the
//! travel line and its ends, where you are) are the map widget's overlays,
//! which it draws in its own view and moves with every pan, pinch, turn and
//! tilt.

pub mod args;
mod drive_ui;
pub mod flow;
pub mod geocode;
pub mod ids;
pub mod import;
pub mod journeys;
mod lists_ui;
mod l10n;
#[cfg(test)]
mod l10n_tests;
pub mod location;
pub mod model;
pub mod navigate;
mod offline_ui;
pub mod places;
pub mod route;
pub mod saved;
pub mod services;
mod transit_panel;
mod ui;
pub mod voice;

use std::{
    cell::Cell,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, TextInputOnTextInputCallbackType,
        TextInputOnVirtualKeyDownCallbackType, TimerCallbackInfo, TimerCallbackReturn,
    },
    css::{
        ColorU, CssProperty, CssPropertyWithConditions, DarkLightMode, LayoutMaxWidth, LayoutWidth, PixelValue,
        SystemColorRef,
    },
    dialog::{OpenedKind, ShareStatus},
    dom::{DomId, GeolocationProbeConfig, VirtualKeyCode},
    misc::{Capability, PermissionState, SettingsOpened},
    option::OptionString,
    prelude::*,
    sensor::SensorKind,
    shells::{ShellThemeAccent, ShellThemeScope},
    str::String as AzString,
    task::{TerminateTimer, Thread, ThreadId},
    time::{Duration, SystemTimeDiff},
    vec::{MapLatLonVec, MapOverlayVec, U8Vec},
    widgets::{
        Button, MapLatLon, MapLineDash, MapMarker, MapOverlay, MapPolyline, MapSetup, MapTheme, MapTileId,
        MapTileLayer, MapViewport, MapWidget, OnTextInputReturn, SheetDetent, TextInputState, TextInputValid,
    },
};
use azul_appkit::{
    about::AboutInfo,
    args::AppSpec,
    files::{FileJob, FileOutcome},
    l10n::{label, t_args, Arg},
    pieces::Clickable,
    shortcuts::Shortcut,
    insets::Insets,
    ui as kit,
};

use crate::{
    flow::{Panel, PlaceCard},
    geocode::{SearchReply, SearchRequest},
    model::{
        cardinal, centre_in_free, distance_km, distance_text, duration_text, fit_view, pan_tiles, parse_place,
        parse_view, pin_of_marker, pins_from_json, pins_to_json, plan_overlays, End, FROM_MARKER,
        HERE_MARKER, PLACE_MARKER, TO_MARKER,
        place_text, route_line as route_reply_line, travel_line, view_line, view_value, TravelMode, HOME, MAX_ZOOM,
        MIN_ZOOM, PINS_FILE, SIDEBAR_KEY, VIEW_KEY,
    },
    places::{Suggestion, SuggestionSource},
    route::{route_source, Online, RouteKind, RouteProgress, RouteReply, RouteRequest, RouteSource, Tiles},
};

/// What azlin-appkit's switches know about AzMaps.
pub static SPEC: AppSpec = AppSpec {
    name: "AzMaps",
    binary: "AzMaps",
    summary: "a map with pins, on azul's MapWidget",
    screens: &["map"],
    files_help: "",
};

/// The About facts.
pub static ABOUT: AboutInfo = AboutInfo {
    name: "AzMaps",
    version: env!("CARGO_PKG_VERSION"),
    summary: "A map with pins on azul's MapWidget: OpenStreetMap vector tiles, your pins kept \\
              in your data folder.",
    license: "MIT",
    app_folder: "maps",
};

/// The keys AzMaps answers (the kit adds Mod+, / F1 / Escape).
pub static SHORTCUTS: [Shortcut; 6] = [
    Shortcut::new("azmaps-shortcuts-map", "Left", "azmaps-pan-west"),
    Shortcut::new("azmaps-shortcuts-map", "Right", "azmaps-pan-east"),
    Shortcut::new("azmaps-shortcuts-map", "Up", "azmaps-pan-north"),
    Shortcut::new("azmaps-shortcuts-map", "Down", "azmaps-pan-south"),
    Shortcut::new("azmaps-shortcuts-map", "+", "azmaps-zoom-in"),
    Shortcut::new("azmaps-shortcuts-map", "-", "azmaps-zoom-out"),
];

/// AzMaps' own categories of the settings page (`azmaps-category-<name>`): Navigation (where
/// the position comes from), Places (imports, the review, exports), Credits (the map's sources in
/// full: the line on the map shows two lines of them, a tap on it opens this page).
pub static APP_CATEGORIES: [&str; 3] = ["Navigation", "Places", CREDITS_CATEGORY];

/// The name of the Credits category in [`APP_CATEGORIES`].
const CREDITS_CATEGORY: &str = "Credits";

/// A place as `(lat, lon)` in degrees.
type LatLon = (f64, f64);

/// The write-back tags of AzMaps' file jobs.
const TAG_LOAD: u64 = 1;
const TAG_SAVE: u64 = 2;

/// How often the sensor / location / keep-the-viewport timer runs. It had no
/// interval: it ran on every frame, and every magnetometer reading rebuilt the
/// window.
const TICK_MS: u64 = 100;

/// Timer ticks without a viewport change before the viewport is kept (a
/// drag or a held key is one write, not one per frame): half a second.
const VIEW_SAVE_IDLE_TICKS: u32 = 5;

/// Ticks a notice that a link was copied stays: three seconds.
pub(crate) const TOAST_TICKS: u32 = 30;

/// An instant far enough back that a travel field's text typed "then" has rested: the search starts at the next tick.
pub(crate) fn rested() -> std::time::Instant {
    let back = std::time::Duration::from_millis(TYPEAHEAD_REST_MS as u64 + 50);
    std::time::Instant::now().checked_sub(back).unwrap_or_else(std::time::Instant::now)
}

/// The map's look for the style the layers' menu picked (`flow::STYLES`, by its index).
pub(crate) fn theme_of(index: usize) -> MapTheme {
    match index {
        1 => MapTheme::Positron,
        2 => MapTheme::Bright,
        3 => MapTheme::Liberty,
        _ => MapTheme::System,
    }
}

/// How long the typing in a travel field rests before its text is searched:
/// a search per keystroke would only be superseded by the next one.
const TYPEAHEAD_REST_MS: u128 = 250;

/// The zoom a single picked place is shown at: its town.
const PICKED_PLACE_ZOOM: f32 = 11.0;

/// The pin's head: a 20 px square, round but for its bottom-left corner,
/// turned 45 degrees COUNTER-clockwise so that corner points straight down.
/// (It was `rotate(45deg)`: CSS turns clockwise, which put the point on
/// the left - every pin lay on its side.) The point is 10 * sqrt(2) px
/// below the square's centre.
const PIN_HEAD: &str = "width: 20px; height: 20px; border-radius: 10px 10px 10px 0px; background: \
                        #e5322d; transform: rotate(-45deg); box-shadow: 0px 1px 3px \
                        rgba(0,0,0,0.45); display: flex; align-items: center; justify-content: \
                        center; cursor: pointer; @theme(flora) { background: #7E4A42; box-shadow: \
                        0px 1px 3px rgba(48, 45, 38, 0.45); @media (prefers-color-scheme: dark) { \
                        background: #B3837A; box-shadow: 0px 1px 3px rgba(0, 0, 0, 0.55); } }";
const PIN_DOT: &str = "width: 7px; height: 7px; border-radius: 4px; background: #ffffff; \
                       @theme(flora) { background: #F4F2EA; }";
/// The pin's point in its box, the marker's anchor: half its width from the
/// left, 10 * sqrt(2) px below the head's centre.
const PIN_HALF_WIDTH: f32 = 10.0;
const PIN_TIP_DEPTH: f32 = 24.1;

/// The window's root: the positioning box everything floats in.
const ROOT: &str =
    "position: relative; flex-grow: 1; min-height: 0px; overflow: hidden; display: flex;";
/// The map: the whole window. Ground under the tiles; the tiles follow the
/// mode themselves.
///
/// Under flora (`@theme(flora)` blocks after the flat values here and below; flat is
/// unchanged) the ground is flora's desk, the floating panels are leaves at flora's corners
/// under its warm shadow, a section head is flora's label, the licence line and the toast
/// are flora's paper and clay. The map's marks are flora's too, not Google's red and blue: a
/// pin and the destination in flora's clay (its glow at night), the start, the travel line and
/// where you are in the theme's accent (a spin's stone, the glow at night).
const MAP_AREA: &str = "position: absolute; left: 0px; top: 0px; right: 0px; bottom: 0px; \
                        background: #cbd2d8; overflow: hidden; @theme(flora) { background: \
                        system:under-page-background; }";
const COLUMN: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;";
const TRAVEL_PANEL: &str = "display: flex; flex-direction: column; gap: 6px;";
const ROW: &str = "display: flex; flex-direction: row; align-items: center; gap: 6px;";
const FIELDS: &str =
    "display: flex; flex-direction: column; gap: 6px; flex-grow: 1; min-width: 0px;";
const FIELD_GROW: &str = "flex-grow: 1; min-width: 0px;";
const FROM_MARK: &str = "width: 10px; height: 10px; border-radius: 6px; border: 2px solid \
                         #1a73e8; background: #ffffff; @theme(flora) { border: 2px solid \
                         system:accent; background: system:control-background; }";
const TO_MARK: &str = "width: 10px; height: 10px; border-radius: 6px; border: 2px solid \
                       #e5322d; background: #e5322d; @theme(flora) { border: 2px solid #7E4A42; \
                       background: #7E4A42; @media (prefers-color-scheme: dark) { border: 2px \
                       solid #B3837A; background: #B3837A; } }";
/// The typeahead's suggestions under the travel fields.
const SUGGESTIONS: &str = "display: flex; flex-direction: column; gap: 2px;";
const NO_SUGGESTIONS: &str = "font-size: 12px; color: system:secondary-text; padding: 4px 6px;";
/// A suggestion's row: the place, then (for a saved place) its list, small; the tag goes under the place when the two do not fit one line.
const SUGGESTION_ROW: &str = "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 4px;";
const SOURCE_TAG: &str = "font-size: 10px; color: system:secondary-text; white-space: nowrap;";
/// The search results' credits under the list.
const CREDITS: &str = "font-size: 10px; color: system:secondary-text; padding: 2px 6px; white-space: normal;";
/// The way's summary (the distance, the time, where it comes from): a line of its own under the modes, its words wrapping.
const DISTANCE: &str = "font-size: 13px; color: system:secondary-text; white-space: normal; padding: 0px 2px;";
/// The line saying where a route request goes while the routing server is asked.
const PRIVACY_NOTE: &str = "font-size: 11px; color: system:secondary-text; white-space: normal;";
/// The turn-by-turn steps: their own scrolling box, so the panel keeps its
/// controls in sight in a small window.
const STEPS: &str = "display: flex; flex-direction: column; align-items: stretch; gap: 2px; \
                     max-height: 220px; overflow-x: hidden; overflow-y: auto; min-height: 0px;";
/// A step's row: as wide as the list, its words wrapping inside it.
const STEP_ROW: &str = "min-width: 0px; height: auto; justify-content: flex-start; text-align: \
                        left; white-space: normal;";
/// The zoom a picked step is shown at, at least: its turn in sight.
const STEP_ZOOM: f32 = 15.0;
const RECENTS_SECTION: &str =
    "display: flex; flex-direction: column; gap: 4px; flex-grow: 1; min-height: 0px;";
const SECTION_HEAD: &str = "display: flex; flex-direction: row; align-items: center; \
                            font-size: 12px; font-weight: bold; color: system:secondary-text; \
                            @theme(flora) { font-size: 11px; text-transform: uppercase; \
                            letter-spacing: 0.12em; }";
const RECENTS_LIST: &str = "display: flex; flex-direction: column; gap: 2px; overflow-y: auto; \
                            flex-grow: 1; min-height: 0px;";
/// The tiles' licence line - required (ODbL, CC BY), so it stays, small: map chrome, so its text follows the system's text size only up to
/// 1.3 times (`--azul-text-scale-max`) and it takes two lines at most, the second ending in an ellipsis (`line-clamp`: at twice the size
/// four or five lines of it covered the map). A tap shows it all: the Credits page of the settings ([`on_credits_tap`]).
const ATTRIBUTION_LOOK: &str = "--azul-text-scale-max: 1.3; font-size: 10px; overflow: hidden; line-clamp: 2; cursor: pointer; color: \
                           #333333; background: rgba(255,255,255,0.7); padding: 1px 4px; \
                           border-radius: 3px; @theme(flora) { color: #262521; background: \
                           rgba(251, 250, 246, 0.8); @media (prefers-color-scheme: dark) { \
                           color: #E7E7E7; background: rgba(29, 29, 29, 0.8); } }";
/// Where a problem with the pins file is shown: centred and 360 px wide in a desktop window; on a phone from the
/// left edge to the zoom keys (a window narrower than 360 dp would have lost both ends of the 360 px).
/// `bottom` px above the window's lower edge: above a phone's sheet.
fn notice_spot(wide: bool, bottom: f32) -> String {
    if wide {
        format!("position: absolute; left: 50%; bottom: {bottom:.0}px; width: 360px; margin-left: -180px;")
    } else {
        format!("position: absolute; left: 8px; right: 72px; bottom: {bottom:.0}px;")
    }
}
/// A problem with the pins file, as a small toast.
const NOTICE: &str = "text-align: center; font-size: 12px; color: #ffffff; background: \
                      rgba(176,0,32,0.9); padding: 6px 10px; border-radius: 6px; @theme(flora) \
                      { color: #F4F2EA; background: rgba(126, 74, 66, 0.94); border-radius: 3px; }";
/// The row of a toast's button: the button centred under the text.
const NOTICE_ACTION: &str = "display: flex; flex-direction: row; justify-content: center; margin-top: 6px;";
const LOCATION_DOT: &str = "width: 16px; height: 16px; background: #4285f4; border-radius: 8px; \
                            box-shadow: 0px 0px 0px 3px rgba(66,133,244,0.35); @theme(flora) { \
                            background: system:accent; box-shadow: 0px 0px 0px 3px \
                            system:selection-background; }";
const COMPASS_BADGE: &str = "position: absolute; right: 12px; width: 44px; height: \
                             44px; border-radius: 22px; background: rgba(20,20,28,0.85); border: \
                             2px solid #6a7080; display: flex; align-items: center; \
                             justify-content: center; box-shadow: 0px 1px 4px rgba(0,0,0,0.4);";
const NEEDLE_N: &str = "flex-grow: 1; background: #e74c3c; border-radius: 4px 4px 0px 0px;";
const NEEDLE_S: &str = "flex-grow: 1; background: #cfd2d8; border-radius: 0px 0px 4px 4px;";
/// The picked turn-by-turn step's part of the road route: amber, so it stands
/// out of the accent-coloured line in every theme.
const STEP_LINE: ColorU = ColorU {
    r: 0xff,
    g: 0xa0,
    b: 0x00,
    a: 0xff,
};
/// The outline under the road route that keeps it readable on any tile.
const ROUTE_CASING: ColorU = ColorU {
    r: 0xff,
    g: 0xff,
    b: 0xff,
    a: 0xff,
};

// ==== State ====

/// A place picked for a travel end from the typeahead's suggestions.
#[derive(Clone, PartialEq)]
struct Picked {
    /// What the field shows for it (`Frankfurt am Main, Germany`): the end is
    /// this place while the field's text is still this label.
    label: String,
    at: (f64, f64),
}

/// The travel panel: two ends as typed, the places picked for them, and how
/// to go.
#[derive(Default)]
struct Travel {
    from: String,
    to: String,
    mode: TravelMode,
    from_pick: Option<Picked>,
    to_pick: Option<Picked>,
}

impl Travel {
    fn text(&self, end: End) -> &str {
        match end {
            End::From => &self.from,
            End::To => &self.to,
        }
    }

    fn text_mut(&mut self, end: End) -> &mut String {
        match end {
            End::From => &mut self.from,
            End::To => &mut self.to,
        }
    }

    fn pick_mut(&mut self, end: End) -> &mut Option<Picked> {
        match end {
            End::From => &mut self.from_pick,
            End::To => &mut self.to_pick,
        }
    }

    /// The place an end's text names: the picked place while the text is
    /// its label, else typed coordinates.
    fn place(&self, end: End) -> Option<(f64, f64)> {
        let pick = match end {
            End::From => &self.from_pick,
            End::To => &self.to_pick,
        };
        match pick {
            Some(p) if p.label == self.text(end) => Some(p.at),
            _ => parse_place(self.text(end)),
        }
    }
}

/// What the typeahead shows under the travel fields.
struct Suggestions {
    /// The field the suggestions are for.
    end: End,
    /// The text the search was for.
    query: String,
    list: Vec<Suggestion>,
    /// The row Return picks; Up and Down move it.
    highlighted: usize,
    /// The online search could not be asked: the list says it is offline.
    offline: bool,
}

struct MapState {
    viewport: MapViewport,
    layer: MapTileLayer,
    locating: bool,
    /// The map stays on the position while it is shown; moving the map by hand ends that, the
    /// location key starts it again.
    follow: bool,
    last_fix: Option<(f64, f64)>,
    /// The recent places (dropped pins), oldest first as the pins file
    /// keeps them; the search view shows them newest first.
    pins: Vec<(f64, f64)>,
    /// The dropped pin whose card is open (an index into `pins`); `flow.place` holds the card.
    selected: Option<usize>,
    /// What the panel (a desktop) or the sheet (a phone) holds.
    flow: flow::Flow,
    /// Where a phone's sheet rests.
    sheet: SheetDetent,
    /// The map style the layers' menu picked, an index into `flow::STYLES`.
    style: usize,
    /// A notice that is no problem (a link was copied) and the ticks it has left.
    toast: (String, u32),
    /// `--stats`: the window rebuilds and the pan steps on stdout (`AZMAPS_LAYOUT <n> <us>`, `AZMAPS_PAN <what> <us>`).
    stats: bool,
    /// The window rebuilds so far (`--stats`); a cell: the layout callback reads the state shared.
    layouts: Cell<u64>,
    /// The window as the last build saw it (its size, the insets, the controls' room): what the framing between builds is done against.
    frame: Cell<Option<ui::Frame>>,
    travel: Travel,
    mag_x: f32,
    mag_y: f32,
    has_mag: bool,
    locate_failed: bool,
    /// The system refuses the location (asked and denied, or restricted): the toast says so and offers the way back,
    /// the system's settings page of the permission. Cleared by the next press of the locate key.
    location_denied: bool,
    locate_ticks: u32,
    /// The viewport changed and is not kept yet; ticks since the change.
    view_dirty: bool,
    view_idle_ticks: u32,
    /// azlin-appkit's kit and the data root its file jobs run against.
    kit: RefAny,
    data_root: PathBuf,
    /// The pins file's key in the data tree (`maps/pins.json`).
    pins_key: String,
    /// A pins write is in flight; another change waits for it (one writer).
    saving: bool,
    save_pending: bool,
    /// What went wrong with the pins file, shown as a toast.
    notice: String,
    /// The window's size as the last build saw it - the map fills the window,
    /// so this is the map's: where a place is on screen between builds.
    size: Cell<(f32, f32)>,
    /// The travel panel's route, as the route worker answered the newest
    /// request (`route.rs`).
    route: Option<RouteReply>,
    /// How far the route worker of the newest request got, until it answers.
    route_progress: Option<RouteProgress>,
    /// The routing tiles (`--routing`), shared by every route worker ...
    routing: Option<Tiles>,
    /// ... else the routing server (`--routing-online`); with neither a route
    /// is the straight-line estimate.
    online: Option<Online>,
    /// The turn-by-turn step picked in the route panel: the map is centred on
    /// it and its part of the line is drawn over the rest.
    selected_step: Option<usize>,
    /// What the newest route request asked: the ends and the mode.
    route_asked: Option<(LatLon, LatLon, TravelMode)>,
    /// The newest route request's number, shared with the route workers: an
    /// older one gives up, its reply is dropped.
    route_latest: Arc<AtomicU64>,
    /// The travel field typed in last and when, while its text waits for the
    /// typeahead: the timer tick searches once the typing rested
    /// [`TYPEAHEAD_REST_MS`].
    typed: Option<(End, std::time::Instant)>,
    /// The typeahead's suggestions, as the geocoder worker answered the
    /// newest search; `None` hides the list.
    suggestions: Option<Suggestions>,
    /// The field and the text of a list the person closed (Escape): a late answer of the search for that same text (the online
    /// search comes after the local one) must not open it again. Typing, a chip or the clear key forgets it.
    suggestions_closed: Option<(End, String)>,
    /// The field whose first suggestion is picked as soon as it comes back:
    /// Return was pressed before the search answered.
    pick_first: Option<End>,
    /// The newest search's number, shared with the geocoder workers (as
    /// `route_latest`).
    search_latest: Arc<AtomicU64>,
    /// The online services of the session and the cache of their answers (`services.rs`).
    services: crate::services::Services,
    /// AzMaps' own list of cities (`resources/places.tsv`), parsed once at the start and shared with every search.
    cities: Arc<places::Gazetteer>,
    /// The public transport panel: its time and its journeys (`transit_panel.rs`).
    transit: transit_panel::TransitState,
    /// The navigation under way and the position source (`drive_ui.rs`).
    drive: drive_ui::DriveState,
    /// The saved lists, the recent searches, imports and their review (`lists_ui.rs`).
    lists: lists_ui::ListsState,
    /// The offline areas: the kept ones and the download under way (`offline_ui.rs`).
    offline_areas: offline_ui::OfflineState,
}

impl MapState {
    /// Where the travel panel's route comes from, for its mode.
    fn route_source(&self) -> RouteSource {
        route_source(self.routing.is_some(), self.online.is_some(), self.travel.mode)
    }

    fn heading(&self) -> Option<f32> {
        if !self.has_mag {
            return None;
        }
        Some((self.mag_y.atan2(self.mag_x).to_degrees() + 360.0) % 360.0)
    }

    /// The viewport moved: announced, and kept once it rests.
    fn moved(&mut self) {
        println!(
            "{}",
            view_line(
                self.viewport.centre_lat_deg,
                self.viewport.centre_lon_deg,
                self.viewport.zoom
            )
        );
        self.view_dirty = true;
        self.view_idle_ticks = 0;
    }

    fn zoom_by(&mut self, delta: f32) {
        let min = MIN_ZOOM.max(self.layer.min_zoom as f32);
        let max = MAX_ZOOM.min(self.layer.max_zoom as f32);
        self.viewport.zoom = (self.viewport.zoom + delta).clamp(min, max);
        self.moved();
    }

    fn centre_on(&mut self, lat: f64, lon: f64) {
        self.viewport.centre_lat_deg = lat;
        self.viewport.centre_lon_deg = lon;
        self.moved();
    }

    fn toggle_locate(&mut self) {
        if self.locating && !self.follow {
            // The map was moved away from the position: back to it, not off.
            self.follow = true;
            return;
        }
        self.locating = !self.locating;
        self.follow = true;
        if self.locating {
            self.locate_failed = false;
            self.location_denied = false;
            self.locate_ticks = 0;
            self.notice.clear();
        }
    }

    fn pan(&mut self, dx: f64, dy: f64) {
        let z_int = self.viewport.zoom.floor() as i32;
        let tile_count = (1u32 << z_int.max(0) as u32) as f64;
        let (lon, lat) = pan_tiles(
            self.viewport.centre_lon_deg,
            self.viewport.centre_lat_deg,
            tile_count,
            dx / 2.0,
            dy / 2.0,
        );
        self.follow = false;
        self.centre_on(lat, lon);
    }

    /// The travel panel's ends as places: the start as typed, or - left
    /// empty - where you are once that is known; the destination as typed.
    fn travel_ends(&self) -> (Option<LatLon>, Option<LatLon>) {
        let from = if self.travel.from.trim().is_empty() {
            self.last_fix
        } else {
            self.travel.place(End::From)
        };
        (from, self.travel.place(End::To))
    }

    /// The typing in the travel field `end` rested. Its text is a search for
    /// the geocoder worker - unless it is empty or already names a place
    /// (typed coordinates, a picked label): then the end changed, and the
    /// window shows it (`true`).
    fn typeahead(&mut self, end: End) -> (Option<SearchRequest>, bool) {
        let query = self.travel.text(end).trim().to_string();
        // Whatever is still in flight answers for older text.
        let id = self.search_latest.fetch_add(1, Ordering::AcqRel) + 1;
        if query.is_empty() || self.travel.place(end).is_some() {
            self.suggestions = None;
            self.announce_travel();
            // Typed coordinates are a place like a picked one: with both ends
            // places the map frames the way between them, and in the search they open the place.
            if let Some(at) = self.travel.place(end) {
                if self.flow.panel == Panel::Directions {
                    if let (Some(a), Some(b)) = self.travel_ends() {
                        self.frame_travel(a, b);
                    }
                } else if end == End::To {
                    self.open_place(PlaceCard { name: String::new(), kind: "", at, pin: None });
                    self.show_place_at(at, PICKED_PLACE_ZOOM);
                }
            }
            return (None, true);
        }
        let near = (self.viewport.centre_lat_deg, self.viewport.centre_lon_deg);
        let request = SearchRequest {
            id,
            end,
            query,
            near: Some(near),
            online: self.services.transit.clone(),
            language: azul_appkit::l10n::locale().chars().take(2).collect(),
            saved: Arc::clone(&self.lists.lists),
            cities: Arc::clone(&self.cities),
            latest: self.search_latest.clone(),
            on_done: on_search_done,
        };
        (Some(request), false)
    }

    /// Picks the typeahead's suggestion `index`: its field shows the place's
    /// label, the end is that place, the list closes. Once both ends are
    /// places the map frames the way between them, else it shows the place.
    fn pick(&mut self, index: usize) -> bool {
        let Some(list) = self.suggestions.take() else {
            return false;
        };
        let Some(place) = list.list.get(index) else {
            return false;
        };
        let label = place.label(azul_appkit::l10n::locale().starts_with("de"));
        *self.travel.text_mut(list.end) = label.clone();
        // The search is remembered, and a destination among the recent ones.
        lists_ui::remember_search(self, &list.query);
        if list.end == End::To {
            lists_ui::remember_destination(self, &label, (place.lat, place.lon));
        }
        *self.travel.pick_mut(list.end) = Some(Picked {
            label,
            at: (place.lat, place.lon),
        });
        self.typed = None;
        self.pick_first = None;
        self.announce_travel();
        if self.flow.panel == Panel::Directions {
            match self.travel_ends() {
                (Some(a), Some(b)) => self.frame_travel(a, b),
                _ => self.show_at(place.lat, place.lon, PICKED_PLACE_ZOOM),
            }
        } else {
            // The search found a place: its view opens, the map shows it beside the panel or above the sheet.
            let (name, kind) = (place.label(azul_appkit::l10n::locale().starts_with("de")), kind_key(place.kind));
            let at = (place.lat, place.lon);
            self.open_place(PlaceCard { name, kind, at, pin: None });
            self.show_place_at(at, PICKED_PLACE_ZOOM);
        }
        true
    }

    /// What the panel at the left (its width) and the sheet at the bottom (its height) cover of
    /// the map, px: what a place or a route is framed beside.
    fn covered(&self) -> (f32, f32) {
        let (_, height) = self.size.get();
        if self.drive.nav.is_some() {
            return (0.0, 0.0);
        }
        let frame = self.frame_of();
        if frame.wide() {
            return (if self.flow.collapsed { 0.0 } else { ui::PANEL_COVER }, 0.0);
        }
        let sheet = ui::sheet_height(self.sheet, &frame);
        (0.0, sheet.min(height))
    }

    /// The window as the last build saw it (before the first build: its size, no insets).
    fn frame_of(&self) -> ui::Frame {
        let size = self.size.get();
        self.frame.get().unwrap_or(ui::Frame {
            size,
            insets: Insets::default(),
            title: kit::TitleInsets { left: 0.0, right: 0.0, height: 0.0 },
            text_scale: 1.0,
            wide: flow::is_wide(size.0),
            narrow: azul_appkit::look::narrow(size.0),
        })
    }

    /// Frames the way from `a` to `b` in the part of the window the panel and the sheet leave free.
    fn frame_travel(&mut self, a: (f64, f64), b: (f64, f64)) {
        let (left, _) = self.covered();
        let (lat, lon, zoom) = fit_view(a, b, self.size.get(), left);
        self.show_at(lat, lon, zoom);
    }

    /// Shows the place `at` at `zoom`, in the middle of what the panel and the sheet leave free.
    fn show_place_at(&mut self, at: (f64, f64), zoom: f32) {
        let (left, bottom) = self.covered();
        let min = MIN_ZOOM.max(self.layer.min_zoom as f32);
        let max = MAX_ZOOM.min(self.layer.max_zoom as f32);
        let zoom = zoom.clamp(min, max);
        let (lat, lon) = centre_in_free(at, zoom, left, bottom);
        self.viewport.zoom = zoom;
        self.centre_on(lat, lon);
    }

    /// `card` opens in the panel or the sheet; a dropped pin's card is the pin selected.
    fn open_place(&mut self, card: PlaceCard) {
        self.selected = card.pin;
        self.flow.show_place(card);
        self.sheet = SheetDetent::Peek;
    }

    /// Keeps the newest [`model::MAX_PINS`] pins (the oldest go, and the card or the selection that pointed at one follows the indexes),
    /// with a notice and a diagnostic line when it had to cut.
    fn cap_pins(&mut self) {
        let extra = model::cap_pins(&mut self.pins);
        if extra == 0 {
            return;
        }
        for _ in 0..extra {
            self.flow.pin_removed(Some(0));
        }
        self.selected = self.selected.and_then(|i| i.checked_sub(extra));
        println!("AZMAPS_LIMIT pins {}", model::MAX_PINS);
        self.toast = (t_args("azmaps-pins-capped", &[("max", Arg::from(model::MAX_PINS as i64))]), TOAST_TICKS);
    }

    /// A search for `text` starts at the next tick, as if it had just been typed into the destination field (a chip's query, a name a link or
    /// a text sent to the app asks for): the place and the selection go, the sheet comes up to half.
    fn search_text(&mut self, text: &str) {
        self.flow.clear();
        self.selected = None;
        self.travel.to = text.to_string();
        self.travel.to_pick = None;
        self.suggestions = None;
        self.suggestions_closed = None;
        // The search starts at the next tick: the text counts as typed a while ago.
        self.typed = Some((End::To, rested()));
        self.sheet = SheetDetent::Half;
    }

    /// The search's text and results go, and the place with its pin: the search field's clear key.
    fn clear_search(&mut self) {
        self.travel.to.clear();
        self.travel.to_pick = None;
        self.suggestions = None;
        self.suggestions_closed = None;
        self.typed = None;
        self.selected = None;
        self.flow.clear();
        self.announce_travel();
    }

    /// What a Back does now (see [`flow::back_step`]): a phone's sheet is raised when it stands above its peek.
    fn back_step(&self) -> flow::BackStep {
        // While a navigation runs the panel and the sheet are not shown (the banner and the bar are): nothing there to step out of.
        if self.drive.nav.is_some() {
            return flow::BackStep::Leave;
        }
        let phone = !self.frame_of().wide();
        let searching = !self.travel.to.is_empty() || self.suggestions.is_some();
        flow::back_step(self.flow.panel, searching, phone && self.sheet != SheetDetent::Peek)
    }

    /// One step back.
    fn step_back(&mut self, step: flow::BackStep) {
        match step {
            flow::BackStep::View => {
                self.flow.back();
                self.selected = self.flow.place.as_ref().and_then(|p| p.pin);
            }
            flow::BackStep::Search => self.clear_search(),
            flow::BackStep::Sheet => self.sheet = SheetDetent::Peek,
            flow::BackStep::Leave => {}
        }
    }

    /// The dropped pin `index` opens as a place.
    fn open_pin(&mut self, index: usize) {
        if let Some(&at) = self.pins.get(index) {
            self.open_place(PlaceCard { name: String::new(), kind: "", at, pin: Some(index) });
            println!("AZMAPS_PLACE {index}");
        }
    }

    /// Centres the map on `lat`, `lon` at `zoom`, within the layer's zooms.
    fn show_at(&mut self, lat: f64, lon: f64, zoom: f32) {
        let min = MIN_ZOOM.max(self.layer.min_zoom as f32);
        let max = MAX_ZOOM.min(self.layer.max_zoom as f32);
        self.viewport.zoom = zoom.clamp(min, max);
        self.centre_on(lat, lon);
    }

    /// The travel panel changed: announced for scripts.
    fn announce_travel(&self) {
        let (from, to) = self.travel_ends();
        println!("{}", travel_line(self.travel.mode, from, to));
    }

    /// The route request for the travel panel as it is now - `None` when it
    /// asks for the route already asked for, or an end is not a place. A new
    /// request supersedes the one in flight (`route.rs`).
    fn route_request(&mut self) -> Option<RouteRequest> {
        // A search and a place have no way: it is asked once the way is shown.
        let ends = if self.flow.panel == Panel::Directions { self.travel_ends() } else { (None, None) };
        let (Some(from), Some(to)) = ends else {
            if self.route_asked.take().is_some() {
                // Supersede what is still in flight: no answer for ends that
                // are gone.
                self.route_latest.fetch_add(1, Ordering::AcqRel);
            }
            self.route = None;
            return None;
        };
        let asked = (from, to, self.travel.mode);
        if self.route_asked == Some(asked) {
            return None;
        }
        self.route_asked = Some(asked);
        self.route = None;
        self.route_progress = None;
        self.selected_step = None;
        let id = self.route_latest.fetch_add(1, Ordering::AcqRel) + 1;
        Some(RouteRequest {
            id,
            from,
            to,
            mode: self.travel.mode,
            tiles: self.routing.clone(),
            online: self.online.clone(),
            language: azul_appkit::l10n::locale().chars().take(2).collect(),
            latest: self.route_latest.clone(),
            on_done: on_route_done,
            on_progress: on_route_progress,
        })
    }
}

/// `(lat, lon)` as the map widget takes it.
const fn at((lat_deg, lon_deg): (f64, f64)) -> MapLatLon {
    MapLatLon { lat_deg, lon_deg }
}

/// The travel panel may have changed: its route is asked of a route worker
/// (`MapState::route_request`), never worked out here, on the UI thread.
fn ask_route(app: &RefAny, info: &mut CallbackInfo) {
    let mut state = app.clone();
    let request = state
        .downcast_mut::<MapState>()
        .and_then(|mut s| s.route_request());
    if let Some(request) = request {
        info.add_thread(
            ThreadId::unique(),
            Thread::create(RefAny::new(request), app.clone(), route::route_worker),
        );
    }
    // Public transport is a timetable question: its journeys are asked of their own worker.
    transit_panel::ask(app, info);
}

/// A route came back from the route worker: shown when it answers the newest
/// request, dropped when the panel has asked for another since.
extern "C" fn on_route_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = msg.downcast_ref::<RouteReply>().map(|r| r.clone()) else {
        return Update::DoNothing;
    };
    {
        let Some(mut s) = app.downcast_mut::<MapState>() else {
            return Update::DoNothing;
        };
        if s.route_latest.load(Ordering::Acquire) != reply.id {
            return Update::DoNothing;
        }
        show_route(&mut s, reply);
    }
    // `--navigate`: the road route is there, the navigation starts.
    drive_ui::maybe_autostart(&app, &mut info);
    Update::RefreshDom
}

/// The newest route arrived: announced for scripts, shown on the panel and the map.
fn show_route(s: &mut MapState, reply: RouteReply) {
    println!("{}", route_reply_line(reply.mode, reply.route, reply.compute_ms));
    match &reply.kind {
        RouteKind::Road => println!(
            "AZMAPS_ROAD {} {:.1} {:.0} {} {} {} {} {}",
            reply.mode.key(),
            reply.route.km,
            reply.route.minutes,
            reply.road.len(),
            reply.tiles,
            reply.attempts,
            reply.source.key(),
            reply.steps.len()
        ),
        RouteKind::NoRoute(why) => println!("AZMAPS_NO_ROUTE {} {}", reply.mode.key(), why.key()),
        RouteKind::Estimate => {}
    }
    if reply.kind == RouteKind::Road && reply.source == RouteSource::Online {
        println!(
            "AZMAPS_ROUTE_ORIGIN {} {}",
            reply.mode.key(),
            if reply.offline { "offline" } else { "online" }
        );
    }
    s.route_progress = None;
    s.route = Some(reply);
}

/// The route worker got further (a tile arrived, the search began): the
/// panel says how far, while the request is the newest.
extern "C" fn on_route_progress(mut app: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some(step) = msg.downcast_ref::<RouteProgress>().map(|p| *p) else {
        return Update::DoNothing;
    };
    let Some(mut s) = app.downcast_mut::<MapState>() else {
        return Update::DoNothing;
    };
    if s.route_latest.load(Ordering::Acquire) != step.id || s.route.is_some() {
        return Update::DoNothing;
    }
    let p = step.progress;
    println!(
        "AZMAPS_ROUTE_PROGRESS {} {} {} {}",
        p.attempt,
        match p.stage {
            azul_routing::Stage::Fetching => "fetching",
            azul_routing::Stage::Searching => "searching",
        },
        p.tiles_done,
        p.tiles_wanted
    );
    s.route_progress = Some(step);
    Update::RefreshDom
}

// ==== Layout ====

/// The key of the words of a suggestion's kind.
fn kind_key(kind: places::SuggestionKind) -> &'static str {
    use places::SuggestionKind::{Address, City, Place, Saved, Station};
    match kind {
        City => "azmaps-kind-city",
        Station => "azmaps-kind-station",
        Address => "azmaps-kind-address",
        Place => "azmaps-kind-place",
        Saved => "azmaps-kind-saved",
    }
}

/// `37.7749° N 122.4194° W`.
fn coords(lat: f64, lon: f64) -> String {
    format!(
        "{:.4}\u{b0} {} {:.4}\u{b0} {}",
        lat.abs(),
        if lat >= 0.0 { "N" } else { "S" },
        lon.abs(),
        match (lon >= 0.0, azul_appkit::l10n::locale().starts_with("de")) {
            (true, true) => "O",
            (true, false) => "E",
            (false, _) => "W",
        }
    )
}

/// An icon button: its icon, its accessible name, its id, its action.
fn tool(app: &RefAny, icon: &str, name: &str, id: AzString, on_click: ButtonOnClickCallbackType) -> Dom {
    Button::create("")
        .with_icon(icon)
        .with_on_click(app.clone(), on_click)
        .dom()
        // a button is `align-self: flex-start` by itself (it must not stretch in a column): in a row it would stand at the top of a bar
        // taller than itself (the gear above the bar's middle at the text sizes 1.3 and 2.0)
        .with_css("align-self: center;")
        .with_id(id)
        .with_accessibility_name(label(name))
}

/// A button no wider than its row: a long label wraps inside it (a button is as wide as its label by itself and runs out of a narrow panel
/// at a large text size). The step rows say it with a width of 100 %; this is for the buttons that keep the width of a short label.
pub(crate) fn within_row(button: Dom) -> Dom {
    button.with_css_property(CssPropertyWithConditions::simple(CssProperty::max_width(LayoutMaxWidth {
        inner: PixelValue::percent(100.0),
    })))
}

/// One travel field: which one, and the app.
struct FieldRef {
    app: RefAny,
    end: End,
}

/// One travel mode's button: which mode, and the app.
struct ModeRef {
    app: RefAny,
    mode: TravelMode,
}

/// The travel panel (Google-Maps-like): start and destination with a swap
/// button, the modes, the distance once both ends are places.
fn travel_panel(s: &MapState, app: &RefAny) -> Dom {
    let field = |mark: &str, text: &str, placeholder: &str, name: &str, id: AzString, end: End| {
        Dom::create_div()
            .with_css(ROW)
            .with_child(Dom::create_div().with_css(mark))
            .with_child(
                Dom::create_div().with_css(FIELD_GROW).with_child(
                    TextInput::create()
                        .with_text(text)
                        .with_placeholder(label(placeholder))
                        .with_accessibility_name(label(name))
                        .with_on_text_input(
                            RefAny::new(FieldRef {
                                app: app.clone(),
                                end,
                            }),
                            on_travel_text as TextInputOnTextInputCallbackType,
                        )
                        .with_on_virtual_key_down(
                            RefAny::new(FieldRef {
                                app: app.clone(),
                                end,
                            }),
                            on_travel_key as TextInputOnVirtualKeyDownCallbackType,
                        )
                        .dom()
                        .with_id(id),
                ),
            )
    };
    let from_placeholder = if s.last_fix.is_some() { "azmaps-my-location" } else { "azmaps-from" };
    let fields = Dom::create_div()
        .with_css(FIELDS)
        .with_child(field(
            FROM_MARK,
            &s.travel.from,
            from_placeholder,
            "azmaps-start",
            ids::TRAVEL_FROM,
            End::From,
        ))
        .with_child(field(
            TO_MARK,
            &s.travel.to,
            "azmaps-to",
            "azmaps-destination",
            ids::TRAVEL_TO,
            End::To,
        ));
    let ends = Dom::create_div()
        .with_css(ROW)
        .with_child(fields)
        .with_child(tool(app, "swap_vert", "azmaps-swap", ids::TRAVEL_SWAP, on_travel_swap))
        .with_child(tool(app, "mic", "azmaps-speak-destination", ids::TRAVEL_SPEAK, on_speak_destination));

    let mut modes = Dom::create_div().with_css(ROW);
    for mode in TravelMode::ALL {
        modes.add_child(
            Button::create("")
                .with_icon(mode.icon())
                .with_toggled(s.travel.mode == mode)
                .with_on_click(
                    RefAny::new(ModeRef {
                        app: app.clone(),
                        mode,
                    }),
                    on_travel_mode as ButtonOnClickCallbackType,
                )
                .dom()
                .with_id(ids::travel_mode(mode.key()))
                .with_accessibility_name(label(mode.label())),
        );
    }
    let mut distance = None;
    if let (Some(a), Some(b)) = s.travel_ends() {
        // The distance as the crow flies at once; the route worker's time
        // once it answers for these ends.
        let mut text = distance_text(distance_km(a, b));
        let reply = s
            .route
            .as_ref()
            .filter(|r| r.from == a && r.to == b && r.mode == s.travel.mode);
        match reply.map(|r| &r.kind) {
            // Along the roads: the road's length, not the crow's.
            Some(RouteKind::Road) => {
                if let Some(r) = reply {
                    text = distance_text(r.route.km);
                    text.push_str(" \u{b7} ");
                    text.push_str(&duration_text(r.route.minutes));
                    if r.offline {
                        text.push_str(" \u{b7} ");
                        text.push_str(label("azmaps-offline").as_str());
                    }
                }
            }
            Some(RouteKind::Estimate) => {
                if let Some(r) = reply {
                    text.push_str(" \u{b7} ");
                    text.push_str(&duration_text(r.route.minutes));
                    text.push_str(" \u{b7} ");
                    text.push_str(label("azmaps-route-estimate").as_str());
                }
            }
            Some(RouteKind::NoRoute(why)) => {
                text.push_str(" \u{b7} ");
                text.push_str(label(why.label()).as_str());
            }
            None if s.route_source() == RouteSource::Online => {
                text.push_str(" \u{b7} ");
                text.push_str(label("azmaps-route-asking").as_str());
            }
            None => {
                if let Some(step) = s.route_progress {
                    text.push_str(" \u{b7} ");
                    text.push_str(&t_args(
                        "azmaps-route-searching",
                        &[
                            ("done", Arg::from(step.progress.tiles_done.to_string())),
                            ("total", Arg::from(step.progress.tiles_wanted.to_string())),
                        ],
                    ));
                }
            }
        }
        distance = Some(
            Dom::create_div()
                .with_css(DISTANCE)
                .with_id(ids::TRAVEL_DISTANCE)
                .with_child(Dom::create_span_with_text(text)),
        );
    }

    let mut panel = Dom::create_div()
        .with_css(TRAVEL_PANEL)
        .with_id(ids::TRAVEL)
        .with_accessibility_name(label("azmaps-directions"))
        .with_child(ends);
    if let Some(list) = &s.suggestions {
        panel.add_child(suggestion_list(list, app));
    }
    panel.add_child(modes);
    if let Some(distance) = distance {
        panel.add_child(distance);
    }
    if let (Some(_), Some(_)) = s.travel_ends() {
        if s.route_source() == RouteSource::Online {
            panel.add_child(
                Dom::create_div()
                    .with_css(PRIVACY_NOTE)
                    .with_id(ids::ROUTE_PRIVACY)
                    .with_child(Dom::create_span_with_text(label("azmaps-route-privacy"))),
            );
        }
    }
    if s.travel.mode == TravelMode::Transit {
        panel.add_child(transit_panel::panel(s, app));
    } else if let Some(start) = drive_ui::start_row(s, app) {
        panel.add_child(start);
    }
    if let Some(reply) = s
        .route
        .as_ref()
        .filter(|r| r.kind == RouteKind::Road && !r.steps.is_empty())
    {
        panel.add_child(step_list(reply, s.selected_step, app));
    }
    panel
}

/// One step's row: which one, and the app.
struct StepRef {
    app: RefAny,
    index: usize,
}

/// The routing server's turn-by-turn steps under the route's summary: each
/// row its arrow, what to do and how far it goes; the picked one marked. The
/// list scrolls in its own box, so a long trip leaves the panel usable in a
/// small window.
fn step_list(reply: &RouteReply, selected: Option<usize>, app: &RefAny) -> Dom {
    let mut rows = Dom::create_div()
        .with_css(STEPS)
        .with_id(ids::ROUTE_STEPS)
        .with_accessibility_name(label("azmaps-route-steps"));
    for (index, step) in reply.steps.iter().enumerate() {
        let mut text = step.instruction.clone();
        if step.distance_m >= 1.0 {
            text.push_str(" \u{b7} ");
            text.push_str(&distance_text(step.distance_m / 1000.0));
        }
        rows.add_child(
            Button::create(text)
                .with_icon(step.kind.icon())
                .with_toggled(selected == Some(index))
                .with_on_click(
                    RefAny::new(StepRef {
                        app: app.clone(),
                        index,
                    }),
                    on_step as ButtonOnClickCallbackType,
                )
                .dom()
                .with_id(ids::route_step(index))
                .with_css(STEP_ROW)
                // The row's own width, not its parts': the label shrinks and wraps.
                .with_css_property(CssPropertyWithConditions::simple(CssProperty::width(
                    LayoutWidth::px(PixelValue::percent(100.0)),
                ))),
        );
    }
    rows
}

/// A step was picked: the map centres on where it starts and its part of the
/// line is drawn over the rest.
extern "C" fn on_step(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, index)) = data.downcast_ref::<StepRef>().map(|r| (r.app.clone(), r.index)) else {
        return Update::DoNothing;
    };
    let Some(mut s) = app.downcast_mut::<MapState>() else {
        return Update::DoNothing;
    };
    let Some(first) = s
        .route
        .as_ref()
        .and_then(|r| r.steps.get(index).and_then(|step| r.road.get(step.first_point)))
        .copied()
    else {
        return Update::DoNothing;
    };
    s.selected_step = Some(index);
    s.viewport.zoom = s.viewport.zoom.max(STEP_ZOOM);
    s.centre_on(first.0, first.1);
    println!("AZMAPS_STEP {index} {:.4},{:.4}", first.0, first.1);
    Update::RefreshDom
}

/// One suggestion's row: which one, and the app.
struct SuggestionRef {
    app: RefAny,
    index: usize,
}

/// The typeahead's suggestions under the travel fields: a row per place, the
/// one Return picks highlighted, or a line saying no place is known by that
/// name.
fn suggestion_list(list: &Suggestions, app: &RefAny) -> Dom {
    let german = azul_appkit::l10n::locale().starts_with("de");
    let mut rows = Dom::create_div()
        .with_css(SUGGESTIONS)
        .with_id(ids::SUGGESTIONS)
        .with_accessibility_name(label("azmaps-suggestions"));
    if list.list.is_empty() {
        let none = t_args("azmaps-no-places", &[("query", Arg::from(list.query.clone()))]);
        return rows.with_child(
            Dom::create_div()
                .with_css(NO_SUGGESTIONS)
                .with_child(Dom::create_span_with_text(none)),
        );
    }
    for (index, place) in list.list.iter().enumerate() {
        // The row's own width, not the label's: the label wraps (its list, for a saved place, goes under it when the two do not fit).
        let button = within_row(
            Button::create(place.label(german))
                .with_icon(place.kind.icon())
                .with_toggled(index == list.highlighted)
                .with_on_click(
                    RefAny::new(SuggestionRef {
                        app: app.clone(),
                        index,
                    }),
                    on_suggestion as ButtonOnClickCallbackType,
                )
                .dom()
                .with_id(ids::indexed("suggestion", index)),
        );
        let mut row = Dom::create_div()
            .with_css(SUGGESTION_ROW)
            .with_child(Dom::create_div().with_css(FIELD_GROW).with_child(button));
        // A saved place names its list; the online and the own results are credited in full under the list: a tag on every row
        // ('OSM') stood in the way of the place on a panel as short as a phone's on its side (the list's scrollbar clipped it).
        if let Some(saved) = saved_list_of(&place.source) {
            row.add_child(
                Dom::create_div()
                    .with_css(SOURCE_TAG)
                    .with_child(Dom::create_span_with_text(saved.to_string())),
            );
        }
        rows.add_child(row);
    }
    // The sources of what is listed, credited in full under the list.
    let mut credits: Vec<String> = Vec::new();
    for place in &list.list {
        let credit = geocode::source_credit(&place.source);
        if matches!(place.source, SuggestionSource::Saved(_)) || credits.contains(&credit) {
            continue;
        }
        credits.push(credit);
    }
    if list.offline {
        credits.push(label("azmaps-offline").as_str().to_string());
    }
    rows.add_child(
        Dom::create_div()
            .with_css(CREDITS)
            .with_id(ids::SUGGESTION_CREDITS)
            .with_child(Dom::create_span_with_text(credits.join(" \u{b7} "))),
    );
    rows
}

/// The name of the saved list a suggestion comes from, which its row says; the other sources are credited under the list.
fn saved_list_of(source: &SuggestionSource) -> Option<&str> {
    match source {
        SuggestionSource::Saved(list) => Some(list.as_str()),
        SuggestionSource::Places | SuggestionSource::Transitous => None,
    }
}

/// One place of the recents / on the map: which place, and the app.
struct PinRef {
    app: RefAny,
    index: usize,
}

/// The recent places, newest first; a click centres the map on one and
/// opens its card. Nothing at all while there are none.
fn recents(s: &MapState, app: &RefAny) -> Option<Dom> {
    if s.pins.is_empty() {
        return None;
    }
    let mut list = Dom::create_div()
        .with_css(RECENTS_LIST)
        .with_id(ids::RECENTS)
        .with_accessibility_name(label("azmaps-recents"));
    for (index, &(lat, lon)) in s.pins.iter().enumerate().rev() {
        list.add_child(
            Button::create(coords(lat, lon))
                .with_icon("place")
                .with_toggled(s.selected == Some(index))
                .with_on_click(
                    RefAny::new(PinRef {
                        app: app.clone(),
                        index,
                    }),
                    on_place_row as ButtonOnClickCallbackType,
                )
                .dom()
                .with_id(ids::indexed("place", index)),
        );
    }
    Some(
        Dom::create_div()
            .with_css(RECENTS_SECTION)
            .with_child(
                Dom::create_div()
                    .with_css(SECTION_HEAD)
                    .with_child(
                        Dom::create_div()
                            .with_css("flex-grow: 1;")
                            .with_child(Dom::create_span_with_text(label("azmaps-recents"))),
                    )
                    .with_child(tool(
                        app,
                        "delete_sweep",
                        "azmaps-clear-recents",
                        ids::CLEAR_PINS,
                        on_clear_pins,
                    )),
            )
            .with_child(list),
    )
}

/// A pin's icon: the red head with its white dot, its point on the place.
fn pin_icon(index: usize, (lat, lon): (f64, f64)) -> Dom {
    Dom::create_div()
        .with_css(PIN_HEAD)
        .with_child(Dom::create_div().with_css(PIN_DOT))
        .with_id(ids::indexed("place-pin", index))
        .with_accessibility_name(coords(lat, lon))
}

/// The travel line through `points`, in the theme's accent: the road route
/// (`road`) with an outline under it, else the straight preview, thinner. The
/// accent is a colour token, so the map resolves it against the theme it is
/// drawn in and the line follows a theme switch without a new colour here.
fn travel_polyline(points: MapLatLonVec, road: bool, mode: TravelMode) -> MapPolyline {
    let accent = SystemColorRef::Accent.to_color_token();
    if road && mode == TravelMode::Walk {
        // A walk is dots, as on every map: wider than a drive's line so each dot reads.
        MapPolyline::create(points)
            .with_color(accent)
            .with_width(6.0)
            .with_casing(ROUTE_CASING, 9.0)
            .with_dash(MapLineDash::Dotted)
    } else if road {
        MapPolyline::create(points)
            .with_color(accent)
            .with_width(5.0)
            .with_casing(ROUTE_CASING, 8.0)
    } else {
        MapPolyline::create(points).with_color(accent).with_width(3.0)
    }
}

/// The pin of the place the search found: the same head, no index.
fn place_icon((lat, lon): (f64, f64)) -> Dom {
    Dom::create_div()
        .with_css(PIN_HEAD)
        .with_child(Dom::create_div().with_css(PIN_DOT))
        .with_id(ids::PLACE_PIN)
        .with_accessibility_name(coords(lat, lon))
}

/// What AzMaps puts on the map ([`plan_overlays`]) as the map widget's
/// overlays: the travel line (the road route, or the straight preview until
/// it arrives) and its ends once the way is shown, the pins, the place the
/// search found, and where you are, on top.
fn map_overlays(s: &MapState) -> Vec<MapOverlay> {
    // The way is drawn while it is shown: a search and a place have none.
    let travel = match (s.flow.panel == Panel::Directions, s.travel_ends()) {
        (true, (Some(a), Some(b))) => Some((a, b)),
        _ => None,
    };
    let road = s.route.as_ref().and_then(|reply| {
        let current = travel == Some((reply.from, reply.to)) && reply.mode == s.travel.mode;
        current.then_some(reply.road.as_slice())
    });
    let here = if s.locating && s.drive.nav.is_none() { s.last_fix } else { None };
    let plan = plan_overlays(&s.pins, s.selected, travel, road, here);
    let mut out = Vec::new();
    // The picked journey leg by leg, the open saved list's places.
    out.extend(transit_panel::overlays(s));
    out.extend(lists_ui::markers(s));
    // While navigating the navigation draws its own route (the new one after a reroute).
    let line = if s.drive.nav.is_some() || s.travel.mode == TravelMode::Transit { None } else { plan.line };
    if let Some(line) = line {
        let points = MapLatLonVec::from_vec(line.points.iter().copied().map(at).collect());
        out.push(MapOverlay::Polyline(travel_polyline(points, line.road, s.travel.mode)));
        // The picked turn-by-turn step's part, over the rest of the line.
        let picked = s.selected_step.zip(s.route.as_ref()).and_then(|(index, reply)| {
            let step = reply.steps.get(index)?;
            let part = reply.road.get(step.first_point..=step.last_point.max(step.first_point + 1))?;
            Some(part.to_vec())
        });
        if let (true, Some(part)) = (line.road, picked) {
            let points = MapLatLonVec::from_vec(part.into_iter().map(at).collect());
            out.push(MapOverlay::Polyline(
                MapPolyline::create(points)
                    .with_color(STEP_LINE)
                    .with_width(7.0)
                    .with_casing(ROUTE_CASING, 10.0),
            ));
        }
    }
    let end = |id: u64, place: (f64, f64), css: &'static str, name: &str| {
        MapOverlay::Marker(
            MapMarker::create(id, at(place), Dom::create_div().with_css(css))
                .with_anchor(7.0, 7.0)
                .with_name(label(name)),
        )
    };
    if let Some(place) = plan.from {
        out.push(end(FROM_MARKER, place, FROM_MARK, "azmaps-start"));
    }
    if let Some(place) = plan.to {
        out.push(end(TO_MARKER, place, TO_MARK, "azmaps-destination"));
    }
    for pin in plan.pins {
        let (lat, lon) = pin.at;
        let marker = MapMarker::create(pin.index as u64, at(pin.at), pin_icon(pin.index, pin.at))
            .with_anchor(PIN_HALF_WIDTH, PIN_TIP_DEPTH)
            .with_name(AzString::from(coords(lat, lon)));
        out.push(MapOverlay::Marker(marker));
    }
    // The place the search found: its pin (a dropped pin has its own, above).
    if let Some(card) = s.flow.place.as_ref().filter(|c| c.pin.is_none() && s.flow.panel != Panel::Directions) {
        out.push(MapOverlay::Marker(
            MapMarker::create(PLACE_MARKER, at(card.at), place_icon(card.at))
                .with_anchor(PIN_HALF_WIDTH, PIN_TIP_DEPTH)
                .with_name(AzString::from(coords(card.at.0, card.at.1))),
        ));
    }
    if let Some(place) = plan.here {
        out.push(MapOverlay::Marker(
            MapMarker::create(HERE_MARKER, at(place), Dom::create_div().with_css(LOCATION_DOT))
                .with_anchor(8.0, 8.0)
                .with_name(label("azmaps-you-are-here")),
        ));
    }
    out.extend(drive_ui::overlays(s));
    out
}

/// The world at zoom 0 and 1, as OpenFreeMap serves it for the widget's own
/// layer (`scripts/fetch_map_seed_tiles.py` fetches them; data (c)
/// OpenStreetMap contributors, ODbL, in the OpenMapTiles schema, CC BY 4.0 -
/// the attribution line over the map credits them, `assets/seed/ATTRIBUTION.txt`
/// says so). Shipped so the map shows the world before its first download and
/// on a first start without a network; one set serves the light and the dark
/// look, a vector tile carries no colours.
static SEED_TILES: [(u8, u32, u32, &[u8]); 5] = [
    (0, 0, 0, include_bytes!("../assets/seed/0-0-0.pbf")),
    (1, 0, 0, include_bytes!("../assets/seed/1-0-0.pbf")),
    (1, 1, 0, include_bytes!("../assets/seed/1-1-0.pbf")),
    (1, 0, 1, include_bytes!("../assets/seed/1-0-1.pbf")),
    (1, 1, 1, include_bytes!("../assets/seed/1-1-1.pbf")),
];

/// What the map's tile fetches run with: the tiles kept in the data folder
/// (`maps/tiles/`, the widget's default cap) so a pan back or a restart shows
/// them without a download, and the shipped world tiles when the map shows the
/// server they came from. Without a data folder the tiles stay in memory.
fn map_setup(data_root: &std::path::Path, layer: &MapTileLayer, setup: MapSetup) -> MapSetup {
    let mut setup = setup;
    if !data_root.as_os_str().is_empty() {
        let folder = data_root.join("maps").join("tiles");
        setup = setup.with_disk_cache(AzString::from(folder.to_string_lossy().into_owned()), 0);
    }
    if layer.url_template == MapTileLayer::default().url_template {
        for &(z, x, y, bytes) in &SEED_TILES {
            setup = setup.with_seed_tile(MapTileId { z, x, y }, U8Vec::from(bytes.to_vec()));
        }
    }
    setup
}

/// The map is in the tree: its fetches run with [`map_setup`].
extern "C" fn on_map_mount(mut data: RefAny, _: CallbackInfo, setup: MapSetup) -> MapSetup {
    let Some((root, layer)) = data
        .downcast_ref::<MapState>()
        .map(|s| (s.data_root.clone(), s.layer.clone()))
    else {
        return setup;
    };
    map_setup(&root, &layer, setup)
}

/// The map: the whole window - the tiles and AzMaps' overlays on them
/// ([`map_overlays`]), the compass. The map draws the overlays in its own
/// view and moves them with every pan, pinch, turn and tilt: a pan rebuilds
/// nothing here.
fn map_area(s: &MapState, app: &RefAny, compass_top: f32) -> Dom {
    let map = MapWidget::create(s.layer.clone())
        .with_viewport(s.viewport)
        .with_overlays(MapOverlayVec::from_vec(map_overlays(s)))
        .with_on_viewport_changed(app.clone(), on_viewport_changed)
        .with_on_pin_tap(app.clone(), on_pin_tap)
        .with_on_marker_tap(app.clone(), on_marker_tap)
        .with_on_mount(app.clone(), on_map_mount)
        .dom()
        .with_marker(OptionString::Some(ids::MAP_VIEW));
    let mut area = Dom::create_div()
        .with_css(MAP_AREA)
        .with_id(ids::MAP)
        .with_child(map);

    if s.locating {
        area.add_child(Dom::create_geolocation_probe(GeolocationProbeConfig {
            high_accuracy: true,
            background: false,
            max_accuracy_m: 0.0,
            min_interval_ms: 0,
        }));
    }

    if let Some(heading) = s.heading() {
        let needle = format!(
            "width: 6px; height: 30px; display: flex; flex-direction: column; transform: \
             rotate({:.1}deg);",
            -heading,
        );
        area.add_child(
            Dom::create_div()
                .with_css(format!("{COMPASS_BADGE} top: {compass_top:.0}px;").as_str())
                .with_accessibility_name(t_args(
                    "azmaps-heading",
                    &[
                        ("direction", Arg::word(&format!("azmaps-direction-{}", cardinal(heading).to_ascii_lowercase()), cardinal(heading))),
                        ("degrees", Arg::from(format!("{heading:03.0}"))),
                    ],
                ))
                .with_child(
                    Dom::create_div()
                        .with_css(needle.as_str())
                        .with_child(Dom::create_div().with_css(NEEDLE_N))
                        .with_child(Dom::create_div().with_css(NEEDLE_S)),
                ),
        );
    }
    area
}

/// The map screen: the map, and what floats on it.
fn screen(s: &MapState, app: &RefAny, dark: bool, frame: &ui::Frame) -> Dom {
    let wide = frame.wide();
    // What a phone's sheet covers at the bottom (and the keyboard under it): the keys, the licence line and the notices stand above it.
    let above = if wide || s.drive.nav.is_some() { 0.0 } else { ui::sheet_height(s.sheet, frame) + frame.insets.lift() };
    let compass_top = if wide { frame.top() + 8.0 } else { frame.top() + frame.bar_height() + 8.0 + frame.chips_height() + 12.0 };
    let mut root = Dom::create_div().with_css(ROOT).with_child(map_area(s, app, compass_top));
    if let Some(strip) = ui::drag_strip(frame) {
        root.add_child(strip);
    }
    for part in ui::floating(s, app, frame) {
        root.add_child(part);
    }
    // The credit of the map as it is shown (see [`credit_parts`]), in two lines at most: a tap shows it all.
    let credits = credit_parts(s, dark).join(" \u{b7} ");
    let spot = if wide || s.drive.nav.is_some() {
        "position: absolute; right: 4px; bottom: 3px;".to_string()
    } else {
        format!("position: absolute; left: 6px; bottom: {:.0}px; max-width: 72%;", above + 4.0)
    };
    // A sheet drawn up to its full height hides the map but a strip under the search bar: the credit would stand over the bar
    // there, so it waits (with the keys) until the sheet comes down.
    if wide || s.drive.nav.is_some() || s.sheet != SheetDetent::Full {
        root.add_child(
            Dom::create_div()
                .with_css(format!("{spot} {ATTRIBUTION_LOOK}").as_str())
                .with_id(ids::MAP_CREDITS)
                .with_child(Dom::create_span_with_text(credits))
                .clickable("azmaps-credits", app.clone(), on_credits_tap),
        );
    }
    if s.location_denied {
        // The refusal of the location: the text, and the way back (a refused permission is not asked again).
        root.add_child(
            Dom::create_div()
                .with_css(format!("{} {NOTICE}", notice_spot(wide, 30.0 + above)))
                .with_child(Dom::create_span_with_text(label("azmaps-location-denied").as_str()))
                .with_child(
                    Dom::create_div().with_css(NOTICE_ACTION).with_child(
                        Button::create(label("azmaps-open-settings"))
                            .with_on_click(app.clone(), on_open_location_settings as ButtonOnClickCallbackType)
                            .dom()
                            .with_id(ids::OPEN_SETTINGS),
                    ),
                ),
        );
    } else if !s.notice.is_empty() {
        root.add_child(
            Dom::create_div()
                .with_css(format!("{} {NOTICE}", notice_spot(wide, 30.0 + above)))
                .with_child(Dom::create_span_with_text(s.notice.as_str())),
        );
    }
    // The navigation's banner and bar; else the indicator of an external position source.
    let banner = drive_ui::banner(s, app, dark);
    if banner.is_empty() {
        if let Some(indicator) = drive_ui::indicator_on_map(s, None) {
            root.add_child(indicator);
        }
    }
    for part in banner {
        root.add_child(part);
    }
    root
}

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    let started = std::time::Instant::now();
    // Reading the mode makes a light / dark switch rebuild the window (the
    // tiles' style follows it).
    let dark = matches!(info.get_mode(), DarkLightMode::Dark);
    let window = (info.get_window_width(), info.get_window_height());
    let app = data.clone();
    let Some(s) = data.downcast_ref::<MapState>() else {
        return Dom::create_body();
    };
    // The engine insets the window's root by the bars and the cutout: the root is what the layout has to lay out in, and what is left
    // of the system's room is the keyboard.
    let raw = Insets::of(&info);
    let size = raw.root_size(window);
    s.size.set(size);
    // `get_accessibility_preferences` declares that this layout depends on the user's settings: it runs again when the text size changes.
    let text_scale = info.get_accessibility_preferences().text_scale.into_option().unwrap_or(1.0);
    // The composition (the panel or the sheet) and the settings page's form are chosen through the engine's threshold queries: it records them,
    // builds the window again when a resize flips one and only reflows it otherwise (a width read raw is no dependency it can see).
    let wide = !info.window_width_less_than(flow::WIDE_WIDTH);
    let narrow = info.window_width_less_than(azul_appkit::look::NARROW_WIDTH);
    let frame = ui::Frame { size, insets: raw.inside_root(), title: kit::title_insets(&info), text_scale, wide, narrow };
    s.frame.set(Some(frame));
    let content = if kit::settings_open(&s.kit) {
        // azlin-appkit's settings page: Appearance, Data, Shortcuts, About.
        Dom::create_div()
            .with_css(COLUMN)
            .with_child(kit::title_row(SPEC.name))
            .with_child(kit::settings_page(
                &s.kit,
                vec![
                    drive_ui::location_section(&s, &app, None),
                    drive_ui::routing_tiles_section(&s, &app),
                    offline_ui::section(&s, &app),
                    lists_ui::places_section(&s, &app),
                    credits_section(&s, dark),
                ],
            ))
    } else {
        screen(&s, &app, dark, &frame)
    };
    let column = Dom::create_div().with_css(COLUMN).with_child(content);
    // The scope as the window's body: no UA margin, the full window height.
    let body = ShellThemeScope::create(column)
        .with_accent(ShellThemeAccent::Leaf)
        .body()
        .with_accessibility_name(label("azmaps-window"))
        .with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), app, on_key);
    if s.stats {
        let n = s.layouts.get() + 1;
        s.layouts.set(n);
        println!("AZMAPS_LAYOUT {n} {}", started.elapsed().as_micros());
    }
    body
}

// ==== Callbacks ====

/// Runs `f` on the map's state; the window is rebuilt afterwards.
fn with_map(data: &mut RefAny, f: impl FnOnce(&mut MapState)) -> Update {
    match data.downcast_mut::<MapState>() {
        Some(mut s) => {
            f(&mut s);
            Update::RefreshDom
        }
        None => Update::DoNothing,
    }
}

/// The pins changed: announced, and written to the pins file on a Thread
/// (one write at a time; a change during a write is written after it).
fn save_pins(state_ref: &RefAny, info: &mut CallbackInfo) {
    let mut data = state_ref.clone();
    let job = {
        let Some(mut s) = data.downcast_mut::<MapState>() else {
            return;
        };
        println!("AZMAPS_PINS {}", s.pins.len());
        if s.saving {
            s.save_pending = true;
            return;
        }
        s.saving = true;
        s.save_pending = false;
        (
            s.data_root.clone(),
            FileJob::Put {
                key: s.pins_key.clone(),
                bytes: pins_to_json(&s.pins).into_bytes(),
            },
        )
    };
    kit::spawn_file_jobs(info, &job.0, vec![job.1], state_ref.clone(), TAG_SAVE, on_files_done);
}

extern "C" fn on_files_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = kit::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let mut again = false;
    let update = with_map(&mut app, |s| match reply.tag {
        TAG_LOAD => {
            for outcome in reply.outcomes {
                match outcome {
                    FileOutcome::Got { result: Ok(Some(bytes)), .. } => {
                        match pins_from_json(&String::from_utf8_lossy(&bytes)) {
                            Ok(mut loaded) => {
                                // Pins dropped before the file arrived stay, after it.
                                loaded.append(&mut s.pins);
                                s.pins = loaded;
                                // Indexes moved: no card stays open on another place.
                                s.selected = None;
                                s.flow.pin_removed(None);
                                s.cap_pins();
                                println!("AZMAPS_PINS_LOADED {}", s.pins.len());
                            }
                            Err(why) => {
                                println!("AZMAPS_PINS_ERROR {why}");
                                s.notice = t_args("azmaps-pins-unreadable", &[("why", Arg::from(why.to_string()))]);
                            }
                        }
                    }
                    FileOutcome::Got { result: Ok(None), .. } => println!("AZMAPS_PINS_LOADED 0"),
                    other => {
                        let why = other.error().unwrap_or_default();
                        println!("AZMAPS_PINS_ERROR {why}");
                        s.notice = t_args("azmaps-pins-unreadable", &[("why", Arg::from(why.to_string()))]);
                    }
                }
            }
        }
        _ => {
            s.saving = false;
            match reply.outcomes.iter().find_map(FileOutcome::error) {
                None => {
                    println!("AZMAPS_PINS_SAVED {}", s.pins.len());
                    s.notice.clear();
                }
                Some(why) => {
                    println!("AZMAPS_PINS_ERROR {why}");
                    s.notice = t_args("azmaps-pins-unsaved", &[("why", Arg::from(why.to_string()))]);
                }
            }
            again = s.save_pending;
        }
    });
    if again {
        save_pins(&app, &mut info);
    }
    update
}

/// The map was panned / zoomed / turned by the user. It moves its tiles and
/// AzMaps' overlays itself, in its own view: AzMaps only keeps the viewport
/// (announced, and saved once it rests). Nothing is rebuilt for a step of a
/// drag or a pinch.
extern "C" fn on_viewport_changed(mut data: RefAny, _info: CallbackInfo, vp: MapViewport) -> Update {
    let started = std::time::Instant::now();
    let Some(mut s) = data.downcast_mut::<MapState>() else {
        return Update::DoNothing;
    };
    let (lat, lon) = (s.viewport.centre_lat_deg, s.viewport.centre_lon_deg);
    if (vp.centre_lat_deg, vp.centre_lon_deg) != (lat, lon) {
        // Looking around: the next fix does not pull the map back.
        s.follow = false;
    }
    s.viewport = vp;
    s.moved();
    if s.stats {
        println!("AZMAPS_PAN map {}", started.elapsed().as_micros());
    }
    Update::DoNothing
}

/// A tap on the map drops a pin and shows it as a place - unless a place is open: then the tap
/// closes it, as a tap outside a card does. While the way is shown a tap drops a pin and leaves the way alone.
extern "C" fn on_pin_tap(mut data: RefAny, mut info: CallbackInfo, coord: MapLatLon) -> Update {
    let mut dropped = false;
    let update = with_map(&mut data, |s| {
        if s.flow.panel == Panel::Place {
            s.selected = None;
            s.flow.clear();
            s.travel.to.clear();
            s.travel.to_pick = None;
            return;
        }
        s.pins.push((coord.lat_deg, coord.lon_deg));
        s.cap_pins();
        dropped = true;
        if s.flow.panel == Panel::Browse {
            let last = s.pins.len() - 1;
            s.open_pin(last);
        }
    });
    if dropped {
        save_pins(&data, &mut info);
    }
    update
}

/// The pin of a `PinRef` callback: the app and the place's index.
fn pin_of(data: &mut RefAny) -> Option<(RefAny, usize)> {
    data.downcast_ref::<PinRef>().map(|p| (p.app.clone(), p.index))
}

/// A recent place's row: the map shows it and its view opens.
extern "C" fn on_place_row(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, index)) = pin_of(&mut data) else {
        return Update::DoNothing;
    };
    let mut opened = None;
    let update = with_map(&mut app, |s| {
        if let Some(at) = s.pins.get(index).copied() {
            s.open_pin(index);
            let zoom = s.viewport.zoom.max(PICKED_PLACE_ZOOM);
            s.show_place_at(at, zoom);
            opened = Some(at);
        }
    });
    // The card shows the place's address once the search knows it.
    if let Some(at) = opened {
        lists_ui::ask_address(&app, &mut info, at);
    }
    update
}

/// A tap on a marker: a pin opens its view, or closes it when it is open; the searched place's pin
/// shows its view again; the travel line's ends and where you are do nothing.
extern "C" fn on_marker_tap(mut data: RefAny, mut info: CallbackInfo, id: u64) -> Update {
    if id == PLACE_MARKER {
        return with_map(&mut data, |s| {
            if s.flow.place.is_some() && s.flow.panel == Panel::Browse {
                s.flow.panel = Panel::Place;
            }
        });
    }
    let Some(index) = pin_of_marker(id) else {
        return Update::DoNothing;
    };
    let mut opened = None;
    let update = with_map(&mut data, |s| {
        if s.selected == Some(index) && s.flow.panel == Panel::Place {
            s.selected = None;
            s.flow.clear();
        } else if index < s.pins.len() {
            s.open_pin(index);
            opened = s.pins.get(index).copied();
        }
    });
    if let Some(at) = opened {
        lists_ui::ask_address(&data, &mut info, at);
    }
    update
}

extern "C" fn on_clear_pins(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let update = with_map(&mut data, |s| {
        s.pins.clear();
        s.selected = None;
        s.flow.pin_removed(None);
    });
    save_pins(&data, &mut info);
    update
}

/// The field of a `FieldRef` callback: the app and which end.
fn field_of(data: &mut RefAny) -> Option<(RefAny, End)> {
    data.downcast_ref::<FieldRef>().map(|f| (f.app.clone(), f.end))
}

/// A travel field typed in. The keystroke is the field's own edit: the window
/// is not rebuilt for it (that cost a full layout and repaint per key). The
/// text is kept, and once the typing rests the timer tick hands it to the
/// typeahead (`MapState::typeahead`).
extern "C" fn on_travel_text(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let mut keep = OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    };
    let Some((mut app, end)) = field_of(&mut data) else {
        return keep;
    };
    // A text longer than the search takes (a pasted page) is refused with a notice; the field keeps what it had.
    if !geocode::query_fits(state.get_text().as_str()) {
        println!("AZMAPS_LIMIT search {}", geocode::MAX_QUERY_CHARS);
        if let Some(mut s) = app.downcast_mut::<MapState>() {
            let max = Arg::from(geocode::MAX_QUERY_CHARS as i64);
            s.toast = (t_args("azmaps-search-too-long", &[("max", max)]), TOAST_TICKS);
        }
        return OnTextInputReturn {
            update: Update::RefreshDom,
            valid: TextInputValid::No,
        };
    }
    if let Some(mut s) = app.downcast_mut::<MapState>() {
        *s.travel.text_mut(end) = state.get_text().as_str().to_string();
        s.typed = Some((end, std::time::Instant::now()));
        s.suggestions_closed = None;
        // Typing in the search leaves the place that is open: what it finds comes in the search view (one rebuild for the
        // first key, none for the rest).
        if end == End::To && s.flow.panel == Panel::Place {
            s.flow.clear();
            s.selected = None;
            keep.update = Update::RefreshDom;
        }
    }
    keep
}

/// The keys of a travel field with the typeahead's list open: Down and Up
/// move the highlight, Return picks the highlighted place, Escape closes the
/// list. Return before the search answered picks its first place once it
/// does.
extern "C" fn on_travel_key(
    mut data: RefAny,
    mut info: CallbackInfo,
    _state: TextInputState,
) -> OnTextInputReturn {
    let keep = |update| OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    };
    let Some((mut app, end)) = field_of(&mut data) else {
        return keep(Update::DoNothing);
    };
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let mut picked = false;
    let update = {
        let Some(mut s) = app.downcast_mut::<MapState>() else {
            return keep(Update::DoNothing);
        };
        let rows = s
            .suggestions
            .as_ref()
            .filter(|l| l.end == end)
            .map_or(0, |l| l.list.len());
        match key {
            Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter) if rows > 0 => {
                let index = s.suggestions.as_ref().map_or(0, |l| l.highlighted);
                picked = s.pick(index);
                Update::RefreshDom
            }
            Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter)
                if s.typed.is_some_and(|(typed, _)| typed == end) =>
            {
                s.pick_first = Some(end);
                Update::DoNothing
            }
            Some(VirtualKeyCode::Down | VirtualKeyCode::Up) if rows > 0 => {
                if let Some(list) = s.suggestions.as_mut() {
                    list.highlighted = if matches!(key, Some(VirtualKeyCode::Down)) {
                        (list.highlighted + 1).min(rows - 1)
                    } else {
                        list.highlighted.saturating_sub(1)
                    };
                }
                Update::RefreshDom
            }
            Some(VirtualKeyCode::Escape) if s.suggestions.is_some() => {
                s.suggestions_closed = s.suggestions.as_ref().map(|list| (list.end, list.query.clone()));
                s.suggestions = None;
                // the key is claimed: a Back that closed the list does not leave the app as well
                info.prevent_default();
                Update::RefreshDom
            }
            // No list open: the field lets go of the focus (the keyboard goes) and the key is claimed; the next Back steps out of the
            // search itself (`flow::back_step`), which a focused field would keep from hearing it.
            Some(VirtualKeyCode::Escape) => {
                info.clear_focus();
                info.prevent_default();
                Update::DoNothing
            }
            _ => Update::DoNothing,
        }
    };
    if picked {
        adopt_field_texts(&mut info);
        ask_route(&app, &mut info);
    }
    keep(update)
}

/// The app wrote the travel fields' texts itself (a picked place, a swap): the
/// rebuild's texts replace what the fields hold, edits included.
fn adopt_field_texts(info: &mut CallbackInfo) {
    let revision = info.get_document_text_revision();
    info.mark_text_revision_synced(revision);
}

/// A suggestion's row clicked: its place is picked for its field.
extern "C" fn on_suggestion(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, index)) = data
        .downcast_ref::<SuggestionRef>()
        .map(|r| (r.app.clone(), r.index))
    else {
        return Update::DoNothing;
    };
    let picked = app
        .downcast_mut::<MapState>()
        .is_some_and(|mut s| s.pick(index));
    if !picked {
        return Update::DoNothing;
    }
    adopt_field_texts(&mut info);
    ask_route(&app, &mut info);
    Update::RefreshDom
}

/// The geocoder worker answered: its suggestions show when they answer the
/// newest search for the text the field still holds, and are dropped
/// otherwise. A field whose text stopped naming a place loses its route
/// here too.
extern "C" fn on_search_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some((id, end, query, list, compute_ms, complete, offline)) = msg.downcast_mut::<SearchReply>().map(|mut r| {
        (
            r.id,
            r.end,
            std::mem::take(&mut r.query),
            std::mem::take(&mut r.suggestions),
            r.compute_ms,
            r.complete,
            r.offline,
        )
    }) else {
        return Update::DoNothing;
    };
    let picked = {
        let Some(mut s) = app.downcast_mut::<MapState>() else {
            return Update::DoNothing;
        };
        if s.search_latest.load(Ordering::Acquire) != id || s.travel.text(end).trim() != query {
            return Update::DoNothing;
        }
        // the person closed the list of this very text: a late answer for it does not open it again
        if model::is_answer_for_a_closed_list(s.suggestions_closed.as_ref(), end, &query) {
            return Update::DoNothing;
        }
        // Nothing known without the network yet: the list waits for the online search.
        if !complete && list.is_empty() {
            return Update::DoNothing;
        }
        println!("AZMAPS_SUGGEST {} {} {compute_ms:.3}", end.key(), list.len());
        let stage = if offline {
            "offline"
        } else if complete && s.services.transit.is_some() {
            "online"
        } else {
            "local"
        };
        println!("AZMAPS_SUGGEST_SOURCE {} {} {stage}", end.key(), list.len());
        let pick_now = s.pick_first == Some(end) && !list.is_empty();
        // The results are what the sheet of a phone shows now: at its peek it would show two rows of them.
        if !list.is_empty() && matches!(s.sheet, SheetDetent::Collapsed | SheetDetent::Peek) {
            s.sheet = SheetDetent::Half;
        }
        s.suggestions = Some(Suggestions {
            end,
            query,
            list,
            highlighted: 0,
            offline,
        });
        s.announce_travel();
        pick_now && s.pick(0)
    };
    if picked {
        adopt_field_texts(&mut info);
    }
    ask_route(&app, &mut info);
    Update::RefreshDom
}

/// The microphone beside the travel fields: the destination is spoken, heard on a worker
/// (azul's speech recognition blocks), and searched like typed text.
extern "C" fn on_speak_destination(app: RefAny, mut info: CallbackInfo) -> Update {
    let request = voice::ListenRequest {
        language: azul_appkit::l10n::locale().chars().take(2).collect(),
        on_done: on_heard,
    };
    println!("AZMAPS_LISTENING");
    info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(request), app, voice::listen_worker));
    Update::DoNothing
}

/// The destination was heard: it is the destination's text, searched once the "typing" rests.
extern "C" fn on_heard(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(heard) = msg.downcast_ref::<voice::Heard>().map(|h| h.clone()) else {
        return Update::DoNothing;
    };
    let update = with_map(&mut app, |s| match &heard.text {
        Some(text) => {
            println!("AZMAPS_HEARD {text}");
            s.travel.to = text.clone();
            s.travel.to_pick = None;
            s.typed = Some((End::To, std::time::Instant::now()));
        }
        None => {
            println!("AZMAPS_NOT_HEARD {}", heard.why);
            s.notice = heard.why.clone();
        }
    });
    adopt_field_texts(&mut info);
    update
}

extern "C" fn on_travel_swap(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let update = with_map(&mut data, |s| {
        // An empty start is "where you are": swapped, it is written out.
        if s.travel.from.trim().is_empty() {
            if let Some((lat, lon)) = s.last_fix {
                s.travel.from = place_text(lat, lon);
            }
        }
        std::mem::swap(&mut s.travel.from, &mut s.travel.to);
        std::mem::swap(&mut s.travel.from_pick, &mut s.travel.to_pick);
        s.suggestions = None;
        s.announce_travel();
    });
    adopt_field_texts(&mut info);
    ask_route(&data, &mut info);
    update
}

extern "C" fn on_travel_mode(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, mode)) = data.downcast_ref::<ModeRef>().map(|m| (m.app.clone(), m.mode))
    else {
        return Update::DoNothing;
    };
    let update = with_map(&mut app, |s| {
        s.travel.mode = mode;
        s.announce_travel();
    });
    ask_route(&app, &mut info);
    update
}

extern "C" fn on_zoom_in(mut data: RefAny, _info: CallbackInfo) -> Update {
    with_map(&mut data, |s| s.zoom_by(1.0))
}

extern "C" fn on_zoom_out(mut data: RefAny, _info: CallbackInfo) -> Update {
    with_map(&mut data, |s| s.zoom_by(-1.0))
}

/// The toast's "Open settings": the system's page of AzMaps' location permission, where a refusal is turned back (a refused
/// permission is not asked again). A system with no such page (Linux) gets the text that says where to look instead of a
/// button that does nothing.
extern "C" fn on_open_location_settings(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if matches!(info.open_app_settings(Capability::Geolocation), SettingsOpened::Opened) {
        return Update::DoNothing;
    }
    with_map(&mut data, |s| {
        s.location_denied = false;
        s.notice = t_args("azmaps-settings-unsupported", &[]);
    })
}

extern "C" fn on_locate(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let fix = info
        .get_location_fix()
        .into_option()
        .map(|f| (f.latitude_deg, f.longitude_deg));
    let update = with_map(&mut data, |s| {
        s.toggle_locate();
        s.last_fix = fix;
        if let (true, Some((lat, lon))) = (s.locating, fix) {
            s.centre_on(lat, lon);
        }
    });
    // An empty start is where you are: a new fix is a new route.
    ask_route(&data, &mut info);
    update
}

/// The kit's handle, out of the app's state.
fn kit_of(data: &mut RefAny) -> Option<RefAny> {
    data.downcast_ref::<MapState>().map(|s| s.kit.clone())
}

/// The credits of the map as it is shown, one per source: the tiles' data (the layer's own line), the style on show (the layer's line
/// names both halves of a style that follows the window's mode) and the routing server's while routes are asked of it.
fn credit_parts(s: &MapState, dark: bool) -> Vec<String> {
    let mut parts = vec![MapTileLayer::default().attribution.as_str().to_string()];
    let style = s.layer.theme.credit(if dark { DarkLightMode::Dark } else { DarkLightMode::Light });
    if !style.as_str().is_empty() {
        parts.push(style.as_str().to_string());
    }
    if s.routing.is_none() && s.online.is_some() {
        parts.push(label("azmaps-routing-credit").as_str().to_string());
    }
    parts
}

/// The Credits page of the settings: every source of the map in full, one line each (the line on the map shows two lines of them at most).
fn credits_section(s: &MapState, dark: bool) -> kit::AppSection {
    let mut content = Dom::create_div().with_css(COLUMN);
    for part in credit_parts(s, dark) {
        content.add_child(kit::note(part.as_str()));
    }
    if s.online.is_some() {
        content.add_child(kit::note(geocode::source_credit(&SuggestionSource::Transitous).as_str()));
    }
    kit::AppSection {
        category: APP_CATEGORIES.iter().position(|c| *c == CREDITS_CATEGORY).unwrap_or(0),
        title: t_args("azmaps-credits-title", &[]),
        content,
    }
}

/// The credit line on the map: the settings page at the Credits category, where every source stands in full.
extern "C" fn on_credits_tap(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(kit_ref) = kit_of(&mut data) {
        kit::open_settings(&kit_ref, Some(CREDITS_CATEGORY));
    }
    Update::RefreshDom
}

/// The gear: azlin-appkit's settings page.
extern "C" fn on_settings_open(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(kit_ref) = kit_of(&mut data) {
        kit::open_settings(&kit_ref, None);
    }
    Update::RefreshDom
}

/// Whether the keyboard focus is in a travel field (or inside one): its
/// arrows and its `-` are the field's, not the map's.
fn typing(info: &CallbackInfo) -> bool {
    let Some(focus) = info.get_focused_node().into_option() else {
        return false;
    };
    let fields: Vec<usize> = [ids::TRAVEL_FROM, ids::TRAVEL_TO, ids::SEARCH]
        .into_iter()
        .map(|id| info.get_node_id_by_id_attribute(DomId { inner: 0 }, id).inner)
        .filter(|node| *node != 0)
        .collect();
    let mut node = Some(focus);
    for _ in 0..4 {
        let Some(n) = node else {
            break;
        };
        if n.dom.inner == 0 && fields.contains(&n.node.inner) {
            return true;
        }
        node = info.get_parent(n).into_option();
    }
    false
}

/// The kit's keys first (Mod+, settings, F1 shortcuts, Escape closes them);
/// then the arrows pan and + / - zoom.
extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(kit_ref) = kit_of(&mut data) {
        if let Some(update) = kit::handle_key(&kit_ref, &mut info) {
            return update;
        }
        if kit::settings_open(&kit_ref) {
            return Update::DoNothing;
        }
    }
    if typing(&info) {
        return Update::DoNothing;
    }
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    // Escape - and the system's Back, which arrives as one - steps back one thing at a time: the way goes to its place, the place to
    // the search, the search's text and results go, a sheet drawn up comes down (the styles' popover closes itself). A step claims the
    // key (`prevent_default`); a Back nothing claims leaves the app.
    if key == Some(VirtualKeyCode::Escape) {
        let step = data.downcast_ref::<MapState>().map_or(flow::BackStep::Leave, |s| s.back_step());
        if step == flow::BackStep::Leave {
            return Update::DoNothing;
        }
        info.prevent_default();
        let update = with_map(&mut data, |s| s.step_back(step));
        adopt_field_texts(&mut info);
        return update;
    }
    let step: fn(&mut MapState) = match key {
        Some(VirtualKeyCode::Left) => |s: &mut MapState| s.pan(-1.0, 0.0),
        Some(VirtualKeyCode::Right) => |s: &mut MapState| s.pan(1.0, 0.0),
        Some(VirtualKeyCode::Up) => |s: &mut MapState| s.pan(0.0, -1.0),
        Some(VirtualKeyCode::Down) => |s: &mut MapState| s.pan(0.0, 1.0),
        Some(VirtualKeyCode::Plus | VirtualKeyCode::Equals | VirtualKeyCode::NumpadAdd) => {
            |s: &mut MapState| s.zoom_by(1.0)
        }
        Some(VirtualKeyCode::Minus | VirtualKeyCode::NumpadSubtract) => {
            |s: &mut MapState| s.zoom_by(-1.0)
        }
        _ => return Update::DoNothing,
    };
    info.prevent_default();
    with_map(&mut data, step)
}

/// The sensors and the location every [`TICK_MS`]; the viewport is kept in
/// settings.json once it has rested `VIEW_SAVE_IDLE_TICKS` ticks. The window
/// is rebuilt only for what shows: the compass when the heading turned by a
/// degree, a new location fix.
extern "C" fn tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let mag = info
        .callback_info
        .get_sensor_reading(SensorKind::Magnetometer)
        .into_option();
    let fix = info.callback_info.get_location_fix().into_option();
    // Asked and refused, or restricted by a policy: told on the screen (below), not only by the key's icon.
    let permission = info.callback_info.get_permission_status(Capability::Geolocation);
    let location_asking = matches!(permission, PermissionState::Requested);
    let location_refused = matches!(permission, PermissionState::Denied | PermissionState::Restricted);
    let mut changed = false;
    let mut moved_fix = false;
    let mut travel_changed = false;
    let mut search = None;
    let mut keep_view = None;
    if let Some(mut s) = data.downcast_mut::<MapState>() {
        // The person allowed the location in the settings and came back: the toast that sent them there is done.
        if s.location_denied && !location_refused {
            s.location_denied = false;
            changed = true;
        }
        // The typeahead: the field's text, once the typing rested.
        if let Some((end, at)) = s.typed {
            if at.elapsed().as_millis() >= TYPEAHEAD_REST_MS {
                s.typed = None;
                let (request, end_changed) = s.typeahead(end);
                search = request;
                travel_changed = end_changed;
                changed |= end_changed;
            }
        }
        if let Some(r) = mag {
            // The compass shows whole degrees: a reading that moves the
            // needle by less is no reason to rebuild the window (every
            // reading used to be).
            let shown = s.heading().map(|h| h.round() as i32);
            if s.has_mag {
                s.mag_x = s.mag_x * 0.8 + r.x * 0.2;
                s.mag_y = s.mag_y * 0.8 + r.y * 0.2;
            } else {
                s.mag_x = r.x;
                s.mag_y = r.y;
                s.has_mag = true;
            }
            changed |= s.heading().map(|h| h.round() as i32) != shown;
        }
        // The platform's location; an external receiver's fixes come through its worker.
        if s.locating && s.drive.source == azul_routing::gnss::Source::Platform {
            match fix {
                Some(f) => {
                    let here = (f.latitude_deg, f.longitude_deg);
                    if s.last_fix != Some(here) {
                        s.last_fix = Some(here);
                        if s.follow || s.drive.nav.is_some() {
                            s.centre_on(here.0, here.1);
                        }
                        changed = true;
                        moved_fix = true;
                    }
                    s.locate_ticks = 0;
                }
                None => match location::locate_wait(s.locate_ticks, location_refused, location_asking) {
                    location::LocateWait::Wait(ticks) => s.locate_ticks = ticks,
                    location::LocateWait::GiveUp => {
                        s.locating = false;
                        s.locate_failed = true;
                        if location_refused {
                            // The system will not ask again by itself: the person turns it on in the settings, and the
                            // toast has the button that opens them.
                            s.location_denied = true;
                        }
                        changed = true;
                    }
                },
            }
        }
        // The notice that a link was copied goes after its ticks.
        if s.toast.1 > 0 {
            s.toast.1 -= 1;
            if s.toast.1 == 0 {
                s.toast.0.clear();
                changed = true;
            }
        }
        if s.view_dirty {
            s.view_idle_ticks = s.view_idle_ticks.saturating_add(1);
            if s.view_idle_ticks >= VIEW_SAVE_IDLE_TICKS {
                s.view_dirty = false;
                keep_view = Some((
                    s.kit.clone(),
                    view_value(s.viewport.centre_lat_deg, s.viewport.centre_lon_deg, s.viewport.zoom),
                ));
            }
        }
    }
    if let Some((kit_ref, value)) = keep_view {
        kit::set_value(&kit_ref, &mut info.callback_info, VIEW_KEY, &value);
    }
    if let Some(request) = search {
        info.callback_info.add_thread(
            ThreadId::unique(),
            Thread::create(RefAny::new(request), data.clone(), geocode::search_worker),
        );
    }
    if moved_fix || travel_changed {
        // An empty start is where you are: it moved, so did the route. Or a
        // travel field's text came to name a place, or stopped naming one.
        ask_route(&data, &mut info.callback_info);
    }
    // The navigation, once a second; the lists changed since the last tick are written.
    let platform = fix.map(|f| (f.latitude_deg, f.longitude_deg, f.accuracy_m, f.heading_deg, f.speed_mps));
    changed |= drive_ui::tick(&data, &mut info.callback_info, platform);
    lists_ui::save_dirty(&data, &mut info.callback_info);
    TimerCallbackReturn {
        should_terminate: TerminateTimer::Continue,
        should_update: if changed {
            Update::RefreshDom
        } else {
            Update::DoNothing
        },
    }
}

/// The window exists: the `--shot` timer, the sensor tick, the pins file.
extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some((kit_ref, root, key)) = data
        .downcast_ref::<MapState>()
        .map(|s| (s.kit.clone(), s.data_root.clone(), s.pins_key.clone()))
    else {
        return Update::DoNothing;
    };
    kit::on_window_created(&kit_ref, &mut info);
    // What the system asks AzMaps to open ("Open with", a geo: link): ONE handler, whichever the platform
    info.set_open_handler(app.clone(), on_open);
    info.add_timer(
        TimerId::unique(),
        Timer::create(app.clone(), tick, info.get_system_time_fn())
            .with_interval(Duration::System(SystemTimeDiff::from_millis(TICK_MS))),
    );
    kit::spawn_file_jobs(&mut info, &root, vec![FileJob::Get { key }], app.clone(), TAG_LOAD, on_files_done);
    lists_ui::load(&app, &mut info);
    drive_ui::start_source(&app, &mut info);
    Update::DoNothing
}

/// How far in the map goes to a place a link or a text names: a street.
const OPENED_PLACE_ZOOM: f32 = 15.0;

/// The reason the system's share sheet did not come up, or `None` when it did (the status is never silent).
pub(crate) fn share_refusal(status: &ShareStatus) -> Option<String> {
    match status {
        ShareStatus::Shown => None,
        ShareStatus::Unsupported(why) | ShareStatus::Failed(why) | ShareStatus::Refused(why) => Some(why.as_str().to_string()),
    }
}

/// What the system asks AzMaps to open: a place file ("Open with": GPX, KML, KMZ, GeoJSON), a `geo:` link, a text sent to the app. Each item is
/// one [`model::Opened`]: a place opens its card and the map goes there, a name is searched, a file is imported into the saved lists (its
/// working copy, within the size cap), and what is none of these is said in a notice, never dropped silently.
extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(request) = info.get_open_request().into_option() else {
        return Update::DoNothing;
    };
    println!("AZMAPS_OPEN request {} item(s), launched_app {}", request.items.as_ref().len(), request.launched_app);
    let mut update = Update::DoNothing;
    for item in request.items.as_ref() {
        let kind = match item.kind {
            OpenedKind::File => model::OpenKind::File,
            OpenedKind::Url => model::OpenKind::Url,
            OpenedKind::Text => model::OpenKind::Text,
        };
        // A file the engine could not copy says why: its words are the notice.
        let copy_failed = item.error.clone().into_option().map(|why| why.as_str().to_string());
        let opened = match (kind, copy_failed) {
            (model::OpenKind::File, Some(why)) => {
                println!("AZMAPS_OPEN refused {why}");
                update = with_map(&mut data, |s| s.toast = (why, TOAST_TICKS));
                continue;
            }
            _ => model::opened_as(kind, item.text.as_str(), item.path.clone().into_option().as_ref().map(|p| p.as_str())),
        };
        update = open_one(&mut data, &mut info, opened);
    }
    update
}

/// One item of an open request, done.
fn open_one(data: &mut RefAny, info: &mut CallbackInfo, opened: model::Opened) -> Update {
    match opened {
        model::Opened::Place { at, label } => with_map(data, |s| {
            println!("AZMAPS_OPEN place {:.5} {:.5}", at.0, at.1);
            s.open_place(PlaceCard { name: label.unwrap_or_default(), kind: "", at, pin: None });
            s.show_place_at(at, OPENED_PLACE_ZOOM);
        }),
        model::Opened::Search(name) => {
            let update = with_map(data, |s| {
                println!("AZMAPS_OPEN search {name}");
                s.search_text(&name);
            });
            adopt_field_texts(info);
            update
        }
        model::Opened::File(path) => {
            println!("AZMAPS_OPEN file {path}");
            lists_ui::import_from(data, info, Some(PathBuf::from(path)), None);
            Update::RefreshDom
        }
        model::Opened::Refused(why) => with_map(data, |s| {
            println!("AZMAPS_OPEN refused {why:?}");
            let max = Arg::from(geocode::MAX_QUERY_CHARS as i64);
            s.toast = (t_args(why.key(), &[("max", max)]), TOAST_TICKS);
        }),
    }
}

// ==== Entry ====

/// The map's tile layer: the widget's own, on `template`'s server when one is named
/// ([`args::tile_template`]).
fn tile_layer(template: Option<String>) -> MapTileLayer {
    let mut layer = MapTileLayer::default();
    if let Some(template) = template {
        layer.url_template = AzString::from(template);
    }
    layer
}

pub fn start() {
    let stats_env =
        std::env::var("AZMAPS_STATS").is_ok_and(|v| !v.trim().is_empty() && v.trim() != "0");
    let args = match args::parse(std::env::args().skip(1), stats_env) {
        Ok(a) if a.help => {
            println!("{}", args::usage());
            std::process::exit(0);
        }
        Ok(a) => a,
        Err(why) => {
            eprintln!("{why}");
            std::process::exit(2);
        }
    };
    if args.stats {
        // The map widget's own switch: its counters and its tile worker's. It counts in a library for developers; the library that ships
        // says at the start that it has no such switch. Set before the app starts a single thread.
        let others = std::env::var("AZ_DEV").unwrap_or_default();
        std::env::set_var("AZ_DEV", format!("{others} map-stats"));
    }
    let kit_ref = kit::create_kit(SPEC, ABOUT, &SHORTCUTS, &APP_CATEGORIES, args.kit.clone());
    // The words first: everything from here is said in the language chosen (Settings,
    // `--language`; the system's otherwise).
    let mut config = kit::app_config(&kit_ref);
    let _words = crate::l10n::register(&mut config);
    let mut kit_now = kit_ref.clone();
    let language = kit_now.downcast_ref::<kit::Kit>().map(|k| k.language());
    let _language = language
        .filter(|l| *l != azul_appkit::args::LanguagePref::System)
        .map(|language| azul_appkit::l10n::set_locale(language.tag()));
    let (data_root, pins_key, kept, sidebar_open, style) = {
        let mut k = kit_ref.clone();
        let read = match k.downcast_ref::<kit::Kit>() {
            Some(k) => (
                k.data_root.clone(),
                k.key(PINS_FILE),
                k.settings.get(VIEW_KEY).and_then(parse_view),
                // Open until the user folds the panel away (a phone upright has the sheet instead: this is
                // the panel of a desktop, a tablet, a phone on its side).
                !matches!(k.settings.get(SIDEBAR_KEY), Some("closed")),
                flow::style_index(k.settings.get(flow::STYLE_KEY)),
            ),
            None => (PathBuf::new(), String::new(), None, true, 0),
        };
        read
    };
    // The tile server: `--tiles`, `AZMAPS_TILES`, the shared config's `endpoints.tiles` (the
    // file the kit read; none for a `--shot` run), else the widget's own.
    let shared_tiles = {
        let mut k = kit_ref.clone();
        let found = k
            .downcast_ref::<kit::Kit>()
            .and_then(|k| k.config_path.clone());
        found
    }
    .and_then(|path| azul_appkit::shared_endpoint::in_file(&path, "tiles"));
    let tiles = args::tile_template(
        args.tiles.as_deref(),
        std::env::var(args::TILES_VAR).ok().as_deref(),
        shared_tiles.as_deref(),
    );
    // The routing tiles: `--routing`, `AZMAPS_ROUTING`, the shared config's `endpoints.routing`;
    // without them a route is the straight-line estimate. Downloads are cached in the data
    // folder (`maps/routing/`).
    let shared_routing = {
        let mut k = kit_ref.clone();
        let found = k
            .downcast_ref::<kit::Kit>()
            .and_then(|k| k.config_path.clone());
        found
    }
    .and_then(|path| azul_appkit::shared_endpoint::in_file(&path, "routing"));
    let routing_template = args::tile_template(
        args.routing.as_deref(),
        std::env::var(args::ROUTING_VAR).ok().as_deref(),
        shared_routing.as_deref(),
    );
    if let Some(template) = &routing_template {
        println!("AZMAPS_ROUTING {template}");
    }
    // Settings > Navigation > Routing tiles: how long downloaded roads are kept.
    let keep_days = {
        let mut k = kit_ref.clone();
        let found = k
            .downcast_ref::<kit::Kit>()
            .and_then(|k| k.settings.get(azul_routing::source::SETTINGS_KEY).map(str::to_string));
        found
    };
    // Which certificates count: the clients below are made before the app is, so they take it from its config.
    let roots = kit::roots_of_config(&config);
    let routing = routing_template.map(|t| {
        route::routing_source_keeping(&t, &data_root.join("maps").join("routing"), keep_days.as_deref(), &roots)
    });
    // Without routing tiles a route is asked of the routing server (FOSSGIS's
    // public Valhalla unless `--routing-online` / AZMAPS_ROUTING_ONLINE names
    // another or says off).
    // The online services and the one cache of their answers (`maps/cache/`): the routing
    // server's routes, Transitous' journeys and places answer again offline.
    let transit_url = args::transit_server(args.transit.as_deref(), std::env::var(args::TRANSIT_VAR).ok().as_deref());
    let services = crate::services::Services::new(&data_root, transit_url.as_deref(), args.offline, &roots);
    if let Some(server) = &services.transit {
        println!("AZMAPS_TRANSIT {}", server.base);
    }
    if args.offline {
        println!("AZMAPS_OFFLINE");
    }
    let online = args::online_routing(
        args.routing_online.as_deref(),
        std::env::var(args::ROUTING_ONLINE_VAR).ok().as_deref(),
    )
    .map(|url| route::online_source_cached(&url, Arc::clone(&services.cache), args.offline, &roots));
    let transit_provider = services
        .transit
        .clone()
        .map(|server| server as Arc<dyn azul_routing::transit::TransitProvider>);
    // Where the position comes from: `--gps`, else Settings > Location, else the platform's.
    let source_setting = {
        let mut k = kit_ref.clone();
        let found = k
            .downcast_ref::<kit::Kit>()
            .and_then(|k| k.settings.get(location::SOURCE_KEY).map(str::to_string));
        found
    };
    let source = location::source_of(args.gps.as_deref(), source_setting.as_deref());
    let simulate_mps = args
        .simulate
        .then(|| args.simulate_kmh.unwrap_or(args::SIMULATED_KMH) / 3.6);
    if let (None, Some(server)) = (&routing, &online) {
        println!("AZMAPS_ROUTING_ONLINE {}", server.url);
    }
    // The map opens where it was left (settings.json), else on the start.
    let (lat, lon, zoom) = kept.unwrap_or(HOME);
    println!("{}", view_line(lat, lon, zoom));
    let state = MapState {
        viewport: MapViewport {
            centre_lat_deg: lat,
            centre_lon_deg: lon,
            zoom,
            bearing_deg: 0.0,
            pitch_deg: 0.0,
        },
        layer: tile_layer(tiles).with_theme(theme_of(style)),
        locating: false,
        follow: true,
        last_fix: None,
        pins: Vec::new(),
        selected: None,
        flow: flow::Flow { collapsed: !sidebar_open, ..flow::Flow::default() },
        sheet: SheetDetent::Peek,
        style,
        toast: (String::new(), 0),
        stats: args.stats,
        layouts: Cell::new(0),
        frame: Cell::new(None),
        travel: Travel::default(),
        mag_x: 0.0,
        mag_y: 0.0,
        has_mag: false,
        locate_failed: false,
        location_denied: false,
        locate_ticks: 0,
        view_dirty: false,
        view_idle_ticks: 0,
        kit: kit_ref.clone(),
        data_root,
        pins_key,
        saving: false,
        save_pending: false,
        notice: String::new(),
        size: Cell::new((0.0, 0.0)),
        route: None,
        route_progress: None,
        offline_areas: offline_ui::OfflineState::new(routing.as_ref()),
        routing,
        online,
        selected_step: None,
        route_asked: None,
        route_latest: Arc::new(AtomicU64::new(0)),
        typed: None,
        suggestions: None,
        suggestions_closed: None,
        pick_first: None,
        search_latest: Arc::new(AtomicU64::new(0)),
        services,
        cities: Arc::new(places::gazetteer()),
        transit: transit_panel::TransitState::new(transit_provider),
        drive: drive_ui::DriveState::new(source, simulate_mps, args.navigate, args.replay_speed.unwrap_or(1.0)),
        lists: lists_ui::ListsState::new(
            |name| azul_appkit::data::app_key(ABOUT.app_folder, name),
            args.import.clone(),
        ),
    };
    let app = azlin_app_identity::this_app!().create_app(RefAny::new(state), config);
    let window =
        kit::window_options(&kit_ref, layout, (1100.0, 720.0), (640.0, 420.0), on_window_created);
    app.run(window);
}

#[cfg(test)]
mod travel_line_tests {
    use super::*;

    fn two_places() -> MapLatLonVec {
        MapLatLonVec::from_vec(vec![at((48.2082, 16.3738)), at((48.1372, 11.5756))])
    }

    #[test]
    fn the_road_route_and_its_preview_are_drawn_in_the_themes_accent() {
        let accent = SystemColorRef::Accent.to_color_token();
        let road = travel_polyline(two_places(), true, TravelMode::Car);
        let preview = travel_polyline(two_places(), false, TravelMode::Car);
        assert_eq!(road.color, accent, "the road route follows the theme");
        assert_eq!(preview.color, accent, "so does the straight preview");
        assert!(road.casing_width > road.width, "the road route has an outline under it");
        assert!(preview.width < road.width, "the preview is the thinner line");
    }

    #[test]
    fn a_walking_route_is_drawn_dotted_and_a_drive_or_a_ride_solid() {
        let walk = travel_polyline(two_places(), true, TravelMode::Walk);
        assert_eq!(walk.dash, MapLineDash::Dotted, "a walk is dots, as on every map");
        assert!(walk.casing_width > walk.width, "each dot has its outline");
        for mode in [TravelMode::Car, TravelMode::Bike] {
            assert_eq!(travel_polyline(two_places(), true, mode).dash, MapLineDash::Solid, "{mode:?}");
        }
    }
}

#[cfg(test)]
mod map_setup_tests {
    use super::*;

    #[test]
    fn the_map_keeps_its_tiles_in_the_data_folder_and_ships_the_world() {
        let root = PathBuf::from("/data/azmaps");
        let setup = map_setup(&root, &MapTileLayer::default(), MapSetup::create());
        assert_eq!(
            PathBuf::from(setup.disk_cache_dir.as_str()),
            root.join("maps").join("tiles"),
            "downloaded tiles are kept in the data folder across restarts"
        );
        assert_eq!(setup.seed_tiles.len(), 5, "the world at zoom 0 and 1 is shipped");
    }

    #[test]
    fn another_tile_server_gets_no_shipped_tiles_and_no_data_folder_no_disk_cache() {
        let layer = MapTileLayer {
            url_template: AzString::from("http://localhost:8080/{z}/{x}/{y}.pbf"),
            ..MapTileLayer::default()
        };
        let setup = map_setup(&PathBuf::from("/data/azmaps"), &layer, MapSetup::create());
        assert_eq!(setup.seed_tiles.len(), 0, "the seeds are OpenFreeMap's tiles only");
        let setup = map_setup(&PathBuf::new(), &MapTileLayer::default(), MapSetup::create());
        assert!(setup.disk_cache_dir.as_str().is_empty(), "no data folder: memory only");
    }

    #[test]
    fn the_shipped_tiles_are_the_vector_tiles_of_zoom_0_and_1() {
        let mut ids: Vec<(u8, u32, u32)> = SEED_TILES.iter().map(|(z, x, y, _)| (*z, *x, *y)).collect();
        ids.sort_unstable();
        assert_eq!(ids, vec![(0, 0, 0), (1, 0, 0), (1, 0, 1), (1, 1, 0), (1, 1, 1)]);
        for &(z, x, y, bytes) in &SEED_TILES {
            assert!(bytes.len() > 1000, "{z}/{x}/{y}: {} bytes", bytes.len());
            assert_eq!(bytes[0], 0x1a, "{z}/{x}/{y} starts with a layer: a vector tile");
        }
    }
}

#[cfg(test)]
mod engine_feature_tests {
    const MANIFEST: &str = include_str!("../Cargo.toml");

    fn azul_dll_dependency_lines() -> Vec<&'static str> {
        MANIFEST
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with('#'))
            .filter(|l| l.contains(r#"package = "azul-dll""#))
            .collect()
    }

    #[test]
    fn the_demo_asks_the_engine_for_the_tile_pipeline_on_every_target() {
        let deps = azul_dll_dependency_lines();
        assert!(
            !deps.is_empty(),
            "this manifest declares no azul-dll dependency at all — the selector below is stale, \
             not the manifest"
        );

        for dep in &deps {
            assert!(
                dep.contains("\"map-tiles\""),
                "an azul-dll dependency of AzMaps does not enable `map-tiles`:\n  {dep}\nWithout \
                 it `map_widget_dom` compiles its `#[cfg(not(feature = \"map-tiles\"))]` half, \
                 which returns the placeholder DOM and wires NO tile-fetch worker — the demo pans \
                 a permanently empty grid. Enabling it here is what makes the demo correct in \
                 BOTH link modes: it is harmless when the dylib supplies the worker, and it is \
                 the only thing that supplies it when cargo unifies `cabi_internal` in and the \
                 engine gets compiled into this binary instead."
            );
        }
    }
}

#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn azul_android_init() {
    start();
}
