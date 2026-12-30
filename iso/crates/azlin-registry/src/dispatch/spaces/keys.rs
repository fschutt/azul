//! The wrapped keys of a space: which ones have to come with a change, and which ones somebody gets when he asks.
//!
//! The group keeps every key sealed and can open none. It sees to whom a key is wrapped, for which space and with which
//! number, and which device signed it. That is enough to refuse a change that would shut somebody out without a word.
//! Example: a manager makes a new key and forgets Bob. Bob could not read anything new, and nobody would know why. So
//! the change needs a key for everybody who stays, and says for whom one is missing.

use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::envelope::Ctx;
use azlin_known::Read;
use azlin_seams::{ChainSeq, DeviceId, Epoch, KeyId, Stamp};
use azlin_spaces::{
    access, chain_visible_to, ChainWrapNeed, EpochChainView, Grantee, Principal, Source,
    SpaceState, WrapNeed,
};
use azlin_teamlog::roles::is_admin_class;
use azlin_teamlog::TeamState;
use azlin_wire::verbs::{Rest, WrapKind, WrappedKey};

use super::account::{is_there, Account};
use super::{Asker, Facts, Missing, Order, Refused};

/// The most entries of a member list in one answer.
pub const LIST_PART: u64 = 256;

/// To which public key a key for somebody is wrapped now.
pub trait Recipients {
    /// [`Read::NotThere`]: he has none yet.
    fn key_of(&self, to: &Grantee) -> Read<KeyId>;
}

/// What stands on the outside of a sealed key, after its signature was found right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outside {
    pub signer: DeviceId,
    /// What is inside, by the signature: the space and the number of the key.
    pub about: Ctx,
    pub recipient: KeyId,
}

/// Why a sealed key is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BadEnvelope {
    #[error("its form is wrong")]
    Form,
    #[error("its signature does not hold")]
    Signature,
}

/// Reads the outside of a sealed key and checks its signature. It needs no secret.
pub trait Envelopes {
    /// `at` is the time at which the signing device has to count.
    ///
    /// # Errors
    ///
    /// See [`BadEnvelope`].
    fn outside(&self, envelope: &[u8], at: Stamp) -> Result<Outside, BadEnvelope>;
}

/// What is wrong with the keys of a change.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeyRefused {
    #[error("no key {epoch} came for {to:?}")]
    NoneFor { to: Grantee, epoch: Epoch },
    #[error("key {of} did not come, wrapped to the next one")]
    NoLink { of: Epoch },
    /// It came twice, or this change has no place for it.
    #[error("a key {epoch} came that this change does not need")]
    NotNeeded { epoch: Epoch },
    #[error("{0:?} has no public key yet")]
    NoPublicKey(Grantee),
    #[error("a wrapped key is wrong: {0}")]
    Envelope(#[from] BadEnvelope),
    /// The words on the outside and those beside it differ.
    #[error("key {epoch} says something else on its outside")]
    OtherOutside { epoch: Epoch },
}

/// For whom a stored key is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeyFor {
    Somebody(Grantee),
    /// For whoever has the key with the next number, and may read what is older.
    NextKey,
}

/// One stored key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRow {
    pub to: KeyFor,
    pub key: WrappedKey,
}

/// Where a key stands among the keys of a space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct KeyPlace {
    pub epoch: Epoch,
    pub kind: WrapKind,
    pub recipient: KeyId,
}

impl KeyRow {
    #[must_use]
    pub fn place(&self) -> KeyPlace {
        KeyPlace {
            epoch: self.key.epoch,
            kind: self.key.kind,
            recipient: self.key.recipient,
        }
    }
}

/// The keys that a change needs by the rules of the member list.
pub(super) struct Needs<'a> {
    pub wraps: &'a [WrapNeed],
    pub links: &'a [ChainWrapNeed],
}

