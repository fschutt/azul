//! Compound words: `Haustürschlüssel` from `Haus`, `tür` and `schlüssel`, by the flags of the dictionary, and `21st` by its rules.
//!
//! Without an affix a part must have the flag of its place (begin, middle, end) or the one for every place. A suffix stands at the
//! end of a compound and a prefix at its beginning, unless the dictionary permits the affix inside: that is how the linking letters of
//! German come in (`Arbeit` + `s` + `zeit`), as suffixes that are right only inside a compound.

use std::collections::HashSet;

use crate::{
    dict::{Dictionary, Hit, How, Steps},
    file::{mask, option},
    hash::FastHash,
};

/// The place of a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pos {
    Begin,
    Middle,
    End,
}

struct Walk<'a> {
    dict: &'a Dictionary,
    word: &'a str,
    /// Where a letter starts, and the end.
    cuts: Vec<usize>,
    how: How,
    /// The first part is no beginning (`-schlüssel`), the last part no end (`Haustür-`).
    open: (bool, bool),
    /// Places nothing right starts at, with what else that depends on.
    failed: HashSet<(usize, usize, usize), FastHash>,
}

fn cuts(word: &str) -> Vec<usize> {
    word.char_indices().map(|(at, _)| at).chain([word.len()]).collect()
}

impl<'a> Walk<'a> {
    fn piece(&self, from: usize, to: usize) -> Option<&'a str> {
        self.word.get(*self.cuts.get(from)?..*self.cuts.get(to)?)
    }

    /// Whether two parts may stand side by side; `at` is the letter the second one starts with.
    fn joint(&self, at: usize, before: &str, after: &str) -> bool {
        let d = self.dict;
        if d.option(option::CHECK_DUP) && before == after {
            return false;
        }
        let (Some(a), Some(b)) = (before.chars().next_back(), after.chars().next()) else { return false };
        if d.option(option::CHECK_CASE) && a.is_alphabetic() && b.is_alphabetic() && (a.is_uppercase() || b.is_uppercase()) {
            return false;
        }
        if d.option(option::CHECK_TRIPLE) && a == b {
            // the third one may lie in a part further away: the parts can have one letter
            let same = |at: Option<usize>| {
                at.and_then(|at| self.piece(at, at + 1)).is_some_and(|c| c.chars().eq([a]))
            };
            if same(at.checked_sub(2)) || same(Some(at + 1)) {
                return false;
            }
        }
        !d.tables.compound_patterns.iter().any(|(end, begin)| before.ends_with(end.as_str()) && after.starts_with(begin.as_str()))
    }

    /// The meanings of the parts from the letter `from` on, when they are right to the end.
    fn go(&mut self, from: usize, before: Option<usize>, parts: usize, steps: &mut Steps) -> Option<u16> {
        let d = self.dict;
        let min = usize::from(d.tables.compound_min).max(1);
        let max = usize::from(d.tables.compound_word_max);
        if max != 0 && parts >= max {
            return None;
        }
        let key = (
            from,
            if d.option(option::CHECK_DUP) || !d.tables.compound_patterns.is_empty() { before.map_or(0, |b| b + 1) } else { 0 },
            if max == 0 { 0 } else { parts },
        );
        if self.failed.contains(&key) {
            return None;
        }
        let n = self.cuts.len() - 1;
        for to in from + min..=n {
            if to < n && n - to < min {
                continue;
            }
            let pos = match (from == 0 && !self.open.0, to == n && !self.open.1) {
                (true, true) => continue,
                (true, false) => Pos::Begin,
                (false, true) => Pos::End,
                (false, false) => Pos::Middle,
            };
            let Some(piece) = self.piece(from, to) else { continue };
            if let Some(before) = before.and_then(|b| self.piece(b, from)) {
                if !self.joint(from, before, piece) {
                    continue;
                }
            }
            let Some(mask) = d.part(piece, pos, self.how, steps) else {
                if steps.out() {
                    return None;
                }
                continue;
            };
            if to == n {
                // a word that was made small for the look had its capital letter
                if mask & mask::FORCE_CAPITAL != 0 && self.how.typed && !self.word.chars().next().is_some_and(char::is_uppercase) {
                    continue;
                }
                return Some(mask);
            }
            if let Some(rest) = self.go(to, Some(from), parts + 1, steps) {
                return Some(rest | mask);
            }
        }
        self.failed.insert(key);
        None
    }
}

