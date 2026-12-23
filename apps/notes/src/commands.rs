//! The commands of the bar: what a `/` line runs. One static table, [`COMMANDS`]: the name typed after the
//! slash, an icon, a title, the keys and what the command takes. Every row runs an [`Action`], the same
//! one the ribbon's button, the menu's item and the phone's sheet run, so the ways cannot drift apart.
//!
//! The table holds the numbers of [`id`] as the commands' `action`. [`action_of`] turns a number and the
//! words after the name into the action, or says in a key of the resources what is wrong with them. Which
//! commands cannot run now is [`needs_page`], [`needs_trashed_page`] and [`needs_notebook`]: the bar lists
//! them dimmed with the reason.

use azul_appkit::{
    command_bar::{Args, Command},
    flow::Quick,
};

use crate::{
    actions::Action,
    model::{self, Library, Scope, SortKey},
};

/// The numbers the table runs. They are the app's own: the kit reserves the highest ones.
pub(crate) mod id {
    pub const NEW_PAGE: usize = 1;
    pub const NEW_NOTEBOOK: usize = 2;
    pub const PIN: usize = 3;
    pub const HISTORY: usize = 4;
    pub const TRASH: usize = 5;
    pub const RESTORE: usize = 6;
    pub const DELETE_FOREVER: usize = 7;
    pub const MOVE: usize = 8;
    pub const OPEN: usize = 9;
    pub const EXPORT_PDF: usize = 10;
    pub const EXPORT_MARKDOWN: usize = 11;
    pub const EXPORT_TEXT: usize = 12;
    pub const IMPORT: usize = 13;
    pub const SHOW: usize = 14;
    pub const RENAME_NOTEBOOK: usize = 15;
    pub const TRASH_NOTEBOOK: usize = 16;
    pub const SETTINGS: usize = 17;
    pub const ABOUT: usize = 18;
    pub const THEME: usize = 19;
    pub const MODE: usize = 20;
    pub const SORT: usize = 21;
    pub const LINK: usize = 44;
    pub const SHARE: usize = 45;
}

/// The commands of AzNotes and the kit's tools of a text, in the order the bar lists an empty `/`.
pub(crate) static COMMANDS: [Command; 41] = [
    Command::new("new page", id::NEW_PAGE).icon("note_add").title("aznotes-new-page").keys("Mod+N"),
    Command::new("new notebook", id::NEW_NOTEBOOK).icon("create_new_folder").title("aznotes-new-notebook"),
    Command::new("open", id::OPEN)
        .icon("description")
        .title("aznotes-cmd-open")
        .keywords(&["page", "go"])
        .args(Args::Required("<page>")),
    Command::new("show", id::SHOW)
        .icon("folder")
        .title("aznotes-cmd-show")
        .keywords(&["notebook", "section", "tag"])
        .args(Args::Required("<all | pinned | trash | notebook | #tag>")),
    Command::new("pin", id::PIN).icon("push_pin").title("aznotes-pin-page").keys("Mod+Shift+P"),
    Command::new("move", id::MOVE).icon("drive_file_move").title("aznotes-move-page").args(Args::Required("<notebook>")),
    Command::new("share", id::SHARE).icon("group_add").title("azshare-title"),
    Command::new("history", id::HISTORY).icon("history").title("aznotes-version-history").keys("Mod+Shift+H"),
    Command::new("trash", id::TRASH).icon("delete").title("aznotes-move-to-trash"),
    Command::new("restore", id::RESTORE).icon("restore_from_trash").title("aznotes-restore"),
    Command::new("delete forever", id::DELETE_FOREVER).icon("delete_forever").title("aznotes-delete-forever"),
    Command::new("rename notebook", id::RENAME_NOTEBOOK).icon("drive_file_rename_outline").title("aznotes-rename-notebook"),
    Command::new("trash notebook", id::TRASH_NOTEBOOK).icon("delete").title("aznotes-trash-notebook"),
    Command::new("export pdf", id::EXPORT_PDF).icon("picture_as_pdf").title("aznotes-export-pdf"),
    Command::new("export markdown", id::EXPORT_MARKDOWN).icon("file_download").title("aznotes-export-markdown"),
    Command::new("export text", id::EXPORT_TEXT).icon("description").title("aznotes-export-text"),
    Command::new("import", id::IMPORT).icon("file_open").title("aznotes-open-file").keywords(&["open file"]),
    Quick::Bold.command(),
    Quick::Italic.command(),
    Quick::Underline.command(),
    Quick::Strike.command(),
    Quick::Code.command(),
    Quick::Heading1.command(),
    Quick::Heading2.command(),
    Quick::Heading3.command(),
    Quick::Bullets.command(),
    Quick::Numbers.command(),
    Quick::Checklist.command(),
    Quick::Quote.command(),
    Quick::CodeBlock.command(),
    Quick::Rule.command(),
    Quick::Indent.command(),
    Quick::Outdent.command(),
    Command::new("link", id::LINK).icon("link").title("aznotes-link").keys("Mod+Shift+K"),
    Quick::Undo.command(),
    Quick::Redo.command(),
    Command::new("sort", id::SORT)
        .icon("sort_by_alpha")
        .title("aznotes-cmd-sort")
        .args(Args::Choice(&["modified", "created", "title"])),
    Command::new("theme", id::THEME).icon("palette").title("aznotes-cmd-theme").args(Args::Choice(&["flat", "flora"])),
    Command::new("mode", id::MODE).icon("contrast").title("aznotes-cmd-mode").args(Args::Choice(&["light", "dark", "system"])),
    Command::new("settings", id::SETTINGS).icon("settings").title("aznotes-settings").keys("Mod+,"),
    Command::new("about", id::ABOUT).icon("info").title("aznotes-about-aznotes"),
];

