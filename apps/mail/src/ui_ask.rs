//! The questions the folder commands ask before they change the server: "Delete the folder?", "Delete
//! all?" (a confirmation, as Outlook asks) and a name for New Folder and Rename. Each is a dialog over
//! the main window while `MailApp::ask` holds it. The answer starts the action (`imap_actions.rs`), on a
//! thread; the dialogs themselves are plain state, tested without a window.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, ModalOnCloseCallbackType, StandardDialogOnEventCallbackType,
        TextInputOnTextInputCallbackType,
    },
    prelude::*,
    widgets::{
        Button, ButtonType, MessageBox, MessageBoxKind, Modal, ModalState, OnTextInputReturn,
        StandardDialogEvent, StandardDialogEventKind, TextInput, TextInputState, TextInputValid,
    },
};
use azul_appkit::l10n::{label, t, t_args, Arg};

use crate::{
    folders::Role,
    imap_actions::{self, ImapAction},
    listing,
    ui_fraud::{self, FileWish},
    ui_main, with_app, MailApp,
};

/// What the window asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ask {
    /// "Delete the folder and its mail on the server?"
    DeleteFolder { folder: String, display: String },
    /// "Delete all messages of the folder?": into the Trash, or for good inside the Trash.
    DeleteAll {
        folder: String,
        display: String,
        uids: Vec<u32>,
        in_trash: bool,
    },
    /// "Delete the chosen messages for good?" (Delete in the Trash).
    DeleteForGood { folder: String, uids: Vec<u32> },
    /// "Open this address?" before a link that hides where it goes, or of a mail that may be a fraud.
    Link { href: String, question: crate::phish::Question },
    /// "Open this file?" before an attachment that asks for a password or is a program.
    File { index: usize, wish: FileWish, file: String, sign: crate::phish::FileSign },
    /// A name for a new folder (`rename`: `None`) or for the folder `rename` (its local key).
    Name { rename: Option<String>, text: String },
}

/// Why a folder command cannot start: the sentence for the status bar.
fn refused(s: &MailApp, needs_folder: bool) -> Option<String> {
    if s.current_account().is_none_or(crate::account::Account::is_azlin) {
        return Some(t(ui_main::READ_ONLY));
    }
    if needs_folder && s.folder.as_deref().is_none_or(|f| f == listing::OUTBOX_KEY) {
        return Some(t("azmail-notice-select-folder-first"));
    }
    None
}

/// The shown folder's name as the window says it.
fn shown_name(s: &MailApp) -> (String, String) {
    let key = s.folder.clone().unwrap_or_default();
    let display = s
        .current
        .and_then(|i| s.folders.get(i))
        .and_then(|list| list.iter().find(|f| f.key == key))
        .map_or_else(|| key.clone(), listing::label_of);
    (key, display)
}

/// Folder > New Folder.
pub(crate) fn new_folder(s: &mut MailApp) {
    match refused(s, false) {
        Some(why) => s.notice = why,
        None => {
            s.ask = Some(Ask::Name {
                rename: None,
                text: String::new(),
            });
        }
    }
}

/// Folder > Rename Folder: the shown folder, its name in the box. A folder that has a task (Inbox, Sent,
/// ...) keeps its name.
pub(crate) fn rename_folder(s: &mut MailApp) {
    if let Some(why) = refused(s, true) {
        s.notice = why;
        return;
    }
    let (key, display) = shown_name(s);
    if Role::of_key(&key) != Role::Other {
        s.notice = t("azmail-notice-folder-has-a-task");
        return;
    }
    s.ask = Some(Ask::Name {
        rename: Some(key),
        text: display,
    });
}

/// Folder > Delete Folder: asks first.
pub(crate) fn delete_folder(s: &mut MailApp) {
    if let Some(why) = refused(s, true) {
        s.notice = why;
        return;
    }
    let (folder, display) = shown_name(s);
    if Role::of_key(&folder) != Role::Other {
        s.notice = t("azmail-notice-folder-has-a-task");
        return;
    }
    s.ask = Some(Ask::DeleteFolder { folder, display });
}

