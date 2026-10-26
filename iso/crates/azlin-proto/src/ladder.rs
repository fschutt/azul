//! The ladder function: what n GB should cost, from the competitors' prices and our own costs.
//!
//! This is the operator's tool. AzCtl's Prices page and `azctl prices compute` run it to propose
//! a ladder, and the operator freezes the fixed tiers it gives into a signed ladder
//! ([`crate::prices::Ladder`]). Only that frozen list is ever sold: the token server and the apps
//! never call this, so no price changes at run time.
//!
//! The price of n GB, per period (a month, or a year paid at once):
//! - the competitor envelope E(n) is the cheapest plan of at least n GB, which is what a buyer
//!   of n GB pays elsewhere. Its smooth version interpolates the price per GB linearly in log2 of
//!   the size between the envelope's sizes, and is never used above E(n);
//! - minus the undercut for that size;
//! - never below the floor: the gross price where profit is zero at the assumed fill, after
//!   VAT, payment fees, support and the cost per stored TB;
//! - on a price point (ending in .49 or .99 by default);
//! - shaped over the 50 GB grid, so the total never falls as the size grows and the price per GB
//!   never rises by more than one price point.
//!
//! Integer arithmetic only (micro-cents), so every platform computes the same cents. The Python
//! mirror in tests/ladder_mirror.py follows every step and is the oracle of the tests' values.

use serde::{Deserialize, Serialize};

/// Bytes in a GB (decimal, as storage is sold).
pub const GB: u64 = 1_000_000_000;
/// One cent in micro-cents: every intermediate value is in micro-cents.
const MICRO: i128 = 1_000_000;
/// The longest grid a table computes; it bounds the work of one call.
pub const MAX_STEPS: u32 = 2000;
/// The most plans a competitor table may list.
pub const MAX_PLANS: usize = 128;
/// The longest text in a plan (provider, plan name, source).
pub const MAX_TEXT: usize = 256;
/// The highest price anything here may have: 100,000.00.
pub const MAX_CENTS: i64 = 10_000_000;
/// The running fixed costs besides the servers (Turso, Cloudflare, the domain, the bank, the
/// accounting), which the what-if scenario adds to every stage until the cost model replaces it.
pub const OTHER_FIXED_CENTS_MONTH: i64 = 6000;

/// How a price is paid: every month, or once for a year.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Period {
    Month,
    Year,
}

impl Period {
    /// The months one payment covers.
    pub fn months(self) -> i128 {
        match self {
            Period::Month => 1,
            Period::Year => 12,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Period::Month => "month",
            Period::Year => "year",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LadderError {
    #[error("{0} GB is not a whole number of steps")]
    NotAStep(u32),
    #[error("{0} GB is above the largest size the ladder prices")]
    TooLarge(u32),
    #[error("the ladder is not priced in {0}")]
    Currency(String),
    #[error("{0}")]
    Invalid(String),
}

fn invalid<T>(why: impl Into<String>) -> Result<T, LadderError> {
    Err(LadderError::Invalid(why.into()))
}

/// A three-letter currency code in capitals (`EUR`).
pub fn currency_ok(s: &str) -> bool {
    s.len() == 3 && s.bytes().all(|b| b.is_ascii_uppercase())
}

fn text_ok(what: &str, s: &str) -> Result<(), LadderError> {
    if s.trim().is_empty() || s.len() > MAX_TEXT {
        return invalid(format!("{what} is empty or longer than {MAX_TEXT} bytes"));
    }
    Ok(())
}

/// One competitor plan as read on its provider's price page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    /// The provider's name as people know it (`pCloud`); the charts label their series by it.
    pub provider: String,
    /// The plan's name on the price page (`Premium Plus 2 TB`).
    pub plan: String,
    pub size_gb: u32,
    /// The price of a month paid monthly; none when the plan is sold only yearly.
    #[serde(default)]
    pub month_cents: Option<i64>,
    /// The price of a year paid at once; none when the plan is sold only monthly.
    #[serde(default)]
    pub year_cents: Option<i64>,
    /// The currency of both prices, including VAT as consumers in Germany pay it.
    pub currency: String,
    /// When the price was read (YYYY-MM-DD): a price older than a few months needs a new look.
    pub read_on: String,
    /// The page the price was read on, so the next check finds it.
    pub source: String,
}

impl Plan {
    pub fn price(&self, period: Period) -> Option<i64> {
        match period {
            Period::Month => self.month_cents,
            Period::Year => self.year_cents,
        }
    }
}

/// A table of competitor plans: one signed, versioned document ([`crate::prices`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Competitors {
    /// Strictly increasing; a ladder names the version it was computed from.
    pub version: u64,
    /// When the table as a whole was checked (YYYY-MM-DD).
    pub read_on: String,
    pub plans: Vec<Plan>,
    #[serde(default)]
    pub note: String,
}

fn date_ok(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        })
}

