//! The bytes of an entry, of a head, of the lists beside an entry, and of the note of a device: deterministic CBOR in the forms of
//! `azlin_regbase::written`, so one entry has one form.
//!
//! The number of a field is part of the form. A program reads the form that it knows and nothing else: a field that it does not know makes
//! the whole entry unreadable. A later form gets a number of its own, and an older program says "made by a newer version" to it.

use std::collections::BTreeSet;

use azlin_cbor::{decode, encode, Limits, Value};
use azlin_regbase::written::{case, case_of, fields, group, hash_of_something, parts};
use azlin_regbase::{NotRead, Place, SignatureSet, Written};
use azlin_seams::{AccountId, DeviceId, Hash48};

use crate::body::{Author, Before, Body, FilesRoot, Pack, Sealed, MOST_LISTED, MOST_PACKS};
use crate::check::{NotTaken, Refusal, Unknown};
use crate::guests::{GuestPlace, GuestPlaces, MOST_GUESTS, MOST_PLACES};
use crate::history::{Found, History, Passed};
use crate::kind::{Kind, Losses, PathHash, Row};
use crate::names::{EntryName, EntryNumber, EntryRef, LogPoint, Replaced};
use crate::origins::{Page, MOST_PAGES};
use crate::versions::{ListFault, VersionId, MOST_ROWS, MOST_VERSIONS};
use crate::walk::Remembered;

/// The form of everything that this program writes here. In form 1 a place in a list was a number without a hash, and an entry did not say
/// what it takes away.
const FORM: u64 = 2;

/// The most bytes of an entry. The longest one, with [`MOST_PACKS`] packs and [`MOST_LISTED`] hashes, has about 225,000. A change with as many
/// packs and the longest yes of a passkey has fewer.
pub(crate) const MOST_BYTES: u32 = 256 * 1024;

/// An entry: at most fifteen items for a pack, one for a hash, and some hundred for the rest.
const ENTRY: Limits = Limits {
    max_input: MOST_BYTES,
    max_depth: 6,
    max_items: 2_048,
    max_total_items: 20_480,
    max_text: MOST_BYTES,
};

/// A head: a number, a hash, a name, and the hash of the head before it.
const HEAD: Limits = Limits {
    max_input: 256,
    max_depth: 3,
    max_items: 4,
    max_total_items: 16,
    max_text: 64,
};

/// The note of a device about the last entry that it took, with up to [`MOST_PLACES`] places for each of [`MOST_GUESTS`] accounts. A place
/// takes ten items and at most 100 bytes. An entry that the device has come past takes nine items and less than 150 bytes, and there are
/// never more than 512 of them.
const NOTE: Limits = Limits {
    max_input: 512 * 1024,
    max_depth: 4,
    max_items: (MOST_GUESTS * MOST_PLACES) as u32,
    max_total_items: 49_152,
    max_text: 64,
};

/// A list of rows, a page or a table. A list has at most [`MOST_ROWS`] rows with four items each, a page at most [`MOST_VERSIONS`] entries
/// with fourteen, a table at most [`MOST_PAGES`] pages with five.
const LIST: Limits = Limits {
    max_input: 4 * 1024 * 1024,
    max_depth: 5,
    max_items: 16_384,
    max_total_items: 245_760,
    max_text: 1024 * 1024,
};

// ---- the values ----

fn bytes_of<const N: usize>(value: &Value) -> Result<[u8; N], NotRead> {
    let bytes = value.as_bytes().ok_or(NotRead::OtherKind)?;
    <[u8; N]>::try_from(bytes).map_err(|_| NotRead::OverLimit)
}

fn number(value: &Value) -> Result<u64, NotRead> {
    value.as_uint().ok_or(NotRead::OtherKind)
}

fn list(value: &Value) -> Result<&[Value], NotRead> {
    value.as_array().ok_or(NotRead::OtherKind)
}

fn list_to<T: Written>(items: &[T]) -> Value {
    Value::Array(items.iter().map(Written::to_value).collect())
}

/// A list with at most so many items.
fn list_of<T: Written>(value: &Value, most: usize) -> Result<Vec<T>, NotRead> {
    let items = list(value)?;
    if items.len() > most {
        return Err(NotRead::OverLimit);
    }
    items.iter().map(T::from_value).collect()
}

/// A value that may be missing.
fn setting_to<T: Written>(value: Option<&T>) -> Value {
    match value {
        None => case(1, []),
        Some(value) => case(2, [value.to_value()]),
    }
}

