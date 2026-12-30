//! AzCalendar: a calendar like Outlook 2010's, on the public azul API, that makes AzMeet links
//! online or not.
//!
//! The window is azul's app frame (`ui_frame.rs`, the one AzMail, AzChat and the other heavy
//! apps share): the sidebar with the calendars as coloured check rows (`ui_sidebar.rs`, `nav.rs`),
//! the tab strip as the title bar - FILE is the location, the year and the month big and bold with
//! a pen that goes to a date (`ui_location.rs`), HOME: New Appointment, New Meeting (with an AzMeet
//! link), Go To Today / Next 7 Days, Arrange Day / Work Week / Week / Month / Schedule View, the
//! calendars and Print; VIEW: the list, the sidebar, the Preview, flat / flora, light / dark - the
//! calendar's view, the Preview with the selected event (`ui_preview.rs`) and the status bar (how
//! many items, whether the meeting links reached their server). FILE's old pages (Info, Open &
//! Export, Print, Calendars, Options, About) are dialogs (`ui_dialogs.rs`); a phone's long press on
//! an event and the location's `...` open action sheets (`ui_sheet.rs`).
//!
//! The views (`views.rs`): Day, Work Week and Week are hours down the page (`timegrid.rs`, CAL2's
//! week: the whole day, scrolling, zooming around the pointer, a click or a drag makes a draft
//! with a popover); Month has "+N more" where a day is full, the Schedule View the day's hours
//! across with a row per calendar, the List the coming days (`views_ui.rs`).
//!
//! FILE > Print (`print.rs`, `print_ui.rs`) is Outlook 2010's print page: Daily, Weekly Agenda
//! or Monthly style, a range, a preview of the printout and Print, which saves it as a PDF made
//! by azul's PDF writer from a DOM laid out for paper.
//!
//! An event is edited in a window of its own (`editor_ui.rs`, `editor.rs`): title, location,
//! start and end (date and time), all day, repeat (an RRULE subset, `rrule.rs`), reminder,
//! calendar, attendees, notes and "Add AzMeet link". On a phone that window is the engine's
//! full-screen pushed view: one column (each label over its controls) with Save & Close, Cancel
//! and Delete at its foot instead of the ribbon.
//!
//! One window for a desktop and a phone: the form is `AZCAL_FORM` (`phone` or `desktop`), else the
//! window's (a touch platform under 600 dp is a phone). The system's BACK reaches the app as Escape
//! (`ui_frame::back_step`): the drawer folds, the pen's field shuts, the selected event is let go.
//! What leaves the app as a file and what comes in as one (`share.rs`): an Export's .ics and a
//! Print's PDF are written into `<data dir>/exports` and handed to the share sheet once the write
//! landed (a platform without a sheet leaves the file there and the notice says where); an .ics
//! the system asks the app to open (the manifest declares the type) comes in through the same
//! import as the Open page, at most 8 MiB and 5000 events of it. The scenario ops of the debug server
//! (`e2e_ops.rs`) load a sample, switch the view, select an event and open the sheets and pages, so
//! one scenario file runs on a desktop and on a phone.
//!
//! Save writes the event as one JSON file, `<data dir>/events/<uuid>.json` (see `event.rs`), at
//! once. With "Add AzMeet link" the link is made HERE (a room id drawn like the meeting server's
//! own), so a new event with a link works offline; the file keeps it `pending` until the meeting
//! server has registered the room (`POST /rooms {room, starts_at, ends_at}`, the event's day and
//! times in UTC, on an azul `Thread` so no callback waits on the network). Pending links are sent
//! at start, after every save, every `AZCAL_SYNC_SECONDS` (30) and on "Sync meeting links now";
//! the server's answer (its code, and the times it keeps the room for) is written back. An event
//! with a registered link shows "Join meeting", which starts AzMeet with `AZMEET_JOIN=<link>`
//! (or, without AzMeet, copies the link).
//!
//! Durable data is files only: events, calendars (`calendars.rs`), tasks (`tasks.rs`); .ics
//! files are imported and exported (`ics.rs`). The meeting server holds the rooms (registering
//! and joining), nothing of the calendar. The meeting server is `--worker` for one run, else the
//! one chosen in FILE > Options (`<data dir>/settings.txt`, AzMeet's settings format), else
//! `AZMEET_WORKER`, else `endpoints.meet` of the shared Azlin config (`~/.azlin/config.json`, or
//! the file `AZLIN_CONFIG` names), else the built-in one, else AzMeet's local development server:
//! there always is one. The same file keeps the zoom, the view, the hidden calendars and the
//! panes shown (`settings.rs`). The coming reminders are handed to the system (`reminders.rs`), which
//! rings them while AzCalendar is closed; where it cannot, a closed window leaves AzCalendar running,
//! minimized (`ringing.rs`, Options > Keep running).
//!
//! Environment:
//! - `AZCAL_FORM`: `phone` or `desktop` asks for that layout whatever the window is (the phone
//!   preset of a scenario run on a desktop; a phone's window is 411 x 760 then).
//! - `AZCAL_DATA`: the data folder (default: `calendar` in the Azlin apps' data root,
//!   `AZLIN_DATA`, else `Azlin` in the user's data folder; the `AzCalendar` folder of before
//!   moves there once).
//! - `AZMEET_WORKER`: the meeting server when none is saved, as for AzMeet (default: the shared
//!   config's `endpoints.meet`, else AzMeet's built-in one, set at build time with
//!   `AZMEET_DEFAULT_WORKER`).
//! - `AZLIN_CONFIG`: another shared Azlin config file (the local stack's profile).
//! - `AZCAL_SYNC_SECONDS`: how often pending links are sent again (default 30).
//! - `AZMEET_BIN`: the AzMeet program "Join meeting" starts (default: `AzMeet` next to AzCalendar).
//!
//! On stdout, for scripts: `AZCAL_VIEW <view> <first day> <last day>` when the view changes,
//! `AZCAL_SAVED <file>` and `AZCAL_LINK <link>` when an event is saved, `AZCAL_DELETED <id>`,
//! `AZCAL_SYNCED <link>` when a link's room is registered, `AZCAL_EDITOR <open|closed>`,
//! `AZCAL_IMPORTED <count> <file>`, `AZCAL_EXPORTED <count> <file>`, `AZCAL_REMINDER <title>`
//! (and what `ringing.rs` says),
//! `AZCAL_SHEET <chosen|dismissed> <row tag>` when a phone's action sheet answered,
//! `AZCAL_JOIN_PID <pid>` when "Join meeting" started AzMeet, `AZCAL_PRINT_PREVIEW <style>
//! <pages>` when FILE > Print's preview was made, `AZCAL_PRINTED <style> <bytes>` when a
//! printout was saved.

// The events without azul types live in azlin-calendar-core, so a headless process (the Azlin
// Bridge's CalDAV) runs the same code; they keep their module names here (`crate::event`).
pub use azcal_core::{calendars, event, ics, limits, meet_rooms};

pub mod args;
pub mod editor;
pub mod meeting;
pub mod print;
pub mod reminders;
pub use azul_pim::rrule;
pub mod sample;
mod sample_de;
pub mod settings;
pub mod store;
pub mod tasks;
// A temporary folder for tests (the one the PIM apps share).
#[cfg(test)]
use azul_pim::testing as test_dir;
pub mod views;
pub mod week;

mod chrome;
mod e2e_ops;
mod editor_ui;
mod ids;
mod import_other;
mod join_server;
mod nav;
mod outside;
mod print_ui;
mod ringing;
mod server_events;
mod share;
mod timegrid;
mod ui_dialogs;
mod commands;
mod ui_frame;
mod ui_location;
mod ui_preview;
mod ui_sheet;
mod ui_sidebar;
mod views_ui;
mod writes;
mod l10n;
#[cfg(test)]
mod l10n_tests;

/// AzMeet's invite secrets (`invite.rs`, CRYPTO.md section 4): a link made here carries one, and
/// its room is registered with the invite key, so the meeting is end-to-end encrypted.
#[path = "../../../libs/room-core/src/invite.rs"]
pub mod meet_invite;

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    time::Instant,
};

use azlin_run_program::{Env, Program, Run, Time};
use azul::{
    callbacks::CallbackType,
    dom::{ClipboardContent, DomId, VirtualKeyCode},
    error::HttpError,
    file::FilePath,
    http::{HttpGetResult, HttpMethod, HttpRequestConfig},
    menu::{Menu, MenuItem, StringMenuItem},
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope},
    str::String as AzString,
    time::SystemTimeDiff,
    vec::{StyledTextRunVec, U8Vec},
};
use azul_appkit::{
    args::{AppSpec, LanguagePref},
    at_login,
    login_item::Names,
    said,
    shared_folder::SharedFolder,
    ui as kit, AboutInfo,
};
use azul_pim::write_queue::{CloseHold, MainClose, WriteQueue};
use chrono::{Datelike, NaiveDate, NaiveTime, Timelike};

use crate::{
    args::{Args, BackstagePage, Screen},
    calendars::{Calendar, Colour},
    editor::EditorForm,
    event::{Event, Meeting},
    tasks::Task,
    timegrid::{Draft, Press},
    views::{Occurrence, ViewKind},
};

/// The app's facts, for the kit (azlin-appkit).
const SPEC: AppSpec = AppSpec { name: "AzCalendar", binary: "azcalendar", summary: "a calendar with meeting links", screens: &[], files_help: "" };
const ABOUT: AboutInfo = AboutInfo {
    name: "AzCalendar",
    version: env!("CARGO_PKG_VERSION"),
    summary: "A calendar with meeting links",
    license: "MIT",
    // the kit's file; the calendar itself lies in `calendar`, which is shared
    app_folder: "azcalendar",
};
/// What the item is called that starts AzCalendar at login.
const LOGIN_ITEM: Names = Names { label: "io.azlin.calendar", entry: "io.azlin.calendar", script: "AzCalendar" };
/// The smallest main window.
const MIN_WINDOW: (f32, f32) = (360.0, 480.0);

/// The data folder's variable.
const DATA_VAR: &str = "AZCAL_DATA";
const HTTP_TIMEOUT_SECS: u64 = 10;
/// How often pending links are sent again, in seconds: the variable, and the default.
const SYNC_VAR: &str = "AZCAL_SYNC_SECONDS";
const SYNC_SECONDS: u64 = 30;
/// How often due reminders are looked for, in milliseconds.
const REMINDER_TICK_MS: u64 = 20_000;
/// The main window's id, and the editor window's (what a script routes a request by).
pub(crate) const MAIN_WINDOW_ID: &str = "azcalendar";
pub(crate) const EDITOR_WINDOW_ID: &str = "azcalendar-editor";
/// What a calendar is called in the window: its name; the default calendar's own name (as no
/// one renamed it, `calendars::DEFAULT_NAME`) in the window's language.
pub(crate) fn calendar_name(c: &calendars::Calendar) -> String {
    if c.is_default() && c.name == calendars::DEFAULT_NAME {
        azul_appkit::l10n::t("azcalendar-default-calendar")
    } else {
        c.name.clone()
    }
}

