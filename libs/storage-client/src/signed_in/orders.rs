//! The orders about a space that go out without a key: an order that waits is stopped, newcomers read what is older or do
//! not, old versions stay for so long, a file request ends, and a key gets the end of a log that it left out. And a space
//! that has lost its last manager gets a new one.
//!
//! Each of them is one signed entry in the member list of the space. The function reads the entry here first, by the rules
//! that every server and every other device goes by. So a person hears at once that she may not give the order, and what
//! comes back is an entry that the servers take, unless somebody else was faster.
//!
//! | function | who may give the order | when it counts |
//! |---|---|---|
//! | [`stop`] | a manager, whoever signed the order that waits, an owner or administrator of the account | at once |
//! | [`set_history`], [`end_request`], [`add_log_end`] | a manager | at once |
//! | [`keep`] | a manager | at once. When something could be lost for good it needs a passkey, and then it waits two days |
//! | [`names_manager`] | an owner or administrator of the account, and only when nobody manages the space | a day later, or at once with a passkey |
//!
//! *Example.* A program on Anna's laptop makes Mallory a manager of "Plans". No passkey signed that, so it waits for a day.
//! Anna's phone shows it, she presses "Stop", and [`stop`] signs the entry that ends the wait. Mallory never was a manager.
//!
//! What is made here is sent like every other entry:
//!
//! 1. [`SpaceOrder::change`] goes out with [`SpaceOrder::ask`], through [`Client::change_space`](crate::Client::change_space).
//! 2. Whatever came back, the member list is read again. [`SpaceOrder::place`] fits it when the entry is in it. When
//!    another entry stands there, somebody was faster, and the order is made once more behind his.
//!
//! Who gets into a space and who goes out of it are orders as well. They come with keys, and they have a place of their own
//! ([`RightChange`](super::RightChange)).

use azlin_regbase::{PasskeyId, PasskeyProof, Place, RecordPlace, RequestId};
use azlin_seams::{Entropy, Epoch, Hash48, MemberId, SpaceId, Stamp};
use azlin_spaces::{
    entry_hash, takes, Authority, EntryText, GrantRole, GrantTo, HistoryMode, Keep, LogName, Payer,
    SpaceOp, SpaceRefusal, Takes,
};
use azlin_wire::{
    values::{List, Setting},
    verbs::{
        GrantRevoke, GrantSet, RequestRevoke, RetentionSet, SpaceChange, SpaceEntry,
        SpaceHistorySet, SpaceKeyRotate,
    },
};

use super::{
    bad::{BadList, WhyNot},
    view::View,
};
use crate::new_keys::{signed, with, JustRead, NoNewKey};

/// Why there is no order. In every case no message has left this device.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoOrder {
    /// The rules of the space do not take it, and the servers would say the same. Example: Bob writes in "Plans" and does
    /// not manage it, so he ends no file request there.
    #[error("the space does not allow this: {0}")]
    Refused(SpaceRefusal),
    /// This person manages the space. Then he lets others in with the key of the space
    /// ([`RightChange::gives`](super::RightChange::gives)).
    #[error("this person manages the space, and gives its key along")]
    ManagesItself,
    /// This passkey is none of the person's list, or it signed something else.
    #[error("this passkey is not one of the person, or it signed something else")]
    AnotherPasskey,
    /// Somebody else has written into the list since the order was made. It is made again, and then the person is asked for
    /// her passkey again: a passkey says yes to one entry at one place.
    #[error("the list of the space has a newer entry by now")]
    ListMoved,
    /// The lists were read too long ago or not far enough, or this device cannot sign.
    #[error(transparent)]
    Lists(NoNewKey),
}

impl From<NoNewKey> for NoOrder {
    fn from(why: NoNewKey) -> NoOrder {
        match why {
            NoNewKey::Refused(BadList::Entry {
                why: WhyNot::Space(why),
                ..
            }) => NoOrder::Refused(why),
            why => NoOrder::Lists(why),
        }
    }
}

/// From when on an order counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Counts {
    /// As soon as the servers have it.
    AtOnce,
    /// It waits until this time, when the servers take it now. Until then it can be stopped ([`stop`]).
    From(Stamp),
}

