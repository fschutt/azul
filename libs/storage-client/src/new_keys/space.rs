//! The next key of a space, and the newest one for people who do not have it yet.

use std::collections::BTreeSet;

use azlin_keys::strong::{
    space::{
        make_missing, next_space_key, DedupChoice, NamedSpaceKey, OlderKey, SpaceKey, SpaceNow,
        WrapName,
    },
    Signer,
};
use azlin_known::Read;
use azlin_seams::{Entropy, KeyId, SpaceId};
use azlin_space_log::UpTo;
use azlin_spaces::{
    write_entry, Due, DueReason, EntryText, GrantRole, Grantee, RekeyReason, SpaceOp, SpaceState,
    TableName, SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::SealsTo;
use azlin_wire::{
    body::Body,
    limits::ENVELOPES_MOST,
    values::{Envelope, List, Setting, Signatures, SpaceEntryBytes},
    verbs::{
        KeyOf, MissingWrap, NewWraps, SpaceChange, SpaceEntry, SpaceKeyRotate, SpaceRow, WrapKind,
        WrappedKey,
    },
};
use azul_crypto::{kem::KemPublic, policy::Policy};

use super::{
    lists::{was_just_now, JustRead},
    NoNewKey,
};
use crate::{
    enroll::{NoKeys, OwnDevice},
    signed_in::{MemberList, NoSpaceKey, SpaceKeys},
    SpaceEnds,
};

/// Why somebody makes the next key of a space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The lists say so: the first of [`JustRead::space_key_due`].
    Due(DueReason),
    /// A person asked for it, for example because he thinks that somebody has copied the key. Then the pieces of the files
    /// get new names as well, and each file is uploaded again when it changes the next time.
    Wanted,
}

impl Why {
    const fn word(self) -> RekeyReason {
        match self {
            Why::Due(DueReason::Grant { reason, .. }) => reason,
            Why::Due(
                DueReason::Member { .. } | DueReason::Device { .. } | DueReason::Ways { .. },
            ) => RekeyReason::Removal,
            Why::Wanted => RekeyReason::Manual,
        }
    }

    /// Whether the key for the pieces of files stays.
    const fn pieces(self) -> DedupChoice {
        match self {
            Why::Due(_) => DedupChoice::Carry,
            Why::Wanted => DedupChoice::Fresh,
        }
    }
}

/// How far this device has read the files of the space. The entry of the new key names it: what somebody who is out
/// writes behind these places with the old key counts for nobody.
#[derive(Clone, Copy, Debug)]
pub struct Files<'a> {
    /// The last entry of the log of the space that this device has read and checked. When somebody wrote after it, the
    /// servers do not take the key. The device then reads on and makes the key again, so that no honest work is lost.
    pub after: UpTo,
    /// How far each log inside the space goes ([`Client::log_ends`](crate::Client::log_ends)), asked for a moment ago.
    pub ends: &'a SpaceEnds,
}

/// The next key of a space, ready to be sent.
///
/// *How it is used.*
///
/// 1. Send [`NextSpaceKey::change`] with [`NextSpaceKey::ask`], through [`Client::change_space`](crate::Client::change_space).
/// 2. Whatever came back, read the member list again and ask [`NextSpaceKey::outcome`]. A lost answer needs nothing more.
/// 3. [`Outcome::Counts`]: from now on this device writes with this key, and [`NextSpaceKey::later`] goes out with
///    [`Client::add_keys`](crate::Client::add_keys). [`Outcome::NotThere`]: read the files too and make a new one.
///
/// Until the list names it, the key is good for nothing, and nobody writes with it.
#[derive(Debug)]
pub struct NextSpaceKey {
    space: SpaceId,
    key: SpaceKey,
    change: SpaceChange,
    later: Vec<NewWraps>,
}

/// What the member list says about a key that was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The list names it. It can have a newer one too by now.
    Counts,
    /// The list names another key with this number: somebody was faster. The key of this device is thrown away.
    AnotherOne,
    /// The list names no key with this number yet.
    NotThere,
}

