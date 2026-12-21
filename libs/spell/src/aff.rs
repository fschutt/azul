//! Reads a Hunspell `.aff` file: the affixes, the rules of compound words and the tables the suggestions use.
//!
//! The format is that of `hunspell(5)`. What is read: `SET` (UTF-8, ISO8859-1), `FLAG` (one letter, `long`, `num`, `UTF-8`),
//! `AF`, `PFX`, `SFX`, `TRY`, `KEY`, `REP`, `MAP`, `ICONV`, `OCONV`, `BREAK`, `NEEDAFFIX`, `CIRCUMFIX`, `FORBIDDENWORD`,
//! `KEEPCASE`, `NOSUGGEST`, `CHECKSHARPS`, `FULLSTRIP`, and of the compounds `COMPOUNDFLAG`, `COMPOUNDBEGIN`,
//! `COMPOUNDMIDDLE`, `COMPOUNDEND`, `ONLYINCOMPOUND`, `COMPOUNDPERMITFLAG`, `COMPOUNDFORBIDFLAG`, `COMPOUNDMIN`,
//! `COMPOUNDWORDMAX`, `COMPOUNDRULE`, `CHECKCOMPOUNDDUP`, `CHECKCOMPOUNDREP`, `CHECKCOMPOUNDCASE`, `CHECKCOMPOUNDTRIPLE`,
//! `CHECKCOMPOUNDPATTERN` (letters only) and `FORCEUCASE`.
//! Everything else is counted in [`Aff::ignored`], so the person who picks a dictionary sees what it loses.
//! `COMPLEXPREFIXES` is an error: the answers would be wrong.

use std::{borrow::Cow, collections::BTreeMap};

use crate::{error::SpellError, limits};

/// The text encodings a dictionary may name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    /// ISO 8859-1: also what a file without a `SET` line has.
    Latin1,
}

impl Encoding {
    /// The text of `bytes`.
    ///
    /// # Errors
    /// [`SpellError::NotText`] with the first line that is no UTF-8. Every byte is a letter of ISO 8859-1.
    pub fn decode<'a>(self, bytes: &'a [u8], what: &'static str) -> Result<Cow<'a, str>, SpellError> {
        match self {
            Encoding::Utf8 => match std::str::from_utf8(bytes) {
                Ok(text) => Ok(Cow::Borrowed(text.strip_prefix('\u{feff}').unwrap_or(text))),
                Err(e) => {
                    let good = bytes.get(..e.valid_up_to()).unwrap_or_default();
                    Err(SpellError::NotText { what, line: 1 + good.iter().filter(|b| **b == b'\n').count() })
                }
            },
            Encoding::Latin1 => Ok(Cow::Owned(bytes.iter().map(|b| char::from(*b)).collect())),
        }
    }
}

/// How flags are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlagMode {
    /// One letter.
    Letter,
    /// Two letters.
    Long,
    /// Numbers with commas between them.
    Number,
}

/// Prefix or suffix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    Prefix,
    Suffix,
}

/// One place of a condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Any,
    One(char),
    In(Vec<char>),
    NotIn(Vec<char>),
}

impl Place {
    pub(crate) fn fits(&self, c: char) -> bool {
        match self {
            Place::Any => true,
            Place::One(x) => *x == c,
            Place::In(set) => set.contains(&c),
            Place::NotIn(set) => !set.contains(&c),
        }
    }
}

/// One line of a `PFX` or `SFX` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AffixRule {
    pub side: Side,
    pub flag: u32,
    /// May stand on a word together with an affix of the other side.
    pub cross: bool,
    pub strip: String,
    pub add: String,
    pub condition: Vec<Place>,
    /// The flags the word gets with this affix.
    pub continuation: Vec<u32>,
}

/// How often an element of a `COMPOUNDRULE` stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Times {
    One,
    ZeroOrOne,
    Any,
}

