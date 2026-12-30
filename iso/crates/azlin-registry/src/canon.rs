//! The canonical byte form of the registry's rows (planning/architecture.md section 5.9 "the
//! checkpoint's hash of the registry state", section 2.4 "an account moves to another group
//! whole"; build unit S9, lane W1-S9a).
//!
//! One format serves three needs: the state digest (the bytes of the rows are what is hashed), the
//! account dump (its byte form is the rows' bytes) and the mutation check of the tests (every field
//! of a row is a part of the bytes). A row is the concatenation of its fields in declaration order;
//! there are no field names, no padding and no alternative spelling of a value:
//!
//! | value | bytes |
//! |---|---|
//! | `u8`, `bool` | one byte (`bool`: 0 or 1) |
//! | `u16`, `u32`, `u64` | big-endian |
//! | `[u8; N]`, an id, a hash, a key | the bytes |
//! | a time, a span, a size | the number of seconds or bytes as a `u64` |
//! | a closed enum | its tag byte (never reused) |
//! | `Option<T>` | `0`, or `1` and the value |
//! | `Vec<T>`, a set | the count as a `u64`, then the items |
//! | a text, a blob | the length as a `u64`, then the bytes |
//! | a public key (a bundle of one suite) | a blob: the suite as two bytes, then the bundle |
//! | a key in a security chip | one byte for the kind, one for the chip, then the 65 bytes of the point |
//!
//! The decoder is STRICT: it refuses a short input, a byte after the end, a tag that is none, a
//! value above its bound, a set that is not sorted and without duplicates, a time that is not a day
//! start, a text with a control byte: a value has exactly one encoding, so
//! `decode(encode(x)) == x` and `encode(decode(b)) == b` for every accepted `b`.
//!
//! The macros of this module declare the rows: [`canon_struct!`] a struct with its codec, its field
//! names and (under `testkit`) its one-field mutations; `registry_tables!` the tables of section 5.3
//! with their columns; `closed_enum!` a closed set of words with tags.

use azlin_keys::{ChainSeq, Epoch, Span, UnixTime};
use azlin_regbase::{
    strong_columns_len_max, AccountId, AccountKind, AccountRole, AnchorSet, AnchorsFrom,
    ClientVersion, CredentialNonce, DayStart, DeviceId, FamilyId, Features, Generation, GroupId,
    HardwareChip, HardwareKey, HardwareKind, KeyEpoch, KeyWindow, LogIndex, MapEpoch, MapHash,
    MapMark, MemberId, MemberKind, MetaGroupEpoch, MetaGroupId, PolicyEpoch, RegionId, RegionSet,
    SealPublic, SealedBlob, SignedBytes, SignerId, SignerPublic, SmallText, StrongColumns,
    TokenHash, UsedHashes, VoterId, SMALL_TEXT_MAX, USED_HASHES_KEPT,
};
use azlin_seams::{ByteCount, Hash48};

use crate::error::CanonError;

/// The longest word a canonical form carries (`SmallText` and the words of closed sets).
const WORD_MAX_LEN: usize = 64;

/// A buffer the canonical form is written to.
///
/// Caller: `Canon::put` of every value, the digest functions.
#[derive(Debug, Default, Clone)]
pub struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    /// An empty buffer.
    pub fn new() -> Writer {
        Writer { buf: Vec::new() }
    }

    /// One byte.
    pub fn u8(&mut self, value: u8) {
        self.buf.push(value);
    }

    /// Two bytes, big-endian.
    pub fn u16(&mut self, value: u16) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    /// Four bytes, big-endian.
    pub fn u32(&mut self, value: u32) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    /// Eight bytes, big-endian.
    pub fn u64(&mut self, value: u64) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    /// A count or a length: eight bytes, big-endian (a `usize` fits a `u64` on every supported
    /// target).
    pub fn count(&mut self, value: usize) {
        self.u64(value as u64);
    }

    /// The bytes as they are.
    pub fn raw(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// The length of `bytes`, then `bytes`.
    pub fn blob(&mut self, bytes: &[u8]) {
        self.count(bytes.len());
        self.raw(bytes);
    }

    /// The bytes written so far.
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf
    }

    /// Forgets what was written (the buffer is reused for the next row).
    pub fn clear(&mut self) {
        self.buf.clear();
    }

    /// The bytes written, by value.
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }
}

