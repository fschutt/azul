//! The store: every series with its three tiers. The caller owns it (a struct, no global state).
//!
//! A point comes in as a raw point on the minute (a second one on the same minute replaces the
//! first). Old points are folded into buckets of the tier above ([`Store::compact`]), and the cuts
//! are whole buckets, so a middle bucket is never made of points that are still raw and a query can
//! read the three tiers one after the other without counting a time twice.
//!
//! What a bucket keeps: the mean, the smallest, the biggest and the last value, and how many points
//! it holds. A gauge is read by its mean (or its extremes), a counter by its last value, a state by
//! its biggest value (the worst).
//!
//! The age of a point is judged by our own clock ([`Store::set_clock`]) and by the other points of the same series. A server whose clock is
//! wrong therefore changes its own series only. Example: `web-1` sends a point of the year 2100. The points of `web-2` keep their tiers, and its
//! alarms go on.

use std::collections::BTreeMap;

use crate::{
    limits::Limits,
    model::{Key, Kind, Refusal, Time, AHEAD_MAX},
    retention::Retention,
};

/// One raw point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub t: Time,
    pub v: f64,
}

/// A stretch of time folded into five numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bucket {
    /// The start of the stretch.
    pub t: Time,
    pub mean: f64,
    pub min: f64,
    pub max: f64,
    /// The value of the newest point in the bucket, and when it was.
    pub last: f64,
    pub last_t: Time,
    /// How many points went in.
    pub count: u32,
}

impl Bucket {
    /// The bucket that starts at `t` and holds one point.
    #[must_use]
    pub fn of_point(t: Time, point: Point) -> Bucket {
        Bucket { t, mean: point.v, min: point.v, max: point.v, last: point.v, last_t: point.t, count: 1 }
    }

    /// Folds `other` into this bucket.
    pub fn merge(&mut self, other: &Bucket) {
        let total = u64::from(self.count) + u64::from(other.count);
        if total == 0 {
            return;
        }
        // the weights are counts: a mean of means that is exact
        let mean = (self.mean * f64::from(self.count) + other.mean * f64::from(other.count)) / total as f64;
        self.mean = mean;
        self.min = self.min.min(other.min);
        self.max = self.max.max(other.max);
        if other.last_t >= self.last_t {
            self.last = other.last;
            self.last_t = other.last_t;
        }
        self.count = u32::try_from(total).unwrap_or(u32::MAX);
    }
}

/// Which tier above the raw one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TierId {
    Middle,
    Long,
}

/// The three tiers of one series.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub kind: Kind,
    /// Raw points, oldest first.
    pub raw: Vec<Point>,
    /// Middle buckets, oldest first.
    pub mid: Vec<Bucket>,
    /// Day buckets, oldest first.
    pub long: Vec<Bucket>,
}

/// A part of a series as a query reads it: a raw point is a cell of one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub t: Time,
    pub mean: f64,
    pub min: f64,
    pub max: f64,
    pub last: f64,
    pub last_t: Time,
    pub count: u32,
}

impl Cell {
    fn of_bucket(b: &Bucket) -> Cell {
        Cell { t: b.t, mean: b.mean, min: b.min, max: b.max, last: b.last, last_t: b.last_t, count: b.count }
    }

    fn of_point(p: &Point) -> Cell {
        Cell { t: p.t, mean: p.v, min: p.v, max: p.v, last: p.v, last_t: p.t, count: 1 }
    }
}

impl Series {
    fn new(kind: Kind) -> Series {
        Series { kind, raw: Vec::new(), mid: Vec::new(), long: Vec::new() }
    }

    /// The whole series as cells, oldest first: day buckets, middle buckets, raw points.
    #[must_use]
    pub fn cells(&self) -> Vec<Cell> {
        let mut out = Vec::with_capacity(self.long.len() + self.mid.len() + self.raw.len());
        out.extend(self.long.iter().map(Cell::of_bucket));
        out.extend(self.mid.iter().map(Cell::of_bucket));
        out.extend(self.raw.iter().map(Cell::of_point));
        out
    }

    /// How many numbers the series holds.
    #[must_use]
    pub fn size(&self) -> usize {
        self.raw.len() + self.mid.len() + self.long.len()
    }

    /// The raw points up to `now`. A point that is later by more than [`AHEAD_MAX`] has a wrong time and is left out.
    #[must_use]
    pub fn raw_until(&self, now: Time) -> &[Point] {
        let end = now.saturating_add(AHEAD_MAX);
        &self.raw[..self.raw.partition_point(|p| p.t <= end)]
    }