/// What an event without a title is called (a key: its title is said in the window's language).
pub(crate) const UNTITLED: &str = "azcalendar-untitled";

// Light and dark: the page follows the mode the window is in, like the widgets on it. Surfaces,
// text and rules are `system:` colours, resolved in whichever mode the window is in (the shell
// paints the theme's own ground around them); the few colours of the app's own (the calendars'
// tints in `calendars.rs`, today, the draft, the notice, the error red) carry a dark twin under
// `@media (prefers-color-scheme: dark)`.
//
// Under flora (`@theme(flora)`, after the flat values it outranks) the app's own colours are
// flora's: `system:` keywords where flora names a role (the engine resolves them to flora's
// tokens - the selection's soft wash and deep ink, the desk, the accent), the accent ramp
// (#2F4A85 / #1E3260 / #E0E4EE / #7A93C6: a spin recuts them) and the clay stone for danger;
// the hand is flora's Garamond (the `system:ui` role under flora).
pub(crate) const BODY: &str = "display: flex; flex-direction: column; height: 100%; margin: 0; \
                               font-family: sans-serif; font-size: 0.875rem; color: system:text; \
                               background: system:window-background; \
                               @theme(flora) { font-family: system:ui; }";
pub(crate) const LINE: &str = "system:separator";
pub(crate) const LABEL: &str = "font-size: 0.75rem; color: system:secondary-text; margin-top: 12px; \
                                margin-bottom: 4px; @theme(flora) { font-size: 0.6875rem; font-weight: \
                                bold; text-transform: uppercase; letter-spacing: 0.1em; }";
/// A day's surface; today's is tinted with the accent.
pub(crate) const DAY_PAINT: &str = "background: system:control-background;";
pub(crate) const TODAY_PAINT: &str =
    "background: #f7faff; @media (prefers-color-scheme: dark) { background: #1b2433; } \
     @theme(flora) { background: #E0E4EE; @media (prefers-color-scheme: dark) { background: \
     #1E3260; } }";
/// A day of another month in the month grid: dimmer than the month's own (under flora the
/// desk, the recessed band behind the leaves).
pub(crate) const OTHER_MONTH_PAINT: &str =
    "background: #f3f4f6; @media (prefers-color-scheme: dark) { background: #262626; } \
     @theme(flora) { background: system:under-page-background; }";
/// The draft's box: pale, with a dashed accent edge.
pub(crate) const DRAFT_PAINT: &str = "background: #eef4ff; border: 2px dashed #2f6db0; @media \
                                      (prefers-color-scheme: dark) { background: #1a2c4d; \
                                      border: 2px dashed #6ea8ff; } @theme(flora) { background: \
                                      #E0E4EE; border: 2px dashed #2F4A85; @media \
                                      (prefers-color-scheme: dark) { background: #1E3260; \
                                      border: 2px dashed #7A93C6; } }";
/// The draft's title, in the accent.
pub(crate) const DRAFT_TITLE: &str =
    "font-weight: bold; color: #2f6db0; @media (prefers-color-scheme: dark) { color: #8dbbff; } \
     @theme(flora) { color: system:accent; }";
/// The selected event's ring.
pub(crate) const SELECTED_RING: &str = "box-shadow: 0px 0px 0px 2px #2f6db0; @media \
                                        (prefers-color-scheme: dark) { box-shadow: 0px 0px 0px \
                                        2px #8dbbff; } @theme(flora) { box-shadow: 0px 0px 0px \
                                        2px #2F4A85; @media (prefers-color-scheme: dark) { \
                                        box-shadow: 0px 0px 0px 2px #7A93C6; } }";
/// The "now" line in today's column: the theme's danger ink, as Outlook draws it red.
pub(crate) const NOW_LINE: &str = "background: system:danger;";
/// Secondary lines: an event's time, what a form line means.
pub(crate) const SECONDARY: &str = "color: system:secondary-text;";
/// A form's error line.
pub(crate) const ERROR: &str = "font-size: 0.8125rem; color: system:danger; margin-top: 12px;";
/// A block's title: one line, cut with an ellipsis at the block's edge.
pub(crate) const CLIPPED_TITLE: &str = "font-weight: bold; white-space: nowrap; overflow: \
                                        hidden; text-overflow: ellipsis; flex-shrink: 0;";
/// A block's other lines, the same way.
pub(crate) const CLIPPED_LINE: &str = "color: system:secondary-text; white-space: nowrap; \
                                       overflow: hidden; text-overflow: ellipsis; flex-shrink: 0;";
/// The popover's card: the whole of its window.
pub(crate) const POPOVER: &str = "display: flex; flex-direction: column; width: 360px; padding: \
                                  16px; box-sizing: border-box; background: \
                                  system:window-background; border: 1px solid system:separator; \
                                  border-radius: 8px; font-family: sans-serif; font-size: 0.875rem; \
                                  color: system:text; @theme(flora) { border-radius: 5px; \
                                  font-family: system:ui; }";
/// A page of the backstage, and the editor window's body: padded, scrolling.
pub(crate) const PAGE: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: \
                               0; overflow-y: auto; padding: 20px 28px; color: system:text;";

/// The app.
pub(crate) struct CalState {
    pub(crate) data_dir: PathBuf,
    /// The meeting server new links are registered with (`--worker`, else Options, else
    /// `AZMEET_WORKER`, else the shared config's `endpoints.meet`, else the built-in one, else
    /// AzMeet's local one).
    pub(crate) server: String,
    pub(crate) events: Vec<Event>,
    /// The default calendar first.
    pub(crate) calendars: Vec<Calendar>,
    /// The calendars "My calendars" does not show, by id.
    pub(crate) hidden: BTreeSet<String>,
    pub(crate) tasks: Vec<Task>,
    /// The folder of the task store the sidebar's tasks section reads and writes (`tasks::tasks_root`).
    pub(crate) tasks_root: PathBuf,
    /// The import window (azlin-importer).
    pub(crate) importer: azul_importer::ui::Host,
    pub(crate) today: NaiveDate,
    // ---- what the window shows ----
    pub(crate) view: ViewKind,
    /// The day the view is around (`views::days_shown`).
    pub(crate) anchor: NaiveDate,
    /// The day a week starts on, by the window's locale (`azul_pim::dates::first_weekday`, read in `layout`).
    pub(crate) week_first: chrono::Weekday,
    /// The month the date navigator shows (its arrows turn it without moving the view).
    pub(crate) nav_month: (i32, u32),
    /// The selected occurrence: the event's id and the day.
    pub(crate) selected: Option<(String, NaiveDate)>,
    /// The calendars on a server (`server_events.rs`).
    pub(crate) from_server: server_events::ServerEvents,
    // ---- the frame (azul's sidebar family) ----
    /// Desktop or phone: `AZCAL_FORM`, else asked of the window.
    pub(crate) form: azul::widgets::FormFactor,
    /// The sidebar's state: the 18 px rail, the expanded sidebar (a phone's drawer), or the 16 px
    /// handle.
    pub(crate) sidebar: azul::widgets::SidebarState,
    /// The sidebar was left folded to its rail on a desktop (the View tab's Navigation Pane and the
    /// sidebar's own toggle remember it across restarts).
    pub(crate) nav_folded: bool,
    /// The window's width at the last layout: what an event handler asks whether the window is a
    /// phone's (`ui_frame::phone_now`).
    pub(crate) window_width: f32,
    /// The Preview is shown (the View tab); its size as a drag left it (0: the widget's default).
    pub(crate) show_preview: bool,
    pub(crate) preview_size: f32,
    /// The phone's action sheet that is open, and for what.
    pub(crate) sheet: Option<ui_sheet::SheetFor>,
    /// The pen of the location is a field now, and what it holds.
    pub(crate) goto_editing: bool,
    pub(crate) goto_text: String,
    /// What the first line of the Home band holds while the person types in it (`None`: the shown day).
    pub(crate) jump_draft: Option<String>,
    /// The event the last delete took, or the day its series skips now: Undo puts it back.
    pub(crate) undo: Option<Undo>,
    /// The notice the undo belongs to: another notice offers none ([`CalState::undo_offered`]).
    pub(crate) undo_says: azul_appkit::l10n::Text,
    /// The kit: the look and the language, which hold for every Azlin app (Options > General).
    pub(crate) kit: RefAny,
    pub(crate) ribbon_tab: usize,
    /// FILE is open on this page.
    pub(crate) backstage: Option<BackstagePage>,
    /// The dialog that asks before AzMeet goes to a server the person never used.
    pub(crate) join_asked: Option<join_server::Asked>,
    pub(crate) notice: azul_appkit::l10n::Text,
    /// The copy that the clipboard has not answered yet.
    pub(crate) copying: azul_appkit::copying::Copying<Copied>,
    /// The state of the search and command bar (row 3 of the Home tab).
    pub(crate) bar: azul_appkit::command_bar::BarState,
    /// Commands the bar ran, waiting for the timer that runs them (`commands.rs`).
    pub(crate) queued_commands: Vec<commands::Queued>,
    /// The events the bar's search found (indexes into `events`) and the one the view shows.
    pub(crate) search_hits: Vec<usize>,
    pub(crate) search_at: usize,
    // ---- the time grid (CAL2's week) ----
    /// The height of an hour, in logical px: the zoom.
    pub(crate) hour_px: f32,
    /// The draft a click or a drag made, with its popover.
    pub(crate) draft: Option<Draft>,
    /// Drafts made so far: each draft's `serial`, so an answer for a closed one is ignored.
    pub(crate) drafts_made: u32,
    /// A press on empty time, until it is let go.
    pub(crate) press: Option<Press>,
    /// The cumulative scale of the pinch in flight at its last update (`DetectedPinch::scale`).
    pub(crate) last_pinch_scale: Option<f32>,
    /// When the popover last closed by a click outside it or Escape.
    pub(crate) popover_closed_at: Option<Instant>,
    /// A timer saves the zoom in a moment (`timegrid::queue_zoom_save`).
    pub(crate) zoom_save_queued: bool,
    // ---- meeting links ----
    /// Events whose pending link is being registered right now.
    pub(crate) syncing: BTreeSet<String>,
    /// Events whose link the meeting server refused, with what it said: not sent again until
    /// "Sync meeting links now" or a new meeting server.
    pub(crate) sync_refused: BTreeMap<String, azul_appkit::l10n::Text>,
    /// Why the last registration did not happen (empty once one did).
    pub(crate) sync_error: azul_appkit::l10n::Text,
    /// How often pending links are sent again, in milliseconds.
    pub(crate) sync_every_ms: u64,
    /// The timers that send pending links again and look for reminders run.
    pub(crate) timers_started: bool,
    // ---- FILE > Options ----
    pub(crate) server_text: String,
    pub(crate) server_error: String,
    // ---- the editor window ----
    pub(crate) editor: Option<EditorForm>,
    /// The day of the occurrence the editor was opened on (a repeating event's).
    pub(crate) editor_occurrence: Option<NaiveDate>,
    pub(crate) editors_opened: u32,
    /// Open the editor once the window is up (`--screen editor`).
    pub(crate) editor_at_start: bool,
    /// The form as the editor window opened with it: closing the window asks "save
    /// changes?" once the form differs from it (`EditorForm::changed_since`).
    pub(crate) editor_opened: Option<EditorForm>,
    /// The event as it was then: what another device changes in it meanwhile is kept by Save.
    pub(crate) editor_event: Option<Event>,
    /// The editor window shows that question (its close guard is asking).
    pub(crate) editor_asking: bool,
    // ---- durable writes (`store.rs`): queued here, written on a file thread ----
    /// The files of both folders as this device last read or wrote them: a save merges with what
    /// another device changed since, and a look finds it (`outside.rs`).
    pub(crate) data: SharedFolder,
    pub(crate) todo: SharedFolder,
    pub(crate) todo_book: outside::TodoBook,
    /// Writes into the calendar's data folder (events, calendars, settings, exports).
    pub(crate) data_writes: WriteQueue,
    /// Writes into the task store's folder (the To-Do bar's tasks).
    pub(crate) task_writes: WriteQueue,
    /// The batch of each queue on its way, with the lines it prints once landed.
    pub(crate) data_flight: writes::InFlight,
    pub(crate) task_flight: writes::InFlight,
    /// The settings file's text as last written (a setting replaces its line in it).
    pub(crate) settings_text: String,
    /// The main window's close, held while writes land (`writes.rs` closes it once they
    /// landed); writes that failed are said once, and the next close passes.
    pub(crate) close_hold: CloseHold,
    /// Lines for stdout once the write of their key landed (`AZCAL_SAVED <path>`, ...).
    pub(crate) on_landing: Vec<(String, String)>,
    /// Files to hand to the system's share sheet once the write of their key landed: (key, title).
    pub(crate) shares: Vec<(String, String)>,
    /// The import file being read.
    pub(crate) import_pending: Option<PathBuf>,
    /// Files the system asked the app to open (`share::on_open`) that wait for the one being read.
    pub(crate) open_queue: VecDeque<PathBuf>,
    /// The import being read was asked for by the system, not typed on the Open page: its outcome is
    /// said in the window's notice, where the person who tapped the file will look.
    pub(crate) import_notify: bool,
    // ---- FILE > Open & Export ----
    pub(crate) import_path: String,
    /// The calendar an import goes into: its index in `calendars`.
    pub(crate) import_calendar: usize,
    pub(crate) export_path: String,
    pub(crate) export_calendar: usize,
    /// What the last import or export did, and whether it failed.
    pub(crate) io_message: String,
    pub(crate) io_failed: bool,
    // ---- FILE > Calendars ----
    pub(crate) calendar_name: String,
    pub(crate) calendar_error: String,
    /// A calendar's name as it is typed (the calendar's id, the text), until it is stored.
    pub(crate) calendar_typed: Option<(String, String)>,
    // ---- FILE > Print ----
    /// The print style and range the Print page shows.
    pub(crate) print: print::Settings,
    /// The preview of that printout (made on a thread, `print_ui::pump`).
    pub(crate) print_preview: print_ui::Preview,
    /// What the last Print did.
    pub(crate) print_note: print_ui::PrintNote,
    // ---- reminders ----
    /// What rang, and what the system was told to ring (`ringing.rs`).
    pub(crate) ringer: ringing::Ringer,
    /// Options > Keep running: a closed window leaves AzCalendar running where only the running
    /// app can ring.
    pub(crate) keep_running: bool,
    /// The reminder shown now.
    pub(crate) reminder: Option<(String, NaiveDate)>,
    /// Reminders that came due while another one was shown: each is shown once that one is dismissed.
    pub(crate) reminders_waiting: VecDeque<(String, NaiveDate)>,
}

