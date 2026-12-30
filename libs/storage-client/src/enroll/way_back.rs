//! Coming back without a device: with the code on the paper, or with the cards of two contacts.
//!
//! Example: Anna's only laptop burns. She buys a new one, scans her paper, and the new laptop does this:
//!
//! 1. It makes the keys of the way out of the code ([`WayBack::by_code`]). That takes a second and half a gigabyte, on
//!    purpose: whoever guesses codes pays it for each guess.
//! 2. It signs in with them ([`WayBack::signing_key`]). The credential is good for ten minutes, and for nothing but
//!    reading the team log and sending the entries of the next step.
//! 3. The way signs the entry with which the new laptop comes in ([`WayBack::bring_in`]). The entry waits for two days,
//!    and every device of Anna that is still there shows it. No device of hers can end the wait alone: whoever has stolen
//!    her phone would keep her out for ever. A second owner of the account can.
//! 4. After the wait the laptop signs in as itself, opens the key of the person with the way ([`WayBack::person_key`]),
//!    and makes the next one ([`Renewed`](super::Renewed)).

use azlin_keys::strong::{
    recovery::{ContactsSecret, StrongCode, WayForm, WayKeys, WayOwner, WayPublic},
    KeyBundle,
};
use azlin_regbase::{DocumentKey, Way};
use azlin_seams::{AccountId, Entropy, MemberId, Stamp};
use azlin_teamlog::{Op, Signer, TeamState, WaysNow, WaysStand, Which, Wipe};
use azlin_wire::verbs::{TeamChange, WrapKind, WrappedKey};
use azul_crypto::policy::Policy;

use super::{
    entry::{NoEntry, Signed},
    opens::{open_newest, NoPersonKey},
    own_keys::{document_key, NoKeys, OwnDevice},
    person::{key_in, only_entries, way_for_log},
};
use crate::signed_in::{keys_of_person, TeamLog};

/// The keys that come out of a way back. They are in the memory only, and nobody has to keep them.
#[derive(Debug)]
pub struct WayBack {
    keys: WayKeys,
    sign: DocumentKey,
    way: Way,
}

/// What the log says about a way that somebody showed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WayStanding {
    /// It counts.
    Counts,
    /// It is in a set that does not count before this time.
    Waits { until: Stamp },
    /// The log does not name it: a new paper was made since, or this one belongs to somebody else.
    NotKnown,
}

/// What happens to the devices that the person had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OldDevices {
    /// They are gone and nobody has them, or the person still uses them.
    Stay,
    /// Somebody else can have one. All of them are out at once, and only the new one waits.
    Out { wipe: Wipe },
}

impl WayBack {
    /// The keys of the code on the paper.
    ///
    /// # Errors
    ///
    /// Too little memory.
    pub fn by_code(
        owner: &WayOwner,
        code: &StrongCode,
        form: WayForm,
        now: Stamp,
    ) -> Result<WayBack, NoKeys> {
        let policy = Policy::strongest().at(now.as_secs());
        WayBack::of(WayKeys::of_code(&policy, code, owner, form)?)
    }

    /// The keys of the secret that two contacts have put together from their cards.
    ///
    /// # Errors
    ///
    /// Too little memory.
    pub fn by_contacts(
        owner: &WayOwner,
        secret: &ContactsSecret,
        form: WayForm,
        now: Stamp,
    ) -> Result<WayBack, NoKeys> {
        let policy = Policy::strongest().at(now.as_secs());
        WayBack::of(WayKeys::of_contacts(&policy, secret, owner, form)?)
    }

    fn of(keys: WayKeys) -> Result<WayBack, NoKeys> {
        let (way, _) = way_for_log(&keys.public()?)?;
        Ok(WayBack {
            sign: document_key(keys.signing_keys())?,
            keys,
            way,
        })
    }

    #[must_use]
    pub fn account(&self) -> AccountId {
        self.keys.owner().account
    }

    #[must_use]
    pub fn member(&self) -> MemberId {
        self.keys.owner().member
    }

    #[must_use]
    pub const fn way(&self) -> Way {
        self.way
    }

    /// The key with which the way signs in and signs entries. Its public half stands in the log.
    #[must_use]
    pub const fn signing_key(&self) -> &DocumentKey {
        &self.sign
    }

    /// The public halves, for a set of ways ([`NewWays`](super::NewWays)).
    ///
    /// # Errors
    ///
    /// The keys are none. That does not happen with keys that were made here.
    pub fn public(&self) -> Result<WayPublic, NoKeys> {
        Ok(self.keys.public()?)
    }

