//! What the window can be told to do, and the parts of the window that are no widget of the frame:
//! the command table with its runner, the To-Do bar and the confirmation bar.
//!
//! The ribbon, the sidebar's quick access, File's `...` (the menu and the phone's sheet), the task's
//! sheet, the bar, the keyboard and the shortcuts page are views of ONE table of commands
//! ([`Command`]), run by [`run`]. The ribbon is `ui_ribbon.rs`, the footer `ui_status.rs`.

use std::path::PathBuf;

use azul::{
    callbacks::{ButtonOnClickCallbackType, DropDownOnChoiceChangeCallbackType, ToDoBarOnEventCallbackType},
    css::DarkLightMode,
    dialog::{FileDialog, FileOpenResult},
    dom::{DomNodeId, FocusTarget},
    option::{OptionDarkLightMode, OptionFileTypeList, OptionString},
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{AlertKind, ButtonType, DropDown, InfoBar, SidebarState, ToDoBar, ToDoBarEvent, ToDoBarEventKind, ToDoTask},
};
use azul_appkit::{
    args::{ModePref, Theme},
    form::after_choice,
    l10n::{label, t, t_args, Arg},
    ribbon::RibbonCommand,
};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};

use crate::{
    ids, jobs,
    model::{self, SortMode},
    nav::Layout,
    reminders, schedule, share,
    state::{self, Confirm, Page, Tasks},
    store,
    views::{self, Smart, View},
};

// ==== The command table ====

/// Everything the app can be told to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    NewTask,
    NewList,
    ListSettings,
    Complete,
    /// Start the selected tasks (To do -> Doing), or put them back to To do.
    Start,
    Flag,
    Delete,
    MoveUp,
    MoveDown,
    DueToday,
    DueTomorrow,
    /// Preset `n` of [`schedule::REPEATS`] on the selected tasks ("Never" takes the repeat away).
    Repeat(usize),
    ClearCompleted,
    Show(Smart),
    Search,
    Layout(Layout),
    Sort(SortMode),
    ToggleCompleted,
    TogglePreview,
    ToggleTodoBar,
    ToggleNavigation,
    Import,
    /// The import window: the export of another service.
    ImportOther,
    Export,
    Settings,
    Shortcuts,
    About,
    Close,
    ThemeFlat,
    ThemeFlora,
    ModeLight,
    ModeDark,
    ModeSystem,
}

/// The command table, in its order (the shortcuts page lists the ones that have keys).
pub static COMMANDS: [Command; 49] = [
    Command::NewTask,
    Command::NewList,
    Command::ListSettings,
    Command::Complete,
    Command::Start,
    Command::Flag,
    Command::Delete,
    Command::MoveUp,
    Command::MoveDown,
    Command::DueToday,
    Command::DueTomorrow,
    Command::Repeat(0),
    Command::Repeat(1),
    Command::Repeat(2),
    Command::Repeat(3),
    Command::Repeat(5),
    Command::Repeat(6),
    Command::ClearCompleted,
    Command::Show(Smart::Today),
    Command::Show(Smart::Upcoming),
    Command::Show(Smart::Scheduled),
    Command::Show(Smart::Flagged),
    Command::Show(Smart::All),
    Command::Show(Smart::Completed),
    Command::Search,
    Command::Layout(Layout::List),
    Command::Layout(Layout::Board),
    Command::Layout(Layout::Month),
    Command::Sort(SortMode::Manual),
    Command::Sort(SortMode::Due),
    Command::Sort(SortMode::Priority),
    Command::Sort(SortMode::Title),
    Command::Sort(SortMode::Created),
    Command::ToggleCompleted,
    Command::TogglePreview,
    Command::ToggleTodoBar,
    Command::ToggleNavigation,
    Command::Import,
    Command::ImportOther,
    Command::Export,
    Command::Settings,
    Command::Shortcuts,
    Command::About,
    Command::Close,
    Command::ThemeFlat,
    Command::ThemeFlora,
    Command::ModeLight,
    Command::ModeDark,
    Command::ModeSystem,
];

