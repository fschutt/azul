//! The main window's content: the ribbon, the message list, the message, the footer and
//! File's pages, in azul's app frame (`ui_frame.rs`).
//!
//! ```text
//! tab strip (the title bar): File (the location) | Home | Send / Receive | Folder | View
//! sidebar (accounts'   | message list          | Preview: the message
//!  folder trees, the   | (grouped two-line rows;| itself, its details
//!  module buttons,     |  the search is row 3 of| behind (?) buttons)
//!  rail: quick access) |  the Home band)        |
//! footer: only while there is something to say (a notice, a Send / Receive that runs, failed or waits)
//! ```
//!
//! The ribbon keeps Outlook 2010's tabs, control kind for control kind (see [`ribbon`]): Home's
//! New | Delete | Respond | Quick Steps | Move | Tags | Find, Send / Receive, Folder, View. File
//! is the first tab and shows the LOCATION (`ui_location.rs`); File's pages (Info, Print, Help,
//! Options, Exit, `ui_backstage.rs`) are the body of the frame while FILE is the selected tab, and
//! File > Options is a window of its own (`ui_options.rs`).
//!
//! With no account the window is the same, empty: the message list says "No account yet" and
//! offers Add Account (the wizard, `ui_account.rs`), and the sidebar shows Local Folders (Drafts,
//! Sent Items, Outbox): where the mail written without an account goes (New E-mail needs none,
//! `ui_compose.rs`).
//!
//! Everything is the toolkit's: `AppFrame` with its `Sidebar`, `Preview` and `ActionSheet`, `Ribbon`,
//! `SummaryList`, `ToDoBar`, `StatusBar`, inside a
//! `ShellThemeScope`; the app theme (flat / flora) and the mode (light / dark) are azul's,
//! switched from the View tab.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, ComboBoxOnSelectCallbackType,
        ModalOnCloseCallbackType, SummaryListOnEventCallbackType,
        ResumeCallbackType, RibbonGalleryOnSelectCallbackType, RibbonOnTabClickCallbackType,
        StandardDialogOnEventCallbackType, TimerCallbackInfo, TimerCallbackReturn, ToDoBarOnEventCallbackType,
        WriteBackCallbackType,
    },
    dom::VirtualKeyCode,
    error::ResultRawImageDecodeImageError,
    http::{HttpBytesResult, HttpRequestConfig},
    image::{ImageRef, RawImage},
    menu::{Menu, MenuItem, MenuItemIcon, MenuItemState, MenuPopupPosition, StringMenuItem},
    option::{OptionMenuItemIcon, OptionThreadSendMsg},
    prelude::*,
    shells::ShellEmptyState,
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    vec::U8VecRef,
    widgets::{
        AboutDialog, CheckBoxState, ComboBox, ComboBoxState, SummaryList,
        SummaryListEvent, Modal, ModalState, StandardDialogEvent,
        SummaryListEventKind, SummaryRow,
        Ribbon, RibbonArrow, RibbonButton, RibbonGallery,
        RibbonGalleryCell, RibbonGroup, RibbonItem, RibbonStyle, RibbonTab,
        StatusBarSegment, StatusBarSyncKind,
        SummaryListMark, TabStyle, ToDoBar, ToDoBarEvent, ToDoBarEventKind, ToDoTask,
    },
};

use azul_appkit::l10n::{label, t, t_args, t_label, Arg};

use crate::{
    compose::ComposeKind,
    folders::Role,
    html, ids,
    listing::{self, ListRow},
    message, pictures, ui_account, ui_ai_rules, ui_ask, ui_backstage, ui_compose, ui_frame,
    ui_location, ui_options, ui_share, with_app, MailApp, SyncState,
};

/// The libraries AzMail is built on and their licences (the About box, File > Help): the icon
/// sets in the build are the kit's ([`azul_appkit::about::ICON_CREDITS`]).
pub(crate) fn credits() -> Vec<(&'static str, &'static str)> {
    let mut credits = vec![("azul", "MIT")];
    credits.extend_from_slice(azul_appkit::about::ICON_CREDITS);
    credits.extend([
        ("imap", "MIT / Apache-2.0"),
        ("mail-parser", "MIT / Apache-2.0"),
        ("micromail", "MIT"),
        ("rustls", "MIT / Apache-2.0 / ISC"),
    ]);
    credits
}

/// The view settings remembered across restarts (the kit's settings.json `values`).
pub(crate) const SET_READING_PANE: &str = "reading_pane";
pub(crate) const SET_TODO_BAR: &str = "todo_bar";
pub(crate) const SET_NAVIGATION_COLLAPSED: &str = "navigation_collapsed";
pub(crate) const SET_PLAIN_TEXT: &str = "plain_text";
pub(crate) const SET_NEWEST_FIRST: &str = "newest_first";
/// Download only recent mail at the first Send/Receive of a folder (default on), how many months and how
/// many messages at most (settings.json: `window_months`, `window_max`; 0 leaves a limit out).
pub(crate) const SET_THREADS: &str = "threads";
pub(crate) const SET_ISP_DATABASE: &str = "isp_database";
/// The category chips over the Inbox (beta, default off).
pub(crate) const SET_CHIPS: &str = "show_categories";
pub(crate) const SET_RECENT_ONLY: &str = "recent_only";
pub(crate) const SET_WINDOW_MONTHS: &str = "window_months";
pub(crate) const SET_WINDOW_MAX: &str = "window_max";
pub(crate) const SET_ZOOM: &str = "zoom";

/// The reading pane's zoom: its range in percent, and one click of Zoom Out / Zoom In.
pub(crate) const ZOOM_MIN: f32 = 50.0;
pub(crate) const ZOOM_MAX: f32 = 200.0;
const ZOOM_STEP: f32 = 10.0;

/// The zoom a settings.json value names: a number in percent, inside the range; 100 when there
/// is none or it is no number.
pub(crate) fn zoom_setting(value: Option<&str>) -> f32 {
    value
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|z| z.is_finite())
        .map_or(100.0, |z| z.clamp(ZOOM_MIN, ZOOM_MAX))
}

/// The window of the first Send/Receive of a folder as the settings say it: `recent_only` off is none
/// (everything is downloaded); months and messages are numbers, a limit of 0 is left out, and a number that
/// is no number is the default.
pub(crate) fn window_setting(
    recent_only: bool,
    months: Option<&str>,
    max_messages: Option<&str>,
) -> Option<crate::sync::Window> {
    let number = |value: Option<&str>, default: u32, most: u32| {
        value
            .and_then(|v| v.trim().parse::<u32>().ok())
            .map_or(default, |n| n.min(most))
    };
    recent_only.then(|| crate::sync::Window {
        months: number(months, crate::sync::Window::RECENT.months, 1200),
        max_messages: number(max_messages, crate::sync::Window::RECENT.max_messages, 1_000_000),
    })
}

/// The View tab's switches and the reading pane's zoom as `settings` (the kit's settings.json
/// values) have them: read at the start, and again after File > Options' Cancel put the
/// settings back (the Options window's reload, `ui_options.rs`).
pub(crate) fn read_view_settings(s: &mut MailApp, settings: &azul_appkit::AppSettings) {
    let view = |key: &str, default: bool| settings.get_bool(key, default);
    s.nav_collapsed = view(SET_NAVIGATION_COLLAPSED, false);
    s.sidebar = azul_appkit::form::initial_sidebar(s.form, azul_appkit::form::touch_platform(), s.nav_collapsed);
    s.show_reading = view(SET_READING_PANE, true);
    s.show_todo = view(SET_TODO_BAR, true);
    s.plain_text = view(SET_PLAIN_TEXT, false);
    s.threads = view(SET_THREADS, true);
    s.isp_database = view(SET_ISP_DATABASE, false);
    let chips = view(SET_CHIPS, false);
    if chips != s.show_chips {
        s.show_chips = chips;
        s.category = None;
        s.reload_messages();
    }
    s.announcer.hide_content = !view(crate::announce::SET_NOTIFY_CONTENT, true);
    s.announcer.off = s
        .accounts
        .iter()
        .filter(|account| !view(&crate::announce::setting(&account.id), true))
        .map(|account| account.id.clone())
        .collect();
    s.app_ids = crate::ui_migrate::app_ids_setting(settings);
    s.migration_method = crate::ui_migrate::method_setting(settings.get(crate::ui_migrate::SET_MIGRATION_METHOD));
    s.window = window_setting(
        view(SET_RECENT_ONLY, true),
        settings.get(SET_WINDOW_MONTHS),
        settings.get(SET_WINDOW_MAX),
    );
    s.zoom = zoom_setting(settings.get(SET_ZOOM));
    let newest_first = view(SET_NEWEST_FIRST, true);
    if newest_first != s.newest_first {
        s.newest_first = newest_first;
        s.first_row = 0;
        s.rebuild_view();
    }
}

/// `zoom` moved by `steps` clicks of the View tab's Zoom Out / Zoom In (negative: out), inside the
/// range.
fn zoom_by(zoom: f32, steps: f32) -> f32 {
    (zoom + steps * ZOOM_STEP).clamp(ZOOM_MIN, ZOOM_MAX)
}

/// Sets the reading pane's zoom and remembers it across restarts (the kit's settings.json).
fn set_zoom(s: &mut MailApp, info: &mut CallbackInfo, zoom: f32) {
    s.zoom = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
    azul_appkit::ui::set_value(&s.kit, info, SET_ZOOM, &format!("{}", s.zoom));
}

/// Rows the list renders at once around what is in view (the list is virtualised).
const LIST_WINDOW: usize = 200;
/// A message row's height in the list, px at text scale 1.0. The rows are exactly this tall (4 rem, so
/// they grow with the system's text size): that is what lets the list know where every row of a
/// mailbox of thousands stands and name the row at the top edge exactly. 64 holds a row's two lines
/// and its padding in both themes at every text scale.
const ROW_HEIGHT: usize = 64;
/// A phone's rows are denser: two lines in 44 pt, a finger's size, with the strip 20 pt.
const ROW_HEIGHT_PHONE: usize = 44;
const GROUP_HEIGHT_PHONE: usize = 20;
/// A date group's strip height in the list, px at text scale 1.0 (1.5 rem).
const GROUP_HEIGHT: usize = 24;

/// Plain-text lines shown at most.
const MAX_LINES: usize = 3000;
/// Quote bar colours by level (1, 2, 3, then again).
const QUOTE_COLOURS: [&str; 4] = ["#2f6db0", "#2e7d32", "#8e24aa", "#b36b00"];
/// A quoted line under flora, every level: flora.css's `blockquote` - set off by a thread of
/// brass in the margin (`system:link`, the brass ink), in the quiet ink, in italic. After the
/// flat colours, which it outranks under flora.
const FLORA_QUOTE: &str = "@theme(flora) { border-left-color: system:link; \
                           color: system:secondary-text; font-style: italic; }";
/// The paper a plain-text mail is read on: white with dark text in either mode, like a mail
/// without dark rules (`html.rs`). Under flora ([`FLORA_PAPER`]) flora's field paper and ink,
/// by day and at night.
const PAPER: &str = "display: flex; flex-direction: column; padding: 12px 16px; \
                     background: #ffffff; color: #1a1a1a;";
/// [`PAPER`] under flora: a plain-text mail has no colours of its own to keep light, so it
/// lies on flora's field paper in the ink of the mode (the `system:` keywords flora names);
/// its text inherits the reading pane's Garamond.
const FLORA_PAPER: &str =
    "@theme(flora) { background: system:background; color: system:text; }";
/// An error line in the reading pane: Material red under flat; flora's clay stone by day and
/// its glow at night under flora (the red read 2.4:1 on the night leaf).
const ERROR_LINE: &str = "padding: 16px; color: system:danger;";
/// The plain-text paper's font size and a line's height at 100 %, in px at the default root size.
const PAPER_FONT_SIZE: f32 = 14.0;
const PAPER_LINE_HEIGHT: f32 = 18.0;
/// The engine's default root font size, the unit of `rem`: the paper's sizes are written in `rem`
/// (14 px is 0.875 rem), so a root size that follows the system text size reaches the mail's text.
const ROOT_FONT_SIZE: f32 = 16.0;

// ==== The window ====

/// The main window's layout: azul's app frame (File's pages are its body while FILE is the selected tab).
pub(crate) extern "C" fn layout_main(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // Reading the mode makes a light / dark switch rebuild the window; the layout's language
    // says the words (a switch of it too).
    let _mode = info.get_mode();
    let app = data.clone();
    // Whether this window is a phone's (the engine's rule, asked while the DOM is built): what an
    // event handler asks, and the form the sidebar's state follows.
    if let Some(mut s) = data.downcast_mut::<MailApp>() {
        let s = &mut *s;
        s.phone = azul_appkit::form::phone_of(s.form);
        let rail = s.nav_collapsed || azul_appkit::form::touch_platform();
        ui_frame::follow_form(&mut s.form_seen, &mut s.sidebar, s.phone, rail);
    }
    let Some(guard) = data.downcast_ref::<MailApp>() else {
        return Dom::create_body();
    };
    let s = &*guard;
    // File > Options is a window of its own (`ui_options.rs`): this one stays as it is.
    Dom::create_body()
        .with_css(crate::WINDOW_BODY_CSS)
        .with_child(ui_frame::window(s, &app, &info))
        .with_callback(
            EventFilter::Window(WindowEventFilter::KeyringResult),
            app.clone(),
            crate::on_keyring_result,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
            app.clone(),
            on_main_key,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::Resized),
            app.clone(),
            on_main_resized,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::CloseRequested),
            app,
            on_main_close_requested,
        )
}

/// The main window is asked to close: a secret AzMail put on the clipboard (the bridge's
/// password) does not outlive it - the clear timer of the window would never fire
/// (X-DELTA-AZDRIVE-KEYS-24). The close itself goes on.
extern "C" fn on_main_close_requested(_data: RefAny, mut info: CallbackInfo) -> Update {
    azul_appkit::secret_clipboard::forget_copied(&mut info);
    Update::DoNothing
}

/// The banner over an Azlin account whose drive is banned: why, the hours left to migrate (the
/// kit's words, AzDrive's too), and that AzMail sends nothing from it.
pub(crate) fn ban_bar(s: &MailApp) -> Option<Dom> {
    let account = s.current_account()?;
    let text = azul_appkit::l10n::t_text(&s.sending_refused(&account.id)?);
    Some(
        Dom::create_div()
            .with_id(crate::ids::BAN_BAR)
            .with_css(
                "display: flex; flex-direction: row; align-items: center; padding: 8px 12px; \
                 background: #FDE7E9; color: #5C0F14; font-size: 0.8125rem;",
            )
            .with_child(Dom::create_span_with_text(text.as_str())),
    )
}

/// The shown folder's label ("Inbox", "Sent Items").
pub(crate) fn current_folder_label(s: &MailApp) -> Option<String> {
    let index = s.current?;
    let key = s.folder.as_ref()?;
    s.folders
        .get(index)?
        .iter()
        .find(|f| &f.key == key)
        .map(listing::label_of)
}

/// The main window is up: what `--screen compose` / `reply` / `options` asked for opens over
/// it, and the kit's `--shot` timer starts - in the window the screen is (a message window and
/// File > Options start it themselves once they are up), else here.
pub(crate) extern "C" fn on_main_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, |s, app| {
        // what the system asks the app to open (a `mailto:` link): once, here
        info.set_open_handler(app.clone(), crate::ui_open::on_open);
        // the window's clock: marks set on the server, Send / Receive by itself
        crate::ui_tick::start(&mut info, &app);
        azul_appkit::spelling::attach(&s.spelling, &mut info, &app, ui_compose::spelling::HOOKS);
        // Here and not at the start: before the app exists the library reads no test switch, and the sample's keys
        // would be asked of the system's own keyring.
        #[cfg(feature = "test-hooks")]
        crate::sample_crypt::fill(s);
        let for_the_first_message = app.clone();
        match s.screen {
            crate::args::Screen::Compose => {
                ui_compose::open_compose(s, &mut info, app, ComposeKind::New);
            }
            crate::args::Screen::Reply => {
                // The newest message of the shown folder.
                let first = s.rows.iter().find_map(|row| match row {
                    ListRow::Message(uid) => Some(*uid),
                    ListRow::Group(_) => None,
                });
                match first {
                    Some(uid) => {
                        let _ = s.open_message(uid);
                        ui_compose::open_compose(s, &mut info, app, ComposeKind::Reply);
                    }
                    // Nothing to answer: the screenshot is this window's.
                    None => azul_appkit::ui::on_window_created(&s.kit, &mut info),
                }
            }
            crate::args::Screen::Options => {
                let category = ui_options::launch_category(s);
                ui_options::open(s, &mut info, &category);
            }
            _ => azul_appkit::ui::on_window_created(&s.kit, &mut info),
        }
        // a phone shows the message at the top of the list from the start (`on_start_peek`)
        s.peek_armed = true;
        arm_start_peek(&mut info, for_the_first_message);
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// How often the first message waits for a layout that is a phone's, ms.
const START_PEEK_MS: u64 = 50;
/// How many times it waits before it gives up (the window never had a layout).
const START_PEEK_TRIES: usize = 40;
/// How many times it waits for a window that is no phone's yet.
const START_PEEK_GRACE: usize = 6;

/// Starts the timer of [`on_start_peek`].
fn arm_start_peek(info: &mut CallbackInfo, app: RefAny) {
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(app, on_start_peek, get_time)
            .with_interval(Duration::System(SystemTimeDiff::from_millis(START_PEEK_MS))),
    );
}