impl Competitors {
    /// What the envelope relies on: sizes, prices and texts within bounds, a source for each.
    pub fn validate(&self) -> Result<(), LadderError> {
        if i64::try_from(self.version).is_err() {
            return invalid("the version stays below 2^63");
        }
        if !date_ok(&self.read_on) {
            return invalid("read_on is YYYY-MM-DD");
        }
        if self.plans.len() > MAX_PLANS {
            return invalid(format!("at most {MAX_PLANS} plans"));
        }
        if self.note.len() > 4 * MAX_TEXT {
            return invalid("the note is too long");
        }
        for p in &self.plans {
            text_ok("a provider", &p.provider)?;
            text_ok("a plan name", &p.plan)?;
            text_ok("a source", &p.source)?;
            if !p.source.starts_with("https://") {
                return invalid(format!("{}: the source is an https link", p.plan));
            }
            if !currency_ok(&p.currency) {
                return invalid(format!("{}: the currency is like EUR", p.plan));
            }
            if !date_ok(&p.read_on) {
                return invalid(format!("{}: read_on is YYYY-MM-DD", p.plan));
            }
            if p.size_gb == 0 {
                return invalid(format!("{}: no size", p.plan));
            }
            if p.month_cents.is_none() && p.year_cents.is_none() {
                return invalid(format!("{}: no price", p.plan));
            }
            for c in [p.month_cents, p.year_cents].into_iter().flatten() {
                if !(1..=MAX_CENTS).contains(&c) {
                    return invalid(format!("{}: a price is out of range", p.plan));
                }
            }
        }
        Ok(())
    }

    /// E(n): the cheapest plan of at least `n_gb` sold for `period` in `currency`, and its price.
    /// Equal prices go to the smaller plan, then by provider and plan name, so the answer never
    /// depends on the order of the list.
    pub fn envelope(&self, n_gb: u32, period: Period, currency: &str) -> Option<(i64, &Plan)> {
        self.plans
            .iter()
            .filter(|p| p.currency == currency && p.size_gb >= n_gb)
            .filter_map(|p| Some((p.price(period)?, p)))
            .min_by(|(a, pa), (b, pb)| {
                (a, pa.size_gb, &pa.provider, &pa.plan).cmp(&(
                    b,
                    pb.size_gb,
                    &pb.provider,
                    &pb.plan,
                ))
            })
    }

    /// The sizes plans are sold in for `period`, ascending.
    pub fn sizes(&self, period: Period, currency: &str) -> Vec<u32> {
        let mut out: Vec<u32> = self
            .plans
            .iter()
            .filter(|p| p.currency == currency && p.price(period).is_some())
            .map(|p| p.size_gb)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The providers, sorted: one chart series each.
    pub fn providers(&self) -> Vec<String> {
        let mut out: Vec<String> = self.plans.iter().map(|p| p.provider.clone()).collect();
        out.sort();
        out.dedup();
        out
    }
}

/// The plans read on 2026-10-14, Filen on 2026-10-24 (prices in EUR for Germany, including VAT).
pub fn seed_competitors() -> Competitors {
    const ICLOUD: &str = "https://support.apple.com/en-us/108047";
    const GOOGLE: &str = "https://one.google.com/about/plans?hl=de&gl=DE";
    const PROTON: &str = "https://proton.me/drive/pricing?currency=EUR";
    const PCLOUD: &str = "https://www.pcloud.com/cloud-storage-pricing-plans.html";
    const FILEN: &str = "https://filen.io/pricing";
    let plan = |provider: &str,
                name: &str,
                size_gb: u32,
                month: Option<i64>,
                year: Option<i64>,
                source: &str| Plan {
        provider: provider.to_string(),
        plan: name.to_string(),
        size_gb,
        month_cents: month,
        year_cents: year,
        currency: "EUR".to_string(),
        read_on: "2026-10-14".to_string(),
        source: source.to_string(),
    };
    let filen = |name: &str, size_gb: u32, month: Option<i64>, year: Option<i64>| Plan {
        provider: "Filen".to_string(),
        plan: name.to_string(),
        size_gb,
        month_cents: month,
        year_cents: year,
        currency: "EUR".to_string(),
        read_on: "2026-10-24".to_string(),
        source: FILEN.to_string(),
    };
    Competitors {
        version: 2,
        read_on: "2026-10-24".to_string(),
        plans: vec![
            plan("iCloud+", "iCloud+ 50 GB", 50, Some(99), None, ICLOUD),
            plan("iCloud+", "iCloud+ 200 GB", 200, Some(299), None, ICLOUD),
            plan("iCloud+", "iCloud+ 2 TB", 2000, Some(999), None, ICLOUD),
            plan("iCloud+", "iCloud+ 6 TB", 6000, Some(2999), None, ICLOUD),
            plan("iCloud+", "iCloud+ 12 TB", 12_000, Some(5999), None, ICLOUD),
            plan(
                "Google One",
                "Basic 100 GB",
                100,
                Some(199),
                Some(1999),
                GOOGLE,
            ),
            plan(
                "Google One",
                "AI Plus 2 TB",
                2000,
                Some(999),
                Some(9999),
                GOOGLE,
            ),
            plan(
                "Google One",
                "AI Pro 5 TB",
                5000,
                Some(2199),
                Some(21_999),
                GOOGLE,
            ),
            plan(
                "Proton Drive",
                "Drive Plus 200 GB",
                200,
                Some(499),
                Some(4788),
                PROTON,
            ),
            plan(
                "Proton Drive",
                "Unlimited 500 GB",
                500,
                Some(1299),
                None,
                PROTON,
            ),
            plan(
                "Proton Drive",
                "Business 1 TB",
                1000,
                Some(999),
                Some(9588),
                PROTON,
            ),
            plan(
                "Proton Drive",
                "Duo 2 TB",
                2000,
                Some(1999),
                Some(17_988),
                PROTON,
            ),
            plan(
                "Proton Drive",
                "Family 3 TB",
                3000,
                Some(2999),
                Some(28_788),
                PROTON,
            ),
            plan(
                "pCloud",
                "Premium 500 GB",
                500,
                Some(499),
                Some(4999),
                PCLOUD,
            ),
            plan(
                "pCloud",
                "Premium Plus 2 TB",
                2000,
                Some(999),
                Some(9999),
                PCLOUD,
            ),
            plan(
                "pCloud",
                "Ultra 10 TB",
                10_000,
                Some(2999),
                Some(29_999),
                PCLOUD,
            ),
            // Filen sells binary sizes (GiB, TiB); size_gb is the decimal equivalent, rounded down,
            // so the envelope answers "does this plan cover n GB?" correctly. Read from the pricing
            // page's own embedded plan data on 2026-10-24: no sale, no lifetime plans on offer.
            filen("Starter 100 GiB (yearly only)", 107, None, Some(1199)),
            filen("Pro I 200 GiB", 214, Some(199), Some(1999)),
            filen("Pro II 500 GiB", 536, Some(399), Some(3999)),
            filen("Pro III 2 TiB", 2199, Some(899), Some(8999)),
            filen("Pro X 10 TiB", 10_995, Some(3999), Some(39_999)),
        ],
        note: "Google One, iCloud+, Proton Drive, pCloud and Filen for consumers in Germany"
            .to_string(),
    }
}

/// The table of 2026-10-14 (version 1, before Filen): the `default` seed ladder is computed from
/// it, so the prices that ladder sells stay what they were when the table grows.
pub fn competitors_2026_10_14() -> Competitors {
    let mut c = seed_competitors();
    c.plans.retain(|p| p.read_on == "2026-10-14");
    c.version = 1;
    c.read_on = "2026-10-14".to_string();
    c.note = "Google One, iCloud+, Proton Drive and pCloud for consumers in Germany".to_string();
    c
}

/// Up to `up_to_gb` (inclusive) the undercut is `permille` of the competitors' price.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UndercutStep {
    pub up_to_gb: u32,
    pub permille: u32,
}

