//! The bytes of an entry and of a head: deterministic CBOR (libs/cbor), so one entry has one form.
//!
//! The numbers of the keys are part of the format. A program reads the form that it knows and nothing else: a key that it does not know
//! makes the whole entry unreadable. A later form gets a number of its own, and an older program says "made by a newer version" to it.

use std::collections::BTreeSet;

use azlin_cbor::{decode, encode, IntMap, IntMapBuilder, Limits, Value};
use azlin_regbase::{SignatureSet, SignerId};
use azlin_seams::{
    AccountId, ChainSeq, DeviceId, Epoch, Hash48, MemberId, RestoreEpoch, SpaceId, UnixTime,
};

use crate::body::{
    Author, Before, Body, FilesRoot, Home, Kind, Pack, Position, Sealed, Versions, MOST_LISTED,
    MOST_PACKS,
};
use crate::check::{NotTaken, Refusal, Unknown};
use crate::guests::{GuestPlace, GuestPlaces, MOST_GUESTS, MOST_PLACES};
use crate::history::{Found, History, Passed};
use crate::names::{EntryName, EntryNumber, EntryRef, LogPoint};
use crate::origins::{Page, MOST_PAGES};
use crate::versions::{ListFault, VersionId, MOST_VERSIONS};
use crate::walk::Remembered;

/// The form of an entry, of a list and of a table that this program writes.
const FORM: u64 = 1;

/// The most bytes of an entry. The longest one, with [`MOST_PACKS`] packs and [`MOST_LISTED`] hashes, has about 215,000.
pub(crate) const MOST_BYTES: u32 = 256 * 1024;

/// An entry: at most eight items for a pack, one for a hash, and some fifty for the rest.
const ENTRY: Limits = Limits {
    max_input: MOST_BYTES,
    max_depth: 6,
    max_items: 2_048,
    max_total_items: 16_384,
    max_text: MOST_BYTES,
};

/// A head: a number, a hash and a name.
const HEAD: Limits = Limits {
    max_input: 256,
    max_depth: 3,
    max_items: 4,
    max_total_items: 16,
    max_text: 64,
};

/// The note of a device about the last entry that it took, with up to [`MOST_PLACES`] places for each of [`MOST_GUESTS`] accounts. A place
/// takes four items and at most 36 bytes. An entry that the device has come past takes six items and less than 90 bytes, and there are never
/// more than 512 of them.
const NOTE: Limits = Limits {
    max_input: 256 * 1024,
    max_depth: 4,
    max_items: (MOST_GUESTS * MOST_PLACES) as u32,
    max_total_items: 24_576,
    max_text: 64,
};

/// A list of versions, a page or a table. A page has at most [`MOST_VERSIONS`] entries with seven items each, a table at most
/// [`MOST_PAGES`] pages with three.
const LIST: Limits = Limits {
    max_input: 4 * 1024 * 1024,
    max_depth: 4,
    max_items: 16_384,
    max_total_items: 131_072,
    max_text: 1024 * 1024,
};

/// The keys of an entry: the signed text, and the signatures over it.
mod outer {
    pub const TEXT: u64 = 1;
    pub const SIGNATURES: u64 = 2;
}

/// The keys of the signed text.
mod key {
    pub const FORM: u64 = 1;
    pub const SPACE: u64 = 2;
    pub const NUMBER: u64 = 3;
    pub const BEFORE: u64 = 4;
    pub const ROOT: u64 = 5;
    pub const ADDED: u64 = 6;
    pub const REPLACED: u64 = 7;
    pub const AUTHOR: u64 = 8;
    pub const POSITION: u64 = 9;
    pub const KEY_EPOCH: u64 = 10;
    pub const RESTORE_EPOCH: u64 = 11;
    pub const MADE_AT: u64 = 12;
    pub const KIND: u64 = 13;
}

/// The first number in the list of a kind.
mod kind {
    pub const CHANGE: u64 = 1;
    pub const COMPACTION: u64 = 2;
    pub const CHECKPOINT: u64 = 3;
}