/// An order that the rules of the space take, ready to be sent.
#[derive(Clone, Debug)]
pub struct SpaceOrder<Q> {
    ask: Q,
    change: SpaceChange,
    place: Place,
    counts: Counts,
    /// What let this person give the order.
    authority: Authority,
}

impl<Q: Clone> SpaceOrder<Q> {
    /// The question that goes with [`SpaceOrder::change`].
    #[must_use]
    pub fn ask(&self) -> Q {
        self.ask.clone()
    }
}

impl<Q> SpaceOrder<Q> {
    #[must_use]
    pub const fn change(&self) -> &SpaceChange {
        &self.change
    }

    /// Where the entry stands in the member list when the servers have taken it. `place().fits(&list)` says whether it does.
    #[must_use]
    pub const fn place(&self) -> &Place {
        &self.place
    }

    #[must_use]
    pub const fn counts(&self) -> Counts {
        self.counts
    }
}

/// Ends an order of this space that waits, so that it never counts. `waiting` is its place: `Waiting::place` of
/// [`SpaceState::waiting`](azlin_spaces::SpaceState::waiting).
///
/// # Errors
///
/// See [`NoOrder`]. [`SpaceRefusal::DoesNotWait`]: it counts by now, or somebody else has stopped it.
/// [`SpaceRefusal::MayNotStop`]: this person has no say in it.
pub fn stop(
    lists: &JustRead<'_>,
    waiting: &Place,
    ent: &mut dyn Entropy,
) -> Result<SpaceOrder<GrantRevoke>, NoOrder> {
    let space = space_of(lists);
    let order = SpaceOp::Stop { entry: *waiting };
    Draft::sign(lists, GrantRevoke { space }, order, ent)?.judged(lists)
}

/// Says whether somebody who comes into the space later reads what is older.
///
/// # Errors
///
/// See [`NoOrder`].
pub fn set_history(
    lists: &JustRead<'_>,
    mode: HistoryMode,
    ent: &mut dyn Entropy,
) -> Result<SpaceOrder<SpaceHistorySet>, NoOrder> {
    let space = space_of(lists);
    let order = SpaceOp::History { mode };
    Draft::sign(lists, SpaceHistorySet { space }, order, ent)?.judged(lists)
}

/// Ends a file request. What came in stays.
///
/// # Errors
///
/// See [`NoOrder`]. [`SpaceRefusal::RequestHasEnded`]: it has ended already.
pub fn end_request(
    lists: &JustRead<'_>,
    request: RequestId,
    ent: &mut dyn Entropy,
) -> Result<SpaceOrder<RequestRevoke>, NoOrder> {
    let space = space_of(lists);
    let order = SpaceOp::RequestEnd { request };
    Draft::sign(lists, RequestRevoke { space }, order, ent)?.judged(lists)
}

/// Names the last record of a log that counts under the key before `epoch`, when the table of the key `epoch` does not have
/// this log.
///
/// *Example.* Key 8 was made while Bob's tablet was offline. The tablet comes back with 20 records of its own log, written
/// with key 7 while Bob was still in the space. A manager says that they count.
///
/// # Errors
///
/// See [`NoOrder`]. [`SpaceRefusal::AnotherEnd`]: the list names another end of this log already.
pub fn add_log_end(
    lists: &JustRead<'_>,
    epoch: Epoch,
    log: LogName,
    end: RecordPlace,
    ent: &mut dyn Entropy,
) -> Result<SpaceOrder<SpaceKeyRotate>, NoOrder> {
    let space = space_of(lists);
    let order = SpaceOp::LogEndAdd { epoch, log, end };
    Draft::sign(lists, SpaceKeyRotate { space }, order, ent)?.judged(lists)
}

/// A new manager for a space that has none, by [`names_manager`]. Both forms are one and the same entry, so only one of
/// them is sent.
#[derive(Clone, Debug)]
pub struct NewManager {
    /// It counts a day after the servers have it. Until then every owner and administrator of the account can stop it.
    pub tomorrow: SpaceOrder<GrantSet>,
    /// With a passkey of the person who gives the order it counts at once.
    pub at_once: PasskeyAsked<GrantSet>,
}

