//! File's pages, inside the frame (`azul_appkit::pages_view`): FILE is the selected tab, the strip, the tab pills and the gold line
//! stay on screen above them, and there is no title bar of their own.
//!
//! ```text
//! File | Home | Send / Receive | Folder | View      (the tab strip stays: File is its first tab and
//! ---------+---------------------------------------  shows the location with the band's search line,
//! Info     | Account Information                    which narrows the list of the pages)
//! Print    | (@) ada@example.org  IMAP ... (framed: the account shown)
//! Help     | [+ Add Account]
//!          | [Account Settings]  Account Settings - what it changes
//! Options  | [Send/Receive]      Send/Receive - what it does, how it went
//! Exit     |                     Mailbox - where the files are
//! ```
//!
//! As in Outlook 2010, File is a tab: Home, Send / Receive, Folder, View or Escape lead back to the mail. A desktop shows the list of
//! the pages and the selected page; a phone shows every page in one scroll, each under its name. The pages are made of azlin-appkit's
//! backstage pieces (`azul_appkit::backstage`); each has the id `__azmail_backstage-<name>`:
//!
//! - **Info**: every account as a card (a click shows it), Add Account (the wizard), Account
//!   Settings, Send/Receive and the mailbox; without an account New E-mail too (writing needs
//!   none: Local Folders keep it). The wizard and Account Settings are pages under Info (Info
//!   stays lit, as Outlook's dialogs open over File > Info).
//! - **Print**: the open message as a PDF (A4, memo style) made by azul's PDF writer; its first
//!   page comes back as a picture (PDF -> SVG -> pixels, on a Thread) for the preview, and
//!   Print writes the file to `exports/` in the AzMail folder (`AZMAIL_PRINTED <file>`).
//! - **Help**: the keyboard shortcuts, Options, and About AzMail (the facts, the About box).
//! - **Options**: the kit's settings page (Mail, Appearance, Data, Shortcuts, About) in a window
//!   of its own, as Outlook 2010's Options dialog (`ui_options.rs`); File stays behind it.
//! - **Exit** closes the window.

use std::path::PathBuf;

use azul::{
    callbacks::ButtonOnClickCallbackType,
    error::ResultParsedSvgSvgParseError,
    image::{ImageRef, RawImage},
    option::OptionColorU,
    pdf::{ParsedPdf, Pdf},
    prelude::*,
    svg::{ParsedSvg, SvgFitTo, SvgParseOptions, SvgRenderOptions},
    vec::U8VecRef,
};
use azul_appkit::{
    backstage::{self as pieces, card, command, command_button, facts, note, section},
    l10n::{self, t, t_args, Arg},
    pages_view::{found_pages, pages_view, Page, SETTINGS_TERMS},
};

use crate::{
    ids, message,
    message::MessageView,
    ui_account, ui_migrate, ui_rules, ui_spam,
    ui_main::{self, action_ref, on_action, Action},
    with_app, IoJob, MailApp, SyncState,
};

/// The backstage's pages: the list's rows first, in its order.
pub(crate) const PAGE_INFO: usize = 0;
pub(crate) const PAGE_PRINT: usize = 1;
pub(crate) const PAGE_HELP: usize = 2;
/// File > Options: the kit's settings page, in a window of its own (`ui_options.rs`).
pub(crate) const PAGE_OPTIONS: usize = 3;
pub(crate) const PAGE_EXIT: usize = 4;
/// File > Info > Add Account: the wizard.
pub(crate) const PAGE_ADD_ACCOUNT: usize = 5;
/// File > Info > Account Settings.
pub(crate) const PAGE_SETTINGS: usize = 6;
/// File > Info > Move Mail.
pub(crate) const PAGE_MIGRATE: usize = 7;
/// File > Info > Rules.
pub(crate) const PAGE_RULES: usize = 8;
/// File > Info > Spam check.
pub(crate) const PAGE_SPAM: usize = 9;
/// File > Info > Restore Mail.
pub(crate) const PAGE_HELD: usize = 10;
/// File > Info > Encryption.
pub(crate) const PAGE_CRYPT: usize = 11;

