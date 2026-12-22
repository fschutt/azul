//! Checks that s3d is alive, not just running. The hardware watchdog only proves that init runs,
//! and s3d can hang while its process is still there. The probe loop (`health.rs`) asks s3d's
//! admin port for `/health` over its TLS every few seconds and keeps what it saw; every
//! [`PROBE_EVERY_SECS`] this judge reads those observations ([`seen`]) and decides. Any HTTP
//! answer counts as alive, even a 503 "not ready".
//!
//! With no answer for [`HUNG_AFTER_SECS`], init kills s3d and the supervisor starts it again. The
//! kill is an automatic destructive reaction, so it has the two limits such a reaction has (RF30
//! 4d, REVIEW28 B7-2): a start that never answered gets a longer grace for the next ([`grace`]:
//! [`START_GRACE_SECS`] doubled for each start in a row that never answered, at most
//! [`MAX_GRACE_DOUBLINGS`] times), and the kills are capped ([`KILL_CAP`]: three in 15 minutes),
//! and after [`BLIND_AFTER_STARTS`] starts that never answered once init stops killing and says
//! `liveness-blind` ([`Verdict::Blind`]): a probe or a contract fault is more likely than three
//! hangs, and a kill that never ends is a restart loop with an alibi. The first answer ends the
//! spell. If the killed s3d is still there after [`KILL_GRACE_SECS`], it is stuck in the kernel.
//! Then init stops kicking the hardware watchdog, and the watchdog resets the machine.

use azlin_proto::retry::{Attempt, Cap, CapWindow};
use azlin_proto::units::{Millis, Secs};

use super::health::Observed;

/// How often this judge looks.
pub const PROBE_EVERY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30);
/// No answer this long: s3d is hung.
pub const HUNG_AFTER_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(90);
/// A fresh s3d gets this long to open its admin port; each start in a row that never answered
/// doubles it for the next one ([`grace`]).
pub const START_GRACE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(60);
/// A killed s3d still running after this long: the kernel is in trouble.
pub const KILL_GRACE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(120);
/// The start grace doubles at most this many times (60 s, 2 min, 4, 8, 16, 32 min).
pub const MAX_GRACE_DOUBLINGS: u32 = 5;
/// This many starts in a row that never answered: init stops killing (`liveness-blind`).
pub const BLIND_AFTER_STARTS: u32 = 3;
/// The cap on the liveness kill (a row of the reactions table, RF30 4d): three in 15 minutes.
pub const KILL_CAP: Cap = Cap {
    per: Secs::mins(15),
    max: 3,
};
/// An observation older than this says the probe loop itself is not running: nothing is known
/// about s3d (the probe takes up to 13 s and the loop waits 5 s between probes).
pub const OBSERVATION_FRESH_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30);

/// What one look means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// s3d answered, or it is still within its grace time.
    Fine,
    /// Kill s3d: the supervisor restarts it.
    Kill,
    /// Stop kicking the hardware watchdog: the machine resets.
    StopKicking,
    /// s3d is hung but init does not kill it any more: the kill is capped, or three starts in a
    /// row never answered. Said once per spell.
    Blind,
}

/// What the probe loop's observations say about s3d since the last look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// The port gave an HTTP answer since the last look.
    Answered,
    /// The probe loop looked and got no answer.
    Silent,
    /// The probe loop has not looked lately (a stuck or dead loop of init's own): this says
    /// nothing about s3d, and a kill never rests on it.
    Unknown,
}

/// What the observations `o` say at `now`. `floor` is the earliest moment an answer counts: the
/// previous look, or the start of the running s3d, whichever is later (an answer of the s3d
/// that was killed does not vouch for its successor).
pub fn seen(now: Secs, floor: Secs, o: &Observed) -> Seen {
    let fresh = o
        .latest
        .is_some_and(|l| now.saturating_sub(l.at) <= OBSERVATION_FRESH_SECS);
    if !fresh {
        return Seen::Unknown;
    }
    if o.last_answer.is_some_and(|a| a >= floor) {
        Seen::Answered
    } else {
        Seen::Silent
    }
}

