//! The compose window: New, Reply, Reply All, Forward and a draft opened again.
//!
//! Outlook 2010's message window, as a window of its own (`CallbackInfo::create_window`): the
//! title row, a ribbon (Basic Text: Bold, Italic, Underline, Bullets, Numbering; Include: Attach
//! File, Link; Save: Save, Discard), the header block (Send beside From, To, Cc, Bcc, Subject),
//! the attachments, and azul's shared rich-text editor (`RichTextEditor`, the one AzNotes and
//! AzWriter use) on paper. Every compose window shares the
//! app's state; its layout callback finds ITS compose by the key it carries in the callback's
//! context (`LayoutCallback::ctx`, read with `LayoutCallbackInfo::get_ctx`).
//!
//! Save writes the draft into the account's Drafts folder and Send hands the mail to SEND's
//! `send::send_mail`, both on an azul `Thread` of this window; once the mail is sent the window
//! closes and the mail is in Sent Items. Queued (it waits in the Outbox for the next Send /
//! Receive) and Failed keep the window open and say why.
//!
//! Writing needs no account. Without one the message window belongs to Local Folders
//! (`account::LOCAL_ID`): its From line is typed (and remembered in settings.json for the next
//! message), Save puts the draft into Local Folders' Drafts, and Send sends it from this
//! computer straight to the recipients' mail servers (SEND's direct route, no sign-in) - sent,
//! it is in Local Folders' Sent Items; when it cannot go yet (no connection, port 25 blocked)
//! it waits in their Outbox, which every Send / Receive tries again. An info bar under the
//! ribbon says so.
//!
//! Field ids for scripts (`ids.rs`): `#__azmail_compose_from` (without an account),
//! `#__azmail_compose_to`, `_cc`, `_bcc`, `_subject`, `_send`, `_body` (the editor), `_link`; the
//! window id is `azmail-compose-<n>`.

#[path = "ui_compose_spelling.rs"]
pub(crate) mod spelling;

use std::{path::PathBuf, time::Instant};

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, ModalOnCloseCallbackType, ResumeCallbackType,
        RichTextEditorOnChangeCallbackType, StandardDialogOnEventCallbackType,
        TextInputOnTextInputCallbackType, TimerCallbackInfo, TimerCallbackReturn,
        TokenInputOnEventCallbackType, TokenInputOnValidateCallbackType,
    },
    dialog::{FileDialog, FileOpenMultiResult},
    dom::{DomId, FocusTarget, VirtualKeyCode},
    option::{OptionFileTypeList, OptionString},
    prelude::*,
    shells::{DocumentShell, ShellThemeAccent, ShellThemeScope},
    str::String as AzString,
    task::{TimerId, Timer},
    time::{Duration, SystemTimeDiff},
    vec::RichTextSpanVec,
    widgets::{
        AlertKind, ButtonType, InfoBar, MessageBox, MessageBoxKind, Modal, ModalState, OnTextInputReturn,
        Ribbon, RibbonButton, RibbonColumn, RibbonGroup, RibbonItem, RibbonRow, RibbonTab,
        RichBlockKind, RichFormat,
        RichTextCommand, RichTextDoc, RichTextEditor, RichTextEditorState, StandardDialogEvent,
        StandardDialogEventKind, StatusBar, StatusBarSegment, TextInputState, TextInputValid,
        Titlebar, TokenInput, TokenInputEvent, TokenInputEventKind, TokenInputState,
        TokenInputVerdict,
    },
    window::WindowDecorations,
};

use azul_appkit::l10n::{label, t, t_args, t_label, t_phrase, t_text, Arg, Phrase, Text};

use crate::{
    account::{self, Account},
    compose::{self, ComposeFields, ComposeKind, DraftNow, SendDoubt, StartFields},
    ids, message,
    recovery::{self, Recovery},
    send,
    store::{DriveFolder, MailStore},
    ui_crypt, with_app, MailApp,
};

#[path = "ui_compose_phone.rs"]
mod phone;

/// How far the desktop window's link and attachment rows keep from the left edge: the width of the
/// Send button beside the header fields, px.
const DESKTOP_ROW_INSET: u32 = 96;

/// The settings.json value that remembers the From line typed without an account (the next
/// message window starts with it).
pub(crate) const SET_LOCAL_FROM: &str = "local_from";
/// What the From field asks for without an account (a key of the resources).
const FROM_PLACEHOLDER: &str = "azmail-compose-from-placeholder";

/// A compose window's state.
pub(crate) struct Compose {
    pub(crate) id: u64,
    /// `azmail-compose-<id>`: the window's id (the debug server addresses windows by it).
    pub(crate) window_id: String,
    pub(crate) kind: ComposeKind,
    /// The account it is sent from; `account::LOCAL_ID` without an account (Local Folders:
    /// sent from this computer).
    pub(crate) account_id: String,
    /// The From line (`Name <address>`): the account's, or typed without an account.
    pub(crate) from: String,
    /// The address lines: each recipient a token of its field, kept as `Name <address>`.
    pub(crate) to: String,
    pub(crate) cc: String,
    pub(crate) bcc: String,
    /// What is typed in the To / Cc / Bcc field and not a token yet (it goes with Send).
    pub(crate) to_typed: String,
    pub(crate) cc_typed: String,
    pub(crate) bcc_typed: String,
    pub(crate) subject: String,
    /// The body: the shared rich-text editor's state (its document, its ONE undo history, the
    /// caret), as its `on_change` last handed it over.
    pub(crate) body: RichTextEditorState,
    pub(crate) in_reply_to: Option<String>,
    pub(crate) references: Vec<String>,
    pub(crate) attachments: Vec<AttachedFile>,
    /// This mail goes to the recipients of an Outbox entry that did not get it.
    pub(crate) resend: Option<Resend>,
    /// The draft this mail was last saved as (its local UID in the Drafts folder).
    pub(crate) draft_uid: Option<u32>,
    pub(crate) status: ComposeStatus,
    /// The Insert Link field is shown, and its text.
    pub(crate) show_link: bool,
    pub(crate) link: String,
    /// The body's selection when the Insert Link field opened (the field takes the focus).
    pub(crate) link_spans: RichTextSpanVec,
    /// Changed since the window opened or the draft was last saved.
    pub(crate) edited: bool,
    /// The window's close was held back: the "Save changes?" bar is shown.
    pub(crate) asking_close: bool,
    /// Discard of a saved draft: the "Delete this draft?" question is shown.
    pub(crate) asking_discard: bool,
    /// "Save" on that bar, or a close while the draft is being saved: the window closes once the
    /// draft is saved.
    pub(crate) close_after_save: bool,
    /// Send was pressed while the draft was being saved: the mail goes once the draft is saved.
    pub(crate) send_after_save: bool,
    /// Send asks about this before it sends: the "Send anyway?" question is shown.
    pub(crate) asking_send: Option<SendDoubt>,
    /// What the user answered "Send Anyway" to: not asked again in this window.
    pub(crate) send_accepted: Vec<SendDoubt>,
    /// The window's close came while the mail was being sent: the send's answer comes to this
    /// window, so the close waits for it (`closes_after_send`).
    pub(crate) close_after_send: bool,
    /// The Message-ID of the draft `draft_uid`: Send / Receive files a draft written here on the
    /// server and gives it another UID while this window is open; the draft is found by this then.
    pub(crate) draft_message_id: String,
    /// The copy on disk that a crash leaves ([`crate::recovery`]), when it was last looked at, and
    /// what it holds.
    pub(crate) recovery: Recovery,
    pub(crate) recovery_seen: Instant,
    pub(crate) recovered: Option<(ComposeFields, usize)>,
    /// A phone's window shows the Cc and Bcc rows (they show whenever one holds a recipient).
    pub(crate) recipients_open: bool,
    /// What a phone's two toolbars measured (`ui_compose_phone.rs`), so the tools that fit stay in them.
    pub(crate) fit_top: azul_appkit::pieces::ToolbarFit,
    pub(crate) fit_bottom: azul_appkit::pieces::ToolbarFit,
    /// Sign and Encrypt.
    pub(crate) crypt: ui_crypt::Switches,
}

/// The recipients of an Outbox entry a window writes to again, and what the window says of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resend {
    pub(crate) again: send::Again,
    pub(crate) said: String,
}

/// A file to attach, read when the mail is saved or sent (on the thread).
#[derive(Debug, Clone)]
pub(crate) struct AttachedFile {
    pub(crate) source: AttachSource,
    pub(crate) name: String,
    pub(crate) size: u64,
}

/// Where an attachment's bytes come from.
#[derive(Debug, Clone)]
pub(crate) enum AttachSource {
    /// A file on this computer, read when the mail is saved or sent.
    File(PathBuf),
    /// A forwarded mail's or a reopened draft's attachment, read when the window opened (a
    /// re-saved draft replaces the file it came from).
    Carried { mime_type: String, bytes: Vec<u8> },
}

/// The attachments a forward or a reopened draft carries on: the open message's, with their
/// bytes (the same file the reading pane shows, read once more).
fn carried_attachments(s: &MailApp, kind: ComposeKind) -> Vec<AttachedFile> {
    if !matches!(kind, ComposeKind::Forward | ComposeKind::Draft | ComposeKind::Again) {
        return Vec::new();
    }
    let Some(open) = s.open.as_ref() else {
        return Vec::new();
    };
    let opened = open.crypt.as_ref().filter(|shown| !shown.parts.is_empty());
    let parts: Vec<message::AttachmentPart> = if let Some(shown) = opened {
        shown.parts.iter().flat_map(|part| message::attachment_parts(part.bytes.expose())).collect()
    } else {
        let Some(store) = s.message_store(&open.folder) else {
            return Vec::new();
        };
        let Ok(bytes) = store.get(&open.entry.path) else {
            return Vec::new();
        };
        message::attachment_parts(&bytes)
    };
    parts
        .into_iter()
        .map(|part| AttachedFile {
            name: part.name,
            size: part.bytes.len() as u64,
            source: AttachSource::Carried {
                mime_type: part.mime_type,
                bytes: part.bytes,
            },
        })
        .collect()
}

/// What the window says under the ribbon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ComposeStatus {
    Editing,
    Saving,
    Saved(String),
    Sending,
    /// In the Outbox: sent with the next Send / Receive.
    Queued(String),
    Failed(String),
    Problem(String),
}

impl Compose {
    /// What Send and Save take from the window.
    fn fields(&self) -> ComposeFields {
        ComposeFields {
            from: self.from.clone(),
            to: line_with(&self.to, &self.to_typed),
            cc: line_with(&self.cc, &self.cc_typed),
            bcc: line_with(&self.bcc, &self.bcc_typed),
            subject: self.subject.clone(),
            body: self.body.doc.clone(),
            in_reply_to: self.in_reply_to.clone(),
            references: self.references.clone(),
        }
    }

    /// Closing the window asks "Save changes?": the mail was edited since it opened or was last
    /// saved, and it is not on its way out (being sent).
    fn close_asks(&self) -> bool {
        self.edited && !matches!(self.status, ComposeStatus::Sending | ComposeStatus::Queued(_))
    }

    /// Closing the window waits: the mail is being sent, and the answer (sent, in the Outbox,
    /// refused) comes to this window; or its draft is being saved and nothing was typed since (a
    /// save that fails must still have a window to say so).
    fn close_waits(&self) -> bool {
        match self.status {
            ComposeStatus::Sending => true,
            ComposeStatus::Saving => !self.edited,
            _ => false,
        }
    }

    /// Where the caret starts: in To for a message to nobody yet, in the text for an answer.
    fn starts_at_to(&self) -> bool {
        matches!(self.kind, ComposeKind::New | ComposeKind::Forward) && self.to.trim().is_empty()
    }

    /// Something changed that no draft and no copy holds yet: what the copy a crash leaves is
    /// written of. `None`: nothing to write (untouched, saved, or on its way out).
    fn unkept(&self) -> Option<(ComposeFields, usize)> {
        if !self.close_asks() {
            return None;
        }
        let now = (self.fields(), self.attachments.len());
        (self.recovered.as_ref() != Some(&now)).then_some(now)
    }

    /// Whether the answer `done` to Send closes the window: a sent mail's always does; a mail
    /// in the Outbox closes it when the user closed it while it was sent (the window says it
    /// waits otherwise); a refusal never does, the window must say why.
    fn closes_after_send(&self, done: &send::SendStatus) -> bool {
        match done {
            send::SendStatus::Sent { .. } => true,
            send::SendStatus::Queued { .. } => self.close_after_send,
            // Everyone has it, only the copy in Sent Items is missing: nothing to send again.
            send::SendStatus::Undelivered(delivery) => delivery.refused.is_empty(),
            send::SendStatus::Failed { .. } => false,
        }
    }