pub(crate) fn root_dom() -> DomId {
    DomId { inner: 0 }
}

impl CalState {
    /// The calendar `event` shows in: its own, or the default one when its calendar is gone.
    pub(crate) fn calendar_of(&self, event: &Event) -> Option<&Calendar> {
        calendars::calendar_of(&self.calendars, &event.calendar)
    }

    /// The id of the calendar `event` shows in.
    pub(crate) fn calendar_id_of(&self, event: &Event) -> String {
        self.calendar_of(event)
            .map(|c| c.id.clone())
            .unwrap_or_default()
    }

    /// `event`'s calendar is ticked in "My calendars".
    pub(crate) fn shows(&self, event: &Event) -> bool {
        !self.hidden.contains(&self.calendar_id_of(event))
    }

    /// The colour of `event`'s calendar.
    pub(crate) fn colour_of(&self, event: &Event) -> Colour {
        self.calendar_of(event).map_or(Colour::Blue, |c| c.colour)
    }

    /// The occurrences of the shown events on any day from `from` to `to`.
    pub(crate) fn occurrences(&self, from: NaiveDate, to: NaiveDate) -> Vec<Occurrence> {
        views::occurrences(&self.events, from, to, |e| self.shows(e))
    }

    /// The calendar a new event goes into: the first one shown (the default one when all are
    /// hidden).
    pub(crate) fn calendar_for_new(&self) -> String {
        self.calendars
            .iter()
            .find(|c| !self.hidden.contains(&c.id))
            .map(|c| c.id.clone())
            .unwrap_or_default()
    }

    /// Whether the notice shown is the one of the last delete, which Undo takes back.
    pub(crate) fn undo_offered(&self) -> bool {
        self.undo.is_some() && !self.notice.is_empty() && self.notice == self.undo_says
    }

    pub(crate) fn event_index(&self, id: &str) -> Option<usize> {
        self.events.iter().position(|e| e.id == id)
    }

    /// Moves the view to `day`; the date navigator turns to its month.
    pub(crate) fn set_anchor(&mut self, day: NaiveDate) {
        self.anchor = day;
        self.nav_month = (day.year(), day.month());
        self.draft = None;
        self.press = None;
        self.announce_view();
    }

    /// Shows `view` (around the same day).
    pub(crate) fn set_view(&mut self, view: ViewKind) {
        self.view = view;
        self.backstage = None;
        self.draft = None;
        self.press = None;
        self.save_setting(&settings::line(settings::VIEW_KEY, view.name()));
        self.announce_view();
    }

    /// The first and last day of what the view is about.
    pub(crate) fn visible_range(&self) -> (NaiveDate, NaiveDate) {
        views::visible_range(self.view, self.anchor, self.week_first)
    }

    /// `AZCAL_VIEW <view> <first day> <last day>` on stdout, for scripts.
    pub(crate) fn announce_view(&self) {
        let (first, last) = self.visible_range();
        println!("AZCAL_VIEW {} {first} {last}", self.view.name());
    }

    /// Saves one setting line in the settings file (the others are kept): the file's text is
    /// queued for the file thread (`store.rs`).
    pub(crate) fn save_setting(&mut self, line: &str) {
        self.settings_text = settings::with_line(&self.settings_text, line);
        self.data_writes.put(
            settings::FILE_NAME.to_string(),
            self.settings_text.clone().into_bytes(),
        );
    }

    /// Puts `event` into the calendar (in place of the event with its id) and queues its file
    /// for the file thread (`store.rs`; `AZCAL_SAVED` says when it landed). Returns where the
    /// file goes.
    pub(crate) fn store_event(&mut self, event: Event) -> Result<PathBuf, String> {
        if let Some(done) = server_events::store(self, &event) {
            return done;
        }
        let key = event::object_key(&event.id);
        self.data_writes
            .put(key.clone(), event::to_json(&event).into_bytes());
        let path = self.data_dir.join(&key);
        self.announce_on_landing(&key, format!("AZCAL_SAVED {}", path.display()));
        if let Some(m) = &event.meeting {
            println!("AZCAL_LINK {}", said::link(&m.link));
        }
        eprintln!("[azcalendar] {} goes to {key}", said::words(&event.title));
        self.ringer.dirty = true;
        match self.event_index(&event.id) {
            Some(i) => self.events[i] = event,
            None => self.events.push(event),
        }
        Ok(path)
    }

    /// Prints `line` on stdout once the write of `key` landed (a newer write of the key
    /// replaces the waiting one, and its line goes along).
    pub(crate) fn announce_on_landing(&mut self, key: &str, line: String) {
        if !self.on_landing.iter().any(|(k, l)| k == key && *l == line) {
            self.on_landing.push((key.to_string(), line));
        }
    }

    /// Asks for the file of `key` to go to the share sheet, as `title`, once its write landed (a newer
    /// request of the key replaces the waiting one).
    pub(crate) fn share_on_landing(&mut self, key: &str, title: String) {
        self.shares.retain(|(k, _)| k != key);
        self.shares.push((key.to_string(), title));
    }

    /// The title the file of `key` is to be shared as, when it is waiting for that (taken: said once).
    pub(crate) fn take_share(&mut self, key: &str) -> Option<String> {
        let at = self.shares.iter().position(|(k, _)| k == key)?;
        Some(self.shares.remove(at).1)
    }

    /// The writes that did not land and wait for a retry.
    pub(crate) fn write_failures(&self) -> usize {
        self.data_writes.failures().len() + self.task_writes.failures().len()
    }

    /// Queues the removal of the event `id`'s file (what a waiting write of it would have said
    /// on landing is not said).
    pub(crate) fn remove_event_file(&mut self, id: &str) {
        if server_events::remove(self, id) {
            return;
        }
        let key = event::object_key(id);
        self.on_landing.retain(|(k, _)| *k != key);
        self.ringer.dirty = true;
        for copy in self.data.known.held_copies(&key) {
            self.data_writes.delete(copy);
        }
        self.data_writes.delete(key);
    }

