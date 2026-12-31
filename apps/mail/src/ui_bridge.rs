//! Account Settings' "Other programs": the Azlin Bridge's settings to type into Apple Mail,
//! Thunderbird or Outlook (IMAP and SMTP), Finder or Explorer (WebDAV) and a calendar or contacts
//! program (CalDAV / CardDAV), read from the bridge's own settings file (azlin-cloud-kit's `bridge`),
//! each with a Copy button. Copy password reads the bridge's password - its secrets file, or the
//! system keyring through [`crate::ask_keyring`] - straight into the clipboard, never onto the
//! screen.

use std::path::PathBuf;

use azcloud_kit::bridge::{self, BridgeSettings, PasswordSource, Row};
use azul_appkit::l10n::{label, t, t_args, t_label, Arg};
use azul::{callbacks::ButtonOnClickCallbackType, file::FilePath, prelude::*};

use crate::{ask_keyring, with_app, KeyringCall, KeyringOp, MailApp};


const PAGE: &str = "display: flex; flex-direction: column; max-width: 640px;";
const TEXT: &str = "font-size: 13px; margin-top: 4px;";
const HEADING: &str = "font-size: 12px; margin-top: 14px; margin-bottom: 4px; font-weight: bold; \
                       @theme(flora) { font-size: 11px; text-transform: uppercase; \
                       letter-spacing: 0.1em; color: system:secondary-text; }";
const NOTE: &str = "font-size: 12px; margin-top: 8px; opacity: 0.75; \
                    @theme(flora) { opacity: 1; color: system:secondary-text; }";

/// What "Other programs" shows.
#[derive(Debug, Clone, Default)]
pub(crate) struct BridgeView {
    /// The bridge's settings; `None` when it is not set up on this computer.
    pub(crate) settings: Option<BridgeSettings>,
    /// Whether it answered when the page opened.
    pub(crate) running: bool,
    /// What the last Copy did.
    pub(crate) note: String,
    /// What the note says about the last copy when the clipboard has answered it.
    pub(crate) copying: azul_appkit::copying::Copying<String>,
}

impl BridgeView {
    /// The bridge of this user as it is now: its settings file, and whether it answers.
    pub(crate) fn load() -> BridgeView {
        let config_dir = FilePath::get_config_dir()
            .into_option()
            .map(|dir| PathBuf::from(dir.inner.as_str()))
            .filter(|dir| !dir.as_os_str().is_empty());
        let settings = BridgeSettings::find(std::env::var(bridge::HOME_VAR).ok(), config_dir);
        let running = settings.as_ref().is_some_and(|s| s.running());
        BridgeView {
            settings,
            running,
            note: String::new(),
            copying: azul_appkit::copying::Copying::default(),
        }
    }
}

/// A Copy button's data: the app, what it copies, what the note calls it.
struct CopyRef {
    app: RefAny,
    text: String,
    what: String,
}

/// Copy password's data.
struct PasswordRef {
    app: RefAny,
}

fn line(text: &str) -> Dom {
    Dom::create_span_with_text(label(text)).with_css(TEXT)
}

/// An address or a name on the clipboard (nothing secret).
fn clipboard(info: &mut CallbackInfo, text: &str) {
    info.set_clipboard_content(azul_appkit::secret_clipboard::content_of(text, false));
}

fn copy_button(app: &RefAny, words: &str, text: &str, what: &str) -> Dom {
    Button::create(label(words))
        .with_on_click(
            RefAny::new(CopyRef {
                app: app.clone(),
                text: text.to_string(),
                what: what.to_string(),
            }),
            on_copy as ButtonOnClickCallbackType,
        )
        .dom()
}

fn row_of(app: &RefAny, row: &Row) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; padding: 2px 0px;")
        .with_child(
            // The kit's words by their ids (azlin-cloud-kit's bridge resource).
            Dom::create_span_with_text(label(row.label_id))
                .with_css("width: 220px; flex-shrink: 0; font-size: 13px;"),
        )
        .with_child(
            Dom::create_span_with_text(label(row.value_id.unwrap_or(&row.value)))
                .with_css("flex-grow: 1; font-size: 13px; font-family: monospace;"),
        )
        .with_child(copy_button(app, "azmail-bridge-copy", &row.value, row.label_id))
}

