//! The affixes in memory, found by the letters they add.

use std::collections::{HashMap, HashSet};

use crate::{
    aff::{Place, Side},
    file::{mask, AffixRow, Compiled, SetId},
    hash::FastHash,
};

#[derive(Debug)]
pub(crate) struct Affix {
    pub flag: u16,
    pub cross: bool,
    pub strip: Box<str>,
    pub add: Box<str>,
    pub condition: Vec<Place>,
    pub set: SetId,
    pub mask: u16,
    /// Some suffix gives a word this flag: it may stand behind another suffix.
    pub outer: bool,
}

impl Affix {
    /// Whether the condition holds at the affix's end of `stem`.
    pub(crate) fn fits(&self, side: Side, stem: &str) -> bool {
        match side {
            Side::Prefix => {
                let mut letters = stem.chars();
                self.condition.iter().all(|p| letters.next().is_some_and(|c| p.fits(c)))
            }
            Side::Suffix => {
                let mut letters = stem.chars().rev();
                self.condition.iter().rev().all(|p| letters.next().is_some_and(|c| p.fits(c)))
            }
        }
    }

    /// The word `stem` with this affix, when it fits.
    pub(crate) fn apply(&self, side: Side, stem: &str) -> Option<String> {
        if !self.fits(side, stem) {
            return None;
        }
        Some(match side {
            Side::Prefix => format!("{}{}", self.add, stem.strip_prefix(&*self.strip)?),
            Side::Suffix => format!("{}{}", stem.strip_suffix(&*self.strip)?, self.add),
        })
    }
}

/// All prefixes or all suffixes.
#[derive(Debug)]
pub(crate) struct Affixes {
    pub list: Vec<Affix>,
    side: Side,
    /// With the keyed hash of std: a file fills it.
    by_add: HashMap<Box<[u8]>, Vec<u32>>,
    by_flag: HashMap<u16, Vec<u32>, FastHash>,
    /// The lengths `add` has, in bytes.
    lens: Vec<usize>,
}

impl Affixes {
    pub(crate) fn new(side: Side, rows: &[AffixRow], file: &Compiled) -> Affixes {
        let outer: HashSet<u16, FastHash> =
            rows.iter().filter(|r| r.side == Side::Suffix).flat_map(|r| file.flags_of(r.set)).collect();
        let mut out = Affixes {
            list: Vec::new(),
            side,
            by_add: HashMap::default(),
            by_flag: HashMap::default(),
            lens: Vec::new(),
        };
        for row in rows.iter().filter(|r| r.side == side) {
            let at = u32::try_from(out.list.len()).unwrap_or(u32::MAX);
            out.by_add.entry(row.add.as_bytes().into()).or_default().push(at);
            out.by_flag.entry(row.flag).or_default().push(at);
            out.lens.push(row.add.len());
            out.list.push(Affix {
                flag: row.flag,
                cross: row.cross,
                strip: row.strip.as_str().into(),
                add: row.add.as_str().into(),
                condition: row.condition.clone(),
                set: row.set,
                mask: if row.set == 0 { 0 } else { file.mask(row.set) & !mask::CAPITALS_ONLY },
                outer: side == Side::Suffix && outer.contains(&row.flag),
            });
        }
        out.lens.sort_unstable();
        out.lens.dedup();
        out
    }

    fn all<'a>(&'a self, places: Option<&'a Vec<u32>>) -> impl Iterator<Item = &'a Affix> + 'a {
        places.map(Vec::as_slice).unwrap_or_default().iter().filter_map(|i| self.list.get(*i as usize))
    }

    /// The affixes whose letters stand at this side of `word`.
    pub(crate) fn matching<'a>(&'a self, word: &'a str) -> impl Iterator<Item = &'a Affix> {
        let bytes = word.as_bytes();
        self.lens.iter().take_while(|len| **len <= bytes.len()).flat_map(move |len| {
            let piece = match self.side {
                Side::Prefix => bytes.get(..*len),
                Side::Suffix => bytes.get(bytes.len() - len..),
            };
            self.all(piece.and_then(|p| self.by_add.get(p)))
        })
    }

    pub(crate) fn with_flag(&self, flag: u16) -> impl Iterator<Item = &Affix> {
        self.all(self.by_flag.get(&flag))
    }

    /// About how much memory the affixes take.
    pub(crate) fn memory(&self) -> usize {
        self.list
            .iter()
            .map(|a| std::mem::size_of::<Affix>() + 2 * a.add.len() + a.strip.len() + a.condition.len() * 48 + 64)
            .sum()
    }
}
