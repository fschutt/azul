//! Reconcilers: the steps of the boot that must not be single attempts (REVIEW28 B7-5, B7-6, B7-14;
//! ARCH28 RF33 stage 4). The boot was a straight line - node.toml looked for once, the metadata SSD
//! mounted once, the log ring attached once - and an attempt that failed, or came too early (a USB
//! medium that enumerates after init started, an SSD that is slow to answer), was final for the boot.
//!
//! A reconciler compares what it keeps with what it should be and takes ONE bounded step toward it
//! at every [`Reconcile::tick`]; it says how far it got ([`Progress`]) and is ticked again at the
//! [`Pace`]: quickly while the boot window is open and it has not settled, steadily afterwards. The
//! boot is the first run of the ticks, the old order of the straight line is the order they are given
//! in, and the same ticks go on for as long as the node runs - a step of the boot and its retry are
//! one code path (rule 20).
//!
//! Two ways to drive them:
//!
//! - [`until_settled`] for the one reconciler the rest of the boot waits for (`ConfigSource`: nothing
//!   else can start without node.toml). The caller says how time passes between ticks, so init
//!   answers the power button and reaps orphans meanwhile.
//! - [`Runner`] for the ones that go on beside the main loop (the disks': they run as a job of the
//!   disk worker, which is where their disk work belongs).
//!
//! Progress is said when it CHANGES ([`Tracker`]), never at every tick, and reminded of at long
//! intervals: a retry every few seconds must not fill the ring.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::{initlog, initwarn};

/// What one tick of a reconciler came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// What the reconciler keeps is as it should be. It is looked at again at the steady pace.
    Settled,
    /// What it needs is not there yet (a device, a file, a medium): the thing waited for. Not a
    /// failure; the next tick looks again.
    Waiting(&'static str),
    /// A step it took failed (said once); the next tick takes it again.
    Failed(String),
}

impl Progress {
    /// Whether the reconciler is settled.
    pub fn is_settled(&self) -> bool {
        matches!(self, Progress::Settled)
    }
}

/// A step of the boot that is tried until it is as it should be, and kept so. `C` is what a tick
/// needs of the world beyond itself (the disk reconcilers' census); `()` when the reconciler owns
/// its sources.
pub trait Reconcile<C> {
    /// The name the log gives the reconciler.
    fn name(&self) -> &'static str;
    /// One bounded step. It never blocks past a limit of its own (a hung disk is the disk worker's
    /// and the bounded calls' business) and never panics.
    fn tick(&mut self, cx: &mut C) -> Progress;
}

/// How often reconcilers are ticked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pace {
    /// The boot window: until it has passed, a reconciler that is not settled is ticked at `quick`.
    pub window: Duration,
    /// The tick interval while the window is open and the reconciler is not settled.
    pub quick: Duration,
    /// The tick interval of a settled reconciler, and of every one after the window.
    pub steady: Duration,
}

/// The pace of the boot: ticks every second for 120 s until a reconciler settles, then every 5 s
/// (ARCH28 RF33, decision Q26).
pub const PACE: Pace = Pace {
    window: Duration::from_secs(120),
    quick: Duration::from_secs(1),
    steady: Duration::from_secs(5),
};

impl Pace {
    /// How long after a tick that came to `progress` the next one is due; `since` is the time since
    /// the reconcilers began.
    pub fn delay(&self, since: Duration, progress: &Progress) -> Duration {
        match progress {
            Progress::Settled => self.steady,
            Progress::Waiting(_) | Progress::Failed(_) if since < self.window => self.quick,
            Progress::Waiting(_) | Progress::Failed(_) => self.steady,
        }
    }
}

/// What the log says of a change of progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    Info(String),
    Warn(String),
}

/// How long a reconciler that stays unsettled is quiet before it says so again.
const REMINDER: Duration = Duration::from_secs(600);

/// Follows one reconciler's progress for the log: what changed is said once, and a state that stays
/// is reminded of every [`REMINDER`].
#[derive(Debug, Default)]
pub struct Tracker {
    last: Option<Progress>,
    /// When the last line about an unsettled state was said.
    said_at: Option<Instant>,
}