impl NextSpaceKey {
    /// Makes the key, signs its entry, and seals it to everybody who is in the space then.
    ///
    /// The entry is judged here by the rules that the servers go by, and who gets the key says the list as it stands after
    /// the entry. So the servers and this device never disagree about that.
    ///
    /// # Errors
    ///
    /// See [`NoNewKey`]. Then nothing may be sent.
    pub fn make(
        lists: &JustRead<'_>,
        keys: &SpaceKeys,
        why: Why,
        files: &Files<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<NextSpaceKey, NoNewKey> {
        let list = lists.who.list();
        no_guest(list.state())?;
        let newest = lists.newest(keys)?;
        let ends = ends_of(lists, files.ends)?;
        let table = match &ends {
            Setting::Is(ends) => Some(TableName::of(&ends.write().map_err(|_| NoNewKey::TooLong)?)),
            Setting::Unset => None,
        };
        let key = next_space_key(newest, why.pieces(), ent)?;
        let place = list.place().ok_or(NoSpaceKey::NoneNamed)?;
        let text = EntryText {
            space: list.space(),
            seq: list.next().ok_or(NoNewKey::Full)?,
            prev: place.hash,
            epoch: place.restores,
            signer: lists.me.id(),
            team: lists.team.place().ok_or(NoNewKey::NotIn)?,
            op: SpaceOp::Rekey {
                epoch: key.epoch,
                key_id: key.key_id(),
                reason: why.word(),
                after: files.after,
                ends: table,
                guests: None,
            },
        };
        let entry = signed(&text, lists.me, ent)?;
        let after = with(lists, &text, &entry)?;
        let named = after.state().epoch_record(key.epoch);
        let named = named.filter(|named| named.key_id == key.key_id());
        let older = if named.ok_or(NoSpaceKey::NoneNamed)?.chained {
            OlderKey::Linked(newest)
        } else {
            OlderKey::Unlinked
        };
        let readers = readers(lists, after.state())?;
        let readers = readers.into_iter().map(|(_, key)| key).collect();
        let mut wraps = sealed(lists, &key, older, readers, ent)?;
        // The link comes first, so it is always in the part that goes along.
        let first = wraps.len().min(ENVELOPES_MOST as usize);
        let rest = wraps.split_off(first);
        Ok(NextSpaceKey {
            space: list.space(),
            change: SpaceChange {
                entry,
                keys: List::new(wraps).ok_or(NoNewKey::TooLong)?,
                ends,
                guests: Setting::Unset,
            },
            later: in_parts(rest)?,
            key,
        })
    }

    /// The question that goes with [`NextSpaceKey::change`].
    #[must_use]
    pub const fn ask(&self) -> SpaceKeyRotate {
        SpaceKeyRotate { space: self.space }
    }

    #[must_use]
    pub const fn change(&self) -> &SpaceChange {
        &self.change
    }

    /// A change has room for 1,000 envelopes. In a larger space these are the others. Whoever waits for one is named by
    /// the servers too, so another device makes it when this one is switched off now.
    #[must_use]
    pub fn later(&self) -> &[NewWraps] {
        &self.later
    }

    /// The key. This device keeps it beside the one before, until [`NextSpaceKey::outcome`] has an answer.
    #[must_use]
    pub const fn key(&self) -> &SpaceKey {
        &self.key
    }

    /// Whether this key counts, by a list that was read after it was sent.
    #[must_use]
    pub fn outcome(&self, list: &MemberList) -> Outcome {
        match list.state().commitment(self.key.epoch) {
            Some(named) if named.key_id == self.key.key_id() => Outcome::Counts,
            Some(_) => Outcome::AnotherOne,
            None => Outcome::NotThere,
        }
    }
}

impl JustRead<'_> {
    /// Why the space needs a new key now, the first reason first. Empty: it needs none.
    ///
    /// # Errors
    ///
    /// [`NoNewKey::ListsShort`]: the lists do not say. That is no "no".
    pub fn space_key_due(&self) -> Result<Vec<Due>, NoNewKey> {
        match self.who.ask(|lists| lists.key_is_due()) {
            Read::Known(due) => Ok(due),
            Read::NotThere | Read::NotKnown(_) => Err(NoNewKey::ListsShort),
        }
    }

    /// Seals the newest key of the space to people who do not have it. `missing` is what
    /// [`Client::missing_keys`](crate::Client::missing_keys) gave: that is the word of a server. The key goes only to
    /// somebody who can read in the space by the lists. The answer is empty when that is nobody.
    ///
    /// Example: Carol came back from her holidays and has a new key since her old phone is out. "Plans" got key 8 while
    /// her new key was due, so she has none. Any device of the space seals it to her.
    ///
    /// # Errors
    ///
    /// See [`NoNewKey`]. A device that does not have the newest key itself seals no older one instead.
    pub fn space_keys_for_others(
        &self,
        keys: &SpaceKeys,
        missing: &[MissingWrap],
        ent: &mut dyn Entropy,
    ) -> Result<Vec<NewWraps>, NoNewKey> {
        let key = self.newest(keys)?;
        let misses = |recipient: &KeyId| {
            missing.contains(&MissingWrap {
                kind: WrapKind::SpaceKey,
                recipient: *recipient,
            })
        };
        let readers = readers(self, self.who.list().state())?;
        let readers = readers.into_iter().filter(|(id, _)| misses(id));
        let readers: Vec<KemPublic> = readers.map(|(_, key)| key).collect();
        in_parts(sealed(self, key, OlderKey::Stored, readers, ent)?)
    }
}

/// Everybody who can read in the space and to whom something may be sealed now. Whoever needs a new key of his own first
/// is left out, and gets the key of the space afterwards.
fn readers(lists: &JustRead<'_>, list: &SpaceState) -> Result<Vec<(KeyId, KemPublic)>, NoNewKey> {
    let keys = lists.who.team().keys_now(lists.who.now());
    let keys = keys.map_err(|_| NoNewKey::ListsShort)?;
    let grants = list.active_grants().filter(|grant| match grant.role {
        GrantRole::Manager | GrantRole::Editor | GrantRole::Viewer => true,
        // He sends files to a request and reads none.
        GrantRole::Uploader { request: _ } => false,
    });
    let readers = grants.filter_map(|grant| {
        let whom = match grant.grantee {
            Grantee::Member(member) => SealsTo::Member(member),
            Grantee::Group(group) => SealsTo::Group(group),
            // Whoever has a link has the key in the link.
            Grantee::External { .. } | Grantee::Capability(_) => return None,
        };
        let key = keys.public_key(whom)?;
        Some((KeyId::of_sealing(key.suite, &key.bytes), key))
    });
    Ok(readers.collect())
}

