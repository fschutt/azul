//! What the registry keeps about the team of an account beside its log: wrapped keys, the notes for new devices, the ways back, and what a
//! copy of the storage must not bring back.
//!
//! | row | key inside the account | what |
//! |---|---|---|
//! | [`TeamFact::Key`] | whose key, which number, for whom | the key of a person, of a group or of the names in the log, wrapped to somebody. The registry cannot open it |
//! | [`TeamFact::Note`] | the device | what a new device has to know at its first start, sealed to it |
//! | [`TeamFact::Way`] | the member, which way | the public keys of a printed code or of two contacts, for somebody who has lost all devices |
//! | [`TeamFact::Newest`] | the member | which set of ways back counted last. The list beside the off-site copies is written from it ([`crate::restore::out`]) |
//! | [`TeamFact::Gone`] | half of the name of a key | a key that signed for the account without a person, and that was taken out. For the same list |
//!
//! Members, devices and groups have tables of their own ([`crate::rows`]). The wrapped keys of the spaces are in
//! [`crate::space_rows`].
//!
//! They are one table, `reg_team_row`. The bytes of a key sort like the key itself, so a store that keeps the rows in the order of the
//! bytes finds all wraps of one key beside each other.

use azlin_erasure::{KeyHalf, SetOfWays};
use azlin_keys::{Epoch, KeyId};
use azlin_regbase::{
    AccountId, DayStart, DeviceId, MemberId, SealPublic, SignerPublic, UserGroupId, Way,
};
use azlin_seams::{ChainSeq, Hash48, Hash48Writer};
use azlin_teamlog::WayKeys;
use azlin_wire::limits::{ENVELOPE_MOST, NOTE_MOST};
use azlin_wire::values::{Envelope, SealedNote};
use azlin_wire::verbs::{KeyOf, WrapKind, WrapPlace, WrappedKey};

use crate::canon::{Canon, Reader, Writer};
use crate::columns::{Column, ColumnKind, TimeKind};
use crate::damaged::Called;
use crate::entries::EntriesLimit;
use crate::error::{CanonError, StoreError};
use crate::space_rows::Further;
use crate::store::RegistryRead;

/// The domain of [`team_rows_digest`].
const TEAM_ROWS_DOMAIN: &str = "azlin-account-team-rows-v1";

/// Whose key is wrapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TeamKeyOf {
    Member(MemberId),
    Group(UserGroupId),
    /// The key of the names in the team log.
    Names,
}

/// The key of a space does not belong to the team: it lies among the rows of its space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the key of a space is not a key of the team")]
pub struct KeyOfASpace;

impl TryFrom<KeyOf> for TeamKeyOf {
    type Error = KeyOfASpace;

    fn try_from(of: KeyOf) -> Result<TeamKeyOf, KeyOfASpace> {
        match of {
            KeyOf::Member { member } => Ok(TeamKeyOf::Member(member)),
            KeyOf::Group { group } => Ok(TeamKeyOf::Group(group)),
            KeyOf::Names => Ok(TeamKeyOf::Names),
            KeyOf::Space { .. } => Err(KeyOfASpace),
        }
    }
}

impl From<TeamKeyOf> for KeyOf {
    fn from(of: TeamKeyOf) -> KeyOf {
        match of {
            TeamKeyOf::Member(member) => KeyOf::Member { member },
            TeamKeyOf::Group(group) => KeyOf::Group { group },
            TeamKeyOf::Names => KeyOf::Names,
        }
    }
}

/// The key of a row inside its account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TeamRowKey {
    Key { of: TeamKeyOf, place: WrapPlace },
    Note(DeviceId),
    Way { member: MemberId, way: Way },
    Newest(MemberId),
    Gone(KeyHalf),
}

impl TeamRowKey {
    /// The place of the first row of an account, whether there is one or not.
    pub const FIRST: TeamRowKey = TeamRowKey::first_wrap(
        TeamKeyOf::Member(MemberId::from_bytes([0; 16])),
        Epoch::FIRST,
    );

    /// The place of the first row that the list beside the off-site copies is written from. All that follow are of the same kind.
    pub const FIRST_FOR_THE_LIST: TeamRowKey = TeamRowKey::Newest(MemberId::from_bytes([0; 16]));

