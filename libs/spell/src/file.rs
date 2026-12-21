//! The compiled file: one block of bytes a dictionary is read from without a copy of its words.
//!
//! ```text
//! 0   8   "AZSPELL\0"
//! 8   2   version of the layout (little endian, as every number here)
//! 10  2   number of the hash algorithm (azlin-crypto's registry)
//! 12  48  digest of everything behind byte 64
//! 60  4   length of everything behind byte 64
//! 64      six sections, each named by an offset and a length: meta, pool, slots, sets, flags, tables
//! ```
//!
//! The pool holds one record for each word: its length, how many entries have it, its bytes, a flag set for each entry. The slots are an
//! open hash table over the pool: 26 bits of place, 6 bits of the word's hash, so a word that is not there costs one look as a rule.
//!
//! The digest finds a damaged file. It proves nothing about who made it, so no number in the file is trusted: every read is checked, and
//! a wrong place is "no such word", never a panic.

use azul_crypto::{
    hash::{hash, HashAlg, HashRole},
    ids::AlgId,
};

use crate::{
    aff::{Place, Side},
    error::SpellError,
    hash::hash64,
    limits,
};

const MAGIC: &[u8; 8] = b"AZSPELL\0";
/// The layout this build writes and reads.
pub(crate) const VERSION: u16 = 1;
const HEADER: usize = 64;
const DIGEST: usize = 48;
const SECTIONS: usize = 6;
/// Slots looked at for one word.
pub(crate) const MAX_PROBE: usize = 256;
const EMPTY: u32 = u32::MAX;
const PLACE_BITS: u32 = 26;
const PLACE_MASK: u32 = (1 << PLACE_BITS) - 1;

/// What a flag set says at once.
pub(crate) mod mask {
    pub(crate) const FORBIDDEN: u16 = 1;
    pub(crate) const COMPOUND: u16 = 1 << 1;
    pub(crate) const BEGIN: u16 = 1 << 2;
    pub(crate) const MIDDLE: u16 = 1 << 3;
    pub(crate) const END: u16 = 1 << 4;
    pub(crate) const ONLY_IN_COMPOUND: u16 = 1 << 5;
    pub(crate) const PERMIT: u16 = 1 << 6;
    pub(crate) const NO_COMPOUND: u16 = 1 << 7;
    pub(crate) const NEED_AFFIX: u16 = 1 << 8;
    pub(crate) const KEEP_CASE: u16 = 1 << 9;
    pub(crate) const NO_SUGGEST: u16 = 1 << 10;
    pub(crate) const CIRCUMFIX: u16 = 1 << 11;
    pub(crate) const FORCE_CAPITAL: u16 = 1 << 12;
    /// Not a flag of the file: the form of a word like `iPhone` that only a text in capitals may use.
    pub(crate) const CAPITALS_ONLY: u16 = 1 << 13;
}

/// A flag set by its number; 0 is the empty one.
pub(crate) type SetId = u16;

/// What the file says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Meta {
    /// `de_DE`, `en_US`.
    pub lang: String,
    /// The version of the dictionary as its catalog entry names it.
    pub version: String,
    /// The digests of the two files it was made of (`number:hex`).
    pub aff_digest: String,
    pub dic_digest: String,
    /// Different words of the word list.
    pub words: u32,
}

/// An affix as the file holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AffixRow {
    pub side: Side,
    pub flag: u16,
    pub cross: bool,
    pub strip: String,
    pub add: String,
    pub condition: Vec<Place>,
    pub set: SetId,
}

/// Everything of the `.aff` file the check and the suggestions need.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Tables {
    pub affixes: Vec<AffixRow>,
    pub rep: Vec<(String, String)>,
    pub map: Vec<Vec<String>>,
    pub iconv: Vec<(String, String)>,
    pub oconv: Vec<(String, String)>,
    pub breaks: Vec<String>,
    /// Flag and how often: 0 once, 1 at most once, 2 any number.
    pub compound_rules: Vec<Vec<(u16, u8)>>,
    pub compound_patterns: Vec<(String, String)>,
    pub try_letters: String,
    pub key_rows: Vec<String>,
    pub compound_min: u16,
    /// 0: no maximum of its own.
    pub compound_word_max: u16,
    pub options: u16,
}