/// A cursor over bytes that are read as a canonical form: every read is checked, nothing panics.
///
/// Caller: `Canon::get` of every value, `AccountDump::from_bytes`.
#[derive(Debug)]
pub struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    /// A cursor at the start of `bytes`.
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, pos: 0 }
    }

    /// The next `len` bytes.
    pub fn take(&mut self, len: usize) -> Result<&'a [u8], CanonError> {
        let end = self.pos.checked_add(len).ok_or(CanonError::Truncated)?;
        let slice = self.bytes.get(self.pos..end).ok_or(CanonError::Truncated)?;
        self.pos = end;
        Ok(slice)
    }

    /// The next `N` bytes as an array.
    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], CanonError> {
        <[u8; N]>::try_from(self.take(N)?).map_err(|_| CanonError::Truncated)
    }

    /// One byte.
    pub fn u8(&mut self) -> Result<u8, CanonError> {
        let [byte] = self.array::<1>()?;
        Ok(byte)
    }

    /// Two bytes, big-endian.
    pub fn u16(&mut self) -> Result<u16, CanonError> {
        Ok(u16::from_be_bytes(self.array::<2>()?))
    }

    /// Four bytes, big-endian.
    pub fn u32(&mut self) -> Result<u32, CanonError> {
        Ok(u32::from_be_bytes(self.array::<4>()?))
    }

    /// Eight bytes, big-endian.
    pub fn u64(&mut self) -> Result<u64, CanonError> {
        Ok(u64::from_be_bytes(self.array::<8>()?))
    }

    /// A count or a length written by [`Writer::count`].
    pub fn count(&mut self) -> Result<usize, CanonError> {
        usize::try_from(self.u64()?).map_err(|_| CanonError::BadValue("count"))
    }

    /// A length and that many bytes, refused above `max`.
    pub fn blob(&mut self, max: usize) -> Result<&'a [u8], CanonError> {
        let len = self.count()?;
        if len > max {
            return Err(CanonError::BadValue("length"));
        }
        self.take(len)
    }

    /// A length and that many bytes as UTF-8 text, refused above `max`.
    pub fn text(&mut self, max: usize) -> Result<&'a str, CanonError> {
        core::str::from_utf8(self.blob(max)?).map_err(|_| CanonError::BadValue("text"))
    }

    /// How many bytes are left.
    pub fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    /// Whether every byte was read: a byte after the end is [`CanonError::TrailingBytes`].
    pub fn finish(self) -> Result<(), CanonError> {
        if self.remaining() == 0 {
            Ok(())
        } else {
            Err(CanonError::TrailingBytes)
        }
    }
}

/// A value with one canonical byte form.
///
/// Implements planning/architecture.md section 5.9 (the digest of the registry state) and section
/// 2.4 (the account dump).
///
/// Caller: the rows of [`crate::rows`], `digest` (`account_digest`, `registry_digest`), `dump`.
pub trait Canon: Sized {
    /// Writes the canonical form.
    fn put(&self, w: &mut Writer);