impl Command {
    /// The command's name in the window's language (the bar, the ribbon, the shortcuts).
    #[must_use]
    pub fn label(self) -> String {
        let key = match self {
            Command::NewTask => "aztasks-cmd-new-task",
            Command::NewList => "aztasks-cmd-new-list",
            Command::ListSettings => "aztasks-list-settings",
            Command::Complete => "aztasks-cmd-complete",
            Command::Start => "aztasks-cmd-start",
            Command::Flag => "aztasks-cmd-flag",
            Command::Delete => "aztasks-cmd-delete",
            Command::MoveUp => "aztasks-cmd-move-up",
            Command::MoveDown => "aztasks-cmd-move-down",
            Command::DueToday => "aztasks-due-today",
            Command::DueTomorrow => "aztasks-due-tomorrow",
            Command::Repeat(n) => {
                return t_args(
                    "aztasks-cmd-repeat",
                    &[("rule", Arg::from(t(schedule::REPEATS[n.min(schedule::REPEATS.len() - 1)])))],
                )
            }
            Command::ClearCompleted => "aztasks-clear-older-than-30",
            Command::Show(s) => {
                return t_args("aztasks-cmd-show", &[("view", Arg::from(s.label()))])
            }
            Command::Search => "aztasks-cmd-search",
            Command::Layout(Layout::List) => "aztasks-layout-list",
            Command::Layout(Layout::Board) => "aztasks-layout-board",
            Command::Layout(Layout::Month) => "aztasks-layout-month",
            Command::Sort(SortMode::Manual) => "aztasks-cmd-sort-manual",
            Command::Sort(SortMode::Due) => "aztasks-cmd-sort-due",
            Command::Sort(SortMode::Priority) => "aztasks-cmd-sort-priority",
            Command::Sort(SortMode::Title) => "aztasks-cmd-sort-title",
            Command::Sort(SortMode::Created) => "aztasks-cmd-sort-created",
            Command::ToggleCompleted => "aztasks-cmd-completed",
            Command::TogglePreview => "aztasks-cmd-preview",
            Command::ToggleTodoBar => "aztasks-cmd-todo-bar",
            Command::ToggleNavigation => "aztasks-cmd-navigation",
            Command::Import => "aztasks-import-tasks",
            Command::ImportOther => azul_importer::ui::COMMAND,
            Command::Export => "aztasks-export-tasks",
            Command::Settings => "aztasks-cmd-settings",
            Command::Shortcuts => "aztasks-cmd-shortcuts",
            Command::About => "aztasks-cmd-about",
            Command::Close => "aztasks-close",
            Command::ThemeFlat => "aztasks-cmd-theme-flat",
            Command::ThemeFlora => "aztasks-cmd-theme-flora",
            Command::ModeLight => "aztasks-cmd-mode-light",
            Command::ModeDark => "aztasks-cmd-mode-dark",
            Command::ModeSystem => "aztasks-cmd-mode-system",
        };
        t(key)
    }