pub(crate) mod option {
    pub(crate) const CHECK_DUP: u16 = 1;
    pub(crate) const CHECK_REP: u16 = 1 << 1;
    pub(crate) const CHECK_CASE: u16 = 1 << 2;
    pub(crate) const CHECK_TRIPLE: u16 = 1 << 3;
    pub(crate) const SHARP_S: u16 = 1 << 4;
    pub(crate) const FULL_STRIP: u16 = 1 << 5;
    /// Some word or affix has a flag that allows compounds.
    pub(crate) const COMPOUNDS: u16 = 1 << 6;
}

#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, n: u8) {
        self.0.push(n);
    }
    fn u16(&mut self, n: u16) {
        self.0.extend_from_slice(&n.to_le_bytes());
    }
    fn u32(&mut self, n: u32) {
        self.0.extend_from_slice(&n.to_le_bytes());
    }
    fn len(&mut self, n: usize) {
        self.u32(u32::try_from(n).unwrap_or(u32::MAX));
    }
    fn text(&mut self, text: &str) {
        self.len(text.len());
        self.0.extend_from_slice(text.as_bytes());
    }
    fn pairs(&mut self, list: &[(String, String)]) {
        self.len(list.len());
        for (a, b) in list {
            self.text(a);
            self.text(b);
        }
    }
    fn texts(&mut self, list: &[String]) {
        self.len(list.len());
        for t in list {
            self.text(t);
        }
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    /// A count of things of at least `least` bytes each: never more than the bytes that are left can hold, and never past `max`.
    fn count(&mut self, max: usize, least: usize) -> Option<usize> {
        let n = usize::try_from(self.u32()?).ok()?;
        (n <= max && n <= self.0.len() / least.max(1)).then_some(n)
    }
    fn text(&mut self) -> Option<String> {
        let n = self.count(limits::AFF_BYTES, 1)?;
        Some(std::str::from_utf8(self.take(n)?).ok()?.to_string())
    }
    fn letter(&mut self) -> Option<char> {
        char::from_u32(self.u32()?)
    }
    fn list<T>(&mut self, max: usize, least: usize, mut one: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let n = self.count(max, least)?;
        let mut out = Vec::with_capacity(n.min(4_096));
        for _ in 0..n {
            out.push(one(self)?);
        }
        Some(out)
    }
    fn pairs(&mut self) -> Option<Vec<(String, String)>> {
        self.list(limits::TABLE_ROWS, 8, |r| Some((r.text()?, r.text()?)))
    }
}

fn write_affix(w: &mut Writer, a: &AffixRow) {
    w.u8(u8::from(a.side == Side::Suffix));
    w.u8(u8::from(a.cross));
    w.u16(a.flag);
    w.u16(a.set);
    w.text(&a.strip);
    w.text(&a.add);
    w.len(a.condition.len());
    for place in &a.condition {
        let (kind, letters): (u8, &[char]) = match place {
            Place::Any => (0, &[]),
            Place::One(c) => (1, std::slice::from_ref(c)),
            Place::In(set) => (2, set),
            Place::NotIn(set) => (3, set),
        };
        w.u8(kind);
        w.len(letters.len());
        for c in letters {
            w.u32(u32::from(*c));
        }
    }
}

fn read_affix(r: &mut Reader<'_>) -> Option<AffixRow> {
    let side = if r.u8()? == 1 { Side::Suffix } else { Side::Prefix };
    let cross = r.u8()? == 1;
    let flag = r.u16()?;
    let set = r.u16()?;
    let (strip, add) = (r.text()?, r.text()?);
    let condition = r.list(limits::CONDITION_PLACES, 5, |r| {
        let kind = r.u8()?;
        let letters = r.list(limits::CONDITION_LETTERS + 1, 4, Reader::letter)?;
        match kind {
            0 => Some(Place::Any),
            1 => letters.first().map(|c| Place::One(*c)),
            2 => Some(Place::In(letters)),
            3 => Some(Place::NotIn(letters)),
            _ => None,
        }
    })?;
    Some(AffixRow { side, flag, cross, strip, add, condition, set })
}

impl Tables {
    fn write(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.u16(self.options);
        w.u16(self.compound_min);
        w.u16(self.compound_word_max);
        w.len(self.affixes.len());
        for a in &self.affixes {
            write_affix(&mut w, a);
        }
        w.pairs(&self.rep);
        w.len(self.map.len());
        for group in &self.map {
            w.texts(group);
        }
        w.pairs(&self.iconv);
        w.pairs(&self.oconv);
        w.texts(&self.breaks);
        w.len(self.compound_rules.len());
        for rule in &self.compound_rules {
            w.len(rule.len());
            for (flag, times) in rule {
                w.u16(*flag);
                w.u8(*times);
            }
        }
        w.pairs(&self.compound_patterns);
        w.text(&self.try_letters);
        w.texts(&self.key_rows);
        w.0
    }

