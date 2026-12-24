//! FILE: the pages inside the frame (`azul_appkit::pages_view`), with FILE the selected pill: Settings (on `ShellSettingsLayout`:
//! General, Reminders, Appearance, Data), Keyboard shortcuts, About. A desktop shows the list of the pages and the one chosen beside
//! it; a phone shows every page in one scroll, the settings' categories one under the other. Element ids for scripts: `#backstage`
//! (the body), `#backstage-settings`, `#backstage-shortcuts`, `#backstage-about` (one page each), `#settings-default-list`,
//! `#settings-week-start`, `#settings-reminder-time`, `#settings-sounds`, `#settings-notifications`; the kit's
//! General brings its own (`#appkit-theme`, `#appkit-mode`).

use std::path::PathBuf;

use azul::{
    callbacks::{
        ButtonOnClickCallbackType,
        DropDownOnChoiceChangeCallbackType, SegmentedOnChangeCallbackType,
        ShellSettingsLayoutOnCategoryCallbackType, ShellSettingsLayoutOnSearchCallbackType,
        SwitchOnToggleCallbackType, TextInputOnTextInputCallbackType,
        TimePickerOnChangeCallbackType,
    },
    dialog::{FileDialog, FileOpenResult},
    option::{OptionFileTypeList, OptionString},
    prelude::*,
    shells::{ShellSettingsLayout, ShellSettingsSection},
    str::String as AzString,
    vec::StringVec,
    widgets::{
        DropDown, OnTextInputReturn, Segmented, SegmentedState, Switch, SwitchState, TextInputState,
        TextInputValid, TimePicker, TimePickerState,
    },
};
use chrono::{NaiveTime, Timelike, Weekday};

use azul_appkit::l10n::{label, t, t_args, t_label, Arg};
use azul_appkit::pages_view::{found_pages, pages_view, Page as PageRow, SETTINGS_TERMS};
use azul_appkit::{look, ui as kit};

use crate::{
    chrome::COMMANDS,
    ids,
    state::{Page, Tasks},
    views,
};

/// The settings' categories (keys of the resources).
pub const CATEGORIES: [&str; 3] = [
    "aztasks-settings-general",
    "aztasks-settings-reminders",
    "aztasks-settings-data",
];
/// The week-start choices (the kit's weekday words).
const WEEK_STARTS: [(Weekday, &str); 3] = [
    (Weekday::Mon, "kit-weekday-monday"),
    (Weekday::Sun, "kit-weekday-sunday"),
    (Weekday::Sat, "kit-weekday-saturday"),
];

/// A page's own column: the frame's page body gives it its padding and its scroll.
const PAGE: &str = "display: flex; flex-direction: column; gap: 10px; flex-grow: 1; min-height: 0px; min-width: 0px;";
/// The box that holds a page: it fills the room the page list leaves.
const PAGE_BOX: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;";
/// The titles of the sections of the settings (keys of the resources): with the categories they are the names a search of the pages
/// finds the Settings page by.
static SECTION_TITLES: [&str; 10] = [
    "aztasks-settings-default-list",
    "aztasks-settings-week-starts",
    "aztasks-settings-completed",
    "aztasks-settings-reminder-time",
    "aztasks-settings-sounds",
    "aztasks-settings-notifications",
    "aztasks-settings-data-folder",
    "aztasks-settings-contents-title",
    "aztasks-settings-import-export",
    "aztasks-settings-sample",
];
const TEXT: &str = "font-size: 0.8125rem;";
const SOFT: &str = "font-size: 0.75rem; color: system:secondary-text;";

/// Keys of the resources (or words as they are), said.
fn strings(items: &[&str]) -> StringVec {
    azul_appkit::l10n::labels(items)
}

/// A paragraph: a key of the resources, or words as they are.
fn line(text: impl Into<String>, css: &str) -> Dom {
    Dom::create_p_with_text(t_label(&text.into())).with_css(css)
}

/// A part of the settings, in the look of the kit's settings page, so that the kit's General and the others are one page to the eye. A
/// desktop shows the parts of a category in `ShellSettingsLayout`, a phone all of them one under the other.
struct Part {
    /// What a search finds it by.
    words: String,
    content: Dom,
}

/// A part of its own: its title (a key of the resources) over what it holds.
fn section(title: &'static str, content: Dom) -> Part {
    Part { words: t(title), content: look::section(title, content) }
}