/// The rows of the list (Outlook 2010: Info, Print, Help, then Options and Exit): keys of the resources.
const NAV: [&str; 5] = [
    "azmail-file-info",
    "azmail-file-print",
    "azmail-file-help",
    "azmail-file-options",
    "azmail-file-exit",
];

/// The glyphs of the rows, in their order.
const ICONS: [&str; 5] = ["info", "print", "help", "settings", "exit_to_app"];

/// The names of the pages in their ids (`__azmail_backstage-info`), in the order of the rows.
const NAMES: [&str; 5] = ["info", "print", "help", "options", "exit"];

/// The row lit for `page`: Add Account and Account Settings are Info's.
fn nav_item(page: usize) -> usize {
    match page {
        PAGE_ADD_ACCOUNT | PAGE_SETTINGS | PAGE_MIGRATE | PAGE_RULES | PAGE_SPAM | PAGE_HELD | PAGE_CRYPT => PAGE_INFO,
        page => page.min(NAV.len() - 1),
    }
}

// ==== The File pages ====

/// What a click on a row of the list tells: the app and the page.
struct PageRef {
    app: RefAny,
    page: usize,
}

/// File's pages as the body of the frame: the list and the selected page on a desktop, every page under its name on a phone. `page`
/// is the page shown (`MailApp::backstage`). A desktop builds the selected page only.
pub(crate) fn backstage(s: &MailApp, app: &RefAny, page: usize, phone: bool) -> Dom {
    let rows = NAV
        .iter()
        .enumerate()
        .map(|(row, name)| {
            let at = Page::create(
                name,
                ICONS[row],
                Dom::create_div(),
                RefAny::new(PageRef { app: app.clone(), page: row }),
                on_page_row as ButtonOnClickCallbackType,
            );
            if row == PAGE_OPTIONS {
                at.with_gap_before().with_terms(SETTINGS_TERMS)
            } else {
                at
            }
        })
        .collect();
    // the band's search line finds pages by their names and the names of their settings
    let (mut pages, selected) = found_pages(rows, nav_item(page), azul_appkit::pages_view::needle_of(&s.bar, phone));
    for (index, shown) in pages.iter_mut().enumerate() {
        if !phone && index != selected {
            continue;
        }
        if let Some(row) = NAV.iter().position(|name| *name == shown.name) {
            shown.content = content_of(s, app, row, page);
        }
    }
    pages_view(pages, selected, phone)
}

/// The content of the page of row `row`, with its id. The row lit for `page` shows `page` itself (the wizard and Account Settings stand
/// under Info); the others show their own page.
fn content_of(s: &MailApp, app: &RefAny, row: usize, page: usize) -> Dom {
    let content = match page {
        PAGE_ADD_ACCOUNT if row == PAGE_INFO => editor_page(ui_account::wizard_page(s, app)),
        PAGE_SETTINGS if row == PAGE_INFO => editor_page(ui_account::settings_page(s, app)),
        PAGE_MIGRATE if row == PAGE_INFO => editor_page(ui_migrate::page(s, app)),
        PAGE_RULES if row == PAGE_INFO => editor_page(ui_rules::page(s, app)),
        PAGE_SPAM if row == PAGE_INFO => editor_page(ui_spam::page(s, app)),
        PAGE_HELD if row == PAGE_INFO => editor_page(crate::ui_held::page(s, app)),
        PAGE_CRYPT if row == PAGE_INFO => editor_page(crate::ui_crypt::page(s, app)),
        _ => match row {
            PAGE_PRINT => print_page(s, app),
            PAGE_HELP => help_page(s, app),
            PAGE_OPTIONS => options_page(app),
            PAGE_EXIT => exit_page(app),
            _ => info_page(s, app),
        },
    };
    content.with_id(ids::backstage_page(NAMES[row]))
}

/// The page's children one under the other, with no title (the list or the phone's heading names the page).
fn plain(children: Vec<Dom>) -> Dom {
    azul_appkit::pieces::column("min-width: 0px; color: system:text;", children)
}