/// Names a manager for a space in which nobody is left who manages it. An owner or administrator of the account does that,
/// also when he never was in the space.
///
/// *Example.* Dave alone managed "Plans", and he has left the company. Bob still writes in it, and he can let nobody in.
/// Anna owns the account and was never in "Plans". She names Bob.
///
/// Anna has no key of the space, so none goes along. When the new manager has none either, the next device of anybody who
/// reads in the space seals it to him ([`keep_space`](crate::new_keys::keep_space)). When nobody else reads in it, he gets
/// none. So a program offers those first who are in the space.
///
/// # Errors
///
/// See [`NoOrder`]. [`SpaceRefusal::NotAManager`]: somebody manages the space, or this person is no owner or administrator.
/// [`SpaceRefusal::QuorumShort`]: the account wants two of them for this.
pub fn names_manager(
    lists: &JustRead<'_>,
    member: MemberId,
    ent: &mut dyn Entropy,
) -> Result<NewManager, NoOrder> {
    let space = space_of(lists);
    let order = SpaceOp::Grant {
        to: GrantTo::Member(member),
        role: GrantRole::Manager,
        cap_bytes: None,
        payer: Payer::Owner,
    };
    let draft = Draft::sign(lists, GrantSet { space }, order, ent)?;
    let tomorrow = draft.clone().judged(lists)?;
    match tomorrow.authority {
        Authority::AdminOverride => {}
        Authority::Creator
        | Authority::Manager
        | Authority::SelfLeave
        | Authority::AdminRevoke
        | Authority::OwnOrder => return Err(NoOrder::ManagesItself),
    }
    Ok(NewManager {
        tomorrow,
        at_once: PasskeyAsked::of(lists, draft, lists.who.now())?,
    })
}

/// An order of [`keep`].
#[derive(Clone, Debug)]
pub enum KeepOrder {
    /// It takes nothing away that would still be there, so it can be sent.
    Ready(SpaceOrder<RetentionSet>),
    /// Something can be lost for good by it. The person has to say yes with a passkey first.
    NeedsAPasskey(PasskeyAsked<RetentionSet>),
}

/// Says how long old versions stay in the space, or how new objects are locked.
///
/// *Example.* "Plans" keeps old versions for a year. A program that wants to empty it says "14 days" instead. That needs
/// Anna's passkey, and every manager has two days to stop it. To keep them for two years needs neither.
///
/// The first number of days of a space always needs a passkey. Nobody can say of it that it is longer than before.
///
/// # Errors
///
/// See [`NoOrder`]. Whoever may not give the order hears it here, before anybody asks for a passkey.
pub fn keep(lists: &JustRead<'_>, keep: Keep, ent: &mut dyn Entropy) -> Result<KeepOrder, NoOrder> {
    let space = space_of(lists);
    let order = SpaceOp::Keep(keep);
    let needed = needs(lists, &order)?;
    let draft = Draft::sign(lists, RetentionSet { space }, order, ent)?;
    let until = match needed {
        Takes::AtOnce | Takes::PasskeyOrWait { .. } => {
            return draft.judged(lists).map(KeepOrder::Ready);
        }
        Takes::PasskeyAndWait { until } => until,
    };
    match draft.clone().judged(lists) {
        // Everything else about it is right.
        Err(NoOrder::Refused(SpaceRefusal::NeedsAPasskey { .. })) => {
            PasskeyAsked::of(lists, draft, until).map(KeepOrder::NeedsAPasskey)
        }
        judged => judged.map(KeepOrder::Ready),
    }
}

/// An order that is signed by this device and that waits for a passkey of the person.
#[derive(Clone, Debug)]
pub struct PasskeyAsked<Q> {
    draft: Draft<Q>,
    hash: Hash48,
    until: Stamp,
    passkeys: Vec<PasskeyId>,
}

impl<Q> PasskeyAsked<Q> {
    fn of(lists: &JustRead<'_>, draft: Draft<Q>, until: Stamp) -> Result<PasskeyAsked<Q>, NoOrder> {
        let team = lists.who.team();
        let device = team.device(&lists.me.id()).ok_or(NoNewKey::NotIn)?;
        let member = team.member(&device.member).ok_or(NoNewKey::NotIn)?;
        let bytes = draft.text.preimage().map_err(|_| NoNewKey::TooLong)?;
        Ok(PasskeyAsked {
            hash: entry_hash(&bytes),
            passkeys: member.passkeys.keys().cloned().collect(),
            draft,
            until,
        })
    }