/// What the operator sets to compute a ladder. Every field is an input of [`table`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LadderParams {
    /// The currency of the ladder; only competitor plans in it count.
    pub currency: String,
    /// The grid the function is shaped over (50 GB): tiers are whole steps.
    pub step_gb: u32,
    /// The largest size the grid reaches.
    pub max_gb: u32,
    /// The tiers to freeze, ascending.
    pub sizes_gb: Vec<u32>,
    /// The fill the floor assumes: at this share of the quota used, the floor price makes no loss.
    pub fill_floor_permille: u32,
    /// The profit the floor keeps at that fill, as a share of the net price (0: none).
    #[serde(default)]
    pub floor_margin_permille: u32,
    /// What one stored TB costs a month (servers and the off-site copy), from the cost model.
    pub cost_cents_per_tb_month: u32,
    /// The VAT inside the gross prices (190: Germany's 19 %).
    pub vat_permille: u32,
    /// The payment fee's share of a charge, in millionths (15,000: card, 1.5 %).
    pub fee_ppm: u32,
    /// The payment fee per charge.
    pub fee_fixed_cents: u32,
    /// Support per customer and month.
    pub support_cents_month: u32,
    /// The undercut by size, ascending; above the last step there is none.
    #[serde(default)]
    pub undercut: Vec<UndercutStep>,
    /// The cents prices end in (49 and 99).
    pub endings: Vec<u32>,
    /// Where no competitor sells a year, a year costs this many months of our monthly price.
    pub yearly_without_envelope_months: u32,
}

impl Default for LadderParams {
    /// The lead's suggestion (2026-10-15; the user decides): no loss at 30 % fill on stage 0,
    /// 25 % under the competitors to 200 GB, 10 % to 2 TB, their price above.
    fn default() -> Self {
        LadderParams {
            currency: "EUR".to_string(),
            step_gb: 50,
            max_gb: 20_000,
            sizes_gb: vec![
                50, 100, 200, 500, 1000, 2000, 3000, 5000, 6000, 10_000, 12_000, 20_000,
            ],
            fill_floor_permille: 300,
            floor_margin_permille: 0,
            cost_cents_per_tb_month: 675,
            vat_permille: 190,
            fee_ppm: 15_000,
            fee_fixed_cents: 25,
            support_cents_month: 15,
            undercut: vec![
                UndercutStep {
                    up_to_gb: 200,
                    permille: 250,
                },
                UndercutStep {
                    up_to_gb: 2000,
                    permille: 100,
                },
            ],
            endings: vec![49, 99],
            yearly_without_envelope_months: 10,
        }
    }
}