/// What the settings of every Azlin app begin with: the kit's General, which brings its headings.
fn kit_general(s: &Tasks) -> Vec<Part> {
    let words = SETTINGS_TERMS.iter().map(|key| t(key)).collect::<Vec<String>>().join(" ");
    kit::general(&s.kit).into_iter().map(|content| Part { words: words.clone(), content }).collect()
}

/// Whether the FILE pages are the body of the frame (a page is open): FILE is then the selected pill and the band's line searches
/// the pages.
#[must_use]
pub fn shown(s: &Tasks) -> bool {
    s.page.is_some()
}

/// The FILE pages as the body of the frame, `page` the one chosen. A desktop shows the list of the
/// pages and the page beside it; a phone every page under its name in one scroll (the settings' categories one under the other). While
/// the band's line holds a word the list shows the pages the word finds, by their names and by the names of their settings.
pub fn backstage(s: &Tasks, app: &RefAny, page: Page) -> Dom {
    // a phone has no keyboard to name keys for
    let shown: Vec<Page> = Page::ALL.into_iter().filter(|p| !(s.phone && *p == Page::Shortcuts)).collect();
    let rows: Vec<PageRow> = shown
        .iter()
        .map(|&p| {
            let content = match p {
                Page::Settings if s.phone => settings_stacked(s, app),
                Page::Settings => settings(s, app),
                Page::Shortcuts => shortcuts(),
                Page::About => about(s),
            };
            let content = Dom::create_div().with_id(ids::backstage_page(p.word())).with_css(PAGE_BOX).with_child(content);
            let row = PageRow::create(
                p.label(),
                p.icon(),
                content,
                RefAny::new(PageRef { app: app.clone(), page: p }),
                on_page_row as ButtonOnClickCallbackType,
            );
            if p == Page::Settings {
                let terms: Vec<&str> = CATEGORIES.iter().chain(SECTION_TITLES.iter()).chain(SETTINGS_TERMS.iter()).copied().collect();
                row.with_terms(&terms)
            } else {
                row
            }
        })
        .collect();
    let at = shown.iter().position(|p| *p == page).unwrap_or(0);
    let (rows, at) = found_pages(rows, at, azul_appkit::pages_view::needle_of(&s.bar, s.phone));
    Dom::create_div().with_id(ids::BACKSTAGE).with_css(PAGE_BOX).with_child(pages_view(rows, at, s.phone))
}

/// The settings on a phone: every category's sections, each under its title, in one column (the
/// categories' list of the desktop has no room beside them).
fn settings_stacked(s: &Tasks, app: &RefAny) -> Dom {
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 10px;");
    for parts in [kit_general(s), general(s, app), reminder_settings(s, app), data(s, app)] {
        for part in parts {
            column.add_child(part.content);
        }
    }
    column
}

// ==== Settings ====

fn settings(s: &Tasks, app: &RefAny) -> Dom {
    let searching = !s.settings_search.trim().is_empty();
    let mut layout = ShellSettingsLayout::create(strings(&CATEGORIES))
        .with_active_category(s.settings_category)
        .with_search(s.settings_search.as_str())
        .with_search_placeholder(label("aztasks-settings-find"))
        .with_on_category(app.clone(), on_category as ShellSettingsLayoutOnCategoryCallbackType)
        .with_on_search(app.clone(), on_search as ShellSettingsLayoutOnSearchCallbackType);
    for (category, sections) in [
        (0, kit_general(s)),
        (0, general(s, app)),
        (1, reminder_settings(s, app)),
        (2, data(s, app)),
    ] {
        if searching || category == s.settings_category {
            for part in sections {
                layout = layout.with_section(ShellSettingsSection::create(AzString::from(""), part.content).with_keywords(AzString::from(part.words)));
            }
        }
    }
    layout.dom()
}

