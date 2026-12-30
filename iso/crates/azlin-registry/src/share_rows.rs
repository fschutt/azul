//! What the registry knows about the links and the file requests of an account.
//!
//! | row | key inside the account | what |
//! |---|---|---|
//! | [`ShareFact::Link`] | link | what a link shows, to whom and until when, and which changes it had |
//! | [`ShareFact::Used`] | link | how often it was used. Its own row, because it changes with each download and the other one can have a megabyte |
//! | [`ShareFact::Block`] | link | whether the operator has blocked it. Its own row, because the maker's changes write the other one anew |
//! | [`ShareFact::Replaced`] | link | the old id of a link that got a new key. The id is never given out again |
//! | [`ShareFact::Name`] | readable name | which link has it. The name stays with the account |
//! | [`ShareFact::Request`] | request | a file request, as the member list of its space has it, and how much came in |
//! | [`ShareFact::Here`] | request, drop | a file that somebody sent and that no device has taken yet |
//! | [`ShareFact::Gone`] | request, drop | one that a device took out. It stays, or a sender who never got his answer would send it a second time |
//!
//! They are one table, `reg_share_row`. The bytes of a key sort like the key itself, so a store that keeps the rows in the order of the
//! bytes finds all files of a request beside each other.
//!
//! An id of a link, a readable name and an id of a request belong to the first account that had them, for good. Example: a landlord ends a
//! link that stands on a poster. If somebody else could take its id, he would show his own files under the address on the poster, and he
//! knows the key behind the `#` too, because it stands there.

pub mod forms;

#[cfg(test)]
pub mod example;

use std::ops::Bound;

use azlin_content::PackName;
use azlin_links::{
    ChangeMark, Changed, Counters, LinkRecord, Made, OptionName, PausedBy, Pauses, PublicLinkId,
    SeenDevice, Slug, SLUG_MAX_LEN,
};
use azlin_regbase::{
    AccountId, DropId, LeaderTime, MemberId, RequestId, SealPublic, Sent, SignatureSet,
    SignerPublic, SpaceId,
};
use azlin_requests::{Coming, Counted, Counts, DropRow};
use azlin_seams::ByteCount;
use azlin_spaces::{Actor, FileRequest, RequestRow};
use azlin_wire::limits::SIGNATURES_MOST;
use azlin_wire::verbs::{LinkCreate, LinkParts};

use crate::canon::{Canon, Reader, Writer};
use crate::columns::{Column, ColumnKind, TimeKind};
use crate::entries::EntriesLimit;
use crate::error::{CanonError, StoreError};
use crate::said::Said;
use crate::space_rows::Further;
use crate::store::RegistryRead;

/// The domain of [`share_rows_digest`].
const SHARE_ROWS_DOMAIN: &str = "azlin-account-share-rows-v1";

/// The longest word of the enums below.
const WORD_MOST: usize = 32;

/// The part of a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LinkPart {
    Now,
    Used,
    Block,
}

/// The part of a file request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RequestPart {
    Now,
    Here(DropId),
    Gone(DropId),
}

/// The key of a row inside its account.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShareRowKey {
    Link(PublicLinkId, LinkPart),
    Name(Slug),
    Request(RequestId, RequestPart),
}

/// Something that belongs to one account of the whole cluster and never to a second one.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SharedId {
    Link(PublicLinkId),
    Name(Slug),
    Request(RequestId),
}

impl ShareRowKey {
    /// Whose row it is about.
    #[must_use]
    pub fn id(&self) -> SharedId {
        match self {
            ShareRowKey::Link(link, _) => SharedId::Link(*link),
            ShareRowKey::Name(slug) => SharedId::Name(slug.clone()),
            ShareRowKey::Request(request, _) => SharedId::Request(*request),
        }
    }

    /// Whether the account has the id from this row on. The other rows of a link or of a request come behind it.
    #[must_use]
    pub const fn begins(&self) -> bool {
        match self {
            ShareRowKey::Link(_, LinkPart::Now)
            | ShareRowKey::Name(_)
            | ShareRowKey::Request(_, RequestPart::Now) => true,
            ShareRowKey::Link(_, LinkPart::Used | LinkPart::Block)
            | ShareRowKey::Request(_, RequestPart::Here(_) | RequestPart::Gone(_)) => false,
        }
    }

    /// Where the rows of the requests of an account begin.
    pub const FIRST_REQUEST: ShareRowKey =
        ShareRowKey::Request(RequestId::from_bytes([0; 16]), RequestPart::Now);
}