    /// Queues `calendar`'s file.
    pub(crate) fn store_calendar(&mut self, calendar: &Calendar) {
        self.data_writes.put(
            calendars::object_key(&calendar.id),
            calendars::to_json(calendar).into_bytes(),
        );
    }

    /// Queues the removal of the calendar `id`'s file.
    pub(crate) fn remove_calendar_file(&mut self, id: &str) {
        self.data_writes.delete(calendars::object_key(id));
    }

    /// Queues `task`'s file in the task store.
    pub(crate) fn store_task(&mut self, task: &Task) {
        self.task_writes
            .put(task.key(), azul_pim::task::task_to_json(task).into_bytes());
    }

    /// No write waits and none is on its way.
    pub(crate) fn writes_idle(&self) -> bool {
        self.data_writes.is_idle() && self.task_writes.is_idle()
    }

    /// The open editor's form differs from the form it opened with: closing its window asks
    /// "save changes?" first.
    pub(crate) fn editor_dirty(&self) -> bool {
        editor::close_answer(self.editor.as_ref(), self.editor_opened.as_ref())
            == editor::CloseAnswer::Ask
    }

    /// How many meeting links wait for the meeting server.
    pub(crate) fn pending_links(&self) -> usize {
        self.events
            .iter()
            .filter(|e| self.link_to_register(e).is_some())
            .count()
    }

    /// The link of `event` that this app still has to register. One in a server's calendar may be somebody else's: only a
    /// link this person's devices made counts, and only for the meeting server that is set here (or for none yet).
    pub(crate) fn link_to_register<'a>(&self, event: &'a Event) -> Option<&'a event::Meeting> {
        let ours = |m: &&event::Meeting| {
            !self.from_server.has_calendar(&event.calendar)
                || ((m.server == self.server || m.server.is_empty()) && self.from_server.made_link(&m.link))
        };
        event.meeting.as_ref().filter(|m| m.pending).filter(ours)
    }
}

/// Where a new appointment goes: on a view that shows today, the next full hour after now (an
/// hour long, tomorrow at 09:00 late at night); else the view's first day (the anchor in the
/// day views, the Monday in the week views) at 09:00.
pub(crate) fn new_slot(s: &CalState, now: NaiveTime) -> (NaiveDate, NaiveTime, NaiveTime) {
    let at = |h: u32| NaiveTime::from_hms_opt(h, 0, 0).unwrap_or(NaiveTime::MIN);
    let (first, last) = s.visible_range();
    if s.today < first || s.today > last {
        let day = match s.view {
            ViewKind::Day | ViewKind::Schedule => s.anchor,
            ViewKind::Week | ViewKind::WorkWeek => week::work_week_start(s.anchor, s.week_first),
            ViewKind::Month | ViewKind::Agenda => first,
        };
        return (day, at(9), at(10));
    }
    let next = now.hour() + 1;
    if next > 22 {
        return (s.today + chrono::Duration::days(1), at(9), at(10));
    }
    (s.today, at(next), at(next + 1))
}

/// The date a date picker reports (its day held to the month's length).
pub(crate) fn picked(state: azul::widgets::DatePickerState) -> Option<NaiveDate> {
    week::picked_date(i32::try_from(state.year).ok()?, state.month, state.day)
}

/// What a text field's callback answers: the text is kept, nothing is rebuilt.
pub(crate) fn typed() -> azul::widgets::OnTextInputReturn {
    azul::widgets::OnTextInputReturn {
        update: Update::DoNothing,
        valid: azul::widgets::TextInputValid::Yes,
    }
}

/// A text field growing to its row's width, a little gap after it: the backstage pages' and the
/// editor's.
pub(crate) fn text_field(
    text: &str,
    placeholder: &str,
    name: &str,
    id: AzString,
    data: RefAny,
    cb: azul::callbacks::TextInputOnTextInputCallbackType,
) -> Dom {
    text_field_at_start(text, placeholder, name, id, data, cb, false)
}

/// [`text_field`] that takes the keyboard when its window opens (`at_start`).
pub(crate) fn text_field_at_start(
    text: &str,
    placeholder: &str,
    name: &str,
    id: AzString,
    data: RefAny,
    cb: azul::callbacks::TextInputOnTextInputCallbackType,
    at_start: bool,
) -> Dom {
    let field = |field: Dom| if at_start { field.with_attribute(azul::dom::AttributeType::Autofocus) } else { field };
    Dom::create_div()
        .with_css(
            "display: flex; flex-direction: column; flex-grow: 1; min-width: 0; margin-right: 8px;",
        )
        .with_child(field(
            TextInput::create()
                .with_text(text)
                // A key of the resources, or words as they are.
                .with_placeholder(azul_appkit::l10n::label(placeholder))
                .with_accessibility_name(azul_appkit::l10n::label(name))
                .with_on_text_input(data, cb)
                .dom()
                .with_id(id),
        ))
}

/// A drop-down of `labels` with `selected` picked, a little gap after it: the backstage pages'
/// and the editor's.
pub(crate) fn drop_down(
    labels: Vec<String>,
    selected: usize,
    name: &str,
    id: AzString,
    data: RefAny,
    cb: azul::callbacks::DropDownOnChoiceChangeCallbackType,
) -> Dom {
    // Keys of the resources, or words as they are (a calendar's own name).
    azul::widgets::DropDown::create(azul::vec::StringVec::from(
        labels
            .iter()
            .map(|l| azul_appkit::l10n::label(l))
            .collect::<Vec<AzString>>(),
    ))
    .with_selected(selected)
    .with_accessibility_name(azul_appkit::l10n::label(name))
    .with_on_choice_change(data, cb)
    .dom()
    .with_id(id)
    .with_css("margin-right: 8px;")
}

/// `day` in `style`, as the window's language writes a date (appkit's `date_text`).
pub(crate) fn day_text(style: azul_appkit::l10n::DateStyle, day: NaiveDate) -> String {
    azul_appkit::l10n::date_text(
        style,
        day.year(),
        day.month(),
        day.day(),
        day.weekday().num_days_from_monday(),
    )
}

/// Three 64-bit words from the operating system's random source for a room id (130 of the bits
/// are used). `None` when the source fails.
pub(crate) fn room_entropy() -> Option<[u64; 3]> {
    use azul_crypto::rng::{OsRng, Rng};
    let mut bytes = [0u8; 24];
    OsRng.fill(&mut bytes).ok()?;
    let mut words = [0u64; 3];
    for (word, chunk) in words.iter_mut().zip(bytes.chunks_exact(8)) {
        let mut le = [0u8; 8];
        le.copy_from_slice(chunk);
        *word = u64::from_le_bytes(le);
    }
    bytes.fill(0);
    Some(words)
}

/// A new meeting link for an event: made here with an invite secret of its own (AzMeet's
/// `invite.rs`), pending until the meeting server has its room. `None` when the system gives no
/// random bytes: no link is made then.
pub(crate) fn new_meeting(server: &str) -> Option<Meeting> {
    Some(meeting::pending_encrypted_meeting(
        server,
        &meeting::new_room_id(room_entropy()?),
        &meet_invite::new_secret()?,
    ))
}

// ==== The window ====

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // Reading the mode makes a light / dark switch rebuild the window; the layout's language
    // says the words (a switch of it too).
    let _mode = info.get_mode();
    let app = data.clone();
    // The width the window is laid out in: what an event handler asks whether it is a phone's.
    if let Some(mut s) = data.downcast_mut::<CalState>() {
        s.window_width = info.get_window_width();
        let week_first = azul_pim::dates::first_weekday(&azul_appkit::l10n::locale());
        if s.week_first != week_first {
            s.week_first = week_first;
            s.print = print::Settings::for_view(s.view, s.anchor, week_first);
        }
    }
    let Some(guard) = data.downcast_ref::<CalState>() else {
        return Dom::create_body();
    };
    let s = &*guard;
    let root = Dom::create_div()
        .with_id(ids::ROOT)
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0;")
        .with_callback(
            EventFilter::Component(ComponentEventFilter::AfterMount),
            app.clone(),
            on_app_mounted,
        )
        .with_child(ui_frame::window(s, &app, &info));
    // A phone has no menu bar (the commands are the tabs, the sheets and the rail): the window-drawn
    // fallback of a platform without a native one would stand over the tab row.
    let phone = ui_frame::is_phone(s.form, info.get_window_width(), ui_frame::touch_platform());
    let body = Dom::create_body().with_css(BODY);
    // The menu bar is macOS's, at the top of the screen. In the window itself it would be a second row over the
    // ribbon, whose groups and File menu hold every one of its entries.
    let body = if phone || cfg!(not(target_os = "macos")) { body } else { body.with_menu_bar(menu_bar(&app)) };
    body
        .with_callback(
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
            app.clone(),
            on_window_key,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::WindowFocusReceived),
            app.clone(),
            on_window_focus,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::CopyAnswered),
            app.clone(),
            on_copy_answer,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::CloseRequested),
            app.clone(),
            on_main_close_requested,
        )
        .with_child(
            ShellThemeScope::create(root)
                .with_accent(ShellThemeAccent::Blue)
                .dom(),
        )
}

/// The main window is asked to close (its close button, Cmd+Q's close, the app's own): it
/// waits for the writes on their way (`writes.rs` closes it once they landed), and says once
/// what did not land.
extern "C" fn on_main_close_requested(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    // What was changed a moment ago rings too.
    if s.ringer.dirty {
        ringing::look(s, &mut info);
    }
    if s.from_server.page.holds_close() {
        info.prevent_window_close();
        azlin_dav_ui::pump::<CalState>(&app, &mut s.from_server.page, &mut info);
        return Update::DoNothing;
    }
    let failures = s.write_failures();
    let waiting = !s.writes_idle();
    match s.close_hold.request(waiting, failures) {
        MainClose::Close if ringing::stays(s, &mut info) => {
            info.prevent_window_close();
            Update::RefreshDom
        }
        MainClose::Close => Update::DoNothing,
        MainClose::Wait => {
            eprintln!("[azcalendar] the window closes once the waiting writes landed");
            info.prevent_window_close();
            writes::pump(s, &mut info, &app);
            Update::DoNothing
        }
        MainClose::Tell => {
            s.notice = l10n::say(
                "azcalendar-changes-not-written",
                &[("count", azul_appkit::l10n::Arg::from(failures))],
            );
            info.prevent_window_close();
            Update::RefreshDom
        }
    }
}

