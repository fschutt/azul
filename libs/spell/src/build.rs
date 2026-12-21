//! Compiles an `.aff` and a `.dic` file into the one file a [`crate::Dictionary`] is loaded from. Done once, after the download.

use std::collections::{BTreeMap, HashMap};

use azul_crypto::hash::{hash_role, HashRole};

use crate::{
    aff::{self, Aff, Note, Times},
    case::{cap_of, lower, title, Cap},
    error::SpellError,
    file::{self, mask, option, AffixRow, FlagSet, Meta, Parts, SetId, Tables},
    limits,
    words::nfc,
};

/// What a dictionary is made of.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    /// `de_DE`, `en_US`.
    pub lang: &'a str,
    /// The version as the catalog names it; any text.
    pub version: &'a str,
    pub aff: &'a [u8],
    pub dic: &'a [u8],
}

/// What the compiler saw.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Different words of the word list.
    pub words: usize,
    /// Lines of the word list that were left out (too long, or flags that mean nothing).
    pub skipped: usize,
    pub affix_rules: usize,
    pub flag_sets: usize,
    /// Directives of the `.aff` file that are not done, with the number of their lines.
    pub ignored: BTreeMap<String, u32>,
    /// The first lines that were read around.
    pub notes: Vec<Note>,
}

/// `number:hex` of a file, as a catalog pins it.
#[must_use]
pub fn digest_text(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = hash_role(HashRole::Content, bytes);
    let mut out = format!("{}:", digest.alg.0);
    for b in &digest.bytes {
        // writing to a String does not fail
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Gives flags and flag sets their small numbers. The maps of this module take what a file says, so they have the keyed hash of std.
struct Interner<'a> {
    aff: &'a Aff,
    numbers: HashMap<u32, u16>,
    ids: HashMap<FlagSet, SetId>,
    sets: Vec<FlagSet>,
    /// Every meaning some set has.
    seen: u16,
}

impl<'a> Interner<'a> {
    fn new(aff: &'a Aff) -> Self {
        let empty = FlagSet::default();
        Interner {
            aff,
            numbers: HashMap::default(),
            ids: HashMap::from([(empty.clone(), 0)]),
            sets: vec![empty],
            seen: 0,
        }
    }

    fn number(&mut self, flag: u32) -> Result<u16, SpellError> {
        let next = self.numbers.len();
        if let Some(n) = self.numbers.get(&flag) {
            return Ok(*n);
        }
        let n = u16::try_from(next).ok().filter(|_| next < limits::FLAGS);
        let n = n.ok_or(SpellError::TooMany { what: "different flags", max: limits::FLAGS })?;
        self.numbers.insert(flag, n);
        Ok(n)
    }

    fn mask(&self, flags: &[u32]) -> u16 {
        let s = &self.aff.special;
        [
            (s.forbidden, mask::FORBIDDEN),
            (s.compound, mask::COMPOUND),
            (s.compound_begin, mask::BEGIN),
            (s.compound_middle, mask::MIDDLE),
            (s.compound_end, mask::END),
            (s.only_in_compound, mask::ONLY_IN_COMPOUND),
            (s.compound_permit, mask::PERMIT),
            (s.compound_forbid, mask::NO_COMPOUND),
            (s.need_affix, mask::NEED_AFFIX),
            (s.keep_case, mask::KEEP_CASE),
            (s.no_suggest, mask::NO_SUGGEST),
            (s.circumfix, mask::CIRCUMFIX),
            (s.force_capital, mask::FORCE_CAPITAL),
        ]
        .into_iter()
        .filter(|(flag, _)| flag.is_some_and(|f| flags.contains(&f)))
        .fold(0, |all, (_, bit)| all | bit)
    }

    fn set(&mut self, flags: &[u32], more: u16) -> Result<SetId, SpellError> {
        let mask = self.mask(flags) | more;
        let mut numbers = flags.iter().map(|f| self.number(*f)).collect::<Result<Vec<u16>, _>>()?;
        numbers.sort_unstable();
        let set = FlagSet { mask, flags: numbers };
        if let Some(id) = self.ids.get(&set) {
            return Ok(*id);
        }
        let id = u16::try_from(self.sets.len()).ok().filter(|_| self.sets.len() < limits::FLAG_SETS);
        let id = id.ok_or(SpellError::TooMany { what: "different sets of flags", max: limits::FLAG_SETS })?;
        self.seen |= mask;
        self.sets.push(set.clone());
        self.ids.insert(set, id);
        Ok(id)
    }
}

/// The word and the flags of a line of the word list; the morphology behind them is cut off.
fn entry(line: &str) -> (std::borrow::Cow<'_, str>, Option<&str>) {
    let line = line.split('\t').next().unwrap_or_default();
    // " st:word", " po:noun": a space, two letters, a colon
    let bytes = line.as_bytes();
    let morph = bytes
        .windows(4)
        .position(|w| matches!(w, [b' ', a, b, b':'] if a.is_ascii_lowercase() && b.is_ascii_lowercase()));
    let line = morph.and_then(|at| line.get(..at)).unwrap_or(line).trim_end();
    let (word, flags) = aff::split_slash(line);
    (word, flags.map(|f| f.split_whitespace().next().unwrap_or_default()))
}

/// Compiles a dictionary. The bytes go into a file and to [`crate::Dictionary::from_bytes`].
///
/// # Errors
/// A [`SpellError`] when a file is too large, has too much of something, is not text in its encoding or has a line that means nothing.
pub fn compile(source: &Source<'_>) -> Result<(Vec<u8>, Report), SpellError> {
    let aff = aff::read(source.aff)?;
    if source.dic.len() > limits::DIC_BYTES {
        return Err(SpellError::TooLarge { what: "word list", max: limits::DIC_BYTES });
    }
    let dic = aff.encoding.decode(source.dic, "word list")?;
    let mut sets = Interner::new(&aff);
    let mut words: HashMap<String, Vec<SetId>> = HashMap::default();
    let mut hidden: Vec<(String, SetId)> = Vec::new();
    let (mut entries, mut skipped) = (0usize, 0usize);
    for (at, line) in dic.lines().enumerate() {
        // the first line is the number of words; a line with # or a tab is a comment
        if line.starts_with(['#', '\t']) || line.trim().is_empty() || (at == 0 && line.trim().parse::<u64>().is_ok()) {
            continue;
        }
        entries += 1;
        if entries > limits::ENTRIES {
            return Err(SpellError::TooMany { what: "words", max: limits::ENTRIES });
        }
        let (word, flag_text) = entry(line);
        let word = nfc(&word);
        if word.is_empty() || word.len() > limits::WORD_BYTES || word.chars().count() > limits::WORD_CHARS {
            skipped += 1;
            continue;
        }
        let Ok(flags) = flag_text.map_or(Ok(Vec::new()), |t| if t.is_empty() { Ok(Vec::new()) } else { aff.flags(t) }) else {
            skipped += 1;
            continue;
        };
        let set = sets.set(&flags, 0)?;
        let cap = cap_of(&word);
        if (cap == Cap::Mixed || (cap == Cap::All && !flags.is_empty())) && sets.mask(&flags) & mask::FORBIDDEN == 0 {
            hidden.push((title(&lower(&word)), sets.set(&flags, mask::CAPITALS_ONLY)?));
        }
        let list = words.entry(word.into_owned()).or_default();
        if !list.contains(&set) {
            if list.len() >= limits::HOMONYMS {
                return Err(SpellError::TooMany { what: "entries of one word", max: limits::HOMONYMS });
            }
            list.push(set);
        }
    }
    if words.is_empty() {
        return Err(SpellError::Empty);
    }
    let count = words.len();
    // behind the entries of the file: the first entry of a word decides whether it is forbidden
    for (word, set) in hidden {
        if word.len() <= limits::WORD_BYTES {
            let list = words.entry(word).or_default();
            if !list.contains(&set) && list.len() < limits::HOMONYMS {
                list.push(set);
            }
        }
    }

    let mut affixes = Vec::with_capacity(aff.rules.len());
    for rule in &aff.rules {
        affixes.push(AffixRow {
            side: rule.side,
            flag: sets.number(rule.flag)?,
            cross: rule.cross,
            strip: rule.strip.clone(),
            add: rule.add.clone(),
            condition: rule.condition.clone(),
            set: sets.set(&rule.continuation, 0)?,
        });
    }
    let mut compound_rules = Vec::with_capacity(aff.compound_rules.len());
    for rule in &aff.compound_rules {
        let mut out = Vec::with_capacity(rule.len());
        for (flag, times) in rule {
            let times = match times {
                Times::One => 0,
                Times::ZeroOrOne => 1,
                Times::Any => 2,
            };
            out.push((sets.number(*flag)?, times));
        }
        compound_rules.push(out);
    }
    let compounds = sets.seen & (mask::COMPOUND | mask::BEGIN | mask::MIDDLE | mask::END) != 0;
    let options = [
        (aff.check_dup, option::CHECK_DUP),
        (aff.check_rep, option::CHECK_REP),
        (aff.check_case, option::CHECK_CASE),
        (aff.check_triple, option::CHECK_TRIPLE),
        (aff.sharp_s, option::SHARP_S),
        (aff.full_strip, option::FULL_STRIP),
        (compounds, option::COMPOUNDS),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .fold(0, |all, (_, bit)| all | bit);
    let report = Report {
        words: count,
        skipped,
        affix_rules: affixes.len(),
        flag_sets: sets.sets.len(),
        ignored: aff.ignored.clone(),
        notes: aff.notes.clone(),
    };
    let tables = Tables {
        affixes,
        rep: aff.rep.clone(),
        map: aff.map.clone(),
        iconv: aff.iconv.clone(),
        oconv: aff.oconv.clone(),
        breaks: aff.breaks.clone(),
        compound_rules,
        compound_patterns: aff.compound_patterns.clone(),
        try_letters: aff.try_letters.clone(),
        key_rows: aff.key_rows.clone(),
        compound_min: u16::try_from(aff.compound_min).unwrap_or(3),
        compound_word_max: aff.compound_word_max.map_or(0, |n| u16::try_from(n).unwrap_or(0)),
        options,
    };
    let mut words: Vec<(String, Vec<SetId>)> = words.into_iter().collect();
    // the same files give the same bytes
    words.sort_unstable();
    let bytes = file::write(&Parts {
        meta: Meta {
            lang: source.lang.chars().take(40).collect(),
            version: source.version.chars().take(100).collect(),
            aff_digest: digest_text(source.aff),
            dic_digest: digest_text(source.dic),
            words: u32::try_from(count).unwrap_or(u32::MAX),
        },
        words,
        sets: sets.sets,
        tables,
    })?;
    Ok((bytes, report))
}

#[cfg(test)]
#[path = "build_test.rs"]
mod build_test;