    /// A Material icon's name. A phone's ribbon shows the icon alone, so the icons of buttons that
    /// stand together differ.
    #[must_use]
    pub fn icon(self) -> &'static str {
        match self {
            Command::NewTask => "add_task",
            Command::NewList => "playlist_add",
            Command::ListSettings => "tune",
            Command::Complete => "task_alt",
            Command::Start => "play_arrow",
            Command::Flag => "flag",
            Command::Delete => "delete",
            Command::MoveUp => "arrow_upward",
            Command::MoveDown => "arrow_downward",
            Command::DueToday => "today",
            Command::DueTomorrow => "event",
            Command::Repeat(0) => "block",
            Command::Repeat(1) => "today",
            Command::Repeat(2) => "work",
            Command::Repeat(3) => "view_week",
            Command::Repeat(5) => "date_range",
            Command::Repeat(6) => "autorenew",
            Command::Repeat(_) => "repeat",
            Command::ClearCompleted => "delete_sweep",
            Command::Show(s) => s.icon(),
            Command::Search => "search",
            Command::Layout(Layout::List) => "view_list",
            Command::Layout(Layout::Board) => "view_column",
            Command::Layout(Layout::Month) => "event_note",
            Command::Sort(_) => "sort",
            Command::ToggleCompleted => "checklist",
            Command::TogglePreview => "vertical_split",
            Command::ToggleTodoBar => "view_sidebar",
            Command::ToggleNavigation => "menu_open",
            Command::Import => "file_upload",
            Command::ImportOther => azul_importer::ui::COMMAND_ICON,
            Command::Export => "file_download",
            Command::Settings => "settings",
            Command::Shortcuts => "keyboard",
            Command::About => "info",
            Command::Close => "close",
            Command::ThemeFlat | Command::ThemeFlora => "palette",
            Command::ModeLight => "light_mode",
            Command::ModeDark => "dark_mode",
            Command::ModeSystem => "contrast",
        }
    }

    /// The keys in the kit's form (`Mod` is Cmd on macOS, Ctrl elsewhere; ` / ` between two
    /// ways); [`Command::shown_shortcut`] writes them as this platform does.
    #[must_use]
    pub fn shortcut(self) -> &'static str {
        match self {
            Command::NewTask => "N / Mod+N",
            Command::Complete => "Space",
            Command::Delete => "Delete",
            Command::MoveUp => "Alt+Up",
            Command::MoveDown => "Alt+Down",
            Command::Show(Smart::Today) => "Mod+1",
            Command::Show(Smart::Upcoming) => "Mod+2",
            Command::Show(Smart::Scheduled) => "Mod+3",
            Command::Show(Smart::Flagged) => "Mod+4",
            Command::Show(Smart::All) => "Mod+5",
            Command::Show(Smart::Completed) => "Mod+6",
            Command::Search => "Mod+F",
            Command::Settings => "Mod+,",
            _ => "",
        }
    }

    /// The keys as the shortcuts page shows them: the Mac's symbols, elsewhere
    /// the key names in the window's language.
    #[must_use]
    pub fn shown_shortcut(self, mac: bool) -> String {
        self.shortcut()
            .split(" / ")
            .filter(|keys| !keys.is_empty())
            .map(|keys| azul_appkit::ui::shown_keys(keys, mac))
            .collect::<Vec<_>>()
            .join(" / ")
    }

    /// The command's group on the shortcuts page, in the window's language.
    #[must_use]
    pub fn category(self) -> String {
        t(match self {
            Command::NewTask
            | Command::NewList
            | Command::ListSettings
            | Command::Complete
            | Command::Start
            | Command::Flag
            | Command::Delete
            | Command::MoveUp
            | Command::MoveDown
            | Command::DueToday
            | Command::DueTomorrow
            | Command::Repeat(_)
            | Command::ClearCompleted => "aztasks-category-task",
            Command::Show(_) | Command::Search => "aztasks-category-go",
            Command::Import
            | Command::ImportOther
            | Command::Export
            | Command::Settings
            | Command::Shortcuts
            | Command::About
            | Command::Close => "aztasks-category-app",
            _ => "aztasks-category-view",
        })
    }
}

/// Focuses the element with DOM id `id` (an `ids` name) in the window's DOM.
pub fn focus_id(info: &mut CallbackInfo, id: AzString) {
    let dom = info.get_hit_node().dom;
    let node = info.get_node_id_by_id_attribute(dom, id);
    info.set_focus(FocusTarget::Id(DomNodeId { dom, node }));
}

/// Sets the layout of the shown view: a list's board, Scheduled's month, or the plain list.
fn set_layout(s: &mut Tasks, layout: Layout) {
    s.scroll.reset();
    match layout {
        Layout::List => match s.view {
            View::List(_) => s.board = false,
            View::Smart(Smart::Scheduled) => s.planned_month = false,
            _ => {}
        },
        Layout::Board => {
            if matches!(s.view, View::List(_)) {
                s.board = true;
            }
        }
        Layout::Month => {
            if matches!(s.view, View::Smart(Smart::Scheduled)) {
                s.planned_month = true;
            }
        }
    }
    let name = match layout {
        Layout::List => "list",
        Layout::Board => "board",
        Layout::Month => "month",
    };
    println!("AZTASKS_LAYOUT {} {name}", s.view.name());
}