fn general(s: &Tasks, app: &RefAny) -> Vec<Part> {
    let order = views::lists_in_nav_order(&s.lists);
    let names: Vec<AzString> = order.iter().map(|&i| AzString::from(s.lists[i].name.as_str())).collect();
    let current = s.default_list();
    let selected = order
        .iter()
        .position(|&i| Some(&s.lists[i].id) == current.as_ref())
        .unwrap_or(0);
    let week = WEEK_STARTS
        .iter()
        .position(|(d, _)| *d == s.settings.week_start)
        .unwrap_or(0);
    vec![
        section(
            "aztasks-settings-default-list",
            DropDown::create(StringVec::from(names))
                .with_selected(selected)
                .with_accessibility_name(label("aztasks-settings-default-list"))
                .with_on_choice_change(app.clone(), on_default_list as DropDownOnChoiceChangeCallbackType)
                .dom()
                .with_id(ids::SETTINGS_DEFAULT_LIST),
        ),
        section(
            "aztasks-settings-week-starts",
            Segmented::create(strings(&WEEK_STARTS.map(|(_, n)| n)))
                .with_selected_index(week)
                .with_on_change(app.clone(), on_week_start as SegmentedOnChangeCallbackType)
                .dom()
                .with_id(ids::SETTINGS_WEEK_START),
        ),
        section(
            "aztasks-settings-completed",
            Switch::create(s.settings.show_completed)
                .with_accessibility_name(label("aztasks-settings-completed-name"))
                .with_on_toggle(app.clone(), on_show_completed as SwitchOnToggleCallbackType)
                .dom()
                .with_id(ids::SETTINGS_SHOW_COMPLETED),
        ),
    ]
}

fn reminder_settings(s: &Tasks, app: &RefAny) -> Vec<Part> {
    let time = s.settings.reminder_time;
    let (available, why) = &s.os_notifications;
    // `why`: the system's own words.
    let os_line = if *available {
        t_args("aztasks-settings-os-shows", &[("why", Arg::from(why.as_str()))])
    } else {
        t_args("aztasks-settings-os-none", &[("why", Arg::from(why.as_str()))])
    };
    vec![
        section(
            "aztasks-settings-reminder-time",
            TimePicker::create(time.hour(), time.minute())
                .with_24h(true)
                .with_accessibility_name(label("aztasks-settings-reminder-time"))
                .with_on_change(app.clone(), on_reminder_time as TimePickerOnChangeCallbackType)
                .dom()
                .with_id(ids::SETTINGS_REMINDER_TIME),
        ),
        section(
            "aztasks-settings-sounds",
            Switch::create(s.settings.sounds)
                .with_accessibility_name(label("aztasks-settings-sounds-name"))
                .with_on_toggle(app.clone(), on_sounds as SwitchOnToggleCallbackType)
                .dom()
                .with_id(ids::SETTINGS_SOUNDS),
        ),
        section(
            "aztasks-settings-notifications",
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; gap: 4px;")
                .with_child(Switch::create(s.settings.notifications)
                    .with_accessibility_name(label("aztasks-settings-notifications-name"))
                    .with_on_toggle(app.clone(), on_notifications as SwitchOnToggleCallbackType)
                    .dom()
                    .with_id(ids::SETTINGS_NOTIFICATIONS))
                .with_child(line(os_line, SOFT)),
        ),
    ]
}

fn data(s: &Tasks, app: &RefAny) -> Vec<Part> {
    let mut contents = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 4px;")
        .with_child(line(
            t_args(
                "aztasks-settings-contents",
                &[
                    ("lists", Arg::from(s.lists.len())),
                    ("tasks", Arg::from(s.tasks.len())),
                    ("open", Arg::from(s.tasks.iter().filter(|t| !t.is_done()).count())),
                    ("skipped", Arg::from(s.skipped.len())),
                ],
            ),
            TEXT,
        ));
    for skipped in &s.skipped {
        contents.add_child(line(format!("{}: {}", skipped.key, skipped.reason), SOFT));
    }
    vec![
        section(
            "aztasks-settings-data-folder",
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; gap: 4px;")
                .with_child(line(s.root.display().to_string(), TEXT)),
        ),
        section("aztasks-settings-contents-title", contents),
        section("aztasks-settings-import-export", import_export(s, app)),
        section(
            "aztasks-settings-sample",
            Button::create(label("aztasks-settings-add-sample"))
                .with_on_click(app.clone(), on_sample as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::SETTINGS_SAMPLE),
        ),
    ]
}