    /// The newest value and its time, as far as it is not later than `now` (see [`Series::raw_until`]).
    #[must_use]
    pub fn last_until(&self, now: Time) -> Option<Point> {
        let end = now.saturating_add(AHEAD_MAX);
        let of = |list: &[Bucket]| list.iter().rev().find(|b| b.last_t <= end).map(|b| Point { t: b.last_t, v: b.last });
        self.raw_until(now).last().copied().or_else(|| of(&self.mid)).or_else(|| of(&self.long))
    }

    /// The newest time in any of the three tiers, 0 for an empty series.
    fn high(&self) -> Time {
        let of = |list: &[Bucket]| list.last().map_or(0, |b| b.last_t);
        self.raw.last().map_or(0, |p| p.t).max(of(&self.mid)).max(of(&self.long))
    }
}

/// Puts `bucket` into the sorted `list`: merged into the one with the same start, else inserted.
fn put_bucket(list: &mut Vec<Bucket>, bucket: Bucket) {
    match list.binary_search_by_key(&bucket.t, |b| b.t) {
        Ok(i) => list[i].merge(&bucket),
        Err(i) => list.insert(i, bucket),
    }
}

/// Puts `bucket` into `list`, or keeps what is there when that holds at least as many points (a
/// bucket that is read twice must not count twice).
fn replace_bucket(list: &mut Vec<Bucket>, bucket: Bucket) {
    match list.binary_search_by_key(&bucket.t, |b| b.t) {
        Ok(i) => {
            if bucket.count > list[i].count {
                list[i] = bucket;
            }
        }
        Err(i) => list.insert(i, bucket),
    }
}

/// All the series.
#[derive(Clone, Debug)]
pub struct Store {
    pub limits: Limits,
    pub retention: Retention,
    series: BTreeMap<Key, Series>,
    /// How many series each server has ([`owner_of`]).
    held: BTreeMap<String, usize>,
    /// What our own clock said last ([`Store::set_clock`]), and [`Time::MAX`] as long as nobody told the store.
    clock: Time,
}

/// The server that a series is of: the label that the reader of a dump gives it, never a word of the dump. Empty for a series without one.
fn owner_of(key: &Key) -> &str {
    key.label("server").unwrap_or_default()
}

impl Store {
    /// An empty store.
    #[must_use]
    pub fn new(limits: Limits, retention: Retention) -> Store {
        Store { limits, retention, series: BTreeMap::new(), held: BTreeMap::new(), clock: Time::MAX }
    }

    /// An empty store with the default caps and tiers.
    #[must_use]
    pub fn standard() -> Store {
        Store::new(Limits::default(), Retention::default())
    }

    /// How many series.
    #[must_use]
    pub fn len(&self) -> usize {
        self.series.len()
    }

