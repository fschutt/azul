//! A loaded dictionary: is this word right?

use std::{borrow::Cow, collections::HashMap, path::Path};

use crate::{
    aff::Side,
    affix::{Affix, Affixes},
    build::{compile, Report, Source},
    case::{cap_of, lower, title, title_parts, Cap},
    error::SpellError,
    file::{mask, option, Compiled, Meta, Tables},
    hash::FastHash,
    limits,
    words::nfc,
};

/// What the dictionary says of a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Right,
    Wrong,
    /// Too long, or too much work ([`limits::STEPS_PER_WORD`]): nobody marks it.
    Unsure,
}

/// The answer of one look, with what the suggestions need to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hit {
    No,
    Right { no_suggest: bool },
    /// The dictionary names this word as a mistake.
    Forbidden,
    Unsure,
}

impl Hit {
    pub(crate) fn is_right(self) -> bool {
        matches!(self, Hit::Right { .. })
    }
}

/// How the word at hand was made from the typed one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct How {
    /// As it was typed: a word that keeps its case is right.
    pub typed: bool,
    /// The text is in capitals.
    pub capitals: bool,
    /// A word that keeps its case is right in this other case: the rule of the sharp s.
    pub sharp: bool,
}

impl How {
    pub(crate) const TYPED: How = How { typed: true, capitals: false, sharp: false };
}

/// The looks one word may still cost.
#[derive(Debug)]
pub(crate) struct Steps(pub u32);

impl Steps {
    pub(crate) fn new() -> Steps {
        Steps(limits::STEPS_PER_WORD)
    }
    /// `false` when there is none left.
    pub(crate) fn take(&mut self) -> bool {
        self.0 = self.0.saturating_sub(1);
        self.0 > 0
    }
    pub(crate) fn out(&self) -> bool {
        self.0 == 0
    }
}

/// One way to read a word: a root and its affixes.
pub(crate) struct Form<'a> {
    pub root_mask: u16,
    pub prefix: Option<&'a Affix>,
    /// The outer suffix.
    pub suffix: Option<&'a Affix>,
    /// The suffix between the root and the outer one.
    pub inner: Option<&'a Affix>,
}

impl Form<'_> {
    pub(crate) fn prefix_mask(&self) -> u16 {
        self.prefix.map_or(0, |a| a.mask)
    }
    pub(crate) fn suffix_mask(&self) -> u16 {
        self.suffix.map_or(0, |a| a.mask) | self.inner.map_or(0, |a| a.mask)
    }
    pub(crate) fn all(&self) -> u16 {
        self.root_mask | self.prefix_mask() | self.suffix_mask()
    }

    /// Whether the affixes may stand together: one that needs another has it, a circumfix has both halves.
    fn whole(&self) -> bool {
        let free = |a: Option<&Affix>| a.is_some_and(|a| a.mask & mask::NEED_AFFIX == 0);
        let needs = if self.prefix.is_none() && self.suffix.is_none() {
            self.root_mask & mask::NEED_AFFIX == 0
        } else {
            free(self.prefix) || free(self.suffix) || free(self.inner)
        };
        needs && (self.prefix_mask() & mask::CIRCUMFIX) == (self.suffix_mask() & mask::CIRCUMFIX)
    }

    /// Whether the case of the text allows this root.
    fn case(&self, how: How) -> bool {
        (self.root_mask & mask::CAPITALS_ONLY == 0 || how.capitals)
            && (self.root_mask & mask::KEEP_CASE == 0 || how.typed || how.sharp)
    }

    pub(crate) fn sound(&self, how: How) -> bool {
        self.whole() && self.case(how)
    }
}

/// A replacement table, found by the first letter.
#[derive(Debug, Default)]
struct Conversion(HashMap<char, Vec<(Box<str>, Box<str>)>, FastHash>);

impl Conversion {
    fn new(rows: &[(String, String)]) -> Conversion {
        let mut out: HashMap<char, Vec<(Box<str>, Box<str>)>, FastHash> = HashMap::default();
        for (from, to) in rows {
            if let Some(c) = from.chars().next() {
                out.entry(c).or_default().push((from.as_str().into(), to.as_str().into()));
            }
        }
        // the longest text wins
        out.values_mut().for_each(|v| v.sort_by_key(|(from, _)| std::cmp::Reverse(from.len())));
        Conversion(out)
    }