/// iCalendar to-dos (VTODO, `vtodo.rs`): an import from a file into the default list, an
/// export of the list shown into `aztasks/exports/` in the data tree.
fn import_export(s: &Tasks, app: &RefAny) -> Dom {
    let mut out = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 6px;")
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 8px;")
                .with_child(if s.phone {
                    // a phone has no paths to type: the name of the file that was chosen
                    Dom::create_span_with_text(s.import_field_text()).with_css("flex-grow: 1; min-width: 0px; overflow-wrap: anywhere;")
                } else {
                    TextInput::create()
                        .with_text(s.import_field_text().as_str())
                        .with_placeholder("/path/to/tasks.ics")
                        .with_accessibility_name(label("aztasks-settings-import-file"))
                        .with_on_text_input(
                            app.clone(),
                            on_import_path as TextInputOnTextInputCallbackType,
                        )
                        .dom()
                        .with_id(ids::SETTINGS_IMPORT_PATH)
                        .with_css("flex-grow: 1; min-width: 200px;")
                })
                .with_child(
                    Button::create(label("aztasks-settings-browse"))
                        .with_on_click(app.clone(), on_import_browse as ButtonOnClickCallbackType)
                        .dom()
                        .with_id(ids::SETTINGS_IMPORT_BROWSE),
                )
                .with_child(
                    Button::create(label("aztasks-settings-import"))
                        .with_on_click(app.clone(), on_import as ButtonOnClickCallbackType)
                        .dom()
                        .with_id(ids::SETTINGS_IMPORT),
                ),
        )
        .with_child(Button::create(label("aztasks-settings-export"))
            .with_on_click(app.clone(), on_export as ButtonOnClickCallbackType)
            .dom()
            .with_id(ids::SETTINGS_EXPORT)
            .with_css("align-self: flex-start;"));
    if !s.io_message.is_empty() {
        out.add_child(line(s.io_message.as_str(), TEXT).with_id(ids::SETTINGS_IO_MESSAGE));
    }
    out
}

// ==== Shortcuts and About ====

fn shortcuts() -> Dom {
    let mut page = Dom::create_div().with_css(PAGE);
    let mut rows: Vec<(String, String)> = COMMANDS
        .iter()
        .filter(|c| !c.shortcut().is_empty())
        .map(|c| (c.shown_shortcut(cfg!(target_os = "macos")), c.label()))
        .collect();
    rows.extend(
        [
            ("aztasks-keys-up-down", "aztasks-keys-up-down-what"),
            ("aztasks-keys-click", "aztasks-keys-click-what"),
            ("aztasks-keys-drag", "aztasks-keys-drag-what"),
            ("aztasks-keys-enter", "aztasks-keys-enter-what"),
            ("aztasks-keys-esc", "aztasks-keys-esc-what"),
            ("aztasks-keys-lists", "aztasks-keys-lists-what"),
        ]
        .iter()
        .map(|(k, v)| (t(k), t(v))),
    );
    for (keys, what) in rows {
        page.add_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 4px 16px;")
                // The keys: a key symbol with an icon (command, option, an arrow) is an icon of the icon font.
                .with_child(
                    Dom::create_key_hint(AzString::from(keys))
                        .with_css("min-width: 12rem; font-weight: bold; font-size: 0.8125rem;"),
                )
                .with_child(Dom::create_span_with_text(what).with_css(TEXT)),
        );
    }
    page.with_child(line("aztasks-keys-note", SOFT))
}

fn about(s: &Tasks) -> Dom {
    let (available, why) = &s.os_notifications;
    Dom::create_div()
        .with_css(PAGE)
        .with_child(Dom::create_h2_with_text("AzTasks").with_css("font-size: 1.5rem;"))
        .with_child(line(
            t_args("aztasks-about-version", &[("version", Arg::from(env!("CARGO_PKG_VERSION")))]),
            TEXT,
        ))
        .with_child(line("aztasks-about-summary", TEXT))
        .with_child(line(
            t_args("aztasks-about-data", &[("folder", Arg::from(s.root.display().to_string()))]),
            SOFT,
        ))
        .with_child(line(
            if *available {
                t_args("aztasks-about-notifications", &[("why", Arg::from(why.as_str()))])
            } else {
                t_args("aztasks-about-no-notifications", &[("why", Arg::from(why.as_str()))])
            },
            SOFT,
        ))
        .with_child(line("aztasks-about-built", SOFT))
}

// ==== Callbacks ====

/// A row of the list of pages: the page it opens.
struct PageRef {
    app: RefAny,
    page: Page,
}

