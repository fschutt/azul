//! What the registry knows about the spaces of an account, beside the signed entries of their member lists.
//!
//! The entries decide ([`crate::entries`]), and most of these rows follow from them: they answer at once what an entry would only say
//! after the whole list was read. Example: a phone asks for a file, and the server needs to know whether Bob may read in this space.
//! That is one row here, and may be 5,000 entries there.
//!
//! Two things stand here alone: the wrapped keys, because they lie beside an entry and not in it, and who moved the head of a space,
//! because that is no change of the member list.
//!
//! | row | key inside the account | what |
//! |---|---|---|
//! | [`SpaceFact::Root`] | - | which space is the root of the account |
//! | [`SpaceFact::Now`] | space | what the space is now: its kind, its newest key, the newest entry of its list |
//! | [`SpaceFact::Grant`] | space, who | what somebody may do in it |
//! | [`SpaceFact::Key`] | space, for whom, which key | a wrapped key, and whether somebody says that it does not open ([`Called`]). The registry cannot open it |
//! | [`SpaceFact::Took`] | space, number of the entry | how the entry was judged when it came |
//! | [`SpaceFact::Moved`] | space, number of the head | who moved the head of the space there |
//!
//! They are one table, `reg_space_row`. The bytes of a key sort like the key itself, so a store that keeps the rows in the order of the
//! bytes finds all grants of a space beside each other, and all keys for one person too.

use std::str::FromStr;

use azlin_chain::{ChainId, Head};
use azlin_keys::{ChainSeq, Epoch, KeyId};
use azlin_regbase::{AccountId, DeviceId, LeaderTime, MemberId, RequestId, SignerId, SpaceId};
use azlin_seams::{ByteCount, GroupId, Hash32, Hash48, Hash48Writer};
use azlin_space_log::{Author, EntryNumber, Home, LogPoint};
use azlin_spaces::{
    Actor, Grant, GrantRole, Grantee, HistoryDays, Judged, LockDays, LockRule, ShareId, Source,
    SpaceRow,
};
use azlin_wire::limits::ENVELOPE_MOST;
use azlin_wire::values::Envelope;
use azlin_wire::verbs::{KeyOf, WrapKind, WrapPlace, WrappedKey};

use crate::canon::{Canon, Reader, Writer};
use crate::columns::{Column, ColumnKind, TimeKind};
use crate::damaged::Called;
use crate::entries::EntriesLimit;
use crate::error::{CanonError, StoreError};
use crate::store::RegistryRead;

/// The domain of [`space_rows_digest`].
const SPACE_ROWS_DOMAIN: &str = "azlin-account-space-rows-v1";

/// The longest word of the enums below.
const WORD_MOST: usize = 32;

/// For whom a wrapped key is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyFor {
    Somebody(Grantee),
    /// For whoever has a later key of the space, and may read what is older. Which one says [`KeyRow::newest`].
    LaterKey,
}

/// The key of a row inside its space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SpacePart {
    Now,
    Grant(Grantee),
    Key { to: KeyFor, place: WrapPlace },
    Took(ChainSeq),
    Moved(EntryNumber),
}

impl SpacePart {
    /// Where the keys of `to` begin: none of them lies before it.
    #[must_use]
    pub const fn first_key(to: KeyFor) -> SpacePart {
        SpacePart::Key {
            to,
            place: WrapPlace {
                epoch: Epoch::FIRST,
                kind: WrapKind::MemberKey,
                recipient: KeyId::from_bytes([0; KeyId::LEN]),
            },
        }
    }
}

/// The key of a row inside its account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SpaceRowKey {
    Root,
    Of(SpaceId, SpacePart),
}

impl SpaceRowKey {
    /// The space of the row. The row that names the root belongs to the account.
    #[must_use]
    pub const fn space(&self) -> Option<SpaceId> {
        match self {
            SpaceRowKey::Root => None,
            SpaceRowKey::Of(space, _) => Some(*space),
        }
    }

    /// The space that the account has from this row on. The other rows of a space come behind it.
    #[must_use]
    pub const fn begins(&self) -> Option<SpaceId> {
        match self {
            SpaceRowKey::Of(space, SpacePart::Now) => Some(*space),
            SpaceRowKey::Of(
                _,
                SpacePart::Grant(_)
                | SpacePart::Key { .. }
                | SpacePart::Took(_)
                | SpacePart::Moved(_),
            )
            | SpaceRowKey::Root => None,
        }
    }
}

