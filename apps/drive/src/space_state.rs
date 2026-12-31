//! What a person has to hear about the drive of a space, besides the answer to a press: the bar over the drive in view, and one notification.
//!
//! Example: somebody has broken into the storage and shows a state of the last week, in which the contract of yesterday is not there. AzDrive
//! has seen a newer one, so it takes nothing over and no file is deleted here. The bar says so for as long as it lasts
//! ([`Alarm::Refused`]). Another example: the operator had to set the storage back to a copy and has announced it. Then the bar tells once
//! that files can be there twice, and it goes with a press ([`Left::SetBack`]).
//!
//! It also says what is left to do for the keys, for example after a computer was removed while the storage did not answer ([`KeysLeft`]).
//!
//! What is wrong is decided in azlin-cloud-kit (`space`, `devices`), and by [`azlin_client::HeadStep`] below it. Here are the words.
//!
//! On stdout, for scripts: `AZDRIVE_SPACE_SAYS <drive id> <the key of the text>`, `AZDRIVE_SPACE_ANEW <drive id>`.

use std::collections::BTreeMap;

use azcloud_kit::{
    devices::KeysLeft,
    space::{Alarm, Left, SpaceDrive, Standing},
};
use azul::{callbacks::ButtonOnClickCallbackType, prelude::*, str::String as AzString};
use azul_appkit::l10n::{label, t_text, translate_text, Phrase, Text};

use crate::{accounts::NotOpen, ids, jobs::Job, spawn, with_state, DriveState};

/// What the person can do about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Helps {
    /// Nothing on this computer.
    Nothing,
    /// She has read it. The number is the time at which this device left the history.
    Seen(u64),
    /// She says that this computer begins anew in the space.
    BeginAnew,
}

/// One thing to say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Saying {
    pub text: Text,
    pub helps: Helps,
}

impl Saying {
    fn of(text: impl Into<Text>, helps: Helps) -> Saying {
        Saying { text: text.into(), helps }
    }
}

/// What is said of `standing`. An alarm goes before what is over. `seen` is the newest leaving that the person has read about.
pub(crate) fn saying(standing: Standing, seen: Option<u64>) -> Option<Saying> {
    if let Some(alarm) = standing.alarm {
        return Some(alarm_says(alarm));
    }
    let (left, at) = standing.left.filter(|(_, at)| seen.is_none_or(|seen| seen < *at))?;
    let key = match left {
        Left::SetBack => "azdrive-space-set-back",
        Left::NotAllowed => "azdrive-space-not-allowed",
        Left::NotShown { .. } => "azdrive-space-not-shown",
        Left::OtherHistory => "azdrive-space-other-history",
        // The person has asked for it herself.
        Left::BeganAnew => return None,
    };
    Some(Saying::of(Phrase::new(key), Helps::Seen(at)))
}

fn alarm_says(alarm: Alarm) -> Saying {
    match alarm {
        Alarm::Refused(why) => Saying::of(Phrase::new("azdrive-space-refused").arg("why", why.to_string()), Helps::Nothing),
        Alarm::Behind { shown, named } => {
            let phrase = Phrase::new("azdrive-space-behind").arg("shown", shown).arg("named", named);
            Saying::of(phrase, Helps::Nothing)
        }
        Alarm::NoteLost => Saying::of(Phrase::new("azdrive-space-note-lost"), Helps::BeginAnew),
        Alarm::UpdateNeeded => Saying::of(Phrase::new("azdrive-space-update"), Helps::Nothing),
        Alarm::MayNotWrite => Saying::of(Phrase::new("azdrive-space-may-not-write"), Helps::Nothing),
    }
}

/// What is said of the keys of the account, beside the files of one of its spaces.
fn keys_say(left: KeysLeft<'_>) -> Option<Saying> {
    let phrase = match left {
        KeysLeft::Nothing => return None,
        KeysLeft::Alarm(why) => Phrase::new("azdrive-account-alarm").arg("why", why.to_string()),
        KeysLeft::HerKey => Phrase::new("azdrive-keys-hers"),
        KeysLeft::Failed(why) => Phrase::new("azdrive-keys-failed").arg("why", why.to_string()),
        KeysLeft::NoAnswer(_) => Phrase::new("azdrive-keys-no-answer"),
        KeysLeft::NoSignedTime => Phrase::new("azdrive-keys-no-time"),
        KeysLeft::AManager => Phrase::new("azdrive-keys-manager"),
    };
    Some(Saying::of(phrase, Helps::Nothing))
}

/// What goes first. A false list goes before everything. The rest about the keys can last for days, so it hides nothing about the files.
fn first_of(keys: KeysLeft<'_>, standing: Standing, seen: Option<u64>) -> Option<Saying> {
    match keys {
        KeysLeft::Alarm(_) => keys_say(keys),
        KeysLeft::Nothing | KeysLeft::HerKey | KeysLeft::Failed(_) | KeysLeft::NoAnswer(_) | KeysLeft::NoSignedTime | KeysLeft::AManager => {
            saying(standing, seen).or_else(|| keys_say(keys))
        }
    }
}

