//! Sound that an app pushes to a speech stream (`std` only).
//!
//! A [`SpeechFeed`] is one speaker's sound: a call's remote participant, a file, a bridge. The app
//! pushes mono samples at the rate the sound has, a stream started with
//! `SpeechSession::start_feed_stream` takes them and recognizes them, one speaker after the other,
//! on one thread and with one engine.
//!
//! A feed never blocks the pusher and never grows without bound: its queue holds a few seconds, the
//! oldest samples go first when nobody takes them, and every sample that went is counted.

use core::ffi::c_void;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Condvar, Mutex, PoisonError,
    },
    time::Duration,
};

use azul_css::{AzString, F32Vec};

/// The least rate a feed takes, Hz: below it there is no speech to hear.
pub const MIN_FEED_RATE: u32 = 8_000;
/// The most, Hz.
pub const MAX_FEED_RATE: u32 = 192_000;
/// How much sound a feed keeps for a stream that does not take it, ms.
pub const FEED_QUEUE_MS: u32 = 10_000;
/// The longest label, characters.
pub const MAX_LABEL_CHARS: usize = 64;
/// How many feeds one stream takes at once.
pub const MAX_FEEDS: usize = 64;

/// What wakes the thread of a stream: sound arrived, a feed was closed or added.
#[derive(Debug, Default)]
pub struct Wake {
    pending: Mutex<bool>,
    arrived: Condvar,
}

impl Wake {
    pub fn notify(&self) {
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.arrived.notify_all();
    }

    /// Waits up to `ms` for something to arrive; at once when something did since the last wait.
    pub fn wait(&self, ms: u64) {
        let pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let mut pending = self
            .arrived
            .wait_timeout_while(pending, Duration::from_millis(ms), |pending| !*pending)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
        *pending = false;
    }
}

#[derive(Debug, Default)]
struct Queue {
    samples: VecDeque<f32>,
    closed: bool,
}

/// What a feed shares between its handles and the stream that takes it.
#[derive(Debug)]
pub struct FeedShared {
    label: String,
    rate: u32,
    /// What was kept to the limits when the feed was made (empty when nothing was).
    note: String,
    capacity: usize,
    queue: Mutex<Queue>,
    dropped: AtomicU64,
    silence_ms: AtomicU64,
    wake: Mutex<Option<Arc<Wake>>>,
}

/// What one take of a feed's sound found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Taken {
    /// The feed is closed and everything it had is taken.
    pub finished: bool,
}

impl FeedShared {
    fn new(label: &str, rate: u32) -> Self {
        let mut notes: Vec<String> = Vec::new();
        let label: String = if label.chars().count() > MAX_LABEL_CHARS {
            notes.push(format!("the label is longer than {MAX_LABEL_CHARS} characters: it was cut"));
            label.chars().take(MAX_LABEL_CHARS).collect()
        } else {
            label.to_string()
        };
        let rate = if rate < MIN_FEED_RATE {
            notes.push(format!("the rate of {rate} Hz is below {MIN_FEED_RATE} Hz: using {MIN_FEED_RATE} Hz"));
            MIN_FEED_RATE
        } else if rate > MAX_FEED_RATE {
            notes.push(format!("the rate of {rate} Hz is above {MAX_FEED_RATE} Hz: using {MAX_FEED_RATE} Hz"));
            MAX_FEED_RATE
        } else {
            rate
        };
        Self {
            label,
            rate,
            note: notes.join("; "),
            capacity: (u64::from(rate) * u64::from(FEED_QUEUE_MS) / 1000) as usize,
            queue: Mutex::new(Queue::default()),
            dropped: AtomicU64::new(0),
            silence_ms: AtomicU64::new(0),
            wake: Mutex::new(None),
        }
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Moves everything queued to the end of `out`.
    pub fn take(&self, out: &mut Vec<f32>) -> Taken {
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        out.extend(queue.samples.drain(..));
        Taken { finished: queue.closed }
    }

    pub fn is_closed(&self) -> bool {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner).closed
    }

    /// The stream says that it put `ms` of silence into this feed's sound.
    pub fn add_silence_ms(&self, ms: u64) {
        self.silence_ms.fetch_add(ms, Ordering::Relaxed);
    }

    fn notify(&self) {
        let wake = self.wake.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(wake) = wake {
            wake.notify();
        }
    }

    fn push(&self, samples: &[f32]) {
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        if queue.closed {
            self.dropped.fetch_add(samples.len() as u64, Ordering::Relaxed);
            return;
        }
        // A push longer than the queue keeps its newest samples.
        let (lost_here, kept) = if samples.len() > self.capacity {
            (samples.len() - self.capacity, &samples[samples.len() - self.capacity..])
        } else {
            (0, samples)
        };
        // The room the queue needs: the oldest samples go.
        let overflow = (queue.samples.len() + kept.len()).saturating_sub(self.capacity);
        for _ in 0..overflow {
            queue.samples.pop_front();
        }
        queue
            .samples
            .extend(kept.iter().map(|s| if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 }));
        drop(queue);
        let lost = lost_here + overflow;
        if lost > 0 {
            self.dropped.fetch_add(lost as u64, Ordering::Relaxed);
        }
        self.notify();
    }

    fn close(&self) {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner).closed = true;
        self.notify();
    }
}