    fn read(bytes: &[u8]) -> Option<Tables> {
        let mut r = Reader(bytes);
        Some(Tables {
            options: r.u16()?,
            compound_min: r.u16()?.max(1),
            compound_word_max: r.u16()?,
            affixes: r.list(limits::AFFIX_RULES, 18, read_affix)?,
            rep: r.pairs()?,
            map: r.list(limits::TABLE_ROWS, 4, |r| r.list(limits::MAP_MEMBERS, 4, Reader::text))?,
            iconv: r.pairs()?,
            oconv: r.pairs()?,
            breaks: r.list(limits::PATTERNS + 3, 4, Reader::text)?,
            compound_rules: r.list(limits::PATTERNS, 4, |r| {
                r.list(limits::RULE_ELEMENTS, 3, |r| Some((r.u16()?, r.u8()?)))
            })?,
            compound_patterns: r.pairs()?,
            try_letters: r.text()?,
            key_rows: r.list(limits::PATTERNS, 4, Reader::text)?,
        })
    }
}

/// A flag set as it is written.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub(crate) struct FlagSet {
    pub mask: u16,
    /// Sorted.
    pub flags: Vec<u16>,
}

/// Everything a compiled file is written from. `words` is sorted and has no word twice.
pub(crate) struct Parts {
    pub meta: Meta,
    pub words: Vec<(String, Vec<SetId>)>,
    pub sets: Vec<FlagSet>,
    pub tables: Tables,
}

fn slot_of(place: usize, h: u64) -> Option<u32> {
    let place = u32::try_from(place).ok()?;
    (place < PLACE_MASK).then_some((tag_of(h) << PLACE_BITS) | place)
}

fn tag_of(h: u64) -> u32 {
    (h >> 58) as u32
}

/// The slots of the words at `places`, or `None` when some word is too far from its first slot.
fn slots(pool: &[u8], places: &[usize], seed: u64) -> Option<Vec<u32>> {
    let size = (places.len().max(8) * 2).next_power_of_two();
    let mut out = vec![EMPTY; size];
    for place in places {
        let len = usize::from(*pool.get(*place)?);
        let word = pool.get(place + 2..place + 2 + len)?;
        let h = hash64(seed, word);
        let mut at = h as usize & (size - 1);
        let mut left = MAX_PROBE;
        while *out.get(at)? != EMPTY {
            at = (at + 1) & (size - 1);
            left = left.checked_sub(1).filter(|l| *l > 0)?;
        }
        *out.get_mut(at)? = slot_of(*place, h)?;
    }
    Some(out)
}

/// The bytes of a compiled file.
pub(crate) fn write(parts: &Parts) -> Result<Vec<u8>, SpellError> {
    let mut pool: Vec<u8> = Vec::new();
    let mut places = Vec::with_capacity(parts.words.len());
    for (word, sets) in &parts.words {
        let (Ok(len), Ok(n)) = (u8::try_from(word.len()), u8::try_from(sets.len())) else {
            return Err(SpellError::TooMany { what: "entries of one word", max: limits::HOMONYMS });
        };
        places.push(pool.len());
        pool.push(len);
        pool.push(n);
        pool.extend_from_slice(word.as_bytes());
        for set in sets {
            pool.extend_from_slice(&set.to_le_bytes());
        }
    }
    if pool.len() >= PLACE_MASK as usize {
        return Err(SpellError::TooLarge { what: "word list", max: PLACE_MASK as usize });
    }
    let (seed, slots) = (0..8u64)
        .find_map(|seed| Some((seed, slots(&pool, &places, seed)?)))
        .ok_or(SpellError::Unsupported("a word list made to be slow"))?;

    let mut meta = Writer::default();
    meta.u32(seed as u32);
    meta.u32(parts.meta.words);
    for text in [&parts.meta.lang, &parts.meta.version, &parts.meta.aff_digest, &parts.meta.dic_digest] {
        meta.text(text);
    }
    let mut slot_bytes = Writer::default();
    slots.iter().for_each(|s| slot_bytes.u32(*s));
    let (mut set_bytes, mut flag_bytes) = (Writer::default(), Writer::default());
    let mut start = 0usize;
    for set in &parts.sets {
        set_bytes.len(start);
        set_bytes.u16(u16::try_from(set.flags.len()).unwrap_or(u16::MAX));
        set_bytes.u16(set.mask);
        set.flags.iter().for_each(|f| flag_bytes.u16(*f));
        start += set.flags.len();
    }
    let sections = [meta.0, pool, slot_bytes.0, set_bytes.0, flag_bytes.0, parts.tables.write()];
    let mut body = Writer::default();
    let mut at = SECTIONS * 8;
    for s in &sections {
        body.len(at);
        body.len(s.len());
        at += s.len();
    }
    for s in &sections {
        body.0.extend_from_slice(s);
    }
    if body.0.len() + HEADER > limits::COMPILED_BYTES {
        return Err(SpellError::TooLarge { what: "compiled dictionary", max: limits::COMPILED_BYTES });
    }
    let alg = HashRole::Content.alg();
    let digest = hash(alg, &body.0);
    if digest.bytes.len() != DIGEST {
        return Err(SpellError::Unsupported("a digest of another length in the compiled file"));
    }
    let mut out = Writer(Vec::with_capacity(HEADER + body.0.len()));
    out.0.extend_from_slice(MAGIC);
    out.u16(VERSION);
    out.u16(alg.id().0);
    out.0.extend_from_slice(&digest.bytes);
    out.len(body.0.len());
    out.0.extend_from_slice(&body.0);
    Ok(out.0)
}