impl LadderParams {
    /// Bounds that keep the arithmetic far from overflow and the grid short, and a floor that
    /// exists (the fees and the margin leave something of a euro).
    pub fn validate(&self) -> Result<(), LadderError> {
        if !currency_ok(&self.currency) {
            return invalid("the currency is like EUR");
        }
        if !(1..=1000).contains(&self.step_gb) {
            return invalid("the step is 1 to 1000 GB");
        }
        if self.max_gb < self.step_gb || !self.max_gb.is_multiple_of(self.step_gb) {
            return invalid("the largest size is a whole number of steps");
        }
        if self.max_gb / self.step_gb > MAX_STEPS {
            return invalid(format!("at most {MAX_STEPS} steps"));
        }
        if self.sizes_gb.is_empty() || self.sizes_gb.len() > 64 {
            return invalid("1 to 64 tier sizes");
        }
        let mut last = 0;
        for s in &self.sizes_gb {
            if *s % self.step_gb != 0 || *s == 0 || *s > self.max_gb {
                return invalid(format!(
                    "{s} GB is not a whole number of steps up to the largest size"
                ));
            }
            if *s <= last {
                return invalid("the tier sizes are ascending, each once");
            }
            last = *s;
        }
        if !(1..=1000).contains(&self.fill_floor_permille) {
            return invalid("the floor fill is 1 to 1000 permille");
        }
        if self.floor_margin_permille > 500 {
            return invalid("the floor margin is at most 500 permille");
        }
        if self.cost_cents_per_tb_month > 100_000
            || self.vat_permille > 500
            || self.fee_ppm >= 200_000
            || self.fee_fixed_cents > 10_000
            || self.support_cents_month > 10_000
        {
            return invalid("a cost, the VAT or a fee is out of range");
        }
        if floor_denominator(self) <= 0 {
            return invalid("the fees and the margin leave nothing of a price");
        }
        if self.undercut.len() > 16 {
            return invalid("at most 16 undercut steps");
        }
        let mut last = 0;
        for (i, u) in self.undercut.iter().enumerate() {
            if u.permille > 900 {
                return invalid("an undercut is at most 900 permille");
            }
            if i > 0 && u.up_to_gb <= last {
                return invalid("the undercut steps are ascending");
            }
            last = u.up_to_gb;
        }
        if self.endings.is_empty() || self.endings.len() > 10 {
            return invalid("1 to 10 price endings");
        }
        let mut last = None;
        for e in &self.endings {
            if *e > 99 || last.is_some_and(|l| *e <= l) {
                return invalid("the endings are ascending cents, 0 to 99");
            }
            last = Some(*e);
        }
        if !(1..=12).contains(&self.yearly_without_envelope_months) {
            return invalid("a year without a competitor costs 1 to 12 months");
        }
        Ok(())
    }

    /// The undercut at `n_gb`: the first step that reaches it, else none.
    pub fn undercut_permille(&self, n_gb: u32) -> u32 {
        self.undercut
            .iter()
            .find(|u| n_gb <= u.up_to_gb)
            .map_or(0, |u| u.permille)
    }
}

/// log2(x) in Q32 fixed point, by repeated squaring: the same bits on every platform.
pub fn log2_q32(x: u64) -> i64 {
    if x == 0 {
        return 0;
    }
    let ip = 63 - i64::from(x.leading_zeros());
    let shift = 62 - ip;
    // the mantissa in [1, 2) as Q62
    let mut y: u128 = if shift >= 0 {
        u128::from(x) << shift.unsigned_abs()
    } else {
        u128::from(x) >> shift.unsigned_abs()
    };
    let two: u128 = 2 << 62;
    let mut frac: i64 = 0;
    for i in 0..32 {
        // y < 2^63, so y * y < 2^126 fits
        y = (y * y) >> 62;
        if y >= two {
            y >>= 1;
            frac |= 1 << (31 - i);
        }
    }
    (ip << 32) | frac
}

fn ceil_div(a: i128, b: i128) -> i128 {
    if b <= 0 {
        return a;
    }
    (a + b - 1).div_euclid(b)
}

fn to_i64(x: i128) -> i64 {
    i64::try_from(x).unwrap_or(if x < 0 { i64::MIN } else { i64::MAX })
}

/// Micro-cents to cents, rounded half away from zero.
fn round_micro(x: i128) -> i64 {
    let r = if x >= 0 {
        (x + MICRO / 2) / MICRO
    } else {
        -((-x + MICRO / 2) / MICRO)
    };
    to_i64(r)
}

/// The largest price point at or below `x` micro-cents; none below the first.
pub fn point_down(x: i128, endings: &[u32]) -> Option<i64> {
    if x < 0 {
        return None;
    }
    let c = x / MICRO;
    let (k, r) = (c / 100, c % 100);
    let fit = endings
        .iter()
        .map(|e| i128::from(*e))
        .filter(|e| *e <= r)
        .max();
    let p = match fit {
        Some(e) => k * 100 + e,
        None if k >= 1 => (k - 1) * 100 + i128::from(*endings.iter().max()?),
        None => return None,
    };
    i64::try_from(p).ok()
}

/// The smallest price point at or above `x` micro-cents.
pub fn point_up(x: i128, endings: &[u32]) -> Option<i64> {
    let c = ceil_div(x.max(0), MICRO);
    let (k, r) = (c / 100, c % 100);
    let fit = endings
        .iter()
        .map(|e| i128::from(*e))
        .filter(|e| *e >= r)
        .min();
    let p = match fit {
        Some(e) => k * 100 + e,
        None => (k + 1) * 100 + i128::from(*endings.iter().min()?),
    };
    i64::try_from(p).ok()
}

/// The price point nearest to `x` micro-cents; a tie goes to the lower one.
pub fn point_nearest(x: i128, endings: &[u32]) -> i64 {
    match (point_down(x, endings), point_up(x, endings)) {
        (Some(d), Some(u)) => {
            if x - i128::from(d) * MICRO <= i128::from(u) * MICRO - x {
                d
            } else {
                u
            }
        }
        (None, Some(u)) => u,
        (Some(d), None) => d,
        (None, None) => 0,
    }
}