extern "C" fn on_page_row(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, page)) = data.downcast_ref::<PageRef>().map(|r| (r.app.clone(), r.page)) else {
        return Update::DoNothing;
    };
    let Some(mut s) = app.downcast_mut::<Tasks>() else {
        return Update::DoNothing;
    };
    s.page = Some(page);
    Update::RefreshDom
}

extern "C" fn on_category(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    let Some(mut s) = data.downcast_mut::<Tasks>() else {
        return Update::DoNothing;
    };
    s.settings_category = index.min(CATEGORIES.len() - 1);
    Update::RefreshDom
}

extern "C" fn on_search(mut data: RefAny, _info: CallbackInfo, query: AzString) -> Update {
    let Some(mut s) = data.downcast_mut::<Tasks>() else {
        return Update::DoNothing;
    };
    s.settings_search = query.as_str().to_string();
    Update::RefreshDom
}

extern "C" fn on_default_list(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| {
        let order = views::lists_in_nav_order(&s.lists);
        if let Some(&li) = order.get(index) {
            s.settings.default_list = s.lists[li].id.clone();
            s.save_settings();
        }
    })
}

extern "C" fn on_week_start(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| {
        if let Some((day, _)) = WEEK_STARTS.get(state.selected_index) {
            s.settings.week_start = *day;
            s.save_settings();
        }
    })
}

extern "C" fn on_show_completed(mut data: RefAny, mut info: CallbackInfo, state: SwitchState) -> Update {
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| {
        s.settings.show_completed = state.checked;
        s.save_settings();
    })
}

extern "C" fn on_reminder_time(mut data: RefAny, mut info: CallbackInfo, state: TimePickerState) -> Update {
    let hour = if state.is_24h {
        state.hour
    } else {
        state.hour % 12 + if state.is_pm { 12 } else { 0 }
    };
    let Some(time) = NaiveTime::from_hms_opt(hour, state.minute, 0) else {
        return Update::DoNothing;
    };
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| {
        s.settings.reminder_time = time;
        s.save_settings();
    })
}

extern "C" fn on_sounds(mut data: RefAny, mut info: CallbackInfo, state: SwitchState) -> Update {
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| {
        s.settings.sounds = state.checked;
        s.save_settings();
    })
}

extern "C" fn on_notifications(mut data: RefAny, mut info: CallbackInfo, state: SwitchState) -> Update {
    crate::with_tasks(&mut data, &mut info, |info, _app, s| {
        s.settings.notifications = state.checked;
        if state.checked {
            info.request_notification_permission();
        }
        s.save_settings();
    })
}

extern "C" fn on_import_path(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<Tasks>() {
        s.import_path = state.get_text().as_str().to_string();
        s.import_arrived = false;
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_import_browse(data: RefAny, _info: CallbackInfo) -> Update {
    let _request = FileDialog::open_file(
        label("aztasks-import-dialog"),
        OptionString::None,
        OptionFileTypeList::None,
        data,
        on_import_picked,
    );
    Update::DoNothing
}

extern "C" fn on_import_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(path) = FileOpenResult::downcast(result)
        .into_option()
        .and_then(|picked| picked.path.into_option())
    else {
        return Update::DoNothing; // cancelled
    };
    let path = path.as_string().as_str().to_string();
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| {
        s.import_path = path;
        s.import_arrived = true;
    })
}

/// Import: the file is read on a job thread (`jobs::Job::ReadImport`).
extern "C" fn on_import(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_tasks(&mut data, &mut info, |info, app, s| {
        let path = s.import_path.trim().to_string();
        if path.is_empty() {
            s.io_message = t("aztasks-import-give-file");
            return;
        }
        let name = azul_appkit::arrive::file_label(std::path::Path::new(&path));
        s.io_message = t_args("aztasks-import-reading", &[("path", Arg::from(name))]);
        crate::jobs::spawn(info, app, s, crate::jobs::Job::ReadImport(PathBuf::from(path)));
    })
}

/// Export: the list shown into the data tree, through the write queue (`chrome::export_list`).
extern "C" fn on_export(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_tasks(&mut data, &mut info, crate::chrome::export_list)
}

extern "C" fn on_sample(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| {
        s.add_sample(crate::state::now());
        s.page = None;
    })
}

#[cfg(test)]
#[path = "backstage_test.rs"]
mod backstage_test;