/// The wizard's / Account Settings' page: it fills what the pages view leaves.
fn editor_page(content: Dom) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(content)
}

/// File > Options: the button that opens the kit's settings in their window.
fn options_page(app: &RefAny) -> Dom {
    plain(vec![command(
        command_button(
            "azmail-file-options",
            "settings",
            ids::OPTIONS_OPEN,
            action_ref(app, Action::Options),
            on_action as ButtonOnClickCallbackType,
        ),
        "azmail-file-options",
        "azmail-help-options-what",
    )])
}

/// File > Exit: the button that closes the window (the row of a desktop does it at once).
fn exit_page(app: &RefAny) -> Dom {
    plain(vec![command(
        command_button(
            "azmail-file-exit",
            "exit_to_app",
            ids::EXIT,
            action_ref(app, Action::Exit),
            on_action as ButtonOnClickCallbackType,
        ),
        "azmail-file-exit",
        "azmail-exit-what",
    )])
}

/// A row of the list clicked: Options opens its window, Exit closes the window, Print makes the PDF, any other row shows its page. Not
/// while an account is being saved (its typed secret goes to the keyring when the files are written).
extern "C" fn on_page_row(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, page)) = data.downcast_ref::<PageRef>().map(|r| (r.app.clone(), r.page)) else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| {
        if s.editor.as_ref().is_some_and(|e| e.saving) {
            return Update::DoNothing;
        }
        match page {
            // Outlook 2010's Options dialog: a window of its own over File, which stays
            PAGE_OPTIONS => return ui_main::run_action_in(s, &mut info, app, Action::Options),
            PAGE_EXIT => return ui_main::run_action_in(s, &mut info, app, Action::Exit),
            PAGE_PRINT => {
                s.editor = None;
                s.backstage = Some(PAGE_PRINT);
                prepare_print(s, &mut info, &app);
            }
            page => {
                s.editor = None;
                s.backstage = Some(page.min(PAGE_HELP));
            }
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

// ==== Info ====

/// Which account a card of File > Info shows.
struct AccountRef {
    app: RefAny,
    index: usize,
}

/// File > Info: Account Information.
fn info_page(s: &MailApp, app: &RefAny) -> Dom {
    let mut children = Vec::new();
    if s.accounts.is_empty() {
        children.push(card(
            "person_add",
            "azmail-no-account-yet",
            &["azmail-info-no-account"],
            false,
        ));
    }
    for (i, account) in s.accounts.iter().enumerate() {
        // The synced folders (an Outbox with mail in it is none, and its count is no unread).
        let synced = |f: &&crate::listing::FolderInfo| f.key != crate::listing::OUTBOX_KEY;
        let folders = s.folders.get(i).map_or(0, |list| list.iter().filter(synced).count());
        let unread: usize = s
            .folders
            .get(i)
            .map_or(0, |list| list.iter().filter(synced).map(|f| f.unread).sum());
        let server = match &account.azlin {
            Some(link) => t_args(
                "azmail-info-azlin",
                &[
                    ("drive", Arg::from(link.drive_id.as_str())),
                    (
                        "server",
                        Arg::from(if link.token_url.is_empty() {
                            t("azmail-info-run-server")
                        } else {
                            link.token_url.clone()
                        }),
                    ),
                    ("folders", Arg::from(folders)),
                    ("unread", Arg::from(unread)),
                ],
            ),
            None => t_args(
                "azmail-info-imap",
                &[
                    (
                        "server",
                        Arg::from(format!("{}:{}", account.imap.host, account.imap.port)),
                    ),
                    ("folders", Arg::from(folders)),
                    ("unread", Arg::from(unread)),
                ],
            ),
        };
        let settings = crate::send::SendSettings::load(&s.root, &account.id);
        let sending = crate::sending::describe(&settings);
        let shown = Some(i) == s.current;
        let mut account_card = card(
            "account_circle",
            &account.sender(),
            &[server.as_str(), sending.as_str()],
            shown,
        );
        if !shown {
            // Outlook's account drop-down: a click shows that account.
            account_card = account_card.with_css("cursor: pointer;").with_callback(
                EventFilter::Hover(HoverEventFilter::Click),
                RefAny::new(AccountRef {
                    app: app.clone(),
                    index: i,
                }),
                on_account_card,
            );
        }
        children.push(account_card);
    }
    children.push(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; margin-bottom: 8px;")
            .with_child(command_button(
                "azmail-info-add-account",
                "person_add",
                ids::ADD_ACCOUNT,
                action_ref(app, Action::AddAccount),
                on_action as ButtonOnClickCallbackType,
            )),
    );
    if s.accounts.is_empty() {
        // Writing needs no account.
        children.push(command(
            command_button(
                "azmail-cmd-new-mail",
                "mail",
                ids::INFO_NEW_MAIL,
                action_ref(app, Action::NewMail),
                on_action as ButtonOnClickCallbackType,
            ),
            "azmail-cmd-new-mail",
            "azmail-info-new-mail",
        ));
    }
    children.push(command(
        command_button(
            "azmail-held-title",
            "restore",
            ids::INFO_RESTORE_MAIL,
            action_ref(app, Action::RestoreMail),
            on_action as ButtonOnClickCallbackType,
        ),
        "azmail-held-title",
        "azmail-info-restore-mail-what",
    ));
    if !s.accounts.is_empty() {
        children.push(command(
            command_button(
                "azmail-info-account-settings",
                "manage_accounts",
                ids::ACCOUNT_SETTINGS,
                action_ref(app, Action::AccountSettings),
                on_action as ButtonOnClickCallbackType,
            ),
            "azmail-info-account-settings",
            "azmail-info-account-settings-what",
        ));
        children.push(command(
            command_button(
                "azmail-info-move-mail",
                "move_up",
                ids::INFO_MOVE_MAIL,
                action_ref(app, Action::MoveMail),
                on_action as ButtonOnClickCallbackType,
            ),
            "azmail-info-move-mail",
            "azmail-info-move-mail-what",
        ));
        children.push(command(
            command_button(
                "azmail-crypt-title",
                "lock",
                ids::INFO_CRYPT,
                action_ref(app, Action::Encryption),
                on_action as ButtonOnClickCallbackType,
            ),
            "azmail-crypt-title",
            "azmail-info-encryption-what",
        ));
        if s.accounts.iter().any(ui_rules::applies_to) {
            children.push(command(
                command_button(
                    "azmail-info-rules",
                    "rule",
                    ids::INFO_RULES,
                    action_ref(app, Action::Rules),
                    on_action as ButtonOnClickCallbackType,
                ),
                "azmail-info-rules",
                "azmail-info-rules-what",
            ));
            children.push(command(
                command_button(
                    "azmail-info-spam",
                    "report",
                    ids::INFO_SPAM,
                    action_ref(app, Action::SpamCheck),
                    on_action as ButtonOnClickCallbackType,
                ),
                "azmail-info-spam",
                "azmail-info-spam-what",
            ));
        }
        let status = match &s.sync {
            SyncState::Running {
                status, percent, ..
            } => t_args(
                "azmail-info-now",
                &[
                    ("status", Arg::from(l10n::t_label(status))),
                    ("percent", Arg::from(format!("{percent:.0}"))),
                ],
            ),
            SyncState::Done(text)
            | SyncState::Waiting(text)
            | SyncState::Stopped(text)
            | SyncState::Failed(text) => {
                t_args("azmail-info-last-time", &[("text", Arg::from(l10n::t_label(text)))])
            }
            SyncState::Idle => String::new(),
        };
        children.push(command(
            command_button(
                "azmail-info-send-receive",
                "sync",
                ids::INFO_SEND_RECEIVE,
                action_ref(app, Action::SendReceive),
                on_action as ButtonOnClickCallbackType,
            ),
            "azmail-info-send-receive",
            &t_args("azmail-info-send-receive-what", &[("status", Arg::from(status))]),
        ));
    }
    let kept = if s.accounts.is_empty() {
        "azmail-info-mail-will-be-kept"
    } else {
        "azmail-info-mail-is-kept"
    };
    children.push(command(
        Dom::create_div(),
        "azmail-info-mailbox",
        &t_args(kept, &[("folder", Arg::from(s.root.path().display().to_string()))]),
    ));
    pieces::page("azmail-info-title", children)
}

/// A click on an account's card: that account is shown.
extern "C" fn on_account_card(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, index)) = data
        .downcast_ref::<AccountRef>()
        .map(|r| (r.app.clone(), r.index))
    else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, _| {
        if index >= s.accounts.len() || s.current == Some(index) {
            return Update::DoNothing;
        }
        s.show_account(index);
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

// ==== Help ====

/// File > Help: support and tools, then About AzMail (Outlook's Help page).
fn help_page(s: &MailApp, app: &RefAny) -> Dom {
    let about = crate::args::ABOUT;
    let left = vec![
        section("azmail-help-support"),
        command(
            command_button(
                "azmail-help-shortcuts",
                "keyboard",
                ids::HELP_SHORTCUTS,
                action_ref(app, Action::Shortcuts),
                on_action as ButtonOnClickCallbackType,
            ),
            "azmail-help-shortcuts",
            "azmail-help-shortcuts-what",
        ),
        section(&t_args("azmail-help-tools", &[("app", Arg::from(about.name))])),
        command(
            command_button(
                "azmail-file-options",
                "settings",
                ids::HELP_OPTIONS,
                action_ref(app, Action::Options),
                on_action as ButtonOnClickCallbackType,
            ),
            "azmail-file-options",
            "azmail-help-options-what",
        ),
    ];
    let mut right = vec![
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center; margin-top: 4px;")
            .with_child(
                Dom::create_icon("mail")
                    .with_css("font-size: 40px; margin-right: 12px; color: system:accent;"),
            )
            .with_child(Dom::create_span_with_text(about.name).with_css("font-size: 28px;")),
        section(&t_args("kit-about-title", &[("app", Arg::from(about.name))])),
        facts(&[
            (String::from("kit-about-version"), String::from(about.version)),
            (String::from("kit-about-license"), String::from(about.license)),
            (String::from("azmail-help-mail-folder"), s.root.path().display().to_string()),
            (String::from("azmail-help-accounts"), s.accounts.len().to_string()),
        ]),
        note(&l10n::app_word("AzMail", "about-summary", about.summary)),
        section("kit-about-built-with"),
    ];
    let credits: Vec<(String, String)> = ui_main::credits()
        .into_iter()
        .map(|(name, license)| (name.to_string(), license.to_string()))
        .collect();
    right.push(facts(&credits));
    right.push(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; margin-top: 12px;")
            .with_child(command_button(
                &t_args("kit-about-open", &[("app", Arg::from(about.name))]),
                "info",
                ids::HELP_ABOUT,
                action_ref(app, Action::About),
                on_action as ButtonOnClickCallbackType,
            )),
    );
    plain(left.into_iter().chain(right).collect())
}

// ==== Print: to a PDF file, with a picture of its first page ====

/// A4 at 96 dpi in CSS px: the page the message is printed on.
const A4: (f32, f32) = (794.0, 1123.0);
/// The preview's width in px (its height follows the page).
const PREVIEW_WIDTH: u32 = 360;
/// Lines of the message's text printed at most.
const PRINT_LINES: usize = 3000;
/// The folder (in the AzMail folder) printed files go to.
const EXPORTS: &str = "exports";

/// The open message as a PDF: made when File > Print is opened.
pub(crate) struct PrintJob {
    /// The message: its folder and UID.
    pub(crate) folder: String,
    pub(crate) uid: u32,
    /// Where Print writes it (`exports/<subject>.pdf` in the AzMail folder).
    pub(crate) key: String,
    pub(crate) bytes: Vec<u8>,
    /// The PDF's pages (known once the preview is drawn).
    pub(crate) pages: usize,
    /// The first page as a picture, and its size in px.
    pub(crate) preview: Option<(ImageRef, usize, usize)>,
    pub(crate) error: String,
    /// Where Print wrote it.
    pub(crate) saved: Option<PathBuf>,
}

/// A file name for a message's PDF: its subject's letters and digits, `-` between words.
pub(crate) fn pdf_name(subject: &str) -> String {
    let mut name = String::new();
    for c in subject.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            name.push(c);
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    let name: String = name.trim_end_matches('-').chars().take(60).collect();
    let name = name.trim_end_matches('-');
    if name.is_empty() {
        String::from("message")
    } else {
        name.to_string()
    }
}

/// The message on paper, Outlook's Memo Style: the owner's name over a rule, the header lines,
/// then the text.
fn print_dom(owner: &str, view: &MessageView, sent: &str) -> Dom {
    let mut body = Dom::create_body().with_css(
        "margin: 0px; padding: 48px; background: #ffffff; color: #000000; font-family: \
         sans-serif; font-size: 12px;",
    );
    body.add_child(
        Dom::create_div()
            .with_css(
                "font-size: 16px; font-weight: bold; padding-bottom: 4px; margin-bottom: 10px; \
                 border-bottom: 2px solid #000000;",
            )
            .with_child(Dom::create_span_with_text(owner)),
    );
    let subject = if view.subject.is_empty() {
        t("azmail-no-subject")
    } else {
        view.subject.clone()
    };
    // The header lines in the window's language (the keys of the resources).
    let mut rows: Vec<(&str, String)> = vec![
        ("azmail-print-from", crate::ui_preview::sender_line(view)),
        ("azmail-print-sent", sent.to_string()),
    ];
    if !view.to.is_empty() {
        rows.push(("azmail-print-to", view.to.clone()));
    }
    if !view.cc.is_empty() {
        rows.push(("azmail-print-cc", view.cc.clone()));
    }
    rows.push(("azmail-print-subject", subject));
    if !view.attachments.is_empty() {
        let names: Vec<&str> = view.attachments.iter().map(|a| a.name.as_str()).collect();
        rows.push(("azmail-print-attachments", names.join("; ")));
    }
    for (label, value) in rows {
        body.add_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; margin-bottom: 2px;")
                .with_child(
                    Dom::create_div()
                        .with_css("width: 110px; flex-shrink: 0; font-weight: bold;")
                        .with_child(Dom::create_span_with_text(l10n::label(label))),
                )
                .with_child(
                    Dom::create_div()
                        .with_css("flex-grow: 1; overflow-wrap: anywhere;")
                        .with_child(Dom::create_span_with_text(value)),
                ),
        );
    }
    let mut text =
        Dom::create_div().with_css("display: flex; flex-direction: column; margin-top: 18px;");
    for line in view.text.lines().take(PRINT_LINES) {
        text.add_child(
            Dom::create_div()
                .with_css("white-space: pre-wrap; min-height: 15px; overflow-wrap: anywhere;")
                .with_child(Dom::create_span_with_text(line)),
        );
    }
    body.with_child(text)
}

/// File > Print is opened: the open message as a PDF (azul's writer, in this callback - it lays
/// the message out), then its first page drawn on a Thread. Nothing open: no job.
pub(crate) fn prepare_print(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny) {
    let Some((folder, uid, view, date)) = s.open.as_ref().and_then(|open| {
        let view = open.view.clone()?;
        let date = if view.date.is_empty() {
            open.entry.date.clone()
        } else {
            view.date.clone()
        };
        Some((open.folder.clone(), open.entry.uid, view, date))
    }) else {
        s.print = None;
        return;
    };
    if s.print.as_ref().is_some_and(|p| p.folder == folder && p.uid == uid && p.error.is_empty()) {
        return;
    }
    let owner = s
        .current_account()
        .map(|a| {
            if a.name.trim().is_empty() {
                a.email.clone()
            } else {
                a.name.trim().to_string()
            }
        })
        .unwrap_or_else(|| String::from(crate::args::ABOUT.name));
    let sent = message::short_date_in(&date, &chrono::Local);
    let bytes = Pdf::create()
        .from_dom_in_callback(*info, print_dom(&owner, &view, &sent), A4.0, A4.1)
        .as_ref()
        .to_vec();
    let mut job = PrintJob {
        folder: folder.clone(),
        uid,
        key: format!("{EXPORTS}/{}.pdf", pdf_name(&view.subject)),
        bytes,
        pages: 0,
        preview: None,
        error: String::new(),
        saved: None,
    };
    if job.bytes.is_empty() {
        job.error = t("azmail-print-no-pdf");
    } else {
        println!("AZMAIL_PRINT_PDF {} {uid} {}", folder, job.bytes.len());
        let preview = PreviewJob {
            folder,
            uid,
            bytes: job.bytes.clone(),
        };
        info.add_thread(
            ThreadId::unique(),
            Thread::create(RefAny::new(preview), app.clone(), preview_thread),
        );
    }
    s.print = Some(job);
}

/// Print: the PDF into `exports/` in the AzMail folder (written on a Thread).
pub(crate) fn print_now(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    // Print writes a file into the AzMail folder: the text of an encrypted message goes into none.
    if s.open.as_ref().and_then(|open| open.crypt.as_ref()).is_some_and(|shown| !shown.rules.keep_text) {
        s.notice = t("azmail-crypt-no-print");
        return;
    }
    // a phone shows the Print page among the others without opening it: the PDF is made now (a no-op while the page made it)
    prepare_print(s, info, &app);
    let Some(job) = s.print.as_ref().filter(|j| !j.bytes.is_empty()) else {
        s.notice = t("azmail-print-select-first");
        return;
    };
    crate::spawn_io(
        info,
        app,
        IoJob::SavePdf {
            root: s.root.clone(),
            key: job.key.clone(),
            bytes: job.bytes.clone(),
        },
    );
}

/// The PDF is written (`IoDone::PdfSaved`).
pub(crate) fn printed(s: &mut MailApp, key: &str, path: PathBuf) {
    println!("AZMAIL_PRINTED {}", path.display());
    s.notice = t_args("azmail-printed-to", &[("path", Arg::from(path.display().to_string()))]);
    if let Some(job) = s.print.as_mut().filter(|j| j.key == key) {
        job.saved = Some(path);
    }
}

/// What the preview Thread draws.
#[derive(Clone)]
struct PreviewJob {
    folder: String,
    uid: u32,
    bytes: Vec<u8>,
}

/// What it drew (its error said on the UI thread).
struct PreviewDone {
    folder: String,
    uid: u32,
    pages: usize,
    image: Option<RawImage>,
    error: l10n::Text,
}

/// The PDF's first page drawn `PREVIEW_WIDTH` px wide on white paper: the page's SVG (azul's
/// PDF -> SVG) through azul's SVG renderer, as AzPdf draws its thumbnails.
fn render_first_page(pdf: &ParsedPdf) -> Option<RawImage> {
    let svg = pdf.page_to_svg(0).into_option()?;
    let parsed = match ParsedSvg::from_string(svg, SvgParseOptions::create_default()) {
        ResultParsedSvgSvgParseError::Ok(parsed) => parsed,
        ResultParsedSvgSvgParseError::Err(_) => return None,
    };
    let mut options = SvgRenderOptions::create_default();
    options.fit = SvgFitTo::Width(PREVIEW_WIDTH);
    options.background_color = OptionColorU::Some(ColorU {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    });
    parsed.render(options).into_option()
}

extern "C" fn preview_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some(job) = init
        .downcast_ref::<PreviewJob>()
        .map(|job| PreviewJob::clone(&job))
    else {
        return;
    };
    let pdf = ParsedPdf::create_from_bytes(U8VecRef::from(&job.bytes[..]));
    let done = if pdf.is_valid() {
        let image = render_first_page(&pdf);
        let error = if image.is_none() {
            l10n::Text::key("azmail-print-not-drawn")
        } else {
            l10n::Text::default()
        };
        PreviewDone {
            folder: job.folder,
            uid: job.uid,
            pages: pdf.page_count(),
            image,
            error,
        }
    } else {
        PreviewDone {
            folder: job.folder,
            uid: job.uid,
            pages: 0,
            image: None,
            error: l10n::Phrase::new("azmail-print-not-read")
                .arg("why", pdf.get_error().as_str())
                .into(),
        }
    };
    sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg {
        refany: RefAny::new(done),
        callback: WriteBackCallback {
            cb: on_preview_done,
            ctx: OptionRefAny::None,
        },
    }));
}