/// The flags with a fixed meaning.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Special {
    pub forbidden: Option<u32>,
    pub compound: Option<u32>,
    pub compound_begin: Option<u32>,
    pub compound_middle: Option<u32>,
    pub compound_end: Option<u32>,
    pub only_in_compound: Option<u32>,
    pub compound_permit: Option<u32>,
    pub compound_forbid: Option<u32>,
    pub need_affix: Option<u32>,
    pub keep_case: Option<u32>,
    pub no_suggest: Option<u32>,
    pub circumfix: Option<u32>,
    pub force_capital: Option<u32>,
}

/// Something in a file that was read around.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub line: usize,
    pub what: &'static str,
}

/// An `.aff` file, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aff {
    pub encoding: Encoding,
    pub flag_mode: FlagMode,
    pub aliases: Vec<Vec<u32>>,
    pub special: Special,
    pub rules: Vec<AffixRule>,
    pub rep: Vec<(String, String)>,
    pub map: Vec<Vec<String>>,
    pub iconv: Vec<(String, String)>,
    pub oconv: Vec<(String, String)>,
    pub breaks: Vec<String>,
    pub compound_rules: Vec<Vec<(u32, Times)>>,
    pub compound_patterns: Vec<(String, String)>,
    pub try_letters: String,
    pub key_rows: Vec<String>,
    pub compound_min: usize,
    /// `None`: no maximum. At most [`limits::COMPOUND_PARTS`].
    pub compound_word_max: Option<usize>,
    pub check_dup: bool,
    pub check_rep: bool,
    pub check_case: bool,
    pub check_triple: bool,
    pub sharp_s: bool,
    pub full_strip: bool,
    /// Directives this crate does not do, and how many lines have each.
    pub ignored: BTreeMap<String, u32>,
    pub notes: Vec<Note>,
}

/// The value of the first `NAME` line, read before the encoding is known.
fn raw_value(bytes: &[u8], name: &[u8]) -> Option<String> {
    bytes.split(|b| *b == b'\n').find_map(|line| {
        let line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
        let rest = line.strip_prefix(name)?;
        if !rest.first().is_some_and(u8::is_ascii_whitespace) {
            return None;
        }
        Some(rest.iter().map(|b| char::from(*b)).collect::<String>().split_whitespace().next()?.to_string())
    })
}

fn encoding_of(bytes: &[u8]) -> Result<Encoding, SpellError> {
    match raw_value(bytes, b"SET") {
        None if bytes.starts_with(b"\xef\xbb\xbf") => Ok(Encoding::Utf8),
        None => Ok(Encoding::Latin1),
        Some(name) => match name.to_ascii_uppercase().replace(['-', '_'], "").as_str() {
            "UTF8" => Ok(Encoding::Utf8),
            "ISO88591" | "LATIN1" => Ok(Encoding::Latin1),
            _ => Err(SpellError::Encoding(name.chars().take(40).collect())),
        },
    }
}

/// The flags in `text`.
pub(crate) fn flags(mode: FlagMode, text: &str) -> Result<Vec<u32>, &'static str> {
    let mut out: Vec<u32> = match mode {
        FlagMode::Letter => text.chars().map(u32::from).collect(),
        FlagMode::Long => {
            let letters: Vec<char> = text.chars().collect();
            let mut out = Vec::with_capacity(letters.len() / 2);
            for pair in letters.chunks(2) {
                let [a, b] = pair else { return Err("a flag of one letter where flags have two") };
                let (a, b) = (u32::from(*a), u32::from(*b));
                if a > 0xffff || b > 0xffff {
                    return Err("a flag with a letter that is not allowed");
                }
                out.push(a << 16 | b);
            }
            out
        }
        FlagMode::Number => {
            let mut out = Vec::new();
            for number in text.split(',').filter(|n| !n.is_empty()) {
                out.push(number.trim().parse().map_err(|_| "a flag that is no number")?);
            }
            out
        }
    };
    if out.len() > limits::FLAGS_PER_WORD {
        return Err("too many flags");
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

impl Aff {
    /// The flags in `text`, through the `AF` aliases when the file has them.
    pub(crate) fn flags(&self, text: &str) -> Result<Vec<u32>, &'static str> {
        if self.aliases.is_empty() {
            return flags(self.flag_mode, text);
        }
        let number: usize = text.trim().parse().map_err(|_| "flags that are no number of an AF line")?;
        number.checked_sub(1).and_then(|i| self.aliases.get(i)).cloned().ok_or("a number no AF line has")
    }

    fn note(&mut self, line: usize, what: &'static str) {
        if self.notes.len() < limits::REPORT_NOTES {
            self.notes.push(Note { line, what });
        }
    }
}

