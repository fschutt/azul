//! The main window's chrome on azul's app frame (`ui_frame.rs`): the ribbon (File = the location,
//! HOME, VIEW), the status bar, and the pages of the old FILE menu - Info, Open & Export (.ics),
//! Print (`print_ui.rs`), Calendars, Options, About - which are dialogs now (`ui_dialogs.rs`: the
//! engine's `Modal`, an OS window on a desktop and an inline sheet on a phone). What the window shows
//! besides: the sidebar (`ui_sidebar.rs`), the view (`views_ui.rs`), the Preview (`ui_preview.rs`).

use std::path::PathBuf;

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, ResumeCallbackType,
        RibbonOnTabClickCallbackType, TextInputOnFocusLostCallbackType, TextInputOnVirtualKeyDownCallbackType,
    },
    css::DarkLightMode,
    dialog::{FileDialog, FileOpenResult},
    dom::VirtualKeyCode,
    option::{OptionDarkLightMode, OptionFileTypeList, OptionString},
    prelude::*,
    str::String as AzString,
    widgets::{
        CheckBoxState, OnTextInputReturn, Ribbon, RibbonButtonFace, RibbonGroup, RibbonItem, RibbonTab,
        StatusBar, StatusBarSync, StatusBarSyncKind, TabLabels, TabStyle, TextInputState,
        TextInputValid,
    },
};
use azul_appkit::{
    args::LanguagePref,
    l10n::{label, t, t_args, t_text, Arg},
    pieces::{self, flex_row},
    ribbon::callback_button,
};
use chrono::NaiveDate;

use crate::{
    args::BackstagePage,
    calendars::{self, Calendar, Colour},
    editor_ui, event, ics, ids, meet_rooms, print, settings, tasks, ui_frame, ui_location,
    views::ViewKind,
    CalState, ERROR, LABEL, PAGE, SECONDARY,
};

// ==== Ribbon ====

// Each button has its own callback on the app: azlin-appkit's one ribbon builder,
// `callback_button`.
fn large(app: &RefAny, icon: &str, label: &str, cb: ButtonOnClickCallbackType) -> RibbonItem {
    RibbonItem::LargeButton(callback_button(icon, label, app.clone(), cb))
}

fn toggled(
    app: &RefAny,
    icon: &str,
    label: &str,
    on: bool,
    cb: ButtonOnClickCallbackType,
) -> RibbonItem {
    RibbonItem::LargeButton(callback_button(icon, label, app.clone(), cb).with_toggled(on))
}

/// The views, the shown one pressed in.
fn arrange_group(s: &CalState, app: &RefAny) -> RibbonGroup {
    let views: [(ViewKind, ButtonOnClickCallbackType); 6] = [
        (ViewKind::Day, on_view_day),
        (ViewKind::WorkWeek, on_view_work_week),
        (ViewKind::Week, on_view_week),
        (ViewKind::Month, on_view_month),
        (ViewKind::Schedule, on_view_schedule),
        (ViewKind::Agenda, on_view_agenda),
    ];
    views
        .into_iter()
        .fold(RibbonGroup::create(label("azcalendar-arrange")), |group, (view, cb)| {
            group.with_item(toggled(app, view.icon(), view.label(), s.view == view, cb))
        })
}

/// The groups after the band on a desktop's Home tab (a phone has none): New, Go to, the views and the calendars.
fn home_groups(home: RibbonTab, s: &CalState, app: &RefAny) -> RibbonTab {
    home.with_group(
        RibbonGroup::create(label("azcalendar-new"))
            .with_item(large(app, "event", "azcalendar-new-appointment", editor_ui::on_new_appointment))
            .with_item(large(app, "video_call", "azcalendar-new-meeting", editor_ui::on_new_meeting)),
    )
    .with_group(
        RibbonGroup::create(label("azcalendar-go-to"))
            .with_item(large(app, "today", "azcalendar-today", on_today))
            .with_item(large(app, "date_range", "azcalendar-next-7-days", on_next_seven_days)),
    )
    .with_group(arrange_group(s, app))
    .with_group(
        RibbonGroup::create(label("azcalendar-manage-calendars"))
            .with_item(large(app, "folder_open", "azcalendar-file-open", on_open_page))
            .with_item(large(app, "edit_calendar", "azcalendar-file-calendars", on_calendars_page))
            .with_item(large(app, "print", "azcalendar-file-print", on_print_page)),
    )
}

/// File (the location: `ui_location.rs`), HOME and VIEW; the tab strip is the window's title bar
/// (`strip`: the room the OS's window controls take, a phone's icon squares).
pub(crate) fn ribbon(s: &CalState, app: &RefAny, strip: &ui_frame::Strip) -> Dom {
    let file = RibbonTab::create(label("azcalendar-tab-file"))
        .with_icon("folder")
        .with_location(ui_location::location(s, app));
    // A phone's Home is the band alone: the views, the calendars and the print page are the rail's, the sheets' and the search bar's `/commands`.
    let home = RibbonTab::create(label("azcalendar-tab-home")).with_icon("home");
    let home = if strip.phone { home } else { home_groups(home, s, app) };
    let home = home.with_location(ui_location::band(s, app, strip.phone, strip.width));
    let view = RibbonTab::create(label("azcalendar-tab-view"))
        .with_icon("visibility")
        .with_group(arrange_group(s, app))
        .with_group(
            RibbonGroup::create(label("azcalendar-layout"))
                .with_item(toggled(
                    app,
                    "view_sidebar",
                    "azcalendar-navigation-pane",
                    s.sidebar == azul::widgets::SidebarState::Expanded,
                    on_toggle_navigation,
                ))
                .with_item(toggled(
                    app,
                    "chrome_reader_mode",
                    "azcalendar-preview-pane",
                    s.show_preview,
                    on_toggle_preview,
                )),
        )
        .with_group(
            RibbonGroup::create(label("azcalendar-look"))
                .with_item(large(app, "crop_square", "kit-theme-flat", on_flat))
                .with_item(large(app, "local_florist", "kit-theme-flora", on_flora))
                .with_item(large(app, "light_mode", "kit-mode-light", on_light))
                .with_item(large(app, "dark_mode", "kit-mode-dark", on_dark)),
        );
    let phone = strip.phone;
    Ribbon::create(vec![file, home, view])
        .with_active_tab(s.ribbon_tab)
        .with_on_tab_click(app.clone(), on_ribbon_tab as RibbonOnTabClickCallbackType)
        // No title row over the ribbon: its tabs are the title bar.
        .with_tabs_in_titlebar(ui_frame::strip_offsets(strip))
        // The tabs are buttons on the leather: a finger's size and ONE ICON each on a phone, text
        // on a desktop.
        .with_tab_style(if phone { TabStyle::TouchPills } else { TabStyle::Pills })
        .with_labels(TabLabels::Auto)
        // a phone has room for the icon or the word: no icon tells a day, a week and a work week apart (the kit's
        // `dress_ribbon_in_words` for the ribbons it dresses)
        .with_button_face(if phone { RibbonButtonFace::Text } else { RibbonButtonFace::Both })
        // the phone's 18 px rail stands beside the band, under the tab row: the band keeps clear
        .with_content_inset(strip.content_inset)
        // the window's ONE chevron folds the band away
        .with_content_toggle(true)
        .with_available_width(strip.width)
        .dom_desktop()
        .with_id(ids::RIBBON)
}

