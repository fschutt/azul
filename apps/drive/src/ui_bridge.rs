//! Options > Drives' "Use with other programs": the Azlin Bridge's WebDAV address for Finder,
//! Explorer and the Linux file managers, and its mail and calendar addresses, read from the
//! bridge's own settings file (azlin-cloud-kit's `bridge`), each with a Copy button. Copy password
//! reads the bridge's password - its secrets file, or the system keyring through AzDrive's keyring
//! queue ([`crate::keyring`]) - straight into the clipboard, never onto the screen.

use std::path::PathBuf;

use azcloud_kit::{
    account::Leaving,
    bridge::{self, BridgeSettings, LastLook, Now, PasswordNote, PasswordSource, Row, StartEnd},
    secrets::AtRest,
};
use azul::{
    callbacks::{ButtonOnClickCallbackType, DropDownOnChoiceChangeCallbackType, TextInputOnTextInputCallbackType},
    file::FilePath,
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{ButtonType, DropDown, OnTextInputReturn, TextInputState, TextInputValid},
};

use azul_appkit::{
    commands::{self, Command, Commands},
    l10n::{label, t, Phrase, Text},
};
// The one place a secret goes to the clipboard is the kit's (X-DELTA-AZDRIVE-KEYS-24): the recovery
// sheet, "Copy password" here, AzMail's and the bridge tray's.
pub(crate) use azul_appkit::secret_clipboard::{clipboard_forget, clipboard_secret};
use azul_appkit::secret_clipboard::{content_of, SecretClipboard};

use crate::{
    copying::Copied,
    drive_commands::{card_bar, Act},
    ids, keyring, with_state, DriveState, KeyringCall, KeyringOp,
};

const TEXT: &str = "font-size: 13px; margin-top: 4px;";
const HEADING: &str = "font-size: 12px; margin-top: 12px; margin-bottom: 4px; font-weight: bold;";

/// The word before the bridge's own arguments: `AzDrive bridge serve`.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(crate) const WORD: &str = "bridge";

/// The mail that other programs gave the bridge and that is not sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Unsent {
    #[default]
    None,
    Mails {
        count: usize,
        /// The last reason one of them got; empty when none was tried yet.
        why: String,
    },
    /// It cannot be counted: the sentence.
    NotKnown(String),
}

/// What the bridge asks before it is turned off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Question {
    #[default]
    None,
    /// So many mails are not sent yet.
    MailWaits(usize),
    /// Sending was tried, and so many did not go.
    NotSent { count: usize, why: String },
    /// It is sending, for longer than anybody waits.
    StillSending,
    /// The person wants it off its drive.
    Removes,
}

/// The drives that the bridge has left, and whose token server has not ended its access.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum StillIn {
    #[default]
    None,
    /// Each with its name and how far it is.
    Drives(Vec<(String, Leaving)>),
    /// The bridge's list cannot be read: the sentence.
    NotKnown(String),
}

/// What "Use with other programs" shows.
#[derive(Debug, Clone, Default)]
pub(crate) struct BridgeView {
    /// The bridge's settings; `None` when it is not set up on this computer.
    pub(crate) settings: Option<BridgeSettings>,
    /// What it does, how its last start went, and the mail it has not sent, when the Options opened.
    pub(crate) now: Now,
    last: LastLook,
    /// Who can read its access to the drive.
    at_rest: AtRest,
    unsent: Unsent,
    still_in: StillIn,
    question: Question,
    /// A login starts it.
    at_login: bool,
    /// The form is open again for a bridge that is set up: another address, another drive.
    editing: bool,
    /// The form of "Set up": the address typed, and the drive chosen among [`drives`].
    address: String,
    drive: usize,
    /// It is being set up, started or stopped.
    busy: bool,
    error: Text,
}

impl BridgeView {
    /// Whether the page says why the last start did not go ([`how_it_is`]).
    #[cfg(all(feature = "encryption", not(any(target_os = "android", target_os = "ios"))))]
    fn says_why_not(&self) -> bool {
        let taken = matches!(&self.last, LastLook::Was(last) if matches!(last.end, StartEnd::PortTaken { .. }));
        taken && self.now != Now::Serves && self.at_login
    }

    /// Whether it is being set up, started or stopped.
    pub(crate) fn is_busy(&self) -> bool {
        self.busy
    }

    /// The bridge as it is now; what is typed and what is under way stay.
    pub(crate) fn reload(&mut self) {
        let BridgeView { settings, now, last, at_rest, unsent, still_in, at_login, .. } = BridgeView::load();
        (self.settings, self.now, self.last, self.at_rest, self.at_login) = (settings, now, last, at_rest, at_login);
        (self.unsent, self.still_in) = (unsent, still_in);
    }