/// Checks that exactly the needed keys came, each signed by the device that signed the change.
///
/// # Errors
///
/// One is missing, one is too many, or one is not what it says.
pub(super) fn check(
    order: &Order<'_>,
    needs: &Needs<'_>,
    account: &Account<'_>,
    facts: &Facts<'_>,
    now: Stamp,
) -> Result<Vec<KeyRow>, Refused> {
    let mut wanted: BTreeMap<(Epoch, KeyId), Vec<Grantee>> = BTreeMap::new();
    for need in needs
        .wraps
        .iter()
        .filter(|need| account.gets_keys(&need.to))
    {
        let recipient = match facts.recipients.key_of(&need.to) {
            Read::Known(recipient) => recipient,
            Read::NotThere => return Err(KeyRefused::NoPublicKey(need.to).into()),
            Read::NotKnown(_) => return Err(Refused::NotKnown(Missing::Recipient)),
        };
        let of_this_key = wanted.entry((need.epoch, recipient)).or_default();
        of_this_key.push(need.to);
    }
    let mut links: BTreeSet<Epoch> = needs.links.iter().map(|link| link.of).collect();
    let mut rows = Vec::new();
    for key in order.keys {
        let epoch = key.epoch;
        let (to, about) = match key.kind {
            WrapKind::SpaceKey => {
                let whose = wanted.remove(&(epoch, key.recipient));
                let whose = whose.ok_or(KeyRefused::NotNeeded { epoch })?;
                let whose: Vec<KeyFor> = whose.into_iter().map(KeyFor::Somebody).collect();
                (whose, Ctx::space_epoch(&order.space, epoch))
            }
            WrapKind::Older => {
                if !links.remove(&epoch) {
                    return Err(KeyRefused::NotNeeded { epoch }.into());
                }
                (vec![KeyFor::NextKey], Ctx::chain(&order.space, epoch))
            }
            // They come with an entry of the team log.
            WrapKind::MemberKey | WrapKind::GroupKey | WrapKind::Escrow | WrapKind::Names => {
                return Err(KeyRefused::NotNeeded { epoch }.into());
            }
        };
        let outside = facts.envelopes.outside(key.envelope.as_bytes(), now);
        let outside = outside.map_err(KeyRefused::Envelope)?;
        let as_said = Outside {
            signer: order.entry.signer,
            about,
            recipient: key.recipient,
        };
        if outside != as_said {
            return Err(KeyRefused::OtherOutside { epoch }.into());
        }
        rows.extend(to.into_iter().map(|to| KeyRow {
            to,
            key: key.clone(),
        }));
    }
    if let Some(((epoch, _), whose)) = wanted.first_key_value() {
        if let Some(to) = whose.first() {
            return Err(KeyRefused::NoneFor {
                to: *to,
                epoch: *epoch,
            }
            .into());
        }
    }
    match links.first() {
        Some(of) => Err(KeyRefused::NoLink { of: *of }.into()),
        None => Ok(rows),
    }
}

/// He may not read this space, or is not in the team any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("he may not read this space")]
pub struct NoRight;

/// Which keys of a space somebody gets: those that are wrapped to him or to a group in which he is now, and the older
/// ones that his rights reach back to.
#[derive(Clone, Debug)]
pub struct MayFetch {
    whose: BTreeSet<Grantee>,
    older: Vec<EpochChainView>,
}

/// # Errors
///
/// See [`NoRight`]. It does not say which of the two it is, so nobody learns which spaces there are.
pub fn may_fetch(
    by: &Asker,
    list: &SpaceState,
    team: &TeamState,
    now: Stamp,
) -> Result<MayFetch, NoRight> {
    if by.account != list.account() || !is_there(by, team, now) {
        return Err(NoRight);
    }
    let groups = team.effective_groups(&by.member, now).into_iter();
    let names = groups
        .map(Grantee::Group)
        .chain([Grantee::Member(by.member)]);
    let rights: Vec<_> = names
        .filter_map(|name| list.grant(&name))
        .filter(|grant| grant.is_active() && grant.reads())
        .collect();
    if rights.is_empty() {
        return Err(NoRight);
    }
    let since = rights.iter().filter_map(|grant| match grant.source {
        Source::Chain(place) => Some(place),
        // The holder of a link has no older keys by the list.
        Source::Share(_) => None,
    });
    Ok(MayFetch {
        older: since.map(|place| chain_visible_to(list, place)).collect(),
        whose: rights.iter().map(|grant| grant.grantee).collect(),
    })
}