/// The bytes do not have the form of an entry or of a list.
struct Unreadable;

impl From<Unreadable> for Unknown {
    fn from(_: Unreadable) -> Unknown {
        Unknown::Unreadable
    }
}

impl From<Unreadable> for ListFault {
    fn from(_: Unreadable) -> ListFault {
        ListFault::Unreadable
    }
}

type Part<T> = Result<T, Unreadable>;

// ---- writing ----

fn bytes(bytes: &[u8]) -> Value {
    Value::Bytes(bytes.to_vec())
}

fn sealed_to(sealed: &Sealed) -> Value {
    Value::Array(vec![Value::Uint(sealed.len), bytes(sealed.sum.as_bytes())])
}

fn packs_to(packs: &[Pack]) -> Value {
    let pack = |pack: &Pack| {
        Value::Array(vec![
            bytes(&pack.name),
            sealed_to(&pack.data),
            sealed_to(&pack.index),
        ])
    };
    Value::Array(packs.iter().map(pack).collect())
}

fn author_to(author: &Author) -> Value {
    let mut parts = vec![
        bytes(author.member.as_bytes()),
        bytes(author.device.as_bytes()),
        bytes(author.signer.as_bytes()),
    ];
    if let Home::Elsewhere { account, log } = &author.home {
        parts.push(bytes(account.as_bytes()));
        parts.push(Value::Uint(log.get()));
    }
    Value::Array(parts)
}

fn position_to(position: &Position) -> Value {
    Value::Array(vec![
        Value::Uint(position.space_chain.get()),
        Value::Uint(position.team_log.get()),
    ])
}

fn kind_to(kind: &Kind) -> Value {
    Value::Array(match kind {
        Kind::Change(Versions::None) => vec![Value::Uint(kind::CHANGE)],
        Kind::Change(Versions::Listed(list)) => vec![Value::Uint(kind::CHANGE), sealed_to(list)],
        Kind::Compaction { origins } => vec![Value::Uint(kind::COMPACTION), sealed_to(origins)],
        Kind::Checkpoint {
            start,
            listed,
            origins,
        } => vec![
            Value::Uint(kind::CHECKPOINT),
            start.to_value(),
            Value::Array(listed.iter().map(|hash| bytes(hash.as_bytes())).collect()),
            sealed_to(origins),
        ],
    })
}

/// The bytes that are signed; `None` when they are more than [`MOST_BYTES`].
pub(crate) fn write_text(body: &Body) -> Option<Vec<u8>> {
    let before = body.before.entries().map(|entry| entry.to_value());
    let map = IntMapBuilder::new()
        .put(key::FORM, Value::Uint(FORM))
        .put(key::SPACE, bytes(body.space.as_bytes()))
        .put(key::NUMBER, Value::Uint(body.number.get()))
        .put(key::BEFORE, Value::Array(before.collect()))
        .put(key::ROOT, bytes(body.root.as_bytes()))
        .put(key::ADDED, packs_to(&body.added))
        .put(key::REPLACED, packs_to(&body.replaced))
        .put(key::AUTHOR, author_to(&body.author))
        .put(key::POSITION, position_to(&body.position))
        .put(key::KEY_EPOCH, Value::Uint(u64::from(body.key_epoch.get())))
        .put(key::RESTORE_EPOCH, Value::Uint(body.restore_epoch.get()))
        .put(key::MADE_AT, Value::Uint(body.made_at.as_secs()))
        .put(key::KIND, kind_to(&body.kind));
    encode(&map.build().ok()?, &ENTRY).ok()
}

/// The entry of a signed text; `None` when it is more than [`MOST_BYTES`].
pub(crate) fn write_entry(text: &[u8], signatures: &SignatureSet) -> Option<Vec<u8>> {
    let map = IntMapBuilder::new()
        .put(outer::TEXT, bytes(text))
        .put(outer::SIGNATURES, bytes(signatures.as_bytes()));
    encode(&map.build().ok()?, &ENTRY).ok()
}

