//! "Computers of the account": which computers are in the account of a space, another one that comes in, and one that goes.
//!
//! Letting one in takes two screens. The new computer shows a code and six words ([`crate::storage_page`]). Here the person puts the code in
//! and sees six words too. Only when she says that they are the same does this computer sign that the other one belongs to her: somebody who
//! had put his own code in the place of the right one would show her other words. Beside the words she gives the new one a name, for example
//! "Laptop", which only the people of the account can read. Then this screen shows a line for the new computer.
//!
//! Example of the other way: the phone was stolen. "Remove" beside it takes it out, and the servers answer it with a refusal from then on.
//! "Remove all others" is for the case that nobody knows whether the thief has let a computer of his own in. After both the account makes new
//! keys for every drive ([`Accounts::makes_new_keys`]).
//!
//! On stdout, for scripts: `AZDRIVE_DEVICES <drive id> <count>`, `AZDRIVE_DEVICE_IN <drive id>`, `AZDRIVE_DEVICES_OUT <drive id> <count>`.

use std::sync::Arc;

use azcloud_kit::devices::{words, BadName, Called, Decided, Fault, Listed, Name, SeenCode, ThisDevice, Vouched, Whom, Wipe};
use azul::{
    callbacks::{ButtonOnClickCallbackType, TextInputOnTextInputCallbackType},
    prelude::*,
    str::String as AzString,
    widgets::{ButtonType, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::l10n::{self, t, t_args, t_text, Arg, Text};
use azul_storage::keyring::KeyringStore;

use crate::{
    accounts::{Accounts, NotOpen},
    browse::format_modified,
    camera::{self, For, Lens},
    code_squares,
    jobs::Job,
    spawn,
    storage_page::says,
    ui_storage_page::{copy_text, foot, six_words, words as line_of},
    with_state, DriveState, Popup,
};

pub(crate) const LIST: AzString = AzString::from_const_str("__azdrive_devices");
pub(crate) const ADD: AzString = AzString::from_const_str("__azdrive_devices_add");
pub(crate) const CODE: AzString = AzString::from_const_str("__azdrive_devices_code");
pub(crate) const COMPARE: AzString = AzString::from_const_str("__azdrive_devices_compare");
pub(crate) const NAME: AzString = AzString::from_const_str("__azdrive_devices_name");
pub(crate) const SAME: AzString = AzString::from_const_str("__azdrive_devices_same");
pub(crate) const LINE: AzString = AzString::from_const_str("__azdrive_devices_line");
pub(crate) const REMOVE_NOW: AzString = AzString::from_const_str("__azdrive_devices_remove_now");
pub(crate) const PROBLEM: AzString = AzString::from_const_str("__azdrive_devices_problem");

/// What the dialog shows.
#[derive(Debug)]
pub(crate) enum Shows {
    /// The computers, the oldest first. `None` until the storage has answered.
    List(Option<Vec<Listed>>),
    /// The field for the code of the new computer.
    Code(String),
    /// The six words, and the question whether the other screen shows the same. `name` is what the person calls the new computer; it can stay empty.
    Words { seen: SeenCode, name: String },
    /// It is in. The line for its screen.
    Line(String),
    /// The question before a computer goes.
    Leaving(Leaving),
}

/// Who goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Leaving {
    One(Listed),
    AllOthers,
}

impl Leaving {
    const fn whom(&self) -> Whom {
        match self {
            Leaving::One(listed) => Whom::One(listed.device),
            Leaving::AllOthers => Whom::AllOthers,
        }
    }
}

/// The dialog.
#[derive(Debug)]
pub(crate) struct Dialog {
    number: u64,
    drive_id: String,
    account: String,
    pub shows: Shows,
    /// The camera for the code of the new computer.
    pub lens: Lens,
    busy: bool,
    pub error: Text,
}

/// What the person does.
#[derive(Clone, Debug)]
pub(crate) enum DeviceEvent {
    /// "Add a computer".
    Add,
    Typed(String),
    /// What the person calls the new computer.
    Named(String),
    /// The camera on, or off.
    Camera,
    /// The code is there: compare the words.
    Compare,
    /// The words are the same.
    Same,
    Remove(Leaving),
    /// Yes to the removal.
    RemoveNow,
    /// To the list.
    Back,
}

/// What a worker does.
#[derive(Debug)]
pub(crate) enum DeviceWork {
    List,
    LetIn(Vouched),
    TakeOut(Whom),
}

pub(crate) struct DeviceJob {
    number: u64,
    drive_id: String,
    account: String,
    work: DeviceWork,
}

/// What came of it.
pub(crate) enum DeviceDone {
    Listed(Vec<Listed>),
    /// The new computer is in, and this line is for its screen.
    In(String),
    /// So many are out, and these are left.
    Out(usize, Vec<Listed>),
    Failed(Text),
}

impl Dialog {
    /// Takes `event`; the work it starts, if any.
    pub(crate) fn on(&mut self, event: DeviceEvent) -> Option<DeviceWork> {
        if let DeviceEvent::Typed(text) = event {
            if let Shows::Code(code) = &mut self.shows {
                *code = text;
            }
            return None;
        }
        if let DeviceEvent::Named(text) = event {
            if let Shows::Words { name, .. } = &mut self.shows {
                *name = text;
            }
            return None;
        }
        if self.busy {
            return None;
        }
        self.error = Text::default();
        let work = match event {
            DeviceEvent::Typed(_) | DeviceEvent::Named(_) => None,
            DeviceEvent::Add => {
                self.shows = Shows::Code(String::new());
                None
            }
            DeviceEvent::Camera => {
                if let Shows::Code(_) = self.shows {
                    self.lens.turn(For::NewComputer);
                }
                None
            }
            DeviceEvent::Compare => {
                if let Shows::Code(text) = &self.shows {
                    match SeenCode::from_text(text.trim()) {
                        Ok(seen) => {
                            self.shows = Shows::Words {
                                seen,
                                name: String::new(),
                            }
                        }
                        Err(_) => self.error = Text::key("azdrive-devices-no-code"),
                    }
                }
                None
            }
            DeviceEvent::Same => match &self.shows {
                // This press is her word that the words are the same.
                Shows::Words { seen, name } => match named(seen.clone().same_words(), name) {
                    Ok(code) => Some(DeviceWork::LetIn(code)),
                    Err(why) => {
                        self.error = why;
                        None
                    }
                },
                Shows::List(_) | Shows::Code(_) | Shows::Line(_) | Shows::Leaving(_) => None,
            },
            DeviceEvent::Remove(who) => {
                self.shows = Shows::Leaving(who);
                None
            }
            DeviceEvent::RemoveNow => match &self.shows {
                Shows::Leaving(who) => Some(DeviceWork::TakeOut(who.whom())),
                Shows::List(_) | Shows::Code(_) | Shows::Words { .. } | Shows::Line(_) => None,
            },
            DeviceEvent::Back => {
                self.shows = Shows::List(None);
                Some(DeviceWork::List)
            }
        };
        match self.shows {
            Shows::Code(_) => {}
            Shows::List(_) | Shows::Words { .. } | Shows::Line(_) | Shows::Leaving(_) => self.lens.close(),
        }
        self.busy = work.is_some();
        work
    }

    /// Takes what came of the work.
    pub(crate) fn done(&mut self, done: DeviceDone) {
        self.busy = false;
        match done {
            DeviceDone::Listed(list) | DeviceDone::Out(_, list) => self.shows = Shows::List(Some(list)),
            DeviceDone::In(line) => self.shows = Shows::Line(line),
            DeviceDone::Failed(why) => self.error = why,
        }
    }
}

/// `code` with the name that the person has typed. Without one the computer stands in the list with the day on which it came.
fn named(code: Vouched, name: &str) -> Result<Vouched, Text> {
    match Name::new(name) {
        Ok(name) => Ok(code.called(name)),
        Err(BadName::Empty) => Ok(code),
        Err(BadName::TooLong) => Err(Text::key("azdrive-storage-name-long")),
        Err(BadName::Hidden) => Err(Text::key("azdrive-storage-name-hidden")),
    }
}

/// Opens the dialog for the account of drive `drive_id`.
pub(crate) fn open(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    let Some(account) = s.slot_index(drive_id).and_then(|index| Some(s.slots[index].entry.space()?.0.to_string())) else {
        return;
    };
    s.popups_opened += 1;
    s.popup.open(Popup::Devices(Box::new(Dialog {
        number: s.popups_opened,
        drive_id: drive_id.to_string(),
        account,
        shows: Shows::List(None),
        lens: Lens::default(),
        busy: false,
        error: Text::default(),
    })));
    press(info, app, s, DeviceEvent::Back);
}

pub(crate) fn press(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, event: DeviceEvent) {
    let Some(Popup::Devices(d)) = s.popup.as_mut() else {
        return;
    };
    if let Some(work) = d.on(event) {
        let job = DeviceJob {
            number: d.number,
            drive_id: d.drive_id.clone(),
            account: d.account.clone(),
            work,
        };
        spawn(info, app, s, Job::Devices(job));
    }
}

impl DeviceJob {
    /// Whether a close that cut it off would leave a change half done.
    pub(crate) const fn cuts_data(&self) -> bool {
        match self.work {
            DeviceWork::LetIn(_) | DeviceWork::TakeOut(_) => true,
            DeviceWork::List => false,
        }
    }

    /// Does it. Blocking.
    pub(crate) fn run(self, accounts: &Accounts, keys: &Arc<dyn KeyringStore>) -> DeviceOutcome {
        let done = accounts
            .device(&self.account, keys)
            .and_then(|(device, _)| asks(&device, self.work, || accounts.makes_new_keys(&self.account)).map_err(NotOpen::from))
            .unwrap_or_else(|why| DeviceDone::Failed(says(&why)));
        DeviceOutcome {
            number: self.number,
            drive_id: self.drive_id,
            done,
        }
    }
}

/// Asks the servers. `took_out` is called when computers are out, also when the list cannot be read afterwards.
fn asks(device: &ThisDevice, work: DeviceWork, took_out: impl FnOnce()) -> Result<DeviceDone, Fault> {
    device.ready()?;
    Ok(match work {
        DeviceWork::List => DeviceDone::Listed(device.devices()?),
        DeviceWork::LetIn(code) => match device.let_in(&code)? {
            Decided::Counts | Decided::Waits { .. } => DeviceDone::In(device.address().to_string()),
            Decided::NotSent(_) => DeviceDone::Failed(Text::key("azdrive-devices-needs-passkey")),
        },
        DeviceWork::TakeOut(whom) => {
            // The page does not ask yet whether the files on those computers go too, so they stay.
            let out = device.take_out(whom, Wipe::Keep)?;
            took_out();
            DeviceDone::Out(out.devices.len(), device.devices()?)
        }
    })
}

/// The answer for the window.
pub(crate) struct DeviceOutcome {
    number: u64,
    drive_id: String,
    done: DeviceDone,
}

pub(crate) fn done(s: &mut DriveState, outcome: DeviceOutcome) {
    let DeviceOutcome { number, drive_id, done } = outcome;
    match &done {
        DeviceDone::Listed(list) => println!("AZDRIVE_DEVICES {drive_id} {}", list.len()),
        DeviceDone::In(_) => println!("AZDRIVE_DEVICE_IN {drive_id}"),
        DeviceDone::Out(count, _) => println!("AZDRIVE_DEVICES_OUT {drive_id} {count}"),
        DeviceDone::Failed(_) => {}
    }
    match s.popup.as_mut() {
        Some(Popup::Devices(d)) if d.number == number => d.done(done),
        // The dialog is gone. That a computer came in or went is seen the next time; that it did not is said now.
        _ => {
            if let DeviceDone::Failed(why) = done {
                s.error(why);
            }
        }
    }
}

// ==== What it shows ====

struct Press {
    app: RefAny,
    does: Does,
}

#[derive(Clone)]
enum Does {
    Event(DeviceEvent),
    /// The line for the new computer.
    Copy(String),
}

fn button(app: &RefAny, key: &str, kind: ButtonType, does: Does, why_not: Option<&str>) -> Dom {
    let press = RefAny::new(Press { app: app.clone(), does });
    let mut button = Button::with_type(l10n::label(key), kind).with_on_click(press, on_press as ButtonOnClickCallbackType);
    if let Some(why) = why_not {
        button = button.with_disabled(l10n::label(why));
    }
    button.dom().with_css("margin-left: 6px; margin-top: 4px;")
}

fn day(at: u64) -> String {
    format_modified(Some(at), &chrono::Local)
}

/// What the person calls it. One without a name is "This computer", or it has the day on which it came.
fn name_of(listed: &Listed) -> String {
    match (&listed.called, listed.is_this) {
        (Called::Name(name), true) => t_args("azdrive-devices-this-named", &[("name", Arg::from(name.as_str()))]),
        (Called::Name(name), false) => name.as_str().to_string(),
        (Called::Number(_), true) => t("azdrive-devices-this"),
        (Called::Number(_), false) => since(listed),
    }
}

/// Since when it is in the account, or from when it counts.
fn since(listed: &Listed) -> String {
    let (key, at) = match listed.waits_until {
        None => ("azdrive-devices-since", listed.since),
        Some(until) => ("azdrive-devices-waits", until),
    };
    t_args(key, &[("when", Arg::from(day(at.as_secs())))])
}

/// The first signs of the number of a computer, to tell two of them apart that came in on the same day or have the same name, and the day on which
/// it was seen last. Where the name stands above, the day on which it came is here.
fn small_print(listed: &Listed) -> String {
    let number: String = listed.device.to_string().chars().take(8).collect();
    let seen = match listed.last_seen {
        Some(seen) => t_args("azdrive-devices-seen", &[("number", Arg::from(number)), ("when", Arg::from(utc_day(seen.start().as_secs())))]),
        None => number,
    };
    match &listed.called {
        Called::Name(_) => format!("{} · {seen}", since(listed)),
        Called::Number(_) => seen,
    }
}

/// The servers count days in UTC. In the zone of this computer the start of such a day can be the evening before.
pub(crate) fn utc_day(at: u64) -> String {
    use chrono::Datelike;
    let day = i64::try_from(at).ok().and_then(|at| chrono::DateTime::from_timestamp(at, 0));
    day.map(|day| {
        let weekday = day.weekday().num_days_from_monday();
        l10n::date_text(l10n::DateStyle::DayShortMonthYear, day.year(), day.month(), day.day(), weekday)
    })
    .unwrap_or_default()
}

/// Two computers have used the key of one: somebody may have copied it. It may also be the person's own backup, so nothing is taken out by itself.
/// This computer cannot take itself out, so there the words send the person to another one.
fn key_used_twice(listed: &Listed) -> Option<String> {
    let when = [("when", Arg::from(utc_day(listed.twice_on?.start().as_secs())))];
    let key = if listed.is_this { "azdrive-devices-twice-this" } else { "azdrive-devices-twice" };
    Some(t_args(key, &when))
}

fn list(devices: Option<&[Listed]>, app: &RefAny, busy: Option<&str>) -> Vec<Dom> {
    let event = |event| Does::Event(event);
    let Some(devices) = devices else {
        return vec![Dom::create_span_with_text(l10n::label("azdrive-devices-loading"))];
    };
    let row = |listed: &Listed| {
        let mut said = Dom::create_div()
            .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 180px; max-width: 420px;")
            .with_child(line_of(&name_of(listed), "font-weight: bold;"))
            .with_child(line_of(&small_print(listed), "font-size: 12px; opacity: 0.75;"));
        if let Some(twice) = key_used_twice(listed) {
            said.add_child(line_of(&twice, "color: system:danger;"));
        }
        let mut row = Dom::create_div()
            .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; margin-top: 8px;")
            .with_child(said);
        if !listed.is_this {
            let leaves = event(DeviceEvent::Remove(Leaving::One(listed.clone())));
            row.add_child(button(app, "azdrive-devices-remove", ButtonType::Default, leaves, busy));
        }
        row
    };
    let mut lines: Vec<Dom> = devices.iter().map(row).collect();
    let mut buttons = Vec::new();
    if devices.iter().filter(|listed| !listed.is_this).count() > 1 {
        let all = event(DeviceEvent::Remove(Leaving::AllOthers));
        buttons.push(button(app, "azdrive-devices-remove-others", ButtonType::Default, all, busy));
    }
    buttons.push(button(app, "azdrive-devices-add", ButtonType::Primary, event(DeviceEvent::Add), busy).with_id(ADD));
    lines.push(foot(buttons));
    lines
}

/// The dialog's title and content.
pub(crate) fn dialog_parts(d: &Dialog, app: &RefAny) -> (String, Dom) {
    let busy = d.busy.then_some("azdrive-add-wait-step");
    let event = |event| Does::Event(event);
    let back = || button(app, "azdrive-add-back", ButtonType::Default, event(DeviceEvent::Back), busy);
    let (title, mut lines) = match &d.shows {
        Shows::List(devices) => ("azdrive-devices-title", list(devices.as_deref(), app, busy)),
        Shows::Code(code) => {
            let mut lines = vec![
                Dom::create_span_with_text(l10n::label("azdrive-devices-code-how")),
                TextInput::create()
                    .with_text(AzString::from(code.as_str()))
                    .with_accessibility_name(l10n::label("azdrive-devices-code"))
                    .with_on_text_input(app.clone(), on_code as TextInputOnTextInputCallbackType)
                    .dom()
                    .with_css("margin-top: 8px;")
                    .with_id(CODE),
            ];
            lines.extend(camera::picture(&d.lens, app));
            let mut buttons = vec![back()];
            if let Some(key) = d.lens.button() {
                buttons.push(button(app, key, ButtonType::Default, event(DeviceEvent::Camera), busy).with_id(camera::BUTTON));
            }
            buttons.push(button(app, "azdrive-devices-compare", ButtonType::Primary, event(DeviceEvent::Compare), busy).with_id(COMPARE));
            lines.push(foot(buttons));
            ("azdrive-devices-add", lines)
        }
        Shows::Words { seen, name } => (
            "azdrive-devices-add",
            vec![
                Dom::create_span_with_text(l10n::label("azdrive-devices-words-how")),
                six_words(&words(seen.code())),
                Dom::create_span_with_text(l10n::label("azdrive-devices-name"))
                    .with_css("font-size: 12px; opacity: 0.75; margin-top: 8px; margin-bottom: 4px;"),
                TextInput::create()
                    .with_text(AzString::from(name.as_str()))
                    .with_accessibility_name(l10n::label("azdrive-devices-name"))
                    .with_on_text_input(app.clone(), on_name as TextInputOnTextInputCallbackType)
                    .dom()
                    .with_id(NAME),
                foot(vec![
                    button(app, "azdrive-devices-not-same", ButtonType::Default, event(DeviceEvent::Back), busy),
                    button(app, "azdrive-devices-same", ButtonType::Primary, event(DeviceEvent::Same), busy).with_id(SAME),
                ]),
            ],
        ),
        Shows::Line(line) => (
            "azdrive-devices-add",
            vec![
                Dom::create_span_with_text(l10n::label("azdrive-devices-line-how")),
                code_squares::one(line),
                line_of(line, "font-family: monospace; font-size: 11px; user-select: text; word-break: break-all; margin-top: 8px;")
                    .with_id(LINE),
                foot(vec![
                    button(app, "azdrive-devices-copy-line", ButtonType::Default, Does::Copy(line.clone()), None),
                    button(app, "azdrive-devices-done", ButtonType::Primary, event(DeviceEvent::Back), busy),
                ]),
            ],
        ),
        Shows::Leaving(who) => {
            let ask = match who {
                Leaving::One(listed) => t_args("azdrive-devices-ask-remove", &[("name", Arg::from(name_of(listed)))]),
                Leaving::AllOthers => t("azdrive-devices-ask-others"),
            };
            let buttons = vec![
                back(),
                button(app, "azdrive-devices-remove", ButtonType::Danger, event(DeviceEvent::RemoveNow), busy).with_id(REMOVE_NOW),
            ];
            ("azdrive-devices-title", vec![line_of(&ask, ""), foot(buttons)])
        }
    };
    if !d.error.is_empty() {
        lines.push(line_of(&t_text(&d.error), "color: system:danger; margin-top: 8px;").with_id(PROBLEM));
    }
    let body = Dom::create_div()
        .with_id(LIST)
        .with_css(crate::look::dialog_column())
        .with_children(DomVec::from(lines));
    (t(title), body)
}

extern "C" fn on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, does)) = data.downcast_ref::<Press>().map(|p| (p.app.clone(), p.does.clone())) else {
        return Update::DoNothing;
    };
    match does {
        Does::Event(event) => with_state(&mut app, &mut info, |info, app, s| press(info, app, s, event)),
        Does::Copy(line) => {
            copy_text(&mut info, &line);
            Update::DoNothing
        }
    }
}

extern "C" fn on_code(data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    typed(data, DeviceEvent::Typed(state.get_text().as_str().to_string()))
}

extern "C" fn on_name(data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    typed(data, DeviceEvent::Named(state.get_text().as_str().to_string()))
}

fn typed(mut data: RefAny, event: DeviceEvent) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<DriveState>() {
        if let Some(Popup::Devices(d)) = s.popup.as_mut() {
            // Typing starts no work.
            let _none = d.on(event);
        }
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

#[cfg(test)]
#[path = "account_devices_test.rs"]
mod account_devices_test;