/// A link, as it is now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkNow {
    /// The question that would make it as it is today. A change of an option changes it here.
    pub what: Said<LinkCreate>,
    /// What belongs to its key.
    pub parts: Said<LinkParts>,
    pub by: MemberId,
    pub made: LeaderTime,
    /// Since when it has this key. What was given out for the key before opens nothing any more.
    pub keyed: LeaderTime,
    pub pauses: Pauses,
    /// When it was made, or brought back for the last time. When whoever made it locks all her other devices after this time, the link waits, and
    /// no row says so: whoever reads a link asks [`crate::dispatch::links::look::record_of`].
    pub resumed: LeaderTime,
    pub ended: Option<LeaderTime>,
    pub changed: Changed,
    /// The question that made it, and the options that the policy of the account made stricter. The same question gets the same answer again.
    pub asked: ChangeMark,
    pub forced: Vec<OptionName>,
}

impl LinkNow {
    #[must_use]
    pub const fn link(&self) -> PublicLinkId {
        self.what.header().link
    }

    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.what.header().space
    }
}

/// Whether the operator has blocked a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkBlock {
    /// Somebody has reported it, and it opens for nobody. No change of its maker opens it.
    Blocked,
    /// It is not blocked, or no longer.
    NotBlocked,
}

/// The last word of the operator about a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockRow {
    pub link: PublicLinkId,
    pub is: LinkBlock,
    pub at: LeaderTime,
}

/// The old id of a link that has a new key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Replaced {
    pub link: PublicLinkId,
    pub to: PublicLinkId,
    pub at: LeaderTime,
}

/// Which link has a readable name now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameNow {
    pub name: Slug,
    /// None since its link was ended or gave the name up. Another link of the account can take it.
    pub link: Option<PublicLinkId>,
}

/// A file request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestNow {
    pub space: SpaceId,
    /// What a manager signed. The member list says it, and nobody changes it here.
    pub row: RequestRow,
    pub counted: Counted,
    /// The link that shows this request to its visitors, if there is one. When the link is over, the request takes nothing any more.
    pub link: Option<PublicLinkId>,
}

impl RequestNow {
    #[must_use]
    pub const fn request(&self) -> RequestId {
        self.row.request.request
    }
}

/// A file that came in and lies there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Here {
    pub row: DropRow,
    /// The signatures of the one sender of the request. The device that takes the file checks them again.
    pub sender: Option<SignatureSet>,
}

/// A file that a device took out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gone {
    pub row: DropRow,
    pub at: LeaderTime,
}

/// What a row says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareFact {
    Link(LinkNow),
    Used(PublicLinkId, Counters),
    Block(BlockRow),
    Replaced(Replaced),
    Name(NameNow),
    Request(RequestNow),
    Here(Here),
    Gone(Gone),
}

impl ShareFact {
    #[must_use]
    pub fn key(&self) -> ShareRowKey {
        let of = |row: &DropRow| row.what.sent;
        match self {
            ShareFact::Link(now) => ShareRowKey::Link(now.link(), LinkPart::Now),
            ShareFact::Used(link, _) => ShareRowKey::Link(*link, LinkPart::Used),
            ShareFact::Block(block) => ShareRowKey::Link(block.link, LinkPart::Block),
            ShareFact::Replaced(old) => ShareRowKey::Link(old.link, LinkPart::Now),
            ShareFact::Name(now) => ShareRowKey::Name(now.name.clone()),
            ShareFact::Request(now) => ShareRowKey::Request(now.request(), RequestPart::Now),
            ShareFact::Here(here) => {
                let sent = of(&here.row);
                ShareRowKey::Request(sent.request, RequestPart::Here(sent.drop))
            }
            ShareFact::Gone(gone) => {
                let sent = of(&gone.row);
                ShareRowKey::Request(sent.request, RequestPart::Gone(sent.drop))
            }
        }
    }
}

/// One row with its account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareRowOf {
    pub account: AccountId,
    pub fact: ShareFact,
}

impl ShareRowOf {
    #[must_use]
    pub fn key(&self) -> ShareRowKey {
        self.fact.key()
    }
}

/// The columns of `reg_share_row`.
pub const SHARE_ROW_COLUMNS: &[Column] = &[
    column("account_id", ColumnKind::Id),
    column("key", ColumnKind::Id),
    // The title of a link and the key for a person are in some of the rows, sealed. Nobody here can open them.
    column("row", ColumnKind::Signed),
];

