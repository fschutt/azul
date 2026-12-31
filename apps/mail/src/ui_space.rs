//! The page of an account on Azlin servers, in the wizard and in Account Settings: this device comes into the account.
//!
//! Example: Anna has AzDrive on her laptop and adds her mail account in AzMail. AzMail shows a code and six words. In AzDrive she opens the
//! computers of her account, puts the code in, sees the same six words and lets AzMail in. AzDrive shows a line, she puts it into the field here,
//! and AzMail is in the account. What happens then with the storage is [`crate::space_mail`]'s.

use std::sync::Arc;

use azul::{
    callbacks::{ButtonOnClickCallbackType, SegmentedOnChangeCallbackType, TextInputOnTextInputCallbackType},
    prelude::*,
    str::String as AzString,
    widgets::{ButtonType, OnTextInputReturn, Segmented, SegmentedState, TextInputState, TextInputValid},
};
use azul_appkit::{
    l10n::{self, t, t_args, t_phrase, Arg},
    phrase::Phrase,
    qr::QrCode,
    ui::qr_dom,
};

use crate::{
    account::{self, DriveAt},
    compose::header_date_in,
    ids,
    space_mail::{shown, Begun, Coming, Place},
    ui_account::{label, note, AccountEditor},
    with_app, IoJob, MailApp,
};

/// The ways to a drive, in the order of the buttons.
const WAYS: [(DriveAt, &str); 2] = [(DriveAt::Bucket, "azmail-space-way-token"), (DriveAt::Servers, "azmail-space-way-account")];

/// A module of the code's squares, in px.
const MODULE_PX: usize = 3;

/// From when on this device counts in the account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "encryption"), allow(dead_code, reason = "a build without the encryption is in no account"))]
pub(crate) enum Counts {
    Now,
    /// A colleague has let it in, and the person can say no until this time, in seconds since 1970. `None`: the servers do not say until when.
    From(Option<u64>),
}

/// What happens with the account that this device is in when the storage says that it is closed. A server has no proof for that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IfClosed {
    /// The page asks the person.
    Ask,
    /// She wants it gone from this device: its keys are deleted.
    Remove,
}

/// Why there is no code for this device.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "encryption"), allow(dead_code, reason = "a build without the encryption is in no account"))]
pub(crate) enum NotBegun {
    /// The device that is here still counts, and so many of its files have not reached the servers.
    StillSends(usize),
    /// The storage says that the account of this device is closed ([`IfClosed::Ask`]).
    Closed,
    Other(Phrase),
}

/// Why the line did not bring this device into the account.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "encryption"), allow(dead_code, reason = "a build without the encryption reads no line"))]
pub(crate) enum NotConnected {
    /// It is not the line of the other computer.
    NotTheLine,
    /// The other computer has not let this one in.
    NotLetIn,
    Other(Phrase),
}

/// How far this device has come.
#[derive(Clone, Default)]
enum Way {
    #[default]
    Out,
    /// The code is on the page.
    Shown(Arc<Coming>),
    In(Counts),
    /// The account that this device is in is closed, and the page asks whether it shall go.
    Closed,
}

/// The page's state.
#[derive(Default)]
pub(crate) struct Page {
    /// The mail account it is about. Another address in the form is another account.
    account_id: String,
    way: Way,
    /// The line of the other computer, as typed.
    line: String,
    /// A thread is at work.
    busy: bool,
}

impl Page {
    /// The page of an account that is saved: its device is in the account.
    pub(crate) fn of_saved(account_id: &str) -> Page {
        Page {
            account_id: account_id.to_string(),
            way: Way::In(Counts::Now),
            ..Page::default()
        }
    }

    /// Whether the device of this mail account has done its part. One that still has to wait goes on by itself with Send / Receive.
    pub(crate) fn is_in(&self, account_id: &str) -> bool {
        self.counts(account_id).is_some()
    }

    /// From when on the device of this mail account counts. `None`: it is not in the account.
    fn counts(&self, account_id: &str) -> Option<Counts> {
        match self.way {
            Way::In(counts) if self.account_id == account_id => Some(counts),
            Way::In(_) | Way::Shown(_) | Way::Out | Way::Closed => None,
        }
    }

    /// Whether the page asks about the closed account of this mail account's device.
    fn asks_about_closed(&self, account_id: &str) -> bool {
        matches!(self.way, Way::Closed) && self.account_id == account_id
    }

    /// The code that is on the page now, when it is this account's.
    fn coming(&self, account_id: &str) -> Option<&Arc<Coming>> {
        match &self.way {
            Way::Shown(coming) if self.account_id == account_id => Some(coming),
            Way::Shown(_) | Way::Out | Way::In(_) | Way::Closed => None,
        }
    }