    /// The bridge of this user as it is now: its settings file, and whether it answers.
    pub(crate) fn load() -> BridgeView {
        let settings = BridgeSettings::find(std::env::var(bridge::HOME_VAR).ok(), config_dir());
        let now = settings.as_ref().map(BridgeSettings::now).unwrap_or_default();
        let last = settings.as_ref().map(|s| LastLook::at(&s.state)).unwrap_or_default();
        let at_rest = settings.as_ref().map(BridgeSettings::at_rest).unwrap_or_default();
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let (at_login, unsent, still_in) = (
            azul_bridge::cli::at_login(),
            match azul_bridge::cli::waiting(&azul_bridge::cli::Options::default()) {
                Ok(left) if left.mails == 0 => Unsent::None,
                Ok(left) => Unsent::Mails { count: left.mails, why: left.why },
                Err(why) => Unsent::NotKnown(why),
            },
            match azul_bridge::cli::leaving(&azul_bridge::cli::Options::default()) {
                Ok(drives) if drives.is_empty() => StillIn::None,
                Ok(drives) => StillIn::Drives(
                    drives.into_iter().filter_map(|record| Some((record.name, record.leaving?))).collect(),
                ),
                Err(why) => StillIn::NotKnown(why),
            },
        );
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let (at_login, unsent, still_in) = (false, Unsent::None, StillIn::None);
        BridgeView { settings, now, last, at_rest, unsent, still_in, at_login, ..BridgeView::default() }
    }
}

/// The user's folder for settings, where the bridge has its own.
fn config_dir() -> Option<PathBuf> {
    FilePath::get_config_dir()
        .into_option()
        .map(|dir| PathBuf::from(dir.inner.as_str()))
        .filter(|dir| !dir.as_os_str().is_empty())
}

fn line(text: &str) -> Dom {
    Dom::create_span_with_text(label(text)).with_css(TEXT)
}

fn words(text: impl Into<Text>) -> Dom {
    crate::ui_dialogs::text_line(&text.into()).with_css(TEXT)
}

/// How the bridge is, in sentences.
fn how_it_is(view: &BridgeView) -> Vec<Text> {
    let serves = view.now == Now::Serves;
    let mut says = vec![Text::key(if serves { "azdrive-bridge-running" } else { "azdrive-bridge-not-running" })];
    // Turned off by the person: why it did not start before is no news.
    if !serves && (view.at_login || view.now == Now::Starting) {
        let failed = |why: &str| Phrase::new("azdrive-bridge-start-failed").arg("why", why).into();
        match &view.last {
            LastLook::Was(last) => match &last.end {
                StartEnd::PortTaken { port, .. } => {
                    says.push(Phrase::new("azdrive-bridge-port-taken").arg("port", port.to_string()).into());
                }
                StartEnd::Failed { why } => says.push(failed(why)),
                StartEnd::Serves | StartEnd::PortsChanged => {}
            },
            LastLook::NotReadable(why) => says.push(failed(why)),
            LastLook::Never => {}
        }
    }
    says.extend(view.last.new_ports().iter().map(|port| {
        let said = Phrase::new("azdrive-bridge-new-port").arg("before", port.before.to_string());
        Text::from(said.arg("port", port.now.to_string()))
    }));
    if matches!(&view.last, LastLook::Was(last) if last.password == PasswordNote::Renewed) {
        says.push(Text::key("azdrive-bridge-renewed"));
    }
    if view.at_rest == AtRest::Readable {
        says.push(Text::key("azdrive-bridge-readable"));
    }
    says.extend(mail_in_it(view));
    says
}

/// The mail that a bridge which does not run keeps.
fn mail_in_it(view: &BridgeView) -> Option<Text> {
    match &view.unsent {
        Unsent::Mails { count, .. } if view.now != Now::Serves => {
            Some(Phrase::new("azdrive-bridge-mail-later").arg("n", *count).into())
        }
        Unsent::Mails { .. } | Unsent::None => None,
        Unsent::NotKnown(why) => Some(Phrase::new("azdrive-bridge-mail-not-counted").arg("why", why.as_str()).into()),
    }
}

/// The drives that the bridge left and still has access to, and "Try again".
fn still_in_rows(page: &mut Dom, view: &BridgeView, app: &RefAny) {
    match &view.still_in {
        StillIn::None => return,
        StillIn::Drives(drives) => {
            for (name, leaving) in drives {
                page.add_child(words(still_in_text(name, leaving)).with_id(ids::BRIDGE_STILL_IN));
            }
        }
        StillIn::NotKnown(why) => {
            page.add_child(words(Phrase::new("azdrive-bridge-drives-not-read").arg("why", why.as_str())));
        }
    }
    if !view.busy {
        let mut row = Dom::create_div().with_css("display: flex; flex-direction: row; margin-top: 8px; margin-bottom: 8px;");
        row.add_child(
            Button::create(label("azdrive-bridge-leave-again"))
                .with_on_click(app.clone(), on_leave_again as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::BRIDGE_LEAVE_AGAIN),
        );
        page.add_child(row);
    }
}

/// That the bridge's access to the drive `name` has not ended yet, and why.
pub(crate) fn still_in_text(name: &str, leaving: &Leaving) -> Text {
    let ended = Text::from(Phrase::new("azdrive-bridge-still-in").arg("name", name));
    match leaving {
        Leaving::NotAsked => ended,
        Leaving::NotEnded(why) => ended.then(" ").then(Phrase::new("azdrive-bridge-still-in-reason").arg("why", why.as_str())),
    }
}

