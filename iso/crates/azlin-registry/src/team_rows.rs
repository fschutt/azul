//! What the registry keeps about the team of an account beside its log: wrapped keys, the notes for new devices, and the ways back.
//!
//! | row | key inside the account | what |
//! |---|---|---|
//! | [`TeamFact::Key`] | whose key, which number, for whom | the key of a person, of a group or of the names in the log, wrapped to somebody. The registry cannot open it |
//! | [`TeamFact::Note`] | the device | what a new device has to know at its first start, sealed to it |
//! | [`TeamFact::Way`] | the member, which way | the public keys of a printed code or of two contacts, for somebody who has lost all devices |
//!
//! Members, devices and groups have tables of their own ([`crate::rows`]). The wrapped keys of the spaces are in
//! [`crate::space_rows`].
//!
//! They are one table, `reg_team_row`. The bytes of a key sort like the key itself, so a store that keeps the rows in the order of the
//! bytes finds all wraps of one key beside each other.

use azlin_keys::{Epoch, KeyId};
use azlin_regbase::{AccountId, DeviceId, MemberId, SealPublic, SignerPublic, UserGroupId, Way};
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
}

impl TeamRowKey {
    /// The place of the first row of an account, whether there is one or not.
    pub const FIRST: TeamRowKey = TeamRowKey::first_wrap(
        TeamKeyOf::Member(MemberId::from_bytes([0; 16])),
        Epoch::FIRST,
    );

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

/// What a row says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamFact {
    Key(TeamKey),
    Note(DeviceId, SealedNote),
    Way(WayRow),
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
            _ => Err(CanonError::BadTag("TeamRowKey")),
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