/// `text` cut at its first `/` that is not written `\/`; the escapes are resolved in the first half.
pub(crate) fn split_slash(text: &str) -> (Cow<'_, str>, Option<&str>) {
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        if c == '/' && !escaped {
            let (word, rest) = text.split_at(at);
            return (unescape(word), rest.strip_prefix('/'));
        }
        escaped = c == '\\' && !escaped;
    }
    (unescape(text), None)
}

fn unescape(text: &str) -> Cow<'_, str> {
    if text.contains("\\/") {
        Cow::Owned(text.replace("\\/", "/"))
    } else {
        Cow::Borrowed(text)
    }
}

fn zero(text: &str) -> &str {
    if text == "0" {
        ""
    } else {
        text
    }
}

fn condition(text: &str) -> Result<Vec<Place>, &'static str> {
    if text == "." {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if out.len() >= limits::CONDITION_PLACES {
            return Err("a condition that is too long");
        }
        out.push(match c {
            '.' => Place::Any,
            '[' => {
                let mut set = Vec::new();
                let mut not = false;
                let mut closed = false;
                for c in chars.by_ref() {
                    match c {
                        ']' => {
                            closed = true;
                            break;
                        }
                        '^' if set.is_empty() && !not => not = true,
                        c => set.push(c),
                    }
                    if set.len() > limits::CONDITION_LETTERS {
                        return Err("a condition that is too long");
                    }
                }
                if !closed {
                    return Err("a condition without its closing bracket");
                }
                if not {
                    Place::NotIn(set)
                } else {
                    Place::In(set)
                }
            }
            c => Place::One(c),
        });
    }
    Ok(out)
}

/// `(aa)*b?` or `ab*`: the elements of a `COMPOUNDRULE`.
fn compound_rule(mode: FlagMode, text: &str) -> Result<Vec<(u32, Times)>, &'static str> {
    let mut out: Vec<(u32, Times)> = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if out.len() >= limits::RULE_ELEMENTS {
            return Err("a compound rule that is too long");
        }
        let flag = if c == '(' {
            let name: String = chars.by_ref().take_while(|c| *c != ')').collect();
            match flags(mode, &name)?.as_slice() {
                [flag] => *flag,
                _ => return Err("a compound rule without one flag in its brackets"),
            }
        } else if mode == FlagMode::Letter {
            u32::from(c)
        } else {
            return Err("a compound rule without brackets");
        };
        let times = match chars.peek() {
            Some('*') => Times::Any,
            Some('?') => Times::ZeroOrOne,
            _ => Times::One,
        };
        if times != Times::One {
            chars.next();
        }
        out.push((flag, times));
    }
    if out.is_empty() {
        return Err("an empty compound rule");
    }
    Ok(out)
}

/// The members of a `MAP` group: `uúü`, `(ss)ß`.
fn map_group(text: &str) -> Result<Vec<String>, &'static str> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if out.len() >= limits::MAP_MEMBERS {
            return Err("a MAP line that is too long");
        }
        out.push(if c == '(' { chars.by_ref().take_while(|c| *c != ')').collect() } else { c.to_string() });
    }
    out.retain(|m: &String| !m.is_empty());
    Ok(out)
}

/// The tables whose first line says how many follow.
#[derive(Default)]
struct Started {
    names: Vec<&'static str>,
}