    /// No series yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.series.is_empty()
    }

    /// The time of the newest point of all series, as far as it is not later than `now` (0 for an empty store).
    #[must_use]
    pub fn newest(&self, now: Time) -> Time {
        self.series.values().filter_map(|s| s.last_until(now)).map(|p| p.t).max().unwrap_or(0)
    }

    /// Tells the store what our own clock says. [`Store::push`] then counts the age of a point back from `now` at the latest, also when the
    /// series already holds a point of a later time.
    pub fn set_clock(&mut self, now: Time) {
        self.clock = now;
    }

    /// Every series with its key, in key order.
    pub fn iter(&self) -> impl Iterator<Item = (&Key, &Series)> {
        self.series.iter()
    }

    /// One series.
    #[must_use]
    pub fn get(&self, key: &Key) -> Option<&Series> {
        self.series.get(key)
    }

    /// The numbers all series hold together.
    #[must_use]
    pub fn size(&self) -> usize {
        self.series.values().map(Series::size).sum()
    }

    fn entry(&mut self, key: &Key, kind: Kind) -> Result<&mut Series, Refusal> {
        let max = self.limits.series;
        if !self.series.contains_key(key) {
            if self.series.len() >= max {
                self.make_room(owner_of(key))?;
            }
            self.series.insert(key.clone(), Series::new(kind));
            *self.held.entry(owner_of(key).to_string()).or_default() += 1;
        }
        // the key is there now
        self.series.get_mut(key).ok_or(Refusal::TooManySeries { max })
    }

    /// Makes room for a new series of `owner` in a full store: the server that has the most series gives one up when it has more than `owner` is
    /// about to have. So each server has a share of the store, whatever another one sends, and one that is alone has all of it. The series that
    /// goes is the one with the fewest points: names that are made up have few, and the numbers of weeks stay.
    fn make_room(&mut self, owner: &str) -> Result<(), Refusal> {
        let refused = Refusal::TooManySeries { max: self.limits.series };
        let own = self.held.get(owner).copied().unwrap_or_default();
        let Some(crowd) = self.held.iter().max_by_key(|(_, count)| **count).filter(|(_, count)| **count > own + 1).map(|(name, _)| name.clone()) else { return Err(refused) };
        let Some(gone) = self.series.iter().filter(|(key, _)| owner_of(key) == crowd).min_by_key(|(_, series)| series.size()).map(|(key, _)| key.clone()) else { return Err(refused) };
        self.series.remove(&gone);
        if let Some(count) = self.held.get_mut(&crowd) {
            *count = count.saturating_sub(1);
        }
        Ok(())
    }

    /// Adds a point. The time is cut down to the minute. A point older than the raw tier goes into
    /// the bucket it belongs to. Its age is counted back from the newest point of the same series.
    ///
    /// # Errors
    ///
    /// The value is not finite, or the store holds the most series it may, this one is new and its server has its share.
    pub fn push(&mut self, key: &Key, kind: Kind, t: Time, v: f64) -> Result<(), Refusal> {
        if !v.is_finite() {
            return Err(Refusal::NotFinite);
        }
        let retention = self.retention;
        let t = t - t % retention.raw_step.max(1);
        let latest = self.clock.saturating_add(AHEAD_MAX);
        let series = self.entry(key, kind)?;
        series.kind = kind;
        let high = series.high().max(t).min(latest);
        let raw_cut = retention.raw_cut(high);
        if t >= raw_cut {
            match series.raw.binary_search_by_key(&t, |p| p.t) {
                Ok(i) => series.raw[i].v = v,
                Err(i) => series.raw.insert(i, Point { t, v }),
            }
            return Ok(());
        }
        let point = Point { t, v };
        if t >= retention.mid_cut(high) {
            put_bucket(&mut series.mid, Bucket::of_point(t - t % retention.mid_step, point));
        } else if t >= retention.long_cut(high) {
            put_bucket(&mut series.long, Bucket::of_point(t - t % retention.long_step, point));
        }
        Ok(())
    }

    /// Adds a bucket that was read from somewhere else (a dump, a file). A bucket with the same
    /// start and as many points is not added again.
    ///
    /// # Errors
    ///
    /// The store holds the most series it may, this one is new and its server has its share, or a number is not finite.
    pub fn merge_bucket(&mut self, key: &Key, kind: Kind, tier: TierId, bucket: Bucket) -> Result<(), Refusal> {
        if ![bucket.mean, bucket.min, bucket.max, bucket.last].iter().all(|v| v.is_finite()) {
            return Err(Refusal::NotFinite);
        }
        let series = self.entry(key, kind)?;
        series.kind = kind;
        match tier {
            TierId::Middle => replace_bucket(&mut series.mid, bucket),
            TierId::Long => replace_bucket(&mut series.long, bucket),
        }
        Ok(())
    }

    /// Whether [`Store::compact`] would change anything at `now`.
    #[must_use]
    pub fn needs_compaction(&self, now: Time) -> bool {
        let (raw_cut, mid_cut, long_cut) = (self.retention.raw_cut(now), self.retention.mid_cut(now), self.retention.long_cut(now));
        self.series.values().any(|s| s.raw.first().is_some_and(|p| p.t < raw_cut) || s.mid.first().is_some_and(|b| b.t < mid_cut) || s.long.first().is_some_and(|b| b.t < long_cut))
    }

    /// Folds what is older than its tier into the tier above, and drops what is older than the
    /// last tier. A series that has nothing left is removed. The age is counted back from `now`, our own clock, so a point with a wrong time
    /// deletes nothing.
    pub fn compact(&mut self, now: Time) {
        let retention = self.retention;
        self.clock = now;
        let (raw_cut, mid_cut, long_cut) = (retention.raw_cut(now), retention.mid_cut(now), retention.long_cut(now));
        for series in self.series.values_mut() {
            let split = series.raw.partition_point(|p| p.t < raw_cut);
            let folded: Vec<Point> = series.raw.drain(..split).collect();
            for point in folded {
                put_bucket(&mut series.mid, Bucket::of_point(point.t - point.t % retention.mid_step, point));
            }
            let split = series.mid.partition_point(|b| b.t < mid_cut);
            let folded: Vec<Bucket> = series.mid.drain(..split).collect();
            for bucket in folded {
                let mut moved = bucket;
                moved.t = bucket.t - bucket.t % retention.long_step;
                put_bucket(&mut series.long, moved);
            }
            let split = series.long.partition_point(|b| b.t < long_cut);
            series.long.drain(..split);
        }
        self.series.retain(|_, s| s.size() > 0);
        self.held.clear();
        for key in self.series.keys() {
            *self.held.entry(owner_of(key).to_string()).or_default() += 1;
        }
    }

    /// The series whose name is `name` and whose labels pass every filter.
    #[must_use]
    pub fn matching(&self, name: &str, filters: &[crate::query::Filter]) -> Vec<(&Key, &Series)> {
        self.series.iter().filter(|(k, _)| k.name == name && filters.iter().all(|f| f.matches(k))).collect()
    }
}