pub(crate) fn write_head_value(entry: &EntryRef) -> Vec<u8> {
    let value = Value::Array(vec![Value::Uint(FORM), entry.to_value()]);
    // A number, a hash and a name always fit. No reader takes an empty value for a head.
    encode(&value, &HEAD).unwrap_or_default()
}

fn passed_to(it: &Passed) -> Value {
    let mut parts = vec![Value::Uint(it.rank), bytes(it.hash.as_bytes())];
    if let Some(Found {
        number,
        name,
        stays,
    }) = &it.read
    {
        parts.push(Value::Uint(number.get()));
        parts.push(bytes(name.as_bytes()));
        parts.push(Value::Bool(*stays));
    }
    Value::Array(parts)
}

pub(crate) fn write_remembered(last: &Remembered) -> Vec<u8> {
    let guest = |(account, place): (&AccountId, &GuestPlace)| {
        Value::Array(vec![
            bytes(account.as_bytes()),
            Value::Uint(place.log.get()),
            Value::Uint(place.named_by.get()),
        ])
    };
    let value = Value::Array(vec![
        Value::Uint(FORM),
        last.entry.to_value(),
        author_to(&last.author),
        position_to(&last.position),
        Value::Uint(last.restore_epoch.get()),
        Value::Array(last.guests.iter().map(guest).collect()),
        Value::Array(last.history.passed.iter().map(passed_to).collect()),
    ]);
    // The guests are counted when they are added, and the history is thinned out, so this always fits. An empty note is a damaged one for
    // the reader.
    encode(&value, &NOTE).unwrap_or_default()
}

/// The hashes one after the other, in their order.
fn versions_to(versions: &BTreeSet<VersionId>) -> Value {
    let hashes = versions
        .iter()
        .flat_map(|version| version.hash().as_bytes());
    Value::Bytes(hashes.copied().collect())
}

pub(crate) fn write_versions(versions: &BTreeSet<VersionId>) -> Vec<u8> {
    let value = Value::Array(vec![Value::Uint(FORM), versions_to(versions)]);
    // The versions are counted when the list is made, so this always fits. No reader takes empty bytes for a list.
    encode(&value, &LIST).unwrap_or_default()
}

pub(crate) fn write_page(page: &Page) -> Vec<u8> {
    let brought = |((entry, device), versions): (&(EntryRef, DeviceId), &BTreeSet<VersionId>)| {
        Value::Array(vec![
            entry.to_value(),
            bytes(device.as_bytes()),
            versions_to(versions),
        ])
    };
    let entries = Value::Array(page.iter().map(brought).collect());
    // A page is closed before it has more versions than fit. No reader takes empty bytes for a page.
    encode(&Value::Array(vec![Value::Uint(FORM), entries]), &LIST).unwrap_or_default()
}

pub(crate) fn write_table(pages: &[Sealed]) -> Vec<u8> {
    let pages = Value::Array(pages.iter().map(sealed_to).collect());
    // The pages are counted before. No reader takes empty bytes for a table.
    encode(&Value::Array(vec![Value::Uint(FORM), pages]), &LIST).unwrap_or_default()
}

// ---- reading ----

fn list(value: &Value) -> Part<&[Value]> {
    value.as_array().ok_or(Unreadable)
}

fn number(value: &Value) -> Part<u64> {
    value.as_uint().ok_or(Unreadable)
}

fn exactly<const N: usize>(value: &Value) -> Part<[u8; N]> {
    let bytes = value.as_bytes().ok_or(Unreadable)?;
    <[u8; N]>::try_from(bytes).map_err(|_| Unreadable)
}

fn hash(value: &Value) -> Part<Hash48> {
    exactly(value).map(Hash48::from_bytes)
}

fn epoch(number: u64) -> Part<Epoch> {
    let number = u32::try_from(number).map_err(|_| Unreadable)?;
    Epoch::new(number).ok_or(Unreadable)
}