/// The menu bar (the native one on macOS): Calendar, View, Settings.
fn menu_bar(data: &RefAny) -> Menu {
    use azul_appkit::l10n::label;
    let item = |text: &str, callback: CallbackType| {
        MenuItem::string(StringMenuItem::create(label(text)).with_callback(data.clone(), callback))
    };
    let menu = |text: &str, items: Vec<MenuItem>| {
        MenuItem::string(StringMenuItem::create(label(text)).with_children(items))
    };
    Menu::create(vec![
        menu(
            "azcalendar-module-calendar",
            vec![
                item("azcalendar-new-appointment", editor_ui::on_new_appointment),
                item("azcalendar-new-meeting", editor_ui::on_new_meeting),
                item("azcalendar-menu-open", chrome::on_open_page),
                item("azcalendar-menu-print", chrome::on_print_page),
                item("azcalendar-menu-calendars", chrome::on_calendars_page),
            ],
        ),
        menu(
            "azcalendar-menu-view",
            vec![
                item("azcalendar-view-day", chrome::on_view_day),
                item("azcalendar-view-work-week", chrome::on_view_work_week),
                item("azcalendar-view-week", chrome::on_view_week),
                item("azcalendar-view-month", chrome::on_view_month),
                item("azcalendar-view-schedule", chrome::on_view_schedule),
                item("azcalendar-view-list", chrome::on_view_agenda),
                item("azcalendar-menu-go-to-today", chrome::on_today),
            ],
        ),
        menu(
            "azcalendar-menu-settings",
            vec![
                item("azcalendar-menu-meeting-server", chrome::on_options_page),
                item("azcalendar-sync-meeting-links-now", on_sync_now),
            ],
        ),
    ])
}

/// The window's keys, Outlook's: Ctrl (Cmd) + Alt + 1 .. 6 the views, Ctrl + N a new
/// appointment, Ctrl + Shift + Q a new meeting, Ctrl + Q quit, Ctrl + T today, Ctrl + P Print, Alt +
/// Left / Right the previous / next days. Keys without Ctrl, Cmd or Alt are the focused control's.
extern "C" fn on_window_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let key = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option();
    let m = info.get_key_modifiers();
    let command = m.primary_down();
    let Some(key) = key else {
        return Update::DoNothing;
    };
    // the system's BACK on a phone arrives as Escape: a step back, when there is one
    if key == VirtualKeyCode::Escape && !command && !m.alt {
        let Some(mut s) = data.downcast_mut::<CalState>() else {
            return Update::DoNothing;
        };
        let Some(step) = ui_frame::back_step(&s) else {
            return Update::DoNothing;
        };
        ui_frame::take_back_step(&mut s, step);
        info.prevent_default();
        return Update::RefreshDom;
    }
    if command && m.alt {
        let view = match key {
            VirtualKeyCode::Key1 => ViewKind::Day,
            VirtualKeyCode::Key2 => ViewKind::WorkWeek,
            VirtualKeyCode::Key3 => ViewKind::Week,
            VirtualKeyCode::Key4 => ViewKind::Month,
            VirtualKeyCode::Key5 => ViewKind::Schedule,
            VirtualKeyCode::Key6 => ViewKind::Agenda,
            _ => return Update::DoNothing,
        };
        let Some(mut s) = data.downcast_mut::<CalState>() else {
            return Update::DoNothing;
        };
        s.set_view(view);
        info.prevent_default();
        return Update::RefreshDom;
    }
    if command {
        return match key {
            VirtualKeyCode::N => {
                info.prevent_default();
                editor_ui::open_new(&mut data, &mut info, false)
            }
            VirtualKeyCode::Q if m.shift => {
                info.prevent_default();
                editor_ui::open_new(&mut data, &mut info, true)
            }
            // Closes for good, also where a closed window leaves AzCalendar running.
            VirtualKeyCode::Q => {
                if let Some(mut s) = data.downcast_mut::<CalState>() {
                    s.ringer.quitting = true;
                }
                info.prevent_default();
                info.close_window();
                Update::DoNothing
            }
            VirtualKeyCode::T => {
                let Some(mut s) = data.downcast_mut::<CalState>() else {
                    return Update::DoNothing;
                };
                let today = s.today;
                s.set_anchor(today);
                info.prevent_default();
                Update::RefreshDom
            }
            // The last delete comes back while its notice offers it (else the key is a text field's).
            VirtualKeyCode::Z if !m.shift && data.downcast_ref::<CalState>().is_some_and(|s| s.undo_offered()) => {
                info.prevent_default();
                chrome::on_undo(data, info)
            }
            VirtualKeyCode::P => {
                let Some(mut s) = data.downcast_mut::<CalState>() else {
                    return Update::DoNothing;
                };
                chrome::open_backstage(&mut s, BackstagePage::Print);
                info.prevent_default();
                Update::RefreshDom
            }
            _ => Update::DoNothing,
        };
    }
    if m.alt && matches!(key, VirtualKeyCode::Left | VirtualKeyCode::Right) {
        let Some(mut s) = data.downcast_mut::<CalState>() else {
            return Update::DoNothing;
        };
        let by = if key == VirtualKeyCode::Left { -1 } else { 1 };
        let day = views::step(s.view, s.anchor, by);
        s.set_anchor(day);
        info.prevent_default();
        return Update::RefreshDom;
    }
    Update::DoNothing
}

/// What Undo puts back.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Undo {
    /// A deleted event.
    Deleted(Event),
    /// A day a repeating event (as it was before) skips.
    Skipped(Event, NaiveDate),
}

/// The main window is made: the language and the size of the text, and what is chosen in another Azlin app from now on.
extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(kit) = data.downcast_ref::<CalState>().map(|s| s.kit.clone()) else {
        return Update::DoNothing;
    };
    kit::on_window_created(&kit, &mut info);
    at_login::offer(&kit, &mut info, LOGIN_ITEM);
    Update::RefreshDom
}

/// The window is up: pending meeting links start being sent (now and every
/// `AZCAL_SYNC_SECONDS`), reminders are looked for, and `--screen editor` opens the editor.
extern "C" fn on_app_mounted(mut data: RefAny, mut info: CallbackInfo) -> Update {
    // The files the system asks the app to open ("Open with AzCalendar", an invitation in a mail):
    // `share::on_open`. Installed with no borrow of the state held, a request that started the app is
    // delivered to it; installing it again is the same handler.
    info.set_open_handler(data.clone(), share::on_open);
    start_syncing(&mut data, &mut info);
    let open_editor = data.downcast_mut::<CalState>().is_some_and(|mut s| {
        let open = s.editor_at_start;
        s.editor_at_start = false;
        open
    });
    if open_editor {
        return editor_ui::open_new(&mut data, &mut info, false);
    }
    Update::DoNothing
}

// ==== Reminders ====

/// The next reminder to show: one whose event is still there. The others are dropped.
fn next_reminder(
    waiting: &mut VecDeque<(String, NaiveDate)>,
    is_there: impl Fn(&str) -> bool,
) -> Option<(String, NaiveDate)> {
    while let Some(next) = waiting.pop_front() {
        if is_there(&next.0) {
            return Some(next);
        }
    }
    None
}

