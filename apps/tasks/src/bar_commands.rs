//! The commands of the bar: what a `/` line runs. One static table, [`BAR`]: the name typed after the
//! slash, an icon, a title, the keys and what the command takes. Every row runs a [`Command`] of the
//! command table in `chrome.rs`, the one the ribbon's button, the menu's row and the keys run, so the ways
//! cannot drift apart. A row that takes a choice (`/repeat weekly`, `/layout board`) names the commands of
//! its words in [`command_of`].
//!
//! Which commands cannot run now is [`needs_selection`]: the bar lists them dimmed with the reason.

use azul_appkit::command_bar::{Args, Command as Row};

use crate::{
    chrome::Command,
    model::SortMode,
    nav::Layout,
    views::Smart,
};

/// The numbers the table runs. They are the app's own: the kit reserves the highest ones.
pub(crate) mod id {
    pub const NEW_TASK: usize = 1;
    pub const NEW_LIST: usize = 2;
    pub const LIST_SETTINGS: usize = 3;
    pub const COMPLETE: usize = 4;
    pub const START: usize = 5;
    pub const FLAG: usize = 6;
    pub const DELETE: usize = 7;
    pub const MOVE_UP: usize = 8;
    pub const MOVE_DOWN: usize = 9;
    pub const DUE_TODAY: usize = 10;
    pub const DUE_TOMORROW: usize = 11;
    pub const REPEAT: usize = 12;
    pub const CLEAR_COMPLETED: usize = 13;
    pub const SHOW: usize = 14;
    pub const LAYOUT: usize = 15;
    pub const SORT: usize = 16;
    pub const TOGGLE_COMPLETED: usize = 17;
    pub const TOGGLE_PREVIEW: usize = 18;
    pub const TOGGLE_TODO_BAR: usize = 19;
    pub const TOGGLE_NAVIGATION: usize = 20;
    pub const IMPORT: usize = 21;
    pub const EXPORT: usize = 22;
    pub const SETTINGS: usize = 23;
    pub const ABOUT: usize = 24;
    pub const CLOSE: usize = 25;
    pub const THEME: usize = 26;
    pub const MODE: usize = 27;
}

/// The words of `/repeat`, with the preset of the repeat control each names (`schedule::REPEATS`).
static REPEAT_WORDS: [(&str, usize); 6] =
    [("never", 0), ("daily", 1), ("weekdays", 2), ("weekly", 3), ("monthly", 5), ("yearly", 6)];

/// The words of `/show`: the smart lists in the navigation pane's order (`Smart::ALL`).
static SHOW_WORDS: [&str; 6] = ["today", "upcoming", "scheduled", "flagged", "all", "completed"];

/// The commands of AzTasks, in the order the bar lists an empty `/`.
pub(crate) static BAR: [Row; 27] = [
    Row::new("new task", id::NEW_TASK).icon("add_task").title("aztasks-cmd-new-task").keys("N / Mod+N"),
    Row::new("new list", id::NEW_LIST).icon("playlist_add").title("aztasks-cmd-new-list"),
    Row::new("list settings", id::LIST_SETTINGS).icon("tune").title("aztasks-list-settings"),
    Row::new("complete", id::COMPLETE).icon("task_alt").title("aztasks-cmd-complete").keys("Space").keywords(&["done", "check"]),
    Row::new("start", id::START).icon("play_arrow").title("aztasks-cmd-start"),
    Row::new("flag", id::FLAG).icon("flag").title("aztasks-cmd-flag"),
    Row::new("delete", id::DELETE).icon("delete").title("aztasks-cmd-delete").keys("Delete").keywords(&["remove"]),
    Row::new("move up", id::MOVE_UP).icon("arrow_upward").title("aztasks-cmd-move-up").keys("Alt+Up"),
    Row::new("move down", id::MOVE_DOWN).icon("arrow_downward").title("aztasks-cmd-move-down").keys("Alt+Down"),
    Row::new("due today", id::DUE_TODAY).icon("today").title("aztasks-due-today"),
    Row::new("due tomorrow", id::DUE_TOMORROW).icon("event").title("aztasks-due-tomorrow"),
    Row::new("repeat", id::REPEAT)
        .icon("repeat")
        .title("aztasks-bar-repeat")
        .args(Args::Choice(&["never", "daily", "weekdays", "weekly", "monthly", "yearly"])),
    Row::new("clear completed", id::CLEAR_COMPLETED).icon("delete_sweep").title("aztasks-clear-older-than-30"),
    Row::new("show", id::SHOW)
        .icon("checklist")
        .title("aztasks-bar-show")
        .keys("Mod+1 .. 6")
        .keywords(&["today", "upcoming", "list"])
        .args(Args::Choice(&["today", "upcoming", "scheduled", "flagged", "all", "completed"])),
    Row::new("layout", id::LAYOUT).icon("view_list").title("aztasks-bar-layout").args(Args::Choice(&["list", "board", "month"])),
    Row::new("sort", id::SORT)
        .icon("sort")
        .title("aztasks-bar-sort")
        .args(Args::Choice(&["manual", "due", "priority", "title", "created"])),
    Row::new("toggle completed", id::TOGGLE_COMPLETED).icon("checklist").title("aztasks-cmd-completed"),
    Row::new("toggle preview", id::TOGGLE_PREVIEW).icon("vertical_split").title("aztasks-cmd-preview"),
    Row::new("toggle todo bar", id::TOGGLE_TODO_BAR).icon("view_sidebar").title("aztasks-cmd-todo-bar"),
    Row::new("toggle navigation", id::TOGGLE_NAVIGATION).icon("menu_open").title("aztasks-cmd-navigation"),
    Row::new("import", id::IMPORT).icon("file_upload").title("aztasks-import-tasks"),
    Row::new("export", id::EXPORT).icon("file_download").title("aztasks-export-tasks"),
    Row::new("settings", id::SETTINGS).icon("settings").title("aztasks-cmd-settings").keys("Mod+,"),
    Row::new("about", id::ABOUT).icon("info").title("aztasks-cmd-about"),
    Row::new("close", id::CLOSE).icon("close").title("aztasks-close").aliases(&["quit"]),
    Row::new("theme", id::THEME).icon("palette").title("aztasks-bar-theme").args(Args::Choice(&["flat", "flora"])),
    Row::new("mode", id::MODE).icon("contrast").title("aztasks-bar-mode").args(Args::Choice(&["light", "dark", "system"])),
];