/// What is said of drive `index` now.
fn said_of(s: &DriveState, index: usize) -> Option<Saying> {
    let slot = s.slots.get(index)?;
    let space = slot.space.as_ref()?;
    let (account, number) = slot.entry.space()?;
    // An account that does not work any more is the reason for whatever else is wrong.
    if let Some(NotOpen::Stays(text) | NotOpen::Later(text)) = s.keyrings.accounts().trouble(account) {
        return Some(Saying::of(text, Helps::Nothing));
    }
    let keys = s.keyrings.accounts().keys(account);
    let left = match (&keys, number.parse()) {
        (Some(round), Ok(number)) => round.left(number),
        // No round has ended yet.
        (None, _) | (_, Err(_)) => KeysLeft::Nothing,
    };
    first_of(left, space.standing(), s.settings.left_seen.get(&slot.entry.id).copied())
}

/// What a button of the bar carries.
struct Press {
    app: RefAny,
    drive_id: String,
    helps: Helps,
}

/// The bar over the drive in view.
pub(crate) fn bar(s: &DriveState, app: &RefAny) -> Option<Dom> {
    let index = s.current_drive()?;
    let saying = said_of(s, index)?;
    let button = match saying.helps {
        Helps::Nothing => None,
        Helps::Seen(_) => Some("azdrive-space-seen"),
        Helps::BeginAnew => Some("azdrive-space-begin-anew"),
    };
    let mut bar = Dom::create_div()
        .with_id(ids::SPACE_BAR)
        .with_css(
            "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; padding: 8px 12px; \
             background: #FFF4CE; color: #3B2E00;",
        )
        .with_child(
            Dom::create_div()
                .with_css("flex-grow: 1; min-width: 180px; margin-right: 12px;")
                .with_child(Dom::create_span_with_text(AzString::from(t_text(&saying.text)))),
        );
    if let Some(button) = button {
        let press = Press {
            app: app.clone(),
            drive_id: s.slots[index].entry.id.clone(),
            helps: saying.helps,
        };
        bar.add_child(
            Button::create(label(button))
                .with_on_click(RefAny::new(press), on_press as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::SPACE_BAR_BUTTON),
        );
    }
    Some(bar)
}

extern "C" fn on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, drive_id, helps)) = data.downcast_ref::<Press>().map(|p| (p.app.clone(), p.drive_id.clone(), p.helps)) else {
        return Update::DoNothing;
    };
    with_state(&mut app, &mut info, |info, app, s| match helps {
        Helps::Nothing => {}
        Helps::Seen(at) => {
            s.settings.left_seen.insert(drive_id, at);
            crate::save_settings(info, app, s);
        }
        Helps::BeginAnew => {
            let space = s.slot_index(&drive_id).and_then(|index| s.slots[index].space.clone());
            if let Some(space) = space {
                spawn(info, app, s, Job::BeginAnew { drive_id, space });
            }
        }
    })
}

/// Runs on a worker: this computer begins anew in the space.
pub(crate) fn begin_anew(space: &SpaceDrive) -> Result<(), String> {
    space.begin_anew().map_err(|why| why.to_string())
}

/// It has begun anew, or it could not.
pub(crate) fn began_anew(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str, done: Result<(), String>) {
    match done {
        Ok(()) => {
            println!("AZDRIVE_SPACE_ANEW {drive_id}");
            crate::changed(info, app, s, drive_id, "");
            crate::sync_jobs::request_pass(info, app, s, drive_id);
        }
        Err(why) => s.error(Phrase::new("azdrive-account-not-open").arg("why", why)),
    }
}

/// What the notifications have told of each drive.
#[derive(Debug, Default)]
pub(crate) struct Told(BTreeMap<String, Text>);

impl Told {
    /// Whether `now` is something else than what was said of the drive before.
    fn changes(&mut self, drive_id: &str, now: Option<&Text>) -> bool {
        if self.0.get(drive_id) == now {
            return false;
        }
        match now {
            Some(text) => self.0.insert(drive_id.to_string(), text.clone()),
            None => self.0.remove(drive_id),
        };
        true
    }
}

/// The timer: tells what is new, each thing once, and tries the drive in view again when it did not open. `true`: the window has to be drawn
/// again.
pub(crate) fn tick(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) -> bool {
    let now: Vec<(String, Option<Text>)> = (0..s.slots.len())
        .filter(|&index| s.slots[index].space.is_some())
        .map(|index| (s.slots[index].entry.id.clone(), said_of(s, index).map(|saying| saying.text)))
        .collect();
    let mut changed = false;
    for (drive_id, text) in now {
        if !s.space_told.changes(&drive_id, text.as_ref()) {
            continue;
        }
        changed = true;
        if let Some(text) = text {
            println!("AZDRIVE_SPACE_SAYS {drive_id} {}", text.keys().first().copied().unwrap_or_default());
            let name = s.drive_name(&crate::browse::Place::folder(&drive_id, ""));
            let body = format!("{name}: {}", translate_text(info, &text));
            info.post_notification(Notification::create(format!("azdrive-space-{drive_id}"), "AzDrive").with_body(body));
        }
    }
    let closed = s.current_drive_id().filter(|id| s.unlocks.why_closed(id).is_some());
    if let Some(drive_id) = closed {
        // One that would stay closed is not asked for (`Unlocks::want`).
        crate::unlock::read_quietly(info, app, s, &[drive_id]);
    }
    changed
}

#[cfg(test)]
#[path = "space_state_test.rs"]
mod space_state_test;