/// Whether the command needs a page in the main view.
#[must_use]
pub(crate) fn needs_page(action: usize) -> bool {
    Quick::of_command(action).is_some() || matches!(
        action,
        id::PIN
            | id::HISTORY
            | id::SHARE
            | id::TRASH
            | id::MOVE
            | id::EXPORT_PDF
            | id::EXPORT_MARKDOWN
            | id::EXPORT_TEXT
            | id::LINK
    )
}

/// Whether the command needs the open page to be in the Trash.
#[must_use]
pub(crate) fn needs_trashed_page(action: usize) -> bool {
    matches!(action, id::RESTORE | id::DELETE_FOREVER)
}

/// Whether the command needs the section that is shown to be a notebook.
#[must_use]
pub(crate) fn needs_notebook(action: usize) -> bool {
    matches!(action, id::RENAME_NOTEBOOK | id::TRASH_NOTEBOOK)
}

/// The notebook `words` name: its whole path, or the name of one notebook (the first by path), in any case.
#[must_use]
pub(crate) fn find_notebook(library: &Library, words: &str) -> Option<String> {
    let wanted = words.trim().trim_matches('/').to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    let paths = library.notebook_paths();
    paths
        .iter()
        .find(|p| p.to_lowercase() == wanted)
        .or_else(|| paths.iter().find(|p| model::notebook_name(p).to_lowercase() == wanted))
        .cloned()
}

/// The id of the page `words` name: a title that is exactly them, else one that starts with them, else one
/// that holds them (any case, pages in the Trash left out); the first one of the library's order.
#[must_use]
pub(crate) fn find_page(library: &Library, words: &str) -> Option<String> {
    let wanted = words.trim().to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    let titles: Vec<(&str, String)> = library
        .notes
        .iter()
        .filter(|n| !n.is_trashed())
        .map(|n| (n.id.as_str(), n.display_title().to_lowercase()))
        .collect();
    let by = |test: &dyn Fn(&str) -> bool| titles.iter().find(|(_, title)| test(title)).map(|(id, _)| (*id).to_string());
    by(&|title| title == wanted)
        .or_else(|| by(&|title| title.starts_with(&wanted)))
        .or_else(|| by(&|title| title.contains(&wanted)))
}

/// The section `words` name: `all`, `pinned`, `trash`, `#tag`, or a notebook.
#[must_use]
pub(crate) fn find_section(library: &Library, words: &str) -> Option<Scope> {
    let wanted = words.trim();
    match wanted.to_lowercase().as_str() {
        "all" => Some(Scope::All),
        "pinned" => Some(Scope::Pinned),
        "trash" => Some(Scope::Trash),
        _ => match wanted.strip_prefix('#') {
            Some(tag) => library.tags().into_iter().map(|(name, _)| name).find(|name| name.eq_ignore_ascii_case(tag)).map(Scope::Tag),
            None => find_notebook(library, wanted).map(Scope::Notebook),
        },
    }
}

/// The action a command runs: its number from the table, the words after its name and the library the
/// words are looked up in. The key of the resources that says what is wrong when they name nothing.
///
/// # Errors
/// The key of the sentence that names the problem: no such notebook, page, section or level.
pub(crate) fn action_of(command: usize, words: &str, library: &Library, shown: &Scope) -> Result<Action, &'static str> {
    if let Some(tool) = Quick::of_command(command) {
        return Ok(Action::Tool(tool));
    }
    let words = words.trim();
    Ok(match command {
        id::NEW_PAGE => Action::NewPage,
        id::NEW_NOTEBOOK => Action::NewNotebook,
        id::PIN => Action::Pin,
        id::HISTORY => Action::History,
        id::SHARE => Action::Share,
        id::TRASH => Action::Trash,
        id::RESTORE => Action::Restore,
        id::DELETE_FOREVER => Action::DeleteForever,
        id::MOVE => Action::MoveTo(find_notebook(library, words).ok_or("aznotes-cmd-no-notebook")?),
        id::OPEN => Action::Open(find_page(library, words).ok_or("aznotes-cmd-no-page")?),
        id::SHOW => Action::ShowScope(find_section(library, words).ok_or("aznotes-cmd-no-section")?),
        id::RENAME_NOTEBOOK | id::TRASH_NOTEBOOK => {
            let Scope::Notebook(path) = shown else {
                return Err("aznotes-cmd-needs-notebook");
            };
            if command == id::RENAME_NOTEBOOK {
                Action::RenameNotebook(path.clone())
            } else {
                Action::TrashNotebook(path.clone())
            }
        }
        id::EXPORT_PDF => Action::ExportPdf,
        id::EXPORT_MARKDOWN => Action::ExportMarkdown,
        id::EXPORT_TEXT => Action::ExportText,
        id::IMPORT => Action::OpenFile,
        id::SETTINGS => Action::Settings,
        id::ABOUT => Action::About,
        id::LINK => Action::Link,
        id::SORT => Action::Sort(match words {
            "created" => SortKey::Created,
            "title" => SortKey::Title,
            "modified" | "" => SortKey::Modified,
            _ => return Err("aznotes-cmd-sort-key"),
        }),
        id::THEME => match words {
            "flat" => Action::SetTheme("flat"),
            "flora" | "" => Action::SetTheme("flora"),
            _ => return Err("aznotes-cmd-theme-name"),
        },
        id::MODE => match words {
            "light" => Action::SetMode("light"),
            "dark" => Action::SetMode("dark"),
            "system" | "" => Action::SetMode("system"),
            _ => return Err("aznotes-cmd-mode-name"),
        },
        _ => return Err("aznotes-cmd-unknown"),
    })
}

#[cfg(test)]
#[path = "commands_test.rs"]
mod commands_test;