fn floor_denominator(p: &LadderParams) -> i128 {
    (1000 - i128::from(p.floor_margin_permille)) * MICRO
        - i128::from(p.fee_ppm) * (1000 + i128::from(p.vat_permille))
}

/// The floor in micro-cents: the gross price of `n_gb` for `period` whose profit is the floor
/// margin at the floor fill. Solved from
/// `gross * ((1 - margin) / (1 + vat) - fee) = months * (support + storage) + fee_fixed`.
fn floor_micro(n_gb: u32, period: Period, p: &LadderParams) -> i128 {
    let v = i128::from(p.vat_permille);
    let storage = i128::from(n_gb)
        * i128::from(p.fill_floor_permille)
        * i128::from(p.cost_cents_per_tb_month);
    let num = (1000 + v)
        * (period.months() * (i128::from(p.support_cents_month) * MICRO + storage)
            + i128::from(p.fee_fixed_cents) * MICRO)
        * MICRO;
    let den = floor_denominator(p);
    if den <= 0 {
        // validate() refuses such parameters; nothing is ever cheap enough then
        return i128::from(MAX_CENTS) * MICRO;
    }
    ceil_div(num, den)
}

/// The floor in cents, rounded up: the lowest price of `n_gb` for `period` that loses nothing at
/// the floor fill.
pub fn floor_cents(n_gb: u32, period: Period, p: &LadderParams) -> i64 {
    to_i64(ceil_div(floor_micro(n_gb, period, p), MICRO))
}

/// The envelope's sizes and their prices per GB (micro-cents), ascending by size.
fn envelope_points(c: &Competitors, period: Period, currency: &str) -> Vec<(u32, i128)> {
    c.sizes(period, currency)
        .into_iter()
        .filter_map(|s| {
            let (e, _) = c.envelope(s, period, currency)?;
            Some((s, i128::from(e) * MICRO / i128::from(s)))
        })
        .collect()
}

/// The smooth envelope at `n_gb` in micro-cents: the price per GB linear in log2 of the size
/// between the envelope's sizes, flat before the first and after the last.
fn smooth_micro(n_gb: u32, pts: &[(u32, i128)]) -> Option<i128> {
    let (first, last) = (pts.first()?, pts.last()?);
    let n = i128::from(n_gb);
    if n_gb <= first.0 {
        return Some(first.1 * n);
    }
    if n_gb >= last.0 {
        return Some(last.1 * n);
    }
    for w in pts.windows(2) {
        if let [(s1, q1), (s2, q2)] = w {
            if *s1 <= n_gb && n_gb < *s2 {
                let l1 = log2_q32(u64::from(*s1));
                let l2 = log2_q32(u64::from(*s2));
                let ln = log2_q32(u64::from(n_gb));
                let span = i128::from(l2 - l1);
                if span <= 0 {
                    return Some(q1 * n);
                }
                let q = q1 + ((q2 - q1) * i128::from(ln - l1)).div_euclid(span);
                return Some(q.max(0) * n);
            }
        }
    }
    Some(last.1 * n)
}

/// The competitor plan behind a price: the envelope at a size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompetitorPrice {
    pub provider: String,
    pub plan: String,
    pub size_gb: u32,
    pub cents: i64,
}

/// One size of the computed ladder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Price {
    pub size_gb: u32,
    pub month_cents: i64,
    pub year_cents: i64,
    /// The lowest month and year prices that lose nothing at the floor fill.
    pub floor_month_cents: i64,
    pub floor_year_cents: i64,
    /// The cheapest competitor plan of at least this size, per period (none above every plan).
    pub competitor_month: Option<CompetitorPrice>,
    pub competitor_year: Option<CompetitorPrice>,
}

/// One period's price at one grid size, before the two periods are joined.
struct Step {
    cents: i64,
    floor_cents: i64,
    competitor: Option<CompetitorPrice>,
}