/// What the bridge asks before it is turned off, and the answers there are.
fn question_rows(page: &mut Dom, question: &Question, app: &RefAny) {
    let text: Text = match question {
        Question::None => return,
        Question::MailWaits(count) => Phrase::new("azdrive-bridge-mail-waits").arg("n", *count).into(),
        Question::NotSent { count, why } => {
            Phrase::new("azdrive-bridge-not-sent").arg("n", *count).arg("why", why.as_str()).into()
        }
        Question::StillSending => Text::key("azdrive-bridge-still-sending"),
        Question::Removes => Text::key("azdrive-bridge-ask-remove"),
    };
    page.add_child(words(text).with_id(ids::BRIDGE_QUESTION));
    let mut row = Dom::create_div().with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 8px; margin-top: 8px;");
    let mut add = |words: &str, kind: ButtonType, id: AzString, press: ButtonOnClickCallbackType| {
        row.add_child(Button::with_type(label(words), kind).with_on_click(app.clone(), press).dom().with_id(id));
    };
    match question {
        Question::None => {}
        Question::MailWaits(_) | Question::NotSent { .. } => {
            add("azdrive-bridge-send-first", ButtonType::Default, ids::BRIDGE_SEND_FIRST, on_send_first as ButtonOnClickCallbackType);
            add("azdrive-bridge-off-keep", ButtonType::Default, ids::BRIDGE_OFF_KEEP, on_off_keep as ButtonOnClickCallbackType);
        }
        Question::StillSending => add("azdrive-bridge-off-keep", ButtonType::Default, ids::BRIDGE_OFF_KEEP, on_off_keep as ButtonOnClickCallbackType),
        Question::Removes => add("azdrive-bridge-remove", ButtonType::Danger, ids::BRIDGE_REMOVE_NOW, on_remove_now as ButtonOnClickCallbackType),
    }
    add("kit-button-cancel", ButtonType::Default, ids::BRIDGE_OFF_CANCEL, on_keep_on as ButtonOnClickCallbackType);
    page.add_child(row);
}

/// An address or a name on the clipboard (nothing secret).
pub(crate) fn clipboard(info: &mut CallbackInfo, text: &str) {
    info.set_clipboard_content(content_of(text, false));
}

fn row_of(app: &RefAny, id: &str, row: &Row) -> Dom {
    let copy = Command::new(id, "azdrive-bridge-copy", "content_copy", Act::Bridge(BridgeAct::Copy { text: row.value.clone(), what: row.label_id.to_string() }));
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
        .with_child(commands::icon_only::<DriveState>(app, &copy))
}

/// The encrypted Azlin drives that are open here, by AzDrive's id: a bridge serves one of them.
fn drives(s: &DriveState) -> Vec<String> {
    s.slots
        .iter()
        .filter(|slot| crate::names_from_drive_index(slot))
        // The bridge is a program of its own that asks Azlin's token server only.
        .filter(|slot| slot.entry.operator().is_none())
        .map(|slot| slot.entry.id.clone())
        .collect()
}

/// "Use with other programs": the bridge's addresses, each with Copy; else the form that sets it up.
pub(crate) fn section(s: &DriveState, app: &RefAny) -> Dom {
    let view = &s.bridge;
    let mut page = Dom::create_div().with_css("display: flex; flex-direction: column;");
    if cfg!(any(target_os = "android", target_os = "ios", not(feature = "encryption"))) {
        page.add_child(line("azdrive-bridge-computer"));
        return page;
    }
    still_in_rows(&mut page, view, app);
    let settings = match &view.settings {
        // One that was taken off its drive is set up anew.
        Some(settings) if !view.editing && settings.drive.is_some() => settings,
        Some(_) | None => {
            page.add_child(line("azdrive-bridge-not-set-up"));
            page.add_child(line("azdrive-bridge-what-more"));
            if let Some(mail) = mail_in_it(view) {
                page.add_child(words(mail));
            }
            form(&mut page, s, app);
            state_rows(&mut page, view, "azdrive-bridge-setting-up");
            return page;
        }
    };
    for says in how_it_is(view) {
        page.add_child(words(says));
    }
    if view.busy {
        state_rows(&mut page, view, "azdrive-bridge-working");
    } else if view.question != Question::None {
        question_rows(&mut page, &view.question, app);
    } else {
        let bar = card_bar(app, &bridge_commands(view, settings));
        page.add_child(Dom::create_div().with_css("display: flex; flex-direction: row; margin-top: 8px;").with_child(bar));
        state_rows(&mut page, view, "");
    }
    if !settings.sends_as_azmail {
        page.add_child(line("azdrive-bridge-no-sending"));
    }
    for (heading, rows) in [
        ("azdrive-bridge-files", settings.files_rows()),
        ("azdrive-bridge-mail", settings.mail_rows()),
        ("azdrive-bridge-calendars", settings.calendar_rows()),
    ] {
        page.add_child(Dom::create_span_with_text(label(heading)).with_css(HEADING));
        for (at, row) in rows.iter().enumerate() {
            page.add_child(row_of(app, &format!("__{heading}-copy-{at}"), row));
        }
    }
    page
}