fn entry_ref(value: &Value) -> Part<EntryRef> {
    let [at, sum, name] = list(value)? else {
        return Err(Unreadable);
    };
    Ok(EntryRef {
        point: LogPoint {
            number: EntryNumber::new(number(at)?).ok_or(Unreadable)?,
            hash: hash(sum)?,
        },
        name: EntryName::from_bytes(exactly(name)?),
    })
}

fn sealed(value: &Value) -> Part<Sealed> {
    let [len, sum] = list(value)? else {
        return Err(Unreadable);
    };
    Ok(Sealed {
        len: number(len)?,
        sum: hash(sum)?,
    })
}

fn packs(value: &Value) -> Part<Vec<Pack>> {
    let packs = list(value)?;
    if packs.len() > MOST_PACKS {
        return Err(Unreadable);
    }
    let pack = |value: &Value| {
        let [name, data, index] = list(value)? else {
            return Err(Unreadable);
        };
        Ok(Pack {
            name: exactly(name)?,
            data: sealed(data)?,
            index: sealed(index)?,
        })
    };
    packs.iter().map(pack).collect()
}

fn before(value: &Value) -> Part<Before> {
    match list(value)? {
        [] => Ok(Before::First),
        [one] => Ok(Before::After(entry_ref(one)?)),
        [a, b] => Ok(Before::Merged(entry_ref(a)?, entry_ref(b)?)),
        _ => Err(Unreadable),
    }
}

fn author(value: &Value) -> Part<Author> {
    let (member, device, signer, home) = match list(value)? {
        [member, device, signer] => (member, device, signer, Home::Here),
        [member, device, signer, account, log] => {
            let home = Home::Elsewhere {
                account: AccountId::from_bytes(exactly(account)?),
                log: ChainSeq::new(number(log)?),
            };
            (member, device, signer, home)
        }
        _ => return Err(Unreadable),
    };
    Ok(Author {
        home,
        member: MemberId::from_bytes(exactly(member)?),
        device: DeviceId::from_bytes(exactly(device)?),
        signer: SignerId::from_bytes(exactly(signer)?),
    })
}

fn position(value: &Value) -> Part<Position> {
    let [space_chain, team_log] = list(value)? else {
        return Err(Unreadable);
    };
    Ok(Position {
        space_chain: ChainSeq::new(number(space_chain)?),
        team_log: ChainSeq::new(number(team_log)?),
    })
}

fn kind(value: &Value) -> Part<Kind> {
    let (what, rest) = list(value)?.split_first().ok_or(Unreadable)?;
    match (number(what)?, rest) {
        (kind::CHANGE, []) => Ok(Kind::Change(Versions::None)),
        (kind::CHANGE, [versions]) => Ok(Kind::Change(Versions::Listed(sealed(versions)?))),
        (kind::COMPACTION, [origins]) => Ok(Kind::Compaction {
            origins: sealed(origins)?,
        }),
        (kind::CHECKPOINT, [start, listed, origins]) => {
            let listed = list(listed)?;
            if listed.len() > MOST_LISTED {
                return Err(Unreadable);
            }
            Ok(Kind::Checkpoint {
                start: entry_ref(start)?,
                listed: listed.iter().map(hash).collect::<Part<_>>()?,
                origins: sealed(origins)?,
            })
        }
        _ => Err(Unreadable),
    }
}

/// The values of the keys of one map, and nothing beside them.
struct Fields<'a>(IntMap<'a>);

impl<'a> Fields<'a> {
    fn of(value: &'a Value) -> Part<Fields<'a>> {
        IntMap::new(value).map(Fields).map_err(|_| Unreadable)
    }

    fn get(&mut self, key: u64) -> Part<&'a Value> {
        self.0.req_value(key).map_err(|_| Unreadable)
    }

    fn end(self) -> Part<()> {
        let no_list = self.0.crit_keys().map_err(|_| Unreadable)?.is_empty();
        let nothing_else = self.0.finish().map_err(|_| Unreadable)?.is_empty();
        if no_list && nothing_else {
            Ok(())
        } else {
            Err(Unreadable)
        }
    }
}