// ==== Status bar ====

/// What the footer says about the meeting links that wait to be sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkNote {
    /// This many links are on their way to the server now.
    Sending(usize),
    /// This many links wait and the server was not reached.
    Unreached(usize),
    /// This many links wait for the server.
    Waiting(usize),
}

/// The note of the footer: none while no link waits to be sent, else the state of the links that
/// wait (`syncing` of them are on their way, `failed` when the last attempt did not reach the server).
pub(crate) fn link_note(pending: usize, syncing: usize, failed: bool) -> Option<LinkNote> {
    if pending == 0 {
        None
    } else if syncing > 0 {
        Some(LinkNote::Sending(syncing))
    } else if failed {
        Some(LinkNote::Unreached(pending))
    } else {
        Some(LinkNote::Waiting(pending))
    }
}

/// The footer: the state of the meeting links that wait to be sent (a click sends them now). No bar
/// while none waits.
pub(crate) fn status_bar(s: &CalState, app: &RefAny) -> Dom {
    // the footer exists only while meeting links wait to be sent: the range shown is the heading of the band
    let Some(note) = link_note(s.pending_links(), s.syncing.len(), !s.sync_error.is_empty()) else {
        return Dom::create_div();
    };
    let count = |key: &str, n: usize| t_args(key, &[("count", Arg::from(n))]);
    let (sync, kind) = match note {
        LinkNote::Sending(n) => (count("azcalendar-status-sending", n), StatusBarSyncKind::Syncing),
        LinkNote::Unreached(n) => (count("azcalendar-status-links-unreached", n), StatusBarSyncKind::Error),
        LinkNote::Waiting(n) => (count("azcalendar-status-links-waiting", n), StatusBarSyncKind::Offline),
    };
    StatusBar::create(Vec::new())
        .with_sync(StatusBarSync::create(sync, kind).with_on_click(app.clone(), crate::on_sync_now))
        .dom()
}

// ==== The pages of the old FILE menu (dialogs: `ui_dialogs.rs`) ====

// The pieces take keys of the resources, or words as they are (appkit's label).

pub(crate) fn page_title(text: &str) -> Dom {
    Dom::create_span_with_text(label(text)).with_css("font-size: 1.75rem; margin-bottom: 8px;")
}

fn heading(text: &str) -> Dom {
    Dom::create_span_with_text(label(text))
        .with_css("font-size: 1rem; font-weight: bold; margin-top: 22px; margin-bottom: 4px;")
}

fn note(text: &str) -> Dom {
    Dom::create_span_with_text(label(text))
        .with_css(format!("font-size: 0.75rem; {SECONDARY} margin-top: 4px;"))
}

/// A line of a page: the kit's flex row, below the line before it.
fn line(children: Vec<Dom>) -> Dom {
    flex_row("margin-top: 8px;", children)
}

/// The kit's button, with room after it (the buttons of a [`line`] sit side by side).
fn button(label: &str, id: AzString, app: &RefAny, cb: ButtonOnClickCallbackType) -> Dom {
    pieces::button(label, id, app, cb).with_css("margin-right: 8px;")
}

/// The kit's primary button, with room after it.
fn primary(label: &str, id: AzString, app: &RefAny, cb: ButtonOnClickCallbackType) -> Dom {
    pieces::primary(label, id, app, cb).with_css("margin-right: 8px;")
}

/// How the meeting links that wait for the server stand, in a sentence.
pub(crate) fn sync_status(s: &CalState) -> String {
    match (s.pending_links(), s.sync_error.is_empty()) {
        (n, true) => t_args("azcalendar-sync-sending", &[("count", Arg::from(n))]),
        (n, false) => t_args(
            "azcalendar-sync-waiting",
            &[
                ("count", Arg::from(n)),
                ("why", Arg::from(t_text(&s.sync_error))),
            ],
        ),
    }
}

/// A calendar, for the callbacks of its row on the Calendars page.
struct CalendarRef {
    app: RefAny,
    id: String,
}

/// Info: where the calendar is, what it holds, the meeting server.
pub(crate) fn info_page(s: &CalState, app: &RefAny) -> Dom {
    let repeating = s.events.iter().filter(|e| e.repeat.is_some()).count();
    let page = Dom::create_div()
        .with_css(PAGE)
        .with_child(heading("azcalendar-module-calendar"))
        .with_child(note(&t_args(
            "azcalendar-info-counts",
            &[
                ("events", Arg::from(s.events.len())),
                ("repeating", Arg::from(repeating)),
                ("calendars", Arg::from(s.calendars.len())),
                ("tasks", Arg::from(s.tasks.len())),
            ],
        )))
        .with_child(note(&t_args(
            "azcalendar-info-data-folder",
            &[("folder", Arg::from(s.data_dir.display().to_string()))],
        )));
    if s.server.is_empty() {
        return page;
    }
    page.with_child(heading("azcalendar-meeting-server"))
        .with_child(note(&s.server))
        .with_child(waiting_links(s, app, "azcalendar-sync-meeting-links-now", ids::INFO_SYNC))
}