    /// Some recipients did not get it: from here on the window writes to those only, so Send reaches
    /// nobody twice. The Outbox has the mail, so a close loses nothing and asks nothing.
    fn keep_only_refused(&mut self, delivery: &send::Delivery) {
        let refused: Vec<String> = delivery.refused.iter().map(|r| r.address.clone()).collect();
        let fields = self.fields();
        // What was typed while it was sent is in no mail.
        let sent = self.recovered.take();
        self.edited = sent != Some((fields.clone(), self.attachments.len()));
        self.to = compose::only_these(&fields.to, &refused);
        self.cc = compose::only_these(&fields.cc, &refused);
        self.bcc = compose::only_these(&fields.bcc, &refused);
        for typed in [&mut self.to_typed, &mut self.cc_typed, &mut self.bcc_typed] {
            typed.clear();
        }
        self.resend = Some(Resend {
            said: compose::refused_text(&delivery.refused, &delivery.waiting, delivery.reached.len()),
            again: send::Again {
                entry: delivery.entry.clone(),
                refused,
            },
        });
        self.status = ComposeStatus::Editing;
        self.draft_uid = None;
        self.draft_message_id.clear();
        self.close_after_send = false;
        self.send_after_save = false;
    }

    /// Discard asks first: a saved draft is deleted with it, or something was written that no draft has.
    fn discard_asks(&self) -> Option<DiscardQuestion> {
        if self.draft_uid.is_some() {
            Some(DiscardQuestion::DeleteDraft)
        } else if self.close_asks() && !(compose::is_blank(&self.fields()) && self.attachments.is_empty()) {
            Some(DiscardQuestion::SaveChanges)
        } else {
            None
        }
    }

    /// Whether File > Exit (`quitting`) closes this window now: once, through its own close
    /// guard. A window that asks "Save changes?" or waits for its send's answer is closing
    /// already.
    pub(crate) fn closes_for_quit(&self, quitting: bool) -> bool {
        quitting && !self.asking_close && !self.close_after_send && !self.close_after_save
    }

    /// Sending, or sent to the Outbox: Send would send it twice.
    fn busy(&self) -> bool {
        matches!(
            self.status,
            ComposeStatus::Sending | ComposeStatus::Saving | ComposeStatus::Queued(_)
        )
    }

    /// Written without an account: Local Folders' (its From line is typed).
    fn is_local(&self) -> bool {
        self.account_id == account::LOCAL_ID
    }
}

/// What Discard asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiscardQuestion {
    DeleteDraft,
    SaveChanges,
}

/// Who a new message window writes as: the account shown - the first account while Local
/// Folders are shown - and without any account this computer (`None`: Local Folders). A draft
/// reopened from Local Folders stays theirs.
fn sender_account(s: &MailApp, kind: ComposeKind) -> Option<Account> {
    if let Some(account) = s.current_account() {
        return Some(account.clone());
    }
    if matches!(kind, ComposeKind::Draft | ComposeKind::Again) && s.shows_local() {
        return None;
    }
    s.accounts.first().cloned()
}

/// The From line typed the last time a message was written without an account (empty the
/// first time).
fn remembered_local_from(s: &MailApp) -> String {
    let mut kit = s.kit.clone();
    let from = kit
        .downcast_ref::<azul_appkit::ui::Kit>()
        .and_then(|k| k.settings.get(SET_LOCAL_FROM).map(str::to_string))
        .unwrap_or_default();
    from
}

/// The editor state of a body that is starting: its host is `ids::COMPOSE_BODY` (scripts
/// focus it as `#__azmail_compose_body`; its blocks are `#__azmail_compose_body-<index>`).
fn body_state(doc: RichTextDoc) -> RichTextEditorState {
    let mut state = RichTextEditorState::create(doc);
    state.host_id = ids::COMPOSE_BODY;
    state
}

/// The key a compose window's layout callback carries in its context.
struct ComposeKey(u64);

/// A compose window's callbacks' data: the app and which compose.
struct ComposeRef {
    app: RefAny,
    id: u64,
}

fn compose_ref(app: &RefAny, id: u64) -> RefAny {
    RefAny::new(ComposeRef {
        app: app.clone(),
        id,
    })
}

/// `(app, id)` of a callback's data.
fn target_of(data: &mut RefAny) -> Option<(RefAny, u64)> {
    data.downcast_ref::<ComposeRef>()
        .map(|r| (r.app.clone(), r.id))
}

// ==== Opening ====

/// Opens a compose window for `kind` (Reply / Reply All / Forward / Draft: of the message open
/// in the reading pane) from the account shown - or, without an account, from this computer
/// (Local Folders, the From line typed): writing never needs an account.
pub(crate) fn open_compose(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, kind: ComposeKind) {
    // An encrypted message that is being opened: the window comes when its text is there. One that stays closed: no window.
    if ui_crypt::waits(s, info, &app, kind) {
        return;
    }
    open_compose_from(s, info, app, kind, None);
}

/// Opens a new message window the way a `mailto:` link asked: its recipients, subject and body
/// filled in (the link's own caps are in [`crate::mailto`]).
pub(crate) fn open_mailto(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, link: &crate::mailto::Mailto) {
    let start = StartFields {
        to: link.to.join(", "),
        cc: link.cc.join(", "),
        bcc: link.bcc.join(", "),
        subject: link.subject.clone(),
        ..StartFields::default()
    };
    let body = RichTextDoc::create_from_plain_text(link.body.as_str(), 0);
    open_compose_from(s, info, app, ComposeKind::New, Some((start, body)));
}

/// [`open_compose`], or with `given` header fields and body instead of what `kind` would start
/// with (a `mailto:` link's).
fn open_compose_from(
    s: &mut MailApp,
    info: &mut CallbackInfo,
    app: RefAny,
    kind: ComposeKind,
    given: Option<(StartFields, RichTextDoc)>,
) {
    let original = s.open.as_ref().and_then(|o| o.view.clone());
    let (account_id, from) = match sender_account(s, kind) {
        Some(account) => (account.id.clone(), account.sender()),
        None => {
            // A reopened draft keeps the From line it was saved with.
            let saved = original
                .as_ref()
                .filter(|_| matches!(kind, ComposeKind::Draft | ComposeKind::Again))
                .map(|view| view.from.clone())
                .filter(|from| !from.trim().is_empty());
            let from = saved.unwrap_or_else(|| remembered_local_from(s));
            (String::from(account::LOCAL_ID), from)
        }
    };
    // Who "me" is in a Reply All (never answered to).
    let me = compose::bare_address(&from).unwrap_or_default();
    let carried = carried_attachments(s, kind);
    let (draft_uid, draft_message_id) = match s.open.as_ref().filter(|_| kind == ComposeKind::Draft) {
        Some(open) => (Some(open.entry.uid), open.entry.message_id.clone()),
        None => (None, String::new()),
    };
    // Opened twice (a double tap), a draft would be sent twice: the window that has it stays the one.
    if kind == ComposeKind::Draft && is_being_written(&s.composes, &account_id, draft_uid, &draft_message_id) {
        s.notice = t("azmail-notice-draft-open");
        return;
    }
    let resend = match kind {
        ComposeKind::Again => {
            let Some(resend) = resend_of_open(s) else {
                return;
            };
            let entry = &resend.again.entry;
            if s.composes.iter().any(|c| c.resend.as_ref().is_some_and(|r| r.again.entry == *entry)) {
                s.notice = t("azmail-notice-draft-open");
                return;
            }
            Some(resend)
        }
        _ => None,
    };
    let given_body = given.as_ref().is_some_and(|(_, body)| !body.to_plain_text().as_str().trim().is_empty());
    let header_date = |date: &str| compose::header_date_in(date, &chrono::Local);
    let (start, body) = match (given, kind, original.as_ref()) {
        (Some(given), _, _) => given,
        (None, ComposeKind::Reply | ComposeKind::ReplyAll, Some(view)) => {
            let fields = compose::reply_fields(view, &me, kind == ComposeKind::ReplyAll);
            let header = compose::quote_header(&header_date(&view.date), &crate::ui_preview::sender_line(view));
            (fields, compose::reply_quote(view, &header))
        }
        (None, ComposeKind::Forward, Some(view)) => (
            compose::forward_fields(view),
            compose::forward_quote(view, &header_date(&view.date)),
        ),
        // A draft opens with its HTML part: its formats and links come back with it.
        (None, ComposeKind::Draft, Some(view)) => (compose::draft_fields(view), compose::draft_body(view)),
        (None, ComposeKind::Again, Some(view)) => {
            let refused = resend.as_ref().map(|r| r.again.refused.clone()).unwrap_or_default();
            (compose::again_fields(view, &refused), compose::draft_body(view))
        }
        _ => (StartFields::default(), RichTextDoc::create()),
    };
    // The account's signature under a new message, a reply and a forward (a draft has its own already).
    let body = match kind {
        ComposeKind::Draft | ComposeKind::Again => body,
        _ => compose::signed(body, &send::SendSettings::load(&s.root, &account_id).signature),
    };
    let id = s.next_compose;
    s.next_compose += 1;
    let window_id = format!("azmail-compose-{id}");
    let title = compose::window_title(&start.subject);
    let recovery = Recovery::create(&s.root, &account_id, &s.run_id, id);
    // A `mailto:` link's text is nowhere else: closing the window asks about it.
    let edited = given_body;
    let crypt = ui_crypt::start(s, &account_id, &from, kind);
    s.composes.push(Compose {
        id,
        window_id: window_id.clone(),
        kind,
        account_id,
        from,
        to: start.to,
        cc: start.cc,
        bcc: start.bcc,
        subject: start.subject,
        body: body_state(body),
        in_reply_to: start.in_reply_to,
        references: start.references,
        attachments: carried,
        resend,
        draft_uid,
        draft_message_id,
        recovery,
        recovery_seen: Instant::now(),
        recovered: None,
        status: ComposeStatus::Editing,
        show_link: false,
        link: String::new(),
        link_spans: RichTextSpanVec::from_vec(Vec::new()),
        to_typed: String::new(),
        cc_typed: String::new(),
        bcc_typed: String::new(),
        edited,
        asking_close: false,
        asking_discard: false,
        close_after_save: false,
        send_after_save: false,
        asking_send: None,
        send_accepted: Vec::new(),
        close_after_send: false,
        recipients_open: false,
        fit_top: azul_appkit::pieces::ToolbarFit::default(),
        fit_bottom: azul_appkit::pieces::ToolbarFit::default(),
        crypt,
    });
    let mut window = WindowCreateOptions::create(layout_compose);
    window.window_state.layout_callback.ctx = OptionRefAny::Some(RefAny::new(ComposeKey(id)));
    window.window_state.window_id = AzString::from(window_id.as_str());
    window.window_state.title = AzString::from(title);
    window.window_state.size.dimensions = LogicalSize::create(880.0, 700.0);
    window.window_state.flags.decorations = WindowDecorations::NoTitle;
    window.create_callback = Some(Callback::create(on_compose_created)).into();
    info.create_window(window);
    println!("AZMAIL_COMPOSE_OPEN {window_id} {}", kind.name());
    let _ = app;
}

/// The recipients of the open Outbox mail that did not get it.
pub(crate) fn resend_of_open(s: &MailApp) -> Option<Resend> {
    let open = s.open.as_ref().filter(|open| open.view.is_some())?;
    let entry = s.outbox_waiting.get(&open.entry.path)?;
    resend_of(entry)
}

/// The recipients of `entry` that did not get it; `None` when there is none.
pub(crate) fn resend_of(entry: &send::OutboxEntry) -> Option<Resend> {
    let with = |state: send::RecipientProgress| -> Vec<send::RecipientState> {
        entry.recipients.iter().filter(|r| r.state == state).cloned().collect()
    };
    let refused = with(send::RecipientProgress::Failed);
    if refused.is_empty() {
        return None;
    }
    Some(Resend {
        said: compose::refused_text(
            &refused,
            &with(send::RecipientProgress::Pending),
            with(send::RecipientProgress::Sent).len(),
        ),
        again: send::Again {
            entry: entry.id.clone(),
            refused: refused.into_iter().map(|r| r.address).collect(),
        },
    })
}

/// Whether a message window has the draft `uid` of the account `account_id` open. A Send/Receive gives a draft
/// the server's number while its window is open: it is the same draft by its Message-ID.
fn is_being_written(composes: &[Compose], account_id: &str, uid: Option<u32>, message_id: &str) -> bool {
    uid.is_some()
        && composes.iter().filter(|c| c.account_id == account_id && c.draft_uid.is_some()).any(|c| {
            // With both IDs known they decide: a local number is used again (`compose::is_same_draft`).
            if message_id.is_empty() || c.draft_message_id.is_empty() {
                c.draft_uid == uid
            } else {
                c.draft_message_id == message_id
            }
        })
}

/// Takes the compose at `at` out of the app: its message is saved, sent or let go of, so its copy on
/// disk goes with it.
fn drop_compose(s: &mut MailApp, at: usize) -> Compose {
    let c = s.composes.remove(at);
    c.recovery.finish();
    spelling::closed(s, c.id);
    println!("AZMAIL_COMPOSE_CLOSED {}", c.window_id);
    c
}

