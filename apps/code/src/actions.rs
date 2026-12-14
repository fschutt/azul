//! The window's commands: ONE table the menu bar, the command palette
//! (Mod+Shift+P) and the keys run through - VSCode's "File: Open
//! Folder...", "View: Terminal", "Go: Go to File..." and the rest.
//!
//! On stdout: `AZCODE_COMMAND <name>` for a command run from the menu or
//! the palette.

use azul::prelude::*;
use azul_appkit::ui as kit;

use crate::{
    app::{AppState, Palette, PaletteKind, PanelTab, Side},
    commands,
    compile::{self, Tool, Walk},
    keymap::Preset,
    nav::{self, NavCommand},
    navigate,
    panel,
    panes::{self, PaneCommand},
    repo::{self, RepoCommand},
    textops::{self, TextCommand},
    terminal,
};

/// A command of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    OpenFolder,
    OpenFile,
    OpenSample,
    Save,
    CloseEditor,
    CloseFolder,
    Undo,
    Redo,
    Find,
    Replace,
    FindInFiles,
    CommandPalette,
    ShowExplorer,
    ShowSourceControl,
    ShowRun,
    ShowProblems,
    ShowOutput,
    ToggleSideBar,
    ToggleTerminal,
    QuickOpen,
    GoToLine,
    NewTerminal,
    KillTerminal,
    RefreshExplorer,
    CollapseFolders,
    Settings,
    KeyboardShortcuts,
    About,
    /// A command of the Emacs-style keys: a motion, a kill, a change of case, a comment, a fill
    /// ([`TextCommand`]). Not in [`ACTIONS`] (the menu bar has no item for it).
    Text(TextCommand),
    /// The mark set at the caret.
    SetMark,
    /// The caret and the mark swapped.
    ExchangeMark,
    /// The selection copied to the clipboard.
    CopyRegion,
    /// The selection cut to the clipboard.
    KillRegion,
    /// The file in front read again from the disk (its changes are dropped).
    RevertFile,
    /// The keys of a preset in force.
    UseKeymap(Preset),
    /// The user's `keymap.json` read again.
    ReloadKeymap,
    /// The user's `keymap.json` opened in the editor.
    OpenKeymapFile,
    /// A tool of the compile loop run in the project of the file in front.
    Run(Tool),
    /// The Compile tab shown.
    ShowCompile,
    /// The last tool run again.
    RepeatTask,
    /// The running tool stopped.
    StopRun,
    /// The open files listed, the one used last first, to pick one to go to.
    SwitchBuffer,
    /// The file in front formatted by the formatter of its language (rustfmt, gofmt).
    FormatFile,
    /// The first place of the last run's list opened.
    FirstError,
    /// The place before the current one opened.
    PreviousError,
    /// The place after the current one opened.
    NextError,
    /// A command that asks the code index: go to definition, back, symbols, usages, hover, a word completed.
    Nav(NavCommand),
    /// The command run last, run again.
    RepeatCommand,
    /// A command on the two editor panes: split, the other one, only this one, a file in the other one.
    Pane(PaneCommand),
    /// A command of the Repository page (the forge's views of the folder's repository): show, hide, reload.
    Repo(RepoCommand),
}

/// Every command, in the order the command palette lists them.
pub static ACTIONS: [Action; 28] = [
    Action::OpenFolder,
    Action::OpenFile,
    Action::OpenSample,
    Action::Save,
    Action::CloseEditor,
    Action::CloseFolder,
    Action::Undo,
    Action::Redo,
    Action::Find,
    Action::Replace,
    Action::FindInFiles,
    Action::CommandPalette,
    Action::ShowExplorer,
    Action::ShowSourceControl,
    Action::ShowRun,
    Action::ShowProblems,
    Action::ShowOutput,
    Action::ToggleSideBar,
    Action::ToggleTerminal,
    Action::QuickOpen,
    Action::GoToLine,
    Action::NewTerminal,
    Action::KillTerminal,
    Action::RefreshExplorer,
    Action::CollapseFolders,
    Action::Settings,
    Action::KeyboardShortcuts,
    Action::About,
];