impl Dictionary {
    /// Whether `piece` may stand at `pos` of a compound; what its flags say.
    fn part(&self, piece: &str, pos: Pos, how: How, steps: &mut Steps) -> Option<u16> {
        let (here, elsewhere) = match pos {
            Pos::Begin => (mask::BEGIN, mask::MIDDLE | mask::END),
            Pos::Middle => (mask::MIDDLE, mask::BEGIN | mask::END),
            Pos::End => (mask::END, mask::BEGIN | mask::MIDDLE),
        };
        let here = here | mask::COMPOUND;
        let mut out = None;
        self.forms(piece, steps, &mut |form| {
            let (prefix, suffix) = (form.prefix_mask(), form.suffix_mask());
            // an affix that is made for another place of a compound
            let foreign = |affix: u16| affix & elsewhere != 0 && affix & here == 0;
            if !form.sound(how)
                || form.root_mask & (mask::FORBIDDEN | mask::CAPITALS_ONLY) != 0
                || (prefix | suffix) & mask::NO_COMPOUND != 0
                || (form.root_mask & mask::NO_COMPOUND != 0 && pos != Pos::End)
                || form.all() & here == 0
                || foreign(prefix)
                || foreign(suffix)
                || (form.suffix.is_some() && pos != Pos::End && suffix & mask::PERMIT == 0)
                || (form.prefix.is_some() && pos != Pos::Begin && prefix & mask::PERMIT == 0)
            {
                return false;
            }
            out = Some(form.all());
            true
        });
        out
    }

    /// The word as a compound. `open_start`, `open_end`: a hyphen stands for the parts that are missing there.
    pub(crate) fn compound(&self, word: &str, how: How, open_start: bool, open_end: bool, steps: &mut Steps) -> Hit {
        if !self.option(option::COMPOUNDS) {
            return Hit::No;
        }
        let mut walk = Walk {
            dict: self,
            word,
            cuts: cuts(word),
            how,
            open: (open_start, open_end),
            failed: HashSet::default(),
        };
        let Some(mask) = walk.go(0, None, 0, steps) else {
            return if steps.out() { Hit::Unsure } else { Hit::No };
        };
        if self.option(option::CHECK_REP) && self.is_one_mistake_off(word, how, steps) {
            return Hit::No;
        }
        Hit::Right { no_suggest: mask & mask::NO_SUGGEST != 0 }
    }

    /// Whether a usual mistake (a `REP` line) turns a word of the dictionary into this compound.
    fn is_one_mistake_off(&self, word: &str, how: How, steps: &mut Steps) -> bool {
        self.tables.rep.iter().any(|(from, to)| {
            !from.is_empty()
                && word.match_indices(from.as_str()).any(|(at, _)| {
                    let (head, tail) = (word.get(..at), word.get(at + from.len()..));
                    let fixed = [head.unwrap_or_default(), to, tail.unwrap_or_default()].concat();
                    self.simple(&fixed, how, steps).is_right()
                })
        })
    }

    /// The word by a `COMPOUNDRULE`: parts that stand in the word list as they are, with flags in the order of the rule.
    pub(crate) fn by_rule(&self, word: &str, steps: &mut Steps) -> Hit {
        if self.tables.compound_rules.is_empty() {
            return Hit::No;
        }
        let cuts = cuts(word);
        let n = cuts.len() - 1;
        let min = usize::from(self.tables.compound_min).max(1);
        for rule in &self.tables.compound_rules {
            let mut seen: HashSet<(usize, usize), FastHash> = HashSet::default();
            let mut todo = vec![(0usize, 0usize)];
            while let Some((at, element)) = todo.pop() {
                if !seen.insert((at, element)) {
                    continue;
                }
                let Some((flag, times)) = rule.get(element) else {
                    if at == n {
                        return Hit::Right { no_suggest: false };
                    }
                    continue;
                };
                if *times != 0 {
                    todo.push((at, element + 1));
                }
                for to in at + min..=n {
                    if at == 0 && to == n {
                        continue;
                    }
                    if !steps.take() {
                        return Hit::Unsure;
                    }
                    let piece = cuts.get(at).zip(cuts.get(to)).and_then(|(a, b)| word.get(*a..*b)).unwrap_or_default();
                    let fits = self.file.find(piece).is_some_and(|e| {
                        e.iter().any(|root| self.file.mask(root) & mask::FORBIDDEN == 0 && self.file.has(root, *flag))
                    });
                    if fits {
                        todo.push((to, if *times == 2 { element } else { element + 1 }));
                    }
                }
            }
        }
        Hit::No
    }
}

#[cfg(test)]
#[path = "compound_test.rs"]
mod compound_test;