    fn apply<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if self.0.is_empty() || !text.chars().any(|c| self.0.contains_key(&c)) {
            return Cow::Borrowed(text);
        }
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            let hit = self.0.get(&c).and_then(|rows| rows.iter().find(|(from, _)| rest.starts_with(&**from)));
            let used = match hit {
                Some((from, to)) => {
                    out.push_str(to);
                    from.len()
                }
                None => {
                    out.push(c);
                    c.len_utf8()
                }
            };
            rest = rest.get(used..).unwrap_or_default();
        }
        Cow::Owned(out)
    }
}

/// A dictionary, ready to use from any thread.
#[derive(Debug)]
pub struct Dictionary {
    pub(crate) file: Compiled,
    pub(crate) prefixes: Affixes,
    pub(crate) suffixes: Affixes,
    /// Without the affixes, which moved into the two lists above.
    pub(crate) tables: Tables,
    input: Conversion,
    output: Conversion,
}

/// `head` and `tail` as one text, without a copy when one is empty.
fn join<'a>(head: &'a str, tail: &'a str) -> Cow<'a, str> {
    match (head.is_empty(), tail.is_empty()) {
        (true, _) => Cow::Borrowed(tail),
        (_, true) => Cow::Borrowed(head),
        _ => Cow::Owned([head, tail].concat()),
    }
}

