//! A second device: the new one shows its code, a device of the account reads it and signs the entry.

use std::time::{Duration, Instant};

use azlin_enroll::{
    join_code::{JoinCode, NoJoinCode},
    OWN_DEVICE_LIFE,
};
use azlin_regbase::HardwareKey;
use azlin_seams::{AccountId, Entropy, MemberId, Stamp};
use azlin_teamlog::{DeviceState, Op, PublicKeys, TeamState};
use azlin_wire::{
    values::{SealedNote, Setting},
    verbs::TeamChange,
};
use azul_crypto::policy::Policy;

use super::{
    entry::{Inside, NoEntry, Order, WithKey},
    note::DeviceNote,
    own_keys::{NoKeys, OwnDevice},
    person::{change_of, older_of, person_in, seal, strong_of},
};
use crate::new_keys::names::{EntryNames, Name};

/// How long a new device shows its code. Then it makes new keys and a new code.
pub const CODE_LIFE: Duration = Duration::from_secs(OWN_DEVICE_LIFE.as_secs());

/// The code was shown for longer than [`CODE_LIFE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("this code is too old")]
pub struct TooOld;

/// The log that was read belongs to another account than the one that the phone showed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("this is the log of another account")]
pub struct OtherAccount;

/// A device that is in no account yet.
#[derive(Debug)]
pub struct NewDevice {
    own: OwnDevice,
    chip: Option<HardwareKey>,
    made: Instant,
}

/// What the log of an account says about a device that wants to come in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// It is in. The screen shows the account and the person, both from the log.
    In { member: MemberId },
    /// It is in at this time, unless somebody stops it before.
    Waits { member: MemberId, until: Stamp },
    /// It was in and was taken out.
    Out,
    /// No entry names it. The phone has not signed yet, or the server keeps the entry back.
    NotThere,
    /// An entry names its id with keys that are not its own. Somebody put his own device in the place of this one.
    OtherKeys,
}

impl NewDevice {
    /// Draws the keys. `now` is the clock that only runs forward: the time on the wall can be set, and it can be
    /// days off.
    ///
    /// # Errors
    ///
    /// No random numbers.
    pub fn draw(
        chip: Option<HardwareKey>,
        now: Instant,
        ent: &mut dyn Entropy,
    ) -> Result<NewDevice, NoKeys> {
        Ok(NewDevice {
            own: OwnDevice::draw(ent)?,
            chip,
            made: now,
        })
    }

    #[must_use]
    pub const fn own(&self) -> &OwnDevice {
        &self.own
    }

    /// The device, once [`NewDevice::standing`] has found it in the log. The program keeps its keys from then on.
    #[must_use]
    pub fn into_own(self) -> OwnDevice {
        self.own
    }

    /// The code to show.
    ///
    /// # Errors
    ///
    /// It was shown for long enough.
    pub fn code(&self, now: Instant) -> Result<JoinCode, TooOld> {
        if now.saturating_duration_since(self.made) > CODE_LIFE {
            return Err(TooOld);
        }
        Ok(self.own.join_code(self.chip))
    }

    /// Looks for this device in the log that was read of `account`, the number that the phone showed. See
    /// [`OwnDevice::standing`].
    ///
    /// # Errors
    ///
    /// The log is the one of another account.
    pub fn standing(
        &self,
        log: &TeamState,
        account: &AccountId,
        now: Stamp,
    ) -> Result<Standing, OtherAccount> {
        self.own.standing(log, account, now)
    }
}

impl OwnDevice {
    /// Looks for this device in the log that was read of `account`.
    ///
    /// Whoever read the log has begun with an empty one of this account, so the first entry has been compared with
    /// the number already (`azlin_teamlog::admit`): a server cannot show the log of another account.
    ///
    /// Example: Bob has let Anna's new laptop in, and it waits for a day. In the evening she switches it off. The next
    /// morning it shows no code any more. It has the keys that it kept, and with them it finds itself in the log.
    ///
    /// # Errors
    ///
    /// The log is the one of another account.
    pub fn standing(
        &self,
        log: &TeamState,
        account: &AccountId,
        now: Stamp,
    ) -> Result<Standing, OtherAccount> {
        if log.account() != *account {
            return Err(OtherAccount);
        }
        let Some(device) = log.device(&self.id()) else {
            return Ok(Standing::NotThere);
        };
        if device.keys != *self.public() {
            return Ok(Standing::OtherKeys);
        }
        let member = device.member;
        Ok(match device.state {
            DeviceState::Revoked => Standing::Out,
            DeviceState::Active => Standing::In { member },
            DeviceState::Pending { hold_until } if now >= hold_until => Standing::In { member },
            DeviceState::Pending { hold_until } => Standing::Waits {
                member,
                until: hold_until,
            },
        })
    }
}