/// What can be done with a bridge that is set up. The next step is the button: it is started, then the other programs get its password.
pub(crate) fn bridge_commands(view: &BridgeView, settings: &BridgeSettings) -> Commands<Act> {
    let of = |id: AzString, words: &str, icon: &'static str, act: BridgeAct| Command::new(id.as_str(), words, icon, Act::Bridge(act));
    let password = of(ids::BRIDGE_COPY_PASSWORD, "azdrive-bridge-copy-password", "key", BridgeAct::CopyPassword);
    let all = BridgeAct::Copy { text: settings.summary(), what: String::from("azdrive-bridge-every-setting") };
    let off = || of(ids::BRIDGE_OFF, "azdrive-bridge-off", "power_settings_new", BridgeAct::Off);
    let start = of(ids::BRIDGE_START, "azdrive-bridge-start", "play_arrow", BridgeAct::Start);
    let list = Commands::of("__azdrive_bridge", t("azdrive-bridge-device"));
    let (list, off) = match view.now {
        Now::Serves => (list.main(password), Some(off())),
        Now::Starting => (list.main(start).with(password), Some(off())),
        // a login starts it also when it does not run
        Now::Off => (list.main(start).with(password), view.at_login.then(off)),
    };
    list.with(of(ids::BRIDGE_COPY_ALL, "azdrive-bridge-copy-all", "content_copy", all))
        .with_some(off)
        .with(of(ids::BRIDGE_CHANGE, "azdrive-bridge-change", "edit", BridgeAct::Change))
        .with(of(ids::BRIDGE_PASSWORD, "azdrive-bridge-new-password", "autorenew", BridgeAct::NewPassword))
        // the page asks
        .danger(of(ids::BRIDGE_REMOVE, "azdrive-bridge-remove", "delete", BridgeAct::Remove))
}

/// The drive, the address and "Set up".
fn form(page: &mut Dom, s: &DriveState, app: &RefAny) {
    let drives = drives(s);
    if drives.is_empty() {
        page.add_child(line("azdrive-bridge-needs-drive"));
        return;
    }
    if drives.len() > 1 {
        let names: Vec<AzString> =
            drives.iter().map(|id| AzString::from(s.drive_name(&crate::browse::Place::folder(id, "")))).collect();
        page.add_child(line("azdrive-bridge-drive"));
        page.add_child(
            DropDown::create(StringVec::from(names))
                .with_selected(s.bridge.drive.min(drives.len() - 1))
                .with_accessibility_name(label("azdrive-bridge-drive"))
                .with_on_choice_change(app.clone(), on_drive as DropDownOnChoiceChangeCallbackType)
                .dom()
                .with_id(ids::BRIDGE_DRIVE),
        );
    }
    page.add_child(line("azdrive-bridge-address"));
    page.add_child(
        TextInput::create()
            .with_text(AzString::from(s.bridge.address.as_str()))
            .with_accessibility_name(label("azdrive-bridge-address"))
            .with_on_text_input(app.clone(), on_address as TextInputOnTextInputCallbackType)
            .dom()
            .with_css("max-width: 360px;")
            .with_id(ids::BRIDGE_ADDRESS),
    );
    if !s.bridge.busy {
        let mut row = Dom::create_div().with_css("display: flex; flex-direction: row; gap: 8px; margin-top: 8px;");
        row.add_child(
            Button::create(label("azdrive-bridge-set-up"))
                .with_on_click(app.clone(), on_set_up as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::BRIDGE_SET_UP),
        );
        if s.bridge.settings.as_ref().is_some_and(|there| there.drive.is_some()) {
            row.add_child(
                Button::create(label("kit-button-cancel")).with_on_click(app.clone(), on_keep as ButtonOnClickCallbackType).dom(),
            );
        }
        page.add_child(row);
    }
}

/// What is under way, and what went wrong.
fn state_rows(page: &mut Dom, view: &BridgeView, busy: &str) {
    if view.busy {
        page.add_child(line(busy));
    }
    if !view.error.is_empty() {
        page.add_child(
            crate::ui_dialogs::text_line(&view.error).with_css("color: system:danger;").with_id(ids::BRIDGE_ERROR),
        );
    }
}

extern "C" fn on_address(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<DriveState>() {
        s.bridge.address = state.get_text().as_str().trim().to_string();
        s.bridge.error = Text::default();
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

extern "C" fn on_drive(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    with_state(&mut data, &mut info, |_info, _app, s| s.bridge.drive = index)
}

extern "C" fn on_set_up(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        if let Err(why) = set_up(info, app, s) {
            s.bridge.error = why;
        }
    })
}

/// What a command of the bridge does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BridgeAct {
    Start,
    Off,
    /// The form again.
    Change,
    NewPassword,
    CopyPassword,
    /// `text` into the clipboard; `what` it is, for the notice.
    Copy { text: String, what: String },
    /// Asks before it leaves its drive.
    Remove,
}