/// The window was resized: a window that was no phone's when it opened and is one now (a display
/// preset, a window made narrow) still gets its first message, so the timer starts again while
/// none was shown.
extern "C" fn on_main_resized(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let due = with_app(&mut data, |s, _| {
        let due = !s.peeked && !s.peek_armed && s.module == 0;
        s.peek_armed |= due;
        due
    })
    .unwrap_or(false);
    if due {
        arm_start_peek(&mut info, app);
    }
    Update::DoNothing
}

/// A phone starts with the message at the top edge of the list in the Preview, as the wireframe has
/// it: the pane is never an empty hint. The message is shown without being marked read.
///
/// A layout says whether the window is a phone's, so the timer waits for one that is. A tap or a
/// scroll before the tick has shown a message already, and then nothing happens. A window that is
/// no phone's ends the timer: [`on_main_resized`] starts it again when the window changes.
extern "C" fn on_start_peek(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let tries = info.call_count;
    let mut callback_info = info.callback_info;
    let outcome = with_app(&mut data, |s, app| {
        s.form_seen?;
        if s.peeked || s.module != 0 {
            return Some(false);
        }
        // a window that is no phone's yet gets a moment: a resize is on its way to the layout
        if !s.phone {
            return (tries >= START_PEEK_GRACE).then_some(false);
        }
        // a phone whose list has no message yet waits for the sync
        let (row, uid) = crate::nav::first_message(&s.rows)?;
        s.selection = azul::widgets::ListSelection::create().apply(row as u64, false, false);
        follow_top(s, &mut callback_info, &app, uid);
        Some(true)
    })
    .flatten();
    let done = outcome.is_some() || tries > START_PEEK_TRIES;
    if done {
        let _ = with_app(&mut data, |s, _| s.peek_armed = false);
    }
    match outcome {
        Some(true) => TimerCallbackReturn::terminate_and_refresh_dom(),
        _ if done => TimerCallbackReturn::terminate_unchanged(),
        _ => TimerCallbackReturn::continue_unchanged(),
    }
}

/// Window keys: Ctrl/Cmd+N new mail, Ctrl/Cmd+R reply, Ctrl/Cmd+Shift+R reply all, Ctrl/Cmd+Shift+F
/// forward (Ctrl/Cmd+F is the shared search bar's), F9 Send / Receive, Escape (the system's BACK arrives as one) closes the nearest layer:
/// the phone's sheet, the backstage (the open drawer of a phone closes itself); the kit's keys open
/// File > Options' window - Ctrl/Cmd+, at the Mail page, F1 at the shortcuts (the window handles them itself
/// once it is open, `ui_options.rs`).
extern "C" fn on_main_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let keyboard = info.get_current_keyboard_state();
    let Some(key) = keyboard.current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let modifiers = info.get_key_modifiers();
    let primary = modifiers.primary_down();
    let action = match key {
        VirtualKeyCode::N if primary => Action::NewMail,
        VirtualKeyCode::R if primary && modifiers.shift => Action::ReplyAll,
        VirtualKeyCode::R if primary => Action::Reply,
        VirtualKeyCode::F if primary && modifiers.shift => Action::Forward,
        VirtualKeyCode::Comma if primary => Action::Options,
        VirtualKeyCode::F1 => Action::Shortcuts,
        VirtualKeyCode::F9 => Action::SendReceive,
        VirtualKeyCode::Escape => Action::Back,
        _ => return Update::DoNothing,
    };
    if matches!(action, Action::Options | Action::Shortcuts) {
        info.prevent_default();
    }
    run_action(&mut data, &mut info, action)
}

// ==== The About box and File > Options' Mail page ====

/// File > Help > About AzMail: the standard About dialog (the kit's About facts, the libraries
/// AzMail is built on) in a modal over the window. The keyboard shortcuts are the kit's table
/// (F1).
pub(crate) fn about_dialog(app: &RefAny) -> Dom {
    let about = crate::args::ABOUT;
    let version = format!("{} {}", t("kit-about-version"), about.version);
    let dialog = AboutDialog::create(about.name, version)
        .with_icon("mail")
        .with_description(azul_appkit::l10n::app_word("AzMail", "about-summary", about.summary))
        .with_labels(label("azmail-about-credits"), label("kit-button-ok"))
        .with_on_event(app.clone(), on_about_event as StandardDialogOnEventCallbackType);
    let dialog = credits()
        .into_iter()
        .fold(dialog, |dialog, (name, license)| dialog.with_credit(name, license));
    Modal::create(dialog.dom())
        .with_title(t_args("kit-about-title", &[("app", Arg::from(about.name))]))
        .with_open(true)
        .with_on_close(app.clone(), on_about_closed as ModalOnCloseCallbackType)
        .dom()
}