impl Started {
    /// Whether this line is the count: the first line of its table, with one number.
    fn is_count(&mut self, name: &'static str, args: &[&str]) -> bool {
        if self.names.contains(&name) {
            return false;
        }
        self.names.push(name);
        matches!(args, [n] if n.parse::<u32>().is_ok())
    }
}

fn room<T>(list: &[T], max: usize, what: &'static str) -> Result<(), SpellError> {
    if list.len() >= max {
        return Err(SpellError::TooMany { what, max });
    }
    Ok(())
}

fn cell(text: &str) -> Result<String, &'static str> {
    if text.chars().count() > limits::TABLE_CHARS {
        return Err("a text that is too long");
    }
    Ok(text.to_string())
}

fn pair(args: &[&str]) -> Result<(String, String), &'static str> {
    match args {
        [from, to, ..] => Ok((cell(from)?, zero(&cell(to)?).to_string())),
        _ => Err("two texts are needed"),
    }
}

/// Reads an `.aff` file.
///
/// # Errors
/// A [`SpellError`] for a file that is too large, has too much of something, is not text, or has a line that means nothing.
pub fn read(bytes: &[u8]) -> Result<Aff, SpellError> {
    if bytes.len() > limits::AFF_BYTES {
        return Err(SpellError::TooLarge { what: "affix file", max: limits::AFF_BYTES });
    }
    let encoding = encoding_of(bytes)?;
    let flag_mode = match raw_value(bytes, b"FLAG").map(|v| v.to_ascii_lowercase()).as_deref() {
        None | Some("utf-8" | "utf8") => FlagMode::Letter,
        Some("long") => FlagMode::Long,
        Some("num") => FlagMode::Number,
        Some(_) => return Err(SpellError::Unsupported("a kind of flags that is not known")),
    };
    let text = encoding.decode(bytes, "affix file")?;
    let mut aff = Aff {
        encoding,
        flag_mode,
        aliases: Vec::new(),
        special: Special::default(),
        rules: Vec::new(),
        rep: Vec::new(),
        map: Vec::new(),
        iconv: Vec::new(),
        oconv: Vec::new(),
        breaks: Vec::new(),
        compound_rules: Vec::new(),
        compound_patterns: Vec::new(),
        try_letters: String::new(),
        key_rows: Vec::new(),
        compound_min: 3,
        compound_word_max: None,
        check_dup: false,
        check_rep: false,
        check_case: false,
        check_triple: false,
        sharp_s: false,
        full_strip: false,
        ignored: BTreeMap::new(),
        notes: Vec::new(),
    };
    let mut started = Started::default();
    let mut has_breaks = false;
    // the open PFX or SFX block: side, flag, cross, lines that are still to come
    let mut open: Option<(Side, u32, bool, usize)> = None;
    for (at, line) in text.lines().enumerate() {
        let line_no = at + 1;
        let err = |why: &'static str| SpellError::Line { line: line_no, why };
        let mut fields = line.split_whitespace();
        let Some(name) = fields.next() else { continue };
        if name.starts_with('#') {
            continue;
        }
        let args: Vec<&str> = fields.take(8).collect();
        let one = |mode: FlagMode| -> Result<Option<u32>, SpellError> {
            let [text, ..] = args.as_slice() else { return Err(err("a flag is needed")) };
            match flags(mode, text).map_err(err)?.as_slice() {
                [flag] => Ok(Some(*flag)),
                _ => Err(err("one flag is needed")),
            }
        };
        let number = || -> Result<usize, SpellError> {
            args.first().and_then(|n| n.parse().ok()).ok_or_else(|| err("a number is needed"))
        };
        match name {
            "SET" | "FLAG" => {}
            "PFX" | "SFX" => {
                let side = if name == "PFX" { Side::Prefix } else { Side::Suffix };
                let [flag_text, rest @ ..] = args.as_slice() else { return Err(err("an affix without a flag")) };
                let flag = match flags(flag_mode, flag_text).map_err(err)?.as_slice() {
                    [flag] => *flag,
                    _ => return Err(err("an affix has one flag")),
                };
                let fits = matches!(open, Some((s, f, _, left)) if s == side && f == flag && left > 0);
                if let (false, [cross @ ("Y" | "N"), count, ..]) = (fits, rest) {
                    let count: usize = count.parse().map_err(|_| err("a number of lines is needed"))?;
                    if count > limits::AFFIX_RULES {
                        return Err(SpellError::TooMany { what: "affix rules", max: limits::AFFIX_RULES });
                    }
                    if matches!(open, Some((_, _, _, left)) if left > 0) {
                        aff.note(line_no, "the affix block before this line is shorter than it says");
                    }
                    open = Some((side, flag, *cross == "Y", count));
                    continue;
                }
                // a line of the block that is open; one line more than the block says is read all the same
                let cross = match &mut open {
                    Some((s, f, cross, left)) if *s == side && *f == flag => {
                        if *left == 0 {
                            aff.note(line_no, "the affix block has more lines than it says");
                        }
                        *left = left.saturating_sub(1);
                        *cross
                    }
                    _ => return Err(err("an affix line outside of its block")),
                };
                let [strip, add, tail @ ..] = rest else { return Err(err("an affix line needs what it strips and adds")) };
                room(&aff.rules, limits::AFFIX_RULES, "affix rules")?;
                let (add, cont) = split_slash(add);
                let add = zero(&add).to_string();
                let strip = zero(strip).to_string();
                if add.chars().count() > limits::AFFIX_CHARS || strip.chars().count() > limits::AFFIX_CHARS {
                    return Err(err("an affix that is too long"));
                }
                let continuation = match cont {
                    Some(text) => aff.flags(text).map_err(err)?,
                    None => Vec::new(),
                };
                let condition = condition(tail.first().copied().unwrap_or(".")).map_err(err)?;
                aff.rules.push(AffixRule { side, flag, cross, strip, add, condition, continuation });
            }
            "AF" => {
                if !started.is_count("AF", &args) {
                    room(&aff.aliases, limits::FLAG_SETS, "AF lines")?;
                    let set = flags(flag_mode, args.first().copied().unwrap_or_default()).map_err(err)?;
                    aff.aliases.push(set);
                }
            }
            "REP" => {
                if !started.is_count("REP", &args) {
                    room(&aff.rep, limits::TABLE_ROWS, "REP lines")?;
                    aff.rep.push(pair(&args).map_err(err)?);
                }
            }
            "ICONV" => {
                if !started.is_count("ICONV", &args) {
                    room(&aff.iconv, limits::TABLE_ROWS, "ICONV lines")?;
                    aff.iconv.push(pair(&args).map_err(err)?);
                }
            }
            "OCONV" => {
                if !started.is_count("OCONV", &args) {
                    room(&aff.oconv, limits::TABLE_ROWS, "OCONV lines")?;
                    aff.oconv.push(pair(&args).map_err(err)?);
                }
            }
            "MAP" => {
                if !started.is_count("MAP", &args) {
                    room(&aff.map, limits::TABLE_ROWS, "MAP lines")?;
                    aff.map.push(map_group(args.first().copied().unwrap_or_default()).map_err(err)?);
                }
            }
            "BREAK" => {
                has_breaks = true;
                if !started.is_count("BREAK", &args) {
                    room(&aff.breaks, limits::PATTERNS, "BREAK lines")?;
                    let text = cell(args.first().copied().unwrap_or_default()).map_err(err)?;
                    if !text.trim_matches(['^', '$']).is_empty() {
                        aff.breaks.push(text);
                    }
                }
            }
            "COMPOUNDRULE" => {
                if !started.is_count("COMPOUNDRULE", &args) {
                    room(&aff.compound_rules, limits::PATTERNS, "COMPOUNDRULE lines")?;
                    aff.compound_rules
                        .push(compound_rule(flag_mode, args.first().copied().unwrap_or_default()).map_err(err)?);
                }
            }
            "CHECKCOMPOUNDPATTERN" => {
                if !started.is_count("CHECKCOMPOUNDPATTERN", &args) {
                    room(&aff.compound_patterns, limits::PATTERNS, "CHECKCOMPOUNDPATTERN lines")?;
                    match args.as_slice() {
                        [end, begin] if !end.contains('/') && !begin.contains('/') => {
                            aff.compound_patterns.push((cell(end).map_err(err)?, cell(begin).map_err(err)?));
                        }
                        _ => *aff.ignored.entry("CHECKCOMPOUNDPATTERN with flags or a replacement".into()).or_default() += 1,
                    }
                }
            }
            "TRY" => aff.try_letters = args.first().map(|t| t.chars().take(1_000).collect()).unwrap_or_default(),
            "KEY" => {
                aff.key_rows = args.first().map(|t| t.split('|').take(20).map(|r| r.chars().take(100).collect()).collect()).unwrap_or_default();
            }
            "FORBIDDENWORD" => aff.special.forbidden = one(flag_mode)?,
            "COMPOUNDFLAG" => aff.special.compound = one(flag_mode)?,
            "COMPOUNDBEGIN" => aff.special.compound_begin = one(flag_mode)?,
            "COMPOUNDMIDDLE" => aff.special.compound_middle = one(flag_mode)?,
            "COMPOUNDEND" | "COMPOUNDLAST" => aff.special.compound_end = one(flag_mode)?,
            "ONLYINCOMPOUND" => aff.special.only_in_compound = one(flag_mode)?,
            "COMPOUNDPERMITFLAG" => aff.special.compound_permit = one(flag_mode)?,
            "COMPOUNDFORBIDFLAG" => aff.special.compound_forbid = one(flag_mode)?,
            "NEEDAFFIX" | "PSEUDOROOT" => aff.special.need_affix = one(flag_mode)?,
            "KEEPCASE" => aff.special.keep_case = one(flag_mode)?,
            "NOSUGGEST" => aff.special.no_suggest = one(flag_mode)?,
            "CIRCUMFIX" => aff.special.circumfix = one(flag_mode)?,
            "FORCEUCASE" => aff.special.force_capital = one(flag_mode)?,
            "COMPOUNDMIN" => aff.compound_min = number()?.clamp(1, limits::WORD_CHARS),
            "COMPOUNDWORDMAX" => aff.compound_word_max = Some(number()?.clamp(1, limits::COMPOUND_PARTS)),
            "CHECKCOMPOUNDDUP" => aff.check_dup = true,
            "CHECKCOMPOUNDREP" => aff.check_rep = true,
            "CHECKCOMPOUNDCASE" => aff.check_case = true,
            "CHECKCOMPOUNDTRIPLE" => aff.check_triple = true,
            "CHECKSHARPS" => aff.sharp_s = true,
            "FULLSTRIP" => aff.full_strip = true,
            "COMPLEXPREFIXES" => return Err(SpellError::Unsupported("two prefixes on one word")),
            // what it says about the dictionary, nothing to do
            "LANG" | "WORDCHARS" | "NAME" | "HOME" | "VERSION" => {}
            other => {
                // a hostile file has a million of them: the names are capped, the lines of the known ones counted
                if aff.ignored.len() < limits::REPORT_NOTES || aff.ignored.contains_key(other) {
                    *aff.ignored.entry(other.chars().take(40).collect()).or_default() += 1;
                }
            }
        }
    }
    if matches!(open, Some((_, _, _, left)) if left > 0) {
        aff.note(text.lines().count(), "the last affix block is shorter than it says");
    }
    if !has_breaks {
        aff.breaks = vec!["-".into(), "^-".into(), "-$".into()];
    }
    Ok(aff)
}

#[cfg(test)]
#[path = "aff_test.rs"]
mod aff_test;