fn setting<T: Written>(value: &Value) -> Result<Option<T>, NotRead> {
    match case_of(value)? {
        (1, rest) => {
            let [] = parts(rest)?;
            Ok(None)
        }
        (2, rest) => {
            let [value] = parts(rest)?;
            T::from_value(value).map(Some)
        }
        _ => Err(NotRead::UnknownCase),
    }
}

impl Written for EntryNumber {
    fn to_value(&self) -> Value {
        Value::Uint(self.get())
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        EntryNumber::new(number(value)?).ok_or(NotRead::OverLimit)
    }
}

impl Written for EntryName {
    fn to_value(&self) -> Value {
        Value::Bytes(self.as_bytes().to_vec())
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        bytes_of(value).map(EntryName::from_bytes)
    }
}

impl Written for Replaced {
    fn to_value(&self) -> Value {
        match self {
            Replaced::Nothing => case(1, []),
            Replaced::Head(hash) => case(2, [hash.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [] = parts(rest)?;
                Ok(Replaced::Nothing)
            }
            (2, rest) => {
                let [hash] = parts(rest)?;
                hash_of_something(hash).map(Replaced::Head)
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for EntryRef {
    fn to_value(&self) -> Value {
        group([
            self.point.number.to_value(),
            self.point.hash.to_value(),
            self.name.to_value(),
            self.replaced.to_value(),
        ])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [number, hash, name, replaced] = fields(value)?;
        Ok(EntryRef {
            point: LogPoint {
                number: Written::from_value(number)?,
                hash: hash_of_something(hash)?,
            },
            name: Written::from_value(name)?,
            replaced: Written::from_value(replaced)?,
        })
    }
}

impl Written for FilesRoot {
    fn to_value(&self) -> Value {
        Value::Bytes(self.as_bytes().to_vec())
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        bytes_of(value).map(FilesRoot::from_bytes)
    }
}

impl Written for Sealed {
    fn to_value(&self) -> Value {
        group([Value::Uint(self.len), self.sum.to_value()])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [len, sum] = fields(value)?;
        Ok(Sealed {
            len: number(len)?,
            sum: Written::from_value(sum)?,
        })
    }
}

impl Written for Pack {
    fn to_value(&self) -> Value {
        group([
            Value::Bytes(self.name.to_vec()),
            self.data.to_value(),
            self.index.to_value(),
        ])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [name, data, index] = fields(value)?;
        Ok(Pack {
            name: bytes_of(name)?,
            data: Written::from_value(data)?,
            index: Written::from_value(index)?,
        })
    }
}

impl Written for Before {
    fn to_value(&self) -> Value {
        match self {
            Before::First => case(1, []),
            Before::After(entry) => case(2, [entry.to_value()]),
            Before::Merged(a, b) => case(3, [a.to_value(), b.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [] = parts(rest)?;
                Ok(Before::First)
            }
            (2, rest) => {
                let [entry] = parts(rest)?;
                Ok(Before::After(Written::from_value(entry)?))
            }
            (3, rest) => {
                let [a, b] = parts(rest)?;
                Ok(Before::Merged(
                    Written::from_value(a)?,
                    Written::from_value(b)?,
                ))
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for Author {
    fn to_value(&self) -> Value {
        group([
            self.home.to_value(),
            self.member.to_value(),
            self.device.to_value(),
            self.signer.to_value(),
        ])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [home, member, device, signer] = fields(value)?;
        Ok(Author {
            home: Written::from_value(home)?,
            member: Written::from_value(member)?,
            device: Written::from_value(device)?,
            signer: Written::from_value(signer)?,
        })
    }
}

impl Written for Losses {
    fn to_value(&self) -> Value {
        group([
            Value::Uint(self.taken),
            Value::Uint(self.of),
            setting_to(self.confirmed.as_ref()),
        ])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [taken, of, confirmed] = fields(value)?;
        Ok(Losses {
            taken: number(taken)?,
            of: number(of)?,
            confirmed: setting(confirmed)?,
        })
    }
}

impl Written for Kind {
    fn to_value(&self) -> Value {
        match self {
            Kind::Change { rows, losses } => case(1, [rows.to_value(), losses.to_value()]),
            Kind::Compaction { origins } => case(2, [origins.to_value()]),
            Kind::Checkpoint {
                start,
                listed,
                origins,
            } => case(3, [start.to_value(), list_to(listed), origins.to_value()]),
            Kind::SetBack { to, losses } => case(4, [to.to_value(), losses.to_value()]),
            Kind::Yes { to, passkey } => case(5, [to.to_value(), setting_to(passkey.as_ref())]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [rows, losses] = parts(rest)?;
                Ok(Kind::Change {
                    rows: Written::from_value(rows)?,
                    losses: Written::from_value(losses)?,
                })
            }
            (2, rest) => {
                let [origins] = parts(rest)?;
                Ok(Kind::Compaction {
                    origins: Written::from_value(origins)?,
                })
            }
            (3, rest) => {
                let [start, listed, origins] = parts(rest)?;
                Ok(Kind::Checkpoint {
                    start: Written::from_value(start)?,
                    listed: list_of(listed, MOST_LISTED)?,
                    origins: Written::from_value(origins)?,
                })
            }
            (4, rest) => {
                let [to, losses] = parts(rest)?;
                Ok(Kind::SetBack {
                    to: Written::from_value(to)?,
                    losses: Written::from_value(losses)?,
                })
            }
            (5, rest) => {
                let [to, passkey] = parts(rest)?;
                Ok(Kind::Yes {
                    to: Written::from_value(to)?,
                    passkey: setting(passkey)?,
                })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for VersionId {
    fn to_value(&self) -> Value {
        self.hash().to_value()
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        Hash48::from_value(value).map(VersionId::from_hash)
    }
}

impl Written for PathHash {
    fn to_value(&self) -> Value {
        self.hash().to_value()
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        Hash48::from_value(value).map(PathHash::from_hash)
    }
}

impl Written for Row {
    fn to_value(&self) -> Value {
        match self {
            Row::New { now } => case(1, [now.to_value()]),
            Row::Changed { was, now } => case(2, [was.to_value(), now.to_value()]),
            Row::Gone { was } => case(3, [was.to_value()]),
            Row::Moved { from, version } => case(4, [from.to_value(), version.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [now] = parts(rest)?;
                Ok(Row::New {
                    now: Written::from_value(now)?,
                })
            }
            (2, rest) => {
                let [was, now] = parts(rest)?;
                Ok(Row::Changed {
                    was: Written::from_value(was)?,
                    now: Written::from_value(now)?,
                })
            }
            (3, rest) => {
                let [was] = parts(rest)?;
                Ok(Row::Gone {
                    was: Written::from_value(was)?,
                })
            }
            (4, rest) => {
                let [from, version] = parts(rest)?;
                Ok(Row::Moved {
                    from: Written::from_value(from)?,
                    version: Written::from_value(version)?,
                })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

/// The signed text: the fields of PROTOCOL "the entry of the files", in the order of their numbers.
impl Written for Body {
    fn to_value(&self) -> Value {
        group([
            self.space.to_value(),
            self.number.to_value(),
            self.before.to_value(),
            self.root.to_value(),
            list_to(&self.added),
            list_to(&self.replaced),
            self.author.to_value(),
            self.position.to_value(),
            self.key_epoch.to_value(),
            self.restore_epoch.to_value(),
            self.made_at.to_value(),
            self.kind.to_value(),
        ])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [space, number, before, root, added, replaced, author, position, key_epoch, restore_epoch, made_at, kind] =
            fields(value)?;
        Ok(Body {
            space: Written::from_value(space)?,
            number: Written::from_value(number)?,
            before: Written::from_value(before)?,
            root: Written::from_value(root)?,
            added: list_of(added, MOST_PACKS)?,
            replaced: list_of(replaced, MOST_PACKS)?,
            author: Written::from_value(author)?,
            position: Written::from_value(position)?,
            key_epoch: Written::from_value(key_epoch)?,
            restore_epoch: Written::from_value(restore_epoch)?,
            made_at: Written::from_value(made_at)?,
            kind: Written::from_value(kind)?,
        })
    }
}

// ---- an entry ----

/// The bytes that are signed; `None` when they are more than [`MOST_BYTES`].
pub(crate) fn write_text(body: &Body) -> Option<Vec<u8>> {
    encode(&body.to_value(), &ENTRY).ok()
}

/// The entry of a signed text; `None` when it is more than [`MOST_BYTES`]. The number of the form stands before the text, so a program reads
/// it although it does not know what is in the text.
pub(crate) fn write_entry(text: &[u8], signatures: &SignatureSet) -> Option<Vec<u8>> {
    let entry = group([
        Value::Uint(FORM),
        Value::Bytes(text.to_vec()),
        signatures.to_value(),
    ]);
    encode(&entry, &ENTRY).ok()
}

/// An entry as it was read: what it says, the bytes that are signed, and the signatures. Nothing in it is checked.
pub(crate) struct RawEntry {
    pub(crate) body: Body,
    pub(crate) text: Vec<u8>,
    pub(crate) signatures: SignatureSet,
}

pub(crate) fn read_entry(bytes: &[u8]) -> Result<RawEntry, NotTaken> {
    let unreadable = |_: NotRead| Unknown::Unreadable;
    let value = decode(bytes, &ENTRY).map_err(|_| Unknown::Unreadable)?;
    // The form comes first: what a newer program writes may have other fields and another kind of signature.
    let first = value.as_map().and_then(|map| map.iter().next());
    match first {
        Some((Value::Uint(1), Value::Uint(FORM))) => {}
        Some((Value::Uint(1), Value::Uint(form))) if *form > FORM => {
            return Err(Unknown::Newer { form: *form }.into());
        }
        Some(_) | None => return Err(Unknown::Unreadable.into()),
    }
    let [_, text, signatures] = fields(&value).map_err(unreadable)?;
    let text = text.as_bytes().ok_or(Unknown::Unreadable)?.to_vec();
    let signatures = signatures.as_bytes().ok_or(Unknown::Unreadable)?;
    let body = decode(&text, &ENTRY).map_err(|_| Unknown::Unreadable)?;
    let body = Body::from_value(&body).map_err(unreadable)?;
    body.sound().map_err(Unknown::Flaw)?;
    let signatures = SignatureSet::from_bytes(signatures).map_err(Refusal::Signatures)?;
    Ok(RawEntry {
        body,
        text,
        signatures,
    })
}

// ---- a head ----

pub(crate) fn write_head_value(entry: &EntryRef) -> Vec<u8> {
    let value = Value::Array(vec![Value::Uint(FORM), entry.to_value()]);
    // A number, a name and two hashes always fit. No reader takes an empty value for a head.
    encode(&value, &HEAD).unwrap_or_default()
}

pub(crate) fn read_head_value(bytes: &[u8]) -> Result<EntryRef, Unknown> {
    let value = decode(bytes, &HEAD).map_err(|_| Unknown::HeadValue)?;
    match value.as_array() {
        Some([Value::Uint(FORM), entry]) => {
            EntryRef::from_value(entry).map_err(|_| Unknown::HeadValue)
        }
        _ => Err(Unknown::HeadValue),
    }
}

// ---- the note of a device ----

fn passed_to(it: &Passed) -> Value {
    let mut parts = vec![Value::Uint(it.rank), it.hash.to_value()];
    if let Some(Found {
        number,
        name,
        replaced,
        stays,
    }) = &it.read
    {
        parts.push(number.to_value());
        parts.push(name.to_value());
        parts.push(replaced.to_value());
        parts.push(Value::Bool(*stays));
    }
    Value::Array(parts)
}

fn passed(value: &Value) -> Result<Passed, NotRead> {
    let (rank, hash, read) = match list(value)? {
        [rank, hash] => (rank, hash, None),
        [rank, hash, of_it, name, replaced, Value::Bool(stays)] => {
            let found = Found {
                number: Written::from_value(of_it)?,
                name: Written::from_value(name)?,
                replaced: Written::from_value(replaced)?,
                stays: *stays,
            };
            (rank, hash, Some(found))
        }
        _ => return Err(NotRead::Fields),
    };
    Ok(Passed {
        rank: number(rank)?,
        hash: Written::from_value(hash)?,
        read,
    })
}

pub(crate) fn write_remembered(last: &Remembered) -> Vec<u8> {
    let guest = |(account, place): (&AccountId, &GuestPlace)| {
        Value::Array(vec![
            account.to_value(),
            place.log.to_value(),
            place.named_by.to_value(),
        ])
    };
    let value = Value::Array(vec![
        Value::Uint(FORM),
        last.entry.to_value(),
        last.author.to_value(),
        last.position.to_value(),
        last.restore_epoch.to_value(),
        Value::Array(last.guests.iter().map(guest).collect()),
        Value::Array(last.history.passed.iter().map(passed_to).collect()),
    ]);
    // The guests are counted when they are added, and the history is thinned out, so this always fits. An empty note is a damaged one for
    // the reader.
    encode(&value, &NOTE).unwrap_or_default()
}

pub(crate) fn read_remembered(bytes: &[u8]) -> Result<Remembered, Unknown> {
    let read = |value: &Value| -> Result<Remembered, NotRead> {
        let [Value::Uint(FORM), entry, by, at, restore_epoch, guests, history] = list(value)?
        else {
            return Err(NotRead::Fields);
        };
        let mut places = GuestPlaces::default();
        for value in list(guests)? {
            let [account, log, named_by] = list(value)? else {
                return Err(NotRead::Fields);
            };
            let place = GuestPlace {
                log: Place::from_value(log)?,
                named_by: Written::from_value(named_by)?,
            };
            places.note(Written::from_value(account)?, place);
        }
        Ok(Remembered {
            entry: Written::from_value(entry)?,
            author: Written::from_value(by)?,
            position: Written::from_value(at)?,
            restore_epoch: Written::from_value(restore_epoch)?,
            guests: places,
            history: History {
                passed: list(history)?
                    .iter()
                    .map(passed)
                    .collect::<Result<_, _>>()?,
            },
        })
    };
    let value = decode(bytes, &NOTE).map_err(|_| Unknown::Note)?;
    read(&value).map_err(|_| Unknown::Note)
}

// ---- the lists beside an entry ----

impl From<NotRead> for ListFault {
    fn from(_: NotRead) -> ListFault {
        ListFault::Unreadable
    }
}

fn write_list(items: Vec<Value>) -> Vec<u8> {
    let value = Value::Array(vec![Value::Uint(FORM), Value::Array(items)]);
    // Rows, versions and pages are counted when the list is made, so this always fits. No reader takes empty bytes for a list.
    encode(&value, &LIST).unwrap_or_default()
}

/// The items that come after the number of the form.
fn read_list(bytes: &[u8]) -> Result<Vec<Value>, ListFault> {
    let Value::Array(mut parts) = decode(bytes, &LIST).map_err(|_| ListFault::Unreadable)? else {
        return Err(ListFault::Unreadable);
    };
    let last = parts.pop();
    match (parts.as_slice(), last) {
        ([Value::Uint(FORM)], Some(Value::Array(items))) => Ok(items),
        ([Value::Uint(form), ..], _) if *form > FORM => Err(ListFault::Newer { form: *form }),
        _ => Err(ListFault::Unreadable),
    }
}

pub(crate) fn write_rows(rows: &[Row]) -> Vec<u8> {
    write_list(rows.iter().map(Written::to_value).collect())
}

/// At most as many as one entry touches, in their order, so one list has one form.
pub(crate) fn read_rows(bytes: &[u8]) -> Result<Vec<Row>, ListFault> {
    let rows = read_list(bytes)?;
    if rows.len() > MOST_ROWS {
        return Err(ListFault::Unreadable);
    }
    let rows: Vec<Row> = rows.iter().map(Row::from_value).collect::<Result<_, _>>()?;
    if !rows.is_sorted() {
        return Err(ListFault::Unreadable);
    }
    Ok(rows)
}

/// The hashes one after the other, in their order.
fn versions_to(versions: &BTreeSet<VersionId>) -> Value {
    let hashes = versions
        .iter()
        .flat_map(|version| version.hash().as_bytes());
    Value::Bytes(hashes.copied().collect())
}

/// At most as many as one entry brings, each once and in their order.
fn versions(value: &Value) -> Result<BTreeSet<VersionId>, NotRead> {
    let (hashes, rest) = value
        .as_bytes()
        .ok_or(NotRead::OtherKind)?
        .as_chunks::<{ Hash48::LEN }>();
    let in_order = hashes.is_sorted_by(|one, next| one < next);
    if !rest.is_empty() || !in_order || hashes.len() > MOST_VERSIONS {
        return Err(NotRead::NotAllowed);
    }
    let version = |hash: &[u8; Hash48::LEN]| VersionId::from_hash(Hash48::from_bytes(*hash));
    Ok(hashes.iter().map(version).collect())
}

pub(crate) fn write_page(page: &Page) -> Vec<u8> {
    let brought = |((entry, device), versions): (&(EntryRef, DeviceId), &BTreeSet<VersionId>)| {
        Value::Array(vec![
            entry.to_value(),
            device.to_value(),
            versions_to(versions),
        ])
    };
    write_list(page.iter().map(brought).collect())
}

pub(crate) fn read_page(bytes: &[u8]) -> Result<Page, ListFault> {
    let mut page = Page::new();
    let mut count: usize = 0;
    for brought in &read_list(bytes)? {
        let [entry, device, brought] = list(brought)? else {
            return Err(ListFault::Unreadable);
        };
        let key = (EntryRef::from_value(entry)?, DeviceId::from_value(device)?);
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

pub(crate) fn write_table(pages: &[Sealed]) -> Vec<u8> {
    write_list(pages.iter().map(Written::to_value).collect())
}

pub(crate) fn read_table(bytes: &[u8]) -> Result<Vec<Sealed>, ListFault> {
    let pages = read_list(bytes)?;
    if pages.len() > MOST_PAGES {
        return Err(ListFault::Unreadable);
    }
    Ok(pages
        .iter()
        .map(Sealed::from_value)
        .collect::<Result<_, _>>()?)
}