/// The About dialog's OK.
extern "C" fn on_about_event(mut data: RefAny, _info: CallbackInfo, _event: StandardDialogEvent) -> Update {
    with_app(&mut data, |s, _| {
        s.about_open = false;
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// The About dialog's modal closed (its close button, Escape).
extern "C" fn on_about_closed(mut data: RefAny, _info: CallbackInfo, _state: ModalState) -> Update {
    with_app(&mut data, |s, _| {
        s.about_open = false;
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// File > Options' own categories ("Mail" and "On-device AI", before the kit's Appearance, Data,
/// Shortcuts, About): the View tab's switches as check boxes, as Outlook's Options dialog has its
/// Mail page, and the models that sort the mail (azlin-appkit's `ai_page`). The page is in a window
/// of its own (`ui_options.rs`).
pub(crate) fn mail_options(s: &MailApp, app: &RefAny) -> Vec<azul_appkit::ui::AppSection> {
    let check = |label: &str, on: bool, action: Action, id: AzString| {
        azul_appkit::ui::row(
            label,
            CheckBox::create(on)
                .with_on_toggle(
                    action_ref(app, action),
                    on_option_toggle as CheckBoxOnToggleCallbackType,
                )
                .dom()
                .with_id(id),
        )
    };
    let ai = azul_appkit::ui::AppSection {
        category: 1,
        title: String::from("azmail-category-on-device-ai"),
        content: azul_appkit::pieces::column(
            "",
            vec![
                azul_appkit::ai_page::content(&s.ai),
                azul_appkit::look::section("azmail-ai-sort-title", ui_ai_rules::section(s, app)),
            ],
        ),
    };
    let spelling = azul_appkit::ui::AppSection {
        category: 0,
        title: String::from("spell-title"),
        content: azul_appkit::spelling::content(&s.spelling),
    };
    vec![azul_appkit::ui::AppSection {
        category: 0,
        title: String::from("azmail-category-mail"),
        content: azul_appkit::pieces::column(
            "",
            vec![
                check("azmail-cmd-reading-pane", s.show_reading, Action::ToggleReading, ids::OPTION_READING_PANE),
                check("azmail-cmd-todo-bar", s.show_todo, Action::ToggleTodo, ids::OPTION_TODO_BAR),
                check(
                    "azmail-cmd-navigation-pane",
                    !s.nav_collapsed,
                    Action::ToggleNavigation,
                    ids::OPTION_NAVIGATION_PANE,
                ),
                check("azmail-newest-on-top", s.newest_first, Action::ReverseSort, ids::OPTION_NEWEST_FIRST),
                check("azmail-option-plain-text", s.plain_text, Action::PlainText, ids::OPTION_PLAIN_TEXT),
                check("azmail-option-threads", s.threads, Action::ToggleThreads, ids::OPTION_THREADS),
                check("azmail-option-isp-database", s.isp_database, Action::IspDatabase, ids::OPTION_ISP_DATABASE),
                check("azmail-option-chips", s.show_chips, Action::ToggleChips, ids::OPTION_CHIPS),
                check("azmail-option-recent-only", s.window.is_some(), Action::RecentOnly, ids::OPTION_RECENT_ONLY),
                azul_appkit::look::section("azmail-option-notify", notify_options(s, app)),
                azul_appkit::ui::row("azmail-option-migration-method", crate::ui_migrate::method_picker(s, app)),
                azul_appkit::ui::note("azmail-option-note"),
            ],
        ),
    }, spelling, ai]
}

/// Whose new mail the system announces, and how much a notification says.
fn notify_options(s: &MailApp, app: &RefAny) -> Dom {
    let check = |label: &str, on: bool, action: Action, id: AzString| {
        azul_appkit::ui::row(
            label,
            CheckBox::create(on)
                .with_on_toggle(
                    action_ref(app, action),
                    on_option_toggle as CheckBoxOnToggleCallbackType,
                )
                .dom()
                .with_id(id),
        )
    };
    let mut rows: Vec<Dom> = s
        .accounts
        .iter()
        .enumerate()
        .map(|(index, account)| {
            check(
                &account.email,
                !s.announcer.off.contains(&account.id),
                Action::ToggleNotify(index),
                ids::option_notify(index),
            )
        })
        .collect();
    rows.push(check(
        "azmail-option-notify-content",
        !s.announcer.hide_content,
        Action::ToggleNotifyContent,
        ids::OPTION_NOTIFY_CONTENT,
    ));
    azul_appkit::pieces::column("", rows)
}

/// A check box of File > Options' Mail page: the View tab's action of the same name - the main
/// window shows it at once.
extern "C" fn on_option_toggle(mut data: RefAny, mut info: CallbackInfo, _state: CheckBoxState) -> Update {
    let Some((mut app, action)) = data
        .downcast_ref::<ActionRef>()
        .map(|r| (r.app.clone(), r.action))
    else {
        return Update::DoNothing;
    };
    match run_action(&mut app, &mut info, action) {
        Update::DoNothing => Update::DoNothing,
        _ => Update::RefreshDomAllWindows,
    }
}

// ==== Actions (the ribbon, the backstage's buttons, the window's keys) ====

/// Opens the message `uid` of the shown folder as a click on its row does; a message that has no row (a
/// folded conversation) opens all the same.
pub(crate) fn open_uid(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny, uid: u32) {
    let row = s
        .rows
        .iter()
        .position(|row| matches!(row, ListRow::Message(message) if *message == uid));
    if let Some(index) = row {
        if index < s.first_row || index >= s.first_row + LIST_WINDOW {
            s.first_row = index.saturating_sub(LIST_WINDOW / 4);
        }
        choose_row(s, info, app, index, uid);
        return;
    }
    s.selection = azul::widgets::ListSelection::create();
    stop_pictures(s, info);
    let flags = s.open_message(uid);
    show_own_pictures(s, info, app);
    crate::fetch_if_needed(s, info, app.clone());
    crate::ui_crypt::open_message(s, info, app.clone());
    if let Some(flags) = flags {
        crate::save_flags(s, info, app.clone(), flags);
    }
}

/// What a ribbon button, a backstage button or a key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    NewMail,
    Reply,
    ReplyAll,
    Forward,
    /// An Outbox mail again, to the recipients that did not get it.
    SendAgain,
    /// Into Deleted Items; there, for good (an Azlin account's: an IMAP account keeps the
    /// server's folders as they are).
    Delete,
    /// Into the Archive folder (Azlin accounts).
    Archive,
    /// The open message through the system's share sheet (`ui_share.rs`).
    ShareMessage,
    /// The open message's n-th attachment through the share sheet.
    ShareAttachment(usize),
    /// The open message's n-th attachment offered only to the apps that can open it.
    OpenAttachment(usize),
    /// The open message's n-th attachment in a file the user names (a desktop's Save as).
    SaveAttachment(usize),
    /// Into Junk E-mail, the spam folder (Azlin accounts).
    Junk,
    /// The menu of the folders to move into (Azlin accounts).
    Move,
    /// Quick Steps > Done: mark the selection read.
    Done,
    SendReceive,
    CancelSendReceive,
    ToggleRead,
    ToggleFlag,
    MarkAllRead,
    ReverseSort,
    ToggleNavigation,
    ToggleReading,
    ToggleTodo,
    PlainText,
    /// The View tab's Zoom Out / Zoom In: the reading pane's zoom.
    ZoomOut,
    ZoomIn,
    /// The location's `...`: File's pages, at Info.
    OpenFile,
    /// File > Exit: closes the window (the message windows ask first).
    Exit,
    /// The Preview's banner: "Download pictures" for the open message.
    LoadPictures,
    AddAccount,
    AccountSettings,
    /// File > Info > Move Mail: copy an old account's mail into a new one.
    MoveMail,
    /// File > Info > Rules: file, mark or delete the new mail of the Inbox by rules.
    Rules,
    /// File > Info > Spam check: a second look at the Inbox and the Junk folder.
    SpamCheck,
    /// File > Info > Restore Mail: mail removed on the server and held here.
    RestoreMail,
    /// File > Info > Encryption: the own keys and the contacts' keys.
    Encryption,
    /// The system's BACK, or Escape: closes the nearest layer over the mail view: a phone's sheet,
    /// File's pages (`nav::back_target`); the open drawer of a phone closes itself (`AppFrame`).
    Back,
    /// File > Print > Print: the open message's PDF into the exports folder.
    Print,
    /// File > Help > Keyboard Shortcuts: the kit's settings page at its shortcut table.
    Shortcuts,
    /// File > Help > Options: the kit's settings page at AzMail's Mail page.
    Options,
    /// File > Help > About AzMail: the About box.
    About,
    /// Home > New Items: the menu of the new items AzMail makes.
    NewItemsMenu,
    /// A command AzMail does not have (yet): its line in the status bar says why (a key of the
    /// resources).
    Notice(&'static str),
    /// Home > Respond > More: the menu of the other answers.
    MoreRespondMenu,
    /// Home > Tags > Follow Up's arrow: the flag's menu.
    FollowUpMenu,
    /// Home > Find > Address Book: the Contacts module.
    AddressBook,
    /// Home > Find > Filter E-mail: the filter menu.
    FilterMenu,
    /// Show every message (`false`) or only the unread ones (`true`).
    FilterUnread(bool),
    /// Send / Receive > Send/Receive Groups: the menu of what one Send / Receive covers.
    SendReceiveGroupsMenu,
    /// Send / Receive > Show Progress: how the Send / Receive goes, in the status bar.
    ShowProgress,
    /// Folder > Folder Properties: the shown folder's facts, in the status bar.
    FolderProperties,
    /// View > Layout's menus (Navigation Pane, Reading Pane, To-Do Bar).
    NavigationPaneMenu,
    ReadingPaneMenu,
    TodoBarMenu,
    /// Folder > New Folder / Rename Folder / Delete Folder / Delete All: a question first (`ui_ask.rs`).
    NewFolder,
    RenameFolder,
    DeleteFolder,
    DeleteAll,
    /// Home > Copy to: the menu of the folders to copy the selected messages into.
    CopyMenu,
    /// Ask Mozilla's database of mail providers when nothing else knows a domain (the Mail options' switch).
    IspDatabase,
    /// The category chips over the Inbox (the Mail options' switch, beta).
    ToggleChips,
    /// Home > Categorize: the menu of the categories to put the selected messages in.
    CategorizeMenu,
    /// Put the selected messages in this category.
    SetCategory(crate::categories::Category),
    /// Group the messages of a folder by conversation (the Mail options' switch).
    ToggleThreads,
    /// Folder > Open conversation: all messages of the conversation of the selected message have a row, or
    /// are folded to the newest again.
    ToggleConversation,
    /// The Mail options' switches of the notifications: new mail of the n-th account, and whether a
    /// notification names the sender and the subject.
    ToggleNotify(usize),
    ToggleNotifyContent,
    /// The Mail options' switch: download only recent mail at the first Send/Receive of a folder.
    RecentOnly,
    /// Folder > Load older mail: the next messages the first Send/Receive left on the server.
    LoadOlder,
    /// Show (`true`) or hide the navigation pane, the reading pane, the To-Do bar.
    ShowNavigation(bool),
    ShowReading(bool),
    ShowTodo(bool),
}

/// Outlook 2010's Quick Steps (icon, name, what it does in AzMail): two columns of three.
const QUICK_STEPS: [(&str, &str, Action); 6] = [
    ("drive_file_move", "azmail-quick-move-to", Action::Move),
    ("group", "azmail-quick-team", Action::NewMail),
    ("reply", "azmail-quick-reply-delete", Action::Reply),
    ("forward", "azmail-quick-to-manager", Action::Forward),
    ("done", "azmail-quick-done", Action::Done),
    ("add", "azmail-quick-create-new", Action::Notice(QUICK_STEPS_FIXED)),
];

/// Why the commands that change the server's folders are not there yet.
pub(crate) const READ_ONLY: &str = "azmail-notice-read-only";
/// Why Quick Steps cannot be made yet.
const QUICK_STEPS_FIXED: &str = "azmail-notice-quick-steps";
/// Why the server tools of Send / Receive are greyed.
const WHOLE_MESSAGES: &str = "azmail-notice-whole-messages";

pub(crate) struct ActionRef {
    app: RefAny,
    action: Action,
}

/// The callback data of a button that runs `action` ([`on_action`]).
pub(crate) fn action_ref(app: &RefAny, action: Action) -> RefAny {
    RefAny::new(ActionRef {
        app: app.clone(),
        action,
    })
}

/// A button's click: its [`action_ref`]'s action.
pub(crate) extern "C" fn on_action(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, action)) = data
        .downcast_ref::<ActionRef>()
        .map(|r| (r.app.clone(), r.action))
    else {
        return Update::DoNothing;
    };
    run_action(&mut app, &mut info, action)
}

/// The UIDs of the selected messages.
pub(crate) fn selected_uids(s: &MailApp) -> Vec<u32> {
    s.selection
        .keys
        .as_ref()
        .iter()
        .filter_map(|&i| match s.rows.get(i as usize) {
            Some(ListRow::Message(uid)) => Some(*uid),
            _ => None,
        })
        .collect()
}

// ==== An Azlin account's folders: moving, deleting (`azlin_sync`, on a Thread) ====

/// The account shown keeps its mailbox in an Azlin drive: its folders can be changed (an IMAP
/// account's stay as the server has them).
pub(crate) fn shows_azlin(s: &MailApp) -> bool {
    s.current_account().is_some_and(crate::account::Account::is_azlin)
}

/// The account shown keeps its mail where AzMail can change it: in an Azlin drive or on an IMAP
/// server. Local Folders (no account) have no folders to move mail between.
pub(crate) fn can_change_folders(s: &MailApp) -> bool {
    s.current_account().is_some()
}

/// The messages an action is for: the selected ones, else the one open in the reading pane.
fn action_uids(s: &MailApp) -> Vec<u32> {
    let mut uids = selected_uids(s);
    if uids.is_empty() {
        if let Some(open) = s
            .open
            .as_ref()
            .filter(|open| s.folder.as_deref() == Some(open.folder.as_str()))
        {
            uids.push(open.entry.uid);
        }
    }
    uids
}

/// Moves the selected (or the open) messages into the local folder `to` of the Azlin account
/// shown: in its drive first, then here (`crate::AzlinAction::Move`).
fn move_to(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, to: String) {
    let Some(from) = s.folder.clone() else {
        return;
    };
    if from == listing::OUTBOX_KEY {
        s.notice = t("azmail-notice-outbox-first");
        return;
    }
    if from == to {
        s.notice = t("azmail-notice-already-there");
        return;
    }
    let uids = action_uids(s);
    if uids.is_empty() {
        s.notice = t("azmail-notice-select-first");
        return;
    }
    if shows_azlin(s) {
        crate::spawn_azlin(s, info, app, crate::AzlinAction::Move { from, uids, to });
    } else {
        crate::spawn_imap(s, info, app, crate::ImapAction::Move { from, uids, to });
    }
}

/// Home > Copy to: the selected (or the open) messages of an IMAP account copied into the local folder `to`.
fn copy_to(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, to: String) {
    let Some(from) = s.folder.clone() else {
        return;
    };
    let uids = action_uids(s);
    if uids.is_empty() {
        s.notice = t("azmail-notice-select-first");
        return;
    }
    crate::spawn_imap(s, info, app, crate::ImapAction::CopyTo { from, uids, to });
}

/// Archive, Junk: into the account's folder of `role` (Archive, Junk E-mail).
fn move_to_role(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, role: Role) {
    if !can_change_folders(s) {
        s.notice = t(READ_ONLY);
        return;
    }
    let Some(to) = role.key() else {
        return;
    };
    // An IMAP server may have no such folder (no Archive, no Junk): the window says so.
    let has = |key: &str| {
        s.current
            .and_then(|i| s.folders.get(i))
            .is_some_and(|list| list.iter().any(|f| f.key == key))
    };
    let mut to = to;
    if !shows_azlin(s) && !has(to) {
        // Gmail files the archive under All Mail: moving a message there takes it out of the Inbox.
        if role == Role::Archive && has("all") {
            to = "all";
        } else {
            s.notice = t("azmail-notice-no-such-folder");
            return;
        }
    }
    move_to(s, info, app, to.to_string());
}

/// What Delete does to the Outbox's selected rows ([`remove_from_outbox`]).
#[derive(Debug, Default, PartialEq, Eq)]
struct OutboxRemoval {
    /// Mails that said "Not sent", taken out of the Outbox.
    removed: usize,
    /// Mails that are still being sent: they stay.
    waiting: usize,
    /// Send/Receive is using the Outbox ([`crate::send::remove_failed_entry`] never waits for it):
    /// nothing was removed after this; the window says to try again in a moment (X-DELTA-APPS4-6).
    busy: bool,
    /// Why a mail could not be removed, one text each.
    problems: Vec<String>,
}

/// Delete in the Outbox: the selected rows whose mail says "Not sent" are taken out of it - held in
/// `removed/outbox/` first, then its entry, then its message file
/// ([`crate::send::remove_failed_entry`]); that is the only way a failed entry whose message file is
/// gone leaves the list (X-DELTA-APPS3-4). A mail that is still being sent stays; so does everything
/// when Send/Receive is using the Outbox at that moment (the click does not wait for it).
/// `entries` are the Outbox's rows, `waiting` their entries by row path; `now` is the clock of this computer
/// (seconds since 1970), which the hold is dated by once the account's record of the time has vouched for it
/// (X-DELTA-APPS5-2).
fn remove_from_outbox(
    root: &crate::store::DriveFolder,
    mailbox_id: &str,
    entries: &[crate::store::IndexEntry],
    waiting: &std::collections::BTreeMap<String, crate::send::OutboxEntry>,
    uids: &[u32],
    now: i64,
) -> OutboxRemoval {
    let mut done = OutboxRemoval::default();
    for uid in uids {
        let Some(entry) = entries
            .iter()
            .find(|e| e.uid == *uid)
            .and_then(|row| waiting.get(&row.path))
        else {
            continue;
        };
        if entry.state != crate::send::OutboxState::Failed {
            done.waiting += 1;
            continue;
        }
        match crate::send::remove_failed_entry(root, mailbox_id, &entry.id, now) {
            Ok(()) => done.removed += 1,
            // The lock Send/Receive holds across its SMTP sessions: not waited for, not a problem
            // of the mail - the rest of the selection would meet the same lock.
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                done.busy = true;
                break;
            }
            Err(e) => done.problems.push(e.to_string()),
        }
    }
    done
}

/// Delete in the Outbox ([`remove_from_outbox`]), with the notice of what it did.
fn delete_from_outbox(s: &mut MailApp) {
    let uids = action_uids(s);
    if uids.is_empty() {
        s.notice = t("azmail-notice-select-first");
        return;
    }
    let Some(id) = s.current.and_then(|i| s.mailbox_id(i)) else {
        return;
    };
    let done = remove_from_outbox(
        &s.root,
        &id,
        &s.entries,
        &s.outbox_waiting,
        &uids,
        crate::now_unix(),
    );
    s.notice = match (done.problems.first(), done.removed, done.waiting) {
        _ if done.busy => t("azmail-notice-outbox-busy"),
        (Some(why), _, _) => t_args(
            "azmail-notice-outbox-remove-failed",
            &[("why", Arg::from(why.as_str()))],
        ),
        (None, 0, _) => t("azmail-notice-outbox-waiting"),
        (None, removed, _) => t_args(
            "azmail-notice-outbox-removed",
            &[("count", Arg::from(removed as u64))],
        ),
    };
    if done.removed > 0 {
        s.selection = azul::widgets::ListSelection::create();
        s.reload_folders();
        s.reload_messages();
    }
}

/// Delete: into Deleted Items; in Deleted Items, out of the drive for good; in the Outbox, a mail
/// that says "Not sent" out of the Outbox.
fn delete_messages(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    if s.folder.as_deref() == Some(listing::OUTBOX_KEY) {
        delete_from_outbox(s);
        return;
    }
    if !can_change_folders(s) {
        s.notice = t(READ_ONLY);
        return;
    }
    // An IMAP server decides what Delete does (the Trash, or for good in the Trash).
    if !shows_azlin(s) {
        let (Some(folder), uids) = (s.folder.clone(), action_uids(s)) else {
            return;
        };
        if uids.is_empty() {
            s.notice = t("azmail-notice-select-first");
            return;
        }
        // In the Trash it is for good, on the server too: asked first.
        if s.folder.as_deref() == Role::Trash.key() {
            ui_ask::delete_for_good(s, folder, uids);
            return;
        }
        crate::spawn_imap(s, info, app, crate::ImapAction::Delete { folder, uids });
        return;
    }
    if s.folder.as_deref() != Role::Trash.key() {
        move_to_role(s, info, app, Role::Trash);
        return;
    }
    let (Some(folder), uids) = (s.folder.clone(), action_uids(s)) else {
        return;
    };
    if uids.is_empty() {
        s.notice = t("azmail-notice-select-first");
        return;
    }
    ui_ask::delete_for_good(s, folder, uids);
}

/// A Move menu entry's data: the app and the local folder it moves into.
struct MoveRef {
    app: RefAny,
    to: String,
    /// Copy the messages there (Home > Copy to) instead of moving them.
    copy: bool,
}

/// Home > Move: the account's folders (all but the shown one and the Outbox), each moving the
/// selected messages there.
fn move_menu(s: &MailApp, app: &RefAny, copy: bool) -> Vec<MenuItem> {
    let folders = s.current.and_then(|i| s.folders.get(i)).cloned().unwrap_or_default();
    folders
        .iter()
        .filter(|f| f.key != listing::OUTBOX_KEY && s.folder.as_deref() != Some(f.key.as_str()))
        .map(|f| {
            let data = RefAny::new(MoveRef {
                app: app.clone(),
                to: f.key.clone(),
                copy,
            });
            let label = listing::label_of(f);
            MenuItem::String(StringMenuItem::create(label.as_str()).with_callback(data, on_move_to))
        })
        .collect()
}

/// A folder picked in Home > Move.
extern "C" fn on_move_to(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, to, copy)) = data
        .downcast_ref::<MoveRef>()
        .map(|r| (r.app.clone(), r.to.clone(), r.copy))
    else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| {
        if copy {
            copy_to(s, &mut info, app, to);
        } else {
            move_to(s, &mut info, app, to);
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// An Azlin account's action is done (`crate::run_azlin_action`): the folders and the list as
/// the files are now, a downloaded message shown, and a line in the status bar.
pub(crate) fn azlin_action_done(
    s: &mut MailApp,
    info: &mut CallbackInfo,
    app: RefAny,
    action: crate::AzlinAction,
    result: Result<u64, String>,
) -> Update {
    match (action, result) {
        (crate::AzlinAction::Fetch { folder, uid }, result) => {
            let here = s.folder.as_deref() == Some(folder.as_str())
                && s.open.as_ref().is_some_and(|open| open.entry.uid == uid);
            if !here {
                return Update::DoNothing;
            }
            match result {
                Ok(_) => {
                    stop_pictures(s, info);
                    let _ = s.open_message(uid);
                    show_own_pictures(s, info, &app);
                    crate::ui_crypt::downloaded(s, info, app);
                }
                Err(e) => {
                    if let Some(open) = s.open.as_mut() {
                        open.fetching = false;
                        open.error = t_args(
                            "azmail-error-download",
                            &[("why", Arg::from(t_label(&e)))],
                        );
                    }
                }
            }
        }
        (crate::AzlinAction::PushMarks { .. }, Ok(_)) => {
            // The marks are the drive's now: the index says so, flags.json keeps none.
            s.reload_folders();
            s.reload_messages();
        }
        (crate::AzlinAction::PushMarks { .. }, Err(e)) => {
            s.notice = t_args("azmail-notice-marks-wait", &[("why", Arg::from(t_label(&e)))]);
        }
        (crate::AzlinAction::Move { to, .. }, result) => {
            let label = s
                .current
                .and_then(|i| s.folders.get(i))
                .and_then(|list| list.iter().find(|f| f.key == to))
                .map_or(to.clone(), listing::label_of);
            s.notice = match result {
                Ok(n) => t_args(
                    "azmail-notice-moved",
                    &[("count", Arg::from(n)), ("folder", Arg::from(label))],
                ),
                Err(e) => t_args(
                    "azmail-notice-not-moved",
                    &[("folder", Arg::from(label)), ("why", Arg::from(t_label(&e)))],
                ),
            };
            s.selection = azul::widgets::ListSelection::create();
            s.reload_folders();
            s.reload_messages();
        }
        (crate::AzlinAction::Delete { .. }, result) => {
            s.notice = match result {
                Ok(n) => t_args("azmail-notice-deleted", &[("count", Arg::from(n))]),
                Err(e) => t_args("azmail-notice-not-deleted", &[("why", Arg::from(t_label(&e)))]),
            };
            s.selection = azul::widgets::ListSelection::create();
            s.reload_folders();
            s.reload_messages();
        }
    }
    Update::RefreshDom
}

/// An IMAP account's action is done (`crate::run_imap_action`): the folders and the list as the
/// files are now, and a line in the status bar.
pub(crate) fn imap_action_done(
    s: &mut MailApp,
    action: crate::ImapAction,
    result: Result<u64, crate::sync::SyncError>,
) -> Update {
    imap_action_said(s, action, result.map_err(|e| crate::sync_error_text(&e)))
}

/// [`imap_action_done`] with the reason of a failure already said in the window's language.
fn imap_action_said(s: &mut MailApp, action: crate::ImapAction, result: Result<u64, String>) -> Update {
    match (action, result) {
        (crate::ImapAction::CreateFolder { .. }, result) => {
            s.reload_folders();
            s.notice = match result {
                Ok(_) => t("azmail-notice-folder-made"),
                Err(e) => t_args("azmail-notice-folder-not-made", &[("why", Arg::from(e))]),
            };
        }
        (crate::ImapAction::RenameFolder { .. }, result) => {
            s.reload_folders();
            s.reload_messages();
            s.notice = match result {
                Ok(_) => t("azmail-notice-folder-renamed"),
                Err(e) => t_args("azmail-notice-folder-not-renamed", &[("why", Arg::from(e))]),
            };
        }
        (crate::ImapAction::DeleteFolder { .. }, result) => {
            s.reload_folders();
            s.reload_messages();
            s.notice = match result {
                Ok(_) => t("azmail-notice-folder-deleted"),
                Err(e) => t_args("azmail-notice-folder-not-deleted", &[("why", Arg::from(e))]),
            };
        }
        (crate::ImapAction::CopyTo { to, .. }, result) => {
            let label = s
                .current
                .and_then(|i| s.folders.get(i))
                .and_then(|list| list.iter().find(|f| f.key == to))
                .map_or(to.clone(), listing::label_of);
            s.notice = match result {
                Ok(n) => t_args(
                    "azmail-notice-copied",
                    &[("count", Arg::from(n)), ("folder", Arg::from(label))],
                ),
                Err(e) => t_args(
                    "azmail-notice-not-copied",
                    &[("folder", Arg::from(label)), ("why", Arg::from(e))],
                ),
            };
            s.reload_folders();
        }
        (crate::ImapAction::LoadOlder { .. }, result) => {
            s.reload_folders();
            s.reload_messages();
            s.notice = match result {
                Ok(n) if s.not_downloaded == 0 => {
                    t_args("azmail-notice-loaded-older-all", &[("count", Arg::from(n))])
                }
                Ok(n) => t_args(
                    "azmail-notice-loaded-older",
                    &[("count", Arg::from(n)), ("left", Arg::from(s.not_downloaded))],
                ),
                Err(e) => t_args("azmail-notice-not-loaded-older", &[("why", Arg::from(e))]),
            };
        }
        (crate::ImapAction::Refresh { .. }, Ok(_)) => {
            // New mail the watch saw: the list shows it.
            s.reload_folders();
            s.reload_messages();
        }
        // The next poll says what is wrong; a refresh is no command the user gave.
        (crate::ImapAction::Refresh { .. }, Err(_)) => {}
        (crate::ImapAction::PushMarks { .. }, Ok(_)) => {
            // The marks are the server's now: the index says so, flags.json keeps none.
            s.reload_folders();
            s.reload_messages();
        }
        (crate::ImapAction::PushMarks { .. }, Err(e)) => {
            s.notice = t_args("azmail-notice-marks-wait", &[("why", Arg::from(e))]);
        }
        // The messages that were moved say so like any move; a word on spam that moves nothing says only if it failed.
        (crate::ImapAction::Judge { folder, uids, to: Some(to), .. }, result) => {
            return imap_action_said(s, crate::ImapAction::Move { from: folder, uids, to }, result);
        }
        (crate::ImapAction::Judge { to: None, .. } | crate::ImapAction::SetKeywords { .. }, result) => {
            if let Err(e) = result {
                s.notice = t_args("azmail-notice-keywords-not-set", &[("why", Arg::from(e))]);
            }
            s.reload_messages();
        }
        (crate::ImapAction::Move { to, .. }, result) => {
            let label = s
                .current
                .and_then(|i| s.folders.get(i))
                .and_then(|list| list.iter().find(|f| f.key == to))
                .map_or(to.clone(), listing::label_of);
            s.notice = match result {
                Ok(n) => t_args(
                    "azmail-notice-moved",
                    &[("count", Arg::from(n)), ("folder", Arg::from(label))],
                ),
                Err(e) => t_args(
                    "azmail-notice-not-moved",
                    &[("folder", Arg::from(label)), ("why", Arg::from(e))],
                ),
            };
            s.selection = azul::widgets::ListSelection::create();
            s.reload_folders();
            s.reload_messages();
        }
        (crate::ImapAction::Delete { .. }, result) => {
            s.notice = match result {
                Ok(n) => t_args("azmail-notice-deleted", &[("count", Arg::from(n))]),
                Err(e) => t_args("azmail-notice-not-deleted", &[("why", Arg::from(e))]),
            };
            s.selection = azul::widgets::ListSelection::create();
            s.reload_folders();
            s.reload_messages();
        }
    }
    Update::RefreshDom
}

/// Folder > Load older mail: the next messages of the shown folder that the first Send/Receive left on the
/// server (as many as the window's limit, 5000 where it has none).
fn load_older(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    let Some(folder) = s.folder.clone().filter(|_| s.not_downloaded > 0 && !shows_azlin(s)) else {
        s.notice = t("azmail-notice-nothing-older");
        return;
    };
    let count = s
        .window
        .map(|window| window.max_messages as usize)
        .filter(|count| *count > 0)
        .unwrap_or(5000);
    crate::spawn_imap(s, info, app, crate::ImapAction::LoadOlder { folder, count });
}

/// Sets AzMail's read mark of `uids` (all read, or all unread) and saves the folder's marks.
fn mark_read(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, uids: &[u32], read: bool) {
    if uids.is_empty() {
        s.notice = t("azmail-notice-select-first");
        return;
    }
    for uid in uids {
        s.flags.read.insert(*uid, read);
    }
    s.refresh_unread_count();
    let flags = s.flags.clone();
    crate::save_flags(s, info, app, flags);
}

/// Remembers a view setting across restarts: the kit's settings.json, written on a Thread.
fn remember(s: &MailApp, info: &mut CallbackInfo, key: &str, on: bool) {
    azul_appkit::ui::set_value(&s.kit, info, key, if on { "true" } else { "false" });
}

/// Remembers whether the sidebar was left collapsed to its rail (a desktop's choice).
pub(crate) fn remember_nav(s: &MailApp, info: &mut CallbackInfo) {
    remember(s, info, SET_NAVIGATION_COLLAPSED, s.nav_collapsed);
}

/// The sidebar's state for the View tab's Navigation Pane: Normal is the expanded sidebar,
/// Minimized the 18 px rail.
const fn nav_state(collapsed: bool) -> azul::widgets::SidebarState {
    if collapsed {
        azul::widgets::SidebarState::Rail
    } else {
        azul::widgets::SidebarState::Expanded
    }
}

/// Runs `action` on the app.
pub(crate) fn run_action(data: &mut RefAny, info: &mut CallbackInfo, action: Action) -> Update {
    with_app(data, |s, app| run_action_in(s, info, app, action)).unwrap_or(Update::DoNothing)
}

/// Runs `action` on the state of an app, for a caller that holds the state already: the command bar.
pub(crate) fn run_action_in(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, action: Action) -> Update {
    match action {
        Action::NewMail => ui_compose::open_compose(s, info, app, ComposeKind::New),
        Action::Reply | Action::ReplyAll | Action::Forward => {
            let kind = match action {
                Action::Reply => ComposeKind::Reply,
                Action::ReplyAll => ComposeKind::ReplyAll,
                _ => ComposeKind::Forward,
            };
            if s.open.as_ref().is_some_and(|o| o.view.is_some()) {
                ui_compose::open_compose(s, info, app, kind);
            } else {
                s.notice = t("azmail-notice-select-first");
            }
        }
        Action::SendAgain => ui_compose::open_compose(s, info, app, ComposeKind::Again),
        Action::Delete => delete_messages(s, info, app),
        Action::Archive => move_to_role(s, info, app, Role::Archive),
        Action::ShareMessage => ui_share::share_message(s, info),
        Action::ShareAttachment(index) => ui_share::share_attachment(s, info, index, false),
        Action::OpenAttachment(index) => ui_share::share_attachment(s, info, index, true),
        Action::SaveAttachment(index) => ui_share::save_attachment(s, index),
        Action::Junk => move_to_role(s, info, app, Role::Spam),
        Action::Move if can_change_folders(s) => {
            open_menu_below(info, move_menu(s, &app, false));
            return Update::DoNothing;
        }
        Action::Move => s.notice = t(READ_ONLY),
        Action::Done => {
            let uids = action_uids(s);
            mark_read(s, info, app, &uids, true);
        }
        // No account shown (none at all, or Local Folders): their Outbox goes out.
        Action::SendReceive if s.current_account().is_none() => {
            crate::send_local_outbox(s, info, app);
        }
        Action::SendReceive => crate::start_sync(s, info, app),
        Action::CancelSendReceive => crate::stop_sync(s, info),
        Action::ToggleRead => {
            let uids = action_uids(s);
            let all_read = uids.iter().all(|uid| {
                s.entries
                    .iter()
                    .find(|e| e.uid == *uid)
                    .is_some_and(|e| s.flags.is_read(e))
            });
            mark_read(s, info, app, &uids, !all_read);
        }
        Action::ToggleFlag => {
            let uids = action_uids(s);
            if uids.is_empty() {
                s.notice = t("azmail-notice-select-first");
            }
            for uid in &uids {
                let flagged = s
                    .entries
                    .iter()
                    .find(|e| e.uid == *uid)
                    .is_some_and(|e| s.flags.is_flagged(e));
                s.flags.flagged.insert(*uid, !flagged);
            }
            if !uids.is_empty() {
                let flags = s.flags.clone();
                crate::save_flags(s, info, app, flags);
            }
        }
        Action::MarkAllRead => {
            let uids: Vec<u32> = s.entries.iter().map(|e| e.uid).collect();
            mark_read(s, info, app, &uids, true);
        }
        Action::ReverseSort => {
            s.newest_first = !s.newest_first;
            s.first_row = 0;
            s.rebuild_view();
            remember(s, info, SET_NEWEST_FIRST, s.newest_first);
        }
        Action::ToggleNavigation => {
            s.nav_collapsed = !s.nav_collapsed;
            s.sidebar = nav_state(s.nav_collapsed);
            remember_nav(s, info);
        }
        Action::ToggleReading => {
            s.show_reading = !s.show_reading;
            remember(s, info, SET_READING_PANE, s.show_reading);
        }
        Action::ToggleTodo => {
            s.show_todo = !s.show_todo;
            remember(s, info, SET_TODO_BAR, s.show_todo);
        }
        Action::PlainText => {
            s.plain_text = !s.plain_text;
            remember(s, info, SET_PLAIN_TEXT, s.plain_text);
        }
        Action::IspDatabase => {
            s.isp_database = !s.isp_database;
            remember(s, info, SET_ISP_DATABASE, s.isp_database);
        }
        Action::ToggleChips => {
            s.show_chips = !s.show_chips;
            s.category = None;
            s.reload_messages();
            remember(s, info, SET_CHIPS, s.show_chips);
        }
        Action::CategorizeMenu => {
            let current = selected_uids(s)
                .first()
                .and_then(|uid| s.entries.iter().find(|e| e.uid == *uid))
                .map(|e| crate::chips::category_of(e, &s.categories));
            let items = crate::categories::Category::ALL
                .into_iter()
                .map(|category| {
                    check_item(
                        &app,
                        &format!("azmail-category-{}", category.word()),
                        Action::SetCategory(category),
                        current == Some(category),
                    )
                })
                .collect();
            open_menu_below(info, items);
            return Update::DoNothing;
        }
        Action::SetCategory(category) => crate::ui_chips::correct(s, info, app.clone(), category),
        Action::ToggleThreads => {
            s.threads = !s.threads;
            s.thread_open = None;
            s.selection = azul::widgets::ListSelection::create();
            s.first_row = 0;
            s.rebuild_view();
            remember(s, info, SET_THREADS, s.threads);
        }
        Action::ToggleConversation => {
            let uid = selected_uids(s).first().copied().or_else(|| s.open.as_ref().map(|o| o.entry.uid));
            match uid.and_then(|uid| s.conversation_of(uid)) {
                Some(key) => {
                    s.thread_open = if s.thread_open == Some(key) { None } else { Some(key) };
                    s.selection = azul::widgets::ListSelection::create();
                    s.rebuild_view();
                }
                None => s.notice = t("azmail-notice-select-first"),
            }
        }
        Action::ToggleNotify(index) => {
            let Some(id) = s.accounts.get(index).map(|account| account.id.clone()) else {
                return Update::DoNothing;
            };
            let on = s.announcer.off.remove(&id);
            if on {
                info.request_notification_permission();
            } else {
                s.announcer.off.insert(id.clone());
            }
            remember(s, info, &crate::announce::setting(&id), on);
        }
        Action::ToggleNotifyContent => {
            s.announcer.hide_content = !s.announcer.hide_content;
            remember(s, info, crate::announce::SET_NOTIFY_CONTENT, !s.announcer.hide_content);
        }
        Action::RecentOnly => {
            let on = s.window.is_none();
            s.window = window_setting(on, None, None);
            remember(s, info, SET_RECENT_ONLY, on);
        }
        Action::LoadOlder => load_older(s, info, app),
        Action::NewFolder => ui_ask::new_folder(s),
        Action::RenameFolder => ui_ask::rename_folder(s),
        Action::DeleteFolder => ui_ask::delete_folder(s),
        Action::DeleteAll => ui_ask::delete_all(s),
        Action::CopyMenu if can_change_folders(s) && !shows_azlin(s) => {
            open_menu_below(info, move_menu(s, &app, true));
            return Update::DoNothing;
        }
        Action::CopyMenu => s.notice = t(READ_ONLY),
        Action::ZoomOut | Action::ZoomIn => {
            let steps = if action == Action::ZoomIn { 1.0 } else { -1.0 };
            let zoom = zoom_by(s.zoom, steps);
            set_zoom(s, info, zoom);
        }
        // File is the ribbon's first tab, and its `...` shows the first page (not while an account is being saved: its typed secret goes
        // to the keyring when the files are written).
        Action::OpenFile if s.editor.as_ref().is_some_and(|e| e.saving) => {}
        Action::OpenFile => {
            s.editor = None;
            s.backstage = Some(ui_backstage::PAGE_INFO);
        }
        Action::Exit => {
            if s.composes.is_empty() {
                info.close_window();
            } else {
                ui_compose::quit_after_messages(s, info, &app);
            }
        }
        Action::LoadPictures => load_pictures(s, info, &app),
        Action::AddAccount => ui_account::open_wizard(s, None),
        Action::AccountSettings => ui_account::open_settings(s),
        Action::MoveMail => crate::ui_migrate::open(s),
        Action::Rules => crate::ui_rules::open(s),
        Action::SpamCheck => crate::ui_spam::open(s, info, app),
        Action::RestoreMail => crate::ui_held::open(s, info, app),
        Action::Encryption => crate::ui_crypt::open_page(s),
        Action::Back => back(s),
        Action::Print => ui_backstage::print_now(s, info, app),
        Action::Shortcuts | Action::Options => {
            // A window of its own, as Outlook 2010's Options dialog; File (or whatever
            // this window shows) stays behind it. Open already: it shows the category.
            let category = if action == Action::Shortcuts {
                "Shortcuts"
            } else {
                crate::args::APP_CATEGORIES[0]
            };
            ui_options::open(s, info, category);
            return Update::RefreshDomAllWindows;
        }
        Action::About => s.about_open = true,
        Action::Notice(text) => s.notice = t_label(text),
        Action::NewItemsMenu => {
            open_menu_below(
                info,
                vec![
                    menu_item(&app, "azmail-menu-mail-message", Action::NewMail),
                    MenuItem::Separator,
                    greyed_item("azmail-menu-appointment"),
                    greyed_item("azmail-menu-meeting"),
                    greyed_item("azmail-menu-contact"),
                    greyed_item("azmail-menu-task"),
                ],
            );
            return Update::DoNothing;
        }
        Action::MoreRespondMenu => {
            open_menu_below(
                info,
                vec![
                    menu_item(&app, "azmail-cmd-forward", Action::Forward),
                    greyed_item("azmail-menu-forward-attachment"),
                    greyed_item("azmail-menu-reply-meeting"),
                ],
            );
            return Update::DoNothing;
        }
        Action::FollowUpMenu => {
            open_menu_below(info, vec![menu_item(&app, "azmail-menu-flag", Action::ToggleFlag)]);
            return Update::DoNothing;
        }
        Action::FilterMenu => {
            open_menu_below(
                info,
                vec![
                    check_item(&app, "azmail-menu-all-mail", Action::FilterUnread(false), s.scope == 0),
                    check_item(&app, "azmail-menu-unread", Action::FilterUnread(true), s.scope == 1),
                ],
            );
            return Update::DoNothing;
        }
        Action::SendReceiveGroupsMenu => {
            open_menu_below(
                info,
                vec![menu_item(&app, "azmail-menu-all-accounts", Action::SendReceive)],
            );
            return Update::DoNothing;
        }
        Action::NavigationPaneMenu => {
            open_menu_below(
                info,
                vec![
                    check_item(&app, "azmail-menu-normal", Action::ShowNavigation(true), !s.nav_collapsed),
                    check_item(&app, "azmail-menu-minimized", Action::ShowNavigation(false), s.nav_collapsed),
                ],
            );
            return Update::DoNothing;
        }
        Action::ReadingPaneMenu => {
            open_menu_below(
                info,
                vec![
                    check_item(&app, "azmail-menu-right", Action::ShowReading(true), s.show_reading),
                    check_item(&app, "azmail-menu-off", Action::ShowReading(false), !s.show_reading),
                ],
            );
            return Update::DoNothing;
        }
        Action::TodoBarMenu => {
            open_menu_below(
                info,
                vec![
                    check_item(&app, "azmail-menu-normal", Action::ShowTodo(true), s.show_todo),
                    check_item(&app, "azmail-menu-off", Action::ShowTodo(false), !s.show_todo),
                ],
            );
            return Update::DoNothing;
        }
        Action::FilterUnread(unread) => {
            s.scope = usize::from(unread);
            s.first_row = 0;
            s.rebuild_view();
        }
        Action::AddressBook => {
            s.module = crate::ui_contacts::MODULE;
            crate::ui_contacts::read(s, info, app);
        }
        Action::ShowProgress => {
            s.notice = match &s.sync {
                SyncState::Running {
                    status, percent, ..
                } => t_args(
                    "azmail-progress",
                    &[
                        ("status", Arg::from(t_label(status))),
                        ("percent", Arg::from(format!("{percent:.0}"))),
                    ],
                ),
                SyncState::Done(text)
                | SyncState::Waiting(text)
                | SyncState::Stopped(text)
                | SyncState::Failed(text) => {
                    t_args("azmail-progress-last", &[("text", Arg::from(t_label(text)))])
                }
                SyncState::Idle => t("azmail-nothing-running"),
            };
        }
        Action::FolderProperties => {
            let unread = s.view.iter().filter(|e| !s.flags.is_read(e)).count();
            let folder = current_folder_label(s).unwrap_or_else(|| t("azmail-no-folder"));
            s.notice = t_args(
                "azmail-folder-facts",
                &[
                    ("folder", Arg::from(folder)),
                    ("items", Arg::from(s.entries.len())),
                    ("unread", Arg::from(unread)),
                ],
            );
        }
        Action::ShowNavigation(on) => {
            s.nav_collapsed = !on;
            s.sidebar = nav_state(s.nav_collapsed);
            remember_nav(s, info);
        }
        Action::ShowReading(on) => {
            s.show_reading = on;
            remember(s, info, SET_READING_PANE, s.show_reading);
        }
        Action::ShowTodo(on) => {
            s.show_todo = on;
            remember(s, info, SET_TODO_BAR, s.show_todo);
        }
    }
    Update::RefreshDom
}

// ==== Menus (a ribbon button's ▾) ====

/// A menu entry running `action`.
fn menu_item(app: &RefAny, text: &str, action: Action) -> MenuItem {
    MenuItem::String(StringMenuItem::create(label(text)).with_callback(action_ref(app, action), on_action))
}

/// A menu entry with a check mark (the state it is in).
fn check_item(app: &RefAny, text: &str, action: Action, checked: bool) -> MenuItem {
    let mut item = StringMenuItem::create(label(text)).with_callback(action_ref(app, action), on_action);
    item.icon = OptionMenuItemIcon::Some(MenuItemIcon::Checkbox(checked));
    MenuItem::String(item)
}

/// A menu entry AzMail has not got: greyed.
fn greyed_item(text: &str) -> MenuItem {
    let mut item = StringMenuItem::create(label(text));
    item.menu_item_state = MenuItemState::Greyed;
    MenuItem::String(item)
}

/// Opens `items` as a drop-down under the ribbon button that asked for it (where the pointer
/// is when there is none).
fn open_menu_below(info: &mut CallbackInfo, items: Vec<MenuItem>) {
    let menu = Menu::create(items).with_popup_position(MenuPopupPosition::BottomOfHitRect);
    if !info.open_menu_for_hit_node(menu.clone()) {
        info.open_menu(menu);
    }
}

/// Leaves File for the mail - not while an account is being saved (its typed secret goes to
/// the keyring when the files are written). With no account the mail window is there too.
pub(crate) fn leave_backstage(s: &mut MailApp) {
    let saving = s.editor.as_ref().is_some_and(|e| e.saving);
    if s.backstage.is_some() && !saving {
        s.backstage = None;
        s.editor = None;
    }
}

/// BACK or Escape: closes the nearest layer over the mail view, the topmost first
/// ([`crate::nav::back_target`]): a phone's sheet, File's pages. A phone's open drawer closes
/// itself on Escape (the sidebar family's `AppFrame`), so it is not a step here.
fn back(s: &mut MailApp) {
    use crate::nav::{back_target, BackLayer};
    match back_target(s.sheet.is_some(), s.backstage.is_some()) {
        BackLayer::Sheet => s.sheet = None,
        BackLayer::Backstage => leave_backstage(s),
        BackLayer::Nothing => {}
    }
}

// ==== The ribbon ====

/// The ribbon: FILE is the selected tab while File's pages are the body of the frame. File is the first tab and shows the LOCATION
/// (`ui_location.rs`, with the band's search line while the pages are shown); the tab strip is the window's title bar (`strip`: the room
/// the OS's window controls take).
///
/// Every tab is Outlook 2010's, control kind for control kind: large buttons (icon over a label
/// of one or two lines, a menu's ▾ under it), small ones stacked three to a column, Follow Up a
/// split button, Quick Steps a list gallery, Find a Contact a combo box. What AzMail cannot do
/// (it receives read-only) says why in the status bar, or is greyed with its reason.
pub(crate) fn ribbon(s: &MailApp, app: &RefAny, strip: &azul_appkit::shell::Strip) -> Dom {
    // The pieces take keys of the resources (appkit's label).
    let button = |icon: &str, text: &str, action: Action| {
        RibbonButton::create(icon, label(text))
            .with_on_click(action_ref(app, action), on_action as ButtonOnClickCallbackType)
    };
    let big = |icon: &str, label: &str, action: Action| {
        RibbonItem::LargeButton(button(icon, label, action))
    };
    let big_menu = |icon: &str, label: &str, action: Action| {
        RibbonItem::LargeButton(button(icon, label, action).with_arrow(RibbonArrow::Menu))
    };
    let small = |icon: &str, label: &str, action: Action| {
        RibbonItem::SmallButton(button(icon, label, action))
    };
    let small_menu = |icon: &str, label: &str, action: Action| {
        RibbonItem::SmallButton(button(icon, label, action).with_arrow(RibbonArrow::Menu))
    };
    let toggle = |icon: &str, label: &str, action: Action, on: bool| {
        RibbonItem::SmallButton(button(icon, label, action).with_toggled(on))
    };
    // A command AzMail has not got: greyed, its reason the tooltip.
    let off = |icon: &str, text: &str, why: &str| {
        RibbonButton::create(icon, label(text)).with_disabled(label(why))
    };
    let syncing = matches!(s.sync, SyncState::Running { .. });

    // Home: New | Delete | Respond | Quick Steps | Move | Tags | Find. A collapsed group is drawn with its own glyph: Delete, Respond,
    // Quick Steps, Move and Find have one each.
    let quick_steps: Vec<RibbonGalleryCell> = QUICK_STEPS
        .iter()
        .map(|(icon, text, _)| RibbonGalleryCell::create(Dom::create_icon(*icon), label(text)))
        .collect();
    let quick_steps = RibbonGallery::create(quick_steps)
        .with_columns(2)
        .with_on_select(app.clone(), on_quick_step as RibbonGalleryOnSelectCallbackType);
    let follow_up = button("flag", "azmail-cmd-follow-up", Action::ToggleFlag).with_on_arrow_click(
        action_ref(app, Action::FollowUpMenu),
        on_action as ButtonOnClickCallbackType,
    );
    let file = RibbonTab::create(label("azmail-tab-file"))
        .with_icon("folder")
        .with_location(ui_location::location(s, app, strip.width));
    let home = RibbonTab::create(label("azmail-tab-home"))
        .with_icon("home")
        .with_group(
            RibbonGroup::create(label("azmail-group-new"))
                .with_item(big("mail", "azmail-cmd-new-mail", Action::NewMail))
                .with_item(big_menu("description", "azmail-cmd-new-items", Action::NewItemsMenu)),
        )
        .with_group(
            // An Azlin account's Junk, Delete and Archive change its drive's folders; an IMAP
            // account's say why they cannot (it receives read-only).
            RibbonGroup::create(label("azmail-group-delete"))
                .with_icon(AzString::from("delete"))
                .with_item(small("visibility_off", "azmail-cmd-ignore", Action::Notice(READ_ONLY)))
                .with_item(small_menu("cleaning_services", "azmail-cmd-clean-up", Action::Notice(READ_ONLY)))
                .with_item(small_menu("report", "azmail-cmd-junk", Action::Junk))
                .with_item(big("delete", "azmail-cmd-delete", Action::Delete))
                .with_item(big("archive", "azmail-cmd-archive", Action::Archive)),
        )
        .with_group(
            RibbonGroup::create(label("azmail-group-respond"))
                .with_icon(AzString::from("reply"))
                .with_item(big("reply", "azmail-cmd-reply", Action::Reply))
                .with_item(big("reply_all", "azmail-cmd-reply-all", Action::ReplyAll))
                .with_item(big("forward", "azmail-cmd-forward", Action::Forward))
                .with_item(small(
                    "calendar_month",
                    "azmail-cmd-meeting",
                    Action::Notice("azmail-notice-meetings"),
                ))
                .with_item(small_menu("more_horiz", "azmail-cmd-more", Action::MoreRespondMenu)),
        )
        .with_group(
            RibbonGroup::create(label("azmail-group-quick-steps"))
                .with_icon(AzString::from("bolt"))
                .with_item(RibbonItem::Gallery(quick_steps))
                .with_launcher(
                    action_ref(app, Action::Notice(QUICK_STEPS_FIXED)),
                    on_action as ButtonOnClickCallbackType,
                ),
        )
        .with_group(
            RibbonGroup::create(label("azmail-group-move"))
                .with_icon(AzString::from("drive_file_move"))
                .with_item(big_menu("drive_file_move", "azmail-cmd-move", Action::Move))
                .with_item(big_menu("file_copy", "azmail-cmd-copy-to", Action::CopyMenu))
                .with_item(big_menu("rule", "azmail-cmd-rules", Action::Notice(READ_ONLY))),
        )
        .with_group(
            RibbonGroup::create(label("azmail-group-tags"))
                .with_item(big("mark_email_unread", "azmail-cmd-unread-read", Action::ToggleRead))
                .with_item(big_menu("label", "azmail-cmd-categorize", Action::CategorizeMenu))
                .with_item(RibbonItem::LargeButton(follow_up)),
        )
        .with_group(
            RibbonGroup::create(label("azmail-group-find"))
                .with_icon(AzString::from("search"))
                .with_item(RibbonItem::Combo(find_contact(s, app)))
                .with_item(small("contacts", "azmail-cmd-address-book", Action::AddressBook))
                .with_item(small_menu("filter_list", "azmail-cmd-filter", Action::FilterMenu)),
        );

    // Send / Receive: Send & Receive | Download | Server.
    let mut cancel_all = button("cancel", "azmail-cmd-cancel-all", Action::CancelSendReceive);
    if !syncing {
        cancel_all = cancel_all.with_disabled(label("azmail-nothing-running"));
    }
    let send_receive = RibbonTab::create(label("azmail-tab-send-receive"))
        .with_icon("sync")
        .with_group(
            RibbonGroup::create(label("azmail-group-send-receive"))
                .with_item(big("sync", "azmail-cmd-send-receive-all", Action::SendReceive))
                .with_item(small("refresh", "azmail-cmd-update-folder", Action::SendReceive))
                .with_item(small("send", "azmail-cmd-send-all", Action::SendReceive))
                .with_item(small_menu("folder", "azmail-cmd-send-receive-groups", Action::SendReceiveGroupsMenu)),
        )
        .with_group(
            RibbonGroup::create(label("azmail-group-download"))
                .with_item(big("hourglass_empty", "azmail-cmd-show-progress", Action::ShowProgress))
                .with_item(RibbonItem::LargeButton(cancel_all)),
        )
        .with_group(
            RibbonGroup::create(label("azmail-group-server"))
                .with_item(RibbonItem::LargeButton(off("download", "azmail-cmd-download-headers", WHOLE_MESSAGES)))
                .with_item(RibbonItem::SmallButton(
                    off("download_done", "azmail-cmd-mark-download", WHOLE_MESSAGES).with_arrow(RibbonArrow::Menu),
                ))
                .with_item(RibbonItem::SmallButton(
                    off("file_download_off", "azmail-cmd-unmark-download", WHOLE_MESSAGES)
                        .with_arrow(RibbonArrow::Menu),
                ))
                .with_item(RibbonItem::SmallButton(
                    off("task_alt", "azmail-cmd-process-headers", WHOLE_MESSAGES).with_arrow(RibbonArrow::Menu),
                )),
        );

    // Folder: New | Actions | Clean Up | Properties.
    let folder = RibbonTab::create(label("azmail-tab-folder"))
        .with_icon("folder_open")
        .with_group(
            RibbonGroup::create(label("azmail-group-new"))
                .with_item(big("create_new_folder", "azmail-cmd-new-folder", Action::NewFolder))
                .with_item(RibbonItem::LargeButton(off("saved_search", "azmail-cmd-new-search-folder", READ_ONLY))),
        )
        .with_group(
            RibbonGroup::create(label("azmail-group-actions"))
                .with_item(big("drive_file_rename_outline", "azmail-cmd-rename-folder", Action::RenameFolder))
                .with_item(RibbonItem::SmallButton(off("file_copy", "azmail-cmd-copy-folder", READ_ONLY)))
                .with_item(RibbonItem::SmallButton(off("drive_file_move", "azmail-cmd-move-folder", READ_ONLY)))
                .with_item(small("folder_delete", "azmail-cmd-delete-folder", Action::DeleteFolder)),
        )
        .with_group(
            RibbonGroup::create(label("azmail-group-clean-up"))
                .with_item(big("mark_email_read", "azmail-cmd-mark-all-read", Action::MarkAllRead))
                .with_item(RibbonItem::LargeButton(off("rule", "azmail-cmd-run-rules", READ_ONLY)))
                .with_item(RibbonItem::LargeButton(
                    off("cleaning_services", "azmail-cmd-clean-up-folder", READ_ONLY).with_arrow(RibbonArrow::Menu),
                ))
                .with_item(big("delete_sweep", "azmail-cmd-delete-all", Action::DeleteAll)),
        )
        .with_group(
            RibbonGroup::create(label("azmail-group-properties"))
                .with_item(big("info", "azmail-cmd-folder-properties", Action::FolderProperties))
                .with_item(big("download", "azmail-cmd-load-older", Action::LoadOlder))
                .with_item(big("unfold_more", "azmail-cmd-conversation", Action::ToggleConversation)),
        );

    // View: Arrangement | Layout | Message | Zoom.
    let view = RibbonTab::create(label("azmail-tab-view"))
        .with_icon("visibility")
        .with_group(
            RibbonGroup::create(label("azmail-group-arrangement"))
                .with_item(RibbonItem::LargeButton(
                    button(
                        "calendar_month",
                        "azmail-cmd-date",
                        Action::Notice("azmail-notice-by-date"),
                    )
                    .with_toggled(true),
                ))
                .with_item(toggle("swap_vert", "azmail-cmd-reverse-sort", Action::ReverseSort, !s.newest_first))
                .with_item(toggle(
                    "filter_list",
                    "azmail-cmd-unread-only",
                    Action::FilterUnread(s.scope != 1),
                    s.scope == 1,
                )),
        )
        .with_group(
            RibbonGroup::create(label("azmail-group-layout"))
                .with_item(big_menu("view_sidebar", "azmail-cmd-navigation-pane", Action::NavigationPaneMenu))
                .with_item(big_menu("chrome_reader_mode", "azmail-cmd-reading-pane", Action::ReadingPaneMenu))
                .with_item(big_menu("checklist", "azmail-cmd-todo-bar", Action::TodoBarMenu)),
        )
        .with_group(
            RibbonGroup::create(label("azmail-group-message"))
                .with_item(toggle("notes", "azmail-cmd-plain-text", Action::PlainText, s.plain_text)),
        )
        .with_group(
            RibbonGroup::create(label("azmail-group-zoom"))
                .with_item(small("zoom_in", "azmail-cmd-zoom-in", Action::ZoomIn))
                .with_item(small("zoom_out", "azmail-cmd-zoom-out", Action::ZoomOut)),
        );
    // The Home tab's band, the same three rows as in the other document apps (`ui_home`). On a phone it
    // is the whole tab, tiny rows instead of the Outlook ribbon; on a desktop the groups follow it.
    let home = if strip.phone {
        RibbonTab::create(label("azmail-tab-home")).with_icon("home")
    } else {
        home
    };
    let home = home.with_location(crate::ui_home::band(s, app, strip.phone, strip.width));
    let phone = strip.phone;
    // The options every heavy app sets (the kit's `dress_ribbon`): the tab row is the window's title bar,
    // icon squares on a phone and words on a desktop, a button shows its words OR its icon (the label is
    // the name and the tooltip of an icon), the phone's rail keeps clear of the band, the window's ONE
    // chevron folds the band away, and the strip takes the status bar's band round the camera.
    let ribbon = azul_appkit::shell::dress_ribbon(
        Ribbon::create(vec![file, home, send_receive, folder, view])
            .with_active_tab(ui_frame::active_tab(s.backstage.is_some(), s.ribbon_tab))
            .with_on_tab_click(app.clone(), on_ribbon_tab as RibbonOnTabClickCallbackType)
            .with_tab_style(if phone { TabStyle::TouchPills } else { TabStyle::Pills }),
        strip,
    )
    // on a desktop and on a phone the chevron at the right end of the tab row folds the band
    .with_content_toggle(true);
    ribbon.dom_desktop().with_id(ids::RIBBON)
}

/// Home > Find: Outlook's "Find a Contact" box - the people of the shown folder; picking one
/// searches the list for their mail.
fn find_contact(s: &MailApp, app: &RefAny) -> ComboBox {
    let mut names: Vec<String> = Vec::new();
    for entry in &s.view {
        let name = display_name(&entry.from);
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
            if names.len() == 30 {
                break;
            }
        }
    }
    let names: Vec<AzString> = names.into_iter().map(AzString::from).collect();
    RibbonStyle::create_default()
        .styled_combo_box(names, "", 150)
        .with_placeholder(label("azmail-find-contact"))
        .with_accessibility_name(label("azmail-find-contact"))
        .with_on_select(app.clone(), on_find_contact as ComboBoxOnSelectCallbackType)
}

/// A contact picked (or typed) in Find a Contact: the list shows their mail.
extern "C" fn on_find_contact(mut data: RefAny, _info: CallbackInfo, state: ComboBoxState) -> Update {
    with_app(&mut data, |s, _| {
        let name = state.text.as_str().trim().to_string();
        if name.is_empty() || name == s.search {
            return Update::DoNothing;
        }
        s.search = name;
        s.first_row = 0;
        s.selection = azul::widgets::ListSelection::create();
        s.rebuild_view();
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// A Quick Step clicked: what it does in AzMail ([`QUICK_STEPS`]).
extern "C" fn on_quick_step(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let Some((_, _, action)) = QUICK_STEPS.get(index) else {
        return Update::DoNothing;
    };
    run_action(&mut data, &mut info, *action)
}

/// A ribbon tab: shown. FILE shows File's pages (the page shown last, else Info); any other tab leaves them (Outlook 2010's tabs).
extern "C" fn on_ribbon_tab(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    with_app(&mut data, |s, _| {
        if s.editor.as_ref().is_some_and(|e| e.saving) {
            return Update::DoNothing;
        }
        s.ribbon_tab = index;
        if index == 0 {
            if s.backstage.is_none() {
                s.backstage = Some(ui_backstage::PAGE_INFO);
            }
        } else {
            s.backstage = None;
            s.editor = None;
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

// ==== The footer ====

/// Whether the sync has something to say in the footer: a Send / Receive that runs, waits for the keychain, was stopped or failed, or
/// the passwords were not fetched yet (`keys_hint`). One that is idle or finished, and up to date, says nothing.
#[must_use]
pub(crate) fn sync_speaks(sync: &SyncState, keys_hint: bool) -> bool {
    keys_hint
        || matches!(sync, SyncState::Running { .. } | SyncState::Waiting(_) | SyncState::Stopped(_) | SyncState::Failed(_))
}

/// The frame's footer: what the app has to say right now (the notice of the last command, the sync while it runs, waits for the
/// keychain, was stopped or failed; a click on the sync runs Send / Receive). With none of them the window has no bar at its foot:
/// the counts are line 1 of the Home band and the sidebar's. A phone has no footer: the sync and the unread mail are the rail's
/// status slot, and the notice is one line over the list.
pub(crate) fn status_bar(s: &MailApp, app: &RefAny, phone: bool) -> Dom {
    if phone {
        return Dom::create_div();
    }
    let mut segments = Vec::new();
    if !s.notice.is_empty() {
        segments.push(StatusBarSegment::create(s.notice.as_str()));
    }
    let keys_hint = keys_waiting_line(s);
    if sync_speaks(&s.sync, keys_hint.is_some()) {
        let (text, kind) = match keys_hint {
            Some(hint) => (hint, StatusBarSyncKind::Offline),
            None => sync_line(&s.sync, s.accounts.is_empty(), || up_to_date(s)),
        };
        let icon = match kind {
            StatusBarSyncKind::Connected => "cloud_done",
            StatusBarSyncKind::Syncing => "sync",
            StatusBarSyncKind::Error => "error",
            StatusBarSyncKind::Offline => "cloud_off",
        };
        segments.push(
            StatusBarSegment::create(text)
                .with_icon(AzString::from(icon))
                .with_on_click(action_ref(app, Action::SendReceive), on_action as ButtonOnClickCallbackType),
        );
    }
    azul_appkit::notice::strip(segments)
}

/// The hint that stands in the sync line while no Send / Receive has asked the keychain for the passwords: the start asks
/// nothing, so "all folders are up to date" would not be true. `None` once the keychain was asked, or while a run goes on.
pub(crate) fn keys_waiting_line(s: &MailApp) -> Option<String> {
    keys_hint_due(&s.sync, !s.accounts.is_empty(), crate::keys_waiting(s)).then(|| t("azmail-status-keys-waiting"))
}

/// Whether the hint stands in the sync line: nothing runs (and nothing failed or stopped, which have their own words), an
/// account exists, and the keychain has not been asked for the passwords.
pub(crate) fn keys_hint_due(sync: &SyncState, has_accounts: bool, keys_waiting: bool) -> bool {
    matches!(sync, SyncState::Idle | SyncState::Done(_)) && has_accounts && keys_waiting
}

/// The status bar's sync line: a running Send / Receive's step, else what the last one came
/// to; `up_to_date` is Outlook 2010's "All folders are up to date." with the server.
pub(crate) fn sync_line(
    sync: &SyncState,
    no_account: bool,
    up_to_date: impl FnOnce() -> String,
) -> (String, StatusBarSyncKind) {
    match sync {
        SyncState::Running {
            status, percent, ..
        } => (
            t_args(
                "azmail-status-syncing",
                &[
                    ("status", Arg::from(t_label(status))),
                    ("percent", Arg::from(format!("{percent:.0}"))),
                ],
            ),
            StatusBarSyncKind::Syncing,
        ),
        // Without an account nothing is connected (Local Folders' Outbox went out: the
        // notice says how).
        _ if no_account => (t("azmail-no-account"), StatusBarSyncKind::Offline),
        // Outlook 2010: "All folders are up to date." beside "Connected to ...".
        SyncState::Done(_) => (up_to_date(), StatusBarSyncKind::Connected),
        SyncState::Waiting(text) => (t_label(text), StatusBarSyncKind::Syncing),
        SyncState::Stopped(text) => (t_label(text), StatusBarSyncKind::Connected),
        SyncState::Failed(text) => (t_label(text), StatusBarSyncKind::Error),
        SyncState::Idle => (up_to_date(), StatusBarSyncKind::Connected),
    }
}

/// The status bar's sync line while nothing runs: Outlook 2010's "All folders are up to date.",
/// and the server the shown account is connected to.
pub(crate) fn up_to_date(s: &MailApp) -> String {
    match s.current_account() {
        Some(account) => match &account.azlin {
            Some(link) => t_args(
                "azmail-up-to-date-azlin",
                &[("drive", Arg::from(link.drive_id.as_str()))],
            ),
            None => t_args(
                "azmail-up-to-date-server",
                &[("server", Arg::from(account.imap.host.as_str()))],
            ),
        },
        None => t("azmail-up-to-date"),
    }
}

// ==== The To-Do bar ====

/// The To-Do bar: the month, the appointments, and the shared task store's tasks (`todo.rs`;
/// a task's id in the bar is its index in `MailApp::tasks`).
pub(crate) fn todo_bar(s: &MailApp, app: &RefAny) -> Dom {
    let tasks: Vec<ToDoTask> = s
        .tasks
        .iter()
        .enumerate()
        .map(|(i, t)| ToDoTask::create(i as u64, t.title.as_str()).with_done(t.is_done()))
        .collect();
    ToDoBar::create(s.calendar.0, s.calendar.1, s.calendar.2)
        .with_today(s.today.0, s.today.1, s.today.2)
        .with_appointments_empty(label("azmail-todo-no-appointments"))
        .with_task_line(label("azmail-todo-new-task"), s.task_text.as_str())
        .with_tasks(tasks)
        .with_on_pick(app.clone(), on_todo_event as ToDoBarOnEventCallbackType)
        .with_on_task(app.clone(), on_todo_event as ToDoBarOnEventCallbackType)
        .dom()
}

extern "C" fn on_todo_event(mut data: RefAny, mut info: CallbackInfo, event: ToDoBarEvent) -> Update {
    with_app(&mut data, |s, app| {
        let now = chrono::Local::now().naive_local();
        // Each changed task, and how it was before (`None`: a new one).
        let changed: Vec<ChangedTask> = match event.kind {
            ToDoBarEventKind::DatePicked => {
                s.calendar = (event.date.year, event.date.month, event.date.day);
                Vec::new()
            }
            ToDoBarEventKind::TaskAdded => {
                let Some(task) = crate::todo::new_task(
                    event.text.as_str(),
                    &s.task_list,
                    &s.tasks,
                    crate::new_id(),
                    now,
                ) else {
                    return Update::DoNothing;
                };
                println!("AZMAIL_TASK_ADDED {}", task.key());
                s.task_text.clear();
                // The line follows the app's text again: the engine is told that the model holds
                // what was typed, as AzTasks does, or the line keeps the old words.
                let revision = info.get_document_text_revision();
                info.mark_text_revision_synced(revision);
                s.tasks.push(task.clone());
                vec![(task, None)]
            }
            ToDoBarEventKind::TaskToggled => {
                let Some(task) = s.tasks.get_mut(event.id as usize) else {
                    return Update::DoNothing;
                };
                // Ticking off a repeating task leaves its next occurrence, as in AzTasks.
                let before = task.clone();
                let next = crate::todo::toggle_done(task, now);
                let mut changed = vec![(task.clone(), Some(before))];
                // It may be there already: ticked off on another device too.
                let next = next.filter(|next| !s.tasks.iter().any(|t| t.id == next.id));
                changed.extend(next.clone().map(|t| (t, None)));
                s.tasks.extend(next);
                changed
            }
            ToDoBarEventKind::TaskOpened | ToDoBarEventKind::AppointmentOpened => {
                return Update::DoNothing;
            }
        };
        crate::todo::sort(&mut s.tasks);
        save_tasks(s, &mut info, app, &changed);
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// The write-back tag of the To-Do bar's task files.
const TAG_TASKS: u64 = 1;

/// A task the To-Do bar changed, and how it was before (`None`: a new one).
type ChangedTask = (azul_pim::task::Task, Option<azul_pim::task::Task>);

/// Writes `tasks` to their files in the shared task store, on a Thread (azlin-appkit's file
/// jobs on the data root's drive).
fn save_tasks(s: &MailApp, info: &mut CallbackInfo, app: RefAny, tasks: &[ChangedTask]) {
    let jobs: Vec<azul_appkit::FileJob> =
        tasks.iter().map(|(t, before)| crate::todo::put_job(t, before.as_ref())).collect();
    azul_appkit::ui::spawn_file_jobs(
        info,
        &s.data_root,
        jobs,
        app,
        TAG_TASKS,
        on_tasks_saved as WriteBackCallbackType,
    );
}

/// The task files are written (or a sentence says why not).
extern "C" fn on_tasks_saved(mut app: RefAny, mut reply: RefAny, _info: CallbackInfo) -> Update {
    let Some(reply) = azul_appkit::ui::take_reply(&mut reply) else {
        return Update::DoNothing;
    };
    let Some(error) = reply.outcomes.iter().find_map(azul_appkit::FileOutcome::error) else {
        for outcome in &reply.outcomes {
            if let azul_appkit::FileOutcome::Put { key, .. } = outcome {
                println!("AZMAIL_TASK_SAVED {key}");
            }
        }
        return Update::DoNothing;
    };
    with_app(&mut app, |s, _| {
        s.notice = t_args("azmail-task-not-saved", &[("why", Arg::from(t_label(&error)))]);
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

// ==== The message list ====

/// The name of an address entry ("Ben Okafor" from `Ben Okafor <ben@example.org>`); the
/// address when it has none.
pub(crate) fn display_name(entries: &str) -> String {
    let first = crate::compose::split_addresses(entries)
        .into_iter()
        .next()
        .unwrap_or_default();
    let mailbox = azul_pim::mail_address::parse_mailbox(&first);
    match mailbox.name.trim() {
        // A name that says an address would be taken for the sender: the real address stands there instead.
        name if name.is_empty() || crate::head::names_an_address(name) => crate::compose::bare_address(&first).unwrap_or(first),
        name => name.to_string(),
    }
}

pub(crate) fn message_list(s: &MailApp, app: &RefAny) -> Dom {
    if s.module == crate::ui_contacts::MODULE {
        return crate::ui_contacts::place(s, app);
    }
    if s.module != 0 {
        return module_placeholder(s.module);
    }
    if s.accounts.is_empty() && !s.shows_local() {
        // The real window, empty: one calm line and the way in (as File > Info > Add Account).
        return ShellEmptyState::create(label("azmail-no-account-yet"))
            .with_icon("inbox")
            .with_detail(label("azmail-no-account-detail"))
            .with_action_label(label("azmail-add-account"))
            .with_on_action(
                action_ref(app, Action::AddAccount),
                on_action as ButtonOnClickCallbackType,
            )
            .dom()
            .with_id(ids::NO_ACCOUNT);
    }
    let total = s.rows.len();
    let first = s.first_row.min(total.saturating_sub(1));
    let end = (first + LIST_WINDOW).min(total);
    let role = s.folder.as_deref().map_or(Role::Other, Role::of_key);
    let outbox = s.folder.as_deref() == Some(listing::OUTBOX_KEY);
    // Sent Items, Drafts and the Outbox show whom the mail is to, as Outlook does.
    let outgoing = outbox || matches!(role, Role::Sent | Role::Drafts);
    let today = chrono::NaiveDate::from_ymd_opt(s.today.0 as i32, s.today.1, s.today.2)
        .unwrap_or_default();
    let rows: Vec<SummaryRow> = s.rows[first..end]
        .iter()
        .enumerate()
        .filter_map(|(offset, row)| match row {
            ListRow::Group(group) => Some(SummaryRow::create_group(t(&group.message_id()))),
            ListRow::Message(uid) => {
                let entry = s.view.iter().find(|e| e.uid == *uid)?;
                let who = if outgoing {
                    t_args("azmail-list-to", &[("name", Arg::from(display_name(&entry.to)))])
                } else if entry.from.is_empty() {
                    t("azmail-unclear-sender")
                } else {
                    display_name(&entry.from)
                };
                let subject = if entry.subject.is_empty() {
                    t("azmail-no-subject")
                } else {
                    // An encrypted message that was opened shows its own subject; the files keep `...`.
                    s.crypt.subject(&entry.message_id, &entry.subject).to_string()
                };
                // A folded conversation says how many messages it holds.
                let who = match s.thread_counts.get(uid) {
                    Some(count) => t_args("azmail-list-conversation", &[("who", Arg::from(who)), ("count", Arg::from(*count))]),
                    None => who,
                };
                let read = s.flags.is_read(entry);
                let flagged = s.flags.is_flagged(entry);
                // The Outbox says why a mail waits and when it goes, not when it was written.
                let waiting = s.outbox_waiting.get(&entry.path).filter(|_| outbox);
                let date = match waiting {
                    Some(waiting) => listing::outbox_line(
                        waiting,
                        chrono::Utc::now().timestamp(),
                        today,
                        &chrono::Local,
                    ),
                    None => listing::list_date(&entry.date, today, &chrono::Local),
                };
                // The row is named for a screen reader with everything it shows and the long
                // date; the date's tooltip has the whole stamp. A waiting mail's date is its
                // status line: the tooltip says nothing more of it.
                let said_date = if waiting.is_some() {
                    date.clone()
                } else {
                    listing::list_date_spoken(&entry.date, today, &chrono::Local)
                };
                let name = listing::row_name(!read, flagged, &who, &subject, &said_date);
                let stamp = if waiting.is_some() {
                    String::new()
                } else {
                    listing::list_date_stamp(&entry.date, &chrono::Local).unwrap_or_default()
                };
                Some(
                    SummaryRow::create(u64::from(*uid), who, subject)
                        .with_date(date)
                        .with_unread(!read)
                        .with_flagged(flagged)
                        .with_accessible_name(name)
                        .with_tooltip(stamp)
                        .with_selected(s.selection.contains((first + offset) as u64)),
                )
            }
        })
        .collect();
    SummaryList::create(rows)
        .with_window(first, total)
        .with_row_height(if s.phone { ROW_HEIGHT_PHONE } else { ROW_HEIGHT })
        .with_group_height(if s.phone { GROUP_HEIGHT_PHONE } else { GROUP_HEIGHT })
        // A phone's row has no boxed flag button: a flagged message wears a flag glyph. An unread
        // mail has a dot instead of the envelope column, a read one has no mark.
        .with_mark(if s.phone { SummaryListMark::None } else { SummaryListMark::Flag })
        .with_unread_dot(true)
        .with_group_slots(crate::nav::group_slots(&s.rows))
        .with_fixed_heights(true)
        // the list has no header: the Home band's bar searches, and the order is a command of the View tab
        .with_header(false)
        .with_on_select(app.clone(), on_list_event as SummaryListOnEventCallbackType)
        .with_on_open(app.clone(), on_list_event as SummaryListOnEventCallbackType)
        .with_on_long_press(app.clone(), on_list_event as SummaryListOnEventCallbackType)
        .with_on_flag(app.clone(), on_list_event as SummaryListOnEventCallbackType)
        .with_on_delete(app.clone(), on_list_event as SummaryListOnEventCallbackType)
        .with_on_scroll(app.clone(), on_list_event as SummaryListOnEventCallbackType)
        .dom()
        .with_id(ids::MESSAGE_LIST)
}

/// Calendar and Tasks are other apps.
fn module_placeholder(module: usize) -> Dom {
    let (title, detail, icon) = match module {
        1 => ("azmail-module-calendar", "azmail-module-calendar-detail", "calendar_month"),
        _ => ("azmail-module-tasks", "azmail-module-tasks-detail", "task_alt"),
    };
    ShellEmptyState::create(label(title))
        .with_icon(icon)
        .with_detail(label(detail))
        .dom()
}

extern "C" fn on_list_event(mut data: RefAny, mut info: CallbackInfo, event: SummaryListEvent) -> Update {
    with_app(&mut data, |s, app| {
        // the share sheet is the platform's: asked here, where a callback has the engine at hand
        s.can_share = ui_share::can_share(&info);
        match event.kind {
            SummaryListEventKind::Select | SummaryListEventKind::Open => {
                let index = event.index;
                // A row beyond the rendered window (Home, End, a page): move the window there.
                if index < s.first_row || index >= s.first_row + LIST_WINDOW {
                    s.first_row = index.saturating_sub(LIST_WINDOW / 4);
                }
                let Some(uid) = s.entry_of_row(index).map(|e| e.uid) else {
                    return Update::RefreshDom;
                };
                s.selection = s
                    .selection
                    .clone()
                    .apply(index as u64, event.shift, event.ctrl);
                if !event.shift && !event.ctrl {
                    // a click, a tap or a key holds the selection and the Preview on this
                    // message until the list is scrolled on
                    s.scroll.chose(index);
                    stop_pictures(s, &mut info);
                    let flags = s.open_message(uid);
                    show_own_pictures(s, &mut info, &app);
                    // An Azlin account's big message is downloaded now.
                    crate::fetch_if_needed(s, &mut info, app.clone());
                    crate::ui_crypt::open_message(s, &mut info, app.clone());
                    if let Some(flags) = flags {
                        crate::save_flags(s, &mut info, app.clone(), flags);
                    }
                }
                // A draft opens in a compose window again: by a double click, on a phone by a tap (there
                // is nothing else to do with it, and nobody finds a double tap).
                let opens = event.kind == SummaryListEventKind::Open
                    || (ui_frame::phone_now(s) && !event.shift && !event.ctrl);
                if opens
                    && s.folder.as_deref() == Some(crate::compose::DRAFTS_FOLDER)
                {
                    ui_compose::open_compose(s, &mut info, app, ComposeKind::Draft);
                } else if opens && ui_compose::resend_of_open(s).is_some() {
                    ui_compose::open_compose(s, &mut info, app, ComposeKind::Again);
                }
            }
            SummaryListEventKind::LongPress => {
                // a phone's quick actions for the message: a long press selects it like a tap
                // does (and holds it until the list is scrolled on) and opens its sheet
                let index = event.index;
                let Some(uid) = s.entry_of_row(index).map(|e| e.uid) else {
                    return Update::DoNothing;
                };
                if !ui_frame::phone_now(s) {
                    return Update::DoNothing;
                }
                choose_row(s, &mut info, &app, index, uid);
                s.sheet = Some(uid);
            }
            SummaryListEventKind::ContextMenu => {
                // a right click, the Menu key or Shift+F10: a row outside the selection is
                // chosen first, a row inside it keeps the whole selection for the menu
                let index = event.index;
                let Some(uid) = s.entry_of_row(index).map(|e| e.uid) else {
                    return Update::DoNothing;
                };
                if !s.selection.contains(index as u64) {
                    choose_row(s, &mut info, &app, index, uid);
                }
                open_context_menu(&mut info, row_menu(&app));
                return Update::RefreshDom;
            }
            SummaryListEventKind::SelectAll => {
                // every message row; the date headings are not messages
                let keys = s
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| matches!(row, ListRow::Message(_)))
                    .map(|(index, _)| index as u64)
                    .collect::<Vec<_>>();
                s.selection.select_keys(keys);
            }
            SummaryListEventKind::Flag => {
                let Some(entry) = s.entry_of_row(event.index).cloned() else {
                    return Update::DoNothing;
                };
                let flagged = s.flags.is_flagged(&entry);
                s.flags.flagged.insert(entry.uid, !flagged);
                let flags = s.flags.clone();
                crate::save_flags(s, &mut info, app, flags);
            }
            SummaryListEventKind::Delete => delete_messages(s, &mut info, app),
            // the header says these, and the list has none
            SummaryListEventKind::Sort
            | SummaryListEventKind::SortDirection
            | SummaryListEventKind::Search
            | SummaryListEventKind::Scope => return Update::DoNothing,
            SummaryListEventKind::Scroll => {
                let (start, end) = (event.index, event.end);
                // The SELECTION and the Preview follow the message at the list's top edge (the
                // first message row at or after the first row in view); a click, a tap or a key
                // holds them until the list is scrolled on, and the scroll a choice itself makes
                // is not the reader's (`nav::ListScroll`). The message is shown without being
                // marked read: reading is a click or a tap.
                let shown = s
                    .open
                    .as_ref()
                    .filter(|o| s.folder.as_deref() == Some(o.folder.as_str()))
                    .map(|o| o.entry.uid);
                let moved = s.scroll.scrolled(&s.rows, start, end, shown);
                println!(
                    "AZMAIL_LIST_SCROLL {start} {end} {}",
                    if matches!(moved, crate::nav::Follow::Move { .. }) { "follow" } else { "keep" }
                );
                let followed = match moved {
                    crate::nav::Follow::Move { row, uid } => {
                        s.selection = azul::widgets::ListSelection::create().apply(row as u64, false, false);
                        follow_top(s, &mut info, &app, uid);
                        true
                    }
                    crate::nav::Follow::Keep => false,
                };
                let window_end = s.first_row + LIST_WINDOW;
                // Rebuild only when the view comes near the window's edges.
                let near_top = s.first_row > 0 && start < s.first_row + LIST_WINDOW / 8;
                let near_bottom = window_end < s.rows.len() && end + LIST_WINDOW / 8 > window_end;
                if !near_top && !near_bottom {
                    return if followed { Update::RefreshDom } else { Update::DoNothing };
                }
                s.first_row = start.saturating_sub(LIST_WINDOW / 4);
            }
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// Chooses row `index` (message `uid`) the way a tap does: it alone is selected, held until the
/// list is scrolled on, and its message is opened with its pictures and its download.
fn choose_row(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny, index: usize, uid: u32) {
    s.selection = azul::widgets::ListSelection::create().apply(index as u64, false, false);
    s.scroll.chose(index);
    stop_pictures(s, info);
    let flags = s.open_message(uid);
    show_own_pictures(s, info, app);
    crate::fetch_if_needed(s, info, app.clone());
    crate::ui_crypt::open_message(s, info, app.clone());
    if let Some(flags) = flags {
        crate::save_flags(s, info, app.clone(), flags);
    }
}

/// The menu of a message row: the commands of the ribbon's Respond, Delete and Move groups.
fn row_menu(app: &RefAny) -> Vec<MenuItem> {
    vec![
        menu_item(app, "azmail-cmd-reply", Action::Reply),
        menu_item(app, "azmail-cmd-reply-all", Action::ReplyAll),
        menu_item(app, "azmail-cmd-forward", Action::Forward),
        MenuItem::Separator,
        menu_item(app, "azmail-menu-flag", Action::ToggleFlag),
        menu_item(app, "azmail-cmd-archive", Action::Archive),
        menu_item(app, "azmail-cmd-junk", Action::Junk),
        menu_item(app, "azmail-cmd-delete", Action::Delete),
    ]
}

/// Opens `items` where the pointer is (a right click) or, with no pointer, where the engine puts it.
fn open_context_menu(info: &mut CallbackInfo, items: Vec<MenuItem>) {
    info.open_menu(Menu::create(items));
}

/// Shows message `uid` in the Preview WITHOUT marking it read (the phone's list was scrolled and the
/// message is at its top edge): its pictures and its download, as a tap has them.
pub(crate) fn follow_top(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny, uid: u32) {
    stop_pictures(s, info);
    s.peek_message(uid);
    crate::ui_crypt::peek_message(s);
    show_own_pictures(s, info, app);
    // An Azlin account's big message is downloaded now.
    crate::fetch_if_needed(s, info, app.clone());
}

// ==== The reading pane ====

/// The message's text or its sanitized HTML on its paper: what the Preview shows under the
/// sender line (`ui_preview.rs`).
pub(crate) fn message_body(s: &MailApp, open: &crate::OpenMessage, view: &message::MessageView) -> Dom {
    let html = open.sanitized.as_ref().filter(|_| !s.plain_text);
    if open.fetching {
        // An Azlin account's big message on its way from the drive: no error.
        Dom::create_span_with_text(open.error.as_str()).with_css("padding: 16px;")
    } else if !open.error.is_empty() {
        Dom::create_span_with_text(open.error.as_str()).with_css(ERROR_LINE)
    } else if let Some(documents) = crate::ui_crypt::body(s, open) {
        documents
    } else {
        document(s, html, &view.text)
    }
}

/// One document on its paper: its sanitized HTML, else its text.
pub(crate) fn document(s: &MailApp, html: Option<&html::Sanitized>, text: &str) -> Dom {
    match html {
            // A mail wider than the pane (its paper grows with it, `html.rs`) scrolls sideways
            // here. The zoom scales what the mail leaves to the paper (an `em` of the pane's
            // font); its own px sizes are its author's - azul has no CSS `zoom` yet.
            // TODO(LAYOUT7, wave 7): once CSS `zoom` lands, this box says `zoom: <s.zoom>%`
            // instead of the `em` (the mail's px sizes scale too, as in Outlook).
            Some(sanitized) => {
                let mut css = String::from("overflow-x: auto;");
                if (s.zoom - 100.0).abs() > f32::EPSILON {
                    css.push_str(&format!(" font-size: {:.2}em;", s.zoom / 100.0));
                }
                Dom::create_div().with_css(css).with_child(html_body(sanitized))
            }
            None => plain_body(text, s.zoom),
    }
}

/// Plain text on paper at `zoom` percent: every line a row, quoted lines indented behind a bar
/// in their level's colour.
fn plain_body(text: &str, zoom: f32) -> Dom {
    let scale = zoom / 100.0;
    let mut body = Dom::create_div().with_css(format!(
        "{PAPER} font-size: {:.4}rem; {FLORA_PAPER}",
        PAPER_FONT_SIZE * scale / ROOT_FONT_SIZE
    ));
    let line_height = PAPER_LINE_HEIGHT * scale / ROOT_FONT_SIZE;
    let lines = message::quote_lines(text);
    for line in lines.iter().take(MAX_LINES) {
        let css = if line.level == 0 {
            format!(
                "white-space: pre-wrap; min-height: {line_height:.4}rem; overflow-wrap: anywhere;"
            )
        } else {
            let colour = QUOTE_COLOURS[(line.level - 1) % QUOTE_COLOURS.len()];
            format!(
                "white-space: pre-wrap; min-height: {line_height:.4}rem; overflow-wrap: anywhere; \
                 margin-left: {}px; padding-left: 8px; border-left: 3px solid {colour}; color: \
                 {colour}; {FLORA_QUOTE}",
                (line.level - 1) * 12
            )
        };
        body.add_child(
            Dom::create_div()
                .with_css(css)
                .with_child(Dom::create_span_with_text(line.text.as_str())),
        );
    }
    if lines.len() > MAX_LINES {
        body.add_child(
            Dom::create_span_with_text(t_args(
                "azmail-more-lines",
                &[("count", Arg::from(lines.len() - MAX_LINES))],
            ))
                .with_css("font-size: 0.75rem; margin-top: 8px;"),
        );
    }
    body
}

/// The sanitized HTML part (already on its paper) through azul's own XML parser.
fn html_body(sanitized: &html::Sanitized) -> Dom {
    match Xml::from_str(sanitized.xhtml.as_str()) {
        ResultXmlXmlError::Ok(xml) => Dom::create_from_parsed_xml(xml),
        ResultXmlXmlError::Err(e) => Dom::create_span_with_text(t_args(
            "azmail-html-not-shown",
            &[("why", Arg::from(format!("{e:?}")))],
        ))
        .with_css(ERROR_LINE),
    }
}

// ==== Pictures: the mail's own at once, its web pictures after "Download pictures" ====
//
// Nothing is fetched or decoded on the UI thread: a download Thread fetches the web pictures
// one after the other through azul's HTTP client (each `download_bytes` blocks that worker; its
// bytes resume on the UI thread, where the mail's Budget is checked), and a decode Thread turns
// bytes into images and writes each back; the write-back puts it into the image cache under the
// key its `<img src>` names (the web address, or the `cid:` key of a part of the mail).

/// "Download pictures": the mail is sanitized again with its web pictures kept, and the
/// download Thread fetches the ones it shows ([`pictures::fetch_list`]: http / https, no
/// tracking pixel, at most `MAX_PICTURES`).
fn load_pictures(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny) {
    stop_pictures(s, info);
    let Some(open) = s.open.as_mut().filter(|open| crate::ui_crypt::may_fetch(open)) else {
        return;
    };
    let Some(part) = open.view.as_ref().and_then(|v| v.html.clone()) else {
        return;
    };
    open.pictures = true;
    let sanitized = html::sanitize_mail(
        &part,
        &html::PictureOptions {
            web: true,
            inline: pictures::content_ids(&open.inline),
            sheets: Vec::new(),
        },
    );
    let urls = pictures::fetch_list(&sanitized);
    let fonts = pictures::font_list(&sanitized);
    let sheets = pictures::sheet_list(&sanitized);
    open.sanitized = Some(sanitized);
    open.sheets.clear();
    open.fonts_asked = fonts.iter().map(|(_, url)| url.clone()).collect();
    if urls.is_empty() && fonts.is_empty() && sheets.is_empty() {
        return;
    }
    println!("AZMAIL_PICTURES_FETCH {}", urls.len());
    let thread = ThreadId::unique();
    open.pictures_thread = Some(thread);
    open.budget = pictures::Budget::default();
    let job = DownloadJob {
        app: app.clone(),
        folder: open.folder.clone(),
        uid: open.entry.uid,
        urls,
        fonts,
        sheets,
    };
    info.add_thread(
        thread,
        Thread::create(RefAny::new(job), app.clone(), download_thread),
    );
}

/// Stops the open mail's picture downloads (another mail is opened, or they start again).
pub(crate) fn stop_pictures(s: &mut MailApp, info: &mut CallbackInfo) {
    if let Some(thread) = s.open.as_mut().and_then(|open| open.pictures_thread.take()) {
        info.remove_thread(thread);
    }
}

/// The open mail's own pictures (`cid:` parts it shows): decoded on a Thread, no download.
pub(crate) fn show_own_pictures(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny) {
    let Some(open) = s.open.as_ref() else {
        return;
    };
    let mut decodes = open.sanitized.as_ref().map(|sanitized| pictures::inline_decodes(sanitized, &open.inline)).unwrap_or_default();
    // The documents of an opened message bring their own.
    for part in open.crypt.iter().flat_map(|shown| &shown.parts) {
        decodes.extend(part.sanitized.as_ref().map(|sanitized| pictures::inline_decodes(sanitized, &part.inline)).unwrap_or_default());
    }
    if decodes.is_empty() {
        return;
    }
    start_decode(info, app, &open.folder, open.entry.uid, decodes);
}

/// Decodes `pictures` (image-cache key, bytes) of message `uid` in `folder` on a Thread.
fn start_decode(
    info: &mut CallbackInfo,
    app: &RefAny,
    folder: &str,
    uid: u32,
    pictures: Vec<(String, Vec<u8>)>,
) {
    let job = DecodeJob {
        folder: folder.to_string(),
        uid,
        pictures,
    };
    info.add_thread(
        ThreadId::unique(),
        Thread::create(RefAny::new(job), app.clone(), decode_thread),
    );
}

/// What the download Thread fetches, for which message.
#[derive(Clone)]
struct DownloadJob {
    app: RefAny,
    folder: String,
    uid: u32,
    urls: Vec<String>,
    /// The mail's web fonts: each `(registered name, address)` (`pictures::font_list`).
    fonts: Vec<(String, String)>,
    /// Its remote style sheets (`pictures::sheet_list`).
    sheets: Vec<String>,
}

/// One remote style sheet on its way: the message, its place in the mail's list, its address.
#[derive(Clone)]
struct SheetRef {
    app: RefAny,
    folder: String,
    uid: u32,
    index: usize,
    url: String,
}

/// One web font on its way: the message it belongs to, the name it is registered under, its
/// address.
#[derive(Clone)]
struct FontRef {
    app: RefAny,
    folder: String,
    uid: u32,
    family: String,
    url: String,
}

/// One web picture on its way: the message it belongs to and its address.
#[derive(Clone)]
struct PictureRef {
    app: RefAny,
    folder: String,
    uid: u32,
    url: String,
}

/// Fetches the job's pictures one after the other through azul's HTTP client (no cookies;
/// size cap and timeout per picture), until it is stopped.
extern "C" fn download_thread(mut init: RefAny, _sender: ThreadSender, mut receiver: ThreadReceiver) {
    let Some(job) = init
        .downcast_ref::<DownloadJob>()
        .map(|job| DownloadJob::clone(&job))
    else {
        return;
    };
    let stopped = |receiver: &mut ThreadReceiver| {
        while let OptionThreadSendMsg::Some(message) = receiver.recv() {
            if matches!(message, ThreadSendMsg::TerminateThread) {
                return true;
            }
        }
        false
    };
    // The fonts first: the text is there before the pictures are.
    let fonts = HttpRequestConfig::create()
        .with_timeout(pictures::PICTURE_TIMEOUT_SECS)
        .with_max_size(pictures::MAX_FONT_BYTES as u64)
        .with_user_agent("AzMail");
    for (family, url) in &job.fonts {
        if stopped(&mut receiver) {
            return;
        }
        let _request = fonts.download_bytes(
            url.as_str(),
            RefAny::new(FontRef {
                app: job.app.clone(),
                folder: job.folder.clone(),
                uid: job.uid,
                family: family.clone(),
                url: url.clone(),
            }),
            on_font_bytes as ResumeCallbackType,
        );
    }
    // Then the style sheets: the mail is laid out again with each.
    let sheets = HttpRequestConfig::create()
        .with_timeout(pictures::PICTURE_TIMEOUT_SECS)
        .with_max_size(pictures::MAX_SHEET_BYTES as u64)
        .with_user_agent("AzMail");
    for (index, url) in job.sheets.iter().enumerate() {
        if stopped(&mut receiver) {
            return;
        }
        let _request = sheets.download_bytes(
            url.as_str(),
            RefAny::new(SheetRef {
                app: job.app.clone(),
                folder: job.folder.clone(),
                uid: job.uid,
                index,
                url: url.clone(),
            }),
            on_sheet_bytes as ResumeCallbackType,
        );
    }
    let config = HttpRequestConfig::create()
        .with_timeout(pictures::PICTURE_TIMEOUT_SECS)
        .with_max_size(pictures::MAX_PICTURE_BYTES as u64)
        .with_user_agent("AzMail");
    for url in &job.urls {
        // Stopped (another mail is open, or the mail's budget is spent): nothing more.
        while let OptionThreadSendMsg::Some(message) = receiver.recv() {
            if matches!(message, ThreadSendMsg::TerminateThread) {
                return;
            }
        }
        // Blocks this worker for the transfer; the bytes resume on the UI thread.
        let _request = config.download_bytes(
            url.as_str(),
            RefAny::new(PictureRef {
                app: job.app.clone(),
                folder: job.folder.clone(),
                uid: job.uid,
                url: url.clone(),
            }),
            on_picture_bytes as ResumeCallbackType,
        );
    }
}

/// A web font's bytes arrived (on the UI thread): counted against the mail's budget and
/// registered for the app under the mail's own name of it - the mail's text is laid out in it
/// at once (a WOFF or WOFF2 is unpacked by the registry).
extern "C" fn on_font_bytes(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(font) = data.downcast_ref::<FontRef>().map(|f| FontRef::clone(&f)) else {
        return Update::DoNothing;
    };
    let Some(answer) = HttpBytesResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let bytes = match answer.result {
        azul::error::ResultU8VecHttpError::Ok(bytes) => bytes.as_slice().to_vec(),
        azul::error::ResultU8VecHttpError::Err(e) => {
            eprintln!("[azmail] font {} not downloaded: {e:?}", font.url);
            return Update::DoNothing;
        }
    };
    let mut app = font.app.clone();
    with_app(&mut app, |s, _app| {
        let Some(open) = s
            .open
            .as_mut()
            .filter(|o| o.folder == font.folder && o.entry.uid == font.uid)
        else {
            return Update::DoNothing;
        };
        if !open.budget.take(bytes.len()) {
            eprintln!("[azmail] font {} left out ({} bytes)", font.url, bytes.len());
            return Update::DoNothing;
        }
        if info.register_font(font.family.as_str(), bytes) {
            println!("AZMAIL_FONT_REGISTERED {}", font.family);
            Update::RefreshDom
        } else {
            eprintln!("[azmail] font {} is no font", font.url);
            Update::DoNothing
        }
    })
    .unwrap_or(Update::DoNothing)
}

/// A remote style sheet arrived (on the UI thread): counted against the mail's budget, and the
/// mail is sanitized again with every sheet so far, in the mail's order - made safe and scoped
/// as its own `<style>` is. The fonts a sheet declares are fetched then too.
extern "C" fn on_sheet_bytes(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(sheet) = data.downcast_ref::<SheetRef>().map(|r| SheetRef::clone(&r)) else {
        return Update::DoNothing;
    };
    let Some(answer) = HttpBytesResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let bytes = match answer.result {
        azul::error::ResultU8VecHttpError::Ok(bytes) => bytes.as_slice().to_vec(),
        azul::error::ResultU8VecHttpError::Err(e) => {
            eprintln!("[azmail] style sheet {} not downloaded: {e:?}", sheet.url);
            return Update::DoNothing;
        }
    };
    let mut app = sheet.app.clone();
    with_app(&mut app, |s, app| {
        let Some(open) = s
            .open
            .as_mut()
            .filter(|o| o.folder == sheet.folder && o.entry.uid == sheet.uid && crate::ui_crypt::may_fetch(o))
        else {
            return Update::DoNothing;
        };
        let Some(part) = open.view.as_ref().and_then(|v| v.html.clone()) else {
            return Update::DoNothing;
        };
        if !open.budget.take(bytes.len()) {
            eprintln!("[azmail] style sheet {} left out ({} bytes)", sheet.url, bytes.len());
            return Update::DoNothing;
        }
        open.sheets.retain(|(i, _)| *i != sheet.index);
        open.sheets.push((sheet.index, String::from_utf8_lossy(&bytes).into_owned()));
        open.sheets.sort_by_key(|(i, _)| *i);
        let sanitized = html::sanitize_mail(
            &part,
            &html::PictureOptions {
                web: true,
                inline: pictures::content_ids(&open.inline),
                sheets: open.sheets.iter().map(|(_, css)| css.clone()).collect(),
            },
        );
        println!("AZMAIL_SHEET_APPLIED {}", sheet.url);
        let new_fonts: Vec<(String, String)> = pictures::font_list(&sanitized)
            .into_iter()
            .filter(|(_, url)| !open.fonts_asked.contains(url))
            .collect();
        open.sanitized = Some(sanitized);
        if !new_fonts.is_empty() {
            open.fonts_asked.extend(new_fonts.iter().map(|(_, url)| url.clone()));
            let job = DownloadJob {
                app: app.clone(),
                folder: open.folder.clone(),
                uid: open.entry.uid,
                urls: Vec::new(),
                fonts: new_fonts,
                sheets: Vec::new(),
            };
            info.add_thread(
                ThreadId::unique(),
                Thread::create(RefAny::new(job), app.clone(), download_thread),
            );
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// A web picture's bytes arrived (on the UI thread): counted against the mail's budget, then
/// decoded on a Thread. Past the mail's total the downloads stop.
extern "C" fn on_picture_bytes(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picture) = data
        .downcast_ref::<PictureRef>()
        .map(|p| PictureRef::clone(&p))
    else {
        return Update::DoNothing;
    };
    let Some(answer) = HttpBytesResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let bytes = match answer.result {
        azul::error::ResultU8VecHttpError::Ok(bytes) => bytes.as_slice().to_vec(),
        azul::error::ResultU8VecHttpError::Err(e) => {
            eprintln!("[azmail] picture {} not downloaded: {e:?}", picture.url);
            return Update::DoNothing;
        }
    };
    let mut app = picture.app.clone();
    with_app(&mut app, |s, app| {
        let Some(open) = s
            .open
            .as_mut()
            .filter(|o| o.folder == picture.folder && o.entry.uid == picture.uid)
        else {
            // Another mail is open now.
            return Update::DoNothing;
        };
        let len = bytes.len();
        if !open.budget.take(len) {
            if open.budget.spent_for(len) {
                // The mail's total is spent: no further download.
                if let Some(thread) = open.pictures_thread.take() {
                    info.remove_thread(thread);
                }
            }
            eprintln!("[azmail] picture {} left out ({len} bytes)", picture.url);
            return Update::DoNothing;
        }
        let (folder, uid) = (open.folder.clone(), open.entry.uid);
        start_decode(&mut info, &app, &folder, uid, vec![(picture.url.clone(), bytes)]);
        Update::DoNothing
    })
    .unwrap_or(Update::DoNothing)
}

/// What the decode Thread turns into images, for which message.
#[derive(Clone)]
struct DecodeJob {
    folder: String,
    uid: u32,
    /// The image-cache key and the bytes of each picture.
    pictures: Vec<(String, Vec<u8>)>,
}

/// A decoded picture, written back to the UI thread.
struct DecodedPicture {
    folder: String,
    uid: u32,
    key: String,
    image: RawImage,
}

/// Decodes the job's pictures and writes each one back as soon as it is ready.
extern "C" fn decode_thread(mut init: RefAny, mut sender: ThreadSender, mut receiver: ThreadReceiver) {
    let Some(job) = init
        .downcast_ref::<DecodeJob>()
        .map(|job| DecodeJob::clone(&job))
    else {
        return;
    };
    for (key, bytes) in job.pictures {
        while let OptionThreadSendMsg::Some(message) = receiver.recv() {
            if matches!(message, ThreadSendMsg::TerminateThread) {
                return;
            }
        }
        let image = match RawImage::decode_image_bytes_any(U8VecRef::from(bytes.as_slice())) {
            ResultRawImageDecodeImageError::Ok(image) => image,
            ResultRawImageDecodeImageError::Err(e) => {
                eprintln!("[azmail] picture {key} not decoded: {e:?}");
                continue;
            }
        };
        sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg {
            refany: RefAny::new(DecodedPicture {
                folder: job.folder.clone(),
                uid: job.uid,
                key,
                image,
            }),
            callback: WriteBackCallback {
                cb: on_picture_decoded,
                ctx: OptionRefAny::None,
            },
        }));
    }
}

/// A picture is decoded: into the image cache under its key, and the window redraws (if its
/// mail is still the open one).
extern "C" fn on_picture_decoded(mut app: RefAny, mut payload: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut decoded) = payload.downcast_mut::<DecodedPicture>() else {
        return Update::DoNothing;
    };
    let still_open = with_app(&mut app, |s, _| {
        s.open
            .as_ref()
            .is_some_and(|o| o.folder == decoded.folder && o.entry.uid == decoded.uid)
    })
    .unwrap_or(false);
    if !still_open {
        return Update::DoNothing;
    }
    let image = std::mem::replace(&mut decoded.image, RawImage::empty());
    match ImageRef::create_rawimage(image).into_option() {
        Some(image) => {
            println!("AZMAIL_PICTURE_SHOWN {}", decoded.key);
            info.add_image_to_cache(decoded.key.as_str(), image);
            Update::RefreshDom
        }
        None => Update::DoNothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The zoom is remembered as a number in settings.json: read back inside the status bar's
    /// range, 100 % when the value is missing or no number.
    #[test]
    fn the_zoom_setting_is_read_back_inside_the_range() {
        assert_eq!(zoom_setting(None), 100.0);
        assert_eq!(zoom_setting(Some("130")), 130.0);
        assert_eq!(zoom_setting(Some(" 80 ")), 80.0);
        assert_eq!(zoom_setting(Some("1000")), ZOOM_MAX);
        assert_eq!(zoom_setting(Some("5")), ZOOM_MIN);
        assert_eq!(zoom_setting(Some("big")), 100.0);
        assert_eq!(zoom_setting(Some("NaN")), 100.0);
    }

    /// `-` and `+` move the zoom by ten percent and stop at the range's ends.
    #[test]
    fn zoom_out_and_in_step_by_ten_and_stop_at_the_ends() {
        assert_eq!(zoom_by(100.0, 1.0), 110.0);
        assert_eq!(zoom_by(100.0, -1.0), 90.0);
        assert_eq!(zoom_by(ZOOM_MAX, 1.0), ZOOM_MAX);
        assert_eq!(zoom_by(ZOOM_MIN, -1.0), ZOOM_MIN);
        assert_eq!(zoom_by(57.0, -1.0), ZOOM_MIN);
    }

    /// Delete on EVERY row of the Outbox, for the tests that do not test the lock. The lock is the process's
    /// and a test of another module may hold it for the length of a send; a Delete that found it taken
    /// stops (it never waits) and is made again over the rows the Outbox still lists, as the window's next
    /// click would. The counts add up; the last pass says what is still being sent.
    fn delete_all_when_free(root: &crate::store::DriveFolder, id: &str) -> OutboxRemoval {
        delete_all_when_free_at(root, id, crate::now_unix())
    }

    /// [`delete_all_when_free`] at the clock `now`.
    fn delete_all_when_free_at(
        root: &crate::store::DriveFolder,
        id: &str,
        now: i64,
    ) -> OutboxRemoval {
        let mut total = OutboxRemoval::default();
        let started = std::time::Instant::now();
        loop {
            let listed = crate::send::outbox_entries(root, id);
            let index = crate::send::outbox_index(&listed);
            let waiting: std::collections::BTreeMap<String, crate::send::OutboxEntry> = index
                .iter()
                .zip(&listed)
                .map(|(row, entry)| (row.path.clone(), entry.clone()))
                .collect();
            let all: Vec<u32> = index.iter().map(|row| row.uid).collect();
            let done = remove_from_outbox(root, id, &index, &waiting, &all, now);
            total.removed += done.removed;
            total.waiting = done.waiting;
            total.problems.extend(done.problems);
            if !done.busy || started.elapsed() > std::time::Duration::from_secs(60) {
                total.busy = done.busy;
                return total;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// X-DELTA-APPS3-4: Delete in the Outbox takes out the rows that say "Not sent" - one whose
    /// message file is gone included, which nothing else could remove - and leaves a mail that is
    /// still being sent where it is.
    #[test]
    fn x_delta_apps3_4_delete_in_the_outbox_removes_failed_rows_and_leaves_waiting_ones() {
        use crate::{
            send::{self, OutboxState},
            testutil::{MailFolder, TempDir},
        };
        let dir = TempDir::new("outbox-delete");
        let root = dir.folder();
        let id = "ada@example.org";
        let outbox = crate::store::MailStore::new(send::outbox_dir(&root, id));
        let entry = |name: &str, state: OutboxState| send::OutboxEntry {
            format: String::from(send::OUTBOX_FORMAT),
            version: 1,
            id: name.to_string(),
            message_id: format!("{name}@example.org"),
            from: String::from("ada@example.org"),
            subject: name.to_string(),
            created: 1_790_843_400,
            attempts: 1,
            last_attempt: 0,
            next_attempt: 0,
            state,
            recipients: Vec::new(),
            reported: false,
            replaces: None,
        };
        let rows = [
            ("a-failed-and-gone", OutboxState::Failed, false),
            ("b-failed-with-file", OutboxState::Failed, true),
            ("c-waiting", OutboxState::Queued, true),
        ];
        for (name, state, file) in &rows {
            outbox
                .put(
                    &format!("{name}.json"),
                    serde_json::to_string(&entry(name, *state))
                        .unwrap()
                        .as_bytes(),
                )
                .unwrap();
            if *file {
                outbox
                    .put(&format!("{name}.eml"), b"Subject: x\r\n\r\nbody")
                    .unwrap();
            }
        }
        let listed = send::outbox_entries(&root, id);
        assert_eq!(listed.len(), 3);
        let done = delete_all_when_free(&root, id);
        assert_eq!(
            done,
            OutboxRemoval {
                removed: 2,
                waiting: 1,
                busy: false,
                problems: Vec::new()
            }
        );
        let left = send::outbox_entries(&root, id);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, "c-waiting", "the mail still being sent stays");
        let mut files: Vec<String> = std::fs::read_dir(send::outbox_dir(&root, id).path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        files.sort();
        assert_eq!(
            files,
            ["c-waiting.eml", "c-waiting.json"],
            "nothing else is left"
        );
        // What Delete took out is held, not gone (X-DELTA-APPS4-7): the entry of both rows and the
        // message file of the one that has one, under `removed/outbox/<stamp>/` of the account's
        // folder, where the sweep deletes it after 90 days.
        let held = crate::store::MailStore::new(crate::account::account_dir(&root, id))
            .keys(crate::store::REMOVED_PREFIX);
        let names: Vec<&str> = held
            .iter()
            .map(|key| key.rsplit('/').next().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "a-failed-and-gone.json",
                "b-failed-with-file.eml",
                "b-failed-with-file.json"
            ],
            "{held:?}"
        );
        assert!(
            held.iter().all(|key| key.starts_with("removed/outbox/")),
            "{held:?}"
        );
    }

    /// X-DELTA-APPS5-2 through the window's own function: the clock is passed in, and on a clock the account's record of
    /// the time refuses (a year back) Delete removes nothing - the row stays with its file - and says why as the
    /// problem of the row, the words of the notice the user reads; on a right clock the same Delete goes through.
    #[test]
    fn x_delta_apps5_2_delete_in_the_outbox_on_a_wrong_clock_is_a_problem_of_the_row_and_removes_nothing(
    ) {
        use crate::{
            send::{self, OutboxState},
            testutil::{MailFolder, TempDir},
        };
        const SEP_30: i64 = 1_790_757_720;
        let dir = TempDir::new("outbox-delete-clock");
        let root = dir.folder();
        let id = "ada@example.org";
        let account = crate::store::MailStore::new(crate::account::account_dir(&root, id));
        // The account's last Send/Receive: the `synced_at` of its Inbox's state.
        let mut state = crate::store::FolderState::create("INBOX", "Inbox", 1);
        state.synced_at = crate::message::rfc3339_utc(SEP_30);
        account
            .put(
                &crate::store::state_key("inbox"),
                state.to_json().as_bytes(),
            )
            .unwrap();
        let outbox = crate::store::MailStore::new(send::outbox_dir(&root, id));
        let failed = send::OutboxEntry {
            format: String::from(send::OUTBOX_FORMAT),
            version: 1,
            id: String::from("a-failed"),
            message_id: String::from("a-failed@example.org"),
            from: String::from("ada@example.org"),
            subject: String::from("a-failed"),
            created: SEP_30,
            attempts: 1,
            last_attempt: 0,
            next_attempt: 0,
            state: OutboxState::Failed,
            recipients: Vec::new(),
            reported: false,
            replaces: None,
        };
        outbox
            .put(
                "a-failed.json",
                serde_json::to_string(&failed).unwrap().as_bytes(),
            )
            .unwrap();
        outbox
            .put("a-failed.eml", b"Subject: x\r\n\r\nbody")
            .unwrap();
        // A clock a year back: refused, the row and its file stay, the problem is the refusal's words.
        let done = delete_all_when_free_at(&root, id, SEP_30 - 365 * 86_400);
        assert_eq!((done.removed, done.waiting, done.busy), (0, 0, false));
        assert_eq!(done.problems.len(), 1, "{done:?}");
        assert!(
            done.problems[0].contains("more than a day before the last Send/Receive")
                && done.problems[0].ends_with(": nothing is removed from the Outbox"),
            "{done:?}"
        );
        assert_eq!(send::outbox_entries(&root, id).len(), 1, "the row stays");
        assert!(
            account.keys(crate::store::REMOVED_PREFIX).is_empty(),
            "nothing is held"
        );
        // The right clock: the same Delete goes through.
        let done = delete_all_when_free_at(&root, id, SEP_30 + 3600);
        assert_eq!((done.removed, done.problems.len()), (1, 0), "{done:?}");
        assert!(send::outbox_entries(&root, id).is_empty());
        assert_eq!(account.keys(crate::store::REMOVED_PREFIX).len(), 2);
    }

    /// X-DELTA-APPS4-6, RED on the code before: Delete took the Outbox's lock with `lock()` inside
    /// the click callback, and Send/Receive holds that lock across every SMTP session of a retry: the
    /// window did not repaint until the sends ended. Now Delete answers at once - nothing removed,
    /// `busy` - and the notice says to try again in a moment, in both languages.
    #[test]
    fn x_delta_apps4_6_delete_in_the_outbox_answers_at_once_while_send_receive_holds_it() {
        use crate::{
            send::{self, OutboxState},
            testutil::{MailFolder, TempDir},
        };
        let dir = TempDir::new("outbox-delete-busy");
        let root = dir.folder();
        let id = "ada@example.org";
        let outbox = crate::store::MailStore::new(send::outbox_dir(&root, id));
        let failed = send::OutboxEntry {
            format: String::from(send::OUTBOX_FORMAT),
            version: 1,
            id: String::from("a-failed"),
            message_id: String::from("a-failed@example.org"),
            from: String::from("ada@example.org"),
            subject: String::from("a-failed"),
            created: 1_790_843_400,
            attempts: 1,
            last_attempt: 0,
            next_attempt: 0,
            state: OutboxState::Failed,
            recipients: Vec::new(),
            reported: false,
            replaces: None,
        };
        outbox
            .put(
                "a-failed.json",
                serde_json::to_string(&failed).unwrap().as_bytes(),
            )
            .unwrap();
        outbox
            .put("a-failed.eml", b"Subject: x\r\n\r\nbody")
            .unwrap();
        let listed = send::outbox_entries(&root, id);
        let index = send::outbox_index(&listed);
        let waiting: std::collections::BTreeMap<String, send::OutboxEntry> = index
            .iter()
            .zip(&listed)
            .map(|(row, entry)| (row.path.clone(), entry.clone()))
            .collect();
        let all: Vec<u32> = index.iter().map(|row| row.uid).collect();
        // Send/Receive is in the middle of a retry.
        let guard = send::lock_outbox();
        let (sender, receiver) = std::sync::mpsc::channel();
        let (thread_root, thread_index, thread_waiting, thread_all) =
            (root.clone(), index.clone(), waiting.clone(), all.clone());
        let delete = std::thread::spawn(move || {
            let _ = sender.send(remove_from_outbox(
                &thread_root,
                id,
                &thread_index,
                &thread_waiting,
                &thread_all,
                crate::now_unix(),
            ));
        });
        let answered = receiver.recv_timeout(std::time::Duration::from_secs(5));
        // Released before anything is judged, so that a Delete that does wait can end.
        drop(guard);
        delete.join().unwrap();
        let done = answered.expect("it answered at once and did not wait for Send/Receive");
        assert_eq!(
            done,
            OutboxRemoval {
                removed: 0,
                waiting: 0,
                busy: true,
                problems: Vec::new()
            }
        );
        assert_eq!(
            send::outbox_entries(&root, id).len(),
            1,
            "nothing was removed"
        );
        // The notice says what to do, in both languages.
        let _words = crate::l10n::in_english();
        assert_eq!(
            t("azmail-notice-outbox-busy"),
            "Send/Receive is using the Outbox: try again in a moment."
        );
        let _language = azul_appkit::l10n::set_locale("de-DE");
        let german = t("azmail-notice-outbox-busy");
        let _words = crate::l10n::in_english();
        assert!(
            german.starts_with("Senden/Empfangen benutzt den Postausgang"),
            "{german}"
        );
        // Send/Receive is done: the same Delete goes through.
        let done = delete_all_when_free(&root, id);
        assert_eq!((done.removed, done.busy), (1, false));
    }
}

#[cfg(test)]
#[path = "ui_window_setting_test.rs"]
mod ui_window_setting_test;
