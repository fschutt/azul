//! What the capacity page shows (planning/architecture.md section 2.4: "The stage-0 server measures it (12); AzCtl's
//! capacity page shows each group's measured peak against its measured capacity").
//!
//! Three fixed-size measures of the batcher: how many batches and requests it handled, how long requests waited (a
//! histogram with log2 buckets in milliseconds), and the peak number of requests polled in any 1,000 ms window of the
//! run. Nothing here grows with time (planning/architecture.md 1.4 rule 4): the histogram is an array and the peak
//! meter keeps at most [`PEAK_SLOTS`] records.
//!
//! Caller: S34-int (the leader's metrics and AzCtl's capacity page read `Batcher::stats`), S34b `headroom.rs` (a
//! group's measured peak against its measured capacity).

use std::collections::VecDeque;

use azlin_proto::units::Millis;

use crate::queue::MonoTime;

/// The buckets of a [`WaitHistogram`]. Bucket 0 holds waits of 0 ms, bucket `k` (1 to 22) the waits from 2^(k-1) ms up
/// to 2^k ms exclusive, and the last bucket every wait of 2^22 ms (about 70 minutes) or more: no queue the limits
/// allow comes near it.
pub const WAIT_BUCKETS: usize = 24;

/// The window the peak is measured in: planning/architecture.md 2.4 counts requests "a second".
pub const PEAK_WINDOW: Millis = Millis::new(1_000);

/// The records a [`PeakMeter`] keeps: one per batch polled inside the window. The deadline cuts at most one batch per
/// 2 ms (500 a second) and a group at its estimated capacity adds about ten full batches a second (10,000 requests
/// in batches of 1,000), so a window holds about 510 batches and the meter has twice that. Past this many batches
/// inside one window the two oldest records merge, which can only overstate the peak, never understate it.
pub const PEAK_SLOTS: usize = 1_024;

/// How long requests waited between their arrival and the batch that carried them, in log2 buckets of milliseconds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WaitHistogram {
    buckets: [u64; WAIT_BUCKETS],
}

impl WaitHistogram {
    /// The bucket a wait falls in: 0 for no wait, else the bit length of the milliseconds (1 ms is bucket 1, 2 and 3
    /// ms bucket 2, 4 to 7 ms bucket 3, ...), the last bucket for everything past it.
    #[must_use]
    pub fn bucket_of(wait: Millis) -> usize {
        let bits = u64::BITS.saturating_sub(wait.get().leading_zeros());
        let bucket = usize::try_from(bits).unwrap_or(WAIT_BUCKETS);
        bucket.min(WAIT_BUCKETS.saturating_sub(1))
    }

    /// The requests that waited a time in `bucket`; none for a bucket the histogram has not.
    #[must_use]
    pub fn count(&self, bucket: usize) -> u64 {
        match self.buckets.get(bucket) {
            Some(n) => *n,
            None => 0,
        }
    }

    /// Every request counted.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.buckets
            .iter()
            .fold(0u64, |sum, n| sum.saturating_add(*n))
    }

    pub(crate) fn record(&mut self, wait: Millis) {
        if let Some(n) = self.buckets.get_mut(WaitHistogram::bucket_of(wait)) {
            *n = n.saturating_add(1);
        }
    }
}

/// The requests polled by one batch, and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot {
    at: MonoTime,
    count: u64,
}

/// The highest number of requests polled inside any [`PEAK_WINDOW`] of the run.
///
/// Two polls at `a <= b` are inside one window when `b - a` is under 1,000 ms. The meter keeps the polls of the window
/// that ends at the last one and takes the maximum of their sum each time; it is exact while the window holds at most
/// [`PEAK_SLOTS`] batches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeakMeter {
    slots: VecDeque<Slot>,
    in_window: u64,
    peak: u32,
}

impl Default for PeakMeter {
    fn default() -> PeakMeter {
        PeakMeter {
            slots: VecDeque::with_capacity(PEAK_SLOTS),
            in_window: 0,
            peak: 0,
        }
    }
}

impl PeakMeter {
    /// The most requests polled inside one window so far.
    #[must_use]
    pub fn peak(&self) -> u32 {
        self.peak
    }

    /// The records held now.
    #[cfg(test)]
    pub(crate) fn slots(&self) -> usize {
        self.slots.len()
    }

    /// A batch of `count` requests was polled at `now` (which is not before an earlier record).
    pub(crate) fn record(&mut self, now: MonoTime, count: u32) {
        loop {
            let expired = match self.slots.front() {
                Some(front) if now.since(front.at) >= PEAK_WINDOW => front.count,
                Some(_) | None => break,
            };
            self.slots.pop_front();
            self.in_window = self.in_window.saturating_sub(expired);
        }
        if count == 0 {
            return;
        }
        if self.slots.len() >= PEAK_SLOTS {
            if let (Some(oldest), Some(second)) = (self.slots.pop_front(), self.slots.pop_front()) {
                self.slots.push_front(Slot {
                    at: second.at,
                    count: oldest.count.saturating_add(second.count),
                });
            }
        }
        self.slots.push_back(Slot {
            at: now,
            count: u64::from(count),
        });
        self.in_window = self.in_window.saturating_add(u64::from(count));
        let in_window = u32::try_from(self.in_window).unwrap_or(u32::MAX);
        self.peak = self.peak.max(in_window);
    }
}

/// What the batcher counted since it started. The fields are read by the capacity page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchStats {
    /// Batches polled (a batch of internal entries alone counts).
    pub batches: u64,
    /// Account requests polled: the internal entries of the leader are not requests.
    pub requests: u64,
    /// The most account requests queued at once, as seen after a push.
    pub max_queued: u32,
    /// How long the requests polled had waited.
    pub waits: WaitHistogram,
    /// The most requests polled inside any 1,000 ms window.
    pub peak_per_second: PeakMeter,
}

impl BatchStats {
    pub(crate) fn queued(&mut self, queued: u32) {
        self.max_queued = self.max_queued.max(queued);
    }

    pub(crate) fn waited(&mut self, wait: Millis) {
        self.waits.record(wait);
    }

    pub(crate) fn flushed(&mut self, now: MonoTime, requests: u32) {
        self.batches = self.batches.saturating_add(1);
        self.requests = self.requests.saturating_add(u64::from(requests));
        self.peak_per_second.record(now, requests);
    }
}