impl Tracker {
    /// Takes the progress of a tick of `name` at `at`; what the log should say of it, if anything.
    /// A first tick that is settled says nothing (there was nothing to wait for).
    pub fn observe(&mut self, name: &str, now: &Progress, at: Instant) -> Option<Said> {
        let changed = self.last.as_ref() != Some(now);
        let reminder_due = !now.is_settled()
            && self
                .said_at
                .is_some_and(|t| at.saturating_duration_since(t) >= REMINDER);
        if !changed && !reminder_due {
            return None;
        }
        let was_unsettled = self.last.as_ref().is_some_and(|p| !p.is_settled());
        self.last = Some(now.clone());
        let said = match now {
            Progress::Settled if was_unsettled => Said::Info(format!("{name}: settled")),
            Progress::Settled => return None,
            Progress::Waiting(what) if changed => Said::Info(format!("{name}: waiting for {what}")),
            Progress::Waiting(what) => Said::Info(format!("{name}: still waiting for {what}")),
            Progress::Failed(why) if changed => Said::Warn(format!("{name}: {why}")),
            Progress::Failed(why) => Said::Warn(format!("{name}: still failing: {why}")),
        };
        self.said_at = Some(at);
        Some(said)
    }

    /// The progress of the last tick.
    pub fn last(&self) -> Option<&Progress> {
        self.last.as_ref()
    }
}

fn say(said: Option<Said>) {
    match said {
        Some(Said::Info(m)) => initlog!("{m}"),
        Some(Said::Warn(m)) => initwarn!("{m}"),
        None => {}
    }
}

/// How many distinct texts [`Once`] remembers; the oldest goes when it is full.
const ONCE_CAP: usize = 64;

/// The things a retry sees again and again (a volume that does not mount, a worker that is busy),
/// said once: a text is fresh the first time it is offered and again after [`REMINDER`].
#[derive(Debug, Default)]
pub struct Once {
    said: BTreeMap<String, Instant>,
}

impl Once {
    /// An empty memory.
    pub const fn new() -> Once {
        Once {
            said: BTreeMap::new(),
        }
    }

    /// Whether `text` is to be said now (`at`).
    pub fn fresh(&mut self, text: &str, at: Instant) -> bool {
        if let Some(t) = self.said.get(text) {
            if at.saturating_duration_since(*t) < REMINDER {
                return false;
            }
        }
        if self.said.len() >= ONCE_CAP && !self.said.contains_key(text) {
            let oldest = self
                .said
                .iter()
                .min_by_key(|(_, t)| **t)
                .map(|(k, _)| k.clone());
            if let Some(oldest) = oldest {
                self.said.remove(&oldest);
            }
        }
        self.said.insert(text.to_string(), at);
        true
    }
}

/// Ticks `r` until it settles, at `pace`. `wait(delay)` lets the time between two ticks pass; it
/// answers whatever else the caller has to answer meanwhile (the power button, orphans to reap), and
/// its `Err` ends the wait and the run.
pub fn until_settled<C, R: Reconcile<C>, E>(
    r: &mut R,
    cx: &mut C,
    pace: Pace,
    mut wait: impl FnMut(Duration) -> Result<(), E>,
) -> Result<(), E> {
    let began = Instant::now();
    let mut track = Tracker::default();
    loop {
        let progress = r.tick(cx);
        say(track.observe(r.name(), &progress, Instant::now()));
        if progress.is_settled() {
            return Ok(());
        }
        wait(pace.delay(began.elapsed(), &progress))?;
    }
}

/// Reconcilers that go on beside the main loop, each ticked when it is due, in the order they were
/// given (the order of the boot's straight line).
pub struct Runner<C> {
    began: Instant,
    pace: Pace,
    items: Vec<Item<C>>,
}

struct Item<C> {
    r: Box<dyn Reconcile<C> + Send>,
    track: Tracker,
    due: Instant,
}

impl<C> Runner<C> {
    /// A runner whose boot window began at `began`.
    pub fn new(pace: Pace, began: Instant) -> Runner<C> {
        Runner {
            began,
            pace,
            items: Vec::new(),
        }
    }

    /// Adds `r` after the ones already there; it is due at once.
    #[must_use]
    pub fn with(mut self, r: impl Reconcile<C> + Send + 'static) -> Runner<C> {
        self.items.push(Item {
            r: Box::new(r),
            track: Tracker::default(),
            due: self.began,
        });
        self
    }

    /// Whether any reconciler is due at `now`.
    pub fn due(&self, now: Instant) -> bool {
        self.items.iter().any(|i| i.due <= now)
    }

    /// When the next reconciler is due.
    pub fn next_due(&self) -> Option<Instant> {
        self.items.iter().map(|i| i.due).min()
    }

    /// Ticks every reconciler that is due at `now`, in order; what each came to.
    pub fn tick(&mut self, cx: &mut C, now: Instant) -> Vec<(&'static str, Progress)> {
        let (began, pace) = (self.began, self.pace);
        let mut out = Vec::new();
        for item in self.items.iter_mut().filter(|i| i.due <= now) {
            // before the tick: one that panics (the caller's guard catches it) is asked again at
            // the steady pace, not at the next pass
            item.due = now + pace.steady;
            let progress = item.r.tick(cx);
            say(item.track.observe(item.r.name(), &progress, now));
            item.due = now + pace.delay(now.saturating_duration_since(began), &progress);
            out.push((item.r.name(), progress));
        }
        out
    }