/// The compose window is up: once its editor is laid out, the caret goes to the top (above a
/// reply's quote) and the editor takes the focus. The first message window of `--screen
/// compose` / `reply` starts the kit's `--shot` timer: the screenshot is this window's.
extern "C" fn on_compose_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let window_id = info.get_current_window_state().window_id.as_str().to_string();
    let app = data.clone();
    let Some((id, kit, shot)) = data.downcast_ref::<MailApp>().and_then(|s| {
        let id = s.composes.iter().find(|c| c.window_id == window_id).map(|c| c.id)?;
        let screen = matches!(s.screen, crate::args::Screen::Compose | crate::args::Screen::Reply);
        Some((id, s.kit.clone(), screen && id == 1))
    }) else {
        return Update::DoNothing;
    };
    if shot {
        azul_appkit::ui::on_window_created(&kit, &mut info);
    }
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(compose_ref(&app, id), on_caret_timer, get_time.clone())
            .with_interval(Duration::System(SystemTimeDiff::from_millis(40))),
    );
    // Only this window can close itself: File > Exit in the main window sets `quitting`,
    // and this timer closes the window through its own guard.
    info.add_timer(
        TimerId::unique(),
        Timer::create(compose_ref(&app, id), on_quit_watch, get_time)
            .with_interval(Duration::System(SystemTimeDiff::from_millis(QUIT_WATCH_MS))),
    );
    spelling::opened(&app, &mut info, id);
    Update::DoNothing
}

/// How often a window looks whether File > Exit asks it to close.
const QUIT_WATCH_MS: u64 = 400;

/// File > Exit: this message window closes through its own guard (`closes_for_quit`). The same clock
/// keeps the copy a crash leaves (`keep_copy`).
extern "C" fn on_quit_watch(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some((mut app, id)) = target_of(&mut data) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let closes = with_compose(&mut app, id, |s, at, _| s.composes[at].closes_for_quit(s.quitting))
        .unwrap_or(false);
    let mut callback_info = info.callback_info;
    if closes {
        callback_info.close_window();
    } else {
        let _ = with_compose(&mut app, id, |s, at, app| keep_copy(s, at, &mut callback_info, app));
    }
    TimerCallbackReturn::continue_unchanged()
}

/// Writes the copy a crash leaves, on a Thread, when the message changed since the last one.
fn keep_copy(s: &mut MailApp, at: usize, info: &mut CallbackInfo, app: RefAny) {
    let now = Instant::now();
    if !recovery::due(s.composes[at].recovery_seen, now) {
        return;
    }
    s.composes[at].recovery_seen = now;
    let Some(unkept) = s.composes[at].unkept() else {
        return;
    };
    let keep = keep_of(s, at);
    let c = &mut s.composes[at];
    let job = RecoveryJob {
        keep,
        recovery: c.recovery.clone(),
        fields: unkept.0.clone(),
        attachments: c.attachments.clone(),
    };
    c.recovered = Some(unkept);
    info.add_thread(
        ThreadId::unique(),
        Thread::create(RefAny::new(job), app, recovery_thread),
    );
}

/// What the thread that writes the copy is given.
#[derive(Clone)]
struct RecoveryJob {
    /// How the copy of a message with Encrypt on is written.
    keep: ui_crypt::Keep,
    recovery: Recovery,
    fields: ComposeFields,
    attachments: Vec<AttachedFile>,
}

extern "C" fn recovery_thread(mut init: RefAny, _sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some(job) = init
        .downcast_ref::<RecoveryJob>()
        .map(|job| RecoveryJob::clone(&job))
    else {
        return;
    };
    write_copy(&job);
}

/// Writes the copy a crash leaves (blocking).
fn write_copy(job: &RecoveryJob) {
    // A file that is gone by now is left out: the text is what must not be lost.
    let attachments = job
        .attachments
        .iter()
        .filter_map(|file| read_attachment(file).ok())
        .collect();
    let mail = compose::draft_mail(&job.fields, attachments);
    let now = crate::now_unix();
    // Without a key of the own there is no copy: it would lie on the disk unencrypted.
    let bytes = match job.keep.bytes(compose::draft_bytes(&mail, now), now) {
        Ok(bytes) => bytes,
        Err(why) => {
            eprintln!("[azmail] no copy is kept of an encrypted message being written: {why}");
            // Nor the one from before Encrypt was switched on: after a crash it would become a draft, on the server too.
            job.recovery.clear();
            return;
        }
    };
    if let Err(e) = job.recovery.write(&bytes) {
        eprintln!("[azmail] the copy of a message being written could not be written: {e}");
    }
}

/// How the draft and the crash copy of the message at `at` are kept.
fn keep_of(s: &mut MailApp, at: usize) -> ui_crypt::Keep {
    let (account_id, from, crypt) = {
        let c = &s.composes[at];
        (c.account_id.clone(), c.from.clone(), c.crypt.clone())
    };
    ui_crypt::keep(s, &account_id, &from, &crypt)
}

/// File > Exit with message windows open (Outlook asks about each, then quits): every message
/// window closes through its own guard (`on_quit_watch`), and the main window once they are
/// all gone. A Cancel on one of their questions clears `quitting`, and the main window stays.
pub(crate) fn quit_after_messages(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny) {
    s.quitting = true;
    println!("AZMAIL_EXIT_ASKS {}", s.composes.len());
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(app.clone(), on_main_quit_watch, get_time)
            .with_interval(Duration::System(SystemTimeDiff::from_millis(QUIT_WATCH_MS))),
    );
}

/// The main window's half of File > Exit: it closes once no message window is left, and stops
/// watching when a Cancel kept one open.
extern "C" fn on_main_quit_watch(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let state = data.downcast_ref::<MailApp>().map(|s| (s.quitting, s.composes.is_empty()));
    match state {
        Some((true, true)) => {
            let mut callback_info = info.callback_info;
            callback_info.close_window();
            TimerCallbackReturn::terminate_unchanged()
        }
        Some((true, false)) => TimerCallbackReturn::continue_unchanged(),
        _ => TimerCallbackReturn::terminate_unchanged(),
    }
}

/// Puts the caret at the top of the editor once the host is there (a few frames at most).
extern "C" fn on_caret_timer(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let mut callback_info = info.callback_info;
    let dom = DomId { inner: 0 };
    let node = callback_info.get_node_id_by_id_attribute(dom, ids::COMPOSE_BODY);
    if node.into_raw() == 0 {
        return if info.call_count > 50 {
            TimerCallbackReturn::terminate_unchanged()
        } else {
            TimerCallbackReturn::continue_unchanged()
        };
    }
    let host = azul::dom::DomNodeId { dom, node };
    callback_info.set_focus(FocusTarget::Id(host));
    callback_info.reset_editor_content(host, false);
    // A message to nobody yet starts in To, as every mail program has it: the entry is the first
    // thing in the field of an empty address line.
    let to_first = target_of(&mut data)
        .and_then(|(mut app, id)| with_compose(&mut app, id, |s, at, _| s.composes[at].starts_at_to()))
        .unwrap_or(false);
    if to_first {
        let node = callback_info.get_node_id_by_id_attribute(dom, ids::COMPOSE_TO);
        let entry = (node.into_raw() != 0)
            .then(|| callback_info.get_first_child(azul::dom::DomNodeId { dom, node }).into_option())
            .flatten()
            .and_then(|field| callback_info.get_first_child(field).into_option());
        if let Some(entry) = entry {
            callback_info.set_focus(FocusTarget::Id(entry));
        }
    }
    TimerCallbackReturn::terminate_unchanged()
}

// ==== The window ====

/// The compose this window shows (its layout callback's context).
fn compose_id_of(info: &LayoutCallbackInfo) -> Option<u64> {
    let mut ctx = info.get_ctx().into_option()?;
    let id = ctx.downcast_ref::<ComposeKey>().map(|k| k.0);
    id
}

/// The desktop's message window: the title row over the ribbon (Basic Text, Include, Save), the
/// header block with Send beside the fields, the text and the status line.
fn desktop_column(s: &MailApp, c: &Compose, app: &RefAny, azlin: bool) -> Dom {
    let mut document = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;");
    if c.is_local() {
        document.add_child(local_bar(c));
    } else if azlin {
        document.add_child(azlin_bar(c));
    }
    if let Some(bar) = refused_bar(c) {
        document.add_child(bar);
    }
    if let Some(bar) = crypt_bar(s, c, app) {
        document.add_child(bar);
    }
    document.add_child(header_block(c, app));
    if c.show_link {
        document.add_child(link_bar(c, app, DESKTOP_ROW_INSET));
    }
    if !c.attachments.is_empty() {
        document.add_child(attachments_row(c, app, DESKTOP_ROW_INSET));
    }
    document.add_child(editor_dom(c, app));
    let shell = DocumentShell::create(document)
        .office_shell()
        .with_ribbon(compose_ribbon(c, app))
        .with_status_bar(status_bar(c));
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(
            Titlebar::create(compose::window_title(&c.subject))
                .without_border_bottom()
                .dom(),
        )
        .with_child(shell.dom())
}

/// A compose window's layout.
pub(crate) extern "C" fn layout_compose(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    let _mode = info.get_mode();
    let app = data.clone();
    let Some(id) = compose_id_of(&info) else {
        return Dom::create_body();
    };
    let Some(guard) = data.downcast_ref::<MailApp>() else {
        return Dom::create_body();
    };
    let s = &*guard;
    let Some(c) = s.composes.iter().find(|c| c.id == id) else {
        return Dom::create_body()
            .with_child(Dom::create_span_with_text(label("azmail-compose-closed")));
    };
    let azlin = s
        .accounts
        .iter()
        .any(|a| a.id == c.account_id && a.is_azlin());
    let mut column = if azul_appkit::form::phone_of(s.form) {
        // on a phone that draws under its bars the tools stay clear of them and rise with the keyboard
        azul_appkit::shell::clear_of_bars(phone::column(s, c, &app, azlin), &info)
    } else {
        desktop_column(s, c, &app, azlin)
    };
    if c.asking_close {
        column.add_child(save_changes_question(c, &app));
    } else if c.asking_discard {
        column.add_child(discard_question(c, &app));
    } else if let Some(doubt) = c.asking_send {
        column.add_child(send_question(c, &app, doubt));
    }
    Dom::create_body()
        .with_css(crate::WINDOW_BODY_CSS)
        .with_child(
            ShellThemeScope::create(column)
                .with_accent(ShellThemeAccent::Blue)
                .dom(),
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
            compose_ref(&app, id),
            on_compose_key,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::CloseRequested),
            compose_ref(&app, id),
            on_compose_close_requested,
        )
        // A keyring answer the main window waited for arrives here once the main window closed
        // (the engine hands its ops in flight to a window that stays open): the app's one
        // keyring queue goes on, so a later Send / Receive can still read its password.
        .with_callback(
            EventFilter::Window(WindowEventFilter::KeyringResult),
            app,
            crate::on_keyring_result,
        )
}

/// What a ribbon button or a key does in the compose window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComposeAction {
    Send,
    /// The "Send anyway?" question: send all the same.
    SendAnyway,
    /// The "Send anyway?" question: back to the message.
    SendBack,
    Save,
    Discard,
    /// The "Delete this draft?" question: delete it.
    DiscardDraft,
    /// The "Delete this draft?" question: back to the message.
    DiscardBack,
    Bold,
    Italic,
    Underline,
    Bullets,
    Numbering,
    AttachFile,
    ToggleLink,
    InsertLink,
    RemoveAttachment(usize),
    /// A phone's arrow: the window's close request, which asks "Save changes?" when it must.
    Back,
    /// A phone's Cc and Bcc rows open or close.
    ToggleRecipients,
    /// The small menu of the spelling: the check, the languages, their dictionaries.
    Spelling,
    ToggleSign,
    ToggleEncrypt,
    /// The directories of the recipients' domains are asked for their keys.
    FindKeys,
    /// The "Save changes?" bar: save the draft, then close.
    CloseSave,
    /// The "Save changes?" bar: close without saving.
    CloseDiscard,
    /// The "Save changes?" bar: keep the window open.
    CloseCancel,
}

struct ComposeActionRef {
    app: RefAny,
    id: u64,
    action: ComposeAction,
}

fn action_ref(app: &RefAny, id: u64, action: ComposeAction) -> RefAny {
    RefAny::new(ComposeActionRef {
        app: app.clone(),
        id,
        action,
    })
}