impl MayFetch {
    #[must_use]
    pub fn gets(&self, row: &KeyRow) -> bool {
        match row.to {
            KeyFor::Somebody(to) => self.whose.contains(&to),
            // Whoever may read key 6 and not key 5 gets key 6 itself, and not key 5 wrapped to it.
            KeyFor::NextKey => self.older.iter().any(|view| view.contains(row.key.epoch)),
        }
    }
}

/// Where a part of the keys begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Begin {
    /// The oldest key that the device needs.
    Key(Epoch),
    /// After the last one that came, but none older than this key.
    After { last: KeyPlace, oldest: Epoch },
}

impl Begin {
    fn holds(self, place: &KeyPlace) -> bool {
        match self {
            Begin::Key(oldest) => place.epoch >= oldest,
            Begin::After { last, oldest } => place.epoch >= oldest && *place > last,
        }
    }
}

/// A part of the keys that somebody gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub keys: Vec<WrappedKey>,
    /// [`Rest::More`] only when a key that he gets follows, so a part that says so is never empty.
    pub rest: Rest,
}

/// The next part, at most `most` keys. `rows` are the stored keys of the space in the order of their places.
///
/// Rows for others are passed over and not counted. Example: a space has 20,000 readers, and the two keys of Bob are at
/// the end. He gets them with his first question, and no empty parts before.
///
/// # Errors
///
/// A row cannot be read. Then there is no part at all, because a part without this key would say that there is none.
pub fn part<E>(
    rows: impl IntoIterator<Item = Result<KeyRow, E>>,
    may: &MayFetch,
    from: Begin,
    most: usize,
) -> Result<Part, E> {
    let mut keys = Vec::new();
    let mut last = None;
    for row in rows {
        let row = row?;
        let place = row.place();
        // A key that is wrapped to two rights at once has two rows and is one key.
        if !from.holds(&place) || last == Some(place) || !may.gets(&row) {
            continue;
        }
        if keys.len() >= most.max(1) {
            return Ok(Part {
                keys,
                rest: Rest::More,
            });
        }
        last = Some(place);
        keys.push(row.key);
    }
    Ok(Part {
        keys,
        rest: Rest::End,
    })
}

/// Whether somebody may read the member list of a space: whoever may read the space, and the owners and administrators
/// of the account. They may take a right back, so they have to see it. They get no key with it.
///
/// # Errors
///
/// See [`NoRight`].
pub fn may_read_list(
    by: &Asker,
    list: &SpaceState,
    team: &TeamState,
    now: Stamp,
) -> Result<(), NoRight> {
    if by.account != list.account() || !is_there(by, team, now) {
        return Err(NoRight);
    }
    let asks = Principal::Member {
        member: by.member,
        groups: team.effective_groups(&by.member, now),
    };
    let role = team.member(&by.member).map(|member| member.role);
    if access(list, &asks, now).can_read() || role.is_some_and(is_admin_class) {
        Ok(())
    } else {
        Err(NoRight)
    }
}

/// Which entries of a member list go into one answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entries {
    /// The device has read the whole list.
    None,
    Some {
        first: ChainSeq,
        last: ChainSeq,
        rest: Rest,
    },
}

/// The entries from `from` on, at most `most` and at most [`LIST_PART`]. `newest` is the newest entry of the list.
#[must_use]
pub fn entries(newest: ChainSeq, from: ChainSeq, most: u64) -> Entries {
    if from > newest {
        return Entries::None;
    }
    let further = most.clamp(1, LIST_PART).saturating_sub(1);
    let end = ChainSeq::new(from.get().saturating_add(further));
    if end < newest {
        Entries::Some {
            first: from,
            last: end,
            rest: Rest::More,
        }
    } else {
        Entries::Some {
            first: from,
            last: newest,
            rest: Rest::End,
        }
    }
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;