/// Folder > Delete All: every message of the shown folder, asks first.
pub(crate) fn delete_all(s: &mut MailApp) {
    if let Some(why) = refused(s, true) {
        s.notice = why;
        return;
    }
    let (folder, display) = shown_name(s);
    let uids: Vec<u32> = s.entries.iter().map(|e| e.uid).collect();
    if uids.is_empty() {
        s.notice = t("azmail-notice-folder-is-empty");
        return;
    }
    let in_trash = Role::of_key(&folder) == Role::Trash;
    s.ask = Some(Ask::DeleteAll {
        folder,
        display,
        uids,
        in_trash,
    });
}

/// Delete in the Trash: the messages `uids` go for good, asks first.
pub(crate) fn delete_for_good(s: &mut MailApp, folder: String, uids: Vec<u32>) {
    s.ask = Some(Ask::DeleteForGood { folder, uids });
}

/// The dialog over the main window, when the window asks something.
pub(crate) fn dialog(s: &MailApp, app: &RefAny) -> Option<Dom> {
    let ask = s.ask.as_ref()?;
    Some(match ask {
        Ask::DeleteFolder { display, .. } => confirm(
            app,
            t_args("azmail-ask-delete-folder", &[("folder", Arg::from(display.as_str()))]),
            t("azmail-ask-delete-folder-detail"),
        ),
        Ask::DeleteAll {
            display,
            uids,
            in_trash,
            ..
        } => confirm(
            app,
            t_args(
                "azmail-ask-delete-all",
                &[("folder", Arg::from(display.as_str())), ("count", Arg::from(uids.len()))],
            ),
            t(if *in_trash {
                "azmail-ask-delete-all-for-good"
            } else {
                "azmail-ask-delete-all-to-trash"
            }),
        ),
        Ask::DeleteForGood { uids, .. } => confirm(
            app,
            t_args("azmail-ask-delete-chosen", &[("count", Arg::from(uids.len()))]),
            t("azmail-ask-delete-chosen-detail"),
        ),
        Ask::Link { href, question } => {
            let (title, detail) = ui_fraud::link_question(href, question);
            question_box(app, title, detail, "azmail-ask-button-open")
        }
        Ask::File { file, sign, wish, .. } => {
            let (title, detail) = ui_fraud::file_text(file, *sign, *wish);
            let yes = match wish {
                FileWish::Open => "azmail-ask-button-open",
                FileWish::Save => "azmail-ask-button-save",
            };
            question_box(app, title, detail, yes)
        }
        Ask::Name { rename, text } => name_box(app, rename.is_some(), text),
    })
}

/// A question with Delete and Cancel (Escape cancels).
fn confirm(app: &RefAny, title: String, detail: String) -> Dom {
    question_box(app, title, detail, "azmail-ask-button-delete")
}

/// A question whose first button says `yes`, and Cancel, which Enter and Escape take.
fn question_box(app: &RefAny, title: String, detail: String, yes: &str) -> Dom {
    let question = MessageBox::create(MessageBoxKind::Question, title.as_str(), detail.as_str())
        .with_buttons(vec![label(yes), label("kit-button-cancel")], 1)
        .with_on_event(app.clone(), on_confirm as StandardDialogOnEventCallbackType);
    Modal::create(question.dom())
        .with_title("AzMail")
        .with_open(true)
        .with_on_close(app.clone(), on_closed as ModalOnCloseCallbackType)
        .dom()
}

/// A name to type, with OK and Cancel.
fn name_box(app: &RefAny, renaming: bool, text: &str) -> Dom {
    let input = TextInput::create()
        .with_text(text)
        .with_on_text_input(app.clone(), on_name_text as TextInputOnTextInputCallbackType)
        .dom();
    let buttons = Dom::create_div()
        .with_css("display: flex; flex-direction: row; justify-content: flex-end; gap: 8px;")
        .with_child(
            Button::with_type(label("kit-button-ok"), ButtonType::Primary)
                .with_on_click(app.clone(), on_name_ok as ButtonOnClickCallbackType)
                .dom(),
        )
        .with_child(
            Button::with_type(label("kit-button-cancel"), ButtonType::Secondary)
                .with_on_click(app.clone(), on_name_cancel as ButtonOnClickCallbackType)
                .dom(),
        );
    let content = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 10px; padding: 16px; min-width: 320px;")
        .with_child(Dom::create_span_with_text(t("azmail-ask-folder-name")))
        .with_child(input)
        .with_child(buttons);
    Modal::create(content)
        .with_title(t(if renaming {
            "azmail-ask-rename-folder"
        } else {
            "azmail-ask-new-folder"
        }))
        .with_open(true)
        .with_on_close(app.clone(), on_closed as ModalOnCloseCallbackType)
        .dom()
}