/// One period's prices over the grid up to `up_to_gb`. `month` (for the yearly pass) holds the
/// monthly prices at the same sizes.
fn pass(
    period: Period,
    p: &LadderParams,
    c: &Competitors,
    up_to_gb: u32,
    month: Option<&[Step]>,
) -> Vec<Step> {
    let pts = envelope_points(c, period, &p.currency);
    let mut out: Vec<Step> = Vec::new();
    let mut prev: Option<i64> = None;
    // the lowest price per GB so far, as (price, size)
    let mut best: Option<(i64, u32)> = None;
    let mut n = p.step_gb;
    while n <= up_to_gb && n > 0 {
        let fl = floor_micro(n, period, p);
        let month_cents = month.and_then(|m| m.get(out.len())).map(|s| s.cents);
        let env = c.envelope(n, period, &p.currency);
        let undercut = |base: i128| base * (1000 - i128::from(p.undercut_permille(n))) / 1000;
        let target = match (period, env, month_cents) {
            (Period::Year, None, Some(mc)) => {
                Some(i128::from(mc) * i128::from(p.yearly_without_envelope_months) * MICRO)
            }
            _ => match (
                env.map(|(e, _)| i128::from(e) * MICRO),
                smooth_micro(n, &pts),
            ) {
                (Some(e), Some(s)) => Some(undercut(e.min(s))),
                (None, Some(s)) => Some(undercut(s)),
                _ => None,
            },
        };
        let mut price = point_nearest(fl.max(target.unwrap_or(0)), &p.endings);
        if let Some((e, _)) = env {
            if let Some(d) = point_down(i128::from(e) * MICRO, &p.endings) {
                price = price.min(d);
            }
        }
        if let (Period::Year, Some(mc)) = (period, month_cents) {
            if let Some(d) = point_down(i128::from(mc) * 12 * MICRO, &p.endings) {
                price = price.min(d);
            }
        }
        if let Some((bp, bn)) = best {
            let cap = ceil_div(i128::from(n) * i128::from(bp) * MICRO, i128::from(bn));
            if let Some(u) = point_up(cap, &p.endings) {
                price = price.min(u);
            }
        }
        if i128::from(price) * MICRO < fl {
            if let Some(u) = point_up(fl, &p.endings) {
                price = u;
            }
        }
        if let Some(pp) = prev {
            price = price.max(pp);
        }
        out.push(Step {
            cents: price,
            floor_cents: to_i64(ceil_div(fl, MICRO)),
            competitor: env.map(|(cents, plan)| CompetitorPrice {
                provider: plan.provider.clone(),
                plan: plan.plan.clone(),
                size_gb: plan.size_gb,
                cents,
            }),
        });
        let lower = best.is_none_or(|(bp, bn)| {
            i128::from(price) * i128::from(bn) < i128::from(bp) * i128::from(n)
        });
        if lower {
            best = Some((price, n));
        }
        prev = Some(price);
        n = match n.checked_add(p.step_gb) {
            Some(next) => next,
            None => break,
        };
    }
    out
}

/// The ladder at every step from `step_gb` to `up_to_gb`, both periods.
pub fn table(p: &LadderParams, c: &Competitors, up_to_gb: u32) -> Result<Vec<Price>, LadderError> {
    p.validate()?;
    c.validate()?;
    if up_to_gb < p.step_gb || !up_to_gb.is_multiple_of(p.step_gb) {
        return Err(LadderError::NotAStep(up_to_gb));
    }
    if up_to_gb > p.max_gb {
        return Err(LadderError::TooLarge(up_to_gb));
    }
    let month = pass(Period::Month, p, c, up_to_gb, None);
    let year = pass(Period::Year, p, c, up_to_gb, Some(&month));
    let mut out = Vec::with_capacity(month.len());
    let mut n = p.step_gb;
    for (m, y) in month.into_iter().zip(year) {
        out.push(Price {
            size_gb: n,
            month_cents: m.cents,
            year_cents: y.cents,
            floor_month_cents: m.floor_cents,
            floor_year_cents: y.floor_cents,
            competitor_month: m.competitor,
            competitor_year: y.competitor,
        });
        n = n.saturating_add(p.step_gb);
    }
    Ok(out)
}

/// The price of `n_gb` for `period`: its row of the table.
pub fn price_for(
    n_gb: u32,
    period: Period,
    currency: &str,
    p: &LadderParams,
    c: &Competitors,
) -> Result<i64, LadderError> {
    if currency != p.currency {
        return Err(LadderError::Currency(currency.to_string()));
    }
    if n_gb == 0 || p.step_gb == 0 || !n_gb.is_multiple_of(p.step_gb) {
        return Err(LadderError::NotAStep(n_gb));
    }
    if n_gb > p.max_gb {
        return Err(LadderError::TooLarge(n_gb));
    }
    let rows = table(p, c, n_gb)?;
    let row = rows
        .last()
        .ok_or_else(|| LadderError::Invalid("the table is empty".to_string()))?;
    Ok(match period {
        Period::Month => row.month_cents,
        Period::Year => row.year_cents,
    })
}

/// The tier sizes the operator chose, in order.
pub fn standard_sizes(p: &LadderParams, _c: &Competitors) -> Vec<u32> {
    p.sizes_gb.clone()
}

/// The fixed tiers: the table's rows at the chosen sizes. The operator freezes these into a
/// signed ladder.
pub fn freeze(p: &LadderParams, c: &Competitors) -> Result<Vec<Price>, LadderError> {
    let top = p
        .sizes_gb
        .last()
        .copied()
        .ok_or_else(|| LadderError::Invalid("no tier sizes".to_string()))?;
    let rows = table(p, c, top)?;
    Ok(rows
        .into_iter()
        .filter(|r| p.sizes_gb.contains(&r.size_gb))
        .collect())
}

/// A size as people write it: `50GB`, `1050GB`, `1TB`. Whole terabytes use TB.
pub fn size_id(n_gb: u32) -> String {
    if n_gb >= 1000 && n_gb.is_multiple_of(1000) {
        format!("{}TB", n_gb / 1000)
    } else {
        format!("{n_gb}GB")
    }
}

/// The size in GB of an id like `1TB`, `100gb` or ` 1 tb `; none for anything else.
pub fn parse_size(id: &str) -> Option<u32> {
    let s: String = id
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();
    let (num, mult) = if let Some(n) = s.strip_suffix("TB") {
        (n, 1000u64)
    } else {
        (s.strip_suffix("GB")?, 1u64)
    };
    if num.is_empty() || num.len() > 9 || !num.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let gb = num.parse::<u64>().ok()?.checked_mul(mult)?;
    if gb == 0 {
        return None;
    }
    u32::try_from(gb).ok()
}