/// A row that can be taken away. The others only change: a space is archived and never deleted, so its number is never given to another
/// one, and a grant that ended stays with the day of its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Droppable {
    /// A wrapped key, for somebody who lost his right. A key that is sealed to a later key ([`KeyFor::LaterKey`]) never goes: whoever made the
    /// first one can have sealed rubbish, no server sees that, and then the second one is the only way back to the old files.
    Key { to: Grantee, place: WrapPlace },
    /// An old move of the head.
    Moved(EntryNumber),
}

impl Droppable {
    /// The row that goes.
    #[must_use]
    pub const fn of(self, space: SpaceId) -> SpaceRowKey {
        let part = match self {
            Droppable::Key { to, place } => SpacePart::Key {
                to: KeyFor::Somebody(to),
                place,
            },
            Droppable::Moved(number) => SpacePart::Moved(number),
        };
        SpaceRowKey::Of(space, part)
    }
}

/// One wrapped key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRow {
    pub to: KeyFor,
    /// The newest key of the space when this one came.
    ///
    /// An older key is sealed to it, and nothing on the outside of a sealed key says so. Example: key 3 lies there twice, once with 4 here and once
    /// with 9. Whoever has key 9 opens the second one, also when the first one is rubbish.
    pub newest: Epoch,
    /// Whether somebody for whom it is says that it does not open.
    pub called: Called,
    pub key: WrappedKey,
}

/// How an entry of a member list was judged when the group took it.
///
/// Example: entry 9 lets Carol in, and Dave signed it, who was an administrator then. In June he is none any more. The entry still counts, so
/// this row says who he was and by which right he signed. Whoever works the list out again reads it here and does not ask a second time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Took {
    pub entry: ChainSeq,
    pub judged: Judged,
}

/// Somebody moved the head of a space to an entry of its log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moved {
    pub entry: LogPoint,
    pub author: Author,
}

/// What a row says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpaceFact {
    Root(SpaceId),
    Now(SpaceRow),
    Grant(SpaceId, Grant),
    Key(SpaceId, KeyRow),
    Took(SpaceId, Took),
    Moved(SpaceId, Moved),
}

impl SpaceFact {
    #[must_use]
    pub fn key(&self) -> SpaceRowKey {
        let (space, part) = match self {
            SpaceFact::Root(_) => return SpaceRowKey::Root,
            SpaceFact::Now(row) => (row.space, SpacePart::Now),
            SpaceFact::Grant(space, grant) => (*space, SpacePart::Grant(grant.grantee)),
            SpaceFact::Key(space, row) => {
                let place = row.key.place();
                (*space, SpacePart::Key { to: row.to, place })
            }
            SpaceFact::Took(space, took) => (*space, SpacePart::Took(took.entry)),
            SpaceFact::Moved(space, moved) => (*space, SpacePart::Moved(moved.entry.number)),
        };
        SpaceRowKey::Of(space, part)
    }
}

/// One row with its account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceRowOf {
    pub account: AccountId,
    pub fact: SpaceFact,
}

impl SpaceRowOf {
    #[must_use]
    pub fn key(&self) -> SpaceRowKey {
        self.fact.key()
    }
}

/// The columns of `reg_space_row`.
pub const SPACE_ROW_COLUMNS: &[Column] = &[
    column("account_id", ColumnKind::Id),
    column("key", ColumnKind::Id),
    // A sealed key is in some of the rows. Nobody here can open it.
    column("row", ColumnKind::Signed),
];

const fn column(name: &'static str, holds: ColumnKind) -> Column {
    Column {
        table: "reg_space_row",
        name,
        time: TimeKind::NotATime,
        holds,
    }
}

// ---- the bytes ----

fn put_word(w: &mut Writer, word: &str) {
    w.blob(word.as_bytes());
}

fn get_word<T: FromStr>(r: &mut Reader<'_>, what: &'static str) -> Result<T, CanonError> {
    r.text(WORD_MOST)?
        .parse::<T>()
        .map_err(|_| CanonError::BadTag(what))
}

fn get_number(r: &mut Reader<'_>) -> Result<EntryNumber, CanonError> {
    EntryNumber::new(r.u64()?).ok_or(CanonError::BadValue("EntryNumber"))
}