/// The grace a start gets before it counts as hung: [`START_GRACE_SECS`] doubled for each of the
/// `missed` starts in a row that never answered (at most [`MAX_GRACE_DOUBLINGS`] times).
pub fn grace(missed: u32) -> Secs {
    START_GRACE_SECS.saturating_mul(1u64 << missed.min(MAX_GRACE_DOUBLINGS))
}

/// What the judge remembers between two looks.
#[derive(Debug, Default, Clone)]
pub struct Liveness {
    /// When s3d last answered, in [`mono`] seconds. None until it first answers. [`Liveness::step`]
    /// measures a hang from here.
    last_ok: Option<Secs>,
    /// When init asked for the kill. None when no kill is pending. While it is set,
    /// [`Liveness::step`] waits for the supervisor to replace s3d instead of killing again.
    killed: Option<Secs>,
    /// The start being judged (the supervisor's, in [`mono`] seconds).
    start: Option<Secs>,
    /// The start being judged answered once.
    start_answered: bool,
    /// Starts in a row that never answered, before the one being judged.
    missed: u32,
    /// The kills made, for [`KILL_CAP`].
    kills: CapWindow,
    /// `liveness-blind` was said in this spell.
    blind: bool,
}

impl Liveness {
    /// Judges one look. `now` and `started` are [`mono`] seconds. `started` is when the running
    /// s3d started, None when none runs. `seen` says what the probe loop saw.
    pub fn step(&mut self, now: Secs, started: Option<Secs>, seen: Seen) -> Verdict {
        let Some(started) = started else {
            self.last_ok = None;
            self.killed = None;
            self.start = None;
            return Verdict::Fine;
        };
        // another start than the one judged: a kill worked, or s3d crashed and came again. The
        // one before it counts as a start that never answered unless it did once.
        if self.start != Some(started) {
            if self.start.is_some() && !self.start_answered {
                self.missed = self.missed.saturating_add(1);
            }
            self.start = Some(started);
            self.start_answered = false;
            self.killed = None;
            self.last_ok = None;
        }
        match seen {
            // init's own probe has no news: never a reason to kill, or to stop kicking
            Seen::Unknown => return Verdict::Fine,
            Seen::Answered => {
                self.last_ok = Some(now);
                self.killed = None;
                self.start_answered = true;
                self.missed = 0;
                self.blind = false;
                return Verdict::Fine;
            }
            Seen::Silent => {}
        }
        if let Some(k) = self.killed {
            return if now.saturating_sub(k) >= KILL_GRACE_SECS {
                Verdict::StopKicking
            } else {
                Verdict::Fine
            };
        }
        let since = self.last_ok.map_or(started, |t| t.max(started));
        if now.saturating_sub(started) < grace(self.missed)
            || now.saturating_sub(since) < HUNG_AFTER_SECS
        {
            return Verdict::Fine;
        }
        if self.missed >= BLIND_AFTER_STARTS {
            return self.go_blind();
        }
        match self
            .kills
            .attempt(KILL_CAP, Millis::new(now.get().saturating_mul(1000)))
        {
            Attempt::Go => {
                self.killed = Some(now);
                self.blind = false;
                Verdict::Kill
            }
            Attempt::Capped { .. } => self.go_blind(),
        }
    }

    /// Hung, and not killed: [`Verdict::Blind`] the first time in a spell, quiet after.
    fn go_blind(&mut self) -> Verdict {
        if self.blind {
            Verdict::Fine
        } else {
            self.blind = true;
            Verdict::Blind
        }
    }

    /// The starts in a row that never answered, before the one being judged.
    pub fn missed_starts(&self) -> u32 {
        self.missed
    }
}

/// Seconds on a monotonic clock that starts at the first call. [`Liveness`] and the supervisor's
/// crash counter use it.
pub fn mono() -> u64 {
    mono_ms().whole_secs().get()
}

/// Milliseconds on the same clock.
pub fn mono_ms() -> Millis {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    Millis::from_duration(START.get_or_init(std::time::Instant::now).elapsed())
}