/// Makes the selected tasks due on `day`; they remind again.
fn set_due(s: &mut Tasks, day: NaiveDate) {
    for i in s.selected() {
        let t = &mut s.tasks[i];
        t.due = Some(day);
        t.reminded = None;
        state::reanchor(t);
        s.save_task(i);
    }
}

/// The export of the shown list: the file is written into AzTasks' folder of the data tree and the
/// notice says where it is; where the platform has a share sheet the file goes to it once it landed
/// (`jobs.rs`, `share::share_out`).
pub fn export_list(info: &mut CallbackInfo, app: &RefAny, s: &mut Tasks) {
    let (key, count) = s.export_tasks(state::now(), &state::local_to_utc);
    let path = s.root.join(&key);
    println!("AZTASKS_EXPORTED {count} {key}");
    s.io_message = t_args(
        "aztasks-exported",
        &[("count", Arg::from(count)), ("path", Arg::from(azul_appkit::arrive::file_label(&path)))],
    );
    // the undo of a delete is gone with its line: the deleted tasks' files go too
    if let Some(undo) = s.undo.take() {
        jobs::delete_files(info, app, s, undo.prefixes);
    }
    s.notice = s.io_message.clone();
    if share::can_share(info) {
        s.pending_share = Some(key);
    }
}

/// Asks for the iCalendar file to import (the system's file dialog); the answer reads it.
fn import_pick(app: &RefAny) {
    let _request = FileDialog::open_file(
        label("aztasks-import-dialog"),
        OptionString::None,
        OptionFileTypeList::None,
        app.clone(),
        on_import_file_picked,
    );
}

/// The file the import dialog picked is read on a job thread (`jobs::Job::ReadImport`); a cancelled
/// dialog does nothing.
extern "C" fn on_import_file_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(path) = FileOpenResult::downcast(result)
        .into_option()
        .and_then(|picked| picked.path.into_option())
    else {
        return Update::DoNothing; // cancelled
    };
    let path = PathBuf::from(path.as_string().as_str());
    crate::with_tasks(&mut data, &mut info, |info, app, s| {
        s.import_path = path.display().to_string();
        s.import_arrived = true;
        s.io_message = t_args("aztasks-import-reading", &[("path", Arg::from(azul_appkit::arrive::file_label(&path)))]);
        s.notice = s.io_message.clone();
        jobs::spawn(info, app, s, jobs::Job::ReadImport(path));
    })
}

