//! What a chaos check may PASS on (ARCH31-2; arch29/ARCH29.md 9.10.3 and R12; REVIEW28 C3-1,
//! C3-2, C4-4): an observation made INSIDE the window of a fault that FIRED, never a count taken
//! where the property could not have failed. The oracles that passed on nothing - a load that
//! stopped writing 21 s in, a "backfill" nobody seeded, a latency counted on the base delay - all
//! made the same mistake: the number they looked at was not from the fault's reign.
//!
//! The pieces, and who may make each:
//!
//! - [`Window`]: the span of one fault, from the moment the system under test SHOWED it took effect
//!   (a counter of its fault layer, a backlog its engine reports: read back, never assumed) to the
//!   moment the harness lifted it. There is no public constructor: only [`Window::of_reading`] and
//!   [`Window::of_disk_fault`], which read the system under test, make one.
//! - [`Observed`]: that `n > 0` observations were stamped inside a window. Its fields are private
//!   and [`Window::observe`] is the only door, so an observation of nothing cannot be written down.
//! - [`Verdict`]: `Held(Observed)`, `Violated(Observed)` or `NotRun(why)`. `NotRun` is never a
//!   pass: [`super::Suite::judge`] records it as a check that did not run, which fails the run and
//!   is counted in the summary.
//!
//! Every stamp is on the harness's own clock ([`now`]): milliseconds since the process first read
//! it. Nothing here reads the wall clock, so a stamp of the load and a stamp of a window compare.
//!
//! The code that survives the `azlin/1` port reads these properties, not interfaces
//! (arch29/ARCH29.md 9.10.10 rule 2): a window opens on what the node REPORTS, whatever carries
//! the report.

use std::future::Future;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use azlin_proto::admin_doc::DiskFaultState;
use azlin_proto::units::Millis;

use super::super::dev::DevNode;

/// The harness's clock: the whole milliseconds since this process first asked.
pub fn now() -> Millis {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    Millis::from_duration(EPOCH.get_or_init(Instant::now).elapsed())
}

/// The span of one fault: it opens at the stamp where the system under test showed the fault took
/// effect, and stays open until the harness lifts it ([`Window::lift`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    id: u64,
    from: Millis,
    /// None while the fault still holds.
    to: Option<Millis>,
}

/// `n` observations stamped inside the window `window`: what a verdict rests on. Only
/// [`Window::observe`] makes one, and it makes none for zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observed {
    window_id: u64,
    n: NonZeroU64,
}

impl Observed {
    /// How many observations.
    pub fn n(&self) -> u64 {
        self.n.get()
    }

    /// The window they were made in.
    pub fn window_id(&self) -> u64 {
        self.window_id
    }
}

/// What a check found over what it observed inside a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The property held over these observations.
    Held(Observed),
    /// The property did not hold over these observations.
    Violated(Observed),
    /// Nothing was observed inside the window (or no window opened): the check did not run, which
    /// is never a pass. The words say what was missing.
    NotRun(&'static str),
}

