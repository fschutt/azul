//! Corrections for a wrong word: a few, the likeliest first, within a limit of time.
//!
//! Small mistakes come first, each with a cost: another case, the dictionary's own table of mistakes (`REP`) and of letters that look
//! alike (`MAP`), two letters swapped, a neighbour on the keyboard, a letter too many, too few or wrong, a missing space. Every
//! candidate is looked up like a typed word, so compounds are corrected too. Then the words of the dictionary that are two or three
//! mistakes away are compared, with their endings. When the time is over, what was found is the answer.

use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use crate::{
    aff::Side,
    case::{cap_of, lower, title, upper, Cap},
    dict::{Dictionary, Hit, How, Steps},
    file::{mask, Entries},
    hash::FastHash,
    limits,
};

/// How much a call may give and cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuggestLimits {
    /// The most corrections.
    pub words: usize,
    /// The most candidates that are looked up.
    pub candidates: u32,
    /// The most time. A call ends at most one look after it.
    pub time: Duration,
}

impl Default for SuggestLimits {
    fn default() -> Self {
        SuggestLimits { words: 8, candidates: 20_000, time: Duration::from_millis(50) }
    }
}

mod cost {
    pub(super) const CASE: u32 = 10;
    pub(super) const TABLE: u32 = 20;
    pub(super) const ALIKE: u32 = 22;
    pub(super) const SWAP: u32 = 30;
    pub(super) const KEYBOARD: u32 = 32;
    pub(super) const DOUBLE: u32 = 34;
    pub(super) const OWN_WORD: u32 = 36;
    pub(super) const TOO_MANY: u32 = 40;
    pub(super) const TOO_FEW: u32 = 42;
    pub(super) const WRONG: u32 = 50;
    pub(super) const SPACE: u32 = 55;
    pub(super) const FAR: u32 = 60;
    /// For each mistake of a word that is more than one away.
    pub(super) const FAR_STEP: u32 = 12;
    /// People get the first letter right.
    pub(super) const FIRST_LETTER: u32 = 8;
    /// A small word that is only right with a capital letter.
    pub(super) const TITLE: u32 = 3;
}

/// The keys beside each other when the dictionary has no `KEY` line.
static QWERTY: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];
static QWERTZ: [&str; 3] = ["qwertzuiopü", "asdfghjklöä", "yxcvbnm"];

struct Search<'a> {
    dict: &'a Dictionary,
    cap: Cap,
    /// Cost, order, word.
    found: Vec<(u32, usize, String)>,
    tried: HashSet<String, FastHash>,
    left: u32,
    until: Instant,
    over: bool,
}