/// The feeds a stream takes: those added since the thread of the stream looked, and what wakes it.
#[derive(Debug, Clone)]
pub struct FeedSet {
    shared: Arc<FeedSetShared>,
}

#[derive(Debug)]
struct FeedSetShared {
    fresh: Mutex<Vec<Arc<FeedShared>>>,
    /// Feeds added and not yet let go.
    active: AtomicUsize,
    wake: Arc<Wake>,
}

impl Default for FeedSet {
    fn default() -> Self {
        Self::new()
    }
}

impl FeedSet {
    #[must_use]
    pub fn new() -> Self {
        Self {
            shared: Arc::new(FeedSetShared {
                fresh: Mutex::new(Vec::new()),
                active: AtomicUsize::new(0),
                wake: Arc::new(Wake::default()),
            }),
        }
    }

    /// Adds `feed`; `Err` says why it was not taken (the feed is in a stream already, the stream
    /// has as many feeds as it takes, the feed is closed).
    ///
    /// # Errors
    /// The reason, as a sentence.
    pub fn add(&self, feed: &Arc<FeedShared>) -> Result<(), String> {
        if feed.is_closed() {
            return Err("the feed is closed".to_string());
        }
        let taken = self.shared.active.fetch_add(1, Ordering::SeqCst);
        if taken >= MAX_FEEDS {
            self.shared.active.fetch_sub(1, Ordering::SeqCst);
            return Err(format!("a stream takes {MAX_FEEDS} feeds at most"));
        }
        {
            let mut wake = feed.wake.lock().unwrap_or_else(PoisonError::into_inner);
            if wake.is_some() {
                self.shared.active.fetch_sub(1, Ordering::SeqCst);
                return Err("the feed is in a stream already".to_string());
            }
            *wake = Some(Arc::clone(&self.shared.wake));
        }
        self.shared.fresh.lock().unwrap_or_else(PoisonError::into_inner).push(Arc::clone(feed));
        self.shared.wake.notify();
        Ok(())
    }

    /// The feeds added since the last call.
    pub fn take_new(&self) -> Vec<Arc<FeedShared>> {
        std::mem::take(&mut *self.shared.fresh.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// A feed of the stream is over: its place is free.
    pub fn release(&self, feed: &FeedShared) {
        *feed.wake.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.shared.active.fetch_sub(1, Ordering::SeqCst);
    }

    /// Waits up to `ms` for sound, a closed feed or a new one.
    pub fn wait(&self, ms: u64) {
        self.shared.wake.wait(ms);
    }

    /// Wakes the thread of the stream (a stop or a cancel was asked for).
    pub fn wake(&self) {
        self.shared.wake.notify();
    }
}

/// One speaker's sound, pushed to a speech stream.
///
/// ```text
/// let stream = session.start_feed_stream(language, SpeechStreamOptions::default());
/// let feed = SpeechFeed::new("Ana", 48_000);
/// stream.add_feed(&feed);
/// feed.push(samples);   // mono, -1 to 1, as the sound comes
/// feed.close();         // the speaker left: the utterance that goes on is finished
/// ```
#[repr(C)]
pub struct SpeechFeed {
    /// Opaque pointer to the shared feed (null on a default handle).
    pub ptr: *mut c_void,
    /// Whether this handle owns one reference of the feed (every `clone` does).
    pub run_destructor: bool,
}

impl core::fmt::Debug for SpeechFeed {
    /// The label and the counts; never the pointer or the sound.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self.shared() {
            None => f.write_str("SpeechFeed(closed)"),
            Some(shared) => f
                .debug_struct("SpeechFeed")
                .field("label", &shared.label)
                .field("rate", &shared.rate)
                .field("dropped", &shared.dropped.load(Ordering::Relaxed))
                .finish_non_exhaustive(),
        }
    }
}

// SAFETY: a handle is one `Arc` reference of a `FeedShared`: the queue is behind a lock, the counts are
// atomics, and the stream that takes the feed holds its own `Arc`. `push`, `close` and the readers may be
// called from any thread, also at the same time (the thread that decodes a call's sound pushes while the
// window reads the counts). The generated bindings repeat this declaration for their mirror of the type
// (api.json `custom_impls` Send and Sync, read from here by autofix).
unsafe impl Send for SpeechFeed {}
unsafe impl Sync for SpeechFeed {}

impl Default for SpeechFeed {
    fn default() -> Self {
        Self {
            ptr: core::ptr::null_mut(),
            run_destructor: false,
        }
    }
}