/// What one customer of a size earns or loses a month at a fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Margin {
    /// The price a month without VAT.
    pub net_cents_month: i64,
    /// What is left after fees, support and storage.
    pub cents_month: i64,
    /// `cents_month` as a share of the net price.
    pub permille: i64,
}

fn margin_micro(
    n_gb: u32,
    gross_cents: i64,
    period: Period,
    fill_permille: u32,
    cost_cents_per_tb_month: u32,
    p: &LadderParams,
) -> (i128, i128) {
    let months = period.months();
    let v = i128::from(p.vat_permille);
    let g = i128::from(gross_cents);
    let net = g * MICRO * 1000 / ((1000 + v) * months);
    let fees = (g * i128::from(p.fee_ppm) + i128::from(p.fee_fixed_cents) * MICRO) / months;
    let storage =
        i128::from(n_gb) * i128::from(fill_permille) * i128::from(cost_cents_per_tb_month);
    let m = net - fees - i128::from(p.support_cents_month) * MICRO - storage;
    (net, m)
}

/// The margin of one customer of `n_gb` paying `gross_cents` per `period`, at `fill_permille` of
/// the quota used, with storage at `cost_cents_per_tb_month` (a stage's cost per stored TB).
pub fn margin(
    n_gb: u32,
    gross_cents: i64,
    period: Period,
    fill_permille: u32,
    cost_cents_per_tb_month: u32,
    p: &LadderParams,
) -> Margin {
    let (net, m) = margin_micro(
        n_gb,
        gross_cents,
        period,
        fill_permille,
        cost_cents_per_tb_month,
        p,
    );
    Margin {
        net_cents_month: round_micro(net),
        cents_month: round_micro(m),
        permille: if net > 0 { to_i64(m * 1000 / net) } else { 0 },
    }
}

/// The fill (permille of the quota) above which a customer of this price loses money; more than
/// 1000 when it never does, 0 when it always does.
pub fn break_even_fill_permille(
    n_gb: u32,
    gross_cents: i64,
    period: Period,
    cost_cents_per_tb_month: u32,
    p: &LadderParams,
) -> Option<u32> {
    let (_, before_storage) =
        margin_micro(n_gb, gross_cents, period, 0, cost_cents_per_tb_month, p);
    let full = i128::from(n_gb) * 1000 * i128::from(cost_cents_per_tb_month);
    if full <= 0 {
        return None;
    }
    if before_storage <= 0 {
        return Some(0);
    }
    Some(u32::try_from(before_storage * 1000 / full).unwrap_or(u32::MAX))
}

/// What a stage of the cluster costs. Placeholders from the storage design until the cost model
/// supplies them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StageCost {
    /// The stage's short name (`0`, `1'`, `2`).
    pub stage: &'static str,
    pub label: &'static str,
    /// One stored TB a month at the price basis (85 % of the usable capacity), the copy included:
    /// the cost the margins use.
    pub cents_per_tb_month: u32,
    /// The servers a month, whatever is stored: the scenario's fixed cost.
    pub fixed_cents_month: i64,
    /// The off-site copy per stored TB a month (stage 0 only).
    pub copy_cents_per_tb_month: u32,
    /// The usable capacity (4 of 6 shards of the raw disks): what can be sold at most.
    pub usable_tb: u32,
}

/// The stages the Prices page compares.
pub static STAGES: [StageCost; 3] = [
    StageCost {
        stage: "0",
        label: "one server, 12 x 16 TB, with the off-site copy",
        cents_per_tb_month: 675,
        fixed_cents_month: 51_400,
        copy_cents_per_tb_month: 203,
        usable_tb: 128,
    },
    StageCost {
        stage: "1'",
        label: "three servers in three datacenters, 12 x 16 TB each",
        cents_per_tb_month: 472,
        fixed_cents_month: 154_200,
        copy_cents_per_tb_month: 0,
        usable_tb: 384,
    },
    StageCost {
        stage: "2",
        label: "three servers with 12 x 24 TB (or own hardware in colocation)",
        cents_per_tb_month: 320,
        fixed_cents_month: 156_876,
        copy_cents_per_tb_month: 0,
        usable_tb: 576,
    },
];

pub fn stage_cost(stage: &str) -> Option<&'static StageCost> {
    STAGES.iter().find(|s| s.stage == stage.trim())
}

/// The worst a ladder can do: every byte of the capacity sold as one size and period, at 100 %
/// fill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exposure {
    pub size_gb: u32,
    pub period: Period,
    /// One customer's margin a month at 100 % fill.
    pub cents_month: i64,
    pub per_tb_cents_month: i64,
    /// The whole capacity sold this way, a month.
    pub sold_out_cents_month: i64,
}

/// The row and period that lose the most with the capacity (`usable_bytes`) sold out and full.
pub fn worst_case(
    rows: &[Price],
    usable_bytes: u64,
    cost_cents_per_tb_month: u32,
    p: &LadderParams,
) -> Option<Exposure> {
    let mut worst: Option<Exposure> = None;
    for r in rows.iter().filter(|r| r.size_gb > 0) {
        for (period, cents) in [(Period::Month, r.month_cents), (Period::Year, r.year_cents)] {
            let m = margin(r.size_gb, cents, period, 1000, cost_cents_per_tb_month, p).cents_month;
            let bytes = i128::from(r.size_gb) * i128::from(GB);
            let sold_out = to_i64(i128::from(m) * i128::from(usable_bytes) / bytes);
            let e = Exposure {
                size_gb: r.size_gb,
                period,
                cents_month: m,
                per_tb_cents_month: to_i64(i128::from(m) * 1000 / i128::from(r.size_gb)),
                sold_out_cents_month: sold_out,
            };
            if worst
                .as_ref()
                .is_none_or(|w| e.sold_out_cents_month < w.sold_out_cents_month)
            {
                worst = Some(e);
            }
        }
    }
    worst
}