const fn column(name: &'static str, holds: ColumnKind) -> Column {
    Column {
        table: "reg_share_row",
        name,
        time: TimeKind::NotATime,
        holds,
    }
}

// ---- the record of libs/links ----

/// The link as libs/links reads it: the rules for opening and for changing a link stand there once, for every program.
///
/// # Errors
///
/// [`StoreError::Corrupt`]: a row that no link can have. Whoever reads it does not open the link.
pub fn record(now: &LinkNow, used: Counters) -> Result<LinkRecord, StoreError> {
    let row = forms::row_of(now, used).map_err(|_| StoreError::Corrupt("a row of a link"))?;
    LinkRecord::from_row(row).map_err(|_| StoreError::Corrupt("a row of a link"))
}

/// Whether the operator has blocked this link of the account. One without a row was never blocked.
///
/// # Errors
///
/// The store did not answer, or the row is damaged. That is never "it is not blocked".
pub fn block_of<R: RegistryRead + ?Sized>(
    read: &R,
    account: &AccountId,
    link: &PublicLinkId,
) -> Result<LinkBlock, StoreError> {
    let row = read.share_row(account, &ShareRowKey::Link(*link, LinkPart::Block))?;
    match row.map(|row| row.fact) {
        None => Ok(LinkBlock::NotBlocked),
        Some(ShareFact::Block(block)) => Ok(block.is),
        Some(_) => Err(StoreError::Corrupt("the block of a link")),
    }
}

// ---- the bytes ----

fn get_request(r: &mut Reader<'_>) -> Result<RequestId, CanonError> {
    Ok(RequestId::from_bytes(r.array::<16>()?))
}

fn get_drop(r: &mut Reader<'_>) -> Result<DropId, CanonError> {
    Ok(DropId::from_bytes(r.array::<16>()?))
}

fn get_space(r: &mut Reader<'_>) -> Result<SpaceId, CanonError> {
    Ok(SpaceId::from_bytes(r.array::<16>()?))
}