    /// Whether the log names this way. The program asks before it shows anything to the person: "this is an old paper"
    /// helps her more than a refusal of the server.
    #[must_use]
    pub fn standing(&self, log: &TeamState) -> WayStanding {
        let is_mine = |set: &WaysNow<'_>| {
            let keys = set.ways.get(&self.way);
            keys.is_some_and(|keys| keys.sign == *self.sign.public())
        };
        let mut sets = log.ways_of(&self.member()).into_iter();
        match sets.find(is_mine).map(|set| set.stands) {
            Some(WaysStand::Counts) => WayStanding::Counts,
            Some(WaysStand::Waits(until)) => WayStanding::Waits { until },
            None => WayStanding::NotKnown,
        }
    }

    /// Until when this way brings nobody in, because somebody above the person has stopped what it had begun. Until then it still says no
    /// to an order of somebody else ([`WayBack::stop`]).
    ///
    /// `None`: nobody has stopped it. Whether it counts says [`WayBack::standing`].
    #[must_use]
    pub fn barred_until(&self, log: &TeamState, now: Stamp) -> Option<Stamp> {
        match self.standing(log) {
            WayStanding::Counts => {}
            // The bar is on the paper that counts now, and this is another one.
            WayStanding::Waits { .. } | WayStanding::NotKnown => return None,
        }
        let ways = log.member(&self.member())?.recovery.as_ref()?;
        ways.barred_until(self.way, now)
    }

    /// The entries with which the device `new` comes in, signed by the way. No envelope goes with them: nobody here has the
    /// key of the person, and the one that is sealed to the way lies on the servers already.
    ///
    /// Whoever calls it has read the log just now. An older one does no harm: when the log has gone on, the servers refuse the entries,
    /// because they name the one before them. And while the servers do not know the time they let no device in.
    ///
    /// # Errors
    ///
    /// The way does not count, or the rules of the log do not take the entries.
    pub fn bring_in(
        &self,
        log: &TeamState,
        new: &OwnDevice,
        old: OldDevices,
        now: Stamp,
        ent: &mut dyn Entropy,
    ) -> Result<TeamChange, NoEntry> {
        let member = self.member();
        let mut orders = Vec::with_capacity(2);
        match old {
            OldDevices::Stay => {}
            OldDevices::Out { wipe } => orders.push(Op::DeviceRemove {
                which: Which::All { member },
                wipe,
            }),
        }
        orders.push(Op::DeviceAdd {
            member,
            device: new.id(),
            keys: new.public().clone(),
            note: None,
        });
        Ok(only_entries(self.signs(log, now, orders, ent)?.entries)?)
    }

    /// Signs the orders as this way, behind the end of the log.
    pub(super) fn signs(
        &self,
        log: &TeamState,
        now: Stamp,
        orders: Vec<Op>,
        ent: &mut dyn Entropy,
    ) -> Result<Signed, NoEntry> {
        let signer = Signer::Recovery {
            member: self.member(),
            way: self.way,
        };
        Signed::behind(log, (signer, &self.sign), now, orders, ent)
    }

    /// Takes the key of the person out of what `space_key_get` gave the new device for `KeysOf::Owner`. The servers give it
    /// only when the wait is over.
    ///
    /// # Errors
    ///
    /// See [`NoPersonKey`].
    pub fn person_key(
        &self,
        log: &TeamState,
        keys: &[WrappedKey],
        now: Stamp,
    ) -> Result<KeyBundle, NoPersonKey> {
        let member = self.member();
        let named = key_in(log, &member)?;
        let seal = self.public().map_err(NoEntry::from)?.seal;
        let of_ways = keys.iter().filter(|key| key.kind == WrapKind::Recovery);
        let me = (&seal, self.keys.seal_secret());
        open_newest(of_ways, &member, &named, me, now)
    }

    /// Every key of the person that this way opens, the newest first. It can be a way that does not count any more.
    ///
    /// Example: Anna had lost everything, and her new laptop has made a key without the one before
    /// ([`Renewed::anew`](super::Renewed::anew)). A year later she finds her old paper in a book. It lets nobody in, but it opens the key
    /// that she had then. With that key behind her own ones in [`OpensWith`](crate::signed_in::OpensWith) her laptop opens the space in
    /// which she was alone, and the next round over the spaces seals it to her newest key.
    ///
    /// `keys` is what `space_key_get` gives a device of hers for `KeysOf::Owner`.
    ///
    /// # Errors
    ///
    /// [`NoPersonKey::NotGiven`]: the paper opens no key of hers.
    pub fn person_keys(
        &self,
        log: &TeamLog,
        keys: &[WrappedKey],
        now: Stamp,
    ) -> Result<Vec<KeyBundle>, NoPersonKey> {
        let opened = keys_of_person(log, &self.member(), self.keys.seal_secret(), keys, now);
        let opened = opened.map_err(NoPersonKey::NotYours)?.keys;
        if opened.is_empty() {
            return Err(NoPersonKey::NotGiven);
        }
        Ok(opened)
    }
}
