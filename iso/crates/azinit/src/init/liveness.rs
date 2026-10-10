//! Is s3d alive (AZINITREVIEW gap 9)? The watchdog thread only shows that init runs; a hung s3d
//! (alive, but its admin port answers nothing) served nothing and nobody noticed. Every
//! [`PROBE_EVERY_SECS`] init asks s3d's admin port for `/health`: any HTTP answer is alive (503
//! "not ready" included). No answer for [`HUNG_AFTER_SECS`]: s3d is killed, the supervisor starts
//! it again. A killed s3d that is still there after [`KILL_GRACE_SECS`] (stuck in the kernel): the
//! hardware watchdog is no longer kicked and resets the machine.

/// How often the admin port is asked.
pub const PROBE_EVERY_SECS: u64 = 30;
/// No answer this long: s3d is hung.
pub const HUNG_AFTER_SECS: u64 = 90;
/// A fresh s3d gets this long to open its admin port.
pub const START_GRACE_SECS: u64 = 60;
/// A killed s3d still running after this long: the kernel is in trouble.
pub const KILL_GRACE_SECS: u64 = 120;

/// What one probe means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Fine,
    /// Kill s3d: the supervisor restarts it.
    Kill,
    /// Stop kicking the hardware watchdog: the machine resets.
    StopKicking,
}

/// The probe's memory: when s3d last answered, when init killed it.
#[derive(Debug, Default, Clone)]
pub struct Liveness {
    last_ok: Option<u64>,
    killed_at: Option<u64>,
}

impl Liveness {
    /// One probe at `now` (monotonic seconds): `started` when the running s3d started (none: no
    /// s3d), `answered` whether its admin port answered HTTP.
    pub fn step(&mut self, now: u64, started: Option<u64>, answered: bool) -> Verdict {
        let Some(started) = started else {
            self.last_ok = None;
            self.killed_at = None;
            return Verdict::Fine;
        };
        // a new s3d since the kill: the kill took, start counting afresh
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
            return if now.saturating_sub(k) >= KILL_GRACE_SECS {
                Verdict::StopKicking
            } else {
                Verdict::Fine
            };
        }
        let since = self.last_ok.map_or(started, |t| t.max(started));
        if now.saturating_sub(started) >= START_GRACE_SECS
            && now.saturating_sub(since) >= HUNG_AFTER_SECS
        {
            self.killed_at = Some(now);
            return Verdict::Kill;
        }
        Verdict::Fine
    }
}

/// Seconds since init started (monotonic), the clock of [`Liveness`] and the crash window.
pub fn mono() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs()
}

/// The probe thread: every [`PROBE_EVERY_SECS`] asks s3d's admin port; on [`Verdict::Kill`] tells
/// the main loop ([`Request::KillHung`]), on [`Verdict::StopKicking`] holds the watchdog (`hold`),
/// and lets go again once s3d answers. `started`: [`mono`] + 1 of the running s3d's start, 0 for
/// none (the supervisor keeps it).
///
/// [`Request::KillHung`]: super::power::Request::KillHung
pub fn thread(
    admin_port: u16,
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
                std::thread::sleep(std::time::Duration::from_secs(PROBE_EVERY_SECS));
                let s = started.load(Ordering::Relaxed);
                let running = (s > 0).then(|| s - 1);
                let answered = super::upgrade::http_status(admin_port).is_some();
                match l.step(mono(), running, answered) {
                    Verdict::Fine => {
                        if hold.swap(false, Ordering::Relaxed) {
                            crate::initlog!("liveness: s3d answers again; kicking the watchdog");
                        }
                    }
                    Verdict::Kill => {
                        crate::initwarn!("liveness: s3d's admin port answered nothing for {HUNG_AFTER_SECS} s: killing it");
                        if tx.send(super::power::Request::KillHung).is_err() {
                            // the main loop is gone: init is shutting down
                            return;
                        }
                    }
                    Verdict::StopKicking => {
                        if !hold.swap(true, Ordering::Relaxed) {
                            crate::initwarn!("liveness: the killed s3d is still there after {KILL_GRACE_SECS} s: no more watchdog kicks, the machine resets");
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
            assert_eq!(l.step(t, Some(0), true), Verdict::Fine);
        }
    }

    #[test]
    fn an_s3d_that_stops_answering_is_killed_after_90_seconds() {
        let mut l = Liveness::default();
        assert_eq!(l.step(30, Some(0), true), Verdict::Fine);
        assert_eq!(l.step(60, Some(0), false), Verdict::Fine);
        assert_eq!(l.step(119, Some(0), false), Verdict::Fine);
        assert_eq!(l.step(120, Some(0), false), Verdict::Kill);
        // the kill takes: the supervisor started a new one at 125, which gets its grace
        assert_eq!(l.step(150, Some(125), false), Verdict::Fine);
        assert_eq!(l.step(214, Some(125), false), Verdict::Fine);
        assert_eq!(l.step(215, Some(125), false), Verdict::Kill);
    }

    #[test]
    fn a_fresh_s3d_gets_its_grace_before_it_counts_as_hung() {
        let mut l = Liveness::default();
        assert_eq!(l.step(30, Some(0), false), Verdict::Fine);
        assert_eq!(l.step(60, Some(0), false), Verdict::Fine);
        assert_eq!(l.step(90, Some(0), false), Verdict::Kill);
    }

    #[test]
    fn a_killed_s3d_that_never_goes_stops_the_watchdog() {
        let mut l = Liveness::default();
        assert_eq!(l.step(90, Some(0), false), Verdict::Kill);
        assert_eq!(
            l.step(120, Some(0), false),
            Verdict::Fine,
            "waiting for the kill"
        );
        assert_eq!(l.step(209, Some(0), false), Verdict::Fine);
        assert_eq!(l.step(210, Some(0), false), Verdict::StopKicking);
        // it went after all and the next one answers: the watchdog is kicked again
        assert_eq!(l.step(240, Some(230), true), Verdict::Fine);
    }

    #[test]
    fn no_s3d_running_is_the_supervisor_s_business() {
        let mut l = Liveness::default();
        assert_eq!(l.step(500, None, false), Verdict::Fine);
    }
}