/// While meeting links wait for the server: how they stand, and the button that sends them now (`text` in the page's
/// words). Nothing once all of them are there.
fn waiting_links(s: &CalState, app: &RefAny, text: &str, id: AzString) -> Dom {
    if s.pending_links() == 0 {
        return Dom::create_div();
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(note(&sync_status(s)))
        .with_child(line(vec![button(text, id, app, crate::on_sync_now)]))
}

/// The calendars' names for a list, with one choice more at the end (`last`).
fn calendar_names(s: &CalState, last: &str) -> Vec<String> {
    let mut names: Vec<String> = s.calendars.iter().map(crate::calendar_name).collect();
    names.push(last.to_string());
    names
}

/// The file to import on a desktop: its path, or Browse.
fn import_file(s: &CalState, app: &RefAny) -> Dom {
    line(vec![
        crate::text_field(
            &s.import_path,
            "azcalendar-path-of-file",
            "azcalendar-file-import",
            ids::IMPORT_PATH,
            app.clone(),
            on_import_path,
        ),
        button("azcalendar-browse", ids::IMPORT_BROWSE, app, on_import_browse),
    ])
}

/// The file to import on a phone, which has no paths to type: the button, then the name of the file chosen.
fn chosen_file(s: &CalState, app: &RefAny) -> Dom {
    let name = std::path::Path::new(s.import_path.trim())
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    line(vec![
        button("azcalendar-choose-file", ids::IMPORT_BROWSE, app, on_import_browse),
        Dom::create_span_with_text(name).with_css("flex-grow: 1; min-width: 0px; overflow-wrap: anywhere;"),
    ])
}

/// Open & Export: import an .ics file (a path, or Browse), into a calendar; export one (or
/// all) as an .ics file.
pub(crate) fn open_page(s: &CalState, app: &RefAny, phone: bool) -> Dom {
    let mut page = Dom::create_div()
        .with_css(PAGE)
        .with_child(heading("azcalendar-import-icalendar-file-ics"))
        .with_child(if phone { chosen_file(s, app) } else { import_file(s, app) })
        .with_child(line(vec![
            Dom::create_span_with_text(label("azcalendar-into")).with_css(format!("margin-right: 8px; {SECONDARY}")),
            crate::drop_down(
                calendar_names(s, "azcalendar-new-calendar-named-after"),
                s.import_calendar.min(s.calendars.len()),
                "azcalendar-import-into",
                ids::IMPORT_CALENDAR,
                app.clone(),
                on_import_calendar,
            ),
            primary("azcalendar-import", ids::IMPORT_RUN, app, on_import_run),
        ]))
        .with_child(line(vec![button(azul_importer::ui::COMMAND, ids::IMPORT_OTHER, app, on_import_other)]))
        .with_child(heading("azcalendar-export-calendar-as-icalendar"))
        .with_child(line(vec![
            // Exports go into the data folder's `exports` folder (the data tree a sync sees).
            crate::text_field(
                &s.export_path,
                "azcalendar-calendar-ics-exports-folder",
                "azcalendar-file-name-export",
                ids::EXPORT_PATH,
                app.clone(),
                on_export_path,
            ),
        ]))
        .with_child(line(vec![
            Dom::create_span_with_text(label("azcalendar-module-calendar"))
                .with_css(format!("margin-right: 8px; {SECONDARY}")),
            crate::drop_down(
                calendar_names(s, "azcalendar-all-calendars"),
                s.export_calendar.min(s.calendars.len()),
                "azcalendar-calendar-export",
                ids::EXPORT_CALENDAR,
                app.clone(),
                on_export_calendar,
            ),
            primary("azcalendar-export", ids::EXPORT_RUN, app, on_export_run),
        ]));
    if !s.io_message.is_empty() {
        let css = if s.io_failed {
            ERROR.to_string()
        } else {
            format!("font-size: 0.8125rem; margin-top: 12px; {SECONDARY}")
        };
        page.add_child(
            Dom::create_span_with_text(s.io_message.as_str())
                .with_id(ids::IO_MESSAGE)
                .with_css(css),
        );
    }
    page
}

/// Calendars: each with its name (Enter renames), colour and Remove; and a new one.
pub(crate) fn calendars_page(s: &CalState, app: &RefAny) -> Dom {
    let mut page = Dom::create_div()
        .with_css(PAGE);
    let colours: Vec<String> = Colour::ALL.iter().map(|c| c.label().to_string()).collect();
    for (index, c) in s.calendars.iter().enumerate() {
        if s.from_server.has_calendar(&c.id) {
            page.add_child(crate::server_events::calendar_row(c));
            continue;
        }
        let target = || {
            RefAny::new(CalendarRef {
                app: app.clone(),
                id: c.id.clone(),
            })
        };
        let mut row = vec![
            Dom::create_div().with_css(format!(
                "width: 14px; height: 14px; border-radius: 3px; margin-right: 8px; flex-shrink: \
                 0; {}",
                c.colour.swatch_css()
            )),
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0; margin-right: 8px;")
                .with_child(
                    TextInput::create()
                        .with_text(crate::calendar_name(c).as_str())
                        .with_accessibility_name(t_args(
                            "azcalendar-calendar-name-of",
                            &[("name", Arg::from(crate::calendar_name(c)))],
                        ))
                        .with_on_text_input(target(), on_calendar_name_typed)
                        .with_on_virtual_key_down(target(), on_calendar_rename as TextInputOnVirtualKeyDownCallbackType)
                        .with_on_focus_lost(target(), on_calendar_name_left as TextInputOnFocusLostCallbackType)
                        .dom()
                        .with_id(ids::calendar_name(&c.id)),
                ),
            crate::drop_down(
                colours.clone(),
                Colour::ALL.iter().position(|x| *x == c.colour).unwrap_or(0),
                &t_args(
                    "azcalendar-calendar-colour-of",
                    &[("name", Arg::from(crate::calendar_name(c)))],
                ),
                ids::calendar_colour(index),
                target(),
                on_calendar_colour,
            ),
        ];
        if !c.is_default() {
            row.push(
                Button::create(label("azcalendar-remove"))
                    .with_on_click(target(), on_calendar_remove)
                    .dom()
                    .with_id(ids::calendar_remove(index)),
            );
        }
        page.add_child(line(row));
    }
    if s.calendars.iter().any(|c| !c.is_default() && !s.from_server.has_calendar(&c.id)) {
        page.add_child(note("azcalendar-press-enter-name-rename"));
    }
    page.add_child(heading("azcalendar-new-calendar"));
    page.add_child(line(vec![
        crate::text_field(
            &s.calendar_name,
            "azcalendar-name",
            "azcalendar-new-calendar-s-name",
            ids::CALENDAR_NEW,
            app.clone(),
            on_new_calendar_name,
        ),
        primary("azcalendar-add", ids::CALENDAR_ADD, app, on_calendar_add),
    ]));
    if !s.calendar_error.is_empty() {
        page.add_child(Dom::create_span_with_text(s.calendar_error.as_str()).with_css(ERROR));
    }
    page.with_child(crate::server_events::accounts(s, app))
}

/// The theme and the mode of the window now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shown {
    pub flora: bool,
    pub dark: bool,
}

/// One of several choices side by side: the one that is on is a primary button.
fn choice(on: bool, text: &str, id: AzString, app: &RefAny, cb: ButtonOnClickCallbackType) -> Dom {
    if on {
        primary(text, id, app, cb)
    } else {
        button(text, id, app, cb)
    }
}