/// A place in the file.
#[derive(Debug, Clone, Copy, Default)]
struct Span {
    start: usize,
    len: usize,
}

/// A compiled file in memory.
#[derive(Debug)]
pub(crate) struct Compiled {
    bytes: Vec<u8>,
    pool: Span,
    slots: Span,
    slot_mask: usize,
    sets: Span,
    flags: Span,
    seed: u64,
    pub meta: Meta,
}

/// The entries of one word: a flag set each.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Entries<'a>(&'a [u8]);

impl<'a> Entries<'a> {
    pub(crate) fn iter(self) -> impl Iterator<Item = SetId> + 'a {
        self.0.chunks_exact(2).map(|b| u16::from_le_bytes([b.first().copied().unwrap_or(0), b.get(1).copied().unwrap_or(0)]))
    }
}

impl Compiled {
    /// Reads and checks `bytes`: the header, the digest, the sections. The tables come back beside it.
    pub(crate) fn read(bytes: Vec<u8>) -> Result<(Compiled, Tables), SpellError> {
        if bytes.len() > limits::COMPILED_BYTES {
            return Err(SpellError::TooLarge { what: "compiled dictionary", max: limits::COMPILED_BYTES });
        }
        let short = SpellError::Damaged("it is too short");
        let Some((header, body)) = bytes.split_at_checked(HEADER) else { return Err(short) };
        let mut r = Reader(header);
        if r.take(8) != Some(MAGIC) {
            return Err(SpellError::Damaged("it is another kind of file"));
        }
        let (Some(version), Some(alg)) = (r.u16(), r.u16()) else { return Err(short) };
        if version != VERSION {
            return Err(SpellError::OtherVersion(version));
        }
        let (Some(digest), Some(len)) = (r.take(DIGEST), r.u32()) else { return Err(short) };
        if usize::try_from(len).ok() != Some(body.len()) {
            return Err(SpellError::Damaged("its length is another"));
        }
        let alg = HashAlg::from_id(AlgId(alg)).ok().filter(|a| a.for_ids()).ok_or(SpellError::Damaged("its hash is not known"))?;
        if hash(alg, body).bytes != digest {
            return Err(SpellError::Damaged("its digest is another"));
        }
        let mut r = Reader(body);
        let mut spans = [Span::default(); SECTIONS];
        for span in &mut spans {
            let (Some(at), Some(len)) = (r.u32(), r.u32()) else { return Err(short) };
            let (at, len) = (at as usize, len as usize);
            if at.checked_add(len).is_none_or(|end| end > body.len()) {
                return Err(SpellError::Damaged("a section ends behind the file"));
            }
            *span = Span { start: HEADER + at, len };
        }
        let [meta, pool, slots, sets, flags, tables] = spans;
        let part = |s: Span| bytes.get(s.start..s.start + s.len).unwrap_or_default();
        let mut r = Reader(part(meta));
        let read_meta = |r: &mut Reader<'_>| {
            let (seed, words) = (r.u32()?, r.u32()?);
            Some((
                seed,
                Meta { words, lang: r.text()?, version: r.text()?, aff_digest: r.text()?, dic_digest: r.text()? },
            ))
        };
        let Some((seed, meta)) = read_meta(&mut r) else { return Err(SpellError::Damaged("its description cannot be read")) };
        let n = slots.len / 4;
        if !n.is_power_of_two() || slots.len % 4 != 0 {
            return Err(SpellError::Damaged("its word table has a wrong size"));
        }
        let Some(tables) = Tables::read(part(tables)) else { return Err(SpellError::Damaged("its rules cannot be read")) };
        Ok((Compiled { pool, slots, slot_mask: n - 1, sets, flags, seed: u64::from(seed), meta, bytes }, tables))
    }

    /// The bytes this dictionary holds.
    pub(crate) fn len(&self) -> usize {
        self.bytes.len()
    }

    fn part(&self, s: Span) -> &[u8] {
        self.bytes.get(s.start..s.start + s.len).unwrap_or_default()
    }

    /// The record at `place` of the pool: the word, its entries and the place behind it.
    fn record(pool: &[u8], place: usize) -> Option<(&[u8], Entries<'_>, usize)> {
        let [len, n] = *pool.get(place..place + 2)? else { return None };
        let word_end = place + 2 + usize::from(len);
        let end = word_end + 2 * usize::from(n);
        Some((pool.get(place + 2..word_end)?, Entries(pool.get(word_end..end)?), end))
    }

    /// The entries of `word`, exactly as written.
    pub(crate) fn find(&self, word: &str) -> Option<Entries<'_>> {
        let word = word.as_bytes();
        if word.is_empty() || word.len() > limits::WORD_BYTES {
            return None;
        }
        let h = hash64(self.seed, word);
        let tag = tag_of(h);
        let slots = self.part(self.slots);
        let pool = self.part(self.pool);
        let mut at = h as usize & self.slot_mask;
        for _ in 0..MAX_PROBE {
            let slot = u32::from_le_bytes(slots.get(at * 4..at * 4 + 4)?.try_into().ok()?);
            if slot == EMPTY {
                return None;
            }
            if slot >> PLACE_BITS == tag {
                if let Some((w, entries, _)) = Self::record(pool, (slot & PLACE_MASK) as usize) {
                    if w == word {
                        return Some(entries);
                    }
                }
            }
            at = (at + 1) & self.slot_mask;
        }
        None
    }

    /// Every word with its entries, in the order of the file.
    pub(crate) fn words(&self) -> impl Iterator<Item = (&[u8], Entries<'_>)> {
        let pool = self.part(self.pool);
        let mut place = 0;
        std::iter::from_fn(move || {
            let (word, entries, next) = Self::record(pool, place)?;
            place = next;
            Some((word, entries))
        })
    }

    /// What the set `id` says at once, and its flags.
    fn set(&self, id: SetId) -> Option<(u16, &[u8])> {
        let at = usize::from(id) * 8;
        let row = self.part(self.sets).get(at..at + 8)?;
        let mut r = Reader(row);
        let (start, len, mask) = (r.u32()? as usize, usize::from(r.u16()?), r.u16()?);
        let from = start.checked_mul(2)?;
        Some((mask, self.part(self.flags).get(from..from.checked_add(len * 2)?)?))
    }

    pub(crate) fn mask(&self, id: SetId) -> u16 {
        // a set that is not there forbids: a damaged file must not make words right
        self.set(id).map_or(mask::FORBIDDEN, |(mask, _)| mask)
    }

    /// Whether the set `id` has `flag`.
    pub(crate) fn has(&self, id: SetId, flag: u16) -> bool {
        if id == 0 {
            return false;
        }
        self.set(id).is_some_and(|(_, flags)| {
            flags.chunks_exact(2).any(|b| matches!(b, [lo, hi] if u16::from_le_bytes([*lo, *hi]) == flag))
        })
    }

    /// Whether the set `id` has a flag of its own.
    pub(crate) fn flags_of(&self, id: SetId) -> impl Iterator<Item = u16> + '_ {
        self.set(id).map(|(_, flags)| flags).unwrap_or_default().chunks_exact(2).filter_map(|b| match b {
            [lo, hi] => Some(u16::from_le_bytes([*lo, *hi])),
            _ => None,
        })
    }
}

#[cfg(test)]
#[path = "file_test.rs"]
mod file_test;