/// A code that a device of the account has read. It says nothing yet about whose device it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeenCode(JoinCode);

impl SeenCode {
    /// What the camera has put together.
    #[must_use]
    pub const fn new(code: JoinCode) -> SeenCode {
        SeenCode(code)
    }

    /// The text that a person copied from the other screen.
    ///
    /// # Errors
    ///
    /// The text is no code of a device.
    pub fn from_text(text: &str) -> Result<SeenCode, NoJoinCode> {
        JoinCode::from_text(text).map(SeenCode)
    }

    #[must_use]
    pub const fn code(&self) -> &JoinCode {
        &self.0
    }

    /// The person has compared the words on both screens and says that they are the same. Nothing but her answer
    /// calls this.
    #[must_use]
    pub fn same_words(self) -> Vouched {
        Vouched {
            code: self.0,
            name: None,
        }
    }
}

/// A code of which a person has said that it is the one on the screen of her new device. Only such a code gets an
/// entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vouched {
    code: JoinCode,
    name: Option<Name>,
}

/// Why a device was not let in.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotLetIn {
    #[error(transparent)]
    Entry(#[from] NoEntry),
    /// The keys in the code are none.
    #[error("the keys of the new device cannot be used")]
    Keys,
}

impl Vouched {
    #[must_use]
    pub const fn code(&self) -> &JoinCode {
        &self.code
    }

    /// What the person calls the new device, for example "Anna's laptop". It is sealed, and only the people of the account read
    /// it. A device without a name stands in each list with the first digits of its number.
    #[must_use]
    pub fn called(self, name: Name) -> Vouched {
        Vouched {
            name: Some(name),
            ..self
        }
    }

    /// What lets the new device in, made by another device of the same person: the signed entry, and her key sealed to
    /// the new device. `note` goes with it: what the new device has to know to notice when it is shown an older state,
    /// sealed to it. The entry names its hash, so no server can put another one in its place.
    ///
    /// The name of the device goes along when `inside` has the key of the names ([`Inside::with_names`]).
    ///
    /// # Errors
    ///
    /// This device is not in the account, or the keys in the code are none.
    pub fn let_in(
        &self,
        inside: &WithKey<'_>,
        note: &DeviceNote,
        ent: &mut dyn Entropy,
    ) -> Result<TeamChange, NotLetIn> {
        let member = inside.own()?.member;
        let (order, note) = self.order_for(member, inside, note, ent)?;
        let signed = inside.sign(vec![order], ent)?;
        // A device that has to wait is not among them. The first device that is open when the time is over gives it the key
        // (`missing_wraps`): a server that was broken into would hand the key out before anybody could stop the entry.
        let person = person_in(&signed.after, &member, inside.now)?;
        let older = older_of(&person);
        let envelopes = seal(inside, inside.stored, &person, inside.person, older, ent)?;
        Ok(change_of(
            signed.entries,
            envelopes,
            &person,
            Setting::Is(note),
        )?)
    }

    /// The order that lets this device in as one of `member`, and the note that goes with it. `member` can be somebody else
    /// than the person of the device that signs: a second owner lets Anna's new laptop in, when all of hers are gone.
    pub(super) fn order_for(
        &self,
        member: MemberId,
        inside: &Inside<'_>,
        note: &DeviceNote,
        ent: &mut dyn Entropy,
    ) -> Result<(Order, SealedNote), NotLetIn> {
        let device = self.code.device;
        let keys = PublicKeys::from_columns(self.code.keys.clone()).map_err(|_| NotLetIn::Keys)?;
        let kem = strong_of(&keys).map_err(|_| NotLetIn::Keys)?.kem;
        let policy = Policy::strongest().at(inside.now.as_secs());
        let account = inside.log.account();
        let (note, hash) = note.seal(&policy, &account, (&device, &kem), ent)?;
        let order = Op::DeviceAdd {
            member,
            device,
            keys,
            note: Some(hash),
        };
        let order = match (&self.name, inside.names) {
            (Some(name), Some(key)) => {
                let name = EntryNames::Device { name: name.clone() };
                Order::named(order, &name, key, ent).map_err(NoEntry::from)?
            }
            (Some(_), None) | (None, _) => order.into(),
        };
        Ok((order, note))
    }
}