/// Runs `command` (inside `crate::with_tasks`).
#[allow(clippy::too_many_lines)] // one match: a command, its effect
pub fn run(info: &mut CallbackInfo, app: &RefAny, s: &mut Tasks, command: Command) {
    s.sheet = None;
    let now = state::now();
    let phone = s.phone;
    match command {
        Command::NewTask => {
            s.page = None;
            s.editing_list = None;
            // the list is what a phone shows now: the drawer gives way to it
            s.sidebar = after_choice(s.sidebar, phone);
            focus_id(info, ids::QUICK_ADD);
        }
        Command::NewList => {
            // A list's name in its file: the first one in the window's language.
            let name = t("aztasks-cmd-new-list");
            let id = s.new_list(&name, "");
            s.show(View::List(id.clone()));
            s.editing_list = Some(id.clone());
            if let Some(i) = s.list_index(&id) {
                s.open_list_drafts(i);
            }
            s.sidebar = after_choice(s.sidebar, phone);
        }
        Command::ListSettings => {
            if let View::List(id) = s.view.clone() {
                s.commit_drafts();
                s.selection.clear();
                s.editing_list = Some(id.clone());
                if let Some(i) = s.list_index(&id) {
                    s.open_list_drafts(i);
                }
            }
        }
        Command::Complete => s.toggle_selected(now),
        Command::Start => s.toggle_started_selected(now),
        Command::Flag => {
            let picked = s.selected();
            let flag = !picked.iter().all(|&i| s.tasks[i].flagged);
            for i in picked {
                s.tasks[i].flagged = flag;
                s.save_task(i);
            }
        }
        Command::Delete => {
            let ids = s.selected_ids();
            let gone = s.delete_tasks(&ids);
            jobs::delete_files(info, app, s, gone);
        }
        Command::MoveUp => s.step_order(true),
        Command::MoveDown => s.step_order(false),
        Command::DueToday => set_due(s, now.date()),
        Command::DueTomorrow => set_due(s, now.date() + Duration::days(1)),
        Command::Repeat(n) => {
            s.drafts.custom_repeat = false;
            for i in s.selected() {
                schedule::apply_repeat_preset(&mut s.tasks[i], n, now.date());
                s.tasks[i].reminded = None;
                s.save_task(i);
            }
        }
        Command::ClearCompleted => s.confirm = Some(Confirm::ClearCompleted),
        Command::Show(smart) => {
            s.show(View::Smart(smart));
            s.sidebar = after_choice(s.sidebar, phone);
        }
        // the bar is the search: it takes the keyboard (it is the third row of the Home band)
        Command::Search => {
            let _ = azul_appkit::command_bar::focus_bar(s, info, app);
        }
        Command::Layout(layout) => set_layout(s, layout),
        Command::Import => import_pick(app),
        Command::ImportOther => crate::import_other::open(info, app, s),
        Command::Export => export_list(info, app, s),
        Command::Settings => s.page = Some(Page::Settings),
        Command::Shortcuts => s.page = Some(Page::Shortcuts),
        Command::About => s.page = Some(Page::About),
        Command::Close => {
            s.commit_drafts();
            s.end_undo();
            let failures = s.queue.failures().len();
            match s.close_hold.request(s.is_busy(), failures) {
                store::MainClose::Close => info.close_window(),
                // the last write's answer closes the window (`jobs.rs`)
                store::MainClose::Wait => jobs::pump(info, app, s),
                store::MainClose::Tell => {
                    s.files.last_error = t_args("aztasks-changes-not-written", &[("count", Arg::from(failures))]);
                }
            }
        }
        Command::TogglePreview => s.show_preview = !s.show_preview,
        Command::ToggleTodoBar => s.show_todo_bar = !s.show_todo_bar,
        Command::ToggleNavigation => {
            s.sidebar = if s.sidebar == SidebarState::Expanded {
                SidebarState::Rail
            } else {
                SidebarState::Expanded
            };
        }
        Command::ToggleCompleted => {
            s.settings.show_completed = !s.settings.show_completed;
            s.save_settings();
        }
        Command::Sort(mode) => {
            s.settings.sort = mode;
            s.save_settings();
        }
        Command::ThemeFlat => keep_theme(info, s, Theme::Flat),
        Command::ThemeFlora => keep_theme(info, s, Theme::Flora),
        Command::ModeLight => {
            info.set_mode(OptionDarkLightMode::Some(DarkLightMode::Light));
            keep_mode(s, ModePref::Light);
        }
        Command::ModeDark => {
            info.set_mode(OptionDarkLightMode::Some(DarkLightMode::Dark));
            keep_mode(s, ModePref::Dark);
        }
        Command::ModeSystem => {
            info.set_mode(OptionDarkLightMode::None);
            keep_mode(s, ModePref::System);
        }
    }
}

/// The theme now and for the next start, as the settings page does it.
fn keep_theme(info: &mut CallbackInfo, s: &mut Tasks, theme: Theme) {
    info.set_theme(theme.name());
    s.appearance.theme = theme;
    s.save_appearance();
}

/// The mode for the next start.
fn keep_mode(s: &mut Tasks, mode: ModePref) {
    s.appearance.mode = mode;
    s.save_appearance();
}