/// Starts the judge's thread. Every [`PROBE_EVERY_SECS`] it reads what the probe loop saw
/// ([`seen`]) and acts on the verdict. On [`Verdict::Kill`] it asks the main loop to kill s3d
/// ([`Request::KillHung`]). On [`Verdict::StopKicking`] it sets `hold`, which stops the watchdog
/// kicks, and it clears `hold` again once s3d answers. The supervisor writes `started`: the
/// running s3d's start in [`mono`] seconds plus 1, or 0 when none runs.
///
/// [`Request::KillHung`]: super::power::Request::KillHung
pub fn thread(
    started: std::sync::Arc<std::sync::atomic::AtomicU64>,
    tx: std::sync::mpsc::Sender<super::power::Request>,
    hold: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    use std::sync::atomic::Ordering;
    let spawned = std::thread::Builder::new()
        .name("liveness".into())
        .spawn(move || {
            let mut l = Liveness::default();
            let mut last_look = Secs::new(mono());
            loop {
                std::thread::sleep(PROBE_EVERY_SECS.to_duration());
                let now = Secs::new(mono());
                let s = started.load(Ordering::Relaxed);
                let running = (s > 0).then(|| Secs::new(s - 1));
                let floor = running.map_or(last_look, |r| last_look.max(r));
                last_look = now;
                let verdict = l.step(now, running, seen(now, floor, &super::health::observed()));
                match verdict {
                    Verdict::Fine => {
                        if hold.swap(false, Ordering::Relaxed) {
                            crate::initlog!("liveness: s3d answers again; kicking the watchdog");
                        }
                    }
                    Verdict::Kill => {
                        crate::initwarn!("liveness: s3d's admin port answered nothing for {HUNG_AFTER_SECS} s: killing it", HUNG_AFTER_SECS = HUNG_AFTER_SECS.get());
                        if tx.send(super::power::Request::KillHung).is_err() {
                            // The main loop is gone: init is shutting down.
                            return;
                        }
                    }
                    Verdict::StopKicking => {
                        if !hold.swap(true, Ordering::Relaxed) {
                            crate::initwarn!("liveness: the killed s3d is still there after {KILL_GRACE_SECS} s: no more watchdog kicks, the machine resets", KILL_GRACE_SECS = KILL_GRACE_SECS.get());
                        }
                    }
                    Verdict::Blind => {
                        let msg = blind_words(l.missed_starts());
                        crate::initwarn!("{msg}");
                        super::status::note_error(&msg);
                    }
                }
            }
        });
    if let Err(e) = spawned {
        crate::initwarn!("liveness: no thread: {e}");
    }
}

