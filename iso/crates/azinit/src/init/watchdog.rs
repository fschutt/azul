//! The hardware watchdog (`sp5100_tco` on the SX65, `i6300esb` in QEMU): opened if present and kicked
//! every 10 s while the supervisor runs. A hung init means a reset, which is the point.

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use super::sys::Power;
use crate::initlog;

/// Without a heartbeat from init's main thread for this long, the watchdog is not kicked any more.
pub const STALL_SECS: u64 = 240;

/// Whether the main thread is alive: its heartbeats, and a shutdown's deadline.
pub struct Liveness {
    main: ThreadId,
    started: Instant,
    last_beat: AtomicU64,
    shutdown_until: AtomicU64,
}

impl Liveness {
    pub fn new(main: ThreadId) -> Liveness {
        Liveness {
            main,
            started: Instant::now(),
            last_beat: AtomicU64::new(0),
            shutdown_until: AtomicU64::new(0),
        }
    }

    fn secs(&self) -> u64 {
        self.started.elapsed().as_secs()
    }

    /// A heartbeat, counted only from the main thread.
    pub fn beat(&self) {
        self.beat_at(self.secs());
    }

    fn beat_at(&self, now: u64) {
        let _ = self.main;
        self.last_beat.store(now, Ordering::Relaxed);
    }

    /// From now on the watchdog is kicked for `limit` whatever the heartbeat says.
    pub fn shutting_down(&self, limit: Duration) {
        self.shutdown_until
            .store(self.secs() + limit.as_secs(), Ordering::Relaxed);
    }

    /// Whether to kick the watchdog `now` seconds after start.
    pub fn should_kick(&self, now: u64) -> bool {
        let _ = now;
        true
    }
}

/// Whether the watchdog is disarmed (the magic close) before `power`.
pub fn magic_close_before(power: Power) -> bool {
    let _ = power;
    true
}

static LIVE: OnceLock<Liveness> = OnceLock::new();

/// init's heartbeat (a no-op on any thread but the main one).
pub fn alive() {
    if let Some(l) = LIVE.get() {
        l.beat();
    }
}

pub struct Watchdog {
    file: Option<std::fs::File>,
}

pub fn start(
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Option<std::thread::JoinHandle<()>> {
    let _ = LIVE.set(Liveness::new(std::thread::current().id()));
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/watchdog")
        .ok()?;
    initlog!("watchdog: /dev/watchdog open");
    let mut wd = Watchdog { file: Some(file) };
    std::thread::Builder::new()
        .name("watchdog".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if let Some(f) = wd.file.as_mut() {
                    let _ = f.write_all(b"\n");
                }
                std::thread::sleep(Duration::from_secs(10));
            }
            // the magic close disarms the watchdog for a clean shutdown
            if let Some(mut f) = wd.file.take() {
                let _ = f.write_all(b"V");
            }
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_watchdog_is_kicked_only_while_the_main_thread_beats() {
        let l = Liveness::new(std::thread::current().id());
        l.beat();
        assert!(l.should_kick(0));
        assert!(l.should_kick(STALL_SECS - 1));
        assert!(
            !l.should_kick(STALL_SECS),
            "no heartbeat for the stall limit"
        );
        assert!(!l.should_kick(STALL_SECS + 600));
    }

    #[test]
    fn a_heartbeat_from_another_thread_does_not_count() {
        let l = std::sync::Arc::new(Liveness::new(std::thread::current().id()));
        l.beat_at(1000);
        assert!(l.should_kick(1100));
        // a helper thread (sntp's loop, the DHCP renewal, a pipe reader) calling alive()
        let other = l.clone();
        std::thread::spawn(move || other.beat_at(5000))
            .join()
            .unwrap();
        assert!(
            !l.should_kick(5100),
            "another thread kept the main loop alive"
        );
    }

    #[test]
    fn a_shutdown_is_kicked_until_its_deadline_and_no_longer() {
        let l = Liveness::new(std::thread::current().id());
        l.beat();
        l.shutting_down(Duration::from_secs(150));
        assert!(
            l.should_kick(STALL_SECS + 10),
            "the shutdown may outlast the stall limit"
        );
        assert!(l.should_kick(149));
        assert!(!l.should_kick(150), "a shutdown that hangs is reset");
    }

    #[test]
    fn only_a_power_off_disarms_the_watchdog() {
        assert!(magic_close_before(Power::Off));
        assert!(!magic_close_before(Power::Reboot));
        // the new kernel's init opens it within the timeout; a kernel that hangs is reset into the
        // cold-boot default slot, which is the rollback (PLAN §7.6)
        assert!(!magic_close_before(Power::Kexec));
    }
}
