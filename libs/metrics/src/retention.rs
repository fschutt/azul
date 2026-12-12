//! How long a point is kept and how coarse it gets: raw minutes for 48 hours, quarter hours for 30
//! days, days for 2 years. The numbers are one static table ([`TIERS`]); the settings may override
//! them within sane bounds ([`Retention::checked`]).

/// One tier: the width of its buckets and how long it keeps them, in seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tier {
    /// The tier's name, for words and logs.
    pub name: &'static str,
    /// The width of one bucket.
    pub step: u64,
    /// How long a bucket is kept.
    pub keep: u64,
}

/// The three tiers, finest first. Each step is a multiple of the one before, so a bucket of one tier
/// is made of whole buckets of the tier under it.
pub static TIERS: [Tier; 3] = [
    Tier { name: "raw", step: 60, keep: 48 * 3600 },
    Tier { name: "middle", step: 15 * 60, keep: 30 * 86_400 },
    Tier { name: "long", step: 86_400, keep: 2 * 365 * 86_400 },
];

/// The bounds a setting may move a tier's keep time in, in seconds: `(least, most)`.
pub static KEEP_BOUNDS: [(u64, u64); 3] = [
    (3600, 7 * 86_400),
    (86_400, 400 * 86_400),
    (30 * 86_400, 10 * 365 * 86_400),
];

/// The tiers in use: the table, or what the settings changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retention {
    pub raw_step: u64,
    pub raw_keep: u64,
    pub mid_step: u64,
    pub mid_keep: u64,
    pub long_step: u64,
    pub long_keep: u64,
}

impl Default for Retention {
    fn default() -> Retention {
        Retention {
            raw_step: TIERS[0].step,
            raw_keep: TIERS[0].keep,
            mid_step: TIERS[1].step,
            mid_keep: TIERS[1].keep,
            long_step: TIERS[2].step,
            long_keep: TIERS[2].keep,
        }
    }
}

impl Retention {
    /// The table with other keep times (in seconds). A value outside [`KEEP_BOUNDS`] is moved to the
    /// bound; the second part says which ones were moved (`raw`, `middle`, `long`). A tier never
    /// keeps less than the tier over it needs to be made from: each keep is at least the one before.
    #[must_use]
    pub fn checked(raw_keep: u64, mid_keep: u64, long_keep: u64) -> (Retention, Vec<&'static str>) {
        let mut moved = Vec::new();
        let mut clamp = |value: u64, i: usize| {
            let (least, most) = KEEP_BOUNDS[i];
            let kept = value.clamp(least, most);
            if kept != value {
                moved.push(TIERS[i].name);
            }
            kept
        };
        let raw = clamp(raw_keep, 0);
        let mid = clamp(mid_keep, 1).max(raw);
        let long = clamp(long_keep, 2).max(mid);
        (Retention { raw_keep: raw, mid_keep: mid, long_keep: long, ..Retention::default() }, moved)
    }

    /// The oldest time a raw point may have when the newest point is at `high`, rounded down to a
    /// whole middle bucket so that no middle bucket is made of points that are still raw.
    #[must_use]
    pub fn raw_cut(&self, high: u64) -> u64 {
        let cut = high.saturating_sub(self.raw_keep);
        cut - cut % self.mid_step
    }

    /// The oldest time a middle bucket may have, rounded down to a whole day.
    #[must_use]
    pub fn mid_cut(&self, high: u64) -> u64 {
        let cut = high.saturating_sub(self.mid_keep);
        cut - cut % self.long_step
    }

    /// The oldest time a day bucket may have.
    #[must_use]
    pub fn long_cut(&self, high: u64) -> u64 {
        let cut = high.saturating_sub(self.long_keep);
        cut - cut % self.long_step
    }
}
