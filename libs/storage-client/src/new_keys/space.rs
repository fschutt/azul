//! The next key of a space, and the newest one for people who do not have it yet.

use std::collections::BTreeSet;

use azlin_chain::{LogRecordEnd, Signed, SignedEnds};
use azlin_guest_proof::KeyNow;
use azlin_keys::strong::{
    space::{
        make_missing, next_key_without_older, next_space_key, DedupChoice, NamedSpaceKey, OlderKey,
        SpaceKey, SpaceNow, WrapName,
    },
    Signer,
};
use azlin_known::Read;
use azlin_seams::{AccountId, Entropy, Epoch, KeyId, MemberId, SpaceId};
use azlin_space_log::UpTo;
use azlin_spaces::{
    chain_visible_to, write_entry, Due, DueReason, EntryText, Grant, GrantRole, Grantee,
    HistoryMode, RekeyReason, Source, SpaceOp, SpaceState, TableName, SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::SealsTo;
use azlin_wire::{
    body::Body,
    limits::ENVELOPES_MOST,
    values::{Envelope, List, Setting, Signatures, SpaceEntryBytes},
    verbs::{
        GuestPlace, GuestPlaces, KeyOf, MissingWrap, NewWraps, SpaceChange, SpaceEntry,
        SpaceKeyRotate, SpaceRow, WrapKind, WrappedKey,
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
    /// The lists say so: the first of [`due_in_space`](super::due_in_space).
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

/// How far this device has read what is inside the space.
#[derive(Clone, Copy, Debug)]
pub struct ReadSoFar<'a> {
    /// The last entry of the log of the space that this device has read and checked. When somebody wrote after it, the
    /// servers do not take the key. The device then reads on and makes the key again, so that no honest work is lost.
    pub files: UpTo,
    /// The last message of each conversation, and of each other log inside the space, that this device has read and checked.
    /// Logs of which it has read none are left out: a space can have 20,000 of them.
    pub logs: &'a [LogRecordEnd],
}

/// Up to where the old key counts. The entry of the new key names it: what somebody who is out writes behind these places with
/// the old key counts for nobody.
#[derive(Clone, Copy, Debug)]
pub struct Files<'a> {
    pub read: ReadSoFar<'a>,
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
    /// This device needs the newest key for it, with one exception. *Example.* In "Plans" newcomers do not read what is older. Its
    /// only manager has left, and an administrator has named Bob, who never was in the space. The key of today is not for him, and
    /// he is the only one who may make the next. So he makes it without the one before. The places in the entry, up to which the
    /// old key counts, are signatures and hashes, and he reads them without any key. The price: each file goes up once more with
    /// its next change.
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
        let before = one_before(lists, keys)?;
        let ends = ends_of(lists, files)?;
        let table = match &ends {
            Setting::Is(ends) => Some(TableName::of(&ends.write().map_err(|_| NoNewKey::TooLong)?)),
            Setting::Unset => None,
        };
        let guests = places_of_guests(lists)?;
        let guests_table = match &guests {
            Setting::Is(places) => Some(TableName::of(
                &places.write().map_err(|_| NoNewKey::TooLong)?,
            )),
            Setting::Unset => None,
        };
        let key = match &before {
            OneBefore::Here(newest) => next_space_key(newest, why.pieces(), ent)?,
            OneBefore::NotForMe(newest) => next_key_without_older(newest, ent)?,
        };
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
                after: files.read.files,
                ends: table,
                guests: guests_table,
            },
        };
        let entry = signed(&text, lists.me, ent)?;
        let after = with(lists, &text, &entry)?;
        let named = after.state().epoch_record(key.epoch);
        let named = named.filter(|named| named.key_id == key.key_id());
        let is_chained = named.ok_or(NoSpaceKey::NoneNamed)?.chained;
        let older = match before {
            OneBefore::Here(newest) if is_chained => OlderKey::Linked(newest),
            // Whoever comes later would find the older files closed for good.
            OneBefore::NotForMe(NamedSpaceKey { epoch, .. }) if is_chained => {
                return Err(NoSpaceKey::NotGiven { epoch }.into());
            }
            OneBefore::Here(_) | OneBefore::NotForMe(_) => OlderKey::Unlinked,
        };
        let readers = readers(lists, after.state())?;
        if readers.is_empty() {
            // The key would be gone with this device, and without it nobody could make the one after it.
            return Err(NoNewKey::NobodyOpens);
        }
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
                guests,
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
    /// Why the space needs a new key now by the lists of its own account, the first reason first. Empty: it needs none because of
    /// these. A guest can have left his own account: [`due_in_space`](super::due_in_space).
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

    /// Seals older keys to the newest one again, when this device has them and their links are rubbish. The answer is empty
    /// when there is no such key.
    ///
    /// Example: Mallory's laptop managed "Plans" too. It made key 8, and what it sealed to key 8 as "key 7" is rubbish. Anna
    /// has key 7 from before. Carol comes in a month later, with key 9, and opens no file that is older than key 8. Anna's
    /// laptop seals key 7 to key 9, and Carol opens everything.
    ///
    /// The servers take it from whoever manages the space. They leave a link where it is, so a bad link to the newest key is
    /// made good with the next one.
    ///
    /// # Errors
    ///
    /// See [`NoNewKey`].
    pub fn older_keys_again(
        &self,
        keys: &SpaceKeys,
        ent: &mut dyn Entropy,
    ) -> Result<Vec<NewWraps>, NoNewKey> {
        let newest = self.newest(keys)?;
        let list = self.who.list().state();
        let is_linked = |epoch: Epoch| {
            let named = list.epoch_record(epoch);
            named.is_some_and(|named| named.chained)
        };
        // Down to a key that has no link by the list. Whoever came in with that one may not read what is older.
        let mut oldest = newest.epoch;
        while let Some(before) = oldest.prev().filter(|_| is_linked(oldest)) {
            oldest = before;
        }
        let mut wraps = Vec::new();
        for older in keys.unlinked() {
            if older.epoch < oldest || older.epoch >= newest.epoch {
                continue;
            }
            let link = OlderKey::Linked(older);
            wraps.extend(envelopes(
                self,
                newest,
                link,
                keys.links(),
                Vec::new(),
                &mut *ent,
            )?);
        }
        in_parts(wraps)
    }
}

