//! The devices of an Azlin drive (Options > Drives): the drive's members as its last look saw
//! them (the token server's `members` and `you`), each one but this computer with Remove. A
//! A bridge says whose it is and goes with its device. A
//! removal revokes that device's token families and credentials at once, from this computer
//! ([`azcloud_kit::SharedKeyring::remove_member`], named by a key the outbox keeps). That is all
//! it does: the device keeps the drive's key and what it copied, so the answer offers new keys.
//!
//! On stdout: `AZDRIVE_DEVICE_REMOVED <drive id> <member>`.

use azcloud_kit::azlin_contract::members::MemberName;
use azul::{callbacks::ButtonOnClickCallbackType, prelude::*, str::String as AzString};
use azul_appkit::l10n::{self, Phrase, Text};

use crate::{jobs::Job, periods, spawn, with_state, DriveState};

/// The members of a drive as its last look saw them, and which one is this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DriveDevices {
    pub members: Vec<String>,
    /// This computer's member; `None` when the token server did not say (nothing is offered
    /// then: it could be this one).
    pub you: Option<String>,
}

/// Whether a member name is a device someone may remove.
pub(crate) enum Removable {
    Yes,
    /// One of the token server's own names (a recovery hand-over waiting).
    No,
}

impl Removable {
    pub(crate) fn of(member: &str) -> Removable {
        if member == azcloud_kit::token::RECOVERY_MEMBER {
            Removable::No
        } else {
            Removable::Yes
        }
    }
}

impl DriveDevices {
    /// The devices the row offers to remove: every other one, none while this computer's own
    /// member is not known.
    pub(crate) fn removable(&self) -> Vec<&str> {
        let Some(you) = self.you.as_deref() else {
            return Vec::new();
        };
        self.members
            .iter()
            .map(String::as_str)
            .filter(|m| *m != you && matches!(Removable::of(m), Removable::Yes))
            .collect()
    }

    /// `member` was removed: it leaves the row, and its bridges with it.
    pub(crate) fn removed(&mut self, member: &str) {
        self.members.retain(|m| m != member && MemberName::of(m) != MemberName::BridgeOf(member));
    }

    /// What the row calls `member`: a bridge says whose it is.
    pub(crate) fn words(&self, member: &str) -> String {
        match MemberName::of(member) {
            MemberName::Device => l10n::t_args("azdrive-options-device", &[("device", l10n::Arg::from(member))]),
            MemberName::BridgeOf(_) => self.name_of(member),
        }
    }

    /// `member` in a sentence.
    pub(crate) fn name_of(&self, member: &str) -> String {
        match MemberName::of(member) {
            MemberName::Device => member.to_string(),
            MemberName::BridgeOf(device) if self.you.as_deref() == Some(device) => l10n::t("azdrive-options-bridge-here"),
            MemberName::BridgeOf(device) => l10n::t_args("azdrive-options-bridge", &[("device", l10n::Arg::from(device))]),
        }
    }
}

/// What a look said of `drive_id`'s members.
pub(crate) fn seen(s: &mut DriveState, drive_id: &str, status: &azcloud_kit::DriveStatus) {
    if status.members.is_empty() {
        return;
    }
    s.devices.insert(
        drive_id.to_string(),
        DriveDevices {
            members: status.members.clone(),
            you: status.you.clone(),
        },
    );
}

/// The words of a removal: the device and the drive.
pub(crate) fn removed_text(drive_name: &str, member: &str) -> Phrase {
    Phrase::new("azdrive-device-removed")
        .arg("device", member)
        .arg("name", drive_name)
}

/// The lines under `drive_id`'s row in Options > Drives: each device it may remove, with Remove.
pub(crate) fn rows(s: &DriveState, app: &RefAny, drive_id: &str) -> Vec<Dom> {
    let Some(devices) = s.devices.get(drive_id) else {
        return Vec::new();
    };
    devices
        .removable()
        .into_iter()
        .map(|member| {
            Dom::create_div()
                .with_css(
                    "display: flex; flex-direction: row; align-items: center; \
                     padding: 2px 0px 2px 28px;",
                )
                .with_child(
                    Dom::create_span_with_text(AzString::from(devices.words(member)))
                    .with_css("flex-grow: 1; font-size: 12px;"),
                )
                .with_child(
                    Button::create(l10n::label("azdrive-options-remove-device"))
                        .with_on_click(
                            RefAny::new(DeviceRef {
                                app: app.clone(),
                                drive_id: drive_id.to_string(),
                                member: member.to_string(),
                            }),
                            on_remove as ButtonOnClickCallbackType,
                        )
                        .dom(),
                )
        })
        .collect()
}

struct DeviceRef {
    app: RefAny,
    drive_id: String,
    member: String,
}

extern "C" fn on_remove(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, drive_id, member)) = data
        .downcast_ref::<DeviceRef>()
        .map(|d| (d.app.clone(), d.drive_id.clone(), d.member.clone()))
    else {
        return Update::DoNothing;
    };
    with_state(&mut app, &mut info, |info, app, s| {
        let fallback = s.token.url.clone();
        let token_url = s
            .slot_index(&drive_id)
            .and_then(|index| periods::azlin_drive(&s.slots[index].entry, fallback.as_deref()))
            .map(|(_, url)| url);
        let Some(token_url) = token_url else {
            s.error(Text::key("azdrive-no-token-server"));
            return;
        };
        let job = Job::RemoveDevice {
            token_url,
            drive_id,
            member,
            keyring: s.keyrings.user().clone(),
        };
        spawn(info, app, s, job);
    })
}

/// A removed device cannot sign in again, but it keeps the drive's key and what it already
/// copied: that is said, and new keys are offered (AZ-K4). An encrypted drive's window asks the
/// question in a dialog of its own ([`crate::encryption::Dialog::DeviceRemoved`]); a build without
/// the encryption says it in the status line.
fn tell_removed(s: &mut DriveState, drive_id: &str, name: &str, member: &str) {
    #[cfg(feature = "encryption")]
    {
        let _ = name;
        s.popup.open_when_free(crate::Popup::Encryption(
            crate::encryption::Dialog::DeviceRemoved {
                drive_id: drive_id.to_string(),
                device: member.to_string(),
            },
        ));
    }
    #[cfg(not(feature = "encryption"))]
    {
        let _ = drive_id;
        s.success(removed_text(name, member));
    }
}

/// What the removal of `member` from `drive_id` came to: said, and the device leaves the row.
pub(crate) fn removed(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    member: &str,
    result: Result<(), Text>,
) {
    let name = s
        .slot_index(drive_id)
        .map(|index| s.slots[index].entry.name.clone())
        .unwrap_or_else(|| drive_id.to_string());
    match result {
        Ok(()) => {
            println!("AZDRIVE_DEVICE_REMOVED {drive_id} {member}");
            let device = s.devices.get(drive_id).cloned().unwrap_or_default().name_of(member);
            if let Some(devices) = s.devices.get_mut(drive_id) {
                devices.removed(member);
            }
            // The device can sign in no more: it is no way back into the drive, and the recovery
            // health must not count it any longer (X-DELTA-AZDRIVE-KEYS-27).
            crate::recovery_health::state_mut(&mut s.settings.recovery.drives, drive_id)
                .device_removed();
            crate::save_settings(info, app, s);
            tell_removed(s, drive_id, &name, &device);
        }
        Err(why) => s.error(Text::key("azdrive-device-remove-failed").then(" ").then(why)),
    }
}

#[cfg(test)]
#[path = "devices_test.rs"]
mod devices_test;
