//! When s3d may start (REVIEW28 B7-8, X-AR4-30; ARCH28 RF33 stage 6). The boot started s3d at the end
//! of a straight line that WAITED: for the clock, up to 90 s, with the main loop not yet running, so
//! nothing was reaped, restarted or retried meanwhile - and not for the firewall, so a kernel that
//! refused the ruleset left a node serving its ports to anyone.
//!
//! Now the main loop asks [`may_start_s3d`] at every pass until s3d runs, and goes on with
//! everything else between the asks:
//!
//! - the disks: the boot's first look at them, a job of the disk worker (it gives up after 600 s,
//!   see `mod.rs`), so s3d starts with the data disks that are mounted;
//! - the clock: SNTP sets it on a thread of its own ([`super::sntp`]); s3d starts when it is set, or
//!   when the first sync's window is over (then with the hardware clock, said, and SNTP goes on):
//!   TLS to Turso and to the other nodes needs a right clock, and a start without one only ends in an
//!   exit of the environment that is tried again;
//! - the firewall (a release build): s3d starts when the ruleset is in the kernel, or behind the
//!   minimal table when it was refused five times, or - the minimal table refused too - without a
//!   filter, and the `firewall` alert pages ([`super::firewall::Firewall::start_verdict`]).

use std::time::Duration;

use super::firewall::Start;

/// What the start of s3d does now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    /// Start s3d. `notes` say what it starts without or behind (said once).
    Go { notes: Vec<String> },
    /// Not yet: what is waited for.
    Wait(String),
}