/// A tier's share of the customers in a what-if mix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Share {
    pub size_gb: u32,
    pub permille: u32,
}

/// A month of a what-if: `customers` in the mix at a fill on a stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scenario {
    pub customers: u32,
    /// What the customers pay without VAT.
    pub revenue_cents_month: i64,
    pub fees_cents_month: i64,
    pub support_cents_month: i64,
    /// The stage's servers, the other fixed costs and the off-site copy of what is stored.
    pub infra_cents_month: i64,
    pub profit_cents_month: i64,
    /// The quota sold (each tier reserves its full quota).
    pub sold_quota_gb: u64,
    pub stored_gb: u64,
    /// How many customers of this mix the stage's capacity holds.
    pub sold_out_customers: u64,
    /// The profit with that many customers at 100 % fill.
    pub sold_out_profit_cents_month: i64,
}

/// The month's totals in micro-cents for `customers_milli` thousandths of customers.
fn scenario_totals(
    rows: &[Price],
    mix: &[Share],
    customers_milli: i128,
    yearly_permille: u32,
    fill_permille: u32,
    stage: &StageCost,
    p: &LadderParams,
) -> [i128; 7] {
    let v = i128::from(p.vat_permille);
    let y = i128::from(yearly_permille.min(1000));
    let (mut revenue, mut fees, mut support, mut sold_milli, mut stored_milli) = (0, 0, 0, 0, 0);
    for s in mix {
        let Some(r) = rows.iter().find(|r| r.size_gb == s.size_gb) else {
            continue;
        };
        let c = customers_milli * i128::from(s.permille) / 1000;
        let (gm, gy) = (i128::from(r.month_cents), i128::from(r.year_cents));
        let net_m = gm * MICRO * 1000 / (1000 + v);
        let net_y = gy * MICRO * 1000 / ((1000 + v) * 12);
        let fee_m = gm * i128::from(p.fee_ppm) + i128::from(p.fee_fixed_cents) * MICRO;
        let fee_y = (gy * i128::from(p.fee_ppm) + i128::from(p.fee_fixed_cents) * MICRO) / 12;
        let net = (net_m * (1000 - y) + net_y * y) / 1000;
        let fee = (fee_m * (1000 - y) + fee_y * y) / 1000;
        revenue += c * net / 1000;
        fees += c * fee / 1000;
        support += c * i128::from(p.support_cents_month) * MICRO / 1000;
        sold_milli += c * i128::from(r.size_gb);
        stored_milli += c * i128::from(r.size_gb) * i128::from(fill_permille) / 1000;
    }
    // stored_milli is in thousandths of a GB: a millionth of a TB, so times the cents per TB it is
    // micro-cents
    let infra = (i128::from(stage.fixed_cents_month) + i128::from(OTHER_FIXED_CENTS_MONTH)) * MICRO
        + stored_milli * i128::from(stage.copy_cents_per_tb_month);
    let profit = revenue - fees - support - infra;
    [
        revenue,
        fees,
        support,
        infra,
        profit,
        sold_milli,
        stored_milli,
    ]
}

/// A what-if month: `customers` spread over the tiers by `mix`, `yearly_permille` of them paying
/// yearly, each using `fill_permille` of the quota, on `stage`; and the same mix with the
/// stage's capacity sold out at 100 % fill.
pub fn scenario(
    rows: &[Price],
    mix: &[Share],
    customers: u32,
    yearly_permille: u32,
    fill_permille: u32,
    stage: &StageCost,
    p: &LadderParams,
) -> Scenario {
    let t = scenario_totals(
        rows,
        mix,
        i128::from(customers) * 1000,
        yearly_permille,
        fill_permille,
        stage,
        p,
    );
    // the quota one customer of the mix reserves, in thousandths of a GB
    let per_customer: i128 = mix
        .iter()
        .filter(|s| rows.iter().any(|r| r.size_gb == s.size_gb))
        .map(|s| i128::from(s.permille) * i128::from(s.size_gb))
        .sum();
    let usable_milli = i128::from(stage.usable_tb) * 1000 * 1000;
    let max = if per_customer > 0 {
        usable_milli / per_customer
    } else {
        0
    };
    let full = scenario_totals(rows, mix, max * 1000, yearly_permille, 1000, stage, p);
    Scenario {
        customers,
        revenue_cents_month: round_micro(t[0]),
        fees_cents_month: round_micro(t[1]),
        support_cents_month: round_micro(t[2]),
        infra_cents_month: round_micro(t[3]),
        profit_cents_month: round_micro(t[4]),
        sold_quota_gb: u64::try_from(t[5] / 1000).unwrap_or(0),
        stored_gb: u64::try_from(t[6] / 1000).unwrap_or(0),
        sold_out_customers: u64::try_from(max).unwrap_or(0),
        sold_out_profit_cents_month: round_micro(full[4]),
    }
}