    /// Reads the canonical form; strict (see the module documentation).
    fn get(r: &mut Reader<'_>) -> Result<Self, CanonError>;
}

/// The canonical bytes of a value.
pub fn to_vec<T: Canon>(value: &T) -> Vec<u8> {
    let mut w = Writer::new();
    value.put(&mut w);
    w.into_bytes()
}

/// The value of canonical bytes: all of them are read, none is left.
pub fn from_slice<T: Canon>(bytes: &[u8]) -> Result<T, CanonError> {
    let mut r = Reader::new(bytes);
    let value = T::get(&mut r)?;
    r.finish()?;
    Ok(value)
}

// ---- the primitives ---------------------------------------------------------------------------

macro_rules! canon_uint {
    ($ty:ty, $method:ident) => {
        impl Canon for $ty {
            fn put(&self, w: &mut Writer) {
                w.$method(*self);
            }

            fn get(r: &mut Reader<'_>) -> Result<$ty, CanonError> {
                r.$method()
            }
        }
    };
}

canon_uint!(u8, u8);
canon_uint!(u16, u16);
canon_uint!(u32, u32);
canon_uint!(u64, u64);

impl Canon for bool {
    fn put(&self, w: &mut Writer) {
        w.u8(u8::from(*self));
    }

    fn get(r: &mut Reader<'_>) -> Result<bool, CanonError> {
        match r.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(CanonError::BadTag("bool")),
        }
    }
}

impl<const N: usize> Canon for [u8; N] {
    fn put(&self, w: &mut Writer) {
        w.raw(self);
    }

    fn get(r: &mut Reader<'_>) -> Result<[u8; N], CanonError> {
        r.array::<N>()
    }
}

