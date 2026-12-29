//! The commands of AzDrive's bar, no azul types: the table the kit lists and what each command asks of the window.
//!
//! The bar is the kit's (`azul_appkit::command_bar`). A line is a search, or a command when it starts with `/`.
//! An absolute path starts with `/` too, so a path and a shell line are commands of their own:
//!
//! - `/go <path>` goes to a place, a folder of this computer, or a folder relative to the open one (`/go ..`, `/go ~/Pictures`,
//!   `/go Home/Documents`, `/go /usr/share`). `/cd` is the same command.
//! - `/sh <line>` runs the line in the shell, in the open folder. A line that is a plain `cd` moves the folder view.
//!
//! The kit lists the commands as the user types and runs the one chosen through [`ACTIONS`]: the number of a command in
//! [`COMMANDS`] is its place in that table, so the two cannot drift apart. The window turns an [`Outcome`] into work.

use azlin_foreign_folder::start::IN_A_TERMINAL;
use azul_appkit::command_bar_rules::{Args, Command};

use crate::actions::{Action, Toggle};

/// What a command asks of the window, before its arguments are read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BarAction {
    /// An action of the window, the one a button of the ribbon runs.
    Do(Action),
    /// `/go <path>`.
    Go,
    /// `/sh <line>`.
    Shell,
    /// `/status`: how the folder stands, its sync and its repository.
    Status,
    /// `/log`: the last commits as a graph.
    Log,
    /// `/git <args>`.
    Git,
    /// `/switch [branch]`: the quick switcher of branches.
    Switch,
    /// `/clear`: the output pane empties.
    Clear,
    /// `/terminal`: the system's terminal in the folder.
    Terminal,
    /// `/search all <text>`: the text searched on every drive.
    SearchAll,
    /// `/deploy [proxy]`: the folder as a page, put where the proxy follows.
    Deploy,
}

/// What the window does for a command and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// An action of the window.
    Do(Action),
    /// How the folder stands. AzDrive reads it, and no program starts.
    ShowStatus,
    /// A line for the shell that AzDrive wrote.
    Run(String),
    /// A line for the shell with what the person typed after `/git`.
    Git(String),
    /// The quick switcher opens with this filter typed.
    OpenSwitcher(String),
    /// The output pane empties.
    ClearOutput,
    /// The system's terminal opens in the folder.
    OpenTerminal,
    /// The folder view goes to this place or folder.
    Go(String),
    /// The text after `/sh`.
    Shell(String),
}

/// What a command with these arguments asks the window to do.
#[must_use]
pub(crate) fn outcome(action: &BarAction, args: &str) -> Outcome {
    let args = args.trim();
    match action {
        BarAction::Do(action) => Outcome::Do(action.clone()),
        BarAction::Go => Outcome::Go(args.to_string()),
        BarAction::Shell => Outcome::Shell(args.to_string()),
        BarAction::Status => Outcome::ShowStatus,
        BarAction::Log => Outcome::Run(format!("{IN_A_TERMINAL} log --oneline --graph --decorate -n 30")),
        BarAction::Git if args.is_empty() => Outcome::ShowStatus,
        BarAction::Git => Outcome::Git(format!("{IN_A_TERMINAL} {args}")),
        BarAction::Switch => Outcome::OpenSwitcher(args.to_string()),
        BarAction::Clear => Outcome::ClearOutput,
        BarAction::Terminal => Outcome::OpenTerminal,
        BarAction::SearchAll => Outcome::Do(Action::SearchAllDrives(args.to_string())),
        BarAction::Deploy => Outcome::Do(Action::Deploy(args.to_string())),
    }
}

/// The action with this number, the `action` of a command of [`COMMANDS`].
#[must_use]
pub(crate) fn action_of(tag: usize) -> Option<&'static BarAction> {
    ACTIONS.get(tag)
}

/// Whether a name that is none looks like a path or a program, which the bar asks to be run with `/go` or `/sh`.
#[must_use]
pub(crate) fn looks_like_path(typed: &str) -> bool {
    let typed = typed.trim();
    typed.contains('/') || typed.starts_with('~') || typed.starts_with('.') || typed.contains('\\')
}