/// An entry as it was read: what it says, the bytes that are signed, and the signatures. Nothing in it is checked.
pub(crate) struct RawEntry {
    pub(crate) body: Body,
    pub(crate) text: Vec<u8>,
    pub(crate) signatures: SignatureSet,
}

pub(crate) fn read_entry(bytes: &[u8]) -> Result<RawEntry, NotTaken> {
    let (text, signatures) = parts(bytes).map_err(Unknown::from)?;
    // The form comes first: what a newer program writes may have other keys and another kind of signature.
    let value = decode(&text, &ENTRY).map_err(|_| Unknown::Unreadable)?;
    let mut fields = Fields::of(&value).map_err(Unknown::from)?;
    let form = fields
        .get(key::FORM)
        .and_then(number)
        .map_err(Unknown::from)?;
    if form != FORM {
        return Err(Unknown::Newer { form }.into());
    }
    let body = read_body(fields).map_err(Unknown::from)?;
    body.sound().map_err(Unknown::Flaw)?;
    let signatures = SignatureSet::from_bytes(&signatures).map_err(Refusal::Signatures)?;
    Ok(RawEntry {
        body,
        text,
        signatures,
    })
}

fn parts(bytes: &[u8]) -> Part<(Vec<u8>, Vec<u8>)> {
    let value = decode(bytes, &ENTRY).map_err(|_| Unreadable)?;
    let mut fields = Fields::of(&value)?;
    let part = |value: &Value| Ok(value.as_bytes().ok_or(Unreadable)?.to_vec());
    let text = part(fields.get(outer::TEXT)?)?;
    let signatures = part(fields.get(outer::SIGNATURES)?)?;
    fields.end()?;
    Ok((text, signatures))
}

fn read_body(mut fields: Fields<'_>) -> Part<Body> {
    let body = Body {
        space: SpaceId::from_bytes(exactly(fields.get(key::SPACE)?)?),
        number: EntryNumber::new(number(fields.get(key::NUMBER)?)?).ok_or(Unreadable)?,
        before: before(fields.get(key::BEFORE)?)?,
        root: FilesRoot::from_bytes(exactly(fields.get(key::ROOT)?)?),
        added: packs(fields.get(key::ADDED)?)?,
        replaced: packs(fields.get(key::REPLACED)?)?,
        author: author(fields.get(key::AUTHOR)?)?,
        position: position(fields.get(key::POSITION)?)?,
        key_epoch: epoch(number(fields.get(key::KEY_EPOCH)?)?)?,
        restore_epoch: RestoreEpoch::new(number(fields.get(key::RESTORE_EPOCH)?)?),
        made_at: UnixTime::from_secs(number(fields.get(key::MADE_AT)?)?),
        kind: kind(fields.get(key::KIND)?)?,
    };
    fields.end()?;
    Ok(body)
}

pub(crate) fn read_head_value(bytes: &[u8]) -> Result<EntryRef, Unknown> {
    let value = decode(bytes, &HEAD).map_err(|_| Unknown::HeadValue)?;
    match value.as_array() {
        Some([Value::Uint(FORM), entry]) => entry_ref(entry).map_err(|_| Unknown::HeadValue),
        _ => Err(Unknown::HeadValue),
    }
}

fn passed(value: &Value) -> Part<Passed> {
    let (rank, hash, read) = match list(value)? {
        [rank, hash] => (rank, hash, None),
        [rank, hash, of_it, name, Value::Bool(stays)] => {
            let found = Found {
                number: EntryNumber::new(number(of_it)?).ok_or(Unreadable)?,
                name: EntryName::from_bytes(exactly(name)?),
                stays: *stays,
            };
            (rank, hash, Some(found))
        }
        _ => return Err(Unreadable),
    };
    Ok(Passed {
        rank: number(rank)?,
        hash: Hash48::from_bytes(exactly(hash)?),
        read,
    })
}