impl Dictionary {
    /// Reads a compiled dictionary ([`compile`]).
    ///
    /// # Errors
    /// [`SpellError::Damaged`] and [`SpellError::OtherVersion`]: compile the sources again.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Dictionary, SpellError> {
        let (file, mut tables) = Compiled::read(bytes)?;
        let rows = std::mem::take(&mut tables.affixes);
        Ok(Dictionary {
            prefixes: Affixes::new(Side::Prefix, &rows, &file),
            suffixes: Affixes::new(Side::Suffix, &rows, &file),
            input: Conversion::new(&tables.iconv),
            output: Conversion::new(&tables.oconv),
            file,
            tables,
        })
    }

    /// Compiles and loads at once: for tests and for a dictionary that is not kept.
    ///
    /// # Errors
    /// What [`compile`] refuses.
    pub fn build(source: &Source<'_>) -> Result<(Dictionary, Report), SpellError> {
        let (bytes, report) = compile(source)?;
        Ok((Dictionary::from_bytes(bytes)?, report))
    }

    /// Loads the compiled file at `path`. It reads the whole file: call it from a worker thread ([`crate::background`]).
    ///
    /// # Errors
    /// The disk's, and those of [`Dictionary::from_bytes`].
    pub fn open(path: &Path) -> Result<Dictionary, SpellError> {
        let bytes = crate::store::read_capped(path, limits::COMPILED_BYTES, "compiled dictionary")?;
        Dictionary::from_bytes(bytes)
    }

    /// What the dictionary says about itself.
    #[must_use]
    pub fn meta(&self) -> &Meta {
        &self.file.meta
    }

    /// `de_DE`, `en_US`.
    #[must_use]
    pub fn lang(&self) -> &str {
        &self.file.meta.lang
    }

    /// About how many bytes of memory the dictionary holds.
    #[must_use]
    pub fn memory_bytes(&self) -> usize {
        self.file.len() + self.prefixes.memory() + self.suffixes.memory()
    }

    pub(crate) fn option(&self, bit: u16) -> bool {
        self.tables.options & bit != 0
    }

    /// The text as a person reads it: a suggestion through the dictionary's output table.
    pub(crate) fn spoken(&self, word: &str) -> String {
        self.output.apply(word).into_owned()
    }

    /// The word as the dictionary writes it: composed letters, no soft hyphens, the dictionary's input table.
    pub(crate) fn normal<'a>(&self, word: &'a str) -> Cow<'a, str> {
        let word = match nfc(word) {
            w if w.contains(['\u{ad}', '\u{200b}', '\u{200c}', '\u{200d}', '\u{2060}']) => {
                Cow::Owned(w.replace(['\u{ad}', '\u{200b}', '\u{200c}', '\u{200d}', '\u{2060}'], ""))
            }
            w => w,
        };
        // a hyphen that is none on the keyboard: U+2010, and U+2011 that does not break
        let word = if word.contains(['\u{2010}', '\u{2011}']) { Cow::Owned(word.replace(['\u{2010}', '\u{2011}'], "-")) } else { word };
        match word {
            Cow::Borrowed(w) => self.input.apply(w),
            Cow::Owned(w) => Cow::Owned(self.input.apply(&w).into_owned()),
        }
    }

    /// Whether `word` is right. A word, not a text: [`crate::words`] cuts a text into words.
    #[must_use]
    pub fn check(&self, word: &str) -> Verdict {
        self.check_joined(word, false, false)
    }

    /// [`Dictionary::check`] for a word with a hyphen before or behind it that stands for a left-out half, as in
    /// `Haus- und Gartentür` and `Obstbäume und -sträucher`: half a compound is right there.
    #[must_use]
    pub fn check_joined(&self, word: &str, hyphen_before: bool, hyphen_after: bool) -> Verdict {
        match self.hit_joined(word, hyphen_before, hyphen_after) {
            Hit::Right { .. } => Verdict::Right,
            Hit::Unsure => Verdict::Unsure,
            Hit::No | Hit::Forbidden => Verdict::Wrong,
        }
    }

    /// [`Dictionary::check_joined`], with the words the dictionary names as mistakes told from those it does not know.
    pub(crate) fn hit_joined(&self, word: &str, hyphen_before: bool, hyphen_after: bool) -> Hit {
        if word.chars().count() > limits::WORD_CHARS {
            return Hit::Unsure;
        }
        let mut steps = Steps::new();
        let hit = self.judge(word, &mut steps);
        match hit {
            Hit::No if hyphen_before || hyphen_after => {
                let word = self.normal(word);
                match self.half(&word, hyphen_before, hyphen_after, &mut steps) {
                    Hit::No => hit,
                    half => half,
                }
            }
            hit => hit,
        }
    }

    /// Everything [`Dictionary::check`] does, with the inner answer.
    pub(crate) fn judge(&self, word: &str, steps: &mut Steps) -> Hit {
        let word = self.normal(word);
        let hit = self.judge_normal(&word, steps);
        if hit == Hit::No && word.contains('’') {
            return self.judge_normal(&word.replace('’', "'"), steps);
        }
        hit
    }

    fn judge_normal(&self, word: &str, steps: &mut Steps) -> Hit {
        match self.cased(word, steps) {
            Hit::No => self.broken(word, steps),
            hit => hit,
        }
    }

    /// A half of a compound: `Haustür-`, `-schlüssel`.
    fn half(&self, word: &str, before: bool, after: bool, steps: &mut Steps) -> Hit {
        let title = title(word);
        let tries: &[&str] = if before { &[word, &title] } else { &[word] };
        for w in tries {
            let hit = self.whole(w, How::TYPED, steps);
            if hit != Hit::No {
                return hit;
            }
        }
        self.compound(word, How::TYPED, before, after, steps)
    }

    /// The word in the cases its own allows.
    fn cased(&self, word: &str, steps: &mut Steps) -> Hit {
        let cap = cap_of(word);
        let hit = self.whole(word, How { capitals: cap == Cap::All, ..How::TYPED }, steps);
        if hit != Hit::No || matches!(cap, Cap::None | Cap::Mixed) {
            return hit;
        }
        let small = lower(word);
        let sharps = self.option(option::SHARP_S);
        let try_one = |w: &str, steps: &mut Steps| {
            let sharp = sharps && w.contains('ß') && (cap == Cap::Init || !word.contains('ß'));
            self.whole(w, How { typed: false, capitals: cap == Cap::All, sharp }, steps)
        };
        let mut last = try_one(&small, steps);
        if last != Hit::No || cap == Cap::Init {
            return last;
        }
        let parts = title_parts(&small);
        for w in [title(&small), parts] {
            last = try_one(&w, steps);
            if last != Hit::No {
                return last;
            }
        }
        if sharps {
            for small in sharp_forms(&small) {
                for w in [title(&small), small] {
                    last = try_one(&w, steps);
                    if last != Hit::No {
                        return last;
                    }
                }
            }
        }
        last
    }

    /// The word cut where the dictionary breaks words (`-`): every part must be right.
    fn broken(&self, typed: &str, steps: &mut Steps) -> Hit {
        let mut word = typed;
        for pattern in &self.tables.breaks {
            if let Some(start) = pattern.strip_prefix('^') {
                word = word.strip_prefix(start).filter(|w| !w.is_empty()).unwrap_or(word);
            } else if let Some(end) = pattern.strip_suffix('$') {
                word = word.strip_suffix(end).filter(|w| !w.is_empty()).unwrap_or(word);
            }
        }
        // where a part ends, and where the next one starts
        let mut cuts: Vec<(usize, usize)> = Vec::new();
        for pattern in self.tables.breaks.iter().filter(|p| !p.starts_with('^') && !p.ends_with('$')) {
            cuts.extend(word.match_indices(pattern.as_str()).map(|(at, _)| (at, at + pattern.len())));
        }
        cuts.retain(|(end, start)| *end > 0 && *start < word.len());
        cuts.sort_unstable();
        cuts.dedup();
        // a part may start at each of these, and everything before it is right; whether one of those parts is never suggested
        let mut starts: Vec<(usize, bool)> = vec![(0, false)];
        let mut unsure = false;
        for (end, next) in cuts.into_iter().chain([(word.len(), word.len())]) {
            let last = end == word.len();
            let mut good = None;
            for (start, hidden) in &starts {
                if steps.out() {
                    return Hit::Unsure;
                }
                // the whole word was looked at before
                if *start == 0 && last && word.len() == typed.len() {
                    continue;
                }
                let Some(part) = word.get(*start..end).filter(|p| !p.is_empty()) else { continue };
                let mut hit = self.cased(part, steps);
                if hit == Hit::No && word.get(end..next) == Some("-") {
                    hit = self.half(part, false, true, steps);
                }
                match hit {
                    Hit::Right { no_suggest } => {
                        good = Some(*hidden || no_suggest);
                        break;
                    }
                    Hit::Unsure => unsure = true,
                    Hit::No | Hit::Forbidden => {}
                }
            }
            match good {
                Some(no_suggest) if last => return Hit::Right { no_suggest },
                Some(hidden) => starts.push((next, hidden)),
                None => {}
            }
        }
        if unsure || steps.out() {
            Hit::Unsure
        } else {
            Hit::No
        }
    }

    /// The word exactly as written: with affixes, as a compound, by a compound rule.
    pub(crate) fn whole(&self, word: &str, how: How, steps: &mut Steps) -> Hit {
        let hit = self.simple(word, how, steps);
        if hit != Hit::No {
            return hit;
        }
        let hit = self.compound(word, how, false, false, steps);
        if hit != Hit::No {
            return hit;
        }
        self.by_rule(word, steps)
    }

    /// The word exactly as written, not as a compound.
    pub(crate) fn simple(&self, word: &str, how: How, steps: &mut Steps) -> Hit {
        if let Some(first) = self.file.find(word).and_then(|e| e.iter().next()) {
            if self.file.mask(first) & mask::FORBIDDEN != 0 {
                return Hit::Forbidden;
            }
        }
        let mut hit = Hit::No;
        self.forms(word, steps, &mut |form| {
            if !form.sound(how) || form.all() & mask::ONLY_IN_COMPOUND != 0 {
                return false;
            }
            if form.root_mask & mask::FORBIDDEN != 0 {
                hit = Hit::Forbidden;
                return false;
            }
            hit = Hit::Right { no_suggest: form.all() & mask::NO_SUGGEST != 0 };
            true
        });
        if hit == Hit::No && steps.out() {
            return Hit::Unsure;
        }
        hit
    }

    /// Gives `f` every way to read `word` as a root with affixes, until it answers `true`.
    pub(crate) fn forms(&self, word: &str, steps: &mut Steps, f: &mut dyn FnMut(&Form<'_>) -> bool) -> bool {
        if !steps.take() {
            return false;
        }
        let bare = |root| Form { root_mask: self.file.mask(root), prefix: None, suffix: None, inner: None };
        if self.file.find(word).is_some_and(|e| e.iter().any(|root| f(&bare(root)))) {
            return true;
        }
        if self.suffixed(word, None, steps, f) {
            return true;
        }
        for prefix in self.prefixes.matching(word) {
            if !steps.take() {
                return false;
            }
            let Some(rest) = word.get(prefix.add.len()..) else { continue };
            if rest.is_empty() && !self.option(option::FULL_STRIP) {
                continue;
            }
            let stem = join(&prefix.strip, rest);
            if !prefix.fits(Side::Prefix, &stem) {
                continue;
            }
            let found = self.file.find(&stem).is_some_and(|e| {
                e.iter().any(|root| self.file.has(root, prefix.flag) && f(&Form { prefix: Some(prefix), ..bare(root) }))
            });
            if found || (prefix.cross && self.suffixed(&stem, Some(prefix), steps, f)) {
                return true;
            }
        }
        false
    }

    /// The part of [`Dictionary::forms`] with a suffix, or two.
    fn suffixed(
        &self,
        word: &str,
        prefix: Option<&Affix>,
        steps: &mut Steps,
        f: &mut dyn FnMut(&Form<'_>) -> bool,
    ) -> bool {
        let file = &self.file;
        let full = self.option(option::FULL_STRIP);
        for suffix in self.suffixes.matching(word) {
            if !steps.take() {
                return false;
            }
            if prefix.is_some() && !suffix.cross {
                continue;
            }
            let Some(stem) = stem_of(word, suffix, full) else { continue };
            // a prefix may be allowed by the root or by a suffix, a suffix by the root or by the prefix
            let found = file.find(&stem).is_some_and(|e| {
                e.iter().any(|root| {
                    (file.has(root, suffix.flag) || prefix.is_some_and(|p| file.has(p.set, suffix.flag)))
                        && prefix.is_none_or(|p| file.has(root, p.flag) || file.has(suffix.set, p.flag))
                        && f(&Form { root_mask: file.mask(root), prefix, suffix: Some(suffix), inner: None })
                })
            });
            if found {
                return true;
            }
            if !suffix.outer {
                continue;
            }
            for inner in self.suffixes.matching(&stem) {
                if !steps.take() {
                    return false;
                }
                if !file.has(inner.set, suffix.flag) || (prefix.is_some() && !inner.cross) {
                    continue;
                }
                let Some(stem) = stem_of(&stem, inner, full) else { continue };
                let found = file.find(&stem).is_some_and(|e| {
                    e.iter().any(|root| {
                        (file.has(root, inner.flag) || prefix.is_some_and(|p| file.has(p.set, inner.flag)))
                            && prefix.is_none_or(|p| {
                                file.has(root, p.flag) || file.has(inner.set, p.flag) || file.has(suffix.set, p.flag)
                            })
                            && f(&Form {
                                root_mask: file.mask(root),
                                prefix,
                                suffix: Some(suffix),
                                inner: Some(inner),
                            })
                    })
                });
                if found {
                    return true;
                }
            }
        }
        false
    }
}

/// `word` without `suffix`, when the suffix may stand there.
fn stem_of<'a>(word: &'a str, suffix: &'a Affix, full_strip: bool) -> Option<Cow<'a, str>> {
    let rest = word.get(..word.len().checked_sub(suffix.add.len())?)?;
    if rest.is_empty() && !full_strip {
        return None;
    }
    let stem = join(rest, &suffix.strip);
    suffix.fits(Side::Suffix, &stem).then_some(stem)
}

/// `strasse`: `straße`. Every choice of the first few `ss` as a sharp s, at least one of them.
fn sharp_forms(word: &str) -> Vec<String> {
    let mut places = Vec::new();
    let mut from = 0;
    while let Some(at) = word.get(from..).and_then(|w| w.find("ss")) {
        places.push(from + at);
        from += at + 2;
        if places.len() == limits::SHARP_PAIRS {
            break;
        }
    }
    let mut out = Vec::new();
    for choice in 1u32..1 << places.len() {
        let mut w = String::with_capacity(word.len());
        let mut from = 0;
        for (i, place) in places.iter().enumerate() {
            if choice & (1 << i) != 0 {
                w.push_str(word.get(from..*place).unwrap_or_default());
                w.push('ß');
                from = place + 2;
            }
        }
        w.push_str(word.get(from..).unwrap_or_default());
        out.push(w);
    }
    out
}

#[cfg(test)]
#[path = "dict_test.rs"]
mod dict_test;