fn compose_ribbon(c: &Compose, app: &RefAny) -> Dom {
    // The pieces take keys of the resources (appkit's label).
    let button = |icon: &str, text: &str, action: ComposeAction| {
        RibbonButton::create(icon, label(text)).with_on_click(
            action_ref(app, c.id, action),
            on_compose_action as ButtonOnClickCallbackType,
        )
    };
    let small = |icon: &str, text: &str, action: ComposeAction| {
        RibbonItem::SmallButton(button(icon, text, action))
    };
    // Pressed: what the caret's text and block are. Icon only, named for assistive technology:
    // Outlook 2010's Basic Text group is rows of such buttons (B I U over the list buttons).
    let toggle = |icon: &str, name: &str, action: ComposeAction, on: bool| {
        RibbonItem::SmallButton(button(icon, "", action).with_toggled(on).with_alt(label(name)))
    };
    let row = |items: Vec<RibbonItem>| RibbonItem::Row(RibbonRow::create().with_items(items));
    let body = &c.body;
    let message = RibbonTab::create(label("azmail-compose-tab-message"))
        .with_group(
            RibbonGroup::create(label("azmail-compose-group-basic-text")).with_item(RibbonItem::Column(
                RibbonColumn::create().with_items(vec![
                    row(vec![
                        toggle(
                            "format_bold",
                            "azmail-compose-bold",
                            ComposeAction::Bold,
                            body.is_current_format(RichFormat::Bold),
                        ),
                        toggle(
                            "format_italic",
                            "azmail-compose-italic",
                            ComposeAction::Italic,
                            body.is_current_format(RichFormat::Italic),
                        ),
                        toggle(
                            "format_underlined",
                            "azmail-compose-underline",
                            ComposeAction::Underline,
                            body.is_current_format(RichFormat::Underline),
                        ),
                    ]),
                    row(vec![
                        toggle(
                            "format_list_bulleted",
                            "azmail-compose-bullets",
                            ComposeAction::Bullets,
                            body.is_current_kind(RichBlockKind::Bullet(0)),
                        ),
                        toggle(
                            "format_list_numbered",
                            "azmail-compose-numbering",
                            ComposeAction::Numbering,
                            body.is_current_kind(RichBlockKind::Numbered(0)),
                        ),
                    ]),
                ]),
            )),
        )
        .with_group(
            RibbonGroup::create(label("azmail-compose-group-include"))
                .with_item(RibbonItem::LargeButton(button(
                    "attach_file",
                    "azmail-compose-attach",
                    ComposeAction::AttachFile,
                )))
                .with_item(RibbonItem::SmallButton(
                    button("link", "azmail-compose-link", ComposeAction::ToggleLink)
                        .with_toggled(c.show_link),
                )),
        )
        .with_group(
            RibbonGroup::create(label("spell-title")).with_item(RibbonItem::LargeButton(button("spellcheck", "spell-title", ComposeAction::Spelling))),
        )
        .with_group(
            RibbonGroup::create(label("azmail-crypt-group"))
                .with_item(RibbonItem::SmallButton(
                    button("draw", "azmail-crypt-sign", ComposeAction::ToggleSign).with_toggled(c.crypt.sign),
                ))
                .with_item(RibbonItem::SmallButton(
                    button("lock", "azmail-crypt-encrypt", ComposeAction::ToggleEncrypt).with_toggled(c.crypt.encrypt),
                )),
        )
        .with_group(
            RibbonGroup::create(label("azmail-compose-group-save"))
                .with_item(small("save", "azmail-compose-save-draft", ComposeAction::Save))
                .with_item(small("delete", "azmail-compose-discard", ComposeAction::Discard)),
        );
    Ribbon::create(vec![message]).dom_desktop()
}

/// A compose field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComposeField {
    /// Typed only without an account.
    From,
    To,
    Cc,
    Bcc,
    Subject,
    Link,
}

struct ComposeFieldRef {
    app: RefAny,
    id: u64,
    field: ComposeField,
}

/// A compose field's text input (its changes come back through `on_compose_field`).
fn field_widget(app: &RefAny, id: u64, field: ComposeField, value: &str) -> TextInput {
    TextInput::create()
        .with_text(value)
        .with_on_text_input(
            RefAny::new(ComposeFieldRef {
                app: app.clone(),
                id,
                field,
            }),
            on_compose_field as TextInputOnTextInputCallbackType,
        )
}

/// What is still typed goes with the line on Send (azlin-pim's, shared with AzCalendar's
/// attendees).
pub(crate) use azul_pim::mail_address::line_with;

/// A typed recipient as the address line keeps it: `Name <address>` or the address alone (any
/// host: an account on a test server sends to `postmaster@localhost`); `Err` without an
/// address.
pub(crate) fn address_token(entry: &str) -> Result<String, ()> {
    azul_pim::mail_address::entry_token(entry, true).ok_or(())
}

/// The To, Cc or Bcc field: azul's `TokenInput`, each recipient a token (`x` removes it), what
/// is typed checked as an address when a separator, Enter or Tab ends it.
fn address_input(app: &RefAny, c: &Compose, field: ComposeField, dom_id: AzString) -> Dom {
    let (line, typed, name) = match field {
        ComposeField::To => (&c.to, &c.to_typed, "azmail-compose-to"),
        ComposeField::Cc => (&c.cc, &c.cc_typed, "azmail-compose-cc"),
        _ => (&c.bcc, &c.bcc_typed, "azmail-compose-bcc"),
    };
    let tokens = || {
        azul::vec::StringVec::from_vec(
            azul_pim::mail_address::split_address_line(line)
                .into_iter()
                .map(AzString::from)
                .collect(),
        )
    };
    let target = || {
        RefAny::new(ComposeFieldRef {
            app: app.clone(),
            id: c.id,
            field,
        })
    };
    TokenInput::create(tokens(), label(name))
        .with_state(TokenInputState::create(tokens()).with_text(typed.as_str()))
        .with_on_event(target(), on_address_event as TokenInputOnEventCallbackType)
        .with_on_validate(target(), on_validate_address as TokenInputOnValidateCallbackType)
        .dom()
        .with_id(dom_id)
        .with_css("flex-grow: 1;")
}

fn field_input(app: &RefAny, id: u64, field: ComposeField, value: &str, dom_id: AzString) -> Dom {
    field_widget(app, id, field, value)
        .dom()
        .with_id(dom_id)
        .with_css("flex-grow: 1;")
}

/// Without an account, under the ribbon (where Outlook says what a message window is about):
/// how this mail leaves - from this computer - and, once Send queued it, that it waits in the
/// Outbox and when it goes.
fn local_bar(c: &Compose) -> Dom {
    let bar = match &c.status {
        ComposeStatus::Queued(reason) => InfoBar::create(t_args(
            "azmail-compose-local-queued",
            &[("reason", Arg::from(t_label(reason)))],
        ))
        .with_icon("outbox"),
        _ => InfoBar::create(label("azmail-compose-local-note")).with_icon("info"),
    };
    bar.dom()
}

/// An Azlin account's message, under the ribbon: the drive keeps its draft and its copy, the
/// mail itself leaves from this computer (Azlin never sends mail).
fn azlin_bar(c: &Compose) -> Dom {
    let text = match &c.status {
        ComposeStatus::Queued(reason) => t_args(
            "azmail-compose-azlin-queued",
            &[("reason", Arg::from(t_label(reason)))],
        ),
        _ => t("azmail-compose-azlin-note"),
    };
    InfoBar::create(text).with_icon("info").dom()
}

/// Who did not get the mail this window writes again, and why.
fn refused_bar(c: &Compose) -> Option<Dom> {
    let resend = c.resend.as_ref()?;
    Some(
        InfoBar::create(resend.said.as_str())
            .with_kind(AlertKind::Danger)
            .with_icon("error")
            .dom()
            .with_id(ids::COMPOSE_REFUSED),
    )
}

/// While Encrypt is on: who has no key.
fn crypt_bar(s: &MailApp, c: &Compose, app: &RefAny) -> Option<Dom> {
    let find = (
        action_ref(app, c.id, ComposeAction::FindKeys),
        on_compose_action as ButtonOnClickCallbackType,
    );
    ui_crypt::compose_bar(s, &c.account_id, &c.fields(), &c.crypt, find)
}

/// The word on Send.
fn send_label(c: &Compose) -> &'static str {
    match &c.status {
        ComposeStatus::Sending => "azmail-compose-sending",
        ComposeStatus::Queued(_) => "azmail-compose-queued",
        _ if c.resend.is_some() => "azmail-compose-send-again",
        _ => "azmail-compose-send",
    }
}

/// Send beside the From / To / Cc / Bcc / Subject rows; without an account From is typed.
fn header_block(c: &Compose, app: &RefAny) -> Dom {
    let row = |text: &str, field: Dom| {
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center; margin-bottom: 4px;")
            .with_child(
                Dom::create_span_with_text(label(text))
                    .with_css("width: 64px; flex-shrink: 0; font-size: 13px;"),
            )
            .with_child(field)
    };
    let send = Button::with_type(label(send_label(c)), ButtonType::Primary)
        .with_icon("send")
        .with_on_click(
            action_ref(app, c.id, ComposeAction::Send),
            on_compose_action as ButtonOnClickCallbackType,
        )
        .dom()
        .with_id(ids::COMPOSE_SEND)
        .with_css("width: 72px; min-height: 64px; margin-right: 10px;");
    // An account's address, or - without one - the address the mail is sent from, typed.
    let from = if c.is_local() {
        field_widget(app, c.id, ComposeField::From, &c.from)
            .with_placeholder(label(FROM_PLACEHOLDER))
            .dom()
            .with_id(ids::COMPOSE_FROM)
            .with_css("flex-grow: 1;")
    } else {
        Dom::create_span_with_text(c.from.as_str()).with_css("font-size: 13px;")
    };
    let fields = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1;")
        .with_child(row("azmail-compose-from", from))
        .with_child(row(
            "azmail-compose-to",
            address_input(app, c, ComposeField::To, ids::COMPOSE_TO),
        ))
        .with_child(row(
            "azmail-compose-cc",
            address_input(app, c, ComposeField::Cc, ids::COMPOSE_CC),
        ))
        .with_child(row(
            "azmail-compose-bcc",
            address_input(app, c, ComposeField::Bcc, ids::COMPOSE_BCC),
        ))
        .with_child(row(
            "azmail-compose-subject",
            field_input(app, c.id, ComposeField::Subject, &c.subject, ids::COMPOSE_SUBJECT),
        ));
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; padding: 10px 14px 6px 14px; flex-shrink: 0;")
        .with_child(send)
        .with_child(fields)
}

/// Insert Link: the address, and the button that makes the selection (or the address) a link.
fn link_bar(c: &Compose, app: &RefAny, inset: u32) -> Dom {
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; padding: 0px 14px 6px \
             {inset}px; flex-shrink: 0;"
        ))
        .with_child(
            Dom::create_span_with_text(label("azmail-compose-link-address"))
                .with_css("font-size: 13px; margin-right: 8px;"),
        )
        .with_child(field_input(app, c.id, ComposeField::Link, &c.link, ids::COMPOSE_LINK))
        .with_child(
            Button::create(label("azmail-compose-insert-link"))
                .with_on_click(
                    action_ref(app, c.id, ComposeAction::InsertLink),
                    on_compose_action as ButtonOnClickCallbackType,
                )
                .dom()
                .with_css("margin-left: 8px;"),
        )
}

/// "Do you want to save changes to this message?" when an edited message's window is closed:
/// the standard question (a `MessageBox` in a `Modal`, as Outlook asks in a dialog).
fn save_changes_question(c: &Compose, app: &RefAny) -> Dom {
    let question = MessageBox::create(
        MessageBoxKind::Question,
        label("azmail-compose-save-question"),
        label("azmail-compose-save-question-detail"),
    )
    .with_buttons(
        vec![
            label("azmail-acct-save"),
            label("azmail-compose-dont-save"),
            label("kit-button-cancel"),
        ],
        0,
    )
    .with_on_event(
        compose_ref(app, c.id),
        on_save_changes_answer as StandardDialogOnEventCallbackType,
    );
    Modal::create(question.dom())
        .with_title("AzMail")
        .with_open(true)
        .with_on_close(
            compose_ref(app, c.id),
            on_save_changes_dismissed as ModalOnCloseCallbackType,
        )
        .dom()
}

/// "Delete this draft?" when Discard is pressed on a message that is saved in Drafts.
fn discard_question(c: &Compose, app: &RefAny) -> Dom {
    let question = MessageBox::create(
        MessageBoxKind::Question,
        label("azmail-compose-ask-discard"),
        label("azmail-compose-ask-discard-detail"),
    )
    .with_buttons(
        vec![label("azmail-compose-delete-draft"), label("kit-button-cancel")],
        1,
    )
    .with_on_event(
        compose_ref(app, c.id),
        on_discard_answer as StandardDialogOnEventCallbackType,
    );
    Modal::create(question.dom())
        .with_title("AzMail")
        .with_open(true)
        .with_on_close(
            compose_ref(app, c.id),
            on_discard_question_dismissed as ModalOnCloseCallbackType,
        )
        .dom()
}