/// Does `act`.
pub(crate) fn chosen(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, act: BridgeAct) {
    match act {
        BridgeAct::Start => press(info, app, s, Press::Start),
        BridgeAct::Off => press(info, app, s, Press::Off),
        BridgeAct::Change => change(s),
        BridgeAct::NewPassword => press(info, app, s, Press::NewPassword),
        BridgeAct::CopyPassword => read_password(info, app, s),
        BridgeAct::Copy { text, what } => {
            clipboard(info, &text);
            let said = Phrase::new("azdrive-bridge-copied").arg("what", azul_appkit::l10n::t_label(&what));
            s.copying.asked(Copied::Info(said.into()));
        }
        BridgeAct::Remove => s.bridge.question = Question::Removes,
    }
}

/// Turn off, after the mail that waits is sent.
extern "C" fn on_send_first(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| press(info, app, s, Press::SendAndOff))
}

/// Turn off; the mail that waits stays for the next start.
extern "C" fn on_off_keep(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| press(info, app, s, Press::OffAndKeep))
}

/// It stays on.
extern "C" fn on_keep_on(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| match after_cancel(&s.bridge.question) {
        Some(tell) => press(info, app, s, tell),
        None => s.bridge.question = Question::None,
    })
}

/// What the bridge has to hear when the person cancels `question`: one that is sending was told to end after that.
fn after_cancel(question: &Question) -> Option<Press> {
    match question {
        Question::StillSending => Some(Press::StayOn),
        Question::None | Question::MailWaits(_) | Question::NotSent { .. } | Question::Removes => None,
    }
}

/// Yes, off its drive.
extern "C" fn on_remove_now(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| press(info, app, s, Press::Remove))
}

extern "C" fn on_leave_again(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| press(info, app, s, Press::LeaveAgain))
}

/// "Change": the form again, with the address there is.
fn change(s: &mut DriveState) {
    s.bridge.editing = true;
    let there = s.bridge.settings.clone();
    s.bridge.address = there.as_ref().map(|there| there.address.clone()).unwrap_or_default();
    let served = there.and_then(|there| there.drive);
    s.bridge.drive = drives(s).iter().position(|id| Some(id) == served.as_ref()).unwrap_or(0);
}

extern "C" fn on_keep(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |_info, _app, s| (s.bridge.editing, s.bridge.error) = (false, Text::default()))
}

/// A button of a bridge that is set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Press {
    Start,
    /// Off, when no mail waits: else the page asks.
    Off,
    SendAndOff,
    OffAndKeep,
    /// Not off after all, while it is still sending.
    StayOn,
    NewPassword,
    /// Off its drive: it ends, and its access with it.
    Remove,
    /// The access that has not ended yet is asked about again.
    LeaveAgain,
}

/// What the work behind a button came to.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Done {
    Done,
    /// It is as before, and this is to be answered first.
    Asks(Question),
}

/// What became of the bridge when its drive was to leave this computer.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Bridge {
    /// It was no device of the drive.
    NotThere,
    /// It is off, and its access has ended.
    Ended,
    /// It is off, and the token server has not ended its access yet: why.
    StillIn(String),
    /// It goes on: so many mails wait in it, and nobody has said what is to become of them.
    MailWaits(usize),
    /// It may go on: why.
    NotStopped(String),
}

/// A phone has no bridge.
#[cfg(all(feature = "encryption", any(target_os = "android", target_os = "ios")))]
pub(crate) fn before_removal(_drive_id: &str, _keyring: &azcloud_kit::SharedKeyring) -> Bridge {
    Bridge::NotThere
}

#[cfg(any(target_os = "android", target_os = "ios", not(feature = "encryption")))]
fn set_up(_info: &mut CallbackInfo, _app: &RefAny, _s: &mut DriveState) -> Result<(), Text> {
    Ok(())
}

#[cfg(any(target_os = "android", target_os = "ios", not(feature = "encryption")))]
fn press(_info: &mut CallbackInfo, _app: &RefAny, _s: &mut DriveState, _press: Press) {}

#[cfg(all(feature = "encryption", not(any(target_os = "android", target_os = "ios"))))]
pub(crate) use on_computer::{before_removal, finished, run, Work};
#[cfg(all(feature = "encryption", not(any(target_os = "android", target_os = "ios"))))]
use on_computer::{press, set_up};

/// The work behind the buttons. The bridge is a device of the drive of its own: it joins with a code, as another computer does.
#[cfg(all(feature = "encryption", not(any(target_os = "android", target_os = "ios"))))]
mod on_computer {
    use std::{path::PathBuf, sync::Arc};

    use azcloud_kit::{account::DriveRecord, bridge::Now, JoinCode, SharedKeyring, TokenServer};
    use azul::prelude::*;
    use azul_appkit::l10n::{t, t_args, Arg, Text};
    use azul_bridge::cli::{self, Device, DeviceEnd, Leave, Off, OffWith};
    use azul_storage::AutoEncrypted;
    use azul_storage_azul::azul_transport::AzulTransport;

    use super::{drives, Bridge, Done, Press, Question, WORD};
    use crate::{jobs::Job, spawn, DriveState};