/// Options: the meeting server, and the look.
pub(crate) fn options_page(s: &CalState, app: &RefAny, phone: bool, now: Shown) -> Dom {
    let mut server = Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(line(vec![crate::text_field(
            &s.server_text,
            "https://meet.example.com",
            "azcalendar-meeting-server",
            ids::SETTINGS_SERVER,
            app.clone(),
            on_server_text,
        )]));
    if !s.server_error.is_empty() {
        server.add_child(Dom::create_span_with_text(s.server_error.as_str()).with_css(ERROR));
    }
    let server = server
        .with_child(line(vec![primary("azcalendar-save", ids::SETTINGS_SAVE, app, on_server_save)]))
        .with_child(waiting_links(s, app, "azcalendar-sync-now", ids::SETTINGS_SYNC));
    let check = |checked: bool, text: &str, id: AzString, cb: CheckBoxOnToggleCallbackType| {
        line(vec![
            CheckBox::create(checked)
                .with_accessibility_name(label(text))
                .with_on_toggle(app.clone(), cb)
                .dom()
                .with_id(id),
            Dom::create_span_with_text(label(text)).with_css("margin-left: 6px;"),
        ])
    };
    let look = Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(Dom::create_span_with_text(label("azcalendar-theme-mode")).with_css(LABEL))
        .with_child(line(vec![
            choice(!now.flora, "kit-theme-flat", ids::SETTINGS_FLAT, app, on_flat),
            choice(now.flora, "kit-theme-flora", ids::SETTINGS_FLORA, app, on_flora),
            choice(!now.dark, "kit-mode-light", ids::SETTINGS_LIGHT, app, on_light),
            choice(now.dark, "kit-mode-dark", ids::SETTINGS_DARK, app, on_dark),
        ]))
        .with_child(check(
            s.show_preview,
            "azcalendar-show-preview",
            ids::SETTINGS_PREVIEW,
            on_preview_checked,
        ));
    // a phone has a drawer and no window to close
    let look = if phone {
        look
    } else {
        look.with_child(check(
            s.sidebar == azul::widgets::SidebarState::Expanded,
            "azcalendar-show-navigation-pane",
            ids::SETTINGS_NAVIGATION,
            on_navigation_checked,
        ))
        .with_child(check(
            s.keep_running,
            "azcalendar-keep-running",
            ids::SETTINGS_KEEP_RUNNING,
            on_keep_running_checked,
        ))
    };
    let look = look
        // The language of the words: the system's, English, Deutsch (appkit's words).
        .with_child(Dom::create_span_with_text(label("kit-general-language")).with_css(LABEL))
        .with_child(line(vec![
            language_button(s, LanguagePref::System, ids::SETTINGS_LANGUAGE_SYSTEM, app),
            language_button(s, LanguagePref::English, ids::SETTINGS_LANGUAGE_ENGLISH, app),
            language_button(s, LanguagePref::German, ids::SETTINGS_LANGUAGE_GERMAN, app),
        ]));
    // the two sections one under the other: the page is a dialog, a sheet on a phone
    Dom::create_div()
        .with_css(PAGE)
        .with_child(heading("azcalendar-meeting-server"))
        .with_child(server)
        .with_child(heading("azcalendar-appearance"))
        .with_child(look)
}

/// A language of Options > Appearance > Language: the chosen one a primary button.
fn language_button(s: &CalState, language: LanguagePref, id: AzString, app: &RefAny) -> Dom {
    let cb: ButtonOnClickCallbackType = match language {
        LanguagePref::System => on_language_system,
        LanguagePref::English => on_language_english,
        LanguagePref::German => on_language_german,
    };
    choice(s.language == language, language.key(), id, app, cb)
}

/// A language chosen: kept in the settings file, the windows' words switch at once.
fn choose_language(data: &mut RefAny, info: &mut CallbackInfo, language: LanguagePref) -> Update {
    with_state(data, |s| {
        s.language = language;
        s.save_setting(&settings::language_line(language));
        println!("AZCAL_LANGUAGE {}", language.name());
        info.set_locale(language.tag());
        Update::RefreshDom
    })
}

extern "C" fn on_language_system(mut data: RefAny, mut info: CallbackInfo) -> Update {
    choose_language(&mut data, &mut info, LanguagePref::System)
}

extern "C" fn on_language_english(mut data: RefAny, mut info: CallbackInfo) -> Update {
    choose_language(&mut data, &mut info, LanguagePref::English)
}

extern "C" fn on_language_german(mut data: RefAny, mut info: CallbackInfo) -> Update {
    choose_language(&mut data, &mut info, LanguagePref::German)
}

/// About: what this is, and its keys.
pub(crate) fn about_page(phone: bool) -> Dom {
    let keys = [
        ("Ctrl / Cmd + N", "azcalendar-keys-new-appointment"),
        ("Ctrl / Cmd + Shift + Q", "azcalendar-keys-new-meeting"),
        ("Ctrl / Cmd + Alt + 1 .. 6", "azcalendar-keys-views"),
        ("Ctrl / Cmd + T", "azcalendar-today"),
        ("Ctrl / Cmd + P", "azcalendar-file-print"),
        ("Alt + Left / Right", "azcalendar-keys-back-forward"),
        ("F6 / Shift + F6", "azcalendar-keys-pane"),
        ("Ctrl / Cmd + S", "azcalendar-keys-save-close"),
    ];
    let mut page = Dom::create_div()
        .with_css(PAGE)
        .with_child(page_title("AzCalendar"))
        .with_child(note(&format!("{} {}", t("kit-about-version"), env!("CARGO_PKG_VERSION"))))
        .with_child(note(
            "azcalendar-calendar-like-outlook-s",
        ));
    // a phone has no keyboard to name shortcuts for
    if !phone {
        page.add_child(heading("azcalendar-keyboard-shortcuts"));
        for (key, what) in keys {
            page.add_child(line(vec![
                Dom::create_span_with_text(keys_said(key))
                    .with_css("width: 14rem; flex-shrink: 0; font-weight: bold;"),
                Dom::create_span_with_text(label(what)),
            ]));
        }
    }
    page
}