/// "Send without a subject?", "Send without an attachment?", "Send unencrypted?": asked before the mail goes.
fn send_question(c: &Compose, app: &RefAny, doubt: SendDoubt) -> Dom {
    let (question, detail, yes) = match doubt {
        SendDoubt::NoSubject => ("azmail-compose-ask-no-subject", "azmail-compose-ask-no-subject-detail", "azmail-compose-send-anyway"),
        SendDoubt::NoAttachment => ("azmail-compose-ask-no-attachment", "azmail-compose-ask-no-attachment-detail", "azmail-compose-send-anyway"),
        SendDoubt::NoOwnKey => ("azmail-crypt-ask-no-own-key", "azmail-crypt-ask-no-own-key-detail", "azmail-crypt-send-clear"),
        SendDoubt::NoKey => ("azmail-crypt-ask-no-key", "azmail-crypt-ask-no-key-detail", "azmail-crypt-send-clear"),
        SendDoubt::KeyChanged => ("azmail-crypt-ask-key-changed", "azmail-crypt-ask-key-changed-detail", "azmail-crypt-take-and-send"),
        SendDoubt::InClear => ("azmail-crypt-ask-in-clear", "azmail-crypt-ask-in-clear-detail", "azmail-crypt-send-clear"),
    };
    let question = MessageBox::create(MessageBoxKind::Question, label(question), label(detail))
        .with_buttons(
            vec![label(yes), label("kit-button-cancel")],
            1,
        )
        .with_on_event(
            compose_ref(app, c.id),
            on_send_answer as StandardDialogOnEventCallbackType,
        );
    Modal::create(question.dom())
        .with_title("AzMail")
        .with_open(true)
        .with_on_close(
            compose_ref(app, c.id),
            on_send_question_dismissed as ModalOnCloseCallbackType,
        )
        .dom()
}

/// The copy of a draft on an IMAP account's server that is to go with the next Send/Receive.
enum ServerDraft {
    None,
    /// The server's number of it.
    Uid(u32),
    /// Written here, and filed on the server a moment ago by a Send/Receive that has not fetched it yet: known by
    /// its Message-ID only.
    Filed(String),
}

/// The server's copy of the draft, asked before the draft is taken out here.
fn server_draft(job: &OutgoingJob, draft: DraftNow) -> ServerDraft {
    if job.azlin.is_some() || job.account_id == crate::account::LOCAL_ID {
        return ServerDraft::None;
    }
    match draft {
        DraftNow::Here(uid) if uid < send::LOCAL_UID_FLOOR => ServerDraft::Uid(uid),
        DraftNow::Away if !job.draft_message_id.is_empty() => ServerDraft::Filed(job.draft_message_id.clone()),
        // Never saved, or written here and not filed yet.
        _ => ServerDraft::None,
    }
}

/// Notes that the server's copy is to go.
fn note_server_draft(store: &MailStore, draft: &ServerDraft) {
    let noted = match draft {
        ServerDraft::None => Ok(()),
        ServerDraft::Uid(uid) => crate::imap_actions::note_server_delete(store, *uid),
        ServerDraft::Filed(message_id) => crate::imap_actions::note_filed_draft(store, message_id),
    };
    if let Err(e) = noted {
        eprintln!("[azmail] the server's copy of the draft could not be noted for deletion: {e}");
    }
}

/// The attached files, each with Remove.
fn attachments_row(c: &Compose, app: &RefAny, inset: u32) -> Dom {
    let mut row = Dom::create_div().with_css(format!(
        "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; padding: 0px \
         14px 6px {inset}px; flex-shrink: 0;"
    ));
    row.add_child(
        Dom::create_span_with_text(label("azmail-compose-attached"))
            .with_css("font-size: 13px; margin-right: 8px;"),
    );
    for (i, file) in c.attachments.iter().enumerate() {
        row.add_child(
            // azul's one byte-size format (the reading pane's attachments use it too).
            Dom::create_span_with_text(format!(
                "{} ({})",
                file.name,
                azul_appkit::l10n::decimal(azul::file::DiskSpace::format_bytes(file.size).as_str())
            ))
                .with_css("font-size: 13px; margin-right: 4px;"),
        );
        row.add_child(
            Button::create(label("azmail-compose-remove"))
                .with_on_click(
                    action_ref(app, c.id, ComposeAction::RemoveAttachment(i)),
                    on_compose_action as ButtonOnClickCallbackType,
                )
                .dom()
                .with_css("margin-right: 12px;"),
        );
    }
    row
}

/// The editor: the shared rich-text editor on paper in the app's mode (the editor's quote and
/// rule colours follow the mode, so a white paper hid the quote in the dark mode); every change
/// comes back through `on_compose_body_change`.
fn editor_dom(c: &Compose, app: &RefAny) -> Dom {
    let editor = RichTextEditor::create(c.body.clone())
        .with_id(ids::COMPOSE_BODY)
        .with_accessibility_name(label("azmail-compose-body"))
        .with_paragraph_spacing(0.0)
        .with_on_change(
            compose_ref(app, c.id),
            on_compose_body_change as RichTextEditorOnChangeCallbackType,
        );
    // The message is running text: flat's sans, flora's serif (the `system:serif` role is
    // flora's Garamond under flora).
    let paper = Dom::create_div()
        .with_css(
            "display: flex; flex-direction: column; flex-grow: 1; min-height: 160px; \
             background: system:background; color: system:text; font-family: sans-serif; \
             overflow-y: auto; @theme(flora) { font-family: system:serif; }",
        )
        .with_child(spelling::with_menu(editor.content_dom(), c, app));
    Dom::create_div()
        .with_css(
            "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; padding: 0px \
             14px 14px 14px;",
        )
        .with_child(paper)
}

/// The status line: what Save / Send did.
fn status_bar(c: &Compose) -> Dom {
    let text = match &c.status {
        ComposeStatus::Editing => t(match c.kind {
            ComposeKind::Reply | ComposeKind::ReplyAll => "azmail-cmd-reply",
            ComposeKind::Forward => "azmail-cmd-forward",
            ComposeKind::Draft => "azmail-compose-draft",
            ComposeKind::Again => "azmail-compose-send-again",
            ComposeKind::New => "azmail-compose-new",
        }),
        ComposeStatus::Saving => t("azmail-compose-saving"),
        ComposeStatus::Saved(at) => t_args("azmail-compose-saved", &[("time", Arg::from(at.as_str()))]),
        ComposeStatus::Sending => t("azmail-compose-sending"),
        ComposeStatus::Queued(reason) => {
            t_args("azmail-compose-status-queued", &[("reason", Arg::from(t_label(reason)))])
        }
        ComposeStatus::Failed(reason) => {
            t_args("azmail-compose-not-sent", &[("reason", Arg::from(t_label(reason)))])
        }
        ComposeStatus::Problem(text) => text.clone(),
    };
    let mut segments = vec![StatusBarSegment::create(text)];
    if !c.attachments.is_empty() {
        segments.push(StatusBarSegment::create(t_args(
            "azmail-compose-attachments",
            &[("count", Arg::from(c.attachments.len()))],
        )));
    }
    StatusBar::create(segments).dom()
}

// ==== Callbacks ====

/// Runs `f` on the compose `id` (and the app), when it is still open.
fn with_compose<R>(
    app: &mut RefAny,
    id: u64,
    f: impl FnOnce(&mut MailApp, usize, RefAny) -> R,
) -> Option<R> {
    with_app(app, |s, app| {
        let at = s.composes.iter().position(|c| c.id == id)?;
        Some(f(s, at, app))
    })
    .flatten()
}

extern "C" fn on_compose_field(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let target = data
        .downcast_ref::<ComposeFieldRef>()
        .map(|r| (r.app.clone(), r.id, r.field));
    if let Some((mut app, id, field)) = target {
        let text = state.get_text().as_str().to_string();
        let _ = with_compose(&mut app, id, |s, at, _| {
            let c = &mut s.composes[at];
            c.edited |= field != ComposeField::Link;
            match field {
                ComposeField::From => c.from = text,
                ComposeField::To => c.to = text,
                ComposeField::Cc => c.cc = text,
                ComposeField::Bcc => c.bcc = text,
                ComposeField::Subject => c.subject = text,
                ComposeField::Link => c.link = text,
            }
        });
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

/// A recipient added or removed (the line keeps the tokens), the typed text, or a refused entry
/// (the window says why).
extern "C" fn on_address_event(mut data: RefAny, _info: CallbackInfo, event: TokenInputEvent) -> Update {
    let Some((mut app, id, field)) = data
        .downcast_ref::<ComposeFieldRef>()
        .map(|r| (r.app.clone(), r.id, r.field))
    else {
        return Update::DoNothing;
    };
    let tokens: Vec<String> = event
        .state
        .tokens
        .as_slice()
        .iter()
        .map(|token| token.as_str().to_string())
        .collect();
    let typed = event.state.text.as_str().to_string();
    let kind = event.kind;
    let refused = event.message.as_str().to_string();
    let changed = with_compose(&mut app, id, |s, at, _| {
        let c = &mut s.composes[at];
        let (line, slot) = match field {
            ComposeField::To => (&mut c.to, &mut c.to_typed),
            ComposeField::Cc => (&mut c.cc, &mut c.cc_typed),
            _ => (&mut c.bcc, &mut c.bcc_typed),
        };
        let retyped = *slot != typed;
        *slot = typed;
        match kind {
            TokenInputEventKind::Add | TokenInputEventKind::Remove => {
                *line = tokens.join(", ");
                c.edited = true;
            }
            TokenInputEventKind::Refuse => c.status = ComposeStatus::Problem(refused),
            _ => {}
        }
        // An address typed and not ended yet goes with Send: closing the window must not lose it.
        c.edited |= retyped;
    });
    match (changed, kind) {
        (Some(()), TokenInputEventKind::Open) | (None, _) => Update::DoNothing,
        _ => Update::RefreshDom,
    }
}

/// A recipient is a token only when it holds an address: as the line keeps it, else refused
/// with the entry as typed.
extern "C" fn on_validate_address(_data: RefAny, _info: CallbackInfo, token: AzString) -> TokenInputVerdict {
    match address_token(token.as_str()) {
        Ok(entry) => TokenInputVerdict::create_accepted(AzString::from(entry)),
        Err(()) => TokenInputVerdict::create_refused(AzString::from(t_args(
            "azmail-compose-not-an-address",
            &[("entry", Arg::from(token.as_str()))],
        ))),
    }
}

/// The editor's new state (typing, Enter, a paste, a format, an undo): the compose keeps it.
extern "C" fn on_compose_body_change(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: RichTextEditorState,
) -> Update {
    let Some((mut app, id)) = target_of(&mut data) else {
        return Update::DoNothing;
    };
    let _ = with_compose(&mut app, id, |s, at, _| {
        let c = &mut s.composes[at];
        let changed = c.body.doc != state.doc;
        c.edited |= changed;
        c.body = state;
        if changed {
            spelling::typed(s, at, &mut info);
        }
    });
    Update::DoNothing
}

/// Ctrl/Cmd+Enter sends, Ctrl/Cmd+S saves the draft (Ctrl/Cmd+B / I / U - at a caret and over
/// a selection - are the editor's own).
extern "C" fn on_compose_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, id)) = target_of(&mut data) else {
        return Update::DoNothing;
    };
    let keyboard = info.get_current_keyboard_state();
    let modifiers = info.get_key_modifiers();
    if !modifiers.primary_down() {
        return Update::DoNothing;
    }
    let action = match keyboard.current_virtual_keycode.into_option() {
        Some(VirtualKeyCode::Return) => ComposeAction::Send,
        Some(VirtualKeyCode::S) => ComposeAction::Save,
        _ => return Update::DoNothing,
    };
    info.prevent_default();
    run_compose_action(&mut app, &mut info, id, action)
}

/// The window is being closed (its close button, Alt+F4, `close_window`): an edited message
/// holds the close back (`prevent_window_close`) and asks "Save changes?"; otherwise its
/// compose goes. The decision reads the compose as it is NOW, so a close the app asks for
/// itself after dropping or sending the mail (Discard, "Don't Save", sent) always passes.
extern "C" fn on_compose_close_requested(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, id)) = target_of(&mut data) else {
        return Update::DoNothing;
    };
    let held = with_compose(&mut app, id, |s, at, _| {
        if s.composes[at].close_waits() {
            // The answer of the send (or of the save) comes to this window: it closes once it is
            // there.
            let c = &mut s.composes[at];
            if matches!(c.status, ComposeStatus::Saving) {
                c.close_after_save = true;
            } else {
                c.close_after_send = true;
            }
            println!("AZMAIL_COMPOSE_CLOSE_WAITS {}", s.composes[at].window_id);
            return true;
        }
        if s.composes[at].close_asks() {
            s.composes[at].asking_close = true;
            println!("AZMAIL_COMPOSE_ASK_SAVE {}", s.composes[at].window_id);
            return true;
        }
        let _ = drop_compose(s, at);
        false
    })
    .unwrap_or(false);
    if !held {
        return Update::DoNothing;
    }
    // Last: the veto rides on whatever window state this callback queued.
    info.prevent_window_close();
    Update::RefreshDom
}

/// The answer to "Save changes?": Save (button 0) saves the draft and then closes, Don't Save
/// (1) closes, Cancel (2, Escape) keeps the window.
extern "C" fn on_save_changes_answer(
    mut data: RefAny,
    mut info: CallbackInfo,
    event: StandardDialogEvent,
) -> Update {
    let Some((mut app, id)) = target_of(&mut data) else {
        return Update::DoNothing;
    };
    let action = match (event.kind, event.index) {
        (StandardDialogEventKind::Button, 0) => ComposeAction::CloseSave,
        (StandardDialogEventKind::Button, 1) => ComposeAction::CloseDiscard,
        (StandardDialogEventKind::Button | StandardDialogEventKind::Cancel, _) => {
            ComposeAction::CloseCancel
        }
        _ => return Update::DoNothing,
    };
    run_compose_action(&mut app, &mut info, id, action)
}