    pub(crate) enum Work {
        SetUp { drive_id: String, auto: Arc<AutoEncrypted>, token_url: String, keyring: SharedKeyring, name: String, address: String, mail_folder: (PathBuf, PathBuf) },
        Button(Press, SharedKeyring),
    }

    pub(super) fn set_up(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) -> Result<(), Text> {
        if s.bridge.busy {
            return Ok(());
        }
        let address = s.bridge.address.clone();
        // One @ with something on both sides: it is a user name here, no mail goes to it.
        if address.split('@').filter(|part| !part.is_empty()).count() != 2 || address.contains(char::is_whitespace) {
            return Err(Text::key("azdrive-bridge-needs-address"));
        }
        let drives = drives(s);
        let drive_id = drives.get(s.bridge.drive).or(drives.first()).cloned();
        let drive_id = drive_id.ok_or_else(|| Text::key("azdrive-bridge-needs-drive"))?;
        let token_url =
            crate::encryption::token_url_of(s, &drive_id).ok_or_else(|| Text::key("azdrive-no-token-server"))?;
        let auto = crate::encryption::auto_of(s, &drive_id).ok_or_else(|| Text::key("azdrive-restore-open-first"))?;
        let (keyring, name) = (s.keyrings.user().clone(), t("azdrive-bridge-device"));
        let data_root = s.kit.clone().downcast_ref::<azul_appkit::ui::Kit>().map(|kit| kit.data_root.clone()).unwrap_or_default();
        let mail_folder = (azul_appkit::data::local_path(&data_root, "AzMail"), data_root);
        begin(info, app, s, Work::SetUp { drive_id, auto, token_url, keyring, name, address, mail_folder });
        Ok(())
    }

    pub(super) fn press(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, press: Press) {
        if !s.bridge.busy {
            let keyring = s.keyrings.user().clone();
            begin(info, app, s, Work::Button(press, keyring));
        }
    }

    fn begin(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, work: Work) {
        s.bridge.busy = true;
        s.bridge.error = Text::default();
        s.bridge.question = Question::None;
        spawn(info, app, s, Job::Bridge(work));
    }

    /// What turning it off came to, for the page.
    fn asked(off: Off) -> Done {
        match off {
            // What stays is on the page as long as it is there ([`super::Unsent`]).
            Off::Off | Off::OffWithMail(_) => Done::Done,
            Off::MailWaits(left) => Done::Asks(Question::MailWaits(left.mails)),
            Off::NotSent(left) => Done::Asks(Question::NotSent { count: left.mails, why: left.why }),
            Off::StillSending => Done::Asks(Question::StillSending),
        }
    }

    fn options() -> cli::Options {
        cli::Options { before: vec![WORD.to_string()], ..Default::default() }
    }

    /// This computer's own session of the drive ends the bridge's membership, when the bridge's does not.
    fn by_this_device(keyring: &SharedKeyring, record: &DriveRecord) -> DeviceEnd {
        let transport = AzulTransport::azlin(crate::USER_AGENT);
        let server = match TokenServer::new(&record.token_url, &transport) {
            Ok(server) => server,
            Err(e) => return DeviceEnd::Failed(e.to_string()),
        };
        match keyring.remove_member(&server, &record.id, &record.member) {
            Ok(()) => DeviceEnd::Ended,
            Err(e) if e.token_code() == Some("no_such_member") => DeviceEnd::Ended,
            Err(e) => DeviceEnd::Failed(e.to_string()),
        }
    }

    /// Takes the bridge off `drive_id`, before the drive leaves this computer or when the person says so.
    ///
    /// # Errors
    ///
    /// The bridge may still serve the drive: why.
    fn leave(drive_id: &str, keyring: &SharedKeyring) -> Result<Leave, String> {
        cli::leave(&options(), drive_id, OffWith::NoMail, &|record| by_this_device(keyring, record))
    }

    /// Does the work, on a worker thread.
    pub(crate) fn run(work: Work) -> Result<Done, Text> {
        let options = options();
        let off = |with: OffWith| cli::turn_off(&options, with).map(asked);
        let done = match work {
            Work::Button(press, keyring) => match press {
                Press::Start => cli::turn_on(&options).map(|()| Done::Done),
                Press::Off => off(OffWith::NoMail),
                Press::SendAndOff => off(OffWith::MailSent),
                Press::OffAndKeep => off(OffWith::MailKept),
                Press::StayOn => cli::stay_on(&options).map(|()| Done::Done),
                Press::NewPassword => cli::renew_password(&options).map(|()| Done::Done),
                Press::Remove => remove(&keyring),
                Press::LeaveAgain => {
                    cli::leave_again(&options, &|record| by_this_device(&keyring, record)).map(|()| Done::Done)
                }
            },
            Work::SetUp { drive_id, auto, token_url, keyring, name, address, mail_folder } => {
                let options = cli::Options {
                    address: Some(address),
                    token_url: Some(token_url.clone()),
                    mail_folder: Some(mail_folder),
                    ..options
                };
                set_up_for(&options, &drive_id, &auto, &token_url, &keyring, &name).map(|()| Done::Done)
            }
        };
        done.map_err(|why| crate::l10n::said(&why))
    }