/// The line init says when it stops killing: `liveness-blind`, with the why.
pub fn blind_words(missed: u32) -> String {
    if missed >= BLIND_AFTER_STARTS {
        format!(
            "liveness-blind: s3d's admin port answered nothing in {missed} starts in a row; init \
             stops killing it (the probe or the contract is more likely at fault than {missed} hangs)"
        )
    } else {
        format!(
            "liveness-blind: s3d hangs again within {} s of {} kills; init does not kill it a \
             {}th time",
            KILL_CAP.per.get(),
            KILL_CAP.max,
            KILL_CAP.max + 1
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::init::health::Observation;

    fn step(l: &mut Liveness, now: u64, started: Option<u64>, seen: Seen) -> Verdict {
        l.step(Secs::new(now), started.map(Secs::new), seen)
    }
    const ANSWERED: Seen = Seen::Answered;
    const SILENT: Seen = Seen::Silent;

    #[test]
    fn an_s3d_that_answers_is_fine() {
        let mut l = Liveness::default();
        for t in (0..1000).step_by(30) {
            assert_eq!(step(&mut l, t, Some(0), ANSWERED), Verdict::Fine);
        }
    }

    #[test]
    fn an_s3d_that_stops_answering_is_killed_after_90_seconds() {
        let mut l = Liveness::default();
        assert_eq!(step(&mut l, 30, Some(0), ANSWERED), Verdict::Fine);
        assert_eq!(step(&mut l, 60, Some(0), SILENT), Verdict::Fine);
        assert_eq!(step(&mut l, 119, Some(0), SILENT), Verdict::Fine);
        assert_eq!(step(&mut l, 120, Some(0), SILENT), Verdict::Kill);
        // The kill worked: the supervisor started a new s3d at 125, and it gets its own grace.
        assert_eq!(step(&mut l, 150, Some(125), SILENT), Verdict::Fine);
        assert_eq!(step(&mut l, 214, Some(125), SILENT), Verdict::Fine);
        assert_eq!(step(&mut l, 215, Some(125), SILENT), Verdict::Kill);
    }

    #[test]
    fn a_fresh_s3d_gets_its_grace_before_it_counts_as_hung() {
        let mut l = Liveness::default();
        assert_eq!(step(&mut l, 30, Some(0), SILENT), Verdict::Fine);
        assert_eq!(step(&mut l, 60, Some(0), SILENT), Verdict::Fine);
        assert_eq!(step(&mut l, 90, Some(0), SILENT), Verdict::Kill);
    }

    #[test]
    fn a_killed_s3d_that_never_goes_stops_the_watchdog() {
        let mut l = Liveness::default();
        assert_eq!(step(&mut l, 90, Some(0), SILENT), Verdict::Kill);
        assert_eq!(
            step(&mut l, 120, Some(0), SILENT),
            Verdict::Fine,
            "waiting for the kill"
        );
        assert_eq!(step(&mut l, 209, Some(0), SILENT), Verdict::Fine);
        assert_eq!(step(&mut l, 210, Some(0), SILENT), Verdict::StopKicking);
        // The killed s3d went away after all and the new one answers: the kicks start again.
        assert_eq!(step(&mut l, 240, Some(230), ANSWERED), Verdict::Fine);
    }

    #[test]
    fn no_s3d_running_is_the_supervisor_s_business() {
        let mut l = Liveness::default();
        assert_eq!(step(&mut l, 500, None, SILENT), Verdict::Fine);
    }

    /// REVIEW28 B7-2 (graduated grace): a start that never answered gets twice the grace of the
    /// one before it, so a start-up that is merely slower than 60 s converges instead of being
    /// killed in a loop; the first answer takes the doubling away.
    #[test]
    fn b7_2_each_start_that_never_answered_gets_a_longer_grace() {
        assert_eq!(grace(0), Secs::new(60));
        assert_eq!(grace(1), Secs::new(120));
        assert_eq!(grace(2), Secs::new(240));
        assert_eq!(grace(MAX_GRACE_DOUBLINGS), Secs::new(60 * 32));
        assert_eq!(
            grace(50),
            Secs::new(60 * 32),
            "the doubling stops at its maximum"
        );
        let mut l = Liveness::default();
        // start 0 at t=0 never answers: killed at its 90th second (grace 60, hung 90)
        assert_eq!(step(&mut l, 90, Some(0), SILENT), Verdict::Kill);
        // start 1 at t=100: grace 120, so no kill at 100+119, the kill at 100+120
        assert_eq!(step(&mut l, 100, Some(100), SILENT), Verdict::Fine);
        assert_eq!(l.missed_starts(), 1);
        assert_eq!(step(&mut l, 219, Some(100), SILENT), Verdict::Fine);
        assert_eq!(step(&mut l, 220, Some(100), SILENT), Verdict::Kill);
        // start 2 at t=230: grace 240
        assert_eq!(step(&mut l, 230, Some(230), SILENT), Verdict::Fine);
        assert_eq!(l.missed_starts(), 2);
        assert_eq!(step(&mut l, 469, Some(230), SILENT), Verdict::Fine);
        // an answer takes the doubling away
        assert_eq!(step(&mut l, 300, Some(230), ANSWERED), Verdict::Fine);
        assert_eq!(l.missed_starts(), 0);
    }

    /// REVIEW28 B7-2 / RF30 4d (the cap on the kill): three starts in a row that never answered
    /// and init stops killing and says `liveness-blind`, once; an answer ends the spell. Before,
    /// a start that hung for ever was killed every 90 to 120 s for ever.
    #[test]
    fn b7_2_after_three_starts_that_never_answered_init_stops_killing_and_says_so() {
        let mut l = Liveness::default();
        assert_eq!(step(&mut l, 90, Some(0), SILENT), Verdict::Kill);
        assert_eq!(step(&mut l, 220, Some(100), SILENT), Verdict::Kill);
        assert_eq!(step(&mut l, 470, Some(230), SILENT), Verdict::Kill);
        // the fourth start, after three that never answered: never killed
        assert_eq!(step(&mut l, 480, Some(480), SILENT), Verdict::Fine);
        assert_eq!(l.missed_starts(), 3);
        let mut said = Vec::new();
        for t in (500..5000).step_by(30) {
            said.push(step(&mut l, t, Some(480), SILENT));
        }
        assert_eq!(
            said.iter().filter(|v| **v == Verdict::Blind).count(),
            1,
            "said once"
        );
        assert!(!said.contains(&Verdict::Kill) && !said.contains(&Verdict::StopKicking));
        assert!(blind_words(l.missed_starts()).starts_with("liveness-blind: "));
        // it answers at last: the spell is over, the next hang is judged as a first one
        assert_eq!(step(&mut l, 5100, Some(480), ANSWERED), Verdict::Fine);
        assert_eq!(l.missed_starts(), 0);
        assert_eq!(step(&mut l, 5189, Some(480), SILENT), Verdict::Fine);
        assert_eq!(step(&mut l, 5190, Some(480), SILENT), Verdict::Kill);
    }

    /// REVIEW28 B7-2 / RF30 4d: an s3d that answers and hangs again and again is killed at most
    /// three times in 15 minutes (`KILL_CAP`); the fourth hang is `Blind`, and the cap lets a
    /// kill through again when the oldest one left the window.
    #[test]
    fn rf30_the_kill_is_capped_at_three_in_fifteen_minutes() {
        let mut l = Liveness::default();
        let mut start = 0u64;
        let mut kills = Vec::new();
        for _ in 0..5 {
            // each start answers once, then hangs
            assert_eq!(
                step(&mut l, start + 10, Some(start), ANSWERED),
                Verdict::Fine
            );
            let mut t = start + 20;
            let verdict = loop {
                let v = step(&mut l, t, Some(start), SILENT);
                if v != Verdict::Fine || t > start + 3000 {
                    break v;
                }
                t += 10;
            };
            kills.push((t, verdict));
            // the supervisor restarts it a few seconds after a kill
            start = t + 5;
        }
        let verdicts: Vec<Verdict> = kills.iter().map(|k| k.1).collect();
        assert_eq!(
            &verdicts[..4],
            &[Verdict::Kill, Verdict::Kill, Verdict::Kill, Verdict::Blind],
            "{kills:?}"
        );
        let first_kill = kills[0].0;
        assert!(
            kills[3].0 < first_kill + KILL_CAP.per.get(),
            "the fourth hang came inside the window: {kills:?}"
        );
    }

    /// The probe loop's observations as the judge reads them: an answer since the floor is
    /// `Answered`; looks without one are `Silent`; no recent look is `Unknown`, which is never a
    /// reason to kill (REVIEW28 X-AR4-1: one owner of the answer).
    #[test]
    fn x_ar4_1_the_judge_reads_the_one_probe_loops_observations() {
        let obs = |status: Option<u16>, at: u64| Observation {
            status,
            at: Secs::new(at),
        };
        let mut o = Observed::default();
        // nothing observed yet: unknown, not silent
        assert_eq!(seen(Secs::new(100), Secs::new(70), &o), Seen::Unknown);
        o.take(obs(Some(503), 95));
        assert_eq!(
            seen(Secs::new(100), Secs::new(70), &o),
            Seen::Answered,
            "a 503 is alive"
        );
        // the answer was before this s3d started (the floor): it vouches for nobody
        assert_eq!(seen(Secs::new(100), Secs::new(96), &o), Seen::Silent);
        o.take(obs(None, 100));
        assert_eq!(seen(Secs::new(101), Secs::new(90), &o), Seen::Answered);
        assert_eq!(seen(Secs::new(101), Secs::new(97), &o), Seen::Silent);
        // the loop stopped looking: unknown, whatever it saw before
        assert_eq!(
            seen(
                Secs::new(100 + OBSERVATION_FRESH_SECS.get() + 1),
                Secs::new(97),
                &o
            ),
            Seen::Unknown
        );
        // and an unknown never kills or stops the kicks
        let mut l = Liveness::default();
        for t in (0..2000).step_by(30) {
            assert_eq!(step(&mut l, t, Some(0), Seen::Unknown), Verdict::Fine);
        }
    }
}