/// What a ribbon button or a menu row carries.
struct CommandRef {
    app: RefAny,
    command: Command,
}

/// A ribbon button, a menu row or a sheet row of a command was activated.
pub(crate) extern "C" fn on_command(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, command)) = data
        .downcast_ref::<CommandRef>()
        .map(|r| (r.app.clone(), r.command))
    else {
        return Update::DoNothing;
    };
    crate::with_tasks(&mut app, &mut info, |info, app, s| run(info, app, s, command))
}

/// Every ribbon button runs a [`Command`] through `on_command` (azlin-appkit's ribbon builder).
impl RibbonCommand for Command {
    fn click_data(self, app: &RefAny) -> RefAny {
        RefAny::new(CommandRef {
            app: app.clone(),
            command: self,
        })
    }

    fn on_click() -> ButtonOnClickCallbackType {
        on_command
    }
}

/// The ribbon's "Move to..." drop-down: the selected tasks go to the list chosen.
pub(crate) extern "C" fn on_ribbon_move(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    crate::with_tasks(&mut data, &mut info, |info, app, s| {
        if let Some(place) = index.checked_sub(1) {
            move_selected(info, app, s, place);
        }
    })
}

/// The selected tasks go to the list at `place` of the lists in the sidebar's order (a place no list has moves nothing).
pub(crate) fn move_selected(info: &mut CallbackInfo, app: &RefAny, s: &mut Tasks, place: usize) {
    let order = views::lists_in_nav_order(&s.lists);
    let Some(&li) = order.get(place) else {
        return;
    };
    let list = s.lists[li].id.clone();
    let ids = s.selected_ids();
    let moves = s.move_tasks(&ids, &list);
    jobs::move_files(info, app, s, moves);
}

/// The "Move to..." drop-down: its first entry is the heading, then the lists in the sidebar's order.
#[must_use]
pub fn move_to_dropdown(s: &Tasks, app: &RefAny) -> DropDown {
    let order = views::lists_in_nav_order(&s.lists);
    let mut names = vec![label("aztasks-move-to")];
    names.extend(order.iter().map(|&i| AzString::from(s.lists[i].name.as_str())));
    DropDown::create(StringVec::from(names))
        .with_selected(0)
        .with_accessibility_name(label("aztasks-move-selected-to"))
        .with_on_choice_change(app.clone(), on_ribbon_move as DropDownOnChoiceChangeCallbackType)
}

/// What the ribbon's "Repeat" offers, and which entry shows: the presets of [`schedule::RIBBON_REPEATS`], after them the
/// selected task's own rule `now` when it is another one. Of several tasks (`None`) no rule is shown: the first entry is the
/// control's name.
#[must_use]
pub fn repeat_choices(now: Option<usize>) -> (Vec<Option<usize>>, usize) {
    let mut choices: Vec<Option<usize>> = schedule::RIBBON_REPEATS.iter().map(|&n| Some(n)).collect();
    let Some(now) = now else {
        choices.insert(0, None);
        return (choices, 0);
    };
    let at = choices.iter().position(|&c| c == Some(now)).unwrap_or_else(|| {
        choices.push(Some(now));
        choices.len() - 1
    });
    (choices, at)
}

/// The rule of the one selected task, as a preset.
fn repeat_now(s: &Tasks) -> Option<usize> {
    s.selected_task().map(|t| schedule::repeat_preset(t.repeat.as_ref()))
}

/// The "Repeat" drop-down of the ribbon ([`repeat_choices`]).
#[must_use]
pub fn repeat_dropdown(s: &Tasks, app: &RefAny) -> DropDown {
    let (choices, at) = repeat_choices(repeat_now(s));
    let names: Vec<AzString> = choices
        .iter()
        // ("Repeat: Weekly": the ribbon has no word beside the control)
        .map(|c| c.map_or_else(|| label("aztasks-group-repeat"), |n| Command::Repeat(n).label().into()))
        .collect();
    DropDown::create(StringVec::from(names))
        .with_selected(at)
        .with_accessibility_name(label("aztasks-group-repeat"))
        .with_on_choice_change(app.clone(), on_ribbon_repeat as DropDownOnChoiceChangeCallbackType)
}