/// Looks for due reminders (`ringing::look`): one at a time is shown in the window (an info bar
/// over the view), the others due wait until it is dismissed. Midnight moves the mark of today.
extern "C" fn on_reminder_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut guard) = data.downcast_mut::<CalState>() else {
        return TimerCallbackReturn::continue_unchanged();
    };
    let s = &mut *guard;
    let today = chrono::Local::now().date_naive();
    let new_day = s.today != today;
    s.today = today;
    let shown = ringing::look(s, &mut info.callback_info);
    if new_day || shown {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

/// What the reminder bar says: "Team sync starts at 09:00 (Room 4)".
pub(crate) fn reminder_text(s: &CalState) -> Option<String> {
    let (id, day) = s.reminder.as_ref()?;
    let e = s.events.iter().find(|e| &e.id == id)?;
    use azul_appkit::l10n::{t_args, Arg, DateStyle};
    let place = if e.location.is_empty() {
        String::new()
    } else {
        format!(" ({})", e.location)
    };
    let said_day = day_text(DateStyle::WeekdayDayMonth, *day);
    let time = e.start.format("%H:%M").to_string();
    let (key, args) = if e.all_day {
        ("azcalendar-reminder-on", vec![("day", Arg::from(said_day))])
    } else if *day == s.today {
        ("azcalendar-reminder-at", vec![("time", Arg::from(time))])
    } else {
        (
            "azcalendar-reminder-day-at",
            vec![("day", Arg::from(said_day)), ("time", Arg::from(time))],
        )
    };
    let mut args = args;
    args.push(("title", Arg::from(&e.title)));
    args.push(("place", Arg::from(place)));
    Some(t_args(key, &args))
}

pub(crate) extern "C" fn on_dismiss_reminder(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    if let Some((id, day)) = &s.reminder {
        ringing::seen(&s, &mut info, id, *day);
    }
    dismiss_reminder(&mut s);
    Update::RefreshDom
}

/// The next waiting reminder takes the shown one's place.
pub(crate) fn dismiss_reminder(s: &mut CalState) {
    s.reminder = next_reminder(&mut s.reminders_waiting, |id| s.events.iter().any(|e| e.id == id));
}

#[cfg(test)]
#[path = "reminder_queue_test.rs"]
mod reminder_queue_test;

// ==== Registering links: POST /rooms on an azul Thread, the answer on the UI thread ====

/// One pending link to register.
struct SyncJob {
    server: String,
    event_id: String,
    room_id: String,
    /// The `POST /rooms` body (`meeting::register_body`).
    body: String,
}

struct SyncInit {
    job: SyncJob,
    app: RefAny,
}

/// What the answer resumes with.
struct SyncReply {
    app: RefAny,
    event_id: String,
    room_id: String,
    server: String,
}

/// The links that still have to be registered wait for `server` from now on: the person saved it. Nobody could have joined them anywhere
/// yet.
pub(crate) fn move_links(s: &mut CalState, server: &str) {
    let moving: Vec<Event> = s
        .events
        .iter()
        // in a server's calendar: those of this app only, no stranger's
        .filter(|e| s.link_to_register(e).is_some_and(|m| m.server != server))
        .cloned()
        .collect();
    for mut e in moving {
        if let Some(m) = e.meeting.as_mut() {
            m.server = server.to_string();
        }
        if let Err(message) = s.store_event(e) {
            eprintln!("[azcalendar] {message}");
        }
    }
}

/// The most links that are registered at the same time; the next ones follow with the timer.
const LINKS_AT_ONCE: usize = 4;

/// Sends every pending link that is not on its way already and was not refused: one thread
/// each. The event's times go along in UTC, so the server keeps the room for the meeting.
pub(crate) fn sync_links(s: &mut CalState, info: &mut CallbackInfo, app: &RefAny) {
    let server = s.server.clone();
    if server.is_empty() {
        // none is set, or it was taken out: nothing is sent, also not to the one a link was made for
        return;
    }
    let jobs: Vec<SyncJob> = s
        .events
        .iter()
        .filter(|e| !s.syncing.contains(&e.id) && !s.sync_refused.contains_key(&e.id))
        .filter_map(|e| {
            let m = s.link_to_register(e)?;
            let room_id = meeting::room_id_of(m)?;
            let (starts, ends) = meeting::utc_window(&chrono::Local, e.date, e.start, e.end);
            Some(SyncJob {
                // one made while none was set goes to the one of now; its entry names it once it is there (`on_registered`)
                server: if m.server.is_empty() { server.clone() } else { m.server.clone() },
                event_id: e.id.clone(),
                body: meeting::register_body_for(m, &room_id, starts, ends),
                room_id,
            })
        })
        .take(LINKS_AT_ONCE.saturating_sub(s.syncing.len()))
        .collect();
    for job in jobs {
        eprintln!(
            "[azcalendar] registering azlin://meet/{} with {}: {}",
            job.room_id,
            job.server,
            said::words(&job.body)
        );
        s.syncing.insert(job.event_id.clone());
        let init = RefAny::new(SyncInit {
            job,
            app: app.clone(),
        });
        info.add_thread(
            ThreadId::unique(),
            Thread::create(init, RefAny::new(()), sync_thread),
        );
    }
}

/// Runs `POST /rooms` on a worker thread: `http_request` blocks here, then queues its answer,
/// which the UI thread hands to `on_registered`.
extern "C" fn sync_thread(mut init: RefAny, _sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((url, body, reply)) = init.downcast_ref::<SyncInit>().map(|i| {
        (
            format!("{}/rooms", i.job.server),
            i.job.body.clone(),
            SyncReply {
                app: i.app.clone(),
                event_id: i.job.event_id.clone(),
                room_id: i.job.room_id.clone(),
                server: i.job.server.clone(),
            },
        )
    }) else {
        return;
    };
    let _request = HttpRequestConfig::create()
        .with_timeout(HTTP_TIMEOUT_SECS)
        .with_user_agent("AzCalendar/0.1")
        .with_header("accept", "application/json")
        .http_request(
            HttpMethod::Post,
            url.as_str(),
            U8Vec::from(body.into_bytes()),
            "application/json",
            RefAny::new(reply),
            on_registered,
        );
}

/// Why the server was not reached: a key of AzCalendar's words, or the connection's own words.
fn http_error_text(e: &HttpError) -> String {
    match e {
        HttpError::Timeout => String::from("azcalendar-meet-timed-out"),
        HttpError::InvalidUrl(s)
        | HttpError::ConnectionFailed(s)
        | HttpError::TlsError(s)
        | HttpError::IoError(s)
        | HttpError::Other(s) => s.as_str().to_string(),
        other => format!("{other:?}"),
    }
}

/// The registered meeting in the server's answer, or the answer's status (`None`: the server was
/// not reached) and what to tell the user.
fn register_outcome(
    server: &str,
    room_id: &str,
    result: RefAny,
) -> Result<Meeting, (Option<u16>, azul_appkit::l10n::Text)> {
    let Some(answer) = HttpGetResult::downcast(result).into_option() else {
        return Err((
            None,
            meeting::mint_failure(server, None, "azcalendar-meet-no-answer"),
        ));
    };
    match answer.result.into_result() {
        Ok(response) => {
            let body = response
                .body_as_string()
                .into_option()
                .map(|body| body.as_str().to_string())
                .unwrap_or_default();
            match response.status_code {
                status @ (200 | 201) => meeting::registered_meeting(server, room_id, &body)
                    .map_err(|message| (Some(status), message)),
                status => Err((
                    Some(status),
                    meeting::mint_failure(server, Some(status), &body),
                )),
            }
        }
        Err(HttpError::HttpStatus(e)) => Err((
            Some(e.status_code),
            meeting::mint_failure(server, Some(e.status_code), ""),
        )),
        Err(e) => Err((
            None,
            meeting::mint_failure(server, None, &http_error_text(&e)),
        )),
    }
}

/// The answer to a registration: the event's meeting becomes the registered one (its file is
/// rewritten); a failure leaves it pending, to be sent again unless the server refused it.
extern "C" fn on_registered(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let Some((mut app, event_id, room_id, server)) = data.downcast_ref::<SyncReply>().map(|r| {
        (
            r.app.clone(),
            r.event_id.clone(),
            r.room_id.clone(),
            r.server.clone(),
        )
    }) else {
        return Update::DoNothing;
    };
    let outcome = register_outcome(&server, &room_id, result);
    let Some(mut guard) = app.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    s.syncing.remove(&event_id);
    match outcome {
        Ok(registered) => {
            let Some(event) = s.events.iter_mut().find(|e| e.id == event_id) else {
                return Update::DoNothing;
            };
            // Only the pending link this answer is for (a new meeting server may have taken it
            // over meanwhile); it keeps its invite secret, which the answer does not name.
            let pending = event
                .meeting
                .as_ref()
                .filter(|m| {
                    m.pending
                        && (m.server == server || m.server.is_empty())
                        && meeting::room_id_of(m).as_deref() == Some(room_id.as_str())
                })
                .map(|m| m.link.clone());
            let Some(pending) = pending else {
                return Update::DoNothing;
            };
            let registered = meeting::with_pending_link(registered, &pending);
            let link = registered.link.clone();
            event.meeting = Some(registered);
            // The file says so once it is rewritten (`AZCAL_SYNCED` then). Should the write not
            // land, the file still says pending: the next start sends it again, and
            // registering is idempotent.
            let event = event.clone();
            let key = event::object_key(&event.id);
            let link = said::link(&link);
            eprintln!("[azcalendar] {server} registered {link}; {key} is rewritten");
            let _ = s.store_event(event);
            s.announce_on_landing(&key, format!("AZCAL_SYNCED {link}"));
            s.sync_error = azul_appkit::l10n::Text::default();
        }
        Err((status, message)) => {
            eprintln!("[azcalendar] azlin://meet/{room_id} not registered: {message}");
            // A link moved to another meeting server meanwhile is not this server's to refuse.
            let still_here = s.events.iter().any(|e| {
                e.id == event_id
                    && e.meeting
                        .as_ref()
                        .is_some_and(|m| m.pending && (m.server == server || m.server.is_empty()))
            });
            if !still_here {
                return Update::DoNothing;
            }
            if !meeting::sync_again(status) {
                s.sync_refused.insert(event_id, message.clone());
            }
            // The week looks the same (the link still waits): redraw only for the Settings
            // sheet's status line, not every retry while the user types elsewhere.
            let shown = s.backstage == Some(BackstagePage::Options) && s.sync_error != message;
            s.sync_error = message;
            if !shown {
                return Update::DoNothing;
            }
        }
    }
    Update::RefreshDom
}

/// The user is back at the window: what another device or program changed meanwhile is read.
extern "C" fn on_window_focus(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    if let Some(mut s) = data.downcast_mut::<CalState>() {
        writes::look(&mut s, &mut info, &app);
    }
    Update::DoNothing
}

/// The timer that sends pending links again.
extern "C" fn on_sync_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let app = data.clone();
    if let Some(mut s) = data.downcast_mut::<CalState>() {
        sync_links(&mut s, &mut info.callback_info, &app);
    }
    TimerCallbackReturn::continue_unchanged()
}

/// Starts the timers that send pending links again and look for reminders (once), and sends
/// the pending links now.
fn start_syncing(data: &mut RefAny, info: &mut CallbackInfo) {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<CalState>() else {
        return;
    };
    let s = &mut *guard;
    if !s.timers_started {
        s.timers_started = true;
        let get_time = info.get_system_time_fn();
        info.add_timer(
            TimerId::unique(),
            Timer::create(app.clone(), on_sync_tick, get_time).with_interval(Duration::System(
                SystemTimeDiff::from_millis(s.sync_every_ms),
            )),
        );
        let get_time = info.get_system_time_fn();
        info.add_timer(
            TimerId::unique(),
            Timer::create(app.clone(), on_reminder_tick, get_time).with_interval(Duration::System(
                SystemTimeDiff::from_millis(REMINDER_TICK_MS),
            )),
        );
        azlin_dav_ui::start::<CalState>(&app, &mut s.from_server.page, info);
        // Every durable write: the main window starts the file threads (`writes.rs`).
        let get_time = info.get_system_time_fn();
        info.add_timer(
            TimerId::unique(),
            Timer::create(app.clone(), writes::on_write_tick, get_time).with_interval(
                Duration::System(SystemTimeDiff::from_millis(writes::WRITE_TICK_MS)),
            ),
        );
    }
    // What was missed while AzCalendar was not running rings now, not at the first tick.
    ringing::look(s, info);
    sync_links(s, info, &app);
    writes::pump(s, info, &app);
}

/// "Sync meeting links now": sends every pending link again, refused ones too.
pub(crate) extern "C" fn on_sync_now(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    s.sync_refused.clear();
    sync_links(s, &mut info, &app);
    Update::RefreshDom
}

// ==== Join meeting ====

/// An event, for a callback on its block.
pub(crate) struct EventRef {
    pub(crate) app: RefAny,
    pub(crate) id: String,
}

/// Starts AzMeet to join the meeting of `link` `at` its server, and gives its number. The debug-server port is this
/// app's own, so AzMeet does not inherit it.
fn launch_azmeet(program: PathBuf, link: &str, at: &meeting::JoinAt) -> std::io::Result<u32> {
    if !program.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            azul_appkit::l10n::t_args(
                "azcalendar-program-missing",
                &[(
                    "path",
                    azul_appkit::l10n::Arg::from(program.display().to_string()),
                )],
            ),
        ));
    }
    let env = Env::WholeOfThePerson { because: "it is another app that the person opens" };
    let run = Run::new(Program::File(program), meeting::join_args(at), env, Time::NoLimit { because: "the person closes it" });
    let run = meeting::join_env(link, at).into_iter().fold(run, |run, (name, value)| run.variable(name, value));
    let number = run.without("AZ_DEBUG").leave(|end| eprintln!("[azcalendar] AzMeet {end}"))?;
    Ok(number)
}