/// The question's modal was closed (its close button, Escape): Cancel.
extern "C" fn on_save_changes_dismissed(mut data: RefAny, mut info: CallbackInfo, _state: ModalState) -> Update {
    let Some((mut app, id)) = target_of(&mut data) else {
        return Update::DoNothing;
    };
    run_compose_action(&mut app, &mut info, id, ComposeAction::CloseCancel)
}

/// The answer to "Send anyway?": Send Anyway (button 0) sends, Cancel (1, Escape) goes back.
extern "C" fn on_send_answer(mut data: RefAny, mut info: CallbackInfo, event: StandardDialogEvent) -> Update {
    let Some((mut app, id)) = target_of(&mut data) else {
        return Update::DoNothing;
    };
    let action = match (event.kind, event.index) {
        (StandardDialogEventKind::Button, 0) => ComposeAction::SendAnyway,
        (StandardDialogEventKind::Button | StandardDialogEventKind::Cancel, _) => ComposeAction::SendBack,
        _ => return Update::DoNothing,
    };
    run_compose_action(&mut app, &mut info, id, action)
}

/// The question's modal was closed (its close button, Escape): back to the message.
extern "C" fn on_send_question_dismissed(mut data: RefAny, mut info: CallbackInfo, _state: ModalState) -> Update {
    let Some((mut app, id)) = target_of(&mut data) else {
        return Update::DoNothing;
    };
    run_compose_action(&mut app, &mut info, id, ComposeAction::SendBack)
}

extern "C" fn on_compose_action(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, id, action)) = data
        .downcast_ref::<ComposeActionRef>()
        .map(|r| (r.app.clone(), r.id, r.action))
    else {
        return Update::DoNothing;
    };
    run_compose_action(&mut app, &mut info, id, action)
}

/// The answer to "Delete this draft?": Delete (button 0), Cancel (1, Escape).
extern "C" fn on_discard_answer(mut data: RefAny, mut info: CallbackInfo, event: StandardDialogEvent) -> Update {
    let Some((mut app, id)) = target_of(&mut data) else {
        return Update::DoNothing;
    };
    let action = match (event.kind, event.index) {
        (StandardDialogEventKind::Button, 0) => ComposeAction::DiscardDraft,
        (StandardDialogEventKind::Button | StandardDialogEventKind::Cancel, _) => ComposeAction::DiscardBack,
        _ => return Update::DoNothing,
    };
    run_compose_action(&mut app, &mut info, id, action)
}

/// The question's modal was closed (its close button, Escape): back to the message.
extern "C" fn on_discard_question_dismissed(mut data: RefAny, mut info: CallbackInfo, _state: ModalState) -> Update {
    let Some((mut app, id)) = target_of(&mut data) else {
        return Update::DoNothing;
    };
    run_compose_action(&mut app, &mut info, id, ComposeAction::DiscardBack)
}

/// Runs `command` on the body (after what was typed is folded in); a change marks the message
/// edited.
fn edit_body(s: &mut MailApp, at: usize, info: &mut CallbackInfo, command: RichTextCommand) -> Update {
    let c = &mut s.composes[at];
    let before = c.body.revision;
    let update = c.body.apply_command(*info, command);
    c.edited |= c.body.revision != before;
    c.body.focus(*info);
    spelling::typed(s, at, info);
    update
}

fn run_compose_action(app: &mut RefAny, info: &mut CallbackInfo, id: u64, action: ComposeAction) -> Update {
    with_compose(app, id, |s, at, app| {
        if matches!(action, ComposeAction::RemoveAttachment(_)) {
            s.composes[at].edited = true;
        }
        match action {
            ComposeAction::Bold | ComposeAction::Italic | ComposeAction::Underline => {
                // Over a selection: set, or off again when it is all set (Bold twice is plain
                // again); at a caret: what is typed next.
                let format = match action {
                    ComposeAction::Bold => RichFormat::Bold,
                    ComposeAction::Italic => RichFormat::Italic,
                    _ => RichFormat::Underline,
                };
                edit_body(s, at, info, RichTextCommand::ToggleFormat(format))
            }
            ComposeAction::Bullets | ComposeAction::Numbering => {
                let kind = if action == ComposeAction::Numbering {
                    RichBlockKind::Numbered(0)
                } else {
                    RichBlockKind::Bullet(0)
                };
                edit_body(s, at, info, RichTextCommand::ToggleKind(kind))
            }
            ComposeAction::ToggleLink => {
                let c = &mut s.composes[at];
                c.show_link = !c.show_link;
                // The address field takes the focus: the selection to link is kept now.
                if c.show_link {
                    let _ = c.body.sync(*info);
                    c.link_spans = c.body.get_selection(*info);
                }
                Update::RefreshDom
            }
            ComposeAction::InsertLink => {
                let href = s.composes[at].link.trim().to_string();
                if href.is_empty() {
                    s.composes[at].status =
                        ComposeStatus::Problem(t("azmail-compose-link-first"));
                    return Update::RefreshDom;
                }
                let href = if href.contains("://") || href.starts_with("mailto:") {
                    href
                } else {
                    format!("https://{href}")
                };
                let c = &mut s.composes[at];
                let spans = core::mem::replace(&mut c.link_spans, RichTextSpanVec::from_vec(Vec::new()));
                let before = c.body.revision;
                let _ = c.body.set_link_on(*info, spans, href);
                c.edited |= c.body.revision != before;
                c.show_link = false;
                c.link.clear();
                c.body.focus(*info);
                spelling::typed(s, at, info);
                Update::RefreshDom
            }
            ComposeAction::AttachFile => {
                let _request = FileDialog::open_multiple_files(
                    label("azmail-compose-attach"),
                    OptionString::None,
                    OptionFileTypeList::None,
                    compose_ref(&app, id),
                    on_files_picked as ResumeCallbackType,
                );
                Update::DoNothing
            }
            ComposeAction::RemoveAttachment(i) => {
                let c = &mut s.composes[at];
                if i < c.attachments.len() {
                    c.attachments.remove(i);
                }
                Update::RefreshDom
            }
            ComposeAction::Back => {
                info.close_window();
                Update::DoNothing
            }
            ComposeAction::Spelling => {
                azul_appkit::spelling::open_menu(&s.spelling, info);
                Update::DoNothing
            }
            ComposeAction::ToggleRecipients => {
                let c = &mut s.composes[at];
                c.recipients_open = !c.recipients_open;
                Update::RefreshDom
            }
            ComposeAction::ToggleSign => {
                let c = &mut s.composes[at];
                c.crypt.sign = !c.crypt.sign;
                Update::RefreshDom
            }
            ComposeAction::ToggleEncrypt => {
                let c = &mut s.composes[at];
                c.crypt.encrypt = !c.crypt.encrypt;
                // The copy on disk is written again, encrypted or not.
                c.recovered = None;
                c.edited = true;
                // What was answered about sending it unencrypted was about the other setting.
                c.send_accepted.retain(|doubt| matches!(doubt, SendDoubt::NoSubject | SendDoubt::NoAttachment));
                if matches!(keep_of(s, at), ui_crypt::Keep::Nowhere) {
                    s.composes[at].recovery.clear();
                }
                Update::RefreshDom
            }
            ComposeAction::FindKeys => {
                let c = &s.composes[at];
                let (account_id, fields) = (c.account_id.clone(), c.fields());
                ui_crypt::find_keys(s, info, app, &account_id, &fields);
                Update::DoNothing
            }
            ComposeAction::CloseCancel => {
                s.composes[at].asking_close = false;
                // Outlook's File > Exit stops at a Cancel: the main window stays.
                s.quitting = false;
                Update::RefreshDom
            }
            ComposeAction::SendBack => {
                s.composes[at].asking_send = None;
                Update::RefreshDom
            }
            ComposeAction::DiscardBack => {
                s.composes[at].asking_discard = false;
                Update::RefreshDom
            }
            ComposeAction::Save
            | ComposeAction::Send
            | ComposeAction::SendAnyway
            | ComposeAction::CloseSave
            | ComposeAction::DiscardDraft => {
                let send = matches!(action, ComposeAction::Send | ComposeAction::SendAnyway);
                let step = match action {
                    ComposeAction::Send | ComposeAction::SendAnyway => OutgoingStep::Send,
                    ComposeAction::DiscardDraft => OutgoingStep::Discard,
                    _ => OutgoingStep::Save,
                };
                s.composes[at].asking_discard = false;
                if s.composes[at].busy() {
                    // Send while the draft is being saved: the mail goes once it is.
                    let c = &mut s.composes[at];
                    c.send_after_save |= send && matches!(c.status, ComposeStatus::Saving);
                    return Update::DoNothing;
                }
                if let Some(doubt) = s.composes[at].asking_send.take() {
                    if action == ComposeAction::SendAnyway {
                        if doubt == SendDoubt::KeyChanged {
                            let c = &s.composes[at];
                            let (account_id, fields) = (c.account_id.clone(), c.fields());
                            ui_crypt::take_changed(s, info, &app, &account_id, &fields);
                        } else {
                            s.composes[at].send_accepted.push(doubt);
                        }
                    }
                }
                if action == ComposeAction::CloseSave {
                    let c = &mut s.composes[at];
                    c.asking_close = false;
                    c.close_after_save = true;
                }
                if s.composes[at].body.sync(*info) {
                    s.composes[at].edited = true;
                }
                let fields = s.composes[at].fields();
                let mut seal = None;
                if send {
                    // Refused before anything is written: no recipient, a bad address.
                    if let Err(e) = compose::outgoing(&fields, Vec::new()) {
                        s.composes[at].status = ComposeStatus::Problem(t_phrase(&e.phrase()));
                        return Update::RefreshDom;
                    }
                    // An Azlin account on a banned drive sends nothing (ban contract v1).
                    if let Some(why) = s.sending_refused(&s.composes[at].account_id) {
                        println!("AZMAIL_SEND_REFUSED {}", s.composes[at].window_id);
                        s.composes[at].status = ComposeStatus::Problem(t_text(&why));
                        return Update::RefreshDom;
                    }
                    // No subject, or a text that speaks of an attachment there is none of: asked
                    // once, before anything goes.
                    let c = &mut s.composes[at];
                    if let Some(doubt) = compose::send_doubt(&fields, c.attachments.len(), &c.send_accepted) {
                        c.asking_send = Some(doubt);
                        return Update::RefreshDom;
                    }
                    let (account_id, switches, accepted) = {
                        let c = &s.composes[at];
                        (c.account_id.clone(), c.crypt.clone(), c.send_accepted.clone())
                    };
                    match ui_crypt::order(s, &account_id, &fields, &switches, &accepted, crate::now_unix()) {
                        Ok(order) => seal = order,
                        Err(doubt) => {
                            s.composes[at].asking_send = Some(doubt);
                            return Update::RefreshDom;
                        }
                    }
                }
                let keep = keep_of(s, at);
                // Where it goes: the account's folders - or, written without an account, Local
                // Folders (sent from this computer: no DKIM key, no sign-in).
                let (store_root, dkim_key, relay_key, sign_in) = if s.composes[at].is_local() {
                    (account::account_dir(&s.root, account::LOCAL_ID), None, None, None)
                } else {
                    let Some(acct) = s
                        .accounts
                        .iter()
                        .find(|a| a.id == s.composes[at].account_id)
                        .cloned()
                    else {
                        s.composes[at].close_after_save = false;
                        s.composes[at].status =
                            ComposeStatus::Problem(t("azmail-compose-account-gone"));
                        return Update::RefreshDom;
                    };
                    (
                        account::mail_root(&s.root, &acct),
                        // The DKIM key, when Send / Receive read it from the keyring (or it was
                        // made in this run); without it a signing account's mail waits in the
                        // Outbox.
                        s.dkim_keys.get(&acct.id).cloned().flatten(),
                        // The key of the account's relay service, when it sends through one (read
                        // from the keyring at Send / Receive, or typed in this run).
                        s.relay_keys.get(&acct.id).cloned().flatten(),
                        // The account's password or token, for an account that sends through
                        // its provider's server (submission); without it such mail waits in the
                        // Outbox.
                        s.secrets.get(&acct.id).cloned().or_else(crate::test_secret),
                    )
                };
                // The From line typed without an account starts the next message too.
                if s.composes[at].is_local() && compose::bare_address(&fields.from).is_some() {
                    azul_appkit::ui::set_value(&s.kit, info, SET_LOCAL_FROM, fields.from.trim());
                }
                let account_id = s.composes[at].account_id.clone();
                // An Azlin account's draft goes into its drive too (once it has signed in; a
                // draft saved before stays here until Send/Receive puts it there).
                let azlin = crate::AzlinContext::of(s, &account_id);
                let c = &mut s.composes[at];
                c.status = if send {
                    ComposeStatus::Sending
                } else {
                    ComposeStatus::Saving
                };
                if send {
                    println!("AZMAIL_SEND_START {}", c.window_id);
                    // The thread writes this as the copy a crash leaves, until the Outbox has the mail.
                    c.recovered = Some((fields.clone(), c.attachments.len()));
                } else {
                    // What is typed from here on is not in this draft: it asks again.
                    c.edited = false;
                }
                let job = OutgoingJob {
                    compose_id: c.id,
                    window_id: c.window_id.clone(),
                    root: s.root.clone(),
                    account_id,
                    store_root,
                    fields,
                    attachments: c.attachments.clone(),
                    draft_uid: c.draft_uid,
                    draft_message_id: c.draft_message_id.clone(),
                    step,
                    resend: c.resend.as_ref().map(|r| r.again.clone()),
                    seal,
                    keep,
                    recovery: c.recovery.clone(),
                    dkim_key,
                    relay_key,
                    sign_in,
                    azlin,
                    tls_memory: s.tls_memory.clone(),
                };
                info.add_thread(
                    ThreadId::unique(),
                    Thread::create(RefAny::new(job), app, outgoing_thread),
                );
                Update::RefreshDom
            }
            // On its way out: there is nothing to discard any more, and the mail would go unseen.
            ComposeAction::Discard if matches!(s.composes[at].status, ComposeStatus::Sending) => Update::DoNothing,
            // The draft is being saved or deleted: its answer comes first.
            ComposeAction::Discard if matches!(s.composes[at].status, ComposeStatus::Saving) => Update::DoNothing,
            // One click must not lose what was written.
            ComposeAction::Discard => match s.composes[at].discard_asks() {
                Some(DiscardQuestion::DeleteDraft) => {
                    s.composes[at].asking_discard = true;
                    Update::RefreshDom
                }
                Some(DiscardQuestion::SaveChanges) => {
                    s.composes[at].asking_close = true;
                    Update::RefreshDom
                }
                None => {
                    let _ = drop_compose(s, at);
                    info.close_window();
                    Update::DoNothing
                }
            },
            ComposeAction::CloseDiscard => {
                let _ = drop_compose(s, at);
                info.close_window();
                Update::DoNothing
            }
        }
    })
    .unwrap_or(Update::DoNothing)
}