    /// A thread has answered for `account_id`. What it says about an account that is not on the page any more counts no more.
    fn answered(&mut self, account_id: &str) -> bool {
        if self.account_id != account_id {
            return false;
        }
        self.busy = false;
        true
    }

    fn begun(&mut self, account_id: &str, begun: Result<Begun, NotBegun>) -> Result<(), String> {
        if !self.answered(account_id) {
            return Ok(());
        }
        self.way = match begun {
            Ok(Begun::In(counts)) => Way::In(counts),
            Ok(Begun::Shown(coming)) => Way::Shown(coming),
            Err(NotBegun::Closed) => Way::Closed,
            Err(NotBegun::StillSends(files)) => return Err(t_args("azmail-space-still-sends", &[("count", Arg::from(files))])),
            Err(NotBegun::Other(why)) => return Err(t_phrase(&why)),
        };
        Ok(())
    }

    fn heard(&mut self, account_id: &str, heard: Result<Counts, NotConnected>) -> Result<(), String> {
        if !self.answered(account_id) {
            return Ok(());
        }
        match heard {
            Ok(counts) => {
                self.way = Way::In(counts);
                self.line.clear();
                Ok(())
            }
            Err(NotConnected::NotTheLine) => Err(t("azmail-space-no-line")),
            Err(NotConnected::NotLetIn) => Err(t("azmail-space-not-let-in")),
            Err(NotConnected::Other(why)) => Err(t_phrase(&why)),
        }
    }
}

/// What a button does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Does {
    /// A code, the first one or a new one.
    Connect,
    /// The closed account goes from this device, and then there is a code.
    Remove,
    CopyCode,
    Continue,
}

struct Press {
    app: RefAny,
    does: Does,
}

fn button(app: &RefAny, key: &str, kind: ButtonType, does: Does, is_busy: bool) -> Dom {
    let press = RefAny::new(Press { app: app.clone(), does });
    let mut button = Button::with_type(l10n::label(key), kind).with_on_click(press, on_press as ButtonOnClickCallbackType);
    if is_busy {
        button = button.with_disabled(l10n::label("azmail-space-connecting"));
    }
    button.dom().with_css("margin-right: 8px;")
}

fn row(children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; margin-top: 12px;")
        .with_children(DomVec::from(children))
}

/// The id that the address in the form gives. It is empty while there is no address.
fn account_id_of(editor: &AccountEditor) -> String {
    account::account_id(&editor.form.email).unwrap_or_default()
}

/// What the page says about a device that was let in.
fn stand(counts: Counts) -> String {
    let when = match counts {
        Counts::Now => return t("azmail-space-connected"),
        Counts::From(None) => return t("azmail-space-counts-later"),
        Counts::From(Some(when)) => when,
    };
    t_args("azmail-space-counts-from", &[("when", Arg::from(day_of(when)))])
}

/// The day and the time here, of a time in seconds since 1970. Empty for one that no calendar has.
pub(crate) fn day_of(when: u64) -> String {
    let when = i64::try_from(when).ok().and_then(|when| chrono::DateTime::from_timestamp(when, 0));
    when.map(|when| header_date_in(&when.to_rfc3339(), &chrono::Local)).unwrap_or_default()
}

/// The choice between a drive token and an account, above the fields of each.
pub(crate) fn ways(at: DriveAt, app: &RefAny) -> Dom {
    let words: Vec<AzString> = WAYS.iter().map(|(_, key)| l10n::label(key)).collect();
    let selected = WAYS.iter().position(|(way, _)| *way == at).unwrap_or_default();
    Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(label("azmail-space-way"))
        .with_child(
            Segmented::create(words)
                .with_selected_index(selected)
                .with_on_change(app.clone(), on_way as SegmentedOnChangeCallbackType)
                .dom()
                .with_id(ids::SPACE_WAY),
        )
}