/// The commands that only the palette and the keys run, after those of [`ACTIONS`] in the palette.
#[must_use]
pub fn extras() -> Vec<Action> {
    let mut all = vec![
        Action::SetMark,
        Action::ExchangeMark,
        Action::CopyRegion,
        Action::KillRegion,
        Action::RevertFile,
    ];
    all.extend(textops::ALL.iter().copied().map(Action::Text));
    all.extend([
        Action::UseKeymap(Preset::Standard),
        Action::UseKeymap(Preset::Emacs),
        Action::ReloadKeymap,
        Action::OpenKeymapFile,
    ]);
    all.extend(compile::TOOLS.iter().copied().map(Action::Run));
    all.extend([
        Action::ShowCompile,
        Action::RepeatTask,
        Action::StopRun,
        Action::SwitchBuffer,
        Action::FormatFile,
        Action::FirstError,
        Action::PreviousError,
        Action::NextError,
    ]);
    all.extend(nav::ALL.iter().copied().map(Action::Nav));
    all.push(Action::RepeatCommand);
    all.extend(panes::ALL.iter().copied().map(Action::Pane));
    all.extend(repo::ALL.iter().copied().map(Action::Repo));
    all
}

impl Action {
    /// The command named `name` (what [`Action::name`] says; what a keymap binds a chord to).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Action> {
        let name = name.trim();
        ACTIONS.iter().copied().chain(extras()).find(|a| a.name() == name)
    }

    /// What the menu and the palette call it: a key of the resources.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Action::OpenFolder => "azcode-action-open-folder",
            Action::OpenFile => "azcode-action-open-file",
            Action::OpenSample => "azcode-action-open-sample",
            Action::Save => "azcode-action-save-all",
            Action::CloseEditor => "azcode-action-close-editor",
            Action::CloseFolder => "azcode-action-close-folder",
            Action::Undo => "azcode-action-undo",
            Action::Redo => "azcode-action-redo",
            Action::Find => "azcode-action-find",
            Action::Replace => "azcode-action-replace",
            Action::FindInFiles => "azcode-action-find-in-files",
            Action::CommandPalette => "azcode-action-command-palette",
            Action::ShowExplorer => "azcode-action-explorer",
            Action::ShowSourceControl => "azcode-action-git",
            Action::ShowRun => "azcode-action-run",
            Action::ShowProblems => "azcode-panel-problems",
            Action::ShowOutput => "azcode-panel-output",
            Action::ToggleSideBar => "azcode-action-toggle-side-bar",
            Action::ToggleTerminal => "azcode-action-terminal",
            Action::QuickOpen => "azcode-action-quick-open",
            Action::GoToLine => "azcode-action-go-to-line",
            Action::NewTerminal => "azcode-action-new-terminal",
            Action::KillTerminal => "azcode-action-kill-terminal",
            Action::RefreshExplorer => "azcode-action-refresh-explorer",
            Action::CollapseFolders => "azcode-action-collapse-folders",
            Action::Settings => "azcode-action-settings",
            Action::KeyboardShortcuts => "azcode-action-keyboard-shortcuts",
            Action::About => "azcode-action-about",
            Action::Text(command) => text_label(command),
            Action::SetMark => "azcode-action-set-mark",
            Action::ExchangeMark => "azcode-action-exchange-mark",
            Action::CopyRegion => "azcode-action-copy",
            Action::KillRegion => "azcode-action-kill-region",
            Action::RevertFile => "azcode-action-revert-file",
            Action::UseKeymap(Preset::Standard) => "azcode-action-use-keymap-standard",
            Action::UseKeymap(Preset::Emacs) => "azcode-action-use-keymap-emacs",
            Action::ReloadKeymap => "azcode-action-reload-keymap",
            Action::OpenKeymapFile => "azcode-action-open-keymap-file",
            Action::Run(tool) => tool_label(tool),
            Action::ShowCompile => "azcode-panel-compile",
            Action::RepeatTask => "azcode-action-repeat-task",
            Action::SwitchBuffer => "azcode-action-switch-buffer",
            Action::FormatFile => "azcode-action-format-file",
            Action::StopRun => "azcode-compile-stop",
            Action::FirstError => "azcode-action-first-error",
            Action::PreviousError => "azcode-action-previous-error",
            Action::NextError => "azcode-action-next-error",
            Action::Nav(command) => command.label(),
            Action::RepeatCommand => "azcode-action-repeat-command",
            Action::Pane(command) => command.label(),
            Action::Repo(command) => command.label(),
        }
    }

    /// The palette's category ("File: Open Folder..."): a key of the resources.
    #[must_use]
    pub fn category(self) -> &'static str {
        match self {
            Action::OpenFolder
            | Action::OpenFile
            | Action::OpenSample
            | Action::Save
            | Action::CloseEditor
            | Action::CloseFolder => "azcode-menu-file",
            Action::Undo | Action::Redo | Action::Find | Action::Replace => "azcode-menu-edit",
            Action::FindInFiles => "azcode-category-search",
            Action::CommandPalette
            | Action::ShowExplorer
            | Action::ShowSourceControl
            | Action::ShowRun
            | Action::ShowProblems
            | Action::ShowOutput
            | Action::ToggleSideBar
            | Action::ToggleTerminal => "azcode-menu-view",
            Action::QuickOpen | Action::GoToLine | Action::SwitchBuffer => "azcode-menu-go",
            Action::NewTerminal | Action::KillTerminal => "azcode-action-terminal",
            Action::RefreshExplorer | Action::CollapseFolders => "azcode-action-explorer",
            Action::Settings => "azcode-category-preferences",
            Action::KeyboardShortcuts | Action::About => "azcode-menu-help",
            Action::Text(command) if command.is_motion() => "azcode-menu-go",
            Action::Nav(NavCommand::CompleteWord | NavCommand::Complete) => "azcode-menu-edit",
            Action::Nav(NavCommand::TestAtCaret | NavCommand::TestPackage) => "azcode-category-compile",
            Action::Nav(_) => "azcode-menu-go",
            Action::Text(_)
            | Action::SetMark
            | Action::ExchangeMark
            | Action::CopyRegion
            | Action::KillRegion
            | Action::FormatFile => "azcode-menu-edit",
            Action::RevertFile => "azcode-menu-file",
            Action::Pane(_) | Action::Repo(_) => "azcode-menu-view",
            Action::RepeatCommand => "azcode-menu-edit",
            Action::UseKeymap(_) | Action::ReloadKeymap | Action::OpenKeymapFile => "azcode-category-preferences",
            Action::Run(_)
            | Action::ShowCompile
            | Action::RepeatTask
            | Action::StopRun
            | Action::FirstError
            | Action::PreviousError
            | Action::NextError => "azcode-category-compile",
        }
    }

    /// Its keys (`Mod` is Cmd on macOS, Ctrl elsewhere; a space between
    /// the two keys of a chord); "" for none.
    #[must_use]
    pub fn keys(self) -> &'static str {
        match self {
            Action::OpenFolder => "Mod+K Mod+O",
            Action::Save => "Mod+S",
            Action::CloseEditor => "Mod+W",
            Action::Undo => "Mod+Z",
            Action::Redo => "Mod+Shift+Z",
            Action::Find => "Mod+F",
            Action::Replace => "Mod+H",
            Action::FindInFiles => "Mod+Shift+F",
            Action::CommandPalette => "Mod+Shift+P",
            Action::ShowExplorer => "Mod+Shift+E",
            Action::ShowSourceControl => "Mod+Shift+G",
            Action::ShowRun => "Mod+Shift+D",
            Action::ShowProblems => "Mod+Shift+M",
            Action::ShowOutput => "Mod+Shift+U",
            Action::ToggleSideBar => "Mod+B",
            Action::ToggleTerminal => "Ctrl+`",
            Action::QuickOpen => "Mod+P",
            Action::GoToLine => "Mod+G",
            Action::NewTerminal => "Ctrl+Shift+`",
            Action::Settings => "Mod+,",
            Action::KeyboardShortcuts => "F1",
            Action::Nav(NavCommand::GoToDefinition) => "F12",
            Action::Nav(NavCommand::FindUsages) => "Shift+F12",
            Action::Nav(NavCommand::GoToSymbolInFile) => "Mod+Shift+O",
            Action::Nav(NavCommand::GoToSymbol) => "Mod+T",
            Action::Nav(NavCommand::NavigateBack) => "Ctrl+-",
            Action::Nav(NavCommand::CompleteWord) => "Alt+/",
            // A Mac's Ctrl+Space is the system's input source switch: the Mac shows AppKit's completion key. Ctrl+Space still
            // completes there, for a Mac that has freed it.
            Action::Nav(NavCommand::Complete) => {
                if cfg!(target_os = "macos") {
                    "Alt+Escape"
                } else {
                    "Ctrl+Space"
                }
            }
            Action::Nav(NavCommand::ShowHover) => "Mod+K Mod+I",
            Action::Nav(NavCommand::ItemStart | NavCommand::ItemEnd | NavCommand::TestAtCaret | NavCommand::TestPackage) => "",
            Action::Pane(PaneCommand::SplitRight) => "Mod+\\",
            Action::Pane(_) | Action::Repo(_) => "",
            Action::OpenFile
            | Action::OpenSample
            | Action::CloseFolder
            | Action::KillTerminal
            | Action::RefreshExplorer
            | Action::CollapseFolders
            | Action::About
            | Action::Text(_)
            | Action::SetMark
            | Action::ExchangeMark
            | Action::CopyRegion
            | Action::KillRegion
            | Action::RevertFile
            | Action::UseKeymap(_)
            | Action::ReloadKeymap
            | Action::OpenKeymapFile
            | Action::Run(_)
            | Action::ShowCompile
            | Action::RepeatTask
            | Action::StopRun
            | Action::SwitchBuffer
            | Action::FirstError
            | Action::PreviousError
            | Action::NextError
            | Action::RepeatCommand => "",
            Action::FormatFile => "Shift+Alt+F",
        }
    }

    /// Its name on stdout (`AZCODE_COMMAND toggle-terminal`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Action::OpenFolder => "open-folder",
            Action::OpenFile => "open-file",
            Action::OpenSample => "open-sample",
            Action::Save => "save",
            Action::CloseEditor => "close-editor",
            Action::CloseFolder => "close-folder",
            Action::Undo => "undo",
            Action::Redo => "redo",
            Action::Find => "find",
            Action::Replace => "replace",
            Action::FindInFiles => "find-in-files",
            Action::CommandPalette => "command-palette",
            Action::ShowExplorer => "show-explorer",
            Action::ShowSourceControl => "show-source-control",
            Action::ShowRun => "show-run",
            Action::ShowProblems => "show-problems",
            Action::ShowOutput => "show-output",
            Action::ToggleSideBar => "toggle-side-bar",
            Action::ToggleTerminal => "toggle-terminal",
            Action::QuickOpen => "quick-open",
            Action::GoToLine => "go-to-line",
            Action::NewTerminal => "new-terminal",
            Action::KillTerminal => "kill-terminal",
            Action::RefreshExplorer => "refresh-explorer",
            Action::CollapseFolders => "collapse-folders",
            Action::Settings => "settings",
            Action::KeyboardShortcuts => "keyboard-shortcuts",
            Action::About => "about",
            Action::Text(command) => command.name(),
            Action::SetMark => "set-mark",
            Action::ExchangeMark => "exchange-mark",
            Action::CopyRegion => "copy",
            Action::KillRegion => "kill-region",
            Action::RevertFile => "revert-file",
            Action::UseKeymap(Preset::Standard) => "use-keymap-standard",
            Action::UseKeymap(Preset::Emacs) => "use-keymap-emacs",
            Action::ReloadKeymap => "reload-keymap",
            Action::OpenKeymapFile => "open-keymap-file",
            Action::Run(tool) => tool.name(),
            Action::ShowCompile => "show-compile",
            Action::RepeatTask => "repeat-last-task",
            Action::SwitchBuffer => "switch-buffer",
            Action::FormatFile => "format-file",
            Action::StopRun => "stop-run",
            Action::FirstError => "first-error",
            Action::PreviousError => "previous-error",
            Action::NextError => "next-error",
            Action::Nav(command) => command.name(),
            Action::RepeatCommand => "repeat-last-command",
            Action::Pane(command) => command.name(),
            Action::Repo(command) => command.name(),
        }
    }

    /// Its icon in the palette.
    #[must_use]
    pub fn icon(self) -> &'static str {
        match self {
            Action::OpenFolder | Action::OpenSample => "folder_open",
            Action::OpenFile => "file_open",
            Action::Save => "save",
            Action::CloseEditor | Action::CloseFolder => "close",
            Action::Undo => "undo",
            Action::Redo => "redo",
            Action::Find | Action::Replace | Action::FindInFiles => "search",
            Action::CommandPalette => "keyboard",
            Action::ShowExplorer => "content_copy",
            Action::ShowSourceControl => "call_split",
            Action::ShowRun => "play_arrow",
            Action::ShowProblems => "error_outline",
            Action::ShowOutput => "article",
            Action::ToggleSideBar => "view_sidebar",
            Action::ToggleTerminal | Action::NewTerminal => "terminal",
            Action::KillTerminal => "delete",
            Action::QuickOpen => "description",
            Action::GoToLine => "format_list_numbered",
            Action::RefreshExplorer => "refresh",
            Action::CollapseFolders => "unfold_less",
            Action::Settings => "settings",
            Action::KeyboardShortcuts => "keyboard",
            Action::About => "info",
            Action::Text(_) => "edit",
            Action::SetMark | Action::ExchangeMark => "bookmark",
            Action::CopyRegion => "content_copy",
            Action::KillRegion => "content_cut",
            Action::RevertFile => "refresh",
            Action::UseKeymap(_) | Action::ReloadKeymap => "keyboard",
            Action::OpenKeymapFile => "file_open",
            Action::Run(_) | Action::ShowCompile => "build",
            Action::RepeatTask | Action::RepeatCommand => "replay",
            Action::SwitchBuffer => "tab",
            Action::FormatFile => "format_align_left",
            Action::StopRun => "stop",
            Action::FirstError => "first_page",
            Action::PreviousError => "navigate_before",
            Action::NextError => "navigate_next",
            Action::Nav(command) => command.icon(),
            Action::Pane(command) => command.icon(),
            Action::Repo(command) => command.icon(),
        }
    }

    /// Its keys as the window shows them now: the standard ones, or what the keymap in force binds
    /// (`Ctrl+X`, a chord with a space between); "" for none.
    #[must_use]
    pub fn keys_in(self, st: &AppState) -> String {
        match st.keymap.preset() {
            Preset::Standard => {
                let bound = st.keymap.keys_of(self.name());
                if bound.is_empty() {
                    self.keys().to_string()
                } else {
                    bound
                }
            }
            Preset::Emacs => st.keymap.keys_of(self.name()),
        }
    }
}

