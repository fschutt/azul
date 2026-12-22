//! Cells of several servers, hours or days as one row of numbers.

use std::collections::BTreeMap;

use super::{
    cell::Cell,
    count::{is_greatest, Id},
    hist::Hist,
    sketch::Sketch,
    top::TopSum,
};

/// The numbers of several cells together. Adding is the same in any order and any grouping, but every cell goes in once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Total {
    /// How many cells went in.
    pub cells: u32,
    pub counts: BTreeMap<Id, u64>,
    pub hists: BTreeMap<u8, Hist>,
    pub tops: BTreeMap<u8, TopSum>,
    sketches: BTreeMap<(u8, [u8; 8]), Sketch>,
}

impl Total {
    pub fn add(&mut self, cell: &Cell) {
        self.cells = self.cells.saturating_add(1);
        for (id, value) in &cell.counts {
            self.count(*id, *value);
        }
        for (id, hist) in &cell.hists {
            self.hists.entry(*id).or_default().add(hist);
        }
        for (id, list) in &cell.tops {
            self.tops.entry(*id).or_default().add(list);
        }
        for (id, sketch) in &cell.sketches {
            self.sketches.entry(*id).or_default().join(sketch);
        }
    }

    /// Adds another total: the same as adding all of its cells.
    pub fn add_total(&mut self, other: &Total) {
        self.cells = self.cells.saturating_add(other.cells);
        for (id, value) in &other.counts {
            self.count(*id, *value);
        }
        for (id, hist) in &other.hists {
            self.hists.entry(*id).or_default().add(hist);
        }
        for (id, sum) in &other.tops {
            self.tops.entry(*id).or_default().add_sum(sum);
        }
        for (id, sketch) in &other.sketches {
            self.sketches.entry(*id).or_default().join(sketch);
        }
    }

    fn count(&mut self, id: Id, value: u64) {
        let slot = self.counts.entry(id).or_insert(0);
        *slot = if is_greatest(id) { (*slot).max(value) } else { slot.saturating_add(value) };
    }

    #[must_use]
    pub fn get(&self, id: Id) -> u64 {
        self.counts.get(&id).copied().unwrap_or(0)
    }

    /// The time in microseconds that `percent` of all did not take longer than.
    #[must_use]
    pub fn time(&self, id: u8, percent: u64) -> Option<u64> {
        self.hists.get(&id)?.at(percent)
    }

    /// About how many different visitors of the kind `kind` ([`super::count::crowds`]) there were; `None` when no sketch went in.
    ///
    /// Sketches of one key are a true union. The key changes every day, so a visitor of two days is counted on both: over several days
    /// this is the sum of the days, and it is called that wherever it is shown.
    #[must_use]
    pub fn crowd(&self, kind: u8) -> Option<u64> {
        let mut found = self.sketches.iter().filter(|((have, _), _)| *have == kind).map(|(_, sketch)| sketch.estimate()).peekable();
        found.peek()?;
        Some(found.fold(0, u64::saturating_add))
    }

    /// The kinds of visitors that were counted.
    pub fn crowds(&self) -> impl Iterator<Item = u8> + '_ {
        let mut last = None;
        self.sketches.keys().filter_map(move |(kind, _)| (last.replace(*kind) != Some(*kind)).then_some(*kind))
    }
}