impl Canon for PublicLinkId {
    fn put(&self, w: &mut Writer) {
        w.raw(self.as_bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<PublicLinkId, CanonError> {
        PublicLinkId::from_bytes(r.array::<8>()?).map_err(|_| CanonError::BadValue("PublicLinkId"))
    }
}

/// The letters and a zero behind them. With its length in front, "zoo" would come before "abacus".
impl Canon for Slug {
    fn put(&self, w: &mut Writer) {
        w.raw(self.as_str().as_bytes());
        w.u8(0);
    }

    fn get(r: &mut Reader<'_>) -> Result<Slug, CanonError> {
        const BAD: CanonError = CanonError::BadValue("Slug");
        let mut letters = Vec::new();
        loop {
            match r.u8()? {
                0 => break,
                _ if letters.len() >= SLUG_MAX_LEN => return Err(BAD),
                letter => letters.push(letter),
            }
        }
        let text = String::from_utf8(letters).map_err(|_| BAD)?;
        Slug::parse(&text).map_err(|_| BAD)
    }
}

/// The tags rise like the cases, so the bytes sort like the values.
impl Canon for ShareRowKey {
    fn put(&self, w: &mut Writer) {
        match self {
            ShareRowKey::Link(link, part) => {
                w.u8(1);
                link.put(w);
                w.u8(match part {
                    LinkPart::Now => 1,
                    LinkPart::Used => 2,
                    LinkPart::Block => 3,
                });
            }
            ShareRowKey::Name(slug) => {
                w.u8(2);
                slug.put(w);
            }
            ShareRowKey::Request(request, part) => {
                w.u8(3);
                w.raw(request.as_bytes());
                match part {
                    RequestPart::Now => w.u8(1),
                    RequestPart::Here(drop) => {
                        w.u8(2);
                        w.raw(drop.as_bytes());
                    }
                    RequestPart::Gone(drop) => {
                        w.u8(3);
                        w.raw(drop.as_bytes());
                    }
                }
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<ShareRowKey, CanonError> {
        match r.u8()? {
            1 => {
                let link = PublicLinkId::get(r)?;
                match r.u8()? {
                    1 => Ok(ShareRowKey::Link(link, LinkPart::Now)),
                    2 => Ok(ShareRowKey::Link(link, LinkPart::Used)),
                    3 => Ok(ShareRowKey::Link(link, LinkPart::Block)),
                    _ => Err(CanonError::BadTag("LinkPart")),
                }
            }
            2 => Ok(ShareRowKey::Name(Slug::get(r)?)),
            3 => {
                let request = get_request(r)?;
                let part = match r.u8()? {
                    1 => RequestPart::Now,
                    2 => RequestPart::Here(get_drop(r)?),
                    3 => RequestPart::Gone(get_drop(r)?),
                    _ => return Err(CanonError::BadTag("RequestPart")),
                };
                Ok(ShareRowKey::Request(request, part))
            }
            _ => Err(CanonError::BadTag("ShareRowKey")),
        }
    }
}

impl Canon for LinkBlock {
    fn put(&self, w: &mut Writer) {
        w.u8(match self {
            LinkBlock::Blocked => 1,
            LinkBlock::NotBlocked => 2,
        });
    }

    fn get(r: &mut Reader<'_>) -> Result<LinkBlock, CanonError> {
        match r.u8()? {
            1 => Ok(LinkBlock::Blocked),
            2 => Ok(LinkBlock::NotBlocked),
            _ => Err(CanonError::BadTag("LinkBlock")),
        }
    }
}

/// One bit for each source of a pause.
const fn bit_of(by: PausedBy) -> u8 {
    match by {
        PausedBy::Owner => 1,
        PausedBy::Reports => 2,
        PausedBy::Operator => 4,
    }
}

impl Canon for Pauses {
    fn put(&self, w: &mut Writer) {
        w.u8(self
            .sources()
            .into_iter()
            .fold(0, |bits, by| bits | bit_of(by)));
    }

    fn get(r: &mut Reader<'_>) -> Result<Pauses, CanonError> {
        let mut bits = r.u8()?;
        let mut pauses = Pauses::NONE;
        for by in PausedBy::ALL {
            if bits & bit_of(*by) != 0 {
                pauses = pauses.with(*by);
                bits &= !bit_of(*by);
            }
        }
        if bits == 0 {
            Ok(pauses)
        } else {
            Err(CanonError::BadTag("Pauses"))
        }
    }
}

impl Canon for ChangeMark {
    fn put(&self, w: &mut Writer) {
        w.raw(self.as_bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<ChangeMark, CanonError> {
        Ok(ChangeMark::from_bytes(r.array::<32>()?))
    }
}

impl Canon for Made {
    fn put(&self, w: &mut Writer) {
        w.u64(self.seen);
        self.mark.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Made, CanonError> {
        Ok(Made {
            seen: r.u64()?,
            mark: ChangeMark::get(r)?,
        })
    }
}

impl Canon for Changed {
    fn put(&self, w: &mut Writer) {
        w.u64(self.number());
        w.count(self.kept().count());
        self.kept().for_each(|made| made.put(w));
    }

    fn get(r: &mut Reader<'_>) -> Result<Changed, CanonError> {
        let number = r.u64()?;
        let kept = Vec::<Made>::get(r)?;
        Changed::from_kept(number, kept).map_err(|_| CanonError::BadValue("Changed"))
    }
}

impl Canon for OptionName {
    fn put(&self, w: &mut Writer) {
        w.blob(self.as_str().as_bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<OptionName, CanonError> {
        let word = r.text(WORD_MOST)?;
        word.parse().map_err(|_| CanonError::BadTag("OptionName"))
    }
}

impl Canon for LinkNow {
    fn put(&self, w: &mut Writer) {
        self.what.put(w);
        self.parts.put(w);
        self.by.put(w);
        self.made.put(w);
        self.keyed.put(w);
        self.pauses.put(w);
        self.resumed.put(w);
        self.ended.put(w);
        self.changed.put(w);
        self.asked.put(w);
        self.forced.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<LinkNow, CanonError> {
        Ok(LinkNow {
            what: Said::get(r)?,
            parts: Said::get(r)?,
            by: MemberId::get(r)?,
            made: LeaderTime::get(r)?,
            keyed: LeaderTime::get(r)?,
            pauses: Pauses::get(r)?,
            resumed: LeaderTime::get(r)?,
            ended: Option::<LeaderTime>::get(r)?,
            changed: Changed::get(r)?,
            asked: ChangeMark::get(r)?,
            forced: Vec::<OptionName>::get(r)?,
        })
    }
}

impl Canon for Counters {
    fn put(&self, w: &mut Writer) {
        w.u64(self.downloads);
        self.bytes_served.put(w);
        w.count(self.devices_seen.len());
        for device in &self.devices_seen {
            w.raw(device.as_bytes());
        }
        self.first_open_at.put(w);
        self.last_open_at.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Counters, CanonError> {
        let downloads = r.u64()?;
        let bytes_served = <ByteCount as Canon>::get(r)?;
        let devices: Vec<SeenDevice> = Vec::<[u8; 16]>::get(r)?
            .into_iter()
            .map(SeenDevice::from_bytes)
            .collect();
        if !devices.is_sorted_by(|one, next| one < next) {
            return Err(CanonError::BadValue("the devices of a link"));
        }
        Ok(Counters {
            downloads,
            bytes_served,
            devices_seen: devices.into_iter().collect(),
            first_open_at: Option::<LeaderTime>::get(r)?,
            last_open_at: Option::<LeaderTime>::get(r)?,
        })
    }
}

impl Canon for FileRequest {
    fn put(&self, w: &mut Writer) {
        w.raw(self.request.as_bytes());
        self.key.put(w);
        self.writer.put(w);
        self.expires.put(w);
        w.u32(self.most_files.get());
        self.most_bytes.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<FileRequest, CanonError> {
        Ok(FileRequest {
            request: get_request(r)?,
            key: SealPublic::get(r)?,
            writer: Option::<SignerPublic>::get(r)?,
            expires: Option::<LeaderTime>::get(r)?,
            most_files: std::num::NonZeroU32::new(r.u32()?)
                .ok_or(CanonError::BadValue("the files of a request"))?,
            most_bytes: <ByteCount as Canon>::get(r)?,
        })
    }
}

impl Canon for RequestNow {
    fn put(&self, w: &mut Writer) {
        w.raw(self.space.as_bytes());
        self.row.request.put(w);
        self.row.made_at.put(w);
        self.row.by.account.put(w);
        self.row.by.member.put(w);
        self.row.set_at.put(w);
        self.row.ended_at.put(w);
        w.u32(self.counted.files);
        self.counted.bytes.put(w);
        self.link.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<RequestNow, CanonError> {
        Ok(RequestNow {
            space: get_space(r)?,
            row: RequestRow {
                request: FileRequest::get(r)?,
                made_at: LeaderTime::get(r)?,
                by: Actor {
                    account: AccountId::get(r)?,
                    member: MemberId::get(r)?,
                },
                set_at: LeaderTime::get(r)?,
                ended_at: Option::<LeaderTime>::get(r)?,
            },
            counted: Counted {
                files: r.u32()?,
                bytes: <ByteCount as Canon>::get(r)?,
            },
            link: Option::<PublicLinkId>::get(r)?,
        })
    }
}

impl Canon for Coming {
    fn put(&self, w: &mut Writer) {
        let Coming { sent, first } = self;
        w.raw(sent.request.as_bytes());
        w.raw(sent.drop.as_bytes());
        w.u64(sent.length);
        w.raw(sent.hash.as_bytes());
        first.map(|first| *first.as_bytes()).put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Coming, CanonError> {
        Ok(Coming {
            sent: Sent {
                request: get_request(r)?,
                drop: get_drop(r)?,
                length: r.u64()?,
                hash: PackName::from_bytes(r.array::<32>()?),
            },
            first: Option::<[u8; 16]>::get(r)?.map(DropId::from_bytes),
        })
    }
}

impl Canon for DropRow {
    fn put(&self, w: &mut Writer) {
        self.what.put(w);
        self.at.put(w);
        w.u8(match self.counts {
            Counts::WhileItLies => 1,
            Counts::ForGood => 2,
        });
    }

    fn get(r: &mut Reader<'_>) -> Result<DropRow, CanonError> {
        Ok(DropRow {
            what: Coming::get(r)?,
            at: LeaderTime::get(r)?,
            counts: match r.u8()? {
                1 => Counts::WhileItLies,
                2 => Counts::ForGood,
                _ => return Err(CanonError::BadTag("Counts")),
            },
        })
    }
}

impl Canon for SignatureSet {
    fn put(&self, w: &mut Writer) {
        w.blob(self.as_bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<SignatureSet, CanonError> {
        const BAD: CanonError = CanonError::BadValue("SignatureSet");
        let most = usize::try_from(SIGNATURES_MOST).map_err(|_| BAD)?;
        SignatureSet::from_bytes(r.blob(most)?).map_err(|_| BAD)
    }
}

impl Canon for ShareFact {
    fn put(&self, w: &mut Writer) {
        match self {
            ShareFact::Link(now) => {
                w.u8(1);
                now.put(w);
            }
            ShareFact::Used(link, counters) => {
                w.u8(2);
                link.put(w);
                counters.put(w);
            }
            ShareFact::Replaced(old) => {
                w.u8(3);
                old.link.put(w);
                old.to.put(w);
                old.at.put(w);
            }
            ShareFact::Name(now) => {
                w.u8(4);
                now.name.put(w);
                now.link.put(w);
            }
            ShareFact::Request(now) => {
                w.u8(5);
                now.put(w);
            }
            ShareFact::Here(here) => {
                w.u8(6);
                here.row.put(w);
                here.sender.put(w);
            }
            ShareFact::Gone(gone) => {
                w.u8(7);
                gone.row.put(w);
                gone.at.put(w);
            }
            ShareFact::Block(block) => {
                w.u8(8);
                block.link.put(w);
                block.is.put(w);
                block.at.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<ShareFact, CanonError> {
        Ok(match r.u8()? {
            1 => ShareFact::Link(LinkNow::get(r)?),
            2 => ShareFact::Used(PublicLinkId::get(r)?, Counters::get(r)?),
            3 => ShareFact::Replaced(Replaced {
                link: PublicLinkId::get(r)?,
                to: PublicLinkId::get(r)?,
                at: LeaderTime::get(r)?,
            }),
            4 => ShareFact::Name(NameNow {
                name: Slug::get(r)?,
                link: Option::<PublicLinkId>::get(r)?,
            }),
            5 => ShareFact::Request(RequestNow::get(r)?),
            6 => ShareFact::Here(Here {
                row: DropRow::get(r)?,
                sender: Option::<SignatureSet>::get(r)?,
            }),
            7 => ShareFact::Gone(Gone {
                row: DropRow::get(r)?,
                at: LeaderTime::get(r)?,
            }),
            8 => ShareFact::Block(BlockRow {
                link: PublicLinkId::get(r)?,
                is: LinkBlock::get(r)?,
                at: LeaderTime::get(r)?,
            }),
            _ => return Err(CanonError::BadTag("ShareFact")),
        })
    }
}

impl Canon for ShareRowOf {
    fn put(&self, w: &mut Writer) {
        self.account.put(w);
        self.fact.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<ShareRowOf, CanonError> {
        Ok(ShareRowOf {
            account: AccountId::get(r)?,
            fact: ShareFact::get(r)?,
        })
    }
}

// ---- reading many ----

/// Gives each row from `from` on to `each`, in the order of their keys, until it has enough or the account has no more.
///
/// # Errors
///
/// A failed read, a page that does not go on where the one before ended, or what `each` says.
pub fn each_share_row<R, E>(
    r: &R,
    account: &AccountId,
    from: Bound<&ShareRowKey>,
    mut each: impl FnMut(ShareRowOf) -> Result<Further, E>,
) -> Result<(), E>
where
    R: RegistryRead + ?Sized,
    E: From<StoreError>,
{
    let mut last: Option<ShareRowKey> = None;
    loop {
        let from = last.as_ref().map_or(from, Bound::Excluded);
        let page = r.share_rows_page(account, from, EntriesLimit::MAX)?;
        let full = page.len() == EntriesLimit::MAX.get();
        let mut newest: Option<ShareRowKey> = None;
        for row in page {
            let key = row.key();
            let before = newest.as_ref().or(last.as_ref());
            if before.is_some_and(|before| key <= *before) {
                return Err(StoreError::Corrupt("a page of share rows did not advance").into());
            }
            newest = Some(key);
            match each(row)? {
                Further::Yes => {}
                Further::Enough => return Ok(()),
            }
        }
        match newest {
            Some(newest) if full => last = Some(newest),
            Some(_) | None => return Ok(()),
        }
    }
}

/// The hash over all of these rows of an account, or nothing when it has none. An account without a link keeps the digest that it had.
///
/// # Errors
///
/// A failed read.
pub fn share_rows_digest<R: RegistryRead + ?Sized>(
    r: &R,
    account: &AccountId,
) -> Result<Option<[u8; 32]>, StoreError> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(SHARE_ROWS_DOMAIN.as_bytes());
    let mut any = false;
    each_share_row(r, account, Bound::Unbounded, |row| {
        any = true;
        let mut w = Writer::new();
        row.put(&mut w);
        hasher.update(w.as_bytes());
        Ok::<Further, StoreError>(Further::Yes)
    })?;
    Ok(any.then(|| *hasher.finalize().as_bytes()))
}