/// The key of somebody of another account stands in the log of that account, and it is not read here yet. Without this he
/// would lose the space with the next key, and nobody would hear why.
fn no_guest(list: &SpaceState) -> Result<(), NoNewKey> {
    for grant in list.active_grants() {
        match grant.grantee {
            guest @ Grantee::External { .. } => return Err(NoNewKey::GuestNotRead { guest }),
            Grantee::Member(_) | Grantee::Group(_) | Grantee::Capability(_) => {}
        }
    }
    Ok(())
}

/// The table with the ends of the logs, as it goes along with the key.
fn ends_of(
    lists: &JustRead<'_>,
    ends: &SpaceEnds,
) -> Result<Setting<azlin_chain::Signed<azlin_chain::SignedEnds>>, NoNewKey> {
    match ends {
        SpaceEnds::NoLog => Ok(Setting::Unset),
        SpaceEnds::Signed(ends) => {
            let told = ends.told();
            let is_ours = told.space == lists.who.list().space();
            if is_ours && was_just_now(told.at, lists.now) {
                Ok(Setting::Is(ends.clone()))
            } else {
                Err(NoNewKey::EndsOld)
            }
        }
    }
}

pub(crate) fn signed(
    text: &EntryText,
    me: &OwnDevice,
    ent: &mut dyn Entropy,
) -> Result<SpaceEntry, NoNewKey> {
    let written = write_entry(text).map_err(|_| NoNewKey::TooLong)?;
    let signatures = me
        .signing_key()?
        .sign(&SPACE_CHAIN_DOMAIN, &written, ent)
        .map_err(NoKeys::from)?;
    let bytes = text.preimage().map_err(|_| NoNewKey::TooLong)?;
    Ok(SpaceEntry {
        entry: SpaceEntryBytes::new(bytes).ok_or(NoNewKey::TooLong)?,
        signatures: Signatures::new(signatures.as_bytes().to_vec()).ok_or(NoNewKey::TooLong)?,
        cosigners: List::new(Vec::new()).ok_or(NoNewKey::TooLong)?,
        passkeys: List::new(Vec::new()).ok_or(NoNewKey::TooLong)?,
    })
}

/// The list as it stands when the servers take this entry now.
pub(crate) fn with(
    lists: &JustRead<'_>,
    text: &EntryText,
    entry: &SpaceEntry,
) -> Result<MemberList, NoNewKey> {
    let mut after = lists.who.list().clone();
    let row = SpaceRow {
        seq: text.seq,
        time: lists.who.now(),
        entry: entry.clone(),
    };
    let taken = after.take(&[row], lists.team, lists.who.now());
    taken.map_err(NoNewKey::Refused)?;
    Ok(after)
}

/// The envelopes with this key, as messages carry them.
pub(crate) fn sealed(
    lists: &JustRead<'_>,
    key: &SpaceKey,
    older: OlderKey<'_>,
    receivers: Vec<KemPublic>,
    ent: &mut dyn Entropy,
) -> Result<Vec<WrappedKey>, NoNewKey> {
    let device = lists.me.id();
    let keys = lists.me.strong()?;
    let signer = Signer {
        device: &device,
        keys: &keys,
    };
    let now = SpaceNow {
        newest: NamedSpaceKey::of(key),
        receivers,
    };
    let policy = Policy::strongest().at(lists.now.as_secs());
    let stored = BTreeSet::new();
    let made = make_missing(&policy, &now, key, older, &stored, &signer, ent)?;
    let space = *key.space();
    let wraps = made.into_iter().map(|wrap| {
        Some(WrappedKey {
            kind: match wrap.name {
                WrapName::Key { .. } => WrapKind::SpaceKey,
                WrapName::Older { .. } => WrapKind::Older,
            },
            epoch: wrap.name.epoch(),
            recipient: wrap.name.to(),
            of: KeyOf::Space { space },
            envelope: Envelope::new(wrap.envelope.to_bytes())?,
        })
    });
    wraps.collect::<Option<_>>().ok_or(NoNewKey::TooLong)
}

/// The envelopes in messages of at most 1,000.
pub(super) fn in_parts(wraps: Vec<WrappedKey>) -> Result<Vec<NewWraps>, NoNewKey> {
    let parts = wraps.chunks(ENVELOPES_MOST as usize).map(|part| {
        Some(NewWraps {
            keys: List::new(part.to_vec())?,
            damaged: List::new(Vec::new())?,
        })
    });
    parts.collect::<Option<_>>().ok_or(NoNewKey::TooLong)
}