/// Files picked to attach.
extern "C" fn on_files_picked(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let Some((mut app, id)) = target_of(&mut data) else {
        return Update::DoNothing;
    };
    let Some(picked) = FileOpenMultiResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let paths = picked.paths.as_ref().iter().map(|path| PathBuf::from(path.inner.as_str()));
    let (files, unread) = attachable(paths);
    if files.is_empty() && unread.is_empty() {
        return Update::DoNothing;
    }
    with_compose(&mut app, id, |s, at, _| {
        let c = &mut s.composes[at];
        c.edited |= !files.is_empty();
        c.attachments.extend(files);
        // A file left out without a word would be missing from the mail.
        if !unread.is_empty() {
            c.status = ComposeStatus::Problem(t_args(
                "azmail-compose-not-attached",
                &[("files", Arg::from(unread.join(", ")))],
            ));
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// The picked files that can be attached, and the names of the ones that cannot be read.
fn attachable(paths: impl Iterator<Item = PathBuf>) -> (Vec<AttachedFile>, Vec<String>) {
    let (mut files, mut unread) = (Vec::new(), Vec::new());
    for path in paths {
        let name = path
            .file_name()
            .map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
        let size = std::fs::File::open(&path)
            .and_then(|file| file.metadata())
            .ok()
            .filter(std::fs::Metadata::is_file)
            .map(|meta| meta.len());
        match size {
            Some(size) => files.push(AttachedFile {
                source: AttachSource::File(path),
                name,
                size,
            }),
            None => unread.push(name),
        }
    }
    (files, unread)
}

// ==== Save and Send: on a Thread of the compose window ====

/// What the thread does with the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutgoingStep {
    Save,
    Send,
    /// Delete the saved draft.
    Discard,
}

/// What the thread is given.
#[derive(Clone)]
struct OutgoingJob {
    compose_id: u64,
    window_id: String,
    /// The AzMail folder.
    root: DriveFolder,
    account_id: String,
    /// The account's mail folder (`mail/<folder>/...` under it).
    store_root: DriveFolder,
    fields: ComposeFields,
    attachments: Vec<AttachedFile>,
    /// The draft saved before (replaced by a save, removed once sent), and its Message-ID.
    draft_uid: Option<u32>,
    draft_message_id: String,
    step: OutgoingStep,
    /// The refused recipients of an Outbox entry this mail is for.
    resend: Option<send::Again>,
    /// How the mail is signed and encrypted; `None`: the account has no key.
    seal: Option<crate::crypt::Seal>,
    /// How its draft is kept.
    keep: ui_crypt::Keep,
    /// The copy a crash leaves: it goes once the Outbox has the mail.
    recovery: Recovery,
    /// The DKIM private key for an account that signs (from `MailApp::dkim_keys`).
    dkim_key: Option<crate::account::Secret>,
    /// The key of the account's relay service (from `MailApp::relay_keys`).
    relay_key: Option<crate::account::Secret>,
    /// The sign-in secret for submission (from `MailApp::secrets`).
    sign_in: Option<crate::account::Secret>,
    /// An Azlin account's drive: a saved draft goes there too, a sent one leaves it.
    azlin: Option<crate::AzlinContext>,
    /// The key exchange memory of the app's mail connections.
    tls_memory: azmail_core::tls::TlsMemory,
}

/// What the thread did.
#[derive(Clone)]
enum OutgoingDone {
    Sent(send::SendStatus),
    DraftSaved {
        /// The draft's local UID and Message-ID.
        uid: u32,
        message_id: String,
        /// For an Azlin account its key in the drive (or why it is not there yet).
        uploaded: Option<Result<String, String>>,
        /// The Outbox entry whose refused recipients this was for has let go of them.
        taken_over: bool,
    },
    /// The saved draft is deleted.
    Discarded,
    /// Why not (said on the UI thread).
    Problem(Text),
}

struct OutgoingMessage {
    compose_id: u64,
    window_id: String,
    done: OutgoingDone,
}

extern "C" fn outgoing_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some(job) = init
        .downcast_ref::<OutgoingJob>()
        .map(|job| OutgoingJob::clone(&job))
    else {
        return;
    };
    let done = run_outgoing(&job);
    sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg {
        refany: RefAny::new(OutgoingMessage {
            compose_id: job.compose_id,
            window_id: job.window_id.clone(),
            done,
        }),
        callback: WriteBackCallback {
            cb: on_outgoing_done,
            ctx: OptionRefAny::None,
        },
    }));
}

/// The attached file with its bytes, or why it cannot be read (blocking).
fn read_attachment(file: &AttachedFile) -> Result<send::Attachment, Text> {
    match &file.source {
        // A file the user picked outside the data tree: the kit's one way to read one
        // (a drive at its folder that keeps no manifest).
        AttachSource::File(path) => match azul_appkit::files::read_outside(path) {
            Ok(bytes) => Ok(send::Attachment {
                file_name: file.name.clone(),
                mime_type: compose::mime_type_for(&file.name).to_string(),
                bytes,
            }),
            Err(e) => Err(Phrase::new("azmail-error-read")
                .arg("path", file.name.as_str())
                .arg("why", e.to_string())
                .into()),
        },
        AttachSource::Carried { mime_type, bytes } => Ok(send::Attachment {
            file_name: file.name.clone(),
            mime_type: mime_type.clone(),
            bytes: bytes.clone(),
        }),
    }
}

/// Takes the draft out of Drafts: here, on an IMAP account's server with the next Send/Receive,
/// and in an Azlin account's drive, where its key is `on_drive`. What is to go elsewhere is noted first: a
/// stop in between must not bring the draft back.
fn remove_draft(job: &OutgoingJob, store: &MailStore, draft: DraftNow, on_drive: Option<&str>) -> std::io::Result<()> {
    let on_drive = on_drive.filter(|_| job.azlin.is_some());
    if let Some(key) = on_drive {
        crate::azlin_gone::note(store, key)?;
    }
    note_server_draft(store, &server_draft(job, draft));
    if let DraftNow::Here(uid) = draft {
        compose::delete_draft(store, uid)?;
    }
    if let (Some(context), Some(key)) = (job.azlin.as_ref(), on_drive) {
        use azul_storage::Drive;
        match context.open_drive().and_then(|drive| drive.delete(key).map_err(|e| e.to_string())) {
            Ok(()) => crate::azlin_gone::forget(store, key)?,
            Err(e) => eprintln!("[azmail] the draft {key} goes from the drive with the next Send/Receive: {e}"),
        }
    }
    Ok(())
}

/// The window's draft as it is now - a Send/Receive may have filed it on the server since it was saved - and its
/// key in an Azlin account's drive.
fn draft_now(job: &OutgoingJob, store: &MailStore) -> std::io::Result<(DraftNow, Option<String>)> {
    let draft = compose::current_draft(store, job.draft_uid, &job.draft_message_id)?;
    let key = match draft {
        DraftNow::Here(uid) if job.azlin.is_some() => {
            crate::azlin_sync::remote_of(store, compose::DRAFTS_FOLDER, uid)
        }
        _ => None,
    };
    Ok((draft, key))
}

/// Reads the attachments, then saves the draft or sends (blocking: DNS, SMTP, files).
fn run_outgoing(job: &OutgoingJob) -> OutgoingDone {
    let mut attachments = Vec::with_capacity(job.attachments.len());
    let attached: &[AttachedFile] = match job.step {
        OutgoingStep::Discard => &[],
        OutgoingStep::Save | OutgoingStep::Send => &job.attachments,
    };
    for file in attached {
        match read_attachment(file) {
            Ok(attachment) => attachments.push(attachment),
            Err(why) => return OutgoingDone::Problem(why),
        }
    }
    let now = crate::now_unix();
    let store = MailStore::new(job.store_root.clone());
    if job.step == OutgoingStep::Send {
        // A running Send/Receive keeps this waiting for the Outbox, minutes at worst: until the mail is in it,
        // the copy a crash leaves is the only one.
        let copy = compose::draft_bytes(&compose::draft_mail(&job.fields, attachments.clone()), now);
        let written = job.keep.bytes(copy, now).map_err(|e| e.to_string()).and_then(|copy| job.recovery.write(&copy).map_err(|e| e.to_string()));
        if let Err(e) = written {
            eprintln!("[azmail] the copy of a message being sent could not be written: {e}");
        }
    }
    // An Azlin account's local copy is one Thread's at a time (Send/Receive writes it too).
    let _cache = job.azlin.as_ref().map(|_| crate::azlin_sync::lock_cache());
    // Send asks for its draft once the Outbox has the mail (`kept` below).
    let found = match job.step {
        OutgoingStep::Send => Ok((DraftNow::Never, None)),
        OutgoingStep::Save | OutgoingStep::Discard => draft_now(job, &store),
    };
    let (draft, replaced) = match found {
        Ok(found) => found,
        Err(e) => {
            let key = match job.step {
                OutgoingStep::Discard => "azmail-compose-draft-not-deleted",
                _ => "azmail-compose-draft-not-saved",
            };
            return OutgoingDone::Problem(Phrase::new(key).arg("why", e.to_string()).into());
        }
    };
    let draft_uid = match draft {
        DraftNow::Here(uid) => Some(uid),
        DraftNow::Never | DraftNow::Away => None,
    };
    if job.step == OutgoingStep::Discard {
        return match remove_draft(job, &store, draft, replaced.as_deref()) {
            Ok(()) => OutgoingDone::Discarded,
            Err(e) => OutgoingDone::Problem(
                Phrase::new("azmail-compose-draft-not-deleted").arg("why", e.to_string()).into(),
            ),
        };
    }
    if job.step == OutgoingStep::Save {
        let mail = compose::draft_mail(&job.fields, attachments);
        // A draft of a message with Encrypt on is never written unencrypted, here or on the server.
        let bytes = match job.keep.bytes(compose::draft_bytes(&mail, now), now) {
            Ok(bytes) => bytes,
            Err(_) => return OutgoingDone::Problem(Phrase::new("azmail-crypt-draft-no-key").into()),
        };
        let on_server = server_draft(job, draft);
        return match compose::save_draft(&job.store_root, draft_uid, &bytes, now) {
            Ok(entry) => {
                // An IMAP account's draft the server has: its copy goes at the next Send/Receive.
                note_server_draft(&store, &on_server);
                // The draft has the refused recipients now: the Outbox must not offer them too.
                let forgotten = job
                    .resend
                    .as_ref()
                    .map_or(Ok(()), |again| send::forget_refused(&job.root, &job.account_id, again));
                if let Err(e) = &forgotten {
                    eprintln!("[azmail] the Outbox entry of a mail saved as a draft stays: {e}");
                }
                let uploaded = job.azlin.as_ref().map(|context| {
                    let uploaded = context.open_drive().and_then(|drive| {
                        crate::azlin_sync::upload_message(
                            &drive,
                            &store,
                            compose::DRAFTS_FOLDER,
                            entry.uid,
                            replaced.as_deref(),
                            now,
                        )
                        .map_err(|e| e.to_string())
                    });
                    // Nothing here names the version before any more: it would come back as a second draft.
                    if let (Err(_), Some(old)) = (&uploaded, replaced.as_deref()) {
                        if let Err(e) = crate::azlin_gone::note(&store, old) {
                            eprintln!("[azmail] the draft {old} stays in the drive: {e}");
                        }
                    }
                    uploaded
                });
                OutgoingDone::DraftSaved {
                    uid: entry.uid,
                    message_id: entry.message_id,
                    uploaded,
                    taken_over: forgotten.is_ok(),
                }
            }
            Err(e) => OutgoingDone::Problem(
                Phrase::new("azmail-compose-draft-not-saved").arg("why", e.to_string()).into(),
            ),
        };
    }
    let mail = match compose::outgoing(&job.fields, attachments) {
        Ok(mail) => mail,
        Err(e) => return OutgoingDone::Problem(e.phrase().into()),
    };
    let mut settings = send::SendSettings::load(&job.root, &job.account_id);
    settings.dkim_key = job.dkim_key.clone();
    settings.relay_secret = job.relay_key.clone();
    // Mode B (an Azlin account that sends through its mail server) signs in with the mailbox password, kept like a relay's key.
    // An Azlin account's other secret is the drive's session: no mail server gets it.
    settings.sign_in = if settings.azlin_submission {
        job.relay_key.clone()
    } else {
        job.sign_in.clone()
    };
    settings.trusted_roots = Some(azul_appkit::ui::trusted_roots_pem());
    settings.tls_memory = job.tls_memory.clone();
    settings.jmap = Some(crate::sources::jmap_link());
    // Without an account (Local Folders) it leaves from this computer: their `sending.json`,
    // else straight to the recipients' mail servers.
    // Once the Outbox has it, it is no draft any more (Outlook moves it there), and the copy a crash
    // leaves goes: a stop during the sending must not leave a draft of a mail that goes out by itself.
    let mut kept = || {
        job.recovery.clear();
        // Asked now and not before: the wait for the Outbox can be long, and a Send/Receive files the draft
        // meanwhile and gives its number to the next one.
        let removed = draft_now(job, &store).and_then(|(draft, key)| remove_draft(job, &store, draft, key.as_deref()));
        if let Err(e) = removed {
            eprintln!("[azmail] the draft of a mail that is sent could not be removed: {e}");
        }
    };
    // With a key of its own an account sends what is signed, encrypted, or carries its key.
    if let Some(order) = &job.seal {
        let sealed = match crate::crypt::seal(order, &mail, now) {
            Ok(sealed) => sealed,
            Err(why) => return OutgoingDone::Problem(Phrase::new("azmail-crypt-not-sealed").arg("why", ui_crypt::error_text(&why)).into()),
        };
        let status = send::send_sealed(&job.root, &job.account_id, &settings, &sealed, job.resend.as_ref(), &mut kept);
        return OutgoingDone::Sent(status);
    }
    let status = send::send_again(
        &job.root,
        &job.account_id,
        &settings,
        &mail,
        job.resend.as_ref(),
        &mut kept,
    );
    OutgoingDone::Sent(status)
}

