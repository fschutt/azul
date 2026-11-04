//! Checks that s3d is alive, not just running. The hardware watchdog only proves that init runs,
//! and s3d can hang while its process is still there. Every [`PROBE_EVERY_SECS`] init asks s3d's
//! admin port for `/health` over its TLS ([`super::health::http_status`]). Any HTTP answer counts
//! as alive, even a 503 "not ready".
//!
//! With no answer for [`HUNG_AFTER_SECS`], init kills s3d and the supervisor starts it again. If
//! the killed s3d is still there after [`KILL_GRACE_SECS`], it is stuck in the kernel. Then init
//! stops kicking the hardware watchdog, and the watchdog resets the machine.

use azlin_proto::units::Secs;

/// How often the admin port is asked.
pub const PROBE_EVERY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30);
/// No answer this long: s3d is hung.
pub const HUNG_AFTER_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(90);
/// A fresh s3d gets this long to open its admin port.
pub const START_GRACE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(60);
/// A killed s3d still running after this long: the kernel is in trouble.
pub const KILL_GRACE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(120);

/// What one probe means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// s3d answered, or it is still within its grace time.
    Fine,
    /// Kill s3d: the supervisor restarts it.
    Kill,
    /// Stop kicking the hardware watchdog: the machine resets.
    StopKicking,
}

/// What the probe remembers between two probes.
#[derive(Debug, Default, Clone)]
pub struct Liveness {
    /// When s3d last answered, in [`mono`] seconds. None until it first answers. [`Liveness::step`]
    /// measures a hang from here.
    last_ok: Option<u64>,
    /// When init asked for the kill, in [`mono`] seconds. None when no kill is pending. While it is
    /// set, [`Liveness::step`] waits for the supervisor to replace s3d instead of killing again.
    killed_at: Option<u64>,
}

impl Liveness {
    /// Judges one probe. `now` and `started` are [`mono`] seconds. `started` is when the running
    /// s3d started, None when none runs. `answered` says whether its admin port gave any HTTP
    /// answer.
    pub fn step(&mut self, now: Secs, started: Option<Secs>, answered: bool) -> Verdict {
        let now = now.get();
        let Some(started) = started.map(Secs::get) else {
            self.last_ok = None;
            self.killed_at = None;
            return Verdict::Fine;
        };
        // s3d started after the kill, so the kill worked. Start counting again for the new one.
        if self.killed_at.is_some_and(|k| started > k) {
            self.killed_at = None;
            self.last_ok = None;
        }
        if answered {
            self.last_ok = Some(now);
            self.killed_at = None;
            return Verdict::Fine;
        }
        if let Some(k) = self.killed_at {
            return if now.saturating_sub(k) >= KILL_GRACE_SECS.get() {
                Verdict::StopKicking
            } else {
                Verdict::Fine
            };
        }
        let since = self.last_ok.map_or(started, |t| t.max(started));
        if now.saturating_sub(started) >= START_GRACE_SECS.get()
            && now.saturating_sub(since) >= HUNG_AFTER_SECS.get()
        {
            self.killed_at = Some(now);
            return Verdict::Kill;
        }
        Verdict::Fine
    }
}

/// Seconds on a monotonic clock that starts at the first call. [`Liveness`] and the supervisor's
/// crash counter use it.
pub fn mono() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs()
}

/// Starts the probe thread. Every [`PROBE_EVERY_SECS`] it asks s3d's admin port and acts on the
/// verdict. On [`Verdict::Kill`] it asks the main loop to kill s3d ([`Request::KillHung`]). On
/// [`Verdict::StopKicking`] it sets `hold`, which stops the watchdog kicks, and it clears `hold`
/// again once s3d answers. The supervisor writes `started`: the running s3d's start in [`mono`]
/// seconds plus 1, or 0 when none runs.
///
/// [`Request::KillHung`]: super::power::Request::KillHung
pub fn thread(
    probe: super::health::Probe,
    started: std::sync::Arc<std::sync::atomic::AtomicU64>,
    tx: std::sync::mpsc::Sender<super::power::Request>,
    hold: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    use std::sync::atomic::Ordering;
    let spawned = std::thread::Builder::new()
        .name("liveness".into())
        .spawn(move || {
            let mut l = Liveness::default();
            loop {
                std::thread::sleep(PROBE_EVERY_SECS.to_duration());
                let s = started.load(Ordering::Relaxed);
                let running = (s > 0).then(|| s - 1);
                let answered = super::health::http_status(probe).is_some();
                match l.step(Secs::new(mono()), running.map(Secs::new), answered) {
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
                }
            }
        });
    if let Err(e) = spawned {
        crate::initwarn!("liveness: no thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_s3d_that_answers_is_fine() {
        let mut l = Liveness::default();
        for t in (0..1000).step_by(30) {
            assert_eq!(
                l.step(Secs::new(t), Some(Secs::new(0)), true),
                Verdict::Fine
            );
        }
    }

    #[test]
    fn an_s3d_that_stops_answering_is_killed_after_90_seconds() {
        let mut l = Liveness::default();
        assert_eq!(
            l.step(Secs::new(30), Some(Secs::new(0)), true),
            Verdict::Fine
        );
        assert_eq!(
            l.step(Secs::new(60), Some(Secs::new(0)), false),
            Verdict::Fine
        );
        assert_eq!(
            l.step(Secs::new(119), Some(Secs::new(0)), false),
            Verdict::Fine
        );
        assert_eq!(
            l.step(Secs::new(120), Some(Secs::new(0)), false),
            Verdict::Kill
        );
        // The kill worked: the supervisor started a new s3d at 125, and it gets its own grace.
        assert_eq!(
            l.step(Secs::new(150), Some(Secs::new(125)), false),
            Verdict::Fine
        );
        assert_eq!(
            l.step(Secs::new(214), Some(Secs::new(125)), false),
            Verdict::Fine
        );
        assert_eq!(
            l.step(Secs::new(215), Some(Secs::new(125)), false),
            Verdict::Kill
        );
    }

    #[test]
    fn a_fresh_s3d_gets_its_grace_before_it_counts_as_hung() {
        let mut l = Liveness::default();
        assert_eq!(
            l.step(Secs::new(30), Some(Secs::new(0)), false),
            Verdict::Fine
        );
        assert_eq!(
            l.step(Secs::new(60), Some(Secs::new(0)), false),
            Verdict::Fine
        );
        assert_eq!(
            l.step(Secs::new(90), Some(Secs::new(0)), false),
            Verdict::Kill
        );
    }

    #[test]
    fn a_killed_s3d_that_never_goes_stops_the_watchdog() {
        let mut l = Liveness::default();
        assert_eq!(
            l.step(Secs::new(90), Some(Secs::new(0)), false),
            Verdict::Kill
        );
        assert_eq!(
            l.step(Secs::new(120), Some(Secs::new(0)), false),
            Verdict::Fine,
            "waiting for the kill"
        );
        assert_eq!(
            l.step(Secs::new(209), Some(Secs::new(0)), false),
            Verdict::Fine
        );
        assert_eq!(
            l.step(Secs::new(210), Some(Secs::new(0)), false),
            Verdict::StopKicking
        );
        // The killed s3d went away after all and the new one answers: the kicks start again.
        assert_eq!(
            l.step(Secs::new(240), Some(Secs::new(230)), true),
            Verdict::Fine
        );
    }

    #[test]
    fn no_s3d_running_is_the_supervisor_s_business() {
        let mut l = Liveness::default();
        assert_eq!(l.step(Secs::new(500), None, false), Verdict::Fine);
    }
}
