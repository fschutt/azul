//! How long something took, as counts between fixed borders. The borders are the same in every file and on every server, so histograms add
//! up, and a median read from a sum is the median of all.
//!
//! A border is the one before times the square root of two, from 16 microseconds to 13 hours. A time that is read from it is right to
//! within 41 %, the width of a band. The counts inside a band are taken as spread evenly, so it is mostly much nearer.

/// The bands.
pub const BANDS: usize = 64;

const fn borders() -> [u64; BANDS] {
    let mut out = [0u64; BANDS];
    let mut at = 0;
    while at < BANDS {
        let whole = 16u64 << (at / 2);
        // 181 / 128 is the square root of two to four digits.
        out[at] = if at % 2 == 0 { whole } else { whole * 181 / 128 };
        at += 1;
    }
    out
}

/// The upper ends of the bands, in microseconds. The last band takes everything above the one before it.
pub static BORDERS: [u64; BANDS] = borders();

/// The band of a time.
#[must_use]
pub fn band(micros: u64) -> usize {
    BORDERS.partition_point(|end| *end < micros).min(BANDS - 1)
}

/// The counts between the borders. In a box: a map makes room for eleven values at once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hist(pub Box<[u64; BANDS]>);

impl Default for Hist {
    fn default() -> Hist {
        Hist(Box::new([0; BANDS]))
    }
}

impl Hist {
    /// Counts one time.
    pub fn count(&mut self, micros: u64) {
        let slot = &mut self.0[band(micros)];
        *slot = slot.saturating_add(1);
    }

    #[must_use]
    pub fn total(&self) -> u64 {
        self.0.iter().fold(0, |sum, one| sum.saturating_add(*one))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|one| *one == 0)
    }

    /// Adds the counts of other times.
    pub fn add(&mut self, other: &Hist) {
        for (mine, theirs) in self.0.iter_mut().zip(&other.0) {
            *mine = mine.saturating_add(*theirs);
        }
    }

    /// Another copy of the same count: the greater number of each band. Returns whether anything grew.
    pub fn join(&mut self, other: &Hist) -> bool {
        let mut grew = false;
        for (mine, theirs) in self.0.iter_mut().zip(&other.0) {
            grew |= theirs > mine;
            *mine = (*mine).max(*theirs);
        }
        grew
    }

    /// The time in microseconds that `percent` of all did not take longer than; `None` when nothing was counted. A time in the last band is
    /// given as the end of the band before: at least that long.
    #[must_use]
    pub fn at(&self, percent: u64) -> Option<u64> {
        let all = self.total();
        if all == 0 {
            return None;
        }
        // In 128 bits: a sum near the greatest number has no room for a factor of 100.
        let want = u64::try_from((u128::from(all) * u128::from(percent.min(100))).div_ceil(100)).unwrap_or(all).max(1);
        let mut passed = 0u64;
        for (at, held) in self.0.iter().enumerate() {
            if *held > 0 && passed.saturating_add(*held) >= want {
                let from = if at == 0 { 0 } else { BORDERS[at - 1] };
                if at == BANDS - 1 {
                    return Some(from);
                }
                let part = u128::from(BORDERS[at] - from) * u128::from(want - passed) / u128::from(*held);
                return Some(from + u64::try_from(part).unwrap_or(0));
            }
            passed = passed.saturating_add(*held);
        }
        None
    }
}