    /// The place of the first wrap of a key from the number `epoch` on.
    #[must_use]
    pub const fn first_wrap(of: TeamKeyOf, epoch: Epoch) -> TeamRowKey {
        TeamRowKey::Key {
            of,
            place: WrapPlace {
                epoch,
                kind: WrapKind::MemberKey,
                recipient: KeyId::from_bytes([0; 32]),
            },
        }
    }
}

/// One wrapped key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamKey {
    pub of: TeamKeyOf,
    pub place: WrapPlace,
    pub envelope: Envelope,
    /// What the one who should open it says about it.
    pub called: Called,
}

impl TeamKey {
    /// The key as a message carries it.
    #[must_use]
    pub fn wrapped(&self) -> WrappedKey {
        WrappedKey {
            kind: self.place.kind,
            epoch: self.place.epoch,
            recipient: self.place.recipient,
            of: self.of.into(),
            envelope: self.envelope.clone(),
        }
    }
}

/// One way back of a member, out of the newest `recovery_set` that counts. A new laptop signs with the key of the way before it has any
/// credential, so the server needs this at once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WayRow {
    pub member: MemberId,
    pub way: Way,
    /// The number of the set.
    pub number: Epoch,
    pub keys: WayKeys,
    /// The entry with which the set came.
    pub log_seq: ChainSeq,
}

/// Which set of ways back of a member counted last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NewestWays {
    pub member: MemberId,
    pub set: SetOfWays,
    /// The day on which it began to count.
    pub day: DayStart,
    pub stand: WaysStand,
}

/// Whether anybody can come in with the set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaysStand {
    /// Each of its ways has a [`WayRow`].
    Open,
    /// Nobody comes in with it, and with no older one either. Example: the storage came back from the copy of noon, and Anna printed a new code
    /// at one. The team log of noon has the lost code, and nobody here has the new one. Her laptop sends the entry of one o'clock again, and
    /// that set is open.
    Closed,
}

/// A key that signed for the account without a person, and that was taken out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GoneKey {
    pub key: KeyHalf,
    /// The entry that took it out.
    pub entry: Option<u64>,
    pub day: DayStart,
    pub by: GoneBy,
}

/// Who knows that a key is out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoneBy {
    /// The team log. It takes no entry of the key, and somebody can let the key in again.
    TheLog,
    /// The list beside the off-site copies. The log of an older copy still takes entries of this key, so the servers refuse them.
    TheList,
}

/// What a row says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamFact {
    Key(TeamKey),
    Note(DeviceId, SealedNote),
    Way(WayRow),
    Newest(NewestWays),
    Gone(GoneKey),
}

impl TeamFact {
    #[must_use]
    pub const fn key(&self) -> TeamRowKey {
        match self {
            TeamFact::Key(key) => TeamRowKey::Key {
                of: key.of,
                place: key.place,
            },
            TeamFact::Note(device, _) => TeamRowKey::Note(*device),
            TeamFact::Way(row) => TeamRowKey::Way {
                member: row.member,
                way: row.way,
            },
            TeamFact::Newest(row) => TeamRowKey::Newest(row.member),
            TeamFact::Gone(row) => TeamRowKey::Gone(row.key),
        }
    }
}

/// One row with its account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamRowOf {
    pub account: AccountId,
    pub fact: TeamFact,
}

impl TeamRowOf {
    #[must_use]
    pub const fn key(&self) -> TeamRowKey {
        self.fact.key()
    }
}

/// The columns of `reg_team_row`.
pub const TEAM_ROW_COLUMNS: &[Column] = &[
    column("account_id", ColumnKind::Id),
    column("key", ColumnKind::Id),
    // Most rows have something sealed. Nobody here can open it.
    column("row", ColumnKind::Signed),
];

const fn column(name: &'static str, holds: ColumnKind) -> Column {
    Column {
        table: "reg_team_row",
        name,
        time: TimeKind::NotATime,
        holds,
    }
}

// ---- the bytes ----