    /// The bridge off `drive_id`, before the drive leaves this computer ([`super::Bridge`]).
    pub(crate) fn before_removal(drive_id: &str, keyring: &SharedKeyring) -> Bridge {
        match leave(drive_id, keyring) {
            Ok(Leave::NotThere) => Bridge::NotThere,
            Ok(Leave::Ended) => Bridge::Ended,
            Ok(Leave::Pending(why)) => Bridge::StillIn(why),
            Ok(Leave::MailWaits(left)) => Bridge::MailWaits(left.mails),
            Err(why) => Bridge::NotStopped(why),
        }
    }

    /// "Remove": the bridge off the drive it serves.
    fn remove(keyring: &SharedKeyring) -> Result<Done, String> {
        let config_dir = super::config_dir();
        let settings = super::BridgeSettings::find(std::env::var(super::bridge::HOME_VAR).ok(), config_dir);
        let Some(drive_id) = settings.and_then(|settings| settings.drive) else { return Ok(Done::Done) };
        match leave(&drive_id, keyring)? {
            // What has not ended is on the page as long as it is so ([`super::StillIn`]).
            Leave::NotThere | Leave::Ended | Leave::Pending(_) => Ok(Done::Done),
            Leave::MailWaits(left) => Ok(Done::Asks(Question::MailWaits(left.mails))),
        }
    }

    /// The bridge serves `drive_id`: as the device it is there, or as a new one.
    fn set_up_for(
        options: &cli::Options,
        drive_id: &str,
        auto: &AutoEncrypted,
        token_url: &str,
        keyring: &SharedKeyring,
        name: &str,
    ) -> Result<(), String> {
        let by_device = |record: &DriveRecord| by_this_device(keyring, record);
        // A membership of before ends first: a new session of the same drive would push out the one it is ended with.
        cli::leave_again(options, &by_device)?;
        let still = cli::leaving(options)?.into_iter().find(|record| record.id == drive_id);
        if let Some(leaving) = still.and_then(|record| record.leaving) {
            return Err(leaving.to_string());
        }
        match cli::device_of(options, drive_id) {
            Device::Serves => cli::set_up(options, None, &by_device),
            Device::No | Device::OfAnother(_) => join(options, drive_id, auto, token_url, keyring, name),
            Device::WithoutKey => match cli::leave(options, drive_id, OffWith::MailKept, &by_device)? {
                Leave::NotThere | Leave::Ended => join(options, drive_id, auto, token_url, keyring, name),
                Leave::Pending(why) => Err(why),
                Leave::MailWaits(left) => Err(left.why),
            },
            Device::NotKnown(why) => Err(why),
        }
    }

    /// Set up with a new device of the drive. When it does not come to one, the device is taken out of the drive again.
    fn join(
        options: &cli::Options,
        drive_id: &str,
        auto: &AutoEncrypted,
        token_url: &str,
        keyring: &SharedKeyring,
        name: &str,
    ) -> Result<(), String> {
        let transport = AzulTransport::azlin(crate::USER_AGENT);
        let server = TokenServer::new(token_url, &transport).map_err(|e| e.to_string())?;
        let code = crate::encryption::invite_job(auto, auto.keyring().as_ref(), &|| {
            keyring.invite_bridge(&server, drive_id, name).map_err(|e| e.to_string())
        })?;
        let code = JoinCode::decode(code.as_str()).map_err(|e| e.to_string())?;
        let by_device = |record: &DriveRecord| by_this_device(keyring, record);
        let Err(why) = cli::set_up(options, Some(&code), &by_device) else { return Ok(()) };
        // The list of the bridge has it when the code was spent; else this computer takes it out.
        let left = match cli::device_of(options, drive_id) {
            // It is one, and the next set-up goes on with it.
            Device::Serves => return Err(why),
            Device::No | Device::OfAnother(_) | Device::WithoutKey => {
                match cli::leave(options, drive_id, OffWith::MailKept, &by_device) {
                    Ok(Leave::Ended) => return Err(why),
                    // The page says it ([`super::StillIn`]).
                    Ok(Leave::Pending(_)) => return Err(why),
                    Ok(Leave::NotThere | Leave::MailWaits(_)) => match keyring.remove_member(&server, drive_id, &code.member) {
                        Ok(()) => return Err(why),
                        Err(e) if e.token_code() == Some("no_such_member") => return Err(why),
                        Err(e) => e.to_string(),
                    },
                    Err(also) => also,
                }
            }
            Device::NotKnown(also) => also,
        };
        println!("AZDRIVE_BRIDGE_DEVICE_LEFT {drive_id} {}", code.member);
        Err(format!("{why}\n{}", t_args("azdrive-bridge-device-left", &[("why", Arg::from(left))])))
    }