/// "Other programs": the bridge's settings, each with Copy; else how to set the bridge up.
pub(crate) fn section(view: &BridgeView, app: &RefAny) -> Dom {
    let mut page = Dom::create_div().with_css(PAGE);
    let Some(settings) = &view.settings else {
        page.add_child(line("azmail-bridge-not-set-up"));
        return page;
    };
    page.add_child(line(if view.running {
        "azmail-bridge-running"
    } else {
        "azmail-bridge-not-running"
    }));
    for (heading, rows) in [
        ("azmail-bridge-mail", settings.mail_rows()),
        ("azmail-bridge-files", settings.files_rows()),
        ("azmail-bridge-calendars", settings.calendar_rows()),
    ] {
        page.add_child(Dom::create_span_with_text(label(heading)).with_css(HEADING));
        for row in &rows {
            page.add_child(row_of(app, row));
        }
    }
    page.add_child(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; margin-top: 12px;")
            .with_child(copy_button(
                app,
                "azmail-bridge-copy-all",
                &settings.summary(),
                "azmail-bridge-every-setting",
            ))
            .with_child(
                Dom::create_div().with_css("margin-left: 8px;").with_child(
                    Button::create(label("azmail-bridge-copy-password"))
                        .with_on_click(
                            RefAny::new(PasswordRef { app: app.clone() }),
                            on_copy_password as ButtonOnClickCallbackType,
                        )
                        .dom(),
                ),
            ),
    );
    if !view.note.is_empty() {
        page.add_child(Dom::create_span_with_text(view.note.as_str()).with_css(NOTE));
    }
    page
}

fn set_note(s: &mut MailApp, note: &str) {
    if let Some(editor) = s.editor.as_mut() {
        editor.bridge.note = note.to_string();
    }
}

extern "C" fn on_copy(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, text, what)) = data
        .downcast_ref::<CopyRef>()
        .map(|c| (c.app.clone(), c.text.clone(), c.what.clone()))
    else {
        return Update::DoNothing;
    };
    clipboard(&mut info, &text);
    with_app(&mut app, |s, _| {
        say_when_copied(s, t_args("azmail-bridge-copied", &[("what", Arg::from(t_label(&what)))]));
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// The note says `words` when the clipboard has taken the copy, and nothing until then.
fn say_when_copied(s: &mut MailApp, words: String) {
    if let Some(editor) = s.editor.as_mut() {
        editor.bridge.note = String::new();
        editor.bridge.copying.asked(words);
    }
}

/// The clipboard has answered the last copy of this window.
pub(crate) extern "C" fn on_copy_answer(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, |s, _| {
        let words = s
            .editor
            .as_mut()
            .and_then(|editor| editor.bridge.copying.words(&mut info));
        match words {
            Some(words) => {
                set_note(s, &words);
                Update::RefreshDom
            }
            None => Update::DoNothing,
        }
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_copy_password(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut app) = data.downcast_ref::<PasswordRef>().map(|p| p.app.clone()) else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| {
        let source = s
            .editor
            .as_ref()
            .and_then(|editor| editor.bridge.settings.as_ref())
            .map(BridgeSettings::password_source);
        match source {
            Some(PasswordSource::File(path)) => match bridge::file_password(&path) {
                Some(password) => copy_password(s, &mut info, &password),
                None => set_note(s, &t("azmail-bridge-no-file-password")),
            },
            Some(PasswordSource::Keyring(entry)) => {
                set_note(s, &t("azmail-bridge-asking-keyring"));
                ask_keyring(
                    s,
                    &mut info,
                    &app,
                    KeyringCall {
                        op: KeyringOp::GetBridge,
                        key: entry,
                        secret: None,
                    },
                );
            }
            None => {}
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// The bridge's password, read: into the clipboard as a secret - concealed from clipboard managers
/// and taken off again after a minute and when AzMail closes -, never onto the screen
/// (X-DELTA-AZDRIVE-KEYS-24: it went there plain and stayed for ever).
pub(crate) fn copy_password(s: &mut MailApp, info: &mut CallbackInfo, password: &str) {
    azul_appkit::secret_clipboard::clipboard_secret(
        info,
        password,
        "AZMAIL_BRIDGE_PASSWORD_CLIPBOARD_CLEARED",
    );
    say_when_copied(s, t("azmail-bridge-password-copied"));
}

/// The keyring gave no password for the bridge (`outcome`: what it answered).
pub(crate) fn password_missing(s: &mut MailApp, outcome: &str) {
    set_note(
        s,
        &t_args("azmail-bridge-no-password", &[("outcome", Arg::from(outcome))]),
    );
}