/// The ids of the windows of this process.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl Window {
    /// The window of a fault whose effect the system under test showed: `reading` is what it
    /// reported (a counter of its fault layer, a backlog, a count of what it moved) at the stamp
    /// `at`. A reading of zero is no effect, so no window: the fault has not acted yet.
    fn opened(reading: u64, at: Millis) -> Option<Window> {
        (reading > 0).then(|| Window {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            from: at,
            to: None,
        })
    }

    /// Asks `read` (a question to the system under test: its answer is a count of what the fault
    /// did) about once a second until the count is above zero, at most `limit`: the window opens at
    /// the stamp of that reading, never earlier. An error or a count that stays zero within `limit`
    /// is the fault that never fired: no window, and the check that wanted one does not run.
    ///
    /// # Errors
    ///
    /// `read` failed on its last try, or the count stayed zero for `limit`.
    pub async fn of_reading<F, Fut>(what: &str, limit: Duration, read: F) -> Result<Window, String>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<u64, String>>,
    {
        Window::polled(what, limit, Duration::from_secs(1), read).await
    }

    /// [`Window::of_reading`] asking every `every`.
    async fn polled<F, Fut>(
        what: &str,
        limit: Duration,
        every: Duration,
        mut read: F,
    ) -> Result<Window, String>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<u64, String>>,
    {
        let deadline = tokio::time::Instant::now() + limit;
        let mut last = format!("{what}: not read yet");
        loop {
            match read().await {
                Ok(n) => {
                    if let Some(w) = Window::opened(n, now()) {
                        return Ok(w);
                    }
                    last = format!("{what}: still 0");
                }
                Err(e) => last = format!("{what}: {e}"),
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(format!(
                    "the fault never took effect within {} ms, so there is no window to judge in ({last})",
                    limit.as_millis()
                ));
            }
            tokio::time::sleep(every).await;
        }
    }

    /// The window of the fault set on disk `label` of node `n`, opened when its fault layer says the
    /// fault ACTED: the counter `acted` names rose above zero.
    ///
    /// # Errors
    ///
    /// See [`Window::of_reading`].
    pub async fn of_disk_fault(
        n: &DevNode,
        label: &str,
        acted: Acted,
        limit: Duration,
    ) -> Result<Window, String> {
        let what = format!("{label}'s {}", acted.what());
        Window::of_reading(&what, limit, || async {
            super::proof::disk_fault_state(n, label)
                .await
                .map(|st| acted.read(&st))
        })
        .await
    }

    /// The window ends: the harness lifted the fault at `at`. A stamp after it is outside.
    #[must_use]
    pub fn lift(self, at: Millis) -> Window {
        Window {
            to: Some(at),
            ..self
        }
    }

    /// When it opened.
    pub fn from(&self) -> Millis {
        self.from
    }

    /// When the fault was lifted; none while it holds.
    pub fn lifted_at(&self) -> Option<Millis> {
        self.to
    }

    /// Its id, in the order the process opened them.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// How long it lasted, as of `now` while it is still open.
    pub fn length(&self, now: Millis) -> Millis {
        self.to.unwrap_or(now).saturating_sub(self.from)
    }

    /// Whether the stamp `t` is inside the window (its edges count; an open window has no end).
    pub fn contains(&self, t: Millis) -> bool {
        t >= self.from && self.to.is_none_or(|to| t <= to)
    }

    /// The observations of `stamps` inside the window (its edges count): none inside is no
    /// evidence, so no [`Observed`].
    pub fn observe(&self, stamps: &[Millis]) -> Option<Observed> {
        let n = stamps.iter().filter(|t| self.contains(**t)).count();
        NonZeroU64::new(n as u64).map(|n| Observed {
            window_id: self.id,
            n,
        })
    }

    /// [`Window::observe`], but every `slice` of the window must hold at least one observation: a
    /// load that wrote early in a long window and then went quiet was not observed THROUGH it (a
    /// count alone passes it: the first seconds make the count). The window is cut into slices of
    /// `slice` from its opening, the last one shorter; an open window reaches to `now`.
    pub fn observe_spread(
        &self,
        stamps: &[Millis],
        slice: Millis,
        now: Millis,
    ) -> Option<Observed> {
        let end = self.to.unwrap_or(now).get();
        let from = self.from.get();
        let width = slice.get().max(1);
        let slices = end.saturating_sub(from).div_ceil(width).max(1);
        for i in 0..slices {
            let lo = from + i * width;
            let hi = if i + 1 == slices { end } else { lo + width - 1 };
            if !stamps.iter().any(|t| (lo..=hi).contains(&t.get())) {
                return None;
            }
        }
        self.observe(stamps)
    }

    /// The verdict over `stamps`: `Held` when `holds`, `Violated` when not, both over what was
    /// observed inside the window; `NotRun(none)` when nothing was.
    pub fn judge(&self, stamps: &[Millis], holds: bool, none: &'static str) -> Verdict {
        match self.observe(stamps) {
            None => Verdict::NotRun(none),
            Some(o) if holds => Verdict::Held(o),
            Some(o) => Verdict::Violated(o),
        }
    }

    /// A window for a unit test of an oracle that is still open: it opened at `from`.
    #[cfg(test)]
    pub(crate) fn open_in_tests(from: u64) -> Window {
        Window {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            from: Millis::new(from),
            to: None,
        }
    }

    /// A window for a unit test of an oracle: it opened at `from` and was lifted at `to`.
    #[cfg(test)]
    pub(crate) fn in_tests(from: u64, to: u64) -> Window {
        Window {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            from: Millis::new(from),
            to: Some(Millis::new(to)),
        }
    }
}