/// The tags rise like the cases, so the bytes sort like the values.
impl Canon for Grantee {
    fn put(&self, w: &mut Writer) {
        match self {
            Grantee::Member(member) => {
                w.u8(1);
                w.raw(member.as_bytes());
            }
            Grantee::External { account, member } => {
                w.u8(2);
                w.raw(account.as_bytes());
                w.raw(member.as_bytes());
            }
            Grantee::Group(group) => {
                w.u8(3);
                w.raw(group.as_bytes());
            }
            Grantee::Capability(hash) => {
                w.u8(4);
                w.raw(hash.as_bytes());
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Grantee, CanonError> {
        match r.u8()? {
            1 => Ok(Grantee::Member(MemberId::from_bytes(r.array::<16>()?))),
            2 => Ok(Grantee::External {
                account: AccountId::from_bytes(r.array::<16>()?),
                member: MemberId::from_bytes(r.array::<16>()?),
            }),
            3 => Ok(Grantee::Group(GroupId::from_bytes(r.array::<16>()?))),
            4 => Ok(Grantee::Capability(Hash32::from_bytes(r.array::<32>()?))),
            _ => Err(CanonError::BadTag("Grantee")),
        }
    }
}

impl Canon for KeyFor {
    fn put(&self, w: &mut Writer) {
        match self {
            KeyFor::Somebody(grantee) => {
                w.u8(1);
                grantee.put(w);
            }
            KeyFor::LaterKey => w.u8(2),
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<KeyFor, CanonError> {
        match r.u8()? {
            1 => Ok(KeyFor::Somebody(Grantee::get(r)?)),
            2 => Ok(KeyFor::LaterKey),
            _ => Err(CanonError::BadTag("KeyFor")),
        }
    }
}

/// The number of a kind, the same one that azlin/1 writes.
const fn number_of(kind: WrapKind) -> u8 {
    match kind {
        WrapKind::MemberKey => 1,
        WrapKind::GroupKey => 2,
        WrapKind::SpaceKey => 3,
        WrapKind::Escrow => 4,
        WrapKind::Older => 5,
        WrapKind::Names => 6,
        WrapKind::Recovery => 7,
        WrapKind::RequestAddress => 8,
    }
}

impl Canon for WrapPlace {
    fn put(&self, w: &mut Writer) {
        self.epoch.put(w);
        w.u8(number_of(self.kind));
        w.raw(self.recipient.as_bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<WrapPlace, CanonError> {
        let epoch = <Epoch as Canon>::get(r)?;
        let number = r.u8()?;
        let mut all = WrapKind::ALL.iter().copied();
        let kind = all.find(|kind| number_of(*kind) == number);
        Ok(WrapPlace {
            epoch,
            kind: kind.ok_or(CanonError::BadTag("WrapKind"))?,
            recipient: KeyId::from_bytes(r.array::<32>()?),
        })
    }
}

impl Canon for SpacePart {
    fn put(&self, w: &mut Writer) {
        match self {
            SpacePart::Now => w.u8(1),
            SpacePart::Grant(grantee) => {
                w.u8(2);
                grantee.put(w);
            }
            SpacePart::Key { to, place } => {
                w.u8(3);
                to.put(w);
                place.put(w);
            }
            SpacePart::Took(entry) => {
                w.u8(4);
                w.u64(entry.get());
            }
            SpacePart::Moved(number) => {
                w.u8(5);
                w.u64(number.get());
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<SpacePart, CanonError> {
        match r.u8()? {
            1 => Ok(SpacePart::Now),
            2 => Ok(SpacePart::Grant(Grantee::get(r)?)),
            3 => Ok(SpacePart::Key {
                to: KeyFor::get(r)?,
                place: WrapPlace::get(r)?,
            }),
            4 => Ok(SpacePart::Took(ChainSeq::new(r.u64()?))),
            5 => Ok(SpacePart::Moved(get_number(r)?)),
            _ => Err(CanonError::BadTag("SpacePart")),
        }
    }
}

impl Canon for SpaceRowKey {
    fn put(&self, w: &mut Writer) {
        match self {
            SpaceRowKey::Root => w.u8(1),
            SpaceRowKey::Of(space, part) => {
                w.u8(2);
                w.raw(space.as_bytes());
                part.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<SpaceRowKey, CanonError> {
        match r.u8()? {
            1 => Ok(SpaceRowKey::Root),
            2 => Ok(SpaceRowKey::Of(
                SpaceId::from_bytes(r.array::<16>()?),
                SpacePart::get(r)?,
            )),
            _ => Err(CanonError::BadTag("SpaceRowKey")),
        }
    }
}

impl Canon for LockRule {
    fn put(&self, w: &mut Writer) {
        match self {
            LockRule::None => w.u8(0),
            LockRule::Governance { days } => {
                w.u8(1);
                w.u16(days.get());
            }
            LockRule::Compliance { days } => {
                w.u8(2);
                w.u16(days.get());
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<LockRule, CanonError> {
        let days = |r: &mut Reader<'_>| -> Result<LockDays, CanonError> {
            LockDays::new(r.u16()?).ok_or(CanonError::BadValue("LockDays"))
        };
        match r.u8()? {
            0 => Ok(LockRule::None),
            1 => Ok(LockRule::Governance { days: days(r)? }),
            2 => Ok(LockRule::Compliance { days: days(r)? }),
            _ => Err(CanonError::BadTag("LockRule")),
        }
    }
}

impl Canon for HistoryDays {
    fn put(&self, w: &mut Writer) {
        w.u16(self.get());
    }

    fn get(r: &mut Reader<'_>) -> Result<HistoryDays, CanonError> {
        HistoryDays::new(r.u16()?).ok_or(CanonError::BadValue("HistoryDays"))
    }
}

impl Canon for SpaceRow {
    fn put(&self, w: &mut Writer) {
        w.raw(self.space.as_bytes());
        self.account.put(w);
        put_word(w, self.kind.as_str());
        self.key_epoch.put(w);
        put_word(w, self.history.as_str());
        // the list of the space itself, so its name is not written a second time
        w.u64(self.chain_head.seq.get());
        w.raw(self.chain_head.hash.as_bytes());
        w.raw(self.created_by.as_bytes());
        self.archived_at.put(w);
        self.history_days.put(w);
        self.new_objects.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<SpaceRow, CanonError> {
        let space = SpaceId::from_bytes(r.array::<16>()?);
        Ok(SpaceRow {
            space,
            account: AccountId::get(r)?,
            kind: get_word(r, "SpaceKind")?,
            key_epoch: <Epoch as Canon>::get(r)?,
            history: get_word(r, "HistoryMode")?,
            chain_head: Head {
                chain: ChainId::space(space),
                seq: ChainSeq::new(r.u64()?),
                hash: Hash48::from_bytes(r.array::<48>()?),
            },
            created_by: MemberId::from_bytes(r.array::<16>()?),
            archived_at: Option::<LeaderTime>::get(r)?,
            history_days: Option::<HistoryDays>::get(r)?,
            new_objects: LockRule::get(r)?,
        })
    }
}

impl Canon for GrantRole {
    fn put(&self, w: &mut Writer) {
        match self {
            GrantRole::Manager => w.u8(1),
            GrantRole::Editor => w.u8(2),
            GrantRole::Viewer => w.u8(3),
            GrantRole::Uploader { request } => {
                w.u8(4);
                w.raw(request.as_bytes());
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<GrantRole, CanonError> {
        match r.u8()? {
            1 => Ok(GrantRole::Manager),
            2 => Ok(GrantRole::Editor),
            3 => Ok(GrantRole::Viewer),
            4 => Ok(GrantRole::Uploader {
                request: RequestId::from_bytes(r.array::<16>()?),
            }),
            _ => Err(CanonError::BadTag("GrantRole")),
        }
    }
}

impl Canon for Source {
    fn put(&self, w: &mut Writer) {
        match self {
            Source::Chain(entry) => {
                w.u8(1);
                w.u64(entry.get());
            }
            Source::Share(share) => {
                w.u8(2);
                w.raw(share.as_bytes());
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Source, CanonError> {
        match r.u8()? {
            1 => Ok(Source::Chain(ChainSeq::new(r.u64()?))),
            2 => Ok(Source::Share(ShareId::from_bytes(r.array::<16>()?))),
            _ => Err(CanonError::BadTag("Source")),
        }
    }
}

impl Canon for Grant {
    fn put(&self, w: &mut Writer) {
        self.grantee.put(w);
        self.role.put(w);
        self.cap_bytes.put(w);
        put_word(w, self.payer.as_str());
        put_word(w, self.deletes.as_str());
        self.source.put(w);
        put_word(w, self.state.as_str());
        self.added_at.put(w);
        self.removed_at.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Grant, CanonError> {
        Ok(Grant {
            grantee: Grantee::get(r)?,
            role: GrantRole::get(r)?,
            cap_bytes: Option::<ByteCount>::get(r)?,
            payer: get_word(r, "Payer")?,
            deletes: get_word(r, "Deletes")?,
            source: Source::get(r)?,
            state: get_word(r, "GrantState")?,
            added_at: LeaderTime::get(r)?,
            removed_at: Option::<LeaderTime>::get(r)?,
        })
    }
}

/// Whose key it is does not stand in the row: all keys of this table are keys of the space of the row.
fn put_key(w: &mut Writer, row: &KeyRow) {
    row.to.put(w);
    row.key.place().put(w);
    row.newest.put(w);
    row.called.put(w);
    w.blob(row.key.envelope.as_bytes());
}

fn get_key(r: &mut Reader<'_>, space: SpaceId) -> Result<KeyRow, CanonError> {
    let to = KeyFor::get(r)?;
    let WrapPlace {
        epoch,
        kind,
        recipient,
    } = WrapPlace::get(r)?;
    let newest = <Epoch as Canon>::get(r)?;
    let called = Called::get(r)?;
    let most = usize::try_from(ENVELOPE_MOST).map_err(|_| CanonError::BadValue("Envelope"))?;
    let envelope = r.blob(most)?.to_vec();
    Ok(KeyRow {
        to,
        newest,
        called,
        key: WrappedKey {
            kind,
            epoch,
            recipient,
            of: KeyOf::Space { space },
            envelope: Envelope::new(envelope).ok_or(CanonError::BadValue("Envelope"))?,
        },
    })
}

fn put_judged(w: &mut Writer, judged: &Judged) {
    let Judged {
        by: Actor { account, member },
        authority,
        counts_from,
        wait,
    } = judged;
    account.put(w);
    w.raw(member.as_bytes());
    put_word(w, authority.as_str());
    counts_from.put(w);
    match wait {
        None => w.u8(0),
        Some(how) => {
            w.u8(1);
            put_word(w, how.as_str());
        }
    }
}

fn get_judged(r: &mut Reader<'_>) -> Result<Judged, CanonError> {
    Ok(Judged {
        by: Actor {
            account: AccountId::get(r)?,
            member: MemberId::from_bytes(r.array::<16>()?),
        },
        authority: get_word(r, "Authority")?,
        counts_from: LeaderTime::get(r)?,
        wait: match r.u8()? {
            0 => None,
            1 => Some(get_word(r, "WaitEnd")?),
            _ => return Err(CanonError::BadTag("WaitEnd")),
        },
    })
}

impl Canon for Moved {
    fn put(&self, w: &mut Writer) {
        w.u64(self.entry.number.get());
        w.raw(self.entry.hash.as_bytes());
        match self.author.home {
            Home::Here => w.u8(1),
            Home::Elsewhere { account, log } => {
                w.u8(2);
                account.put(w);
                w.u64(log.get());
            }
        }
        w.raw(self.author.member.as_bytes());
        w.raw(self.author.device.as_bytes());
        self.author.signer.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Moved, CanonError> {
        let entry = LogPoint {
            number: get_number(r)?,
            hash: Hash48::from_bytes(r.array::<48>()?),
        };
        let home = match r.u8()? {
            1 => Home::Here,
            2 => Home::Elsewhere {
                account: AccountId::get(r)?,
                log: ChainSeq::new(r.u64()?),
            },
            _ => return Err(CanonError::BadTag("Home")),
        };
        Ok(Moved {
            entry,
            author: Author {
                home,
                member: MemberId::from_bytes(r.array::<16>()?),
                device: DeviceId::from_bytes(r.array::<16>()?),
                signer: SignerId::get(r)?,
            },
        })
    }
}

impl Canon for SpaceFact {
    fn put(&self, w: &mut Writer) {
        match self {
            SpaceFact::Root(space) => {
                w.u8(1);
                w.raw(space.as_bytes());
            }
            SpaceFact::Now(row) => {
                w.u8(2);
                row.put(w);
            }
            SpaceFact::Grant(space, grant) => {
                w.u8(3);
                w.raw(space.as_bytes());
                grant.put(w);
            }
            SpaceFact::Key(space, row) => {
                w.u8(4);
                w.raw(space.as_bytes());
                put_key(w, row);
            }
            SpaceFact::Took(space, took) => {
                w.u8(5);
                w.raw(space.as_bytes());
                w.u64(took.entry.get());
                put_judged(w, &took.judged);
            }
            SpaceFact::Moved(space, moved) => {
                w.u8(6);
                w.raw(space.as_bytes());
                moved.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<SpaceFact, CanonError> {
        let tag = r.u8()?;
        if tag == 2 {
            return Ok(SpaceFact::Now(SpaceRow::get(r)?));
        }
        let space = SpaceId::from_bytes(r.array::<16>()?);
        match tag {
            1 => Ok(SpaceFact::Root(space)),
            3 => Ok(SpaceFact::Grant(space, Grant::get(r)?)),
            4 => Ok(SpaceFact::Key(space, get_key(r, space)?)),
            5 => Ok(SpaceFact::Took(
                space,
                Took {
                    entry: ChainSeq::new(r.u64()?),
                    judged: get_judged(r)?,
                },
            )),
            6 => Ok(SpaceFact::Moved(space, Moved::get(r)?)),
            _ => Err(CanonError::BadTag("SpaceFact")),
        }
    }
}

impl Canon for SpaceRowOf {
    fn put(&self, w: &mut Writer) {
        self.account.put(w);
        self.fact.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<SpaceRowOf, CanonError> {
        let account = AccountId::get(r)?;
        let fact = SpaceFact::get(r)?;
        match &fact {
            // The row says itself whose space it is. When the two differ, somebody would read the space of another account.
            SpaceFact::Now(row) if row.account != account => {
                Err(CanonError::BadValue("the account of a space"))
            }
            SpaceFact::Root(_)
            | SpaceFact::Now(_)
            | SpaceFact::Grant(..)
            | SpaceFact::Key(..)
            | SpaceFact::Took(..)
            | SpaceFact::Moved(..) => Ok(SpaceRowOf { account, fact }),
        }
    }
}

// ---- reading many ----

/// Whether to go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Further {
    Yes,
    Enough,
}

/// Gives each row from `from` on to `each`, in the order of their keys, until it has enough or the account has no more.
///
/// # Errors
///
/// A failed read, a page that does not go on where the one before ended, or what `each` says.
pub fn each_space_row<R, E>(
    r: &R,
    account: &AccountId,
    from: SpaceRowKey,
    mut each: impl FnMut(SpaceRowOf) -> Result<Further, E>,
) -> Result<(), E>
where
    R: RegistryRead + ?Sized,
    E: From<StoreError>,
{
    let mut from = from;
    let mut last: Option<SpaceRowKey> = None;
    loop {
        let page = r.space_rows_page(account, &from, EntriesLimit::MAX)?;
        let full = page.len() == EntriesLimit::MAX.get();
        for row in page {
            let key = row.key();
            // The first row of a page is the last one of the page before.
            if Some(key) == last {
                continue;
            }
            if key < from || last.is_some_and(|last| key < last) {
                return Err(StoreError::Corrupt("a page of space rows did not advance").into());
            }
            last = Some(key);
            match each(row)? {
                Further::Yes => {}
                Further::Enough => return Ok(()),
            }
        }
        match last {
            Some(last) if full && last > from => from = last,
            Some(_) if full => {
                return Err(StoreError::Corrupt("a page of space rows did not advance").into())
            }
            Some(_) | None => return Ok(()),
        }
    }
}

/// The hash over all of these rows of an account, or nothing when it has none. An account without a space keeps the digest that it had.
///
/// # Errors
///
/// A failed read.
pub fn space_rows_digest<R: RegistryRead + ?Sized>(
    r: &R,
    account: &AccountId,
) -> Result<Option<Hash48>, StoreError> {
    let mut hash = Hash48Writer::new(SPACE_ROWS_DOMAIN);
    let mut any = false;
    each_space_row(r, account, SpaceRowKey::Root, |row| {
        any = true;
        let mut w = Writer::new();
        row.put(&mut w);
        hash.part(w.as_bytes());
        Ok::<Further, StoreError>(Further::Yes)
    })?;
    Ok(any.then(|| hash.finish()))
}