/// The commands, in the order a bare slash offers them before use counts reorder them. A command's number is its place here and in
/// [`ACTIONS`].
pub(crate) static COMMANDS: [Command; 44] = [
    // the folder
    Command::new("go", 0).aliases(&["cd"]).keywords(&["path", "folder", "place"]).icon("folder_open").title("azdrive-bar-go").args(Args::Required("<path>")),
    Command::new("sh", 1).aliases(&["shell", "run"]).keywords(&["program", "terminal"]).icon("terminal").title("azdrive-bar-sh").args(Args::Required("<command>")),
    Command::new("back", 2).icon("arrow_back").title("azdrive-ribbon-back").keys("Alt+Left"),
    Command::new("forward", 3).icon("arrow_forward").title("azdrive-ribbon-forward").keys("Alt+Right"),
    Command::new("up", 4).keywords(&["parent"]).icon("arrow_upward").title("azdrive-ribbon-up").keys("Alt+Up"),
    Command::new("refresh", 5).keywords(&["reload"]).icon("refresh").title("azdrive-ribbon-refresh").keys("F5"),
    Command::new("open", 6).icon("file_open").title("azdrive-ribbon-open").keys("Enter"),
    Command::new("properties", 7).keywords(&["info"]).icon("description").title("azdrive-ribbon-properties").keys("Alt+Enter"),
    // the items
    Command::new("new folder", 8).keywords(&["mkdir", "create"]).icon("create_new_folder").title("azdrive-ribbon-new-folder").keys("Mod+Shift+N"),
    Command::new("copy", 9).icon("content_copy").title("azdrive-ribbon-copy").keys("Mod+C"),
    Command::new("cut", 10).keywords(&["move"]).icon("content_cut").title("azdrive-ribbon-cut").keys("Mod+X"),
    Command::new("paste", 11).icon("content_paste").title("azdrive-ribbon-paste").keys("Mod+V"),
    Command::new("copy path", 12).icon("link").title("azdrive-ribbon-copy-path"),
    Command::new("rename", 13).icon("edit").title("azdrive-ribbon-rename").keys("F2"),
    Command::new("delete", 14).keywords(&["remove", "trash"]).icon("delete").title("azdrive-ribbon-delete").keys("Delete"),
    Command::new("select all", 15).icon("select_all").title("azdrive-ribbon-select-all").keys("Mod+A"),
    Command::new("undo", 16).icon("undo").title("azdrive-bar-undo").keys("Mod+Z"),
    // sharing
    Command::new("share", 17).keywords(&["link"]).icon("share").title("azdrive-ribbon-copy-link"),
    Command::new("email", 18).keywords(&["mail", "send"]).icon("mail").title("azdrive-ribbon-email"),
    Command::new("zip", 19).keywords(&["archive", "compress"]).icon("folder_zip").title("azdrive-ribbon-zip"),
    Command::new("download", 20).icon("download").title("azdrive-ribbon-download"),
    Command::new("upload", 21).icon("upload").title("azdrive-ribbon-upload"),
    Command::new("print", 22).icon("print").title("azdrive-ribbon-print"),
    // the window
    Command::new("new tab", 23).icon("tab").title("azdrive-loctab-new").keys("Ctrl+T"),
    Command::new("new window", 24).icon("open_in_new").title("azdrive-file-new-window"),
    Command::new("preview pane", 25).keywords(&["preview"]).icon("view_sidebar").title("azdrive-ribbon-preview-pane").keys("Alt+P"),
    Command::new("navigation pane", 26).keywords(&["sidebar"]).icon("view_list").title("azdrive-ribbon-navigation-pane"),
    Command::new("options", 27).aliases(&["settings"]).icon("settings").title("azdrive-ribbon-options").keys("Mod+,"),
    Command::new("about", 28).icon("info").title("azdrive-file-about"),
    Command::new("add drive", 29).aliases(&["sign in"]).keywords(&["cloud", "s3"]).icon("add").title("azdrive-ribbon-add-drive"),
    Command::new("exit", 30).aliases(&["quit"]).keywords(&["close"]).icon("close").title("azdrive-bar-exit"),
    // sync
    Command::new("sync now", 31).icon("sync").title("azdrive-ribbon-sync-now"),
    Command::new("sync with folder", 32).keywords(&["pair"]).icon("sync_alt").title("azdrive-ribbon-sync-with-folder"),
    // search
    Command::new("search all", 33).keywords(&["everywhere", "drives"]).icon("search").title("azdrive-bar-search-all").args(Args::Required("<text>")),
    // git and the shell
    Command::new("status", 34).icon("fork_right").title("azdrive-cli-action-status"),
    Command::new("log", 35).icon("history").title("azdrive-cli-action-log"),
    Command::new("git", 36).icon("code").title("azdrive-cli-action-git").args(Args::Optional("<args>")),
    Command::new("switch", 37).keywords(&["branch"]).icon("swap_horiz").title("azdrive-cli-action-switch").args(Args::Optional("[branch]")),
    Command::new("clear", 38).keywords(&["output"]).icon("clear_all").title("azdrive-cli-action-clear"),
    Command::new("terminal", 39).icon("terminal").title("azdrive-cli-action-terminal"),
    Command::new("hide", 40).keywords(&["hidden"]).icon("visibility_off").title("azdrive-ribbon-hide-selected"),
    Command::new("index drive", 41).keywords(&["full text"]).icon("manage_search").title("azdrive-ribbon-index-drive"),
    // pages
    Command::new("deploy", 42).keywords(&["page", "publish", "azproxy"]).icon("publish").title("azdrive-bar-deploy").args(Args::Optional("[proxy]")),
    Command::new("new website", 43).keywords(&["site", "template", "framework", "wordpress", "create"]).icon("dashboard_customize").title("azdrive-menu-new-template"),
];