/// The tags rise like the cases, so the bytes sort like the values.
impl Canon for TeamKeyOf {
    fn put(&self, w: &mut Writer) {
        match self {
            TeamKeyOf::Member(member) => {
                w.u8(1);
                w.raw(member.as_bytes());
            }
            TeamKeyOf::Group(group) => {
                w.u8(2);
                w.raw(group.as_bytes());
            }
            TeamKeyOf::Names => w.u8(3),
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<TeamKeyOf, CanonError> {
        match r.u8()? {
            1 => Ok(TeamKeyOf::Member(MemberId::from_bytes(r.array::<16>()?))),
            2 => Ok(TeamKeyOf::Group(UserGroupId::from_bytes(r.array::<16>()?))),
            3 => Ok(TeamKeyOf::Names),
            _ => Err(CanonError::BadTag("TeamKeyOf")),
        }
    }
}

impl Canon for Way {
    fn put(&self, w: &mut Writer) {
        w.u8(match self {
            Way::Code => 1,
            Way::Contacts => 2,
        });
    }

    fn get(r: &mut Reader<'_>) -> Result<Way, CanonError> {
        match r.u8()? {
            1 => Ok(Way::Code),
            2 => Ok(Way::Contacts),
            _ => Err(CanonError::BadTag("Way")),
        }
    }
}

impl Canon for TeamRowKey {
    fn put(&self, w: &mut Writer) {
        match self {
            TeamRowKey::Key { of, place } => {
                w.u8(1);
                of.put(w);
                place.put(w);
            }
            TeamRowKey::Note(device) => {
                w.u8(2);
                w.raw(device.as_bytes());
            }
            TeamRowKey::Way { member, way } => {
                w.u8(3);
                w.raw(member.as_bytes());
                way.put(w);
            }
            TeamRowKey::Newest(member) => {
                w.u8(4);
                w.raw(member.as_bytes());
            }
            TeamRowKey::Gone(key) => {
                w.u8(5);
                w.raw(key.as_bytes());
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<TeamRowKey, CanonError> {
        match r.u8()? {
            1 => Ok(TeamRowKey::Key {
                of: TeamKeyOf::get(r)?,
                place: WrapPlace::get(r)?,
            }),
            2 => Ok(TeamRowKey::Note(DeviceId::from_bytes(r.array::<16>()?))),
            3 => Ok(TeamRowKey::Way {
                member: MemberId::from_bytes(r.array::<16>()?),
                way: Way::get(r)?,
            }),
            4 => Ok(TeamRowKey::Newest(MemberId::from_bytes(r.array::<16>()?))),
            5 => Ok(TeamRowKey::Gone(KeyHalf::from_bytes(r.array::<16>()?))),
            _ => Err(CanonError::BadTag("TeamRowKey")),
        }
    }
}

impl Canon for WaysStand {
    fn put(&self, w: &mut Writer) {
        w.u8(match self {
            WaysStand::Open => 1,
            WaysStand::Closed => 2,
        });
    }

    fn get(r: &mut Reader<'_>) -> Result<WaysStand, CanonError> {
        match r.u8()? {
            1 => Ok(WaysStand::Open),
            2 => Ok(WaysStand::Closed),
            _ => Err(CanonError::BadTag("WaysStand")),
        }
    }
}

impl Canon for GoneBy {
    fn put(&self, w: &mut Writer) {
        w.u8(match self {
            GoneBy::TheLog => 1,
            GoneBy::TheList => 2,
        });
    }

    fn get(r: &mut Reader<'_>) -> Result<GoneBy, CanonError> {
        match r.u8()? {
            1 => Ok(GoneBy::TheLog),
            2 => Ok(GoneBy::TheList),
            _ => Err(CanonError::BadTag("GoneBy")),
        }
    }
}

fn sealed(r: &mut Reader<'_>, most: u32) -> Result<Vec<u8>, CanonError> {
    let most = usize::try_from(most).map_err(|_| CanonError::BadValue("a limit"))?;
    Ok(r.blob(most)?.to_vec())
}

impl Canon for TeamFact {
    fn put(&self, w: &mut Writer) {
        self.key().put(w);
        match self {
            TeamFact::Key(key) => {
                w.blob(key.envelope.as_bytes());
                key.called.put(w);
            }
            TeamFact::Note(_, note) => w.blob(note.as_bytes()),
            TeamFact::Way(row) => {
                row.number.put(w);
                row.keys.sign.put(w);
                row.keys.seal.put(w);
                w.u64(row.log_seq.get());
            }
            TeamFact::Newest(row) => {
                w.u64(row.set.number());
                row.day.put(w);
                row.stand.put(w);
            }
            TeamFact::Gone(row) => {
                row.entry.put(w);
                row.day.put(w);
                row.by.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<TeamFact, CanonError> {
        match TeamRowKey::get(r)? {
            TeamRowKey::Key { of, place } => {
                let envelope = Envelope::new(sealed(r, ENVELOPE_MOST)?);
                Ok(TeamFact::Key(TeamKey {
                    of,
                    place,
                    envelope: envelope.ok_or(CanonError::BadValue("Envelope"))?,
                    called: Called::get(r)?,
                }))
            }
            TeamRowKey::Note(device) => {
                let note = SealedNote::new(sealed(r, NOTE_MOST)?);
                Ok(TeamFact::Note(
                    device,
                    note.ok_or(CanonError::BadValue("SealedNote"))?,
                ))
            }
            TeamRowKey::Way { member, way } => Ok(TeamFact::Way(WayRow {
                member,
                way,
                number: <Epoch as Canon>::get(r)?,
                keys: WayKeys {
                    sign: SignerPublic::get(r)?,
                    seal: SealPublic::get(r)?,
                },
                log_seq: ChainSeq::new(r.u64()?),
            })),
            TeamRowKey::Newest(member) => Ok(TeamFact::Newest(NewestWays {
                member,
                set: SetOfWays::from_number(r.u64()?).ok_or(CanonError::BadValue("SetOfWays"))?,
                day: DayStart::get(r)?,
                stand: WaysStand::get(r)?,
            })),
            TeamRowKey::Gone(key) => Ok(TeamFact::Gone(GoneKey {
                key,
                entry: Option::get(r)?,
                day: DayStart::get(r)?,
                by: GoneBy::get(r)?,
            })),
        }
    }
}

impl Canon for TeamRowOf {
    fn put(&self, w: &mut Writer) {
        self.account.put(w);
        self.fact.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<TeamRowOf, CanonError> {
        Ok(TeamRowOf {
            account: AccountId::get(r)?,
            fact: TeamFact::get(r)?,
        })
    }
}

// ---- reading many ----

/// Gives each row from `from` on to `each`, in the order of their keys, until it has enough or the account has no more.
///
/// # Errors
///
/// A failed read, a page that does not go on where the one before ended, or what `each` says.
pub fn each_team_row<R, E>(
    r: &R,
    account: &AccountId,
    from: TeamRowKey,
    mut each: impl FnMut(TeamRowOf) -> Result<Further, E>,
) -> Result<(), E>
where
    R: RegistryRead + ?Sized,
    E: From<StoreError>,
{
    const STANDS_STILL: StoreError = StoreError::Corrupt("a page of team rows did not advance");
    let mut from = from;
    let mut last: Option<TeamRowKey> = None;
    loop {
        let page = r.team_rows_page(account, &from, EntriesLimit::MAX)?;
        let full = page.len() == EntriesLimit::MAX.get();
        for row in page {
            let key = row.key();
            // The first row of a page is the last one of the page before.
            if Some(key) == last {
                continue;
            }
            if key < from || last.is_some_and(|last| key < last) {
                return Err(STANDS_STILL.into());
            }
            last = Some(key);
            match each(row)? {
                Further::Yes => {}
                Further::Enough => return Ok(()),
            }
        }
        match last {
            Some(last) if full && last > from => from = last,
            Some(_) if full => return Err(STANDS_STILL.into()),
            Some(_) | None => return Ok(()),
        }
    }
}

/// The hash over all of these rows of an account, or nothing when it has none.
///
/// # Errors
///
/// A failed read.
pub fn team_rows_digest<R: RegistryRead + ?Sized>(
    r: &R,
    account: &AccountId,
) -> Result<Option<Hash48>, StoreError> {
    let mut hash = Hash48Writer::new(TEAM_ROWS_DOMAIN);
    let mut any = false;
    each_team_row(r, account, TeamRowKey::FIRST, |row| {
        any = true;
        let mut w = Writer::new();
        row.put(&mut w);
        hash.part(w.as_bytes());
        Ok::<Further, StoreError>(Further::Yes)
    })?;
    Ok(any.then(|| hash.finish()))
}