extern "C" fn on_ribbon_repeat(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    crate::with_tasks(&mut data, &mut info, |info, app, s| {
        if let Some(command) = repeat_command(repeat_now(s), index) {
            run(info, app, s, command);
        }
    })
}

/// What entry `index` of the drop-down does while the task's rule is `now`: the entry that shows does nothing, so that a rule of the
/// task's own stays as it is.
fn repeat_command(now: Option<usize>, index: usize) -> Option<Command> {
    let (choices, at) = repeat_choices(now);
    choices.get(index).copied().flatten().filter(|_| index != at).map(Command::Repeat)
}

// ==== To-Do bar ====

/// The tasks the To-Do bar lists for its day: due that day (and, on today, the overdue
/// ones), open first.
#[must_use]
pub fn todo_tasks(s: &Tasks, now: NaiveDateTime) -> Vec<usize> {
    let today = now.date();
    let day = s.todo_day;
    let mut idx: Vec<usize> = (0..s.tasks.len())
        .filter(|&i| {
            let t = &s.tasks[i];
            match t.due {
                Some(d) if d == day => true,
                Some(d) if day == today && d < today => !t.is_done(),
                _ => false,
            }
        })
        .collect();
    idx.sort_by_key(|&i| (s.tasks[i].is_done(), s.tasks[i].due, s.tasks[i].due_time, s.tasks[i].order));
    idx
}

/// The To-Do bar: the month with today ringed, the day's reminders, a line for a new task
/// on the day, and the day's tasks.
pub fn todo_bar(s: &Tasks, app: &RefAny, now: NaiveDateTime) -> Dom {
    let today = now.date();
    let day = s.todo_day;
    let ymd = |d: NaiveDate| (u32::try_from(d.year()).unwrap_or(1970), d.month(), d.day());
    let (y, m, d) = ymd(day);
    let (ty, tm, td) = ymd(today);
    let appointments: Vec<AzString> = s
        .tasks
        .iter()
        .filter(|t| !t.is_done())
        .filter_map(|t| {
            let at = reminders::reminder_at(t, s.settings.reminder_time)?;
            (at.date() == day).then(|| AzString::from(format!("{} {}", model::format_time(at.time()), t.title)))
        })
        .collect();
    let tasks: Vec<ToDoTask> = todo_tasks(s, now)
        .into_iter()
        .enumerate()
        .map(|(n, i)| {
            let t = &s.tasks[i];
            let due = views::due_label(t, today).unwrap_or_default();
            ToDoTask::create(u64::try_from(n).unwrap_or(0), t.title.as_str())
                .with_due(due)
                .with_done(t.is_done())
        })
        .collect();
    let line = if day == today {
        t("aztasks-todo-new-today")
    } else {
        t_args(
            "aztasks-todo-new-for",
            &[("day", Arg::from(model::day_label(day, today)))],
        )
    };
    ToDoBar::create(y, m, d)
        .with_today(ty, tm, td)
        .with_appointments(StringVec::from(appointments))
        .with_appointments_empty(label("aztasks-todo-no-reminders"))
        // The calendar's rows start on the settings' week start (WIDGETS7's ToDoBar week start).
        .with_week_start(crate::repeat_form::picker_week_start(s.settings.week_start))
        .with_task_line(line, s.drafts.todo.as_str())
        .with_tasks(tasks)
        .with_accessibility_name(label("aztasks-cmd-todo-bar"))
        .with_on_pick(app.clone(), on_todo as ToDoBarOnEventCallbackType)
        .with_on_task(app.clone(), on_todo as ToDoBarOnEventCallbackType)
        .with_on_appointment(app.clone(), on_todo as ToDoBarOnEventCallbackType)
        .dom()
}