impl Clone for SpeechFeed {
    fn clone(&self) -> Self {
        if self.ptr.is_null() {
            return Self::default();
        }
        // SAFETY: `ptr` came from `Arc::into_raw` of a `FeedShared` and is alive while a handle that
        // owns a reference exists; a clone takes one reference of its own.
        unsafe { Arc::increment_strong_count(self.ptr.cast::<FeedShared>()) };
        Self {
            ptr: self.ptr,
            run_destructor: true,
        }
    }
}

impl Drop for SpeechFeed {
    fn drop(&mut self) {
        if self.run_destructor && !self.ptr.is_null() {
            // SAFETY: this handle owns one reference.
            let shared = unsafe { Arc::from_raw(self.ptr.cast::<FeedShared>()) };
            self.ptr = core::ptr::null_mut();
            self.run_destructor = false;
            // The last handle going closes the feed of a stream: nobody is left to push to it, and what
            // the speaker was saying is finished. (The stream holds one reference of its own while it
            // takes the feed.)
            let attached = shared.wake.lock().unwrap_or_else(PoisonError::into_inner).is_some();
            if attached && Arc::strong_count(&shared) <= 2 {
                shared.close();
            }
        }
    }
}

impl SpeechFeed {
    /// A feed for the sound of one speaker.
    ///
    /// - `sample_rate` is the rate of the samples pushed, Hz (8000 to 192000: a rate outside is kept to it, `note` says so).
    /// - The recognizer resamples it itself: push what the call delivers (48000 Hz from a call, 16000 Hz from a file).
    ///
    /// # Arguments
    ///
    /// * `label` - Who is speaking (at most 64 characters); every event of this speaker carries it in `source`.
    /// * `sample_rate` - The rate of the samples that will be pushed, Hz.
    ///
    /// # Returns
    ///
    /// The feed; add it to a stream with `SpeechStream::add_feed`.
    #[must_use]
    pub fn create(label: AzString, sample_rate: u32) -> Self {
        let shared = Arc::new(FeedShared::new(label.as_str(), sample_rate));
        Self {
            ptr: Arc::into_raw(shared).cast_mut().cast::<c_void>(),
            run_destructor: true,
        }
    }

    pub(crate) fn shared(&self) -> Option<&FeedShared> {
        // SAFETY: a non-null `ptr` is alive while this handle is (see `Clone` and `Drop`).
        unsafe { self.ptr.cast::<FeedShared>().as_ref() }
    }

    /// The `Arc` of the shared feed, for the stream that takes it.
    pub(crate) fn arc(&self) -> Option<Arc<FeedShared>> {
        if self.ptr.is_null() {
            return None;
        }
        // SAFETY: `ptr` came from `Arc::into_raw` and a reference of this handle keeps it alive; the
        // extra reference taken here is the one the returned `Arc` owns.
        unsafe {
            Arc::increment_strong_count(self.ptr.cast::<FeedShared>());
            Some(Arc::from_raw(self.ptr.cast::<FeedShared>()))
        }
    }

    /// Pushes mono samples (-1 to 1) at the feed's rate.
    ///
    /// - Never waits. The feed keeps 10 s of sound for a stream that does not take it: past that the oldest samples go and `dropped_samples` counts them.
    /// - A sample that is not a number is taken as silence, one beyond -1 to 1 is cut to it.
    /// - Samples pushed after `close` are dropped and counted.
    ///
    /// # Arguments
    ///
    /// * `samples` - Mono samples, as the sound comes.
    pub fn push(&self, samples: F32Vec) {
        if let Some(shared) = self.shared() {
            shared.push(samples.as_slice());
        }
    }

    /// The speaker is gone: no more sound comes. The utterance that goes on is finished and its text delivered.
    pub fn close(&self) {
        if let Some(shared) = self.shared() {
            shared.close();
        }
    }

    /// Whether `close` was called.
    ///
    /// # Returns
    ///
    /// `true` if the feed is closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.shared().map_or(true, FeedShared::is_closed)
    }

    /// How many samples were dropped: the stream was behind by more than 10 s, or they came after `close`.
    ///
    /// # Returns
    ///
    /// The count, since the feed was made.
    #[must_use]
    pub fn dropped_samples(&self) -> u64 {
        self.shared().map_or(0, |shared| shared.dropped.load(Ordering::Relaxed))
    }

    /// How many milliseconds of silence the stream put into this speaker's sound: a gap of 300 ms or more without samples (the speaker muted, the network stalled) is filled so that an utterance can end.
    ///
    /// # Returns
    ///
    /// The milliseconds, since the feed was made.
    #[must_use]
    pub fn silence_ms(&self) -> u64 {
        self.shared().map_or(0, |shared| shared.silence_ms.load(Ordering::Relaxed))
    }

    /// What was kept to the limits when the feed was made (the rate, the label); empty when nothing was.
    ///
    /// # Returns
    ///
    /// A sentence, or an empty string.
    #[must_use]
    pub fn note(&self) -> AzString {
        AzString::from(self.shared().map(|shared| shared.note.clone()).unwrap_or_default())
    }
}

#[cfg(test)]
#[path = "feed_test.rs"]
mod feed_test;