impl Search<'_> {
    /// Whether the time or the candidates are used up.
    fn out(&mut self) -> bool {
        self.over = self.over || self.left == 0 || Instant::now() >= self.until;
        self.over
    }

    fn right(&self, word: &str) -> bool {
        let mut steps = Steps(limits::STEPS_PER_CANDIDATE);
        // a missing space makes two words
        word.split(' ').all(|w| self.dict.judge(w, &mut steps) == Hit::Right { no_suggest: false })
    }

    /// Looks a candidate up, in the case the person typed. `false`: stop.
    fn offer(&mut self, word: &str, cost: u32) -> bool {
        if self.out() {
            return false;
        }
        if word.is_empty() {
            return true;
        }
        if !self.tried.insert(word.to_string()) {
            // the same word by a likelier mistake
            let word = self.dict.spoken(&match self.cap {
                Cap::Init => title(word),
                Cap::All => upper(word),
                Cap::None | Cap::Mixed => word.to_string(),
            });
            if let Some(old) = self.found.iter_mut().find(|(_, _, w)| *w == word) {
                old.0 = old.0.min(cost);
            }
            return true;
        }
        self.left -= 1;
        let (first, second) = match self.cap {
            Cap::Init => (title(word), None),
            Cap::All => (upper(word), None),
            // a German noun typed small
            Cap::None => (word.to_string(), Some(title(word)).filter(|t| t != word)),
            Cap::Mixed => (word.to_string(), None),
        };
        if self.right(&first) {
            self.keep(first, cost);
        } else if let Some(second) = second.filter(|t| self.right(t)) {
            self.keep(second, cost + cost::TITLE);
        }
        true
    }

    fn keep(&mut self, word: String, cost: u32) {
        let word = self.dict.spoken(&word);
        if let Some(old) = self.found.iter_mut().find(|(_, _, w)| *w == word) {
            old.0 = old.0.min(cost);
        } else {
            self.found.push((cost, self.found.len(), word));
        }
    }

    /// `chars` with `at..at + n` replaced by `with`.
    fn edit(&mut self, chars: &[char], at: usize, n: usize, with: &[char], cost: u32) -> bool {
        let first = if at == 0 && cost > cost::ALIKE { cost::FIRST_LETTER } else { 0 };
        let word: String = chars.iter().take(at).chain(with).chain(chars.iter().skip(at + n)).collect();
        self.offer(&word, cost + first)
    }

    /// The mistakes the dictionary names.
    fn tables(&mut self, base: &str) -> bool {
        let dict = self.dict;
        for (from, to) in &dict.tables.rep {
            let (at_start, rest) = from.strip_prefix('^').map_or((false, from.as_str()), |f| (true, f));
            let (at_end, from) = rest.strip_suffix('$').map_or((false, rest), |f| (true, f));
            if from.is_empty() {
                continue;
            }
            let to = to.replace('_', " ");
            for (at, _) in base.match_indices(from) {
                let (head, tail) = (base.get(..at).unwrap_or_default(), base.get(at + from.len()..).unwrap_or_default());
                if (at_start && !head.is_empty()) || (at_end && !tail.is_empty()) {
                    continue;
                }
                if !self.offer(&[head, &to, tail].concat(), cost::TABLE) {
                    return false;
                }
            }
        }
        // letters that look alike may be wrong at several places: gruesse, Grüße
        let mut words = vec![base.to_string()];
        let mut seen: HashSet<String, FastHash> = HashSet::default();
        for _ in 0..3 {
            let mut next = Vec::new();
            for word in &words {
                for group in &dict.tables.map {
                    for from in group {
                        for (at, _) in word.match_indices(from.as_str()) {
                            for to in group.iter().filter(|to| *to != from) {
                                let (head, tail) = (word.get(..at), word.get(at + from.len()..));
                                let changed = [head.unwrap_or_default(), to, tail.unwrap_or_default()].concat();
                                if seen.len() > 200 {
                                    return !self.over;
                                }
                                if seen.insert(changed.clone()) {
                                    if !self.offer(&changed, cost::ALIKE) {
                                        return false;
                                    }
                                    next.push(changed);
                                }
                            }
                        }
                    }
                }
            }
            words = next;
        }
        true
    }

    /// The keys beside `c`.
    fn neighbours(&self, c: char) -> Vec<char> {
        let own: Vec<Vec<char>> = self.dict.tables.key_rows.iter().map(|r| r.chars().collect()).collect();
        let mut out = Vec::new();
        if !own.is_empty() {
            for row in &own {
                for pair in row.windows(2) {
                    match pair {
                        [a, b] if *a == c => out.push(*b),
                        [a, b] if *b == c => out.push(*a),
                        _ => {}
                    }
                }
            }
            return out;
        }
        let rows = if self.dict.lang().starts_with("de") { &QWERTZ } else { &QWERTY };
        let rows: Vec<Vec<char>> = rows.iter().map(|r| r.chars().collect()).collect();
        for (y, row) in rows.iter().enumerate() {
            let Some(x) = row.iter().position(|k| *k == c) else { continue };
            let mut take = |row: Option<&Vec<char>>, x: Option<usize>| {
                out.extend(row.zip(x).and_then(|(row, x)| row.get(x)).copied());
            };
            take(Some(row), x.checked_sub(1));
            take(Some(row), Some(x + 1));
            let above = y.checked_sub(1).and_then(|y| rows.get(y));
            take(above, Some(x));
            take(above, Some(x + 1));
            take(rows.get(y + 1), x.checked_sub(1));
            take(rows.get(y + 1), Some(x));
        }
        out
    }

    /// One slip of the hand: two letters swapped, the key beside, a letter too many.
    fn slips(&mut self, base: &str) -> bool {
        let c: Vec<char> = base.chars().collect();
        let n = c.len();
        for i in 1..n {
            if let (Some(a), Some(b)) = (c.get(i - 1).copied(), c.get(i).copied()) {
                if a != b && !self.edit(&c, i - 1, 2, &[b, a], cost::SWAP) {
                    return false;
                }
            }
        }
        for (i, x) in c.iter().enumerate() {
            for k in self.neighbours(*x) {
                if !self.edit(&c, i, 1, &[k], cost::KEYBOARD) {
                    return false;
                }
            }
        }
        for (i, x) in c.iter().enumerate() {
            let twice = i > 0 && c.get(i - 1) == Some(x);
            if !self.edit(&c, i, 1, &[], if twice { cost::DOUBLE } else { cost::TOO_MANY }) {
                return false;
            }
            if x.is_alphabetic() && !self.edit(&c, i, 0, &[*x], cost::DOUBLE) {
                return false;
            }
        }
        true
    }

    /// Any letter missing or wrong, a missing space. Many candidates: the words of the list were compared before, so this finds what is
    /// not in the list, the compounds.
    fn letters(&mut self, base: &str) -> bool {
        let c: Vec<char> = base.chars().collect();
        let n = c.len();
        for i in 1..n {
            // no words of one letter: "a lot" is in the dictionary's own table
            if i > 1 && n - i > 1 && !self.edit(&c, i, 0, &[' '], cost::SPACE) {
                return false;
            }
        }
        // the letters of the language, the frequent ones first
        let mut letters: Vec<char> = Vec::new();
        for x in self.dict.tables.try_letters.chars().chain('a'..='z').flat_map(char::to_lowercase) {
            if (x.is_alphabetic() || x == '\'') && !letters.contains(&x) {
                letters.push(x);
            }
        }
        let vowel = |x: char| "aeiouyäöü".contains(x);
        for (rank, x) in letters.iter().enumerate() {
            let rare = u32::try_from(rank / 8).unwrap_or(0);
            for i in 0..=n {
                if !self.edit(&c, i, 0, &[*x], cost::TOO_FEW + rare) {
                    return false;
                }
            }
            for (i, old) in c.iter().enumerate() {
                let alike = if vowel(*x) && vowel(*old) { 6 } else { 0 };
                if old != x && !self.edit(&c, i, 1, &[*x], cost::WRONG - alike + rare) {
                    return false;
                }
            }
        }
        true
    }

    /// The words of the dictionary that are a few mistakes away, with their endings.
    fn far(&mut self, base: &str) {
        let word: Vec<char> = base.chars().collect();
        let n = word.len();
        let most = match n {
            0..=2 => return,
            3..=4 => 1,
            5..=9 => 2,
            _ => 3,
        };
        let bits = letter_bits(base.as_bytes());
        let mut best: Vec<(usize, usize, String, Entries<'_>)> = Vec::new();
        let mut table = Table::default();
        let mut root = Vec::new();
        for (i, (bytes, entries)) in self.dict.file.words().enumerate() {
            if i % 512 == 0 && self.out() {
                break;
            }
            // the word itself has about the same length; a word with an ending is longer, and its first letter is right
            let whole = bytes.len().abs_diff(base.len()) <= most * 2;
            let begins = same_start(bytes, base.as_bytes()) && bytes.len() < base.len() && bytes.len() + 6 + most >= n;
            if !whole && !begins {
                continue;
            }
            // a letter that only one of the two has costs a mistake
            let own = letter_bits(bytes);
            if (own & !bits).count_ones() as usize > most || (!begins && (bits & !own).count_ones() as usize > most) {
                continue;
            }
            let hidden = mask::FORBIDDEN | mask::NO_SUGGEST | mask::CAPITALS_ONLY | mask::ONLY_IN_COMPOUND;
            if entries.iter().all(|e| self.dict.file.mask(e) & hidden != 0) {
                continue;
            }
            let Ok(text) = std::str::from_utf8(bytes) else { continue };
            root.clear();
            root.extend(text.chars().flat_map(char::to_lowercase));
            let Some((whole, part)) = table.distance(&root, &word, most) else { continue };
            let score = whole.min(part * 2 + 1);
            let worst = best.last().map_or(usize::MAX, |b| b.0);
            if best.len() < limits::SUGGEST_ROOTS || score < worst {
                let at = best.partition_point(|b| b.0 <= score);
                best.insert(at, (score, whole, text.to_string(), entries));
                best.truncate(limits::SUGGEST_ROOTS);
            }
        }
        let dict = self.dict;
        for (_, whole, root, entries) in best {
            if whole <= most && !self.near(&root, whole, &word) {
                return;
            }
            for flag in entries.iter().flat_map(|e| dict.file.flags_of(e)) {
                for (side, list) in [(Side::Suffix, &dict.suffixes), (Side::Prefix, &dict.prefixes)] {
                    for affix in list.with_flag(flag) {
                        if self.out() {
                            return;
                        }
                        let Some(form) = affix.apply(side, &root) else { continue };
                        let small: Vec<char> = form.chars().flat_map(char::to_lowercase).collect();
                        if let Some((d, _)) = table.distance(&small, &word, most).filter(|(d, _)| *d <= most) {
                            if !self.near(&form, d, &word) {
                                return;
                            }
                        }
                    }
                }
            }
        }
    }

    fn near(&mut self, form: &str, distance: usize, word: &[char]) -> bool {
        let same_start = form.chars().flat_map(char::to_lowercase).next() == word.first().copied();
        let first = if same_start { 0 } else { cost::FIRST_LETTER };
        let cost = match u32::try_from(distance).unwrap_or(u32::MAX) {
            // which mistake it is, is told when the mistakes of the hand come to it
            0 | 1 => cost::WRONG,
            far => cost::FAR.saturating_add(far.saturating_mul(cost::FAR_STEP)),
        };
        self.offer(form, cost.saturating_add(first))
    }
}