/// The status bar's word once a mail went out.
pub(crate) fn sent_notice(subject: &str) -> String {
    t_args("azmail-sent-notice", &[("subject", Arg::from(subject))])
}

/// Save or Send is done, on the compose window.
extern "C" fn on_outgoing_done(mut app: RefAny, mut payload: RefAny, mut info: CallbackInfo) -> Update {
    let Some((id, window_id, done)) = payload
        .downcast_ref::<OutgoingMessage>()
        .map(|m| (m.compose_id, m.window_id.clone(), m.done.clone()))
    else {
        return Update::DoNothing;
    };
    let mut send_now = false;
    let update = with_app(&mut app, |s, _| {
        let at = s.composes.iter().position(|c| c.id == id);
        let closes = match (&done, at) {
            (OutgoingDone::Sent(status), Some(at)) => s.composes[at].closes_after_send(status),
            _ => false,
        };
        let update = match done {
            OutgoingDone::Sent(send::SendStatus::Sent { message_id }) => {
                println!("AZMAIL_SEND_DONE {window_id} sent {message_id}");
                if let Some(at) = at {
                    let c = drop_compose(s, at);
                    s.notice = sent_notice(&c.subject);
                }
                info.close_window();
                Update::RefreshDomAllWindows
            }
            OutgoingDone::Sent(send::SendStatus::Queued { reason }) => {
                println!("AZMAIL_SEND_DONE {window_id} queued {reason}");
                if let Some(at) = at {
                    let c = &mut s.composes[at];
                    c.status = ComposeStatus::Queued(reason);
                    // Out of Drafts, into the Outbox (`run_outgoing`).
                    c.resend = None;
                    c.draft_uid = None;
                    c.draft_message_id.clear();
                    c.recovery.finish();
                    let account_id = c.account_id.clone();
                    // It waits only for a password the keyring has: the main window's clock runs
                    // Send / Receive, which reads it and empties the Outbox.
                    if crate::send_needs_keyring(s, &account_id) {
                        s.clock.want(&account_id);
                    }
                    s.notice = t_args(
                        "azmail-compose-in-outbox",
                        &[("subject", Arg::from(s.composes[at].subject.as_str()))],
                    );
                    if closes {
                        // Closed while it was sent: the Outbox has it, the window goes.
                        let _ = drop_compose(s, at);
                        info.close_window();
                    }
                }
                Update::RefreshDomAllWindows
            }
            OutgoingDone::Sent(send::SendStatus::Undelivered(delivery)) => {
                println!("AZMAIL_SEND_DONE {window_id} undelivered {}", delivery.text());
                if let Some(at) = at {
                    if closes {
                        let c = drop_compose(s, at);
                        let why = delivery.unfiled.unwrap_or_default();
                        s.notice = t_args(
                            "azmail-sent-unfiled-notice",
                            &[("subject", Arg::from(c.subject.as_str())), ("why", Arg::from(why))],
                        );
                        info.close_window();
                    } else {
                        s.composes[at].keep_only_refused(&delivery);
                        s.notice = s.composes[at].resend.as_ref().map(|r| r.said.clone()).unwrap_or_default();
                    }
                }
                Update::RefreshDomAllWindows
            }
            OutgoingDone::Discarded => {
                println!("AZMAIL_DRAFT_DISCARDED {window_id}");
                if let Some(at) = at {
                    let _ = drop_compose(s, at);
                }
                info.close_window();
                Update::RefreshDomAllWindows
            }
            OutgoingDone::Sent(send::SendStatus::Failed { reason }) => {
                println!("AZMAIL_SEND_DONE {window_id} failed {reason}");
                if let Some(at) = at {
                    let c = &mut s.composes[at];
                    c.status = ComposeStatus::Failed(reason);
                    // A close that waited for the answer stays undone: the window says why
                    // the mail was refused, a new close asks about it (its text is here only,
                    // typed or not: a link's, a forward's).
                    c.close_after_send = false;
                    c.edited = true;
                    c.recovered = None;
                }
                Update::RefreshDomAllWindows
            }
            OutgoingDone::DraftSaved { uid, message_id, uploaded, taken_over } => {
                println!("AZMAIL_DRAFT_SAVED {window_id} {uid}");
                match uploaded {
                    Some(Ok(key)) => println!("AZMAIL_DRAFT_UPLOADED {window_id} {key}"),
                    Some(Err(e)) => {
                        println!("AZMAIL_DRAFT_UPLOAD_FAILED {window_id} {e}");
                        s.notice = t_args("azmail-compose-draft-later", &[("why", Arg::from(t_label(&e)))]);
                    }
                    None => {}
                }
                if let Some(at) = at {
                    let c = &mut s.composes[at];
                    if taken_over {
                        c.resend = None;
                    }
                    c.draft_uid = Some(uid);
                    c.draft_message_id = message_id;
                    c.status = ComposeStatus::Saved(chrono::Local::now().format("%H:%M").to_string());
                    send_now = core::mem::take(&mut c.send_after_save);
                    if !c.edited {
                        c.recovery.clear();
                        c.recovered = None;
                    }
                    // Typed on while it was saved: that is not in the draft, the window stays.
                    if core::mem::take(&mut c.close_after_save) && !c.edited && !send_now {
                        // "Save" on the "Save changes?" bar: saved, so the window goes.
                        let _ = drop_compose(s, at);
                        info.close_window();
                    }
                }
                Update::RefreshDomAllWindows
            }
            OutgoingDone::Problem(text) => {
                if let Some(at) = at {
                    let c = &mut s.composes[at];
                    c.status = ComposeStatus::Problem(t_text(&text));
                    // Neither saved nor sent: this window has the only copy.
                    c.edited = true;
                    c.recovered = None;
                    c.send_after_save = false;
                    c.close_after_save = false;
                    c.close_after_send = false;
                }
                Update::RefreshDom
            }
        };
        // Sent Items, Drafts and the unread counts as the files are now.
        s.reload_folders();
        s.reload_messages();
        update
    })
    .unwrap_or(Update::DoNothing);
    if send_now {
        let _ = run_compose_action(&mut app, &mut info, id, ComposeAction::Send);
    }
    update
}

#[cfg(test)]
#[path = "ui_compose_test.rs"]
mod ui_compose_test;

#[cfg(test)]
#[path = "ui_compose_crypt_test.rs"]
mod ui_compose_crypt_test;

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn compose() -> Compose {
        Compose {
            id: 1,
            window_id: String::from("azmail-compose-1"),
            kind: ComposeKind::Reply,
            account_id: String::from("ada"),
            from: String::from("Ada <ada@example.org>"),
            to: String::from("ben@example.org"),
            cc: String::new(),
            bcc: String::new(),
            subject: String::from("Re: Garden"),
            body: body_state(RichTextDoc::create()),
            in_reply_to: None,
            references: Vec::new(),
            attachments: Vec::new(),
            resend: None,
            draft_uid: None,
            draft_message_id: String::new(),
            recovery: Recovery::create(
                &DriveFolder::outside(std::env::temp_dir().join("azmail-compose-tests")),
                "ada",
                "test",
                1,
            ),
            recovery_seen: Instant::now(),
            recovered: None,
            status: ComposeStatus::Editing,
            show_link: false,
            link: String::new(),
            link_spans: RichTextSpanVec::from_vec(Vec::new()),
            to_typed: String::new(),
            cc_typed: String::new(),
            bcc_typed: String::new(),
            edited: false,
            asking_close: false,
            asking_discard: false,
            close_after_save: false,
            send_after_save: false,
            asking_send: None,
            send_accepted: Vec::new(),
            close_after_send: false,
            recipients_open: false,
            fit_top: azul_appkit::pieces::ToolbarFit::default(),
            fit_bottom: azul_appkit::pieces::ToolbarFit::default(),
            crypt: ui_crypt::Switches::default(),
        }
    }

    #[test]
    fn an_edited_message_asks_before_its_window_closes_a_saved_or_sending_one_does_not() {
        let mut c = compose();
        assert!(!c.close_asks(), "nothing changed since it opened");
        c.edited = true;
        assert!(c.close_asks(), "a typed line would be lost");
        c.status = ComposeStatus::Saved(String::from("10:42"));
        assert!(c.close_asks(), "edited again after the save");
        c.edited = false;
        assert!(!c.close_asks(), "saved as it is");
        c.edited = true;
        c.status = ComposeStatus::Sending;
        assert!(!c.close_asks(), "on its way out");
        c.status = ComposeStatus::Queued(String::from("no route"));
        assert!(!c.close_asks(), "in the Outbox");
        c.status = ComposeStatus::Failed(String::from("refused"));
        assert!(c.close_asks(), "not sent: still the only copy");
    }

    #[test]
    fn closing_a_message_window_while_it_sends_waits_for_the_answer() {
        let mut c = compose();
        assert!(!c.close_waits(), "nothing on its way");
        c.status = ComposeStatus::Sending;
        assert!(c.close_waits(), "the answer comes to this window");
        c.status = ComposeStatus::Queued(String::from("no route"));
        assert!(!c.close_waits(), "already in the Outbox");
    }

    #[test]
    fn a_held_close_goes_once_the_mail_is_sent_or_queued_and_stays_on_a_failure() {
        let sent = send::SendStatus::Sent { message_id: String::from("a@example.org") };
        let queued = send::SendStatus::Queued { reason: String::from("no route") };
        let failed = send::SendStatus::Failed { reason: String::from("refused") };
        let mut c = compose();
        assert!(c.closes_after_send(&sent), "a sent mail's window always goes");
        assert!(!c.closes_after_send(&queued), "the window says it waits in the Outbox");
        c.close_after_send = true;
        assert!(c.closes_after_send(&queued), "closed while sending: the Outbox has it");
        assert!(!c.closes_after_send(&failed), "the window must say why it was refused");
    }

    #[test]
    fn file_exit_closes_each_message_window_through_its_own_guard_once() {
        let mut c = compose();
        assert!(!c.closes_for_quit(false));
        assert!(c.closes_for_quit(true));
        c.asking_close = true;
        assert!(!c.closes_for_quit(true), "it asks Save changes? already");
        c.asking_close = false;
        c.close_after_send = true;
        assert!(!c.closes_for_quit(true), "it closes once the send is answered");
    }
}
