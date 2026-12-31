//! A new manager for a space in which nobody of the account is left who manages it.
//!
//! An owner or administrator of the account names somebody, also when he never was in the space. In a company with several of
//! them two people sign that, and they need not sit at one table.
//!
//! *Example.* Dave alone managed "Plans", and he has left the company. Bob still writes in it, and he can let nobody in. Anna
//! owns the account, Eve is an administrator, and neither of them was ever in "Plans".
//!
//! 1. Anna names Bob ([`names_manager`]), and [`NewManager::needs`] says "1 of 2 people have signed".
//! 2. She sends it to Eve over a chat, as a text ([`NewManager::squares`]). It is no secret: every server reads such an order.
//! 3. Eve pastes the text ([`SentManager::from_text`]). Her program finds out which space it is about, reads the lists of that
//!    space, and shows her who would become its manager and who has asked for it ([`SentManager::read`]). Then she signs beside
//!    Anna ([`NewManager::sign_beside`]) and sends the text back.
//! 4. Now it says "counts from tomorrow, 14:00, on; at once with the passkeys of both". Each of them can touch her key right after
//!    she has signed ([`NewManager::confirmed_by`]).
//! 5. One of the two sends it to the servers ([`NewManager::order`]).
//!
//! Why both: a program that somebody has put on Eve's laptop can sign beside Anna, and it has no finger. With Anna's passkey
//! alone only one person has looked at the order. Then it waits for a day, and Eve can stop it.
//!
//! When more people have to sign, Anna sends the same text to each of them, and puts what comes back together
//! ([`NewManager::together_with`]).
//!
//! Anna has no key of the space, so none goes along. When the new manager has none either, the next device of anybody who reads
//! in the space seals it to him ([`keep_space`](crate::new_keys::keep_space)). When nobody else reads in it, he gets none. So a
//! program offers those first who are in the space.
//!
//! The order names the entry before it. When somebody else writes into the member list in between, it is made and signed again
//! ([`NoOrder::ListMoved`]). That is rare: nobody manages the space.

use std::{collections::BTreeSet, iter};