/// The words of a tool: a key of the resources.
fn tool_label(tool: Tool) -> &'static str {
    match tool {
        Tool::CargoCheck => "azcode-tool-cargo-check",
        Tool::CargoBuild => "azcode-tool-cargo-build",
        Tool::CargoRun => "azcode-tool-cargo-run",
        Tool::CargoTest => "azcode-tool-cargo-test",
        Tool::CargoClippy => "azcode-tool-cargo-clippy",
        Tool::CargoFmt => "azcode-tool-cargo-fmt",
        Tool::CargoBench => "azcode-tool-cargo-bench",
        Tool::CargoDoc => "azcode-tool-cargo-doc",
        Tool::CargoClean => "azcode-tool-cargo-clean",
        Tool::CargoUpdate => "azcode-tool-cargo-update",
        Tool::GoBuild => "azcode-tool-go-build",
        Tool::GoVet => "azcode-tool-go-vet",
        Tool::GoTest => "azcode-tool-go-test",
        Tool::GoRun => "azcode-tool-go-run",
        Tool::GoLint => "azcode-tool-go-lint",
        Tool::GoFmt => "azcode-tool-go-fmt",
    }
}

/// The words of a text command: a key of the resources.
fn text_label(command: TextCommand) -> &'static str {
    match command {
        TextCommand::CharLeft => "azcode-text-char-left",
        TextCommand::CharRight => "azcode-text-char-right",
        TextCommand::LineUp => "azcode-text-line-up",
        TextCommand::LineDown => "azcode-text-line-down",
        TextCommand::LineStart => "azcode-text-line-start",
        TextCommand::LineEnd => "azcode-text-line-end",
        TextCommand::BufferStart => "azcode-text-buffer-start",
        TextCommand::BufferEnd => "azcode-text-buffer-end",
        TextCommand::BlankLineUp => "azcode-text-blank-line-up",
        TextCommand::BlankLineDown => "azcode-text-blank-line-down",
        TextCommand::WordLeft => "azcode-text-word-left",
        TextCommand::WordRight => "azcode-text-word-right",
        TextCommand::SelectLine => "azcode-text-select-line",
        TextCommand::SelectAll => "azcode-text-select-all",
        TextCommand::DuplicateLine => "azcode-text-duplicate-line",
        TextCommand::KillWord => "azcode-text-kill-word",
        TextCommand::KillWordBack => "azcode-text-kill-word-back",
        TextCommand::KillLine => "azcode-text-kill-line",
        TextCommand::UpcaseWord => "azcode-text-upcase-word",
        TextCommand::DowncaseWord => "azcode-text-downcase-word",
        TextCommand::CapitalizeWord => "azcode-text-capitalize-word",
        TextCommand::MoveLineUp => "azcode-text-move-line-up",
        TextCommand::MoveLineDown => "azcode-text-move-line-down",
        TextCommand::ToggleComment => "azcode-text-toggle-comment",
        TextCommand::FillParagraph => "azcode-text-fill-paragraph",
        TextCommand::Reindent => "azcode-text-reindent",
    }
}