/// The key before the one that is made.
#[derive(Clone, Copy, Debug)]
enum OneBefore<'k> {
    Here(&'k SpaceKey),
    /// The list does not give it to this person, and in this space nobody who comes later needs it. The list names it so.
    NotForMe(NamedSpaceKey),
}

/// The newest key, or why this device goes on without it.
///
/// A key that somebody still has to seal to this person is no reason to go on. *Example.* Anna is in "Plans" since the first day and
/// has new keys since yesterday. If her laptop made key 8 now, the servers would name nobody any more who misses key 7, and the
/// files of last week would be closed for her.
///
/// Somebody else who still waits for key 7 loses it with key 8 as well when no link leads back to it. That is so with every next
/// key in a space where newcomers do not read what is older, whoever makes it.
fn one_before<'k>(lists: &JustRead<'_>, keys: &'k SpaceKeys) -> Result<OneBefore<'k>, NoNewKey> {
    let why = match lists.newest(keys) {
        Ok(newest) => return Ok(OneBefore::Here(newest)),
        Err(why) => why,
    };
    let list = lists.who.list().state();
    let (team, now) = (lists.who.team(), lists.who.now());
    let me = team.device(&lists.me.id()).ok_or(NoNewKey::NotIn)?.member;
    let groups = team.effective_groups(&me, now);
    let gets_it = list.active_grants().any(|grant| {
        let is_mine = match grant.grantee {
            Grantee::Member(member) => member == me,
            Grantee::Group(group) => groups.contains(&group),
            Grantee::External { .. } | Grantee::Capability(_) => false,
        };
        is_mine && reads_the_newest(list, grant)
    });
    let named = list.key_epoch().and_then(|epoch| list.commitment(epoch));
    match (list.history(), named) {
        (Some(HistoryMode::Forward), Some(named)) if !gets_it => {
            Ok(OneBefore::NotForMe(NamedSpaceKey {
                space: list.id(),
                epoch: named.epoch,
                id: named.key_id,
            }))
        }
        (Some(HistoryMode::Forward | HistoryMode::Full) | None, _) => Err(why.into()),
    }
}

/// Everybody who can read in the space and to whom something may be sealed now. Whoever needs a new key of his own first
/// is left out, and gets the key of the space afterwards.
///
/// So is a guest whose key the servers have not shown a moment ago ([`read_guest_keys`](crate::signed_in::read_guest_keys)).
/// *Example.* Bob is out of "Plans", and Carol of another company is in it. The server says no word about Carol. If the laptop
/// waited for one, whoever has that server could keep key 8 back for as long as he likes, and Bob would have the newest key all
/// the time. So key 8 is made without her, and she gets it from the next device that hears which key is hers.
fn readers(lists: &JustRead<'_>, list: &SpaceState) -> Result<Vec<(KeyId, KemPublic)>, NoNewKey> {
    let keys = lists.who.team().keys_now(lists.who.now());
    let keys = keys.map_err(|_| NoNewKey::ListsShort)?;
    let grants = list.active_grants().filter(|grant| match grant.role {
        GrantRole::Manager | GrantRole::Editor | GrantRole::Viewer => true,
        // He sends files to a request and reads none.
        GrantRole::Uploader { request: _ } => false,
    });
    let grants = grants.filter(|grant| reads_the_newest(list, grant));
    let readers = grants.filter_map(|grant| {
        let key = match grant.grantee {
            Grantee::Member(member) => keys.public_key(SealsTo::Member(member))?,
            Grantee::Group(group) => keys.public_key(SealsTo::Group(group))?,
            Grantee::External { account, member } => key_of_guest(lists, &account, &member)?,
            // Whoever has a link has the key in the link.
            Grantee::Capability(_) => return None,
        };
        Some((KeyId::of_sealing(key.suite, &key.bytes), key))
    });
    Ok(readers.collect())
}