/// Which counter of a disk's fault layer says the fault ACTED (`DiskFaultState`): `hits` counts
/// every I/O the fault changed, a base delay included; a latency fault's spikes are counted apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acted {
    /// An I/O was changed in any way (failed, delayed, flipped, torn, misdirected).
    Io,
    /// A latency fault drew its SPIKE: the tail the scenario judges, not the base delay.
    Spike,
}

impl Acted {
    /// The counter of `st` this names.
    pub fn read(self, st: &DiskFaultState) -> u64 {
        match self {
            Acted::Io => st.hits,
            Acted::Spike => st.spikes,
        }
    }

    fn what(self) -> &'static str {
        match self {
            Acted::Io => "changed I/Os",
            Acted::Spike => "latency spikes",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Millis {
        Millis::new(n)
    }

    /// REVIEW28 C3-2, ARCH31-2: a window observes the stamps inside it, its edges included, and
    /// nothing outside. None inside is no evidence at all - not an empty one.
    #[test]
    fn a_window_observes_only_the_stamps_inside_it_and_none_inside_is_no_evidence() {
        let w = Window::in_tests(100, 200);
        let stamps = [ms(50), ms(100), ms(150), ms(200), ms(201), ms(900)];
        let o = w.observe(&stamps).expect("three stamps are inside");
        assert_eq!((o.n(), o.window_id()), (3, w.id()));
        assert!(w.observe(&[ms(99), ms(201)]).is_none(), "both just outside");
        assert!(w.observe(&[]).is_none(), "no stamp at all");
    }

    /// A load that wrote early in a long window and then went quiet is not observed THROUGH it: a
    /// count passes it (the first seconds make the count), so every slice of the window must hold
    /// an observation. The shape of REVIEW28 C3-2: writes for 21 s, a window of 100.
    #[test]
    fn a_window_is_observed_through_only_when_every_slice_of_it_holds_an_observation() {
        let w = Window::in_tests(0, 100_000);
        let slice = ms(10_000);
        let every = |step: u64, upto: u64| -> Vec<Millis> {
            (0..upto).step_by(step as usize).map(ms).collect()
        };
        // writes for the first 21 s, then nothing: a count of 420 inside the window, and no
        // observation through it
        let early = every(50, 21_000);
        assert_eq!(w.observe(&early).map(|o| o.n()), Some(420));
        assert!(w.observe_spread(&early, slice, ms(0)).is_none());
        // a write every 5 s throughout is observed through; so is one every 10 s
        assert!(w
            .observe_spread(&every(5_000, 100_001), slice, ms(0))
            .is_some());
        assert!(w
            .observe_spread(&every(9_999, 100_001), slice, ms(0))
            .is_some());
        // a gap of more than a slice in the middle is not
        let gap: Vec<Millis> = every(1_000, 40_000)
            .into_iter()
            .chain((60_000..=100_000).step_by(1_000).map(ms))
            .collect();
        assert!(w.observe_spread(&gap, slice, ms(0)).is_none());
        // the last, shorter slice counts too: a 25 s window has three slices
        let short = Window::in_tests(0, 25_000);
        assert!(
            short
                .observe_spread(&[ms(1), ms(11_000)], slice, ms(0))
                .is_none(),
            "the last slice is empty"
        );
        assert!(short
            .observe_spread(&[ms(1), ms(11_000), ms(24_000)], slice, ms(0))
            .is_some());
        // an open window reaches to `now`
        let open = Window::opened(1, ms(0)).expect("opens");
        assert!(open.observe_spread(&[ms(1)], slice, ms(5_000)).is_some());
        assert!(open.observe_spread(&[ms(1)], slice, ms(15_000)).is_none());
    }

    /// A fault that is still held reaches to the end of the run; lifting it closes the window at the
    /// stamp, and what came after is outside it.
    #[test]
    fn a_window_stays_open_until_the_fault_is_lifted() {
        let open = Window::opened(2, ms(10)).expect("a reading above zero opens it");
        assert_eq!(open.from(), ms(10));
        assert!(open.observe(&[ms(1_000_000)]).is_some(), "still open");
        assert_eq!(open.length(ms(40)), ms(30));
        let closed = open.lift(ms(60));
        assert!(closed.observe(&[ms(60)]).is_some());
        assert!(closed.observe(&[ms(61)]).is_none(), "after the lift");
        assert_eq!(
            closed.length(ms(1_000)),
            ms(50),
            "a lifted window stopped growing"
        );
    }

    /// R12: a window is minted from what the system under test REPORTED. A counter at zero is a
    /// fault that has not acted: no window, so nothing that wants one can run.
    #[test]
    fn a_fault_that_never_acted_mints_no_window() {
        assert!(Window::opened(0, ms(5)).is_none());
        let a = Window::opened(1, ms(5)).expect("one I/O changed");
        let b = Window::opened(9, ms(6)).expect("nine I/Os changed");
        assert_ne!(a.id(), b.id(), "every window has an id of its own");
    }

    /// The verdict over nothing observed is NotRun, whatever the property says: neither Held nor
    /// Violated can be written without an `Observed`.
    #[test]
    fn a_verdict_over_nothing_is_not_run_and_the_other_two_carry_what_they_saw() {
        let w = Window::in_tests(0, 100);
        assert_eq!(
            w.judge(&[ms(500)], true, "no write in the window"),
            Verdict::NotRun("no write in the window"),
            "the property holds, but nothing was observed where it could fail"
        );
        assert_eq!(
            w.judge(&[ms(500)], false, "no write in the window"),
            Verdict::NotRun("no write in the window")
        );
        let held = w.judge(&[ms(1), ms(2)], true, "x");
        let violated = w.judge(&[ms(1), ms(2)], false, "x");
        assert!(matches!(held, Verdict::Held(o) if o.n() == 2));
        assert!(matches!(violated, Verdict::Violated(o) if o.n() == 2));
    }

    /// The counter a fault is proved by: a latency fault's SPIKES are not its base delay, which is
    /// every I/O of a slowed disk (REVIEW28 C4-2: "the fault changed I/Os" counted `hits`).
    #[test]
    fn a_spike_is_not_a_changed_io() {
        let st = DiskFaultState {
            hits: 48,
            spikes: 0,
            ..DiskFaultState::default()
        };
        assert_eq!(Acted::Io.read(&st), 48);
        assert_eq!(
            Acted::Spike.read(&st),
            0,
            "48 delayed I/Os, none drew a spike"
        );
        assert!(Window::opened(Acted::Spike.read(&st), ms(1)).is_none());
        assert!(Window::opened(Acted::Io.read(&st), ms(1)).is_some());
    }

    /// `of_reading` opens at the first reading above zero and never before; a count that stays zero
    /// and a read that keeps failing are both the fault that never fired.
    #[tokio::test]
    async fn of_reading_opens_at_the_first_reading_above_zero_and_gives_up_at_the_limit() {
        let every = Duration::from_millis(5);
        let calls = std::sync::atomic::AtomicU32::new(0);
        let w = Window::polled("x", Duration::from_secs(30), every, || async {
            let n = calls.fetch_add(1, Ordering::Relaxed);
            Ok(u64::from(n >= 2))
        })
        .await
        .expect("the third reading is above zero");
        assert_eq!(calls.load(Ordering::Relaxed), 3);
        assert!(
            w.observe(&[now()]).is_some(),
            "opened at the stamp of that reading"
        );

        let limit = Duration::from_millis(60);
        let never = Window::polled("y", limit, every, || async { Ok(0) }).await;
        assert!(never.unwrap_err().contains("never took effect"));
        let broken = Window::polled("z", limit, every, || async { Err("no answer".into()) }).await;
        let msg = broken.unwrap_err();
        assert!(
            msg.contains("no answer"),
            "the last failure is named: {msg}"
        );
    }
}
