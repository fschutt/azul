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
        let _ = (now, started, answered);
        Verdict::Fine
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