/// The page of an account on Azlin servers, below [`ways`].
pub(crate) fn fields(editor: &AccountEditor, app: &RefAny) -> Dom {
    let page = &editor.space;
    let id = account_id_of(editor);
    let mut lines = Vec::new();
    if let Some(coming) = page.coming(&id) {
        let (code, words) = shown(coming);
        let squares = code.lines().filter_map(|line| QrCode::encode(line.as_bytes()).ok());
        let squares: Vec<Dom> = squares.map(|symbol| qr_dom(&symbol, MODULE_PX).with_css("margin: 6px;")).collect();
        lines.extend([
            note("azmail-space-how"),
            row(squares).with_id(ids::SPACE_CODE),
            Dom::create_span_with_text(AzString::from(words))
                .with_css("font-size: 18px; font-weight: bold; margin-top: 10px; user-select: text;")
                .with_id(ids::SPACE_WORDS),
            row(vec![
                button(app, "azmail-space-copy-code", ButtonType::Default, Does::CopyCode, false).with_id(ids::SPACE_COPY),
                button(app, "azmail-space-new-code", ButtonType::Default, Does::Connect, page.busy).with_id(ids::SPACE_NEW_CODE),
            ]),
            label("azmail-space-line"),
            TextInput::create()
                .with_text(AzString::from(page.line.as_str()))
                .with_placeholder(AzString::from("azlin://…"))
                .with_accessibility_name(l10n::label("azmail-space-line"))
                .with_on_text_input(app.clone(), on_line as TextInputOnTextInputCallbackType)
                .dom()
                .with_id(ids::SPACE_LINE),
            row(vec![button(app, "azmail-space-continue", ButtonType::Primary, Does::Continue, page.busy).with_id(ids::SPACE_CONTINUE)]),
        ]);
    } else if page.asks_about_closed(&id) {
        lines.extend([
            note("azmail-space-closed"),
            row(vec![button(app, "azmail-space-remove", ButtonType::Danger, Does::Remove, page.busy).with_id(ids::SPACE_REMOVE)]),
        ]);
    } else {
        let key = match page.counts(&id) {
            Some(counts) => {
                lines.push(note(&stand(counts)));
                "azmail-space-connect-again"
            }
            None => "azmail-space-connect",
        };
        lines.push(row(vec![button(app, key, ButtonType::Default, Does::Connect, page.busy).with_id(ids::SPACE_CONNECT)]));
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_children(DomVec::from(lines))
}

extern "C" fn on_way(mut data: RefAny, _info: CallbackInfo, state: SegmentedState) -> Update {
    with_app(&mut data, |s, _| {
        if let (Some(editor), Some((way, _))) = (s.editor.as_mut(), WAYS.get(state.selected_index)) {
            editor.form.drive_at = *way;
            editor.error.clear();
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_line(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let update = with_app(&mut data, |s, _| {
        if let Some(editor) = s.editor.as_mut() {
            editor.space.line = state.get_text().as_str().to_string();
        }
        Update::DoNothing
    });
    OnTextInputReturn {
        update: update.unwrap_or(Update::DoNothing),
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, does)) = data.downcast_ref::<Press>().map(|p| (p.app.clone(), p.does)) else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| {
        if does == Does::CopyCode {
            let code = s.editor.as_ref().and_then(|editor| {
                let coming = editor.space.coming(&account_id_of(editor))?;
                Some(shown(coming).0.to_string())
            });
            // The code is public: whoever has it can let this device into his own account, and no more.
            if let Some(code) = code {
                info.set_clipboard_content(azul_appkit::secret_clipboard::content_of(&code, false));
            }
            return Update::DoNothing;
        }
        if let Some(job) = job_of(s, does) {
            crate::spawn_io(&mut info, app, job);
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// The work of a button for a thread. `None`: there is none, and the page says why when there is something to say.
fn job_of(s: &mut MailApp, does: Does) -> Option<IoJob> {
    let editor = s.editor.as_mut()?;
    let id = account_id_of(editor);
    if editor.space.busy {
        return None;
    }
    if id.is_empty() {
        editor.error = t("azmail-acct-enter-address");
        return None;
    }
    let job = match does {
        Does::CopyCode => return None,
        Does::Remove if !editor.space.asks_about_closed(&id) => return None,
        Does::Connect | Does::Remove => {
            // The keys of this device go into the keychain.
            s.keyrings.gate().open("join an account");
            editor.space.account_id.clone_from(&id);
            IoJob::SpaceBegin {
                mailboxes: s.mailboxes.clone(),
                place: Place::of(&s.root, &id, s.keyrings.user()),
                account_id: id,
                if_closed: if does == Does::Remove { IfClosed::Remove } else { IfClosed::Ask },
            }
        }
        Does::Continue => IoJob::SpaceHears {
            mailboxes: s.mailboxes.clone(),
            coming: Arc::clone(editor.space.coming(&id)?),
            line: editor.space.line.clone(),
            account_id: id,
        },
    };
    editor.error.clear();
    editor.space.busy = true;
    Some(job)
}

/// The thread has drawn a code, or this device is in the account already.
pub(crate) fn begun(s: &mut MailApp, account_id: &str, begun: Result<Begun, NotBegun>) {
    if let Some(editor) = s.editor.as_mut() {
        if let Err(why) = editor.space.begun(account_id, begun) {
            editor.error = why;
        }
    }
}

/// The thread has gone on with the line of the other computer.
pub(crate) fn heard(s: &mut MailApp, account_id: &str, heard: Result<Counts, NotConnected>) {
    if let Some(editor) = s.editor.as_mut() {
        if let Err(why) = editor.space.heard(account_id, heard) {
            editor.error = why;
        }
    }
}

#[cfg(test)]
#[path = "ui_space_test.rs"]
mod ui_space_test;