extern "C" fn on_todo(mut data: RefAny, mut info: CallbackInfo, event: ToDoBarEvent) -> Update {
    crate::with_tasks(&mut data, &mut info, |info, _app, s| {
        let now = state::now();
        match event.kind {
            ToDoBarEventKind::DatePicked => {
                let d = &event.date;
                if let Some(day) = NaiveDate::from_ymd_opt(i32::try_from(d.year).unwrap_or(1970), d.month, d.day) {
                    s.todo_day = day;
                }
            }
            ToDoBarEventKind::TaskAdded => {
                let text = event.text.as_str().trim().to_string();
                if text.is_empty() {
                    return;
                }
                let mut parsed = s.parse_quick(&text, now);
                if parsed.due.is_none() {
                    parsed.due = Some(s.todo_day);
                }
                let ignore = std::mem::take(&mut s.quick.ignore);
                s.add_parsed(parsed, now);
                s.quick.ignore = ignore;
                s.drafts.todo.clear();
                let revision = info.get_document_text_revision();
                info.mark_text_revision_synced(revision);
            }
            ToDoBarEventKind::TaskToggled => {
                if let Some(&i) = todo_tasks(s, now).get(event.index) {
                    s.toggle_done(i, now);
                }
            }
            ToDoBarEventKind::TaskOpened => {
                if let Some(&i) = todo_tasks(s, now).get(event.index) {
                    let id = s.tasks[i].id.clone();
                    let list = s.tasks[i].list.clone();
                    if !s.visible_order(now).contains(&i) {
                        s.show(View::List(list));
                    }
                    s.select(&id, false, false);
                    s.sync_drafts();
                }
            }
            ToDoBarEventKind::AppointmentOpened => {}
        }
    })
}

// ==== Confirmation ====

/// The question a destructive command asks, as a bar over the task list.
pub fn confirm_bar(s: &Tasks, app: &RefAny, now: NaiveDateTime) -> Option<Dom> {
    let question = match s.confirm.as_ref()? {
        Confirm::DeleteList(id) => {
            let n = s.tasks.iter().filter(|t| t.list == *id).count();
            t_args(
                "aztasks-confirm-delete-list",
                &[
                    ("name", Arg::from(s.list_name(id))),
                    ("count", Arg::from(n)),
                ],
            )
        }
        Confirm::ClearCompleted => {
            let cutoff = now - Duration::days(30);
            let n = s.tasks.iter().filter(|t| t.completed.is_some_and(|c| c < cutoff)).count();
            t_args(
                "aztasks-confirm-clear-completed",
                &[("count", Arg::from(n))],
            )
        }
    };
    Some(
        Dom::create_div()
            .with_id(ids::CONFIRM)
            .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 8px; padding: 6px 16px 0px 16px;")
            .with_child(
                InfoBar::create(question)
                    .with_kind(AlertKind::Warning)
                    .with_icon("warning")
                    .dom()
                    .with_css("flex-grow: 1; min-width: 0px; max-width: 100%;"),
            )
            .with_child(
                Button::with_type(label("aztasks-cmd-delete"), ButtonType::Danger)
                    .with_on_click(app.clone(), on_confirm_yes as ButtonOnClickCallbackType)
                    .dom()
                    .with_id(ids::CONFIRM_YES),
            )
            .with_child(
                Button::create(label("kit-button-cancel"))
                    .with_on_click(app.clone(), on_confirm_no as ButtonOnClickCallbackType)
                    .dom()
                    .with_id(ids::CONFIRM_NO),
            ),
    )
}

extern "C" fn on_confirm_yes(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_tasks(&mut data, &mut info, |info, app, s| {
        let gone = match s.confirm.take() {
            Some(Confirm::DeleteList(id)) => {
                s.editing_list = None;
                s.delete_list(&id)
            }
            Some(Confirm::ClearCompleted) => s.clear_completed(state::now()),
            None => Vec::new(),
        };
        jobs::delete_files(info, app, s, gone);
    })
}

extern "C" fn on_confirm_no(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| s.confirm = None)
}

#[cfg(test)]
#[path = "chrome_test.rs"]
mod chrome_test;