pub(crate) extern "C" fn on_join_meeting(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, id)) = data
        .downcast_ref::<EventRef>()
        .map(|r| (r.app.clone(), r.id.clone()))
    else {
        return Update::DoNothing;
    };
    join_meeting(&mut app, &mut info, &id)
}

/// Puts `text` on the clipboard (a link the user is to paste).
pub(crate) fn copy_text(info: &mut CallbackInfo, text: &str) {
    info.set_clipboard_content(ClipboardContent {
        plain_text: AzString::from(text),
        styled_runs: StyledTextRunVec::create(),
        html: azul::option::OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: false,
    });
}

/// What was copied last, for what is said when the clipboard has answered.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Copied {
    /// The link of a meeting, from the menu of its event.
    Link,
    /// The link, because AzMeet could not be started: the words that say both.
    Instead(azul_appkit::l10n::Text),
}

/// AzMeet could not be started (`why`) and `link` is being copied. The notice says the first and shows the link; that the link is
/// copied is said when the clipboard has taken it.
fn copied_instead(s: &mut CalState, why: &str, link: &str) {
    let args = [("why", azul_appkit::l10n::Arg::from(why)), ("link", azul_appkit::l10n::Arg::from(link))];
    s.notice = l10n::say("azcalendar-azmeet-not-started-link", &args);
    s.copying.asked(Copied::Instead(l10n::say("azcalendar-azmeet-not-started", &args)));
}

/// The clipboard has answered the last copy.
extern "C" fn on_copy_answer(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(heard) = s.copying.heard(&mut info) else {
        return Update::DoNothing;
    };
    match (heard.kept, azul_appkit::copying::trouble(heard.answer)) {
        (Copied::Link, None) => s.notice = azul_appkit::l10n::Text::key("azcalendar-link-copied"),
        (Copied::Link, Some(key)) => s.notice = azul_appkit::l10n::Text::key(key),
        (Copied::Instead(says), None) => s.notice = says,
        // The notice has the link and does not say that it was copied.
        (Copied::Instead(_), Some(_)) => return Update::DoNothing,
    }
    Update::RefreshDom
}

/// Starts AzMeet on the event `id`'s meeting (its link is copied where AzMeet cannot be started).
pub(crate) fn join_meeting(app: &mut RefAny, info: &mut CallbackInfo, id: &str) -> Update {
    let Some(mut guard) = app.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some((title, meet)) = s
        .events
        .iter()
        .find(|e| e.id == *id)
        .and_then(|e| Some((e.title.clone(), e.meeting.clone()?)))
    else {
        return Update::DoNothing;
    };
    // A phone starts no program: the system opens the room's link, and AzMeet (which the manifest names the owner of
    // azlin://meet links) opens the room on the person's own server. The event can name a web page as its link
    // (`https://<any host>/rooms/<id>`): that one is never opened, only the room it names.
    if ui_frame::phone_now(s) {
        let opened = meeting::app_link(&meet.link).is_some_and(|link| azul_appkit::files::open_link(&link).is_ok());
        if opened {
            eprintln!("[azcalendar] the system opens {}", said::link(&meet.link));
            s.notice = l10n::say(
                "azcalendar-opening-azmeet",
                &[("title", azul_appkit::l10n::Arg::from(&title))],
            );
        } else {
            copy_text(info, &meet.link);
            eprintln!("[azcalendar] no app opened {}; its link is copied instead", said::link(&meet.link));
            copied_instead(s, &azul_appkit::l10n::t("azcalendar-azmeet-no-handler"), &meet.link);
        }
        return Update::RefreshDom;
    }
    let at = match join_server::check(&meet.server, &s.server, &s.settings_text) {
        join_server::Named::Known(at) => at,
        join_server::Named::Unknown(server) => {
            s.join_asked = Some(join_server::Asked { event: id.to_string(), server });
            return Update::RefreshDom;
        }
        join_server::Named::Open(server) => {
            s.notice = join_server::refusal(&server);
            return Update::RefreshDom;
        }
        join_server::Named::Unusable => {
            s.notice = l10n::say("azcalendar-join-unusable-server", &[]);
            return Update::RefreshDom;
        }
    };
    let program = meeting::azmeet_program(
        std::env::var(meeting::AZMEET_BIN_VAR).ok().as_deref(),
        std::env::current_exe().ok().as_deref(),
    );
    let launched = match program {
        Some(program) => launch_azmeet(program, &meet.link, &at),
        None => Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            azul_appkit::l10n::t("azcalendar-program-folder-unknown"),
        )),
    };
    match launched {
        Ok(number) => {
            println!("AZCAL_JOIN_PID {number}");
            eprintln!("[azcalendar] AzMeet joins {} (pid {number})", said::link(&meet.link));
            s.notice = l10n::say(
                "azcalendar-opening-azmeet",
                &[("title", azul_appkit::l10n::Arg::from(&title))],
            );
        }
        Err(e) => {
            copy_text(info, &meet.link);
            eprintln!("[azcalendar] AzMeet not started ({e}); the link is copied instead");
            copied_instead(s, &e.to_string(), &meet.link);
        }
    }
    Update::RefreshDom
}

// ==== Start ====

fn user_data_dir() -> Option<PathBuf> {
    FilePath::get_data_dir()
        .into_option()
        .map(|dir| PathBuf::from(dir.inner.as_str()))
}

/// The meeting server the shared Azlin config names, as AzMeet resolves it (azlin-appkit's
/// `azlin_config`): `endpoints.meet` of `~/.azlin/config.json` (or of the file `AZLIN_CONFIG`
/// names), else - when none is built in (`meeting::BUILT_IN_WORKER`) - its profile's address
/// (`local`, the default: the local stack's; `AZLIN_PROFILE` picks another). `AZMEET_WORKER` is
/// AzCalendar's own layer above this one (`meeting::server_setting`).
fn shared_meeting_server() -> Option<String> {
    use azul_appkit::azlin_config::{self, AzlinConfig, Endpoint, EndpointFlags, Source};
    let home = FilePath::get_home_dir()
        .into_option()
        .map(|dir| PathBuf::from(dir.inner.as_str()));
    let path = azlin_config::config_path(
        std::env::var(azlin_config::CONFIG_VAR).ok().as_deref(),
        home.as_deref(),
    );
    let loaded = path.map(|path| {
        let (config, _problem) = AzlinConfig::load(&path);
        (path, config)
    });
    let file = loaded
        .as_ref()
        .map(|(path, config)| (path.as_path(), &config.endpoints));
    // Of the environment only the profile and whether a scene file drives the run: the meeting server's variable is weighed above.
    let env = |var: &str| {
        if var == azlin_config::PROFILE_VAR || var == azlin_config::SCENE_VAR {
            std::env::var(var).ok()
        } else {
            None
        }
    };
    let resolved = azlin_config::resolve_endpoints(file, &env, &EndpointFlags::default());
    let meet = resolved.get(Endpoint::Meet);
    if resolved.is_off(Endpoint::Meet) {
        return Some(meet_rooms::SERVER_OFF.to_string());
    }
    // the built-in server is set at build time (`AZMEET_DEFAULT_WORKER`): empty in a build without it,
    // which is the constant's value here and not the answer of every build
    #[allow(clippy::const_is_empty)]
    let none_built_in = meeting::BUILT_IN_WORKER.is_empty();
    match meet.source {
        Source::File(_) => meet.value.clone(),
        Source::Profile(_) | Source::BuiltIn if none_built_in => {
            meet.value.clone()
        }
        _ => None,
    }
}