/// The first page is drawn: the Print page shows it (if that message is still the one).
extern "C" fn on_preview_done(mut app: RefAny, mut payload: RefAny, _info: CallbackInfo) -> Update {
    let taken = payload
        .downcast_mut::<PreviewDone>()
        .map(|mut d| (d.folder.clone(), d.uid, d.pages, d.image.take(), d.error.clone()));
    let Some((folder, uid, pages, image, error)) = taken else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, _| {
        let Some(job) = s
            .print
            .as_mut()
            .filter(|j| j.folder == folder && j.uid == uid)
        else {
            return Update::DoNothing;
        };
        job.pages = pages;
        job.error = l10n::t_text(&error);
        if let Some(raw) = image {
            let (width, height) = (raw.width, raw.height);
            job.preview = ImageRef::create_rawimage(raw)
                .into_option()
                .map(|image| (image, width, height));
        }
        println!(
            "AZMAIL_PRINT_PREVIEW pages={pages} shown={}",
            job.preview.is_some()
        );
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// File > Print: Print (to a PDF file), the printer and the style, then the preview (Outlook's Print
/// page).
fn print_page(s: &MailApp, app: &RefAny) -> Dom {
    let job = s.print.as_ref();
    let into = t_args(
        "azmail-print-into",
        &[("folder", Arg::from(s.root.path().join(EXPORTS).display().to_string()))],
    );
    let mut left = vec![
        command(
            command_button(
                "azmail-file-print",
                "print",
                ids::PRINT,
                action_ref(app, Action::Print),
                on_action as ButtonOnClickCallbackType,
            ),
            "azmail-file-print",
            "azmail-print-what",
        ),
        section("azmail-print-printer"),
        card("picture_as_pdf", "azmail-print-pdf-file", &[into.as_str()], true),
        section("azmail-print-settings"),
        card(
            "description",
            "azmail-print-memo",
            &["azmail-print-memo-what"],
            true,
        ),
    ];
    match job {
        Some(job) if !job.error.is_empty() => left.push(note(&job.error)),
        Some(PrintJob {
            saved: Some(path), ..
        }) => left.push(note(&t_args(
            "azmail-printed-to",
            &[("path", Arg::from(path.display().to_string()))],
        ))),
        _ => {}
    }
    let mut right = vec![section("azmail-print-preview")];
    match job {
        None => right.push(note("azmail-print-nothing-open")),
        Some(PrintJob {
            preview: Some((image, width, height)),
            pages,
            ..
        }) => {
            right.push(
                Dom::create_div()
                    .with_css(
                        "display: flex; flex-direction: column; align-items: flex-start; \
                         margin-top: 10px;",
                    )
                    .with_child(
                        Dom::create_image(image.clone())
                            .with_css(format!(
                                "width: {width}px; height: {height}px; border: 1px solid \
                                 system:separator;"
                            ))
                            .with_id(ids::PRINT_PREVIEW),
                    ),
            );
            let count = t_args("azmail-print-pages", &[("pages", Arg::from(*pages))]);
            right.push(note(&count));
        }
        Some(job) if job.error.is_empty() => right.push(note("azmail-print-drawing")),
        Some(_) => {}
    }
    plain(left.into_iter().chain(right).collect())
}

#[cfg(test)]
#[path = "ui_backstage_test.rs"]
mod ui_backstage_test;