/// Which of the 26 letters a word has; every other letter is one more.
fn letter_bits(word: &[u8]) -> u32 {
    word.iter().fold(0, |bits, b| bits | if b.is_ascii_alphabetic() { 1 << ((b | 0x20) - b'a') } else { 1 << 26 })
}

/// Whether two words begin with the same letter, small or not: the letters of Latin-1 differ in the same bit as those of ASCII.
fn same_start(a: &[u8], b: &[u8]) -> bool {
    let first = |w: &[u8]| match w {
        [a, b, ..] if !a.is_ascii() => (*a, *b | 0x20),
        [a, ..] => (*a | 0x20, 0),
        [] => (0, 0),
    };
    first(a) == first(b)
}

/// The rows of the edit distance, kept for the next word.
#[derive(Default)]
struct Table {
    before: Vec<usize>,
    last: Vec<usize>,
    this: Vec<usize>,
}

impl Table {
    /// The mistakes between `a` and `b` (a letter too many, too few, wrong, or two swapped), and between `a` and the best beginning of
    /// `b`. `None` when both are more than `most`; a distance above `most` is only that, not the exact one.
    fn distance(&mut self, a: &[char], b: &[char], most: usize) -> Option<(usize, usize)> {
        const FAR: usize = usize::MAX / 2;
        let get = |row: &[usize], at: usize| row.get(at).copied().unwrap_or(FAR);
        self.last.clear();
        self.last.extend(0..=b.len());
        self.before.clear();
        self.before.resize(b.len() + 1, FAR);
        for (i, x) in a.iter().enumerate() {
            // only the places at most `most` beside the diagonal can be near enough
            let from = i.saturating_sub(most);
            let to = (i + most + 1).min(b.len());
            self.this.clear();
            self.this.resize(b.len() + 1, FAR);
            if let Some(slot) = self.this.first_mut() {
                *slot = i + 1;
            }
            let mut least = i + 1;
            for (j, y) in b.iter().enumerate().take(to).skip(from) {
                let mut d = (get(&self.last, j) + usize::from(x != y))
                    .min(get(&self.last, j + 1) + 1)
                    .min(get(&self.this, j) + 1);
                if i > 0 && j > 0 && a.get(i - 1) == Some(y) && b.get(j - 1) == Some(x) {
                    d = d.min(get(&self.before, j - 1) + 1);
                }
                least = least.min(d);
                if let Some(slot) = self.this.get_mut(j + 1) {
                    *slot = d;
                }
            }
            // a swap may still use the row before
            if least > most && self.last.iter().all(|d| *d > most) {
                return None;
            }
            std::mem::swap(&mut self.before, &mut self.last);
            std::mem::swap(&mut self.last, &mut self.this);
        }
        let whole = self.last.last().copied()?;
        let part = self.last.iter().copied().min()?;
        (part <= most).then_some((whole, part))
    }
}