pub fn start() {
    let args = match Args::parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(text) if text == args::HELP => {
            println!("{text}");
            return;
        }
        Err(text) => {
            eprintln!("{text}");
            std::process::exit(2);
        }
    };
    // The calendar's folder: `--data`, else `AZCAL_DATA`, else `calendar` in the data root
    // every Azlin app shares. The folder it kept before (beside that root) moves there once.
    let azlin_root = azul_appkit::data::data_root(
        None,
        std::env::var(azul_appkit::data::DATA_VAR).ok().as_deref(),
        user_data_dir(),
    );
    let setting = std::env::var(DATA_VAR).ok();
    let mut data_dir = match &args.data {
        Some(dir) => dir.clone(),
        None => event::data_dir(setting.as_deref(), &azlin_root),
    };
    let named = args.data.is_some() || setting.as_deref().is_some_and(|v| !v.trim().is_empty());
    if !named {
        if let Some(old) = event::legacy_data_dir(user_data_dir()) {
            match event::move_legacy_data_dir(&old, &data_dir) {
                Ok(true) => eprintln!(
                    "[azcalendar] moved the calendar from {} to {}",
                    old.display(),
                    data_dir.display()
                ),
                Ok(false) => {}
                // The calendar is read where it is rather than shown empty.
                Err(e) => {
                    eprintln!(
                        "[azcalendar] the calendar stays in {}: it could not move to {} ({e})",
                        old.display(),
                        data_dir.display()
                    );
                    data_dir = old;
                }
            }
        }
    }
    // The tasks are the store every Azlin app shares: with the calendar's files when a data
    // folder was named, else in AzTasks' root.
    let named_dir = args.data.clone().or_else(|| {
        std::env::var(DATA_VAR)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(|v| PathBuf::from(v.trim()))
    });
    let tasks_root = tasks::tasks_root(
        named_dir.as_deref(),
        std::env::var(tasks::TASKS_DATA_VAR).ok().as_deref(),
        std::env::var(azul_appkit::data::DATA_VAR).ok().as_deref(),
        user_data_dir(),
    );
    let kit = kit::create_kit(SPEC, ABOUT, &[], &[], args.for_kit(named_dir.as_deref()));
    let mut kit_now = kit.clone();
    let language = kit_now.downcast_ref::<kit::Kit>().map_or(LanguagePref::System, |k| k.language());
    let today = chrono::Local::now().date_naive();
    // The data folder's drive: what the start reads and `--sample` writes through, the same
    // drive the file threads write the changes through (`writes.rs`) - a `LocalDrive` on the
    // data folder today, the user's bucket later.
    let drive = azul_storage::LocalDrive::new(&data_dir);
    if args.sample {
        match sample::write(&drive, today, language.tag()) {
            Ok(0) => eprintln!("[azcalendar] --sample: the calendar has events, nothing added"),
            Ok(n) => eprintln!("[azcalendar] --sample: {n} sample events written"),
            Err(e) => eprintln!("[azcalendar] --sample: {e}"),
        }
    }
    let mut data = SharedFolder::new(store::TAG_DATA, &data_dir, "", store::DATA_RULES);
    let data_changes = data.read_now().unwrap_or_else(|e| {
        eprintln!("[azcalendar] {} could not be read: {e}", data_dir.display());
        Vec::new()
    });
    let now = chrono::Local::now().naive_local();
    match tasks::migrate_old_folder(&data_dir, &tasks_root, now) {
        Ok(0) => {}
        Ok(n) => eprintln!(
            "[azcalendar] {n} task(s) of the old To-Do bar moved into {}",
            tasks_root.display()
        ),
        Err(e) => eprintln!("[azcalendar] the old To-Do bar's tasks could not be moved: {e}"),
    }
    let mut todo = SharedFolder::new(store::TAG_TASKS, &tasks_root, azul_pim::task::TASKS_DIR, store::TASK_RULES);
    let task_changes = todo.read_now().unwrap_or_else(|e| {
        eprintln!("[azcalendar] the tasks in {} could not be read: {e}", tasks_root.display());
        Vec::new()
    });
    let saved = settings::read(&drive);
    if let Some(text) = &saved {
        data.saw(settings::FILE_NAME, text.clone().into_bytes());
    }
    let text = saved.as_deref().unwrap_or_default();
    let server = meeting::server_setting(
        args.worker.as_deref(),
        saved.as_deref(),
        std::env::var(meeting::WORKER_VAR).ok().as_deref(),
        shared_meeting_server().as_deref(),
        meeting::BUILT_IN_WORKER,
    );
    let hour_px = settings::hour_px(text).unwrap_or(week::DEFAULT_HOUR_PX);
    let hidden = settings::value(text, settings::HIDDEN_CALENDARS_KEY)
        .map(calendars::hidden_of)
        .unwrap_or_default();
    // The phone's layout asked for on a desktop (`AZCAL_FORM=phone`: the scenarios and the pictures)
    // is a phone's window; a phone starts on one day, a desktop on the week.
    let form = ui_frame::form_of(std::env::var(ui_frame::FORM_VAR).ok().as_deref());
    let phone_start = ui_frame::is_phone(form, 0.0, ui_frame::touch_platform())
        || (form == azul::widgets::FormFactor::Auto && ui_frame::touch_platform());
    let mut view = settings::value(text, settings::VIEW_KEY)
        .and_then(ViewKind::from_name)
        .unwrap_or_else(|| ui_frame::default_view_for(phone_start));
    let show_preview = settings::flag(text, settings::PREVIEW_KEY).unwrap_or(true);
    let nav_folded = settings::flag(text, settings::NAVIGATION_FOLDED_KEY).unwrap_or(false);
    let keep_running = settings::flag(text, settings::KEEP_RUNNING_KEY).unwrap_or(true);
    let memory = azul_storage::Drive::get(&drive, reminders::FILE_NAME)
        .map(|bytes| reminders::Memory::read(&bytes))
        .unwrap_or_default();
    // The window's locale decides once it is laid out.
    let week_first = azul_pim::dates::first_weekday(language.tag());
    let mut backstage = None;
    let mut editor_at_start = false;
    match args.screen {
        Some(Screen::View(v)) => view = v,
        Some(Screen::Backstage(page)) => backstage = Some(page),
        Some(Screen::Editor) => editor_at_start = true,
        None => {}
    }
    let anchor = args.date.unwrap_or(today);
    let sync_seconds = std::env::var(SYNC_VAR)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(SYNC_SECONDS);
    let azlin_root = azul_appkit::data::data_root(
        named_dir.as_deref(),
        std::env::var(azul_appkit::data::DATA_VAR).ok().as_deref(),
        user_data_dir(),
    );
    let mut state = CalState {
        from_server: server_events::ServerEvents::new(user_data_dir(), &azlin_root, &data_dir),
        data_dir,
        data,
        todo,
        todo_book: outside::TodoBook::default(),
        server_text: server.clone(),
        server,
        events: Vec::new(),
        calendars: vec![Calendar::default_calendar()],
        hidden,
        tasks: Vec::new(),
        tasks_root,
        today,
        view,
        anchor,
        week_first,
        nav_month: (anchor.year(), anchor.month()),
        selected: None,
        form,
        sidebar: ui_frame::initial_sidebar(form, ui_frame::touch_platform(), nav_folded),
        nav_folded,
        window_width: 0.0,
        show_preview,
        preview_size: 0.0,
        sheet: None,
        importer: azul_importer::ui::Host::default(),
        goto_editing: false,
        goto_text: String::new(),
        jump_draft: None,
        undo: None,
        undo_says: azul_appkit::l10n::Text::default(),
        kit: kit.clone(),
        // File, the location, is the first tab and the one the window starts on
        ribbon_tab: 0,
        backstage,
        join_asked: None,
        notice: azul_appkit::l10n::Text::default(),
        copying: azul_appkit::copying::Copying::default(),
        bar: azul_appkit::command_bar::BarState::default(),
        queued_commands: Vec::new(),
        search_hits: Vec::new(),
        search_at: 0,
        hour_px,
        draft: None,
        drafts_made: 0,
        press: None,
        last_pinch_scale: None,
        popover_closed_at: None,
        zoom_save_queued: false,
        syncing: BTreeSet::new(),
        sync_refused: BTreeMap::new(),
        sync_error: azul_appkit::l10n::Text::default(),
        sync_every_ms: sync_seconds.saturating_mul(1000),
        timers_started: false,
        server_error: String::new(),
        editor: None,
        editor_occurrence: None,
        editors_opened: 0,
        editor_at_start,
        editor_opened: None,
        editor_event: None,
        editor_asking: false,
        data_writes: WriteQueue::new(),
        task_writes: WriteQueue::new(),
        data_flight: writes::InFlight::default(),
        task_flight: writes::InFlight::default(),
        settings_text: text.to_string(),
        close_hold: CloseHold::default(),
        on_landing: Vec::new(),
        shares: Vec::new(),
        import_pending: None,
        open_queue: VecDeque::new(),
        import_notify: false,
        import_path: String::new(),
        import_calendar: 0,
        export_path: String::new(),
        export_calendar: 0,
        io_message: String::new(),
        io_failed: false,
        calendar_name: String::new(),
        calendar_error: String::new(),
        calendar_typed: None,
        print: print::Settings::for_view(view, anchor, week_first),
        print_preview: print_ui::Preview::default(),
        print_note: print_ui::PrintNote::Quiet,
        ringer: ringing::Ringer::new(memory),
        keep_running,
        reminder: None,
        reminders_waiting: VecDeque::new(),
    };
    outside::take_data(&mut state, &data_changes);
    outside::take_tasks(&mut state, task_changes);
    eprintln!(
        "[azcalendar] {} event(s), {} calendar(s) in {}; meeting server: {}; {hour_px} px an hour",
        state.events.len(),
        state.calendars.len(),
        state.data_dir.display(),
        state.server,
    );
    state.announce_view();
    // The look that was chosen in any Azlin app, the kit's icons and the typeface; flora when nobody chose.
    let mut config = kit::app_config(&kit);
    // AzCalendar's words and appkit's, the engine's locale deciding.
    let _words = l10n::register(&mut config);
    // The data a phone cannot be started with (it has no command line for `--sample`): the scenario
    // files and the debug server load it through an op.
    e2e_ops::register_ops(&mut config);
    let state = RefAny::new(state);
    // A click on a reminder, also the one that starts AzCalendar.
    config.set_notification_handler(state.clone(), ringing::on_notification as CallbackType);
    let app = azlin_app_identity::this_app!().create_app(state, config);
    let size = if form == azul::widgets::FormFactor::Phone {
        ui_frame::PHONE_WINDOW
    } else {
        (1280.0, 900.0)
    };
    // where and as big as the person left it
    let mut window = kit::window_options(&kit, layout, size, MIN_WINDOW, on_window_created);
    window.window_state.window_id = AzString::from(MAIN_WINDOW_ID);
    app.run(window);
}

/// The Android entry: the loaded library's constructor starts the app (the other phone apps do the same).
#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn azul_android_init() {
    start();
}

#[cfg(test)]
mod mode_tests {
    use super::*;

    /// Every `#rgb` / `#rgba` / `#rrggbb` / `#rrggbbaa` colour written into `css`.
    fn fixed_colours(css: &str) -> Vec<String> {
        let bytes = css.as_bytes();
        let mut found = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] != b'#' {
                i += 1;
                continue;
            }
            let digits = bytes[i + 1..]
                .iter()
                .take_while(|c| c.is_ascii_hexdigit())
                .count();
            if matches!(digits, 3 | 4 | 6 | 8) {
                found.push(css[i..=i + digits].to_string());
            }
            i += 1 + digits;
        }
        found
    }

    /// The page's chrome and text are the desktop's palette of the mode the window is in, like
    /// the widgets on it: a fixed light surface put the dark-mode Buttons (a translucent white
    /// face, white ink) on white, where they vanished.
    #[test]
    fn the_page_chrome_and_its_text_are_system_colours_in_light_and_dark() {
        for (name, css) in [
            ("BODY", BODY),
            ("LINE", LINE),
            ("LABEL", LABEL),
            ("POPOVER", POPOVER),
            ("PAGE", PAGE),
            // The error ink is the desktop's danger colour (`system:danger`), whose
            // night twin the palette carries.
            ("ERROR", ERROR),
        ] {
            let fixed = fixed_colours(css);
            assert!(
                fixed.is_empty(),
                "{name} paints {fixed:?} in both modes; it must follow the window's mode \
                 (a `system:` colour): {css}"
            );
        }
    }

    /// A colour of the app's own (an accent tint, the notice, the error red) is chosen for a
    /// light page; each carries the twin it takes on a dark one.
    #[test]
    fn every_colour_of_the_apps_own_has_a_dark_twin() {
        for (name, css) in [
            ("TODAY_PAINT", TODAY_PAINT),
            ("OTHER_MONTH_PAINT", OTHER_MONTH_PAINT),
            ("SELECTED_RING", SELECTED_RING),
            ("DRAFT_PAINT", DRAFT_PAINT),
            ("DRAFT_TITLE", DRAFT_TITLE),
            ("PREVIEW_SURFACE", print_ui::PREVIEW_SURFACE),
        ] {
            assert!(
                !fixed_colours(css).is_empty(),
                "{name} names a colour of its own: {css}"
            );
            assert!(
                css.contains("@media (prefers-color-scheme: dark) {"),
                "{name} has no dark twin: {css}"
            );
        }
        assert!(
            fixed_colours(DAY_PAINT).is_empty(),
            "a day is the desktop's surface"
        );
        assert!(
            fixed_colours(SECONDARY).is_empty(),
            "secondary ink is the desktop's"
        );
    }
}