    /// What it came to: the page as the bridge is now.
    pub(crate) fn finished(s: &mut DriveState, result: Result<Done, Text>) {
        s.bridge.busy = false;
        s.bridge.reload();
        println!("AZDRIVE_BRIDGE {}", match s.bridge.now {
            Now::Serves => "runs",
            Now::Starting => "starts",
            Now::Off => "off",
        });
        match result {
            Ok(Done::Done) => s.bridge.editing = false,
            Ok(Done::Asks(question)) => s.bridge.question = question,
            // The page says it already, in the person's language.
            Err(_) if s.bridge.says_why_not() => s.bridge.editing = false,
            Err(why) => s.bridge.error = Text::key("azdrive-bridge-failed").then(" ").then(why),
        }
    }
}

/// Copy password: from the bridge's file at once, from the keyring when it has answered.
fn read_password(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    match s.bridge.settings.as_ref().map(BridgeSettings::password_source) {
        Some(PasswordSource::File(path)) => match bridge::file_password(&path) {
            Some(password) => copy_password(info, s, &password),
            None => s.error(Text::key("azdrive-bridge-no-password")),
        },
        Some(PasswordSource::Keyring(entry)) => {
            keyring(info, app, s, KeyringOp::BridgePassword, KeyringCall::Get(entry));
        }
        None => {}
    }
}

/// The bridge's password, read: into the clipboard, never onto the screen.
pub(crate) fn copy_password(info: &mut CallbackInfo, s: &mut DriveState, password: &str) {
    password_copied(info, password);
    s.copying.asked(Copied::BridgePassword);
}

/// The clipboard has the bridge's password.
pub(crate) fn password_is_out(s: &mut DriveState) {
    // The other programs get it now: that it is new is not said any more.
    if let Some(settings) = &s.bridge.settings {
        if let Err(why) = bridge::password_is_known(&settings.state) {
            eprintln!("AZDRIVE_BRIDGE_PASSWORD_NOTE {why}");
        }
        now_known(&mut s.bridge.last);
    }
}

/// The page after "Copy password": the new ports stay on it until it is opened again, because nobody has typed them yet.
fn now_known(last: &mut LastLook) {
    match last {
        LastLook::Was(last) if last.password == PasswordNote::Renewed => last.password = PasswordNote::Known,
        LastLook::Was(_) | LastLook::Never | LastLook::NotReadable(_) => {}
    }
}

/// The bridge's password on the clipboard as a secret ([`clipboard_secret`]); what "Copy
/// password" does to the window.
fn password_copied(window: &mut dyn SecretClipboard, password: &str) {
    clipboard_secret(
        window,
        password,
        "AZDRIVE_BRIDGE_PASSWORD_CLIPBOARD_CLEARED",
    );
}

#[cfg(test)]
#[path = "ui_bridge_test.rs"]
mod ui_bridge_test;

#[cfg(test)]
mod tests {
    use super::*;

    /// A window that records what a copy asked of it.
    #[derive(Default)]
    struct Recorded {
        put: Vec<azul::dom::ClipboardContent>,
        timers: Vec<(String, u64)>,
    }

    impl SecretClipboard for Recorded {
        fn put(&mut self, content: azul::dom::ClipboardContent) {
            self.put.push(content);
        }

        fn clear_later(
            &mut self,
            secret: azul_appkit::secret_clipboard::CopiedSecret,
            delay_ms: u64,
        ) {
            self.timers.push((secret.text().to_string(), delay_ms));
        }
    }

    /// AZ-K14: "Copy password" put the bridge's password on the clipboard with `concealed: false`
    /// and never took it off, while the recovery code was concealed and cleared. Through the
    /// function "Copy password" calls: one copy, concealed, and one clear timer for that very text
    /// after a minute.
    #[test]
    fn az_k14_the_bridge_password_goes_to_the_clipboard_concealed_and_is_cleared_after_a_minute() {
        let mut window = Recorded::default();
        password_copied(&mut window, "k7m2p-9qxat-4bfw8");
        assert_eq!(window.put.len(), 1);
        assert!(window.put[0].concealed, "clipboard managers leave it alone");
        assert_eq!(window.put[0].plain_text.as_str(), "k7m2p-9qxat-4bfw8");
        assert_eq!(
            window.timers,
            [(String::from("k7m2p-9qxat-4bfw8"), 60_000)],
            "taken off again, once"
        );
    }

    /// AZ-K14: an address is no secret (not concealed, no timer), and the clear timer takes a
    /// secret off only while it is still what the clipboard holds: a later copy of the user's
    /// stays.
    #[test]
    fn az_k14_an_address_is_not_concealed_and_a_later_copy_is_not_cleared() {
        assert!(!content_of("http://127.0.0.1:1180/", false).concealed);
        assert!(content_of("k7m2p-9qxat-4bfw8", true).concealed);
        assert!(
            azul_appkit::secret_clipboard::still_ours(
                Some("k7m2p-9qxat-4bfw8"),
                "k7m2p-9qxat-4bfw8"
            ),
            "the secret: clear it"
        );
        assert!(
            azul_appkit::secret_clipboard::still_ours(None, "k7m2p-9qxat-4bfw8"),
            "nothing readable: clear it"
        );
        assert!(
            !azul_appkit::secret_clipboard::still_ours(
                Some("something the user copied since"),
                "k7m2p-9qxat-4bfw8"
            ),
            "another copy stays"
        );
    }
}