pub(crate) fn read_remembered(bytes: &[u8]) -> Result<Remembered, Unknown> {
    let read = |bytes: &[u8]| -> Part<Remembered> {
        let value = decode(bytes, &NOTE).map_err(|_| Unreadable)?;
        let [Value::Uint(FORM), entry, by, at, restore_epoch, guests, history] = list(&value)?
        else {
            return Err(Unreadable);
        };
        let mut places = GuestPlaces::default();
        for value in list(guests)? {
            let [account, log, named_by] = list(value)? else {
                return Err(Unreadable);
            };
            let place = GuestPlace {
                log: ChainSeq::new(number(log)?),
                named_by: EntryNumber::new(number(named_by)?).ok_or(Unreadable)?,
            };
            places.note(AccountId::from_bytes(exactly(account)?), place);
        }
        Ok(Remembered {
            entry: entry_ref(entry)?,
            author: author(by)?,
            position: position(at)?,
            restore_epoch: RestoreEpoch::new(number(restore_epoch)?),
            guests: places,
            history: History {
                passed: list(history)?.iter().map(passed).collect::<Part<_>>()?,
            },
        })
    };
    read(bytes).map_err(|_| Unknown::Note)
}

/// The one part of a list, a page or a table that comes after the number of its form.
fn read_list(bytes: &[u8]) -> Result<Value, ListFault> {
    let Value::Array(mut parts) = decode(bytes, &LIST).map_err(|_| Unreadable)? else {
        return Err(ListFault::Unreadable);
    };
    let last = parts.pop();
    match (parts.as_slice(), last) {
        ([Value::Uint(FORM)], Some(last)) => Ok(last),
        ([Value::Uint(form), ..], _) if *form != FORM => Err(ListFault::Newer { form: *form }),
        _ => Err(ListFault::Unreadable),
    }
}

/// At most as many as one entry brings, each once and in their order, so one list has one form.
fn versions(value: &Value) -> Part<BTreeSet<VersionId>> {
    let (hashes, rest) = value
        .as_bytes()
        .ok_or(Unreadable)?
        .as_chunks::<{ Hash48::LEN }>();
    let in_order = hashes.is_sorted_by(|one, next| one < next);
    if !rest.is_empty() || !in_order || hashes.len() > MOST_VERSIONS {
        return Err(Unreadable);
    }
    let version = |hash: &[u8; Hash48::LEN]| VersionId::from_hash(Hash48::from_bytes(*hash));
    Ok(hashes.iter().map(version).collect())
}

pub(crate) fn read_versions(bytes: &[u8]) -> Result<BTreeSet<VersionId>, ListFault> {
    Ok(versions(&read_list(bytes)?)?)
}

pub(crate) fn read_page(bytes: &[u8]) -> Result<Page, ListFault> {
    let value = read_list(bytes)?;
    let mut page = Page::new();
    let mut count: usize = 0;
    for brought in list(&value)? {
        let [entry, device, brought] = list(brought)? else {
            return Err(ListFault::Unreadable);
        };
        let key = (entry_ref(entry)?, DeviceId::from_bytes(exactly(device)?));
        let brought = versions(brought)?;
        count = count.saturating_add(brought.len());
        let in_order = page.last_key_value().is_none_or(|(last, _)| *last < key);
        if brought.is_empty() || !in_order || count > MOST_VERSIONS {
            return Err(ListFault::Unreadable);
        }
        page.insert(key, brought);
    }
    if page.is_empty() {
        return Err(ListFault::Unreadable);
    }
    Ok(page)
}

pub(crate) fn read_table(bytes: &[u8]) -> Result<Vec<Sealed>, ListFault> {
    let value = read_list(bytes)?;
    let pages = list(&value)?;
    if pages.len() > MOST_PAGES {
        return Err(ListFault::Unreadable);
    }
    Ok(pages.iter().map(sealed).collect::<Part<_>>()?)
}