    /// What the passkey signs: the hash of this one entry.
    #[must_use]
    pub const fn hash(&self) -> &Hash48 {
        &self.hash
    }

    /// The passkeys of the person. One of them has to sign. Without any she sets one up first, and that is an order in the
    /// log of the team.
    #[must_use]
    pub fn passkeys(&self) -> &[PasskeyId] {
        &self.passkeys
    }

    /// From when on the order counts, when she says yes now.
    #[must_use]
    pub const fn until(&self) -> Stamp {
        self.until
    }

    /// The person has said yes. `lists` can be read again since then: she may have looked for her key for five minutes.
    ///
    /// # Errors
    ///
    /// [`NoOrder::AnotherPasskey`], [`NoOrder::ListMoved`], and otherwise as for [`keep`].
    pub fn answered(
        self,
        lists: &JustRead<'_>,
        passkey: PasskeyProof,
    ) -> Result<SpaceOrder<Q>, NoOrder> {
        let mut draft = self.draft;
        let last = lists.who.list().place();
        if last.is_none_or(|last| last.hash != draft.text.prev) {
            return Err(NoOrder::ListMoved);
        }
        draft.entry.passkeys = List::new(vec![passkey]).ok_or(NoNewKey::TooLong)?;
        match draft.judged(lists) {
            Err(NoOrder::Refused(SpaceRefusal::NeedsAPasskey { .. })) => {
                Err(NoOrder::AnotherPasskey)
            }
            judged => judged,
        }
    }
}

/// An order that this device has signed. Nobody has judged it yet.
#[derive(Clone, Debug)]
struct Draft<Q> {
    ask: Q,
    text: EntryText,
    entry: SpaceEntry,
}

impl<Q> Draft<Q> {
    fn sign(
        lists: &JustRead<'_>,
        ask: Q,
        op: SpaceOp,
        ent: &mut dyn Entropy,
    ) -> Result<Draft<Q>, NoOrder> {
        let text = next_entry(lists, op)?;
        let entry = signed(&text, lists.me, ent)?;
        Ok(Draft { ask, text, entry })
    }

    fn judged(self, lists: &JustRead<'_>) -> Result<SpaceOrder<Q>, NoOrder> {
        let after = with(lists, &self.text, &self.entry)?;
        let place = after.place().ok_or(NoNewKey::ListsShort)?;
        let mut waiting = after.state().waiting();
        let own = waiting.find(|waiting| waiting.place.seq == place.seq);
        let entry = after.state().chain().get(place.seq);
        let authority = entry.ok_or(NoNewKey::ListsShort)?.authority();
        Ok(SpaceOrder {
            ask: self.ask,
            change: SpaceChange {
                entry: self.entry,
                keys: List::new(Vec::new()).ok_or(NoNewKey::TooLong)?,
                ends: Setting::Unset,
                guests: Setting::Unset,
            },
            place,
            counts: own.map_or(Counts::AtOnce, |own| Counts::From(own.counts_from)),
            authority,
        })
    }
}

fn space_of(lists: &JustRead<'_>) -> SpaceId {
    lists.who.list().space()
}

/// The next entry of the member list with this order, by this device.
pub(super) fn next_entry(lists: &JustRead<'_>, op: SpaceOp) -> Result<EntryText, NoNewKey> {
    let list = lists.who.list();
    let place = list.place().ok_or(NoNewKey::ListsShort)?;
    Ok(EntryText {
        space: list.space(),
        seq: list.next().ok_or(NoNewKey::Full)?,
        prev: place.hash,
        epoch: place.restores,
        signer: lists.me.id(),
        team: lists.team.place().ok_or(NoNewKey::NotIn)?,
        op,
    })
}

/// What the order needs before it counts.
pub(super) fn needs(lists: &JustRead<'_>, op: &SpaceOp) -> Result<Takes, NoOrder> {
    let who = &lists.who;
    let view = View::new(lists.team, who.team(), &lists.me.id(), who.now());
    let view = view.ok_or(NoNewKey::ListsShort)?;
    takes(who.list().state(), &view, op, who.now()).map_err(NoOrder::Refused)
}