/// Runs `action` (from the menu, the palette or a key).
pub fn run(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, action: Action) {
    // Repeat Last Command runs what ran last; every other command (but the palette) is the one to repeat next.
    let action = if action == Action::RepeatCommand {
        match st.last_action {
            Some(last) => last,
            None => {
                st.notice = azul_appkit::l10n::t_args("azcode-nothing-to-repeat", &[]);
                return;
            }
        }
    } else {
        action
    };
    if action != Action::CommandPalette {
        st.last_action = Some(action);
    }
    let has_file = st.tabs.active().is_some();
    // Any command puts the popup away; the one that opens it opens it again below.
    st.popup.dismiss();
    // The editor is not in front while the Repository page is: Close Editor closes the page, and what acts on the file
    // behind it waits (a key must not change a file nobody sees).
    if repo::visible(st) {
        if action == Action::CloseEditor {
            st.repo.shown = false;
            return;
        }
        if acts_on_file(action) {
            return;
        }
    }
    match action {
        Action::OpenFolder => commands::ask_folder(app),
        Action::OpenFile => commands::ask_file(app),
        Action::OpenSample => commands::open_sample(st, info, app),
        Action::Save => commands::save(st, info, app),
        Action::CloseEditor => commands::close_tab(st),
        Action::CloseFolder => commands::close_folder(st),
        Action::Undo | Action::Redo => {
            if let Some(doc) = st.tabs.active_mut() {
                doc.undo_redo(action == Action::Redo);
            }
            if st.find.open {
                st.refresh_find();
            }
        }
        Action::Find if has_file => commands::open_find(st, info, false),
        Action::Replace if has_file => commands::open_find(st, info, true),
        Action::Find | Action::Replace => {}
        Action::FindInFiles => commands::show_search(st, info),
        Action::CommandPalette => {
            st.palette = Some(Palette {
                kind: PaletteKind::Commands,
                query: String::new(),
            });
            commands::focus_soon(info, crate::ids::COMMAND_PALETTE.as_str());
        }
        Action::ShowExplorer => commands::show_side(st, Side::Explorer),
        Action::ShowSourceControl => {
            commands::show_side(st, Side::Git);
            commands::refresh_git(st, info, app);
        }
        Action::ShowRun => commands::show_side(st, Side::Run),
        Action::ShowProblems => panel::toggle_tab(st, info, app, PanelTab::Problems),
        Action::ShowOutput => panel::toggle_tab(st, info, app, PanelTab::Output),
        Action::ToggleSideBar => st.side_visible = !st.side_visible,
        Action::ToggleTerminal => terminal::toggle(st, info, app),
        Action::QuickOpen => commands::quick_open(st, info, app),
        Action::GoToLine if has_file => {
            st.goto = Some(String::new());
            commands::focus_soon(info, crate::ids::GOTO_INPUT.as_str());
        }
        Action::GoToLine => {}
        Action::NewTerminal => terminal::new_terminal(st, info, app),
        Action::KillTerminal => terminal::kill_terminal(st, info),
        Action::RefreshExplorer => commands::refresh_explorer(st, info, app),
        Action::CollapseFolders => {
            if let Some(w) = st.workspace.as_mut() {
                w.collapse_all();
            }
        }
        Action::Settings => kit::open_settings(&st.kit, None),
        Action::KeyboardShortcuts => kit::open_settings(&st.kit, Some("Shortcuts")),
        Action::About => kit::open_settings(&st.kit, Some("About")),
        Action::Text(command) => commands::run_text(st, info, command),
        Action::SetMark => commands::set_mark(st),
        Action::ExchangeMark => commands::exchange_mark(st),
        Action::CopyRegion => commands::copy_region(st, info),
        Action::KillRegion => commands::kill_region(st, info),
        Action::RevertFile => commands::revert_file(st, info, app),
        Action::UseKeymap(preset) => commands::use_keymap(st, info, preset),
        Action::ReloadKeymap => commands::reload_keymap(st),
        Action::OpenKeymapFile => commands::open_keymap_file(st, info, app),
        Action::Run(tool) => commands::run_tool(st, info, app, tool),
        Action::ShowCompile => panel::toggle_tab(st, info, app, PanelTab::Compile),
        Action::RepeatTask => commands::repeat_task(st, info, app),
        Action::SwitchBuffer => commands::switch_buffer(st, info),
        Action::FormatFile => commands::format_file(st, info, app),
        Action::StopRun => st.compile.stop(),
        Action::FirstError => commands::walk_places(st, info, app, Walk::First),
        Action::PreviousError => commands::walk_places(st, info, app, Walk::Previous),
        Action::NextError => commands::walk_places(st, info, app, Walk::Next),
        Action::Nav(command) => navigate::run(st, info, app, command),
        Action::Pane(command) => commands::run_pane(st, info, app, command),
        Action::Repo(command) => repo::run(st, info, app, command),
        Action::RepeatCommand => {}
    }
}