impl Dictionary {
    /// Corrections for `word`, best first. A word that is right gets none.
    #[must_use]
    pub fn suggest(&self, word: &str, limits: &SuggestLimits) -> Vec<String> {
        self.suggest_with(word, std::iter::empty(), limits)
    }

    /// [`Dictionary::suggest`] with the person's own words among the candidates.
    #[must_use]
    pub fn suggest_with<'a>(
        &self,
        word: &str,
        own: impl Iterator<Item = &'a str>,
        limits: &SuggestLimits,
    ) -> Vec<String> {
        let start = Instant::now();
        let word = self.normal(word).replace('’', "'");
        let letters = word.chars().count();
        if letters == 0 || letters > limits::SUGGEST_CHARS || limits.words == 0 {
            return Vec::new();
        }
        if self.judge(&word, &mut Steps::new()).is_right() {
            return Vec::new();
        }
        // one wrong part of E-Mail-Adrese: the others stay as they are
        let parts: Vec<&str> = word.split('-').collect();
        if parts.len() > 1 {
            let mut wrong = parts.iter().enumerate().filter(|(_, p)| {
                p.chars().count() > 1 && !self.judge(p, &mut Steps(limits::STEPS_PER_CANDIDATE)).is_right()
            });
            if let (Some((at, part)), None) = (wrong.next(), wrong.next()) {
                let fixed = self.search(part, own, limits, start);
                return fixed
                    .into_iter()
                    .map(|f| {
                        let mut parts = parts.clone();
                        if let Some(slot) = parts.get_mut(at) {
                            *slot = &f;
                        }
                        parts.join("-")
                    })
                    .collect();
            }
        }
        self.search(&word, own, limits, start)
    }

    fn search<'a>(
        &self,
        word: &str,
        own: impl Iterator<Item = &'a str>,
        limits: &SuggestLimits,
        start: Instant,
    ) -> Vec<String> {
        let cap = cap_of(word);
        let mut search = Search {
            dict: self,
            cap,
            found: Vec::new(),
            tried: HashSet::default(),
            left: limits.candidates,
            until: start + limits.time,
            over: false,
        };
        let small = lower(word);
        for other in [small.clone(), title(&small)] {
            if other != word && search.right(&other) {
                search.keep(other, cost::CASE);
            }
        }
        // capitals only for a word that is written so (usa: USA), or every word would be offered in them
        let capitals = upper(&small);
        if capitals != word && self.simple(&capitals, How::TYPED, &mut Steps::new()) == (Hit::Right { no_suggest: false }) {
            search.keep(capitals, cost::CASE);
        }
        // a word of mixed case is a name (keep it), or a slip of the shift key (the small letters)
        let base = if cap == Cap::Mixed { word } else { &small };
        let mut table = Table::default();
        let typed: Vec<char> = small.chars().collect();
        for own in own.take(limits::PERSONAL_WORDS) {
            if own.len().abs_diff(small.len()) > 4 {
                continue;
            }
            if search.out() {
                break;
            }
            let letters: Vec<char> = lower(own).chars().collect();
            let most = if typed.len() < 5 { 1 } else { 2 };
            if let Some((d, _)) = table.distance(&letters, &typed, most).filter(|(d, _)| *d <= most) {
                let more = u32::try_from(d).unwrap_or(0) * cost::FAR_STEP;
                let own = if cap == Cap::All { upper(own) } else { own.to_string() };
                search.keep(own, cost::OWN_WORD + more);
            }
        }
        // the likely and cheap ones first, for the time may end at any of them
        let mut go = search.tables(base) && search.slips(base);
        if go {
            search.far(&small);
            go = !search.over && search.letters(base);
        }
        if go && cap == Cap::Mixed && search.found.is_empty() {
            search.cap = Cap::None;
            search.tried.clear();
            let _ = search.tables(&small) && search.slips(&small) && search.letters(&small);
        }
        let mut found = search.found;
        found.sort_by_key(|(cost, order, _)| (*cost, *order));
        found.into_iter().map(|(_, _, word)| word).filter(|w| w != word).take(limits.words).collect()
    }
}

#[cfg(test)]
#[path = "suggest_test.rs"]
mod suggest_test;