/// Whether the command acts on the selected tasks and waits while none is selected.
#[must_use]
pub(crate) fn needs_selection(action: usize) -> bool {
    matches!(
        action,
        id::COMPLETE
            | id::START
            | id::FLAG
            | id::DELETE
            | id::MOVE_UP
            | id::MOVE_DOWN
            | id::DUE_TODAY
            | id::DUE_TOMORROW
            | id::REPEAT
    )
}

/// The command a row runs for the words after its name.
///
/// # Errors
/// The key of the sentence that names the problem: a word the row does not take.
pub(crate) fn command_of(action: usize, words: &str) -> Result<Command, &'static str> {
    let words = words.trim().to_lowercase();
    let words = words.as_str();
    Ok(match action {
        id::NEW_TASK => Command::NewTask,
        id::NEW_LIST => Command::NewList,
        id::LIST_SETTINGS => Command::ListSettings,
        id::COMPLETE => Command::Complete,
        id::START => Command::Start,
        id::FLAG => Command::Flag,
        id::DELETE => Command::Delete,
        id::MOVE_UP => Command::MoveUp,
        id::MOVE_DOWN => Command::MoveDown,
        id::DUE_TODAY => Command::DueToday,
        id::DUE_TOMORROW => Command::DueTomorrow,
        id::REPEAT => {
            let preset = REPEAT_WORDS.iter().find(|(word, _)| *word == words).map(|(_, preset)| *preset);
            Command::Repeat(preset.ok_or("aztasks-bar-repeat-word")?)
        }
        id::CLEAR_COMPLETED => Command::ClearCompleted,
        id::SHOW => {
            let at = SHOW_WORDS.iter().position(|word| *word == words).ok_or("aztasks-bar-show-word")?;
            Command::Show(Smart::ALL[at])
        }
        id::LAYOUT => Command::Layout(match words {
            "list" | "" => Layout::List,
            "board" => Layout::Board,
            "month" => Layout::Month,
            _ => return Err("aztasks-bar-layout-word"),
        }),
        id::SORT => Command::Sort(match words {
            "manual" | "" => SortMode::Manual,
            "due" => SortMode::Due,
            "priority" => SortMode::Priority,
            "title" => SortMode::Title,
            "created" => SortMode::Created,
            _ => return Err("aztasks-bar-sort-word"),
        }),
        id::TOGGLE_COMPLETED => Command::ToggleCompleted,
        id::TOGGLE_PREVIEW => Command::TogglePreview,
        id::TOGGLE_TODO_BAR => Command::ToggleTodoBar,
        id::TOGGLE_NAVIGATION => Command::ToggleNavigation,
        id::IMPORT => Command::Import,
        id::EXPORT => Command::Export,
        id::SETTINGS => Command::Settings,
        id::ABOUT => Command::About,
        id::CLOSE => Command::Close,
        id::THEME => match words {
            "flat" => Command::ThemeFlat,
            "flora" | "" => Command::ThemeFlora,
            _ => return Err("aztasks-bar-theme-word"),
        },
        id::MODE => match words {
            "light" => Command::ModeLight,
            "dark" => Command::ModeDark,
            "system" | "" => Command::ModeSystem,
            _ => return Err("aztasks-bar-mode-word"),
        },
        _ => return Err("aztasks-bar-unknown"),
    })
}

#[cfg(test)]
#[path = "bar_commands_test.rs"]
mod bar_commands_test;
