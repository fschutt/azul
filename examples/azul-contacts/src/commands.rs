//! The commands of the bar: what a `/` line runs. One static table, [`BAR`]: the name typed after the
//! slash, an icon, a title, the keys and what the command takes. Every row runs an [`Action`], the one
//! the ribbon's button, the menu's row, the sheet's row and the keys run, so the ways cannot drift apart.
//!
//! [`action_of`] turns a row's number and the words after its name into the action. Which commands cannot
//! run now is [`needs_contact`]: the bar lists them dimmed with the reason.

use azul_appkit::command_bar::{Args, Command as Row};
use azul_contacts_core::book::SortBy;

use crate::actions::Action;

/// The numbers the table runs. They are the app's own: the kit reserves the highest ones.
pub(crate) mod id {
    pub const NEW: usize = 1;
    pub const EDIT: usize = 2;
    pub const FAVORITE: usize = 3;
    pub const CALL: usize = 4;
    pub const MAIL: usize = 5;
    pub const SHARE: usize = 6;
    pub const COPY_VCARD: usize = 7;
    pub const EXPORT_CONTACT: usize = 8;
    pub const EXPORT_LIST: usize = 9;
    pub const PRINT_CONTACT: usize = 10;
    pub const PRINT_LIST: usize = 11;
    pub const DELETE: usize = 12;
    pub const IMPORT: usize = 13;
    pub const DUPLICATES: usize = 14;
    pub const SORT: usize = 15;
    pub const PREVIEW: usize = 16;
    pub const SIDEBAR: usize = 17;
    pub const ALL: usize = 18;
    pub const SETTINGS: usize = 19;
    pub const ABOUT: usize = 20;
    pub const CLOSE: usize = 21;
}

/// The commands of AzContacts, in the order the bar lists an empty `/`.
pub(crate) static BAR: [Row; 21] = [
    Row::new("new contact", id::NEW).icon("person_add").title("azcontacts-new-contact").keys("Mod+N"),
    Row::new("edit", id::EDIT).icon("edit").title("azcontacts-edit").keys("Mod+E"),
    Row::new("favorite", id::FAVORITE).icon("star").title("azcontacts-favourite").keywords(&["star", "favourite"]),
    Row::new("call", id::CALL).icon("call").title("azcontacts-bar-call").args(Args::Optional("<number>")),
    Row::new("mail", id::MAIL).icon("mail").title("azcontacts-mail").keywords(&["email"]).args(Args::Optional("<address>")),
    Row::new("share", id::SHARE).icon("share").title("azcontacts-bar-share"),
    Row::new("copy vcard", id::COPY_VCARD).icon("content_copy").title("azcontacts-copy-vcard"),
    Row::new("export contact", id::EXPORT_CONTACT).icon("file_download").title("azcontacts-bar-export-contact"),
    Row::new("export list", id::EXPORT_LIST).icon("file_download").title("azcontacts-bar-export-list"),
    Row::new("print contact", id::PRINT_CONTACT).icon("print").title("azcontacts-bar-print-contact"),
    Row::new("print list", id::PRINT_LIST).icon("print").title("azcontacts-bar-print-list"),
    Row::new("delete", id::DELETE).icon("delete").title("azcontacts-delete"),
    Row::new("import", id::IMPORT).icon("file_upload").title("azcontacts-import-contacts").keys("Mod+I"),
    Row::new("duplicates", id::DUPLICATES).icon("merge").title("azcontacts-merge-contacts").keys("Mod+D").keywords(&["merge"]),
    Row::new("sort", id::SORT).icon("sort_by_alpha").title("azcontacts-bar-sort").args(Args::Choice(&["first", "last"])),
    Row::new("preview", id::PREVIEW).icon("chrome_reader_mode").title("azcontacts-bar-preview"),
    Row::new("sidebar", id::SIDEBAR).icon("view_sidebar").title("azcontacts-bar-sidebar"),
    Row::new("all", id::ALL).icon("people").title("azcontacts-all-contacts"),
    Row::new("settings", id::SETTINGS).icon("settings").title("azcontacts-settings").keys("Mod+,"),
    Row::new("about", id::ABOUT).icon("info").title("azcontacts-about"),
    Row::new("close", id::CLOSE).icon("close").title("azcontacts-close").aliases(&["quit"]),
];

/// Whether the command acts on the selected contact and waits while none is selected.
#[must_use]
pub(crate) fn needs_contact(action: usize) -> bool {
    matches!(
        action,
        id::EDIT
            | id::FAVORITE
            | id::CALL
            | id::MAIL
            | id::SHARE
            | id::COPY_VCARD
            | id::EXPORT_CONTACT
            | id::PRINT_CONTACT
            | id::DELETE
    )
}

/// The place `words` name in a contact's list of numbers or addresses: nothing is the first, `2` the second.
fn place(words: &str) -> Result<usize, &'static str> {
    let words = words.trim();
    if words.is_empty() {
        return Ok(0);
    }
    match words.parse::<usize>() {
        Ok(n) if n >= 1 => Ok(n - 1),
        _ => Err("azcontacts-bar-number"),
    }
}

/// The action a row runs for the words after its name.
///
/// # Errors
/// The key of the sentence that names the problem: a number or a word the row does not take.
pub(crate) fn action_of(command: usize, words: &str) -> Result<Action, &'static str> {
    let words = words.trim().to_lowercase();
    Ok(match command {
        id::NEW => Action::New,
        id::EDIT => Action::Edit,
        id::FAVORITE => Action::ToggleFavourite,
        id::CALL => Action::Call(place(&words)?),
        id::MAIL => Action::Mail(place(&words)?),
        id::SHARE => Action::Share,
        id::COPY_VCARD => Action::CopyVcard,
        id::EXPORT_CONTACT => Action::ExportContact,
        id::EXPORT_LIST => Action::ExportList,
        id::PRINT_CONTACT => Action::PrintContact,
        id::PRINT_LIST => Action::PrintList,
        id::DELETE => Action::Delete,
        id::IMPORT => Action::Import,
        id::DUPLICATES => Action::Duplicates,
        id::SORT => Action::Sort(match words.as_str() {
            "first" | "" => SortBy::First,
            "last" => SortBy::Last,
            _ => return Err("azcontacts-bar-sort-word"),
        }),
        id::PREVIEW => Action::TogglePreview,
        id::SIDEBAR => Action::ToggleSidebar,
        id::ALL => Action::ShowAll,
        id::SETTINGS => Action::Settings,
        id::ABOUT => Action::About,
        id::CLOSE => Action::CloseWindow,
        _ => return Err("azcontacts-bar-unknown"),
    })
}

#[cfg(test)]
#[path = "commands_test.rs"]
mod commands_test;