/// The key of a guest that a device of his own has signed. `None`: nobody may seal anything to him now.
fn key_of_guest(lists: &JustRead<'_>, account: &AccountId, member: &MemberId) -> Option<KemPublic> {
    match lists.who.key_of_guest(account, member, lists.now) {
        Read::Known(KeyNow::Good { keys, from: _ }) => {
            let keys = keys.columns();
            Some(KemPublic {
                suite: keys.suite(),
                bytes: keys.kem_pub().to_vec(),
            })
        }
        // Somebody else has the key that he has today, or his company has let him go, or nobody has shown him.
        Read::Known(KeyNow::Due) | Read::NotThere | Read::NotKnown(_) => None,
    }
}

/// Whether this person or group may have the newest key by the list. In a space where newcomers do not read what is older,
/// whoever came in today gets the next key and not the one of yesterday.
fn reads_the_newest(list: &SpaceState, grant: &Grant) -> bool {
    match grant.source {
        Source::Chain(since) => list
            .key_epoch()
            .is_some_and(|newest| chain_visible_to(list, since).contains(newest)),
        // It names no entry since which he is in.
        Source::Share(_) => true,
    }
}

/// How far this device knows the log of each guest's account. Whoever reads the entry of the key later sees by it who has left his
/// account since ([`due_in_space`](super::due_in_space)).
///
/// The grant of a guest names a place too, so one is known also when no server has answered.
fn places_of_guests(lists: &JustRead<'_>) -> Result<Setting<GuestPlaces>, NoNewKey> {
    let known = lists.who.places_of_guests();
    let grants = lists.who.list().state().active_grants();
    let mut accounts = grants.filter_map(|grant| match grant.grantee {
        Grantee::External { account, member: _ } => Some(account),
        Grantee::Member(_) | Grantee::Group(_) | Grantee::Capability(_) => None,
    });
    if !accounts.all(|account| known.contains_key(&account)) {
        return Err(NoNewKey::ListsShort);
    }
    if known.is_empty() {
        return Ok(Setting::Unset);
    }
    let places = known.into_iter();
    let places = places.map(|(account, place)| GuestPlace { account, place });
    let places = List::new(places.collect()).ok_or(NoNewKey::TooLong)?;
    Ok(Setting::Is(GuestPlaces { places }))
}

/// The table with the ends of the logs, as it goes along with the key. This device puts its name under it, so each log that it
/// has read itself has to go at least as far in the table, over the same messages.
fn ends_of(
    lists: &JustRead<'_>,
    files: &Files<'_>,
) -> Result<Setting<Signed<SignedEnds>>, NoNewKey> {
    match files.ends {
        SpaceEnds::NoLog if files.read.logs.is_empty() => Ok(Setting::Unset),
        SpaceEnds::NoLog => Err(NoNewKey::EndsDiffer),
        SpaceEnds::Signed(ends) => {
            let told = ends.told();
            let is_ours = told.space == lists.who.list().space();
            if !is_ours || !was_just_now(told.at, lists.now) {
                return Err(NoNewKey::EndsOld);
            }
            let mut read = files.read.logs.iter();
            if read.all(|read| goes_on(told, read)) {
                Ok(Setting::Is(ends.clone()))
            } else {
                Err(NoNewKey::EndsDiffer)
            }
        }
    }
}

/// Whether this log ends in the table where this device has read it to, or later. Of a later end nobody can say here whether the
/// same messages stand before it.
fn goes_on(table: &SignedEnds, read: &LogRecordEnd) -> bool {
    match table.end(&read.log) {
        Some(end) if end.number == read.end.number => end.running == read.end.running,
        Some(end) => end.number > read.end.number,
        None => false,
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
///
/// They stamp it with their time, and never earlier than what they have written or signed before. The lists go by the older
/// one of their two signed heads. Example: the head of the team log is from 12:00:00, and Ben wrote into the member list at
/// 12:00:03. If the own entry stood there with 12:00:00, it would run backwards, and the rules would refuse it.
pub(crate) fn with(
    lists: &JustRead<'_>,
    text: &EntryText,
    entry: &SpaceEntry,
) -> Result<MemberList, NoNewKey> {
    let mut after = lists.who.list().clone();
    let time = after.time_of_the_next(lists.who.now());
    let row = SpaceRow {
        seq: text.seq,
        time,
        entry: entry.clone(),
    };
    let taken = after.take(&[row], lists.team, time);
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
    envelopes(lists, key, older, &BTreeSet::new(), receivers, ent)
}

/// The same without those that are `stored` already.
fn envelopes(
    lists: &JustRead<'_>,
    key: &SpaceKey,
    older: OlderKey<'_>,
    stored: &BTreeSet<WrapName>,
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
    let made = make_missing(&policy, &now, key, older, stored, &signer, ent)?;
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