    /// Whether every reconciler has ticked and its last tick settled.
    pub fn settled(&self) -> bool {
        self.items
            .iter()
            .all(|i| i.track.last().is_some_and(Progress::is_settled))
    }

    /// The last progress of the reconciler `name`; none before its first tick.
    pub fn progress(&self, name: &str) -> Option<&Progress> {
        self.items
            .iter()
            .find(|i| i.r.name() == name)
            .and_then(|i| i.track.last())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reconciler that follows a script, one step per tick, and settles for good at its end.
    struct Script {
        name: &'static str,
        steps: Vec<Progress>,
        ticks: usize,
    }

    fn script(name: &'static str, steps: Vec<Progress>) -> Script {
        Script {
            name,
            steps,
            ticks: 0,
        }
    }

    impl Reconcile<Vec<&'static str>> for Script {
        fn name(&self) -> &'static str {
            self.name
        }
        fn tick(&mut self, cx: &mut Vec<&'static str>) -> Progress {
            cx.push(self.name);
            let step = self.steps.get(self.ticks).cloned();
            self.ticks += 1;
            step.unwrap_or(Progress::Settled)
        }
    }

    impl Reconcile<()> for Script {
        fn name(&self) -> &'static str {
            self.name
        }
        fn tick(&mut self, _: &mut ()) -> Progress {
            let step = self.steps.get(self.ticks).cloned();
            self.ticks += 1;
            step.unwrap_or(Progress::Settled)
        }
    }

    const FAST: Pace = Pace {
        window: Duration::from_secs(120),
        quick: Duration::from_secs(1),
        steady: Duration::from_secs(5),
    };

    /// The boot pace of RF33: one tick a second while the window is open and the reconciler is not
    /// settled, a tick every 5 s once it is settled or the window has passed.
    #[test]
    fn the_pace_is_quick_in_the_boot_window_until_settled_and_steady_after() {
        let waiting = Progress::Waiting("a medium");
        let failed = Progress::Failed("EIO".into());
        let at = |s| Duration::from_secs(s);
        assert_eq!(FAST.delay(at(0), &waiting), at(1));
        assert_eq!(FAST.delay(at(119), &failed), at(1));
        assert_eq!(FAST.delay(at(120), &waiting), at(5), "the window is over");
        assert_eq!(FAST.delay(at(3), &Progress::Settled), at(5), "settled");
        assert_eq!(PACE.window, at(120));
        assert_eq!(PACE.steady, at(5));
    }

    /// A change of progress is said once, a state that stays is quiet until the reminder, a state
    /// that comes back is said again, and a first tick that is settled says nothing.
    #[test]
    fn a_change_of_progress_is_said_once_and_a_state_that_stays_is_reminded_late() {
        let t0 = Instant::now();
        let mut track = Tracker::default();
        let waiting = Progress::Waiting("node.toml");
        let say = |track: &mut Tracker, p: &Progress, s: u64| {
            track.observe("node.toml", p, t0 + Duration::from_secs(s))
        };
        assert_eq!(
            say(&mut track, &waiting, 0),
            Some(Said::Info("node.toml: waiting for node.toml".into()))
        );
        for s in 1..100 {
            assert_eq!(say(&mut track, &waiting, s), None, "quiet at {s} s");
        }
        assert_eq!(
            say(&mut track, &waiting, 600),
            Some(Said::Info("node.toml: still waiting for node.toml".into())),
            "reminded after ten minutes"
        );
        assert_eq!(say(&mut track, &waiting, 601), None);
        let failed = Progress::Failed("mount: EIO".into());
        assert_eq!(
            say(&mut track, &failed, 602),
            Some(Said::Warn("node.toml: mount: EIO".into()))
        );
        assert_eq!(say(&mut track, &failed, 603), None, "the same failure");
        assert_eq!(
            say(&mut track, &Progress::Failed("mount: EBUSY".into()), 604),
            Some(Said::Warn("node.toml: mount: EBUSY".into())),
            "another failure is another line"
        );
        assert_eq!(
            say(&mut track, &Progress::Settled, 605),
            Some(Said::Info("node.toml: settled".into()))
        );
        assert_eq!(say(&mut track, &Progress::Settled, 606), None);
        // a reconciler that was settled at its first tick had nothing to wait for
        let mut first = Tracker::default();
        assert_eq!(first.observe("x", &Progress::Settled, t0), None);
        assert_eq!(first.last(), Some(&Progress::Settled));
    }

    /// What a retry sees again and again is said once, again after the reminder, and the memory of
    /// it is bounded.
    #[test]
    fn a_text_is_said_once_again_after_the_reminder_and_the_memory_is_bounded() {
        let t0 = Instant::now();
        let mut once = Once::default();
        assert!(once.fresh("mount /dev/sdb1: EIO", t0));
        assert!(!once.fresh("mount /dev/sdb1: EIO", t0 + Duration::from_secs(599)));
        assert!(once.fresh("mount /dev/sdb1: EIO", t0 + Duration::from_secs(600)));
        for i in 0..(ONCE_CAP * 3) {
            assert!(once.fresh(
                &format!("note {i}"),
                t0 + Duration::from_secs(700 + i as u64)
            ));
        }
        assert!(once.said.len() <= ONCE_CAP, "{} texts", once.said.len());
    }

    /// RF33 stage 4: the one reconciler the boot waits for is ticked until it settles, at the pace,
    /// and the caller's wait is how the time passes (it can end the run).
    #[test]
    fn until_settled_ticks_until_the_reconciler_settles_and_waits_between() {
        let mut r = script(
            "node.toml",
            vec![
                Progress::Waiting("a medium"),
                Progress::Waiting("a medium"),
                Progress::Failed("EIO".into()),
            ],
        );
        let mut waits = Vec::new();
        let done: Result<(), ()> = until_settled(&mut r, &mut (), FAST, |d| {
            waits.push(d);
            Ok(())
        });
        assert_eq!(done, Ok(()));
        assert_eq!(
            r.ticks, 4,
            "three steps that were not settled, then the settled one"
        );
        assert_eq!(
            waits,
            vec![Duration::from_secs(1); 3],
            "quick inside the window"
        );
        // the wait's Err ends the run before the reconciler settles
        let mut r = script("node.toml", vec![Progress::Waiting("a medium"); 10]);
        let mut left = 2;
        let stopped = until_settled(&mut r, &mut (), FAST, |_| {
            left -= 1;
            if left == 0 {
                Err("power")
            } else {
                Ok(())
            }
        });
        assert_eq!(stopped, Err("power"));
        assert_eq!(r.ticks, 2);
    }

    /// A reconciler that panics - the caller's guard catches it - is asked again at the steady
    /// pace, not at the next pass: a bug in one tick is not a loop of panics.
    #[test]
    fn a_reconciler_that_panics_is_asked_again_at_the_steady_pace() {
        struct Boom;
        impl Reconcile<()> for Boom {
            fn name(&self) -> &'static str {
                "boom"
            }
            fn tick(&mut self, _: &mut ()) -> Progress {
                panic!("a bug in a tick")
            }
        }
        let t0 = Instant::now();
        let mut run: Runner<()> = Runner::new(FAST, t0).with(Boom);
        let caught =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run.tick(&mut (), t0)));
        assert!(caught.is_err());
        assert!(
            !run.due(t0 + Duration::from_secs(1)),
            "not at the next pass"
        );
        assert!(run.due(t0 + Duration::from_secs(5)));
    }

    /// The runner ticks what is due, in the order the reconcilers were given, and each one's next
    /// tick is due by its own progress: the settled one at the steady pace, the others quickly.
    #[test]
    fn the_runner_ticks_what_is_due_in_order_and_each_by_its_own_progress() {
        let t0 = Instant::now();
        let mut run: Runner<Vec<&'static str>> = Runner::new(FAST, t0)
            .with(script("data", vec![Progress::Settled]))
            .with(script("meta", vec![Progress::Waiting("the SSD"); 2]))
            .with(script("ring", vec![Progress::Settled]));
        let mut seen = Vec::new();
        assert!(run.due(t0));
        let first = run.tick(&mut seen, t0);
        assert_eq!(seen, ["data", "meta", "ring"], "the order of the boot");
        assert_eq!(first.len(), 3);
        assert!(!run.settled(), "meta waits");
        assert_eq!(run.progress("meta"), Some(&Progress::Waiting("the SSD")));
        assert!(!run.due(t0 + Duration::from_millis(500)));
        // a second later only meta is due
        seen.clear();
        assert!(run.due(t0 + Duration::from_secs(1)));
        run.tick(&mut seen, t0 + Duration::from_secs(1));
        assert_eq!(seen, ["meta"]);
        // and the third time it settles; the others come back at the steady pace
        seen.clear();
        run.tick(&mut seen, t0 + Duration::from_secs(2));
        assert_eq!(seen, ["meta"]);
        assert!(run.settled());
        // the settled ones are due again 5 s after their tick, meta 5 s after its own
        seen.clear();
        run.tick(&mut seen, t0 + Duration::from_secs(5));
        assert_eq!(seen, ["data", "ring"], "the steady pace");
        seen.clear();
        run.tick(&mut seen, t0 + Duration::from_secs(7));
        assert_eq!(seen, ["meta"]);
    }
}