/// Whether s3d may start. `firewall` is what the firewall says, `disks_ready` whether the boot's
/// first look at the disks is done (s3d is started with the data disks that are mounted),
/// `clock_ok` whether the clock is set (or SNTP is off), `clock_waited` how long SNTP has tried and
/// `clock_window` how long it may before s3d goes on without it.
pub fn may_start_s3d(
    firewall: Start,
    disks_ready: bool,
    clock_ok: bool,
    clock_waited: Duration,
    clock_window: Duration,
) -> Gate {
    let mut waits = Vec::new();
    let mut notes = Vec::new();
    if !disks_ready {
        waits.push("the first look at the disks".to_string());
    }
    match firewall {
        Start::Go => {}
        Start::Wait(why) => waits.push(why),
        Start::GoMinimal => notes.push(
            "firewall-minimal: s3d starts behind the minimal firewall table: the S3 port(s) are open, the cluster port to the peers s3d names, the admin port to admin_from; the iroh port is closed and invalid packets are not dropped until the full ruleset applies"
                .to_string(),
        ),
        Start::GoUnfiltered => notes.push(
            "firewall-unfiltered: s3d starts with no firewall in the kernel (the ruleset and the minimal table were both refused); the cluster port is behind mutual TLS, the admin port behind its token"
                .to_string(),
        ),
    }
    if !clock_ok {
        if clock_waited < clock_window {
            waits.push("the clock (SNTP has not agreed on a time yet)".to_string());
        } else {
            notes.push(
                "sntp: no agreeing servers yet; s3d starts with the hardware clock, SNTP goes on"
                    .to_string(),
            );
        }
    }
    if waits.is_empty() {
        Gate::Go { notes }
    } else {
        Gate::Wait(waits.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Duration = Duration::from_secs(90);

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    /// REVIEW28 X-AR4-30: s3d waits for the clock for the first sync's window and not longer, and
    /// the wait is a question asked at every pass of the main loop - the boot is not blocked
    /// meanwhile. With the clock set (or SNTP off) it starts at once; with the window over it starts
    /// with the hardware clock and says so.
    #[test]
    fn x_ar4_30_s3d_waits_for_the_clock_for_the_first_sync_window_and_not_longer() {
        let ask = |ok, waited| may_start_s3d(Start::Go, true, ok, secs(waited), WINDOW);
        assert_eq!(ask(true, 0), Gate::Go { notes: vec![] });
        assert_eq!(ask(true, 500), Gate::Go { notes: vec![] });
        let Gate::Wait(why) = ask(false, 0) else {
            panic!("no clock yet: a wait");
        };
        assert!(why.contains("clock"), "{why}");
        assert!(matches!(ask(false, 89), Gate::Wait(_)));
        let Gate::Go { notes } = ask(false, 90) else {
            panic!("the window is over: s3d starts");
        };
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains("hardware clock"), "{notes:?}");
    }

    /// REVIEW28 B7-8: in a release build s3d waits for the firewall; behind the minimal table it
    /// starts and says `firewall-minimal`, which names what that table lets in (the peers and
    /// admin_from, since the minimal table admits them: it said the two ports were closed); with no
    /// filter at all it starts and says `firewall-unfiltered`, another key, because one that marked
    /// both read as one state (X-DELTA-NODE-INIT-19); with the ruleset in the kernel (or a build that
    /// does not wait) it starts without a word.
    #[test]
    fn b7_8_s3d_waits_for_the_firewall_and_says_what_it_starts_behind() {
        let ask = |fw| may_start_s3d(fw, true, true, secs(0), WINDOW);
        assert_eq!(ask(Start::Go), Gate::Go { notes: vec![] });
        let Gate::Wait(why) = ask(Start::Wait(
            "the firewall's ruleset is not in the kernel yet (try 2 of 5)".into(),
        )) else {
            panic!("a wait");
        };
        assert!(why.contains("try 2 of 5"), "{why}");
        let Gate::Go { notes } = ask(Start::GoMinimal) else {
            panic!("behind the minimal table s3d starts");
        };
        assert!(notes[0].starts_with("firewall-minimal"), "{notes:?}");
        assert!(
            notes[0].contains("cluster port to the peers") && notes[0].contains("admin_from"),
            "{notes:?}"
        );
        assert!(
            !notes[0].contains("are closed"),
            "the minimal table admits the peers and admin_from: {notes:?}"
        );
        let Gate::Go { notes } = ask(Start::GoUnfiltered) else {
            panic!("without a filter s3d starts, and the alert pages");
        };
        assert!(notes[0].starts_with("firewall-unfiltered"), "{notes:?}");
        assert!(notes[0].contains("no firewall"), "{notes:?}");
    }

    /// REVIEW28 B7-16 / RF33: the first look at the disks is a job of the disk worker, and s3d
    /// waits for it - it starts with the data disks that are mounted, not before them.
    #[test]
    fn s3d_waits_for_the_first_look_at_the_disks() {
        let Gate::Wait(why) = may_start_s3d(Start::Go, false, true, secs(0), WINDOW) else {
            panic!("the disks have not been looked at");
        };
        assert!(why.contains("disks"), "{why}");
        assert_eq!(
            may_start_s3d(Start::Go, true, true, secs(0), WINDOW),
            Gate::Go { notes: vec![] }
        );
    }

    /// Both are waited for in one answer, and neither lets the other's wait end.
    #[test]
    fn s3d_waits_for_both_and_starts_when_neither_is_waited_for() {
        let wait = |ok, waited, fw| may_start_s3d(fw, true, ok, secs(waited), WINDOW);
        let Gate::Wait(why) = wait(false, 10, Start::Wait("the firewall".into())) else {
            panic!("both wait");
        };
        assert!(
            why.contains("the firewall") && why.contains("clock"),
            "{why}"
        );
        // the clock's window ends: the firewall still holds s3d back
        assert!(
            matches!(wait(false, 100, Start::Wait("the firewall".into())), Gate::Wait(w) if w == "the firewall")
        );
        // the firewall is in: the clock still holds it back inside the window
        assert!(matches!(wait(false, 10, Start::Go), Gate::Wait(_)));
        // both notes at once
        let Gate::Go { notes } = wait(false, 100, Start::GoMinimal) else {
            panic!("both are over");
        };
        assert_eq!(notes.len(), 2);
    }
}