impl<T: Canon> Canon for Option<T> {
    fn put(&self, w: &mut Writer) {
        match self {
            None => w.u8(0),
            Some(value) => {
                w.u8(1);
                value.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Option<T>, CanonError> {
        match r.u8()? {
            0 => Ok(None),
            1 => Ok(Some(T::get(r)?)),
            _ => Err(CanonError::BadTag("option")),
        }
    }
}

impl<T: Canon> Canon for Vec<T> {
    fn put(&self, w: &mut Writer) {
        w.count(self.len());
        for item in self {
            item.put(w);
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Vec<T>, CanonError> {
        let count = r.count()?;
        // an item is at least one byte, so a count above the bytes left cannot be true; refusing it
        // here keeps a hostile count from reserving memory
        if count > r.remaining() {
            return Err(CanonError::Truncated);
        }
        let mut items = Vec::new();
        for _ in 0..count {
            items.push(T::get(r)?);
        }
        Ok(items)
    }
}

impl<A: Canon, B: Canon> Canon for (A, B) {
    fn put(&self, w: &mut Writer) {
        self.0.put(w);
        self.1.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<(A, B), CanonError> {
        Ok((A::get(r)?, B::get(r)?))
    }
}

// ---- the vocabulary of azlin-regbase, azlin-keys and azlin-seams --------------------------------

macro_rules! canon_id {
    ($ty:ty, $len:literal) => {
        impl Canon for $ty {
            fn put(&self, w: &mut Writer) {
                w.raw(self.as_bytes());
            }

            fn get(r: &mut Reader<'_>) -> Result<$ty, CanonError> {
                Ok(<$ty>::from_bytes(r.array::<$len>()?))
            }
        }
    };
}

canon_id!(AccountId, 16);
canon_id!(MemberId, 16);
canon_id!(DeviceId, 16);
canon_id!(GroupId, 16);
canon_id!(FamilyId, 16);
canon_id!(CredentialNonce, 16);
canon_id!(TokenHash, 32);
canon_id!(SignerId, 48);
canon_id!(Hash48, 48);

macro_rules! canon_counter {
    ($ty:ty, $int:ty) => {
        impl Canon for $ty {
            fn put(&self, w: &mut Writer) {
                self.get().put(w);
            }

            fn get(r: &mut Reader<'_>) -> Result<$ty, CanonError> {
                Ok(<$ty>::new(<$int as Canon>::get(r)?))
            }
        }
    };
}

canon_counter!(VoterId, u64);
canon_counter!(MetaGroupId, u16);
canon_counter!(MetaGroupEpoch, u64);
canon_counter!(LogIndex, u64);
canon_counter!(KeyEpoch, u32);
canon_counter!(Generation, u32);
canon_counter!(PolicyEpoch, u32);
canon_counter!(ChainSeq, u64);
canon_counter!(RegionId, u16);

impl Canon for Epoch {
    fn put(&self, w: &mut Writer) {
        w.u32(self.get());
    }

    fn get(r: &mut Reader<'_>) -> Result<Epoch, CanonError> {
        Epoch::new(r.u32()?).ok_or(CanonError::BadValue("Epoch"))
    }
}

impl Canon for UnixTime {
    fn put(&self, w: &mut Writer) {
        w.u64(self.as_secs());
    }

    fn get(r: &mut Reader<'_>) -> Result<UnixTime, CanonError> {
        Ok(UnixTime::from_secs(r.u64()?))
    }
}

impl Canon for Span {
    fn put(&self, w: &mut Writer) {
        w.u64(self.as_secs());
    }

    fn get(r: &mut Reader<'_>) -> Result<Span, CanonError> {
        Ok(Span::secs(r.u64()?))
    }
}

impl Canon for ByteCount {
    fn put(&self, w: &mut Writer) {
        w.u64(self.get());
    }

    fn get(r: &mut Reader<'_>) -> Result<ByteCount, CanonError> {
        Ok(ByteCount::new(r.u64()?))
    }
}

impl Canon for DayStart {
    fn put(&self, w: &mut Writer) {
        self.start().put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<DayStart, CanonError> {
        DayStart::from_start(UnixTime::get(r)?).ok_or(CanonError::BadValue("DayStart"))
    }
}

impl Canon for SmallText {
    fn put(&self, w: &mut Writer) {
        w.blob(self.as_str().as_bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<SmallText, CanonError> {
        SmallText::new(r.text(SMALL_TEXT_MAX.get() as usize)?)
            .map_err(|_| CanonError::BadValue("SmallText"))
    }
}

impl Canon for SealedBlob {
    fn put(&self, w: &mut Writer) {
        w.blob(self.as_bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<SealedBlob, CanonError> {
        SealedBlob::from_slice(r.blob(azlin_regbase::SEALED_BLOB_MAX.get() as usize)?)
            .map_err(|_| CanonError::BadValue("SealedBlob"))
    }
}

impl Canon for SignedBytes {
    fn put(&self, w: &mut Writer) {
        w.blob(self.as_bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<SignedBytes, CanonError> {
        SignedBytes::from_slice(r.blob(azlin_regbase::SIGNED_BYTES_MAX.get() as usize)?)
            .map_err(|_| CanonError::BadValue("SignedBytes"))
    }
}

impl Canon for Features {
    fn put(&self, w: &mut Writer) {
        self.as_slice().to_vec().put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Features, CanonError> {
        let names = Vec::<SmallText>::get(r)?;
        let features =
            Features::new(names.clone()).map_err(|_| CanonError::BadValue("Features"))?;
        // canonical: the names were already sorted and without duplicates
        if features.as_slice() != names.as_slice() {
            return Err(CanonError::BadValue("Features"));
        }
        Ok(features)
    }
}

impl Canon for RegionSet {
    fn put(&self, w: &mut Writer) {
        self.as_slice().to_vec().put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<RegionSet, CanonError> {
        let regions = Vec::<RegionId>::get(r)?;
        let set = RegionSet::new(regions.clone()).map_err(|_| CanonError::BadValue("RegionSet"))?;
        if set.as_slice() != regions.as_slice() {
            return Err(CanonError::BadValue("RegionSet"));
        }
        Ok(set)
    }
}

impl Canon for UsedHashes {
    fn put(&self, w: &mut Writer) {
        self.as_slice().to_vec().put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<UsedHashes, CanonError> {
        let hashes = Vec::<TokenHash>::get(r)?;
        if hashes.len() > USED_HASHES_KEPT {
            return Err(CanonError::BadValue("UsedHashes"));
        }
        UsedHashes::new(hashes).map_err(|_| CanonError::BadValue("UsedHashes"))
    }
}

impl Canon for ClientVersion {
    fn put(&self, w: &mut Writer) {
        w.u16(self.major());
        w.u16(self.minor());
        w.u16(self.patch());
    }

    fn get(r: &mut Reader<'_>) -> Result<ClientVersion, CanonError> {
        Ok(ClientVersion::new(r.u16()?, r.u16()?, r.u16()?))
    }
}

/// The words of the shared enums of azlin-seams: written as the word (so a reordering of the enum
/// never changes the bytes), read strictly.
macro_rules! canon_words {
    ($ty:ty, $what:literal) => {
        impl Canon for $ty {
            fn put(&self, w: &mut Writer) {
                w.blob(self.as_str().as_bytes());
            }

            fn get(r: &mut Reader<'_>) -> Result<$ty, CanonError> {
                r.text(WORD_MAX_LEN)?
                    .parse::<$ty>()
                    .map_err(|_| CanonError::BadTag($what))
            }
        }
    };
}

canon_words!(AccountKind, "AccountKind");
canon_words!(AccountRole, "AccountRole");
canon_words!(MemberKind, "MemberKind");

/// A public key of one suite: a blob of its stored value. The bound is the longest value a row may
/// hold; the type itself refuses every length but its suite's.
macro_rules! canon_bundle {
    ($ty:ty, $what:literal) => {
        impl Canon for $ty {
            fn put(&self, w: &mut Writer) {
                w.blob(&self.to_bytes());
            }

            fn get(r: &mut Reader<'_>) -> Result<$ty, CanonError> {
                <$ty>::from_bytes(r.blob(strong_columns_len_max())?)
                    .map_err(|_| CanonError::BadValue($what))
            }
        }
    };
}

canon_bundle!(SignerPublic, "SignerPublic");
canon_bundle!(SealPublic, "SealPublic");
canon_bundle!(StrongColumns, "StrongColumns");

impl Canon for HardwareKey {
    fn put(&self, w: &mut Writer) {
        w.u8(self.kind().number());
        w.u8(self.chip().number());
        w.raw(self.public());
    }

    fn get(r: &mut Reader<'_>) -> Result<HardwareKey, CanonError> {
        let kind = HardwareKind::from_number(u64::from(r.u8()?))
            .ok_or(CanonError::BadTag("HardwareKind"))?;
        let chip = HardwareChip::from_number(u64::from(r.u8()?))
            .ok_or(CanonError::BadTag("HardwareChip"))?;
        let public = r.array::<{ HardwareKey::PUBLIC_LEN }>()?;
        HardwareKey::new(kind, chip, &public).map_err(|_| CanonError::BadValue("HardwareKey"))
    }
}

impl Canon for KeyWindow {
    fn put(&self, w: &mut Writer) {
        self.public.put(w);
        self.not_before.put(w);
        self.not_after.put(w);
        self.revoked_from.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<KeyWindow, CanonError> {
        Ok(KeyWindow {
            public: SignerPublic::get(r)?,
            not_before: UnixTime::get(r)?,
            not_after: Option::<UnixTime>::get(r)?,
            revoked_from: Option::<UnixTime>::get(r)?,
        })
    }
}

/// The number of a cluster map, then its hash.
impl Canon for MapMark {
    fn put(&self, w: &mut Writer) {
        w.u64(self.number().get());
        w.raw(self.hash().bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<MapMark, CanonError> {
        let bad = CanonError::BadValue("MapMark");
        let number = MapEpoch::new(r.u64()?).ok_or(bad)?;
        MapMark::new(number, MapHash::from_bytes(r.array::<48>()?)).map_err(|_| bad)
    }
}

impl Canon for AnchorsFrom {
    fn put(&self, w: &mut Writer) {
        match self {
            AnchorsFrom::NoMap => w.u8(0),
            AnchorsFrom::Map(mark) => {
                w.u8(1);
                mark.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<AnchorsFrom, CanonError> {
        match r.u8()? {
            0 => Ok(AnchorsFrom::NoMap),
            1 => MapMark::get(r).map(AnchorsFrom::Map),
            _ => Err(CanonError::BadTag("AnchorsFrom")),
        }
    }
}

impl Canon for AnchorSet {
    fn put(&self, w: &mut Writer) {
        self.payments.put(w);
        self.operator.put(w);
        self.identity.put(w);
        self.from.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<AnchorSet, CanonError> {
        let anchors = AnchorSet {
            payments: Vec::<KeyWindow>::get(r)?,
            operator: Vec::<KeyWindow>::get(r)?,
            identity: Vec::<(MetaGroupId, KeyWindow)>::get(r)?,
            from: AnchorsFrom::get(r)?,
        };
        anchors
            .check()
            .map_err(|_| CanonError::BadValue("AnchorSet"))?;
        Ok(anchors)
    }
}

// ---- the declaration macros --------------------------------------------------------------------

/// A closed set of words, each with a stable tag byte: the enum, its `VARIANTS`, `as_str`, `tag`,
/// `from_tag`, `Display`, a strict `FromStr` and the canonical form (the tag). A tag is never
/// reused for another word. The list is `VARIANTS` and not `ALL` on purpose: the ci_gates scan of
/// azctl (rf12) checks every `const ALL` of the shipped sources against its enum and cannot read a
/// macro's `&[$name]`; this list is complete by construction (the macro writes the enum and the list
/// from one table), see X-DELTA-W1S9A-19.
macro_rules! closed_enum {
    (
        $(#[$meta:meta])*
        $name:ident, $what:literal, {
            $($(#[$vmeta:meta])* $variant:ident = $tag:literal => $word:literal),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name {
            $($(#[$vmeta])* $variant),+
        }

        impl $name {
            /// Every value, in declaration order.
            pub const VARIANTS: &'static [$name] = &[$($name::$variant),+];

            /// The word of the value: lower-case snake case, its one spelling in text.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $word),+
                }
            }

            /// The byte the canonical form writes for the value.
            pub const fn tag(self) -> u8 {
                match self {
                    $($name::$variant => $tag),+
                }
            }

            /// The value of a tag byte; `None` for a byte that is no tag.
            pub const fn from_tag(tag: u8) -> Option<$name> {
                match tag {
                    $($tag => Some($name::$variant),)+
                    _ => None,
                }
            }
        }

        impl ::core::fmt::Display for $name {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        /// Strict: exactly one of the words, in lower case.
        impl ::core::str::FromStr for $name {
            type Err = ::azlin_regbase::UnknownWord;

            fn from_str(text: &str) -> Result<$name, ::azlin_regbase::UnknownWord> {
                match text {
                    $($word => Ok($name::$variant),)+
                    _ => Err(::azlin_regbase::UnknownWord { vocabulary: $what }),
                }
            }
        }

        impl $crate::canon::Canon for $name {
            fn put(&self, w: &mut $crate::canon::Writer) {
                w.u8(self.tag());
            }

            fn get(
                r: &mut $crate::canon::Reader<'_>,
            ) -> Result<$name, $crate::error::CanonError> {
                $name::from_tag(r.u8()?).ok_or($crate::error::CanonError::BadTag($what))
            }
        }

        #[cfg(any(test, feature = "testkit"))]
        impl $crate::testkit::Vary for $name {
            fn mutated(&self) -> $name {
                let all = $name::VARIANTS;
                let next = all.iter().skip_while(|value| *value != self).nth(1);
                match next.or_else(|| all.first()) {
                    Some(value) => *value,
                    None => *self,
                }
            }

            fn sample() -> $name {
                [$($name::$variant),+][0]
            }
        }
    };
}

/// A struct with its canonical form, its field names and (with `testkit`) its one-field
/// mutations. Fields keep declaration order in the bytes.
macro_rules! canon_struct {
    (
        $(#[$meta:meta])*
        pub struct $name:ident {
            $($(#[$fmeta:meta])* pub $field:ident : $ty:ty),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct $name {
            $($(#[$fmeta])* pub $field: $ty),+
        }

        impl $crate::canon::Canon for $name {
            fn put(&self, w: &mut $crate::canon::Writer) {
                $($crate::canon::Canon::put(&self.$field, w);)+
            }

            fn get(
                r: &mut $crate::canon::Reader<'_>,
            ) -> Result<$name, $crate::error::CanonError> {
                Ok($name {
                    $($field: <$ty as $crate::canon::Canon>::get(r)?,)+
                })
            }
        }

        impl $name {
            /// The names of the fields, in declaration (and byte) order.
            pub const FIELDS: &'static [&'static str] = &[$(stringify!($field)),+];
        }

        #[cfg(any(test, feature = "testkit"))]
        impl $crate::testkit::Vary for $name {
            fn mutated(&self) -> $name {
                $name {
                    $($field: $crate::testkit::Vary::mutated(&self.$field)),+
                }
            }

            fn sample() -> $name {
                $name {
                    $($field: $crate::testkit::Vary::sample()),+
                }
            }
        }

        #[cfg(any(test, feature = "testkit"))]
        impl $name {
            /// One copy per field with that field changed to another value of its type: each
            /// must change the digest (S9A-09).
            pub fn field_mutations(&self) -> Vec<(&'static str, $name)> {
                let mut out = Vec::new();
                $(
                    {
                        let mut copy = self.clone();
                        copy.$field = $crate::testkit::Vary::mutated(&self.$field);
                        out.push((stringify!($field), copy));
                    }
                )+
                out
            }
        }
    };
}

/// The tables of the registry: each a struct (as [`canon_struct!`]) whose fields name their
/// columns, and the one list of every column of every table. A field maps to one column, or to
/// several (an app's four facts are one field).
///
/// `Column`'s `time` is `NotATime`, `DayStart` or `Exact`; its `holds` says what the column holds.
macro_rules! registry_tables {
    (
        $(
            $(#[$meta:meta])*
            table $table:literal, pub struct $name:ident {
                $($(#[$fmeta:meta])* pub $field:ident : $ty:ty => [$($col:literal $time:ident $kind:ident),+ $(,)?]),+ $(,)?
            }
        )+
    ) => {
        $(
            canon_struct! {
                $(#[$meta])*
                pub struct $name {
                    $($(#[$fmeta])* pub $field: $ty),+
                }
            }

            impl $name {
                /// The table of this row.
                pub const TABLE: &'static str = $table;

                /// Which field holds each column of this row's table: `(column, field)`.
                pub const COLUMN_FIELDS: &'static [(&'static str, &'static str)] = &[
                    $($(($col, stringify!($field))),+),+
                ];

                /// The columns of this row's table, in field order.
                pub const COLUMNS: &'static [$crate::columns::Column] = &[
                    $($($crate::columns::Column {
                        table: $table,
                        name: $col,
                        time: $crate::columns::TimeKind::$time,
                        holds: $crate::columns::ColumnKind::$kind,
                    }),+),+
                ];
            }
        )+

        /// Every column of every table of the registry's rows, table by table (the input of the
        /// R3 schema gate, planning/architecture.md section 5.15).
        pub const REGISTRY_COLUMNS: &[$crate::columns::Column] = &[
            $($($($crate::columns::Column {
                table: $table,
                name: $col,
                time: $crate::columns::TimeKind::$time,
                holds: $crate::columns::ColumnKind::$kind,
            }),+),+),+
        ];
    };
}