use azlin_enroll::squares::{cut, read_text, NoRow, What};
use azlin_regbase::{CosignedBy, Cosigner, PasskeyId, PasskeyProof, SignatureSet};
use azlin_seams::{Entropy, Hash48, MemberId, SpaceId};
use azlin_spaces::{
    entry_hash, write_entry, Authority, EntryText, GrantRole, GrantTo, Payer, PersonSays, SpaceOp,
    SpaceRefusal, SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::TeamState;
use azlin_wire::{
    body::Body,
    values::{List, Setting},
    verbs::{GrantSet, SpaceChange, SpaceEntry},
};

use super::{
    orders::{alone, Counts, Draft, NoOrder, SpaceOrder},
    space::read,
};
use crate::{
    enroll::{Needs, NoKeys, OwnDevice, Sooner},
    new_keys::{JustRead, NoNewKey},
};

/// Why nobody is named, or why this device does not sign it. In every case no message has left this device.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotNamed {
    /// See [`NoOrder`]. [`SpaceRefusal::NotAManager`]: somebody of the account manages the space, or whoever has signed first
    /// is no owner or administrator.
    #[error(transparent)]
    Order(#[from] NoOrder),
    /// This person manages the space. Then he lets others in with the key of the space
    /// ([`RightChange::gives`](super::RightChange::gives)).
    #[error("this person manages the space, and gives its key along")]
    ManagesItself,
    /// What came from somebody else does not name a new manager for this space.
    #[error("this is no order that could be signed here")]
    NotAnOrder,
    /// The text is no order, or lines of it are missing.
    #[error(transparent)]
    Text(#[from] NoRow),
    /// Two copies are put together, and they are not copies of the same order.
    #[error("these are two different orders")]
    OtherOrder,
    /// This person has signed it already, on this device or on another one.
    #[error("you have signed this order already")]
    SignedAlready,
    /// Enough people have signed it.
    #[error("no further signature is needed")]
    EnoughSigned,
    /// The signature of this person changes nothing about it, because he is no owner and no administrator.
    #[error("your signature does not count for this order")]
    DoesNotCount,
}

impl From<NoNewKey> for NotNamed {
    fn from(why: NoNewKey) -> NotNamed {
        NotNamed::Order(why.into())
    }
}

/// The order that makes somebody the manager of a space without one, with the signatures and the passkeys that it has so far.
///
/// All of them are for the same bytes. Whoever changes one letter of the order has an order that nobody has signed.
#[derive(Clone, Debug)]
pub struct NewManager {
    draft: Draft<GrantSet>,
    member: MemberId,
}

/// Names a manager for a space in which nobody of the account is left who manages it. See the head of this module.
///
/// # Errors
///
/// See [`NotNamed`]. A signature that is still missing is no error: [`NewManager::needs`] says so.
pub fn names_manager(
    lists: &JustRead<'_>,
    member: MemberId,
    ent: &mut dyn Entropy,
) -> Result<NewManager, NotNamed> {
    let space = lists.who.list().space();
    let order = SpaceOp::Grant {
        to: GrantTo::Member(member),
        role: GrantRole::Manager,
        cap_bytes: None,
        payer: Payer::Owner,
    };
    let draft = Draft::sign(lists, GrantSet { space }, order, ent)?;
    let new = NewManager { draft, member };
    new.needs(lists)?;
    Ok(new)
}

impl NewManager {
    /// Who becomes the manager.
    #[must_use]
    pub const fn member(&self) -> MemberId {
        self.member
    }

    /// Who has signed it first. `None`: his device is not in the log.
    #[must_use]
    pub fn asked_by(&self, lists: &JustRead<'_>) -> Option<MemberId> {
        let device = lists.who.team().device(&self.draft.text.signer);
        device.map(|device| device.member)
    }

    /// The hash of the order. It is what a passkey is asked about (the `challenge` of WebAuthn).
    #[must_use]
    pub fn hash(&self) -> Hash48 {
        entry_hash(self.draft.entry.entry.as_bytes())
    }

    /// The passkeys of the person at this device, one of which she can confirm the order with. The order counts at once when
    /// everybody has confirmed it whose signature it needs. Whoever has no passkey sets one up first, or the order waits for a day.
    #[must_use]
    pub fn passkeys(&self, lists: &JustRead<'_>) -> Vec<PasskeyId> {
        let team = lists.who.team();
        let me = team.device(&lists.me.id());
        let me = me.and_then(|device| team.member(&device.member));
        me.map_or_else(Vec::new, |me| me.passkeys.keys().cloned().collect())
    }

    /// What it needs now. The answer comes from the rules of the member list themselves, so the servers will say the same.
    ///
    /// # Errors
    ///
    /// The rules do not take it, whoever else signs it, or the list has gone on since it was made.
    pub fn needs(&self, lists: &JustRead<'_>) -> Result<Needs, NotNamed> {
        match self.order(lists) {
            Ok(order) => Ok(match order.counts() {
                Counts::AtOnce => Needs::OnlySending,
                Counts::From(until) => Needs::Time {
                    until,
                    sooner: Sooner::WithPasskeys,
                },
            }),
            Err(NotNamed::Order(NoOrder::Refused(SpaceRefusal::QuorumShort { have, need }))) => {
                Ok(Needs::People { have, need })
            }
            Err(why) => Err(why),
        }
    }

    /// The order for the servers. One that waits is sent as well: its wait begins when the servers have it, and until its end
    /// every owner and administrator of the account can stop it.
    ///
    /// The servers take the passkeys of everybody whose signature it needs, or none. So with that of Anna alone it is sent
    /// without a passkey, and waits.
    ///
    /// # Errors
    ///
    /// Signatures are missing ([`SpaceRefusal::QuorumShort`]), or as for [`NewManager::needs`].
    pub fn order(&self, lists: &JustRead<'_>) -> Result<SpaceOrder<GrantSet>, NotNamed> {
        let (list, text) = (lists.who.list(), &self.draft.text);
        if list.next().is_none_or(|next| next < text.seq) {
            return Err(NoNewKey::ListsShort.into());
        }
        if list.place().is_none_or(|last| last.hash != text.prev) {
            return Err(NoOrder::ListMoved.into());
        }
        let order = match self.draft.clone().judged(lists) {
            Err(NoOrder::Refused(SpaceRefusal::NeedsAPasskey { .. })) => {
                let none = SpaceEntry {
                    passkeys: List::new(Vec::new()).ok_or(NoNewKey::TooLong)?,
                    ..self.draft.entry.clone()
                };
                self.with(none).draft.judged(lists)?
            }
            judged => judged?,
        };
        match order.authority {
            Authority::AdminOverride => Ok(order),
            Authority::Creator
            | Authority::Manager
            | Authority::SelfLeave
            | Authority::AdminRevoke
            | Authority::OwnOrder => Err(NotNamed::ManagesItself),
        }
    }

    /// The order as rows of text, one for each square that a camera reads ([`squares`](azlin_enroll::squares)). Joined with line
    /// breaks they are the text that goes to the next administrator, and back again.
    ///
    /// # Errors
    ///
    /// The order is too long for a row of squares. It has room for the signatures of two people.
    pub fn squares(&self) -> Result<Vec<String>, NotNamed> {
        let sent = alone(self.draft.entry.clone())?.write();
        let sent = sent.map_err(|_| NoNewKey::TooLong)?;
        cut(What::SpaceOrder, &sent).map_err(|_| NoNewKey::TooLong.into())
    }

    /// This person signs beside the ones who have signed already.
    ///
    /// # Errors
    ///
    /// His signature would change nothing: he has signed already, enough people have, or he is no administrator. Then none is
    /// made.
    pub fn sign_beside(
        &self,
        lists: &JustRead<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<NewManager, NotNamed> {
        let team = lists.who.team();
        let me = team.device(&lists.me.id()).ok_or(NoNewKey::NotIn)?.member;
        let Needs::People { have, .. } = self.needs(lists)? else {
            return Err(NotNamed::EnoughSigned);
        };
        if self.signers(team).contains(&me) {
            return Err(NotNamed::SignedAlready);
        }
        let beside = Cosigner {
            by: CosignedBy::Device {
                device: lists.me.id(),
            },
            signatures: signs(&self.draft.text, lists.me, ent)?,
        };
        let entry = &self.draft.entry;
        let signed = self.with(SpaceEntry {
            cosigners: joined(&entry.cosigners, &[beside], |one, other| one.by == other.by)?,
            ..entry.clone()
        });
        match signed.needs(lists)? {
            Needs::People { have: now, .. } if now <= have => Err(NotNamed::DoesNotCount),
            // An order of a space is never carried.
            Needs::InTheLog { .. } => Err(NotNamed::EnoughSigned),
            Needs::People { .. } | Needs::Passkeys | Needs::Time { .. } | Needs::OnlySending => {
                Ok(signed)
            }
        }
    }

    /// The order with the signatures and the passkeys of another copy as well.
    ///
    /// *Example.* Three people have to sign. Anna has sent her text to Eve and to Carl, and each of them sends back a copy with
    /// his own signature. She puts both into hers.
    ///
    /// # Errors
    ///
    /// `other` is a copy of another order.
    pub fn together_with(
        &self,
        lists: &JustRead<'_>,
        other: &NewManager,
    ) -> Result<NewManager, NotNamed> {
        let (mine, other) = (&self.draft.entry, &other.draft.entry);
        if mine.entry != other.entry {
            return Err(NotNamed::OtherOrder);
        }
        let both = self.with(SpaceEntry {
            cosigners: joined(&mine.cosigners, other.cosigners.as_slice(), |one, other| {
                one.by == other.by
            })?,
            passkeys: joined(&mine.passkeys, other.passkeys.as_slice(), is_same_passkey)?,
            ..mine.clone()
        });
        both.needs(lists)?;
        Ok(both)
    }

    /// The order with the answer of one more passkey. The browser or the phone asked it about [`NewManager::hash`]. It has to be
    /// that of somebody who has signed the order. Example: Anna signs and touches her key, sends the text to Eve, and Eve does
    /// the same.
    ///
    /// # Errors
    ///
    /// [`NoOrder::AnotherPasskey`], or as for [`NewManager::needs`].
    pub fn confirmed_by(
        &self,
        lists: &JustRead<'_>,
        answer: PasskeyProof,
    ) -> Result<NewManager, NotNamed> {
        let (team, hash, answers) = (lists.who.team(), self.hash(), [answer]);
        let is_hers = |signer: &MemberId| {
            let says = lists.team.person_says(team, signer, &hash, &answers);
            match says {
                PersonSays::Yes => true,
                PersonSays::No | PersonSays::HasNone | PersonSays::NotKnown => false,
            }
        };
        if !self.signers(team).iter().any(is_hers) {
            return Err(NoOrder::AnotherPasskey.into());
        }
        let entry = &self.draft.entry;
        let confirmed = self.with(SpaceEntry {
            passkeys: joined(&entry.passkeys, &answers, is_same_passkey)?,
            ..entry.clone()
        });
        confirmed.needs(lists)?;
        Ok(confirmed)
    }

    /// The same order with these signatures and passkeys.
    fn with(&self, entry: SpaceEntry) -> NewManager {
        NewManager {
            draft: Draft {
                entry,
                ..self.draft.clone()
            },
            member: self.member,
        }
    }

    /// The people whose signatures it has.
    fn signers(&self, team: &TeamState) -> BTreeSet<MemberId> {
        let cosigners = self.draft.entry.cosigners.as_slice().iter();
        let beside = cosigners.filter_map(|cosigner| match cosigner.by {
            CosignedBy::Device { device } => Some(device),
            // No entry of a space is signed with a way back.
            CosignedBy::Recovery { .. } => None,
        });
        let devices = iter::once(self.draft.text.signer).chain(beside);
        devices
            .filter_map(|device| team.device(&device).map(|device| device.member))
            .collect()
    }
}

/// An order that somebody has sent to this person, as it was pasted. Nobody has checked it yet, so it says only for which space
/// it is: the lists of that space are read first.
#[derive(Clone, Debug)]
pub struct SentManager(NewManager);

impl SentManager {
    /// Reads the text of [`NewManager::squares`].
    ///
    /// # Errors
    ///
    /// [`NotNamed::Text`] and [`NotNamed::NotAnOrder`].
    pub fn from_text(text: &str) -> Result<SentManager, NotNamed> {
        let sent = read_text(What::SpaceOrder, text)?;
        let sent = SpaceChange::read(&sent).map_err(|_| NotNamed::NotAnOrder)?;
        let SpaceChange {
            entry,
            keys,
            ends: Setting::Unset,
            guests: Setting::Unset,
        } = sent
        else {
            return Err(NotNamed::NotAnOrder);
        };
        let text = read(&entry).ok_or(NotNamed::NotAnOrder)?.text;
        let SpaceOp::Grant {
            to: GrantTo::Member(member),
            role: GrantRole::Manager,
            cap_bytes: None,
            payer: Payer::Owner,
        } = text.op
        else {
            return Err(NotNamed::NotAnOrder);
        };
        if !keys.as_slice().is_empty() {
            return Err(NotNamed::NotAnOrder);
        }
        let ask = GrantSet { space: text.space };
        let draft = Draft { ask, text, entry };
        Ok(SentManager(NewManager { draft, member }))
    }

    /// For which space it is.
    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.0.draft.text.space
    }

    /// Checks the signature and the place of the order, with the lists of its space. What comes out can be shown: this is what the
    /// first administrator has signed. Whoever reads it has not said yes to anything yet.
    ///
    /// # Errors
    ///
    /// The list has gone on since the order was made ([`NoOrder::ListMoved`]), a signature does not hold, or it is something else.
    pub fn read(self, lists: &JustRead<'_>) -> Result<NewManager, NotNamed> {
        if lists.who.list().space() != self.space() {
            return Err(NotNamed::NotAnOrder);
        }
        match self.0.needs(lists) {
            Ok(_needs) => Ok(self.0),
            // A manager of the space has signed it, without the key. That is no order of an administrator.
            Err(NotNamed::ManagesItself) => Err(NotNamed::NotAnOrder),
            Err(why) => Err(why),
        }
    }
}

/// The signature of this device under an entry of the member list, whoever has signed it first.
fn signs(
    text: &EntryText,
    me: &OwnDevice,
    ent: &mut dyn Entropy,
) -> Result<SignatureSet, NoNewKey> {
    let written = write_entry(text).map_err(|_| NoNewKey::TooLong)?;
    let signed = me.signing_key()?.sign(&SPACE_CHAIN_DOMAIN, &written, ent);
    Ok(signed.map_err(NoKeys::from)?)
}

fn is_same_passkey(one: &PasskeyProof, other: &PasskeyProof) -> bool {
    one.passkey == other.passkey
}

/// All of `mine`, and of `others` those that are not among them.
fn joined<T: Clone, const LEAST: u32, const MOST: u32>(
    mine: &List<T, LEAST, MOST>,
    others: &[T],
    is_same: impl Fn(&T, &T) -> bool,
) -> Result<List<T, LEAST, MOST>, NoNewKey> {
    let mut all = mine.as_slice().to_vec();
    for other in others {
        if !all.iter().any(|there| is_same(there, other)) {
            all.push(other.clone());
        }
    }
    List::new(all).ok_or(NoNewKey::TooLong)
}

#[cfg(test)]
#[path = "new_manager_test.rs"]
mod tests;