/// What each command runs, by the number of the command.
pub(crate) static ACTIONS: [BarAction; 44] = [
    BarAction::Go,
    BarAction::Shell,
    BarAction::Do(Action::Back),
    BarAction::Do(Action::Forward),
    BarAction::Do(Action::Up),
    BarAction::Do(Action::Refresh),
    BarAction::Do(Action::Open),
    BarAction::Do(Action::Properties),
    BarAction::Do(Action::NewFolder),
    BarAction::Do(Action::Copy),
    BarAction::Do(Action::Cut),
    BarAction::Do(Action::Paste),
    BarAction::Do(Action::CopyPath),
    BarAction::Do(Action::Rename),
    BarAction::Do(Action::Delete),
    BarAction::Do(Action::SelectAll),
    BarAction::Do(Action::Undo),
    BarAction::Do(Action::Share),
    BarAction::Do(Action::Email),
    BarAction::Do(Action::Zip),
    BarAction::Do(Action::Download),
    BarAction::Do(Action::Upload),
    BarAction::Do(Action::Print),
    BarAction::Do(Action::NewTab),
    BarAction::Do(Action::NewWindow),
    BarAction::Do(Action::Toggle(Toggle::PreviewPane)),
    BarAction::Do(Action::Toggle(Toggle::NavigationPane)),
    BarAction::Do(Action::Options),
    BarAction::Do(Action::About),
    BarAction::Do(Action::AddDrive),
    BarAction::Do(Action::CloseWindow),
    BarAction::Do(Action::Sync(crate::sync_view::SyncAction::Now)),
    BarAction::Do(Action::Sync(crate::sync_view::SyncAction::Pair)),
    BarAction::SearchAll,
    BarAction::Status,
    BarAction::Log,
    BarAction::Git,
    BarAction::Switch,
    BarAction::Clear,
    BarAction::Terminal,
    BarAction::Do(Action::HideSelected),
    BarAction::Do(Action::IndexDrive),
    BarAction::Deploy,
    BarAction::Do(Action::NewWebsite(crate::new_website::NewIn::OpenFolder)),
];

#[cfg(test)]
#[path = "bar_commands_test.rs"]
mod bar_commands_test;
