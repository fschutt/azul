//! The hardware watchdog (the platform's TCO device on bare metal, `i6300esb` in QEMU). If nobody kicks it, the
//! hardware resets the machine. It is the last defence against a node that hangs.
//!
//! - It is opened right after the early mounts, with its timeout set to [`HW_TIMEOUT_SECS`].
//! - A thread kicks it every 10 s, but only while init's main thread shows it is alive
//!   ([`alive`]). A boot step or main loop stuck for [`STALL_SECS`] (a read from a dying disk that
//!   hangs in the kernel, a blocked write) is logged once, and then the hardware resets the node.
//! - During a shutdown it is kicked until the shutdown's deadline ([`shutting_down`]), whatever the
//!   main thread does, so a shutdown that hangs is reset too.
//! - It is disarmed (the "magic close") only right before a power-off. Before a restart or a kexec
//!   it is closed without disarming, so the timer keeps running. A new kernel that hangs before its
//!   init opens the watchdog again is reset, and the cold boot starts the default slot: that is the
//!   rollback of a bad release. The kernel command line has `watchdog.stop_on_reboot=0`
//!   (image/build.sh), so the kernel does not stop the watchdog on the way into the kexec.
//! - The liveness probe (`liveness.rs`) can hold the kicks. A killed s3d that is still there two
//!   minutes later means the kernel is in trouble, and then a reset is the way out.
//!
//! This assumes that the timer keeps counting across a kexec and that the driver's probe in the
//! new kernel does not stop it; that still needs checking on the hardware and in QEMU. A full reset (a
//! restart) resets the timer.

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use super::sys::{self, Power};
use crate::{initlog, initwarn};

/// Without a heartbeat from init's main thread for this long, the watchdog is not kicked any more.
pub const STALL_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(240);
/// What init asks the hardware for: room for a firmware restart and for the boot to open it again.
pub const HW_TIMEOUT_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(180);
const KICK_EVERY_SECS: u64 = 10;

/// Whether the main thread is alive: its heartbeats, and a shutdown's deadline.
pub struct Liveness {
    /// init's main thread. Only its heartbeats count, so a helper thread that calls [`alive`]
    /// cannot hide a stuck main loop.
    main: ThreadId,
    /// The start of this struct's clock. The times below are seconds since then.
    started: Instant,
    /// When the main thread last beat. [`Liveness::should_kick`] stops after [`STALL_SECS`]
    /// without a beat.
    last_beat: AtomicU64,
    /// 0: no shutdown; else the second (since `started`) until which a shutdown is kicked.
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
        if std::thread::current().id() == self.main {
            self.last_beat.store(now, Ordering::Relaxed);
        }
    }

    /// From now on the watchdog is kicked for `limit` whatever the heartbeat says.
    pub fn shutting_down(&self, limit: Duration) {
        self.shutting_down_at(self.secs(), limit);
    }

    fn shutting_down_at(&self, now: u64, limit: Duration) {
        let until = now.saturating_add(limit.as_secs()).max(1);
        self.shutdown_until.store(until, Ordering::Relaxed);
    }

    /// Whether to kick the watchdog `now` after start.
    pub fn should_kick(&self, now: azlin_proto::units::Secs) -> bool {
        let now = now.get();
        let until = self.shutdown_until.load(Ordering::Relaxed);
        if until != 0 {
            return now < until;
        }
        now.saturating_sub(self.last_beat.load(Ordering::Relaxed)) < STALL_SECS.get()
    }
}

/// Whether the watchdog is disarmed (the magic close) before `power`: only a power-off; a restart
/// or a kexec leaves it running (see the module doc).
pub fn magic_close_before(power: Power) -> bool {
    power == Power::Off
}

/// Set once by [`start`].
static LIVE: OnceLock<Liveness> = OnceLock::new();
/// The open `/dev/watchdog`; the kicks and the close take it, each only for one write.
static FILE: Mutex<Option<std::fs::File>> = Mutex::new(None);
/// 0 while running; anything else ends the kicking thread.
static FINISH: AtomicU8 = AtomicU8::new(0);

/// init's heartbeat (a no-op on any thread but the main one, and before [`start`]).
pub fn alive() {
    if let Some(l) = LIVE.get() {
        l.beat();
    }
}

/// From now on, kick for `limit` whatever the heartbeat (a shutdown has begun).
pub fn shutting_down(limit: Duration) {
    if let Some(l) = LIVE.get() {
        l.shutting_down(limit);
    }
}

fn with_file<T>(f: impl FnOnce(&mut Option<std::fs::File>) -> T) -> T {
    let mut g = FILE.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut g)
}

/// The open watchdog, kept by the main loop until the shutdown.
pub struct Handle {
    /// Gets a message when the kicking thread has stopped. [`Handle::finish`] waits on it.
    done: mpsc::Receiver<()>,
}