/// A key combination as the window's language names its keys (`Ctrl` is `Strg` in German):
/// appkit's key names, other words as they are.
fn keys_said(combo: &str) -> String {
    combo
        .split(' ')
        .map(|part| {
            if part.len() > 1 && part.chars().all(|c| c.is_ascii_alphabetic()) {
                // `kit-key-ctrl`: its words, else the key's own name.
                let what = format!("key-{}", part.to_ascii_lowercase());
                azul_appkit::l10n::app_word("kit", &what, part)
            } else {
                part.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

// ==== Callbacks: ribbon, menu, views ====

/// Runs `f` on the app's state.
fn with_state(data: &mut RefAny, f: impl FnOnce(&mut CalState) -> Update) -> Update {
    match data.downcast_mut::<CalState>() {
        Some(mut s) => f(&mut s),
        None => Update::DoNothing,
    }
}

fn show_view(data: &mut RefAny, view: ViewKind) -> Update {
    with_state(data, |s| {
        s.set_view(view);
        Update::RefreshDom
    })
}

pub(crate) extern "C" fn on_view_day(mut data: RefAny, _info: CallbackInfo) -> Update {
    show_view(&mut data, ViewKind::Day)
}

pub(crate) extern "C" fn on_view_work_week(mut data: RefAny, _info: CallbackInfo) -> Update {
    show_view(&mut data, ViewKind::WorkWeek)
}

pub(crate) extern "C" fn on_view_week(mut data: RefAny, _info: CallbackInfo) -> Update {
    show_view(&mut data, ViewKind::Week)
}

pub(crate) extern "C" fn on_view_month(mut data: RefAny, _info: CallbackInfo) -> Update {
    show_view(&mut data, ViewKind::Month)
}

pub(crate) extern "C" fn on_view_schedule(mut data: RefAny, _info: CallbackInfo) -> Update {
    show_view(&mut data, ViewKind::Schedule)
}

pub(crate) extern "C" fn on_view_agenda(mut data: RefAny, _info: CallbackInfo) -> Update {
    show_view(&mut data, ViewKind::Agenda)
}

/// Go To Today: the view moves to today.
pub(crate) extern "C" fn on_today(mut data: RefAny, _info: CallbackInfo) -> Update {
    with_state(&mut data, |s| {
        s.today = chrono::Local::now().date_naive();
        let today = s.today;
        s.backstage = None;
        s.set_anchor(today);
        Update::RefreshDom
    })
}

/// Next 7 Days: the list, from today.
pub(crate) extern "C" fn on_next_seven_days(mut data: RefAny, _info: CallbackInfo) -> Update {
    with_state(&mut data, |s| {
        let today = s.today;
        s.set_view(ViewKind::Agenda);
        s.set_anchor(today);
        Update::RefreshDom
    })
}

/// Shows the backstage on `page`. Print opens on what the window shows (Outlook's way): the
/// view's print style, a page of it around the view's day.
pub(crate) fn open_backstage(s: &mut CalState, page: BackstagePage) {
    store_typed_name(s);
    if page == BackstagePage::Print && s.backstage != Some(BackstagePage::Print) {
        s.print = print::Settings::for_view(s.view, s.anchor, s.week_first);
        s.print_note = crate::print_ui::PrintNote::Quiet;
    }
    s.backstage = Some(page);
}

fn show_page(data: &mut RefAny, page: BackstagePage) -> Update {
    with_state(data, |s| {
        open_backstage(s, page);
        Update::RefreshDom
    })
}

/// Open Calendar / Open & Export: the backstage page that imports and exports .ics files.
pub(crate) extern "C" fn on_open_page(mut data: RefAny, _info: CallbackInfo) -> Update {
    show_page(&mut data, BackstagePage::Open)
}

pub(crate) extern "C" fn on_calendars_page(mut data: RefAny, _info: CallbackInfo) -> Update {
    show_page(&mut data, BackstagePage::Calendars)
}

pub(crate) extern "C" fn on_options_page(mut data: RefAny, _info: CallbackInfo) -> Update {
    show_page(&mut data, BackstagePage::Options)
}

/// FILE > Print (the menu's Print..., Ctrl / Cmd + P).
pub(crate) extern "C" fn on_print_page(mut data: RefAny, _info: CallbackInfo) -> Update {
    show_page(&mut data, BackstagePage::Print)
}

extern "C" fn on_ribbon_tab(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    with_state(&mut data, |s| {
        s.ribbon_tab = index;
        Update::RefreshDom
    })
}

/// Shows the sidebar expanded or folds it to the rail. A desktop keeps it so for the next start;
/// a phone's drawer is for now.
pub(crate) fn set_navigation(s: &mut CalState, shown: bool) {
    s.sidebar = if shown {
        azul::widgets::SidebarState::Expanded
    } else {
        azul::widgets::SidebarState::Rail
    };
    if ui_frame::phone_now(s) {
        return;
    }
    s.nav_folded = !shown;
    s.save_setting(&settings::line(
        settings::NAVIGATION_FOLDED_KEY,
        if s.nav_folded { "1" } else { "0" },
    ));
}

/// Shows or hides the Preview, and keeps it so for the next start.
pub(crate) fn set_preview(s: &mut CalState, shown: bool) {
    s.show_preview = shown;
    s.save_setting(&settings::line(
        settings::PREVIEW_KEY,
        if shown { "1" } else { "0" },
    ));
}

extern "C" fn on_toggle_navigation(mut data: RefAny, _info: CallbackInfo) -> Update {
    with_state(&mut data, |s| {
        let shown = s.sidebar != azul::widgets::SidebarState::Expanded;
        set_navigation(s, shown);
        Update::RefreshDom
    })
}

extern "C" fn on_toggle_preview(mut data: RefAny, _info: CallbackInfo) -> Update {
    with_state(&mut data, |s| {
        let shown = !s.show_preview;
        set_preview(s, shown);
        Update::RefreshDom
    })
}

/// Options > Keep running.
extern "C" fn on_keep_running_checked(
    mut data: RefAny,
    _info: CallbackInfo,
    state: CheckBoxState,
) -> Update {
    with_state(&mut data, |s| {
        crate::ringing::set_keep_running(s, state.checked);
        Update::RefreshDom
    })
}

extern "C" fn on_navigation_checked(
    mut data: RefAny,
    _info: CallbackInfo,
    state: CheckBoxState,
) -> Update {
    with_state(&mut data, |s| {
        set_navigation(s, state.checked);
        Update::RefreshDom
    })
}

extern "C" fn on_preview_checked(
    mut data: RefAny,
    _info: CallbackInfo,
    state: CheckBoxState,
) -> Update {
    with_state(&mut data, |s| {
        set_preview(s, state.checked);
        Update::RefreshDom
    })
}

// ==== What the sidebar, the Preview and the sheets run ====

/// The calendar at `index` of the sidebar shown or hidden (its box), kept for the next start.
/// `false` for an index no calendar has.
pub(crate) fn toggle_calendar(s: &mut CalState, index: usize) -> bool {
    let Some(id) = s.calendars.get(index).map(|c| c.id.clone()) else {
        return false;
    };
    crate::nav::toggle_hidden(&mut s.hidden, &id);
    // A calendar that is hidden reminds of nothing.
    s.ringer.dirty = true;
    let value = calendars::hidden_value(&s.hidden);
    s.save_setting(&settings::line(settings::HIDDEN_CALENDARS_KEY, &value));
    true
}

/// The indices (into the app's tasks) of the open tasks the sidebar lists, in the store's order.
#[must_use]
pub(crate) fn open_tasks(s: &CalState) -> Vec<usize> {
    s.tasks
        .iter()
        .enumerate()
        .filter(|(_, task)| !task.is_done())
        .map(|(i, _)| i)
        .take(crate::nav::MAX_TASK_ROWS)
        .collect()
}

/// The open task at `index` of the sidebar's list ticked off. A repeating task leaves its next
/// occurrence, as in AzTasks. `false` for an index no task has.
pub(crate) fn toggle_open_task(s: &mut CalState, index: usize) -> bool {
    let Some(&at) = open_tasks(s).get(index) else {
        return false;
    };
    let Some(task) = s.tasks.get_mut(at) else {
        return false;
    };
    let next = tasks::toggle_done(task, chrono::Local::now().naive_local());
    let task = task.clone();
    // The next occurrence may be there already: ticked off on another device too.
    let next = next.filter(|next| !s.tasks.iter().any(|t| t.id == next.id));
    for changed in std::iter::once(task).chain(next.clone()) {
        s.store_task(&changed);
    }
    s.tasks.extend(next);
    tasks::sort(&mut s.tasks);
    true
}

/// Deletes the event `id` with all of its repeats: its file goes on the file thread
/// (`AZCAL_DELETED` once it is gone), the notice says so and offers Undo.
pub(crate) fn delete_event(s: &mut CalState, id: &str) {
    let Some(previous) = s.events.iter().find(|e| e.id == id).cloned() else {
        return;
    };
    s.remove_event_file(id);
    s.announce_on_landing(&event::object_key(id), format!("AZCAL_DELETED {id}"));
    s.events.retain(|e| e.id != id);
    s.selected = None;
    s.notice = crate::ui_sheet::deleted_text(&previous.title);
    s.undo_says = s.notice.clone();
    s.undo = Some(crate::Undo::Deleted(previous));
}

/// The repeating event `id` skips the day `day`: the notice says so and offers Undo.
pub(crate) fn skip_occurrence(s: &mut CalState, id: &str, day: NaiveDate) {
    let Some(previous) = s.events.iter().find(|e| e.id == id).cloned() else {
        return;
    };
    let mut changed = previous.clone();
    changed.except.push(day);
    let stored = changed
        .check()
        .map_err(|e| crate::editor::error_text(&e))
        .and_then(|event| s.store_event(event));
    match stored {
        Ok(_) => {
            s.selected = None;
            s.notice = crate::l10n::say(
                "azcalendar-occurrence-removed",
                &[(
                    "day",
                    Arg::from(crate::day_text(azul_appkit::l10n::DateStyle::WeekdayDayMonth, day)),
                )],
            );
            s.undo_says = s.notice.clone();
            s.undo = Some(crate::Undo::Skipped(previous, day));
        }
        Err(message) => s.notice = azul_appkit::l10n::Text::plain(message),
    }
}

/// Undo: the last deleted event (or the series before its occurrence was skipped) comes back.
pub(crate) extern "C" fn on_undo(mut data: RefAny, _info: CallbackInfo) -> Update {
    with_state(&mut data, |s| {
        undo(s);
        Update::RefreshDom
    })
}

/// Takes the last deletion back. One that cannot be taken back says why, and stays offered.
pub(crate) fn undo(s: &mut CalState) {
    let Some(undo) = s.undo.clone() else { return };
    let now = |previous: &event::Event| s.events.iter().find(|e| e.id == previous.id).cloned();
    // An event that is there is as another device or the user made it since: only the skipped day
    // comes back.
    let back = match undo {
        crate::Undo::Deleted(previous) => now(&previous).unwrap_or(previous),
        crate::Undo::Skipped(previous, day) => {
            let mut back = now(&previous).unwrap_or(previous);
            back.except.retain(|d| *d != day);
            back
        }
    };
    let title = back.title.clone();
    match s.store_event(back) {
        Ok(_) => {
            s.undo = None;
            s.notice = crate::l10n::say("azcalendar-restored-event", &[("title", Arg::from(title))]);
        }
        Err(why) => {
            s.notice = azul_appkit::l10n::Text::plain(why);
            s.undo_says = s.notice.clone();
        }
    }
}

extern "C" fn on_flat(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.set_theme("flat");
    Update::DoNothing
}

extern "C" fn on_flora(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.set_theme("flora");
    Update::DoNothing
}

extern "C" fn on_light(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.set_mode(OptionDarkLightMode::Some(DarkLightMode::Light));
    Update::DoNothing
}

extern "C" fn on_dark(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.set_mode(OptionDarkLightMode::Some(DarkLightMode::Dark));
    Update::DoNothing
}



// ==== Callbacks: Open & Export ====

fn set_text(
    data: &mut RefAny,
    state: &TextInputState,
    field: fn(&mut CalState) -> &mut String,
) -> OnTextInputReturn {
    let text = state.get_text().as_str().to_string();
    with_state(data, |s| {
        *field(s) = text;
        Update::DoNothing
    });
    crate::typed()
}

extern "C" fn on_import_path(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    set_text(&mut data, &state, |s| &mut s.import_path)
}

extern "C" fn on_export_path(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    set_text(&mut data, &state, |s| &mut s.export_path)
}

extern "C" fn on_new_calendar_name(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    set_text(&mut data, &state, |s| &mut s.calendar_name)
}

extern "C" fn on_server_text(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    set_text(&mut data, &state, |s| &mut s.server_text)
}

extern "C" fn on_import_calendar(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    with_state(&mut data, |s| {
        s.import_calendar = index;
        Update::DoNothing
    })
}

extern "C" fn on_export_calendar(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    with_state(&mut data, |s| {
        s.export_calendar = index;
        Update::DoNothing
    })
}

/// The import window: the export of another service.
extern "C" fn on_import_other(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    with_state(&mut data, |s| {
        crate::import_other::open(&mut info, &app, s);
        Update::DoNothing
    })
}

/// Browse: the system's open dialog; the file picked goes into the path field.
extern "C" fn on_import_browse(data: RefAny, _info: CallbackInfo) -> Update {
    let _request = FileDialog::open_file(
        label("azcalendar-import-dialog"),
        OptionString::None,
        OptionFileTypeList::None,
        data,
        on_import_picked as ResumeCallbackType,
    );
    Update::DoNothing
}

extern "C" fn on_import_picked(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let Some(path) = FileOpenResult::downcast(result)
        .into_option()
        .and_then(|picked| picked.path.into_option())
    else {
        return Update::DoNothing;
    };
    with_state(&mut data, |s| {
        s.import_path = path.inner.as_str().to_string();
        Update::RefreshDom
    })
}

/// Says what an import or export did (or why it did not).
pub(crate) fn report(s: &mut CalState, failed: bool, message: String) {
    if failed {
        eprintln!("[azcalendar] {message}");
    }
    s.io_failed = failed;
    s.io_message = message;
}

/// Import: reads the file, and writes each of its events as an event file of the calendar
/// chosen (or of a new calendar named after the file). An event whose iCalendar UID is one the
/// calendar has already is updated, not added. The view moves to the first one.
extern "C" fn on_import_run(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    with_state(&mut data, |s| {
        let typed = s.import_path.trim().to_string();
        if typed.is_empty() {
            report(
                s,
                true,
                t("azcalendar-import-give-file"),
            );
            return Update::RefreshDom;
        }
        // The file is read on a file thread; `import` goes on once it is here.
        report(s, false, t_args("azcalendar-reading", &[("file", Arg::from(typed.as_str()))]));
        crate::share::open_file(s, &mut info, &app, PathBuf::from(typed));
        Update::RefreshDom
    })
}

/// Imports the .ics `text` read from `path` (`writes::read_import` hands it over).
pub(crate) fn import(s: &mut CalState, path: &std::path::Path, text: &str) {
    let typed = path.display().to_string();
    let parsed = match ics::parse(text, &chrono::Local) {
        Ok(parsed) => parsed,
        // The one refusal: the text is no iCalendar file.
        Err(e) => {
            eprintln!("[azcalendar] {typed}: {e}");
            let said = t("azcalendar-import-not-icalendar");
            report(s, true, format!("{typed}: {said}"));
            return;
        }
    };
    let calendar = if s.import_calendar < s.calendars.len() {
        s.calendars[s.import_calendar].id.clone()
    } else {
        let name = parsed
            .name
            .clone()
            .or_else(|| {
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| t("azcalendar-imported-name"));
        let made = Calendar {
            id: calendars::new_calendar_id(),
            name,
            colour: calendars::next_colour(&s.calendars),
        };
        s.store_calendar(&made);
        let id = made.id.clone();
        s.calendars.push(made);
        id
    };
    let (mut added, mut updated) = (0usize, 0usize);
    let mut problems: Vec<String> = parsed.notes.iter().map(import_note).collect();
    // an import keeps up to a limit of events: the rest is said first, before the file's own notes
    let (keep, left_out) = crate::share::events_kept(parsed.events.len());
    if left_out > 0 {
        eprintln!("[azcalendar] {typed}: {} events, the first {keep} are imported", parsed.events.len());
        problems.insert(0, t_args("azcalendar-import-capped", &[("left", Arg::from(left_out))]));
    }
    let mut first: Option<NaiveDate> = None;
    for imported in parsed.events.iter().take(keep) {
        let existing = if imported.uid.is_empty() {
            None
        } else {
            s.events
                .iter()
                .find(|e| e.ical_uid() == imported.uid)
                .map(|e| (e.id.clone(), e.calendar.clone()))
        };
        // An import moves nothing out of a server's calendar, or into one: what is there already is updated where it is.
        let into = match &existing {
            Some((_, own)) if s.from_server.has_calendar(own) || s.from_server.has_calendar(&calendar) => own.clone(),
            _ => calendar.clone(),
        };
        let id = existing.as_ref().map_or_else(event::new_event_id, |(id, _)| id.clone());
        let made = match imported.to_event(&id, &into) {
            Ok(made) => made,
            Err(e) => {
                problems.push(t_args(
                    "azcalendar-import-left-out",
                    &[
                        ("title", Arg::from(imported.title.as_str())),
                        ("why", Arg::from(e.to_string())),
                    ],
                ));
                continue;
            }
        };
        let date = made.date;
        match s.store_event(made) {
            Ok(_) if existing.is_some() => updated += 1,
            Ok(_) => added += 1,
            Err(message) => {
                problems.push(message);
                continue;
            }
        }
        first = Some(first.map_or(date, |f: NaiveDate| f.min(date)));
    }
    println!("AZCAL_IMPORTED {} {}", added + updated, path.display());
    let file = path
        .file_name()
        .map_or(typed.clone(), |n| n.to_string_lossy().into_owned());
    let mut message = t_args(
        "azcalendar-imported",
        &[
            ("added", Arg::from(added)),
            ("updated", Arg::from(updated)),
            ("file", Arg::from(file.as_str())),
        ],
    );
    for problem in problems.iter().take(5) {
        message.push(' ');
        message.push_str(problem);
    }
    let failed = added + updated == 0;
    report(s, failed, message);
    if let Some(day) = first {
        s.notice = azul_appkit::l10n::Text::plain(s.io_message.clone());
        s.backstage = None;
        s.set_anchor(day);
    }
}

/// What an import could not keep as it was (`ics::ImportNote`), in the window's language.
pub(crate) fn import_note(note: &ics::ImportNote) -> String {
    use ics::ImportNote;
    // The messages quote the title or zone as the language quotes.
    let name = |title: &str| Arg::from(title);
    match note {
        ImportNote::ZoneWithoutRules(zone) => t_args(
            "azcalendar-import-zone-without-rules",
            &[("zone", name(zone))],
        ),
        ImportNote::NoStart(title) => {
            t_args("azcalendar-import-no-start", &[("title", name(title))])
        }
        ImportNote::PastMidnight(title) => {
            t_args("azcalendar-import-past-midnight", &[("title", name(title))])
        }
        ImportNote::FirstDateOnly { title, why } => t_args(
            "azcalendar-import-first-date-only",
            &[("title", name(title)), ("why", Arg::from(why.as_str()))],
        ),
        ImportNote::Cancelled(title) => {
            t_args("azcalendar-import-cancelled", &[("title", name(title))])
        }
        ImportNote::NotEvents(count) => t_args(
            "azcalendar-import-not-events",
            &[("count", Arg::from(*count))],
        ),
    }
}

/// The name of the calendar Export writes (all of them: "AzCalendar").
fn export_name(s: &CalState) -> String {
    s.calendars
        .get(s.export_calendar)
        .map_or_else(|| String::from("AzCalendar"), crate::calendar_name)
}

/// Export: the chosen calendar's events (or all) as an .ics file, at the path given (else in
/// the Documents folder, named after the calendar).
extern "C" fn on_export_run(mut data: RefAny, _info: CallbackInfo) -> Update {
    with_state(&mut data, |s| {
        export(s);
        Update::RefreshDom
    })
}

/// The export goes INTO the data tree (user ruling 2026-10-02: every durable write, exports
/// included, through the drive, so the later sync sees it): `exports/<file name>`, written by
/// the file thread; `AZCAL_EXPORTED <count> <path>` once it landed.
fn export(s: &mut CalState) {
    let name = export_name(s);
    let file = match s.export_path.trim() {
        "" => ics::file_name_for(&name),
        typed => typed.to_string(),
    };
    let key = crate::store::export_key(&file);
    let path = s.data_dir.join(&key);
    let chosen = s.calendars.get(s.export_calendar).map(|c| c.id.clone());
    let events: Vec<&event::Event> = s
        .events
        .iter()
        .filter(|e| {
            chosen
                .as_ref()
                .is_none_or(|id| s.calendar_id_of(e) == *id)
        })
        .collect();
    let text = ics::write(&events, &name, chrono::Utc::now().naive_utc());
    let count = events.len();
    s.data_writes.put(key.clone(), text.into_bytes());
    s.announce_on_landing(&key, format!("AZCAL_EXPORTED {count} {}", path.display()));
    s.share_on_landing(&key, name.clone());
    report(
        s,
        false,
        t_args(
            "azcalendar-exported",
            &[("count", Arg::from(count)), ("path", Arg::from(path.display().to_string()))],
        ),
    );
}

// ==== Callbacks: Calendars ====

/// Enter in a calendar's name renames it.
extern "C" fn on_calendar_rename(
    mut data: RefAny,
    info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let key = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option();
    if !matches!(
        key,
        Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter)
    ) {
        return crate::typed();
    }
    OnTextInputReturn {
        update: name_done(&mut data, &state),
        valid: TextInputValid::Yes,
    }
}

/// A letter in the field of a calendar's name: the name is kept, so that it is stored also when the page is shut from under the field.
extern "C" fn on_calendar_name_typed(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let _ = with_calendar(&mut data, |s, id| {
        s.calendar_typed = Some((id, state.get_text().as_str().to_string()));
        Update::DoNothing
    });
    crate::typed()
}

/// The field of a calendar's name is left: what stands in it is the name.
extern "C" fn on_calendar_name_left(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> Update {
    name_done(&mut data, &state)
}

/// Runs `f` on the app's state and the id of the calendar a row of the page is for.
fn with_calendar(data: &mut RefAny, f: impl FnOnce(&mut CalState, String) -> Update) -> Update {
    let Some((mut app, id)) = data
        .downcast_ref::<CalendarRef>()
        .map(|r| (r.app.clone(), r.id.clone()))
    else {
        return Update::DoNothing;
    };
    with_state(&mut app, |s| f(s, id))
}

/// The name in a calendar's field is the calendar's.
fn name_done(data: &mut RefAny, state: &TextInputState) -> Update {
    let text = state.get_text().as_str().to_string();
    with_calendar(data, |s, id| {
        s.calendar_typed = None;
        if rename_calendar(s, &id, &text) { Update::RefreshDom } else { Update::DoNothing }
    })
}

/// The page is shut: a name that was typed and not stored yet is stored. An empty one is left as it was, there is nobody to tell.
pub(crate) fn store_typed_name(s: &mut CalState) {
    if let Some((id, name)) = s.calendar_typed.take() {
        if !name.trim().is_empty() {
            let _ = rename_calendar(s, &id, &name);
        }
    }
    s.calendar_error.clear();
}

/// The calendar `id` is called `name`. An empty name is refused, the same one writes nothing. Whether the page shows something new.
pub(crate) fn rename_calendar(s: &mut CalState, id: &str, name: &str) -> bool {
    let name = name.trim();
    let Some(at) = s.calendars.iter().position(|c| c.id == id) else {
        return false;
    };
    if name.is_empty() {
        s.calendar_error = t("azcalendar-calendar-needs-name");
        return true;
    }
    let had_error = !s.calendar_error.is_empty();
    s.calendar_error.clear();
    if crate::calendar_name(&s.calendars[at]) == name {
        return had_error;
    }
    s.calendars[at].name = name.to_string();
    let c = s.calendars[at].clone();
    s.store_calendar(&c);
    true
}

/// The calendar of an event that was just saved is shown, or the event would be nowhere on the screen.
pub(crate) fn show_calendar_of(s: &mut CalState, event: &event::Event) {
    let id = s.calendar_id_of(event);
    if s.hidden.contains(&id) {
        if let Some(index) = s.calendars.iter().position(|c| c.id == id) {
            let _ = toggle_calendar(s, index);
        }
    }
}

extern "C" fn on_calendar_colour(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    let Some((mut app, id)) = data
        .downcast_ref::<CalendarRef>()
        .map(|r| (r.app.clone(), r.id.clone()))
    else {
        return Update::DoNothing;
    };
    let Some(colour) = Colour::ALL.get(index).copied() else {
        return Update::DoNothing;
    };
    with_state(&mut app, |s| {
        let Some(c) = s.calendars.iter_mut().find(|c| c.id == id) else {
            return Update::DoNothing;
        };
        c.colour = colour;
        let c = c.clone();
        s.store_calendar(&c);
        s.calendar_error.clear();
        Update::RefreshDom
    })
}

/// Remove: the calendar's events move into the default calendar, then its file goes.
extern "C" fn on_calendar_remove(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, id)) = data
        .downcast_ref::<CalendarRef>()
        .map(|r| (r.app.clone(), r.id.clone()))
    else {
        return Update::DoNothing;
    };
    with_state(&mut app, |s| {
        if id.is_empty() {
            return Update::DoNothing;
        }
        let moving: Vec<event::Event> = s
            .events
            .iter()
            .filter(|e| e.calendar == id)
            .cloned()
            .collect();
        for mut e in moving {
            e.calendar = String::new();
            if let Err(message) = s.store_event(e) {
                s.calendar_error = message;
                return Update::RefreshDom;
            }
        }
        s.remove_calendar_file(&id);
        s.calendars.retain(|c| c.id != id);
        s.hidden.remove(&id);
        s.ringer.dirty = true;
        s.import_calendar = 0;
        s.export_calendar = 0;
        s.calendar_error.clear();
        Update::RefreshDom
    })
}

/// Add: a new calendar with the name typed, in the next colour.
extern "C" fn on_calendar_add(mut data: RefAny, _info: CallbackInfo) -> Update {
    with_state(&mut data, |s| {
        let name = s.calendar_name.trim().to_string();
        if name.is_empty() {
            s.calendar_error = t("azcalendar-calendar-give-name");
            return Update::RefreshDom;
        }
        if s.calendars
            .iter()
            .any(|c| crate::calendar_name(c).eq_ignore_ascii_case(&name))
        {
            s.calendar_error = t_args(
                "azcalendar-calendar-exists",
                &[("name", Arg::from(name.as_str()))],
            );
            return Update::RefreshDom;
        }
        let made = Calendar {
            id: calendars::new_calendar_id(),
            name,
            colour: calendars::next_colour(&s.calendars),
        };
        s.store_calendar(&made);
        s.calendars.push(made);
        s.calendar_name.clear();
        s.calendar_error.clear();
        Update::RefreshDom
    })
}

// ==== Callbacks: Options ====

/// Saves the meeting server. Links still waiting are registered with the new one (nobody could
/// have joined them anywhere yet); registered ones stay with the server that has their room.
extern "C" fn on_server_save(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    with_state(&mut data, |s| {
        let typed = s.server_text.trim();
        if (typed.is_empty() && !s.server.is_empty()) || typed.eq_ignore_ascii_case(meet_rooms::SERVER_OFF) {
            // none from now on; the links that wait stay as they are
            s.save_setting(&settings::meeting_server_line(meet_rooms::SERVER_OFF));
            eprintln!("[azcalendar] meeting server: none");
            s.server.clear();
            s.server_text.clear();
            s.server_error.clear();
            return Update::RefreshDom;
        }
        let Some(server) = meet_rooms::normalize_server(&s.server_text) else {
            s.server_error = t("azcalendar-server-give-address");
            return Update::RefreshDom;
        };
        s.save_setting(&settings::meeting_server_line(&server));
        eprintln!("[azcalendar] meeting server: {server}");
        crate::move_links(s, &server);
        s.server = server.clone();
        s.server_text = server;
        s.server_error.clear();
        s.sync_refused.clear();
        crate::sync_links(s, &mut info, &app);
        Update::RefreshDom
    })
}

#[cfg(test)]
#[path = "chrome_test.rs"]
mod chrome_test;