/// Whether `action` changes or reads the file in front (the editor's own commands).
fn acts_on_file(action: Action) -> bool {
    match action {
        Action::Undo
        | Action::Redo
        | Action::Find
        | Action::Replace
        | Action::GoToLine
        | Action::Text(_)
        | Action::SetMark
        | Action::ExchangeMark
        | Action::CopyRegion
        | Action::KillRegion
        | Action::FormatFile
        | Action::RevertFile
        | Action::Pane(_) => true,
        Action::Nav(command) => command.needs_file(),
        _ => false,
    }
}

/// The commands the palette lists now (a command that has nothing to act
/// on - Close Folder without a folder - is left out).
#[must_use]
pub fn available(st: &AppState) -> Vec<Action> {
    // The editor's own commands wait while the Repository page is in front.
    let has_file = st.tabs.active().is_some() && !repo::visible(st);
    let has_folder = st.workspace.is_some();
    let has_shell = !st.panel.terminals.is_empty();
    ACTIONS
        .iter()
        .copied()
        .chain(extras())
        .filter(|a| match a {
            Action::CloseEditor
            | Action::Undo
            | Action::Redo
            | Action::Find
            | Action::Replace
            | Action::GoToLine
            | Action::Text(_)
            | Action::SetMark
            | Action::ExchangeMark
            | Action::CopyRegion
            | Action::KillRegion
            | Action::FormatFile
            | Action::RevertFile => has_file,
            Action::CloseFolder
            | Action::QuickOpen
            | Action::RefreshExplorer
            | Action::CollapseFolders => has_folder,
            Action::KillTerminal => has_shell,
            Action::CommandPalette => false,
            Action::UseKeymap(preset) => *preset != st.keymap.preset(),
            Action::Run(_) => has_folder || has_file,
            Action::StopRun => st.compile.running(),
            Action::RepeatTask => st.compile.last.is_some(),
            Action::SwitchBuffer => !st.tabs.docs.is_empty(),
            Action::Nav(command) => has_file || !command.needs_file(),
            Action::Pane(command) => has_file || !command.needs_file(),
            Action::Repo(RepoCommand::Hide | RepoCommand::Reload) => repo::visible(st),
            Action::RepeatCommand => st.last_action.is_some(),
            _ => true,
        })
        .collect()
}

#[cfg(test)]
#[path = "actions_test.rs"]
mod tests;

#[cfg(test)]
#[path = "actions_keys_test.rs"]
mod keys_tests;

#[cfg(test)]
#[path = "actions_repeat_test.rs"]
mod repeat_tests;