/// What the answer to a confirmation starts: `None` for no question or a name box.
fn action_of(ask: &Ask) -> Option<ImapAction> {
    match ask {
        Ask::DeleteFolder { folder, .. } => Some(ImapAction::DeleteFolder {
            folder: folder.clone(),
        }),
        Ask::DeleteAll { folder, uids, .. } | Ask::DeleteForGood { folder, uids } => Some(ImapAction::Delete {
            folder: folder.clone(),
            uids: uids.clone(),
        }),
        Ask::Name { .. } | Ask::Link { .. } | Ask::File { .. } => None,
    }
}

/// What OK of a name box starts, or why not (the sentence for the status bar).
fn named(ask: &Ask) -> Result<ImapAction, String> {
    let Ask::Name { rename, text } = ask else {
        return Err(String::new());
    };
    // The server's own rules on a name are checked before it is asked.
    imap_actions::server_folder_name(text, "/").map_err(|e| e.to_string())?;
    Ok(match rename {
        None => ImapAction::CreateFolder { name: text.clone() },
        Some(folder) => ImapAction::RenameFolder {
            folder: folder.clone(),
            name: text.clone(),
        },
    })
}

extern "C" fn on_confirm(mut data: RefAny, mut info: CallbackInfo, event: StandardDialogEvent) -> Update {
    let yes = matches!(
        (event.kind, event.index),
        (StandardDialogEventKind::Button, 0)
    );
    with_app(&mut data, |s, app| {
        let ask = s.ask.take();
        match (ask, yes) {
            // An Azlin account's Trash is in its drive.
            (Some(Ask::DeleteForGood { folder, uids }), true) if ui_main::shows_azlin(s) => {
                crate::spawn_azlin(s, &mut info, app, crate::AzlinAction::Delete { folder, uids });
            }
            (Some(Ask::Link { href, .. }), true) => {
                // drop: the notice says why it did not open, and the window is drawn again either way
                let _ = ui_fraud::open_web(s, &href);
            }
            (Some(Ask::File { index, wish, .. }), true) => match wish {
                FileWish::Open => crate::ui_share::share_attachment(s, &mut info, index, true),
                FileWish::Save => crate::ui_share::save_attachment(s, &app, index),
            },
            (Some(ask), true) => {
                if let Some(action) = action_of(&ask) {
                    crate::spawn_imap(s, &mut info, app, action);
                }
            }
            _ => {}
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_closed(mut data: RefAny, _info: CallbackInfo, _state: ModalState) -> Update {
    with_app(&mut data, |s, _| {
        s.ask = None;
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_name_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let typed = state.get_text().as_str().to_string();
    let _ = with_app(&mut data, |s, _| {
        if let Some(Ask::Name { text, .. }) = s.ask.as_mut() {
            *text = typed;
        }
    });
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_name_ok(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, |s, app| {
        let Some(ask) = s.ask.take() else {
            return Update::DoNothing;
        };
        match named(&ask) {
            Ok(action) => {
                crate::spawn_imap(s, &mut info, app, action);
            }
            Err(why) => {
                // Asked again, with what was typed, and the reason in the status bar.
                s.notice = why;
                s.ask = Some(ask);
            }
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_name_cancel(mut data: RefAny, _info: CallbackInfo) -> Update {
    with_app(&mut data, |s, _| {
        s.ask = None;
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

#[cfg(test)]
#[path = "ui_ask_test.rs"]
mod ui_ask_test;