/// Registers the calling thread as init's main thread and opens the watchdog, if there is one.
/// While `hold` is set (the liveness probe) the watchdog is not kicked.
pub fn start(hold: Arc<AtomicBool>) -> Option<Handle> {
    let live = LIVE.get_or_init(|| Liveness::new(std::thread::current().id()));
    live.beat();
    let file = match std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/watchdog")
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            initlog!("watchdog: none (no /dev/watchdog)");
            return None;
        }
        Err(e) => {
            initwarn!("watchdog: /dev/watchdog: {e}; running without one");
            return None;
        }
    };
    match sys::watchdog_set_timeout(&file, HW_TIMEOUT_SECS.to_i64() as i32) {
        Ok(t) => initlog!("watchdog: /dev/watchdog open, timeout {t} s"),
        Err(e) => initwarn!("watchdog: /dev/watchdog open; the driver kept its own timeout ({e})"),
    }
    with_file(|slot| *slot = Some(file));
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("watchdog".into())
        .spawn(move || {
            run(live, &hold);
            let _ = tx.send(()); // the receiver may have given up waiting: nothing to tell then
        });
    match spawned {
        Ok(_) => Some(Handle { done: rx }),
        Err(e) => {
            // Nobody would kick it: disarm it rather than be reset a few minutes from now.
            initwarn!("watchdog: no thread ({e}); disarming it");
            close(Power::Off);
            None
        }
    }
}

fn run(live: &Liveness, hold: &AtomicBool) {
    let mut last_kick: Option<u64> = None;
    let mut stalled = false;
    let mut failing = false;
    while FINISH.load(Ordering::Relaxed) == 0 {
        let now = live.secs();
        if last_kick.is_none_or(|k| now >= k.saturating_add(KICK_EVERY_SECS)) {
            // The liveness probe holds the kicks. It logged that when it set the hold.
            if hold.load(Ordering::Relaxed) {
                last_kick = Some(now);
            } else if live.should_kick(azlin_proto::units::Secs::new(now)) {
                let kicked = with_file(|f| match f.as_mut() {
                    Some(f) => f.write_all(b"\n"),
                    None => Ok(()),
                });
                match kicked {
                    Ok(()) => failing = false,
                    Err(e) if !failing => {
                        initwarn!("watchdog: kick: {e}");
                        failing = true;
                    }
                    Err(_) => {}
                }
                last_kick = Some(now);
                stalled = false;
            } else if !stalled {
                initwarn!(
                    "watchdog: init's main thread has not been seen for {STALL_SECS} s (or the shutdown ran out of time): no more kicks, the hardware resets the node within {HW_TIMEOUT_SECS} s", STALL_SECS = STALL_SECS.get(), HW_TIMEOUT_SECS = HW_TIMEOUT_SECS.get()
                );
                super::log::sync();
                stalled = true;
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

impl Handle {
    /// Ends the watchdog right before `power` ([`magic_close_before`]); waits at most 3 s for the
    /// kicking thread.
    pub fn finish(self, power: Power) {
        FINISH.store(1, Ordering::Relaxed);
        if self.done.recv_timeout(Duration::from_secs(3)).is_err() {
            initwarn!("watchdog: its thread did not stop; closing anyway");
        }
        close(power);
    }
}

fn close(power: Power) {
    with_file(|slot| {
        let Some(mut f) = slot.take() else {
            return;
        };
        if magic_close_before(power) {
            match f.write_all(b"V") {
                Ok(()) => initlog!("watchdog: disarmed"),
                Err(e) => initwarn!("watchdog: disarm: {e}"),
            }
        } else {
            initlog!(
                "watchdog: left running for the {power:?}: the next init must open it within {HW_TIMEOUT_SECS} s", HW_TIMEOUT_SECS = HW_TIMEOUT_SECS.get()
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_watchdog_is_kicked_only_while_the_main_thread_beats() {
        let l = Liveness::new(std::thread::current().id());
        l.beat();
        assert!(l.should_kick(azlin_proto::units::Secs::new(0)));
        assert!(l.should_kick(azlin_proto::units::Secs::new(STALL_SECS.get() - 1)));
        assert!(
            !l.should_kick(STALL_SECS),
            "no heartbeat for the stall limit"
        );
        assert!(!l.should_kick(azlin_proto::units::Secs::new(STALL_SECS.get() + 600)));
    }

    #[test]
    fn a_heartbeat_from_another_thread_does_not_count() {
        let l = std::sync::Arc::new(Liveness::new(std::thread::current().id()));
        l.beat_at(1000);
        assert!(l.should_kick(azlin_proto::units::Secs::new(1100)));
        // a helper thread (sntp's loop, the DHCP renewal, a pipe reader) calling alive()
        let other = l.clone();
        std::thread::spawn(move || other.beat_at(5000))
            .join()
            .unwrap();
        assert!(
            !l.should_kick(azlin_proto::units::Secs::new(5100)),
            "another thread kept the main loop alive"
        );
    }

    #[test]
    fn a_shutdown_is_kicked_until_its_deadline_and_no_longer() {
        let l = Liveness::new(std::thread::current().id());
        l.beat();
        // the shutdown begins 200 s after the last heartbeat and may take 150 s: kicked past the
        // stall limit, then no more
        l.shutting_down_at(200, Duration::from_secs(150));
        assert!(
            l.should_kick(azlin_proto::units::Secs::new(STALL_SECS.get() + 10)),
            "the shutdown may outlast the stall limit"
        );
        assert!(l.should_kick(azlin_proto::units::Secs::new(349)));
        assert!(
            !l.should_kick(azlin_proto::units::Secs::new(350)),
            "a shutdown that hangs is reset"
        );
    }

    #[test]
    fn only_a_power_off_disarms_the_watchdog() {
        assert!(magic_close_before(Power::Off));
        assert!(!magic_close_before(Power::Reboot));
        // The new kernel's init opens it within the timeout. A kernel that hangs is reset into
        // the cold-boot default slot, which is the rollback.
        assert!(!magic_close_before(Power::Kexec));
    }
}
