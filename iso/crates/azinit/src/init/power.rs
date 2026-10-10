//! How a shutdown or a reboot is asked for. There are two ways in:
//!
//! - The power button, read over evdev. Hetzner Cloud's "shutdown" and QEMU's `system_powerdown`
//!   both press the ACPI button; on arm64 `virt` it is a gpio-keys device.
//! - Signals to PID 1. SIGTERM and SIGPWR power off, SIGINT (ctrl-alt-del) and SIGUSR1 reboot,
//!   SIGUSR2 kexecs into a staged kernel, and SIGCHLD means a child exited. SIGHUP asks for
//!   nothing.
//!
//! The kernel ignores every signal to PID 1 that has no handler, so each one is installed here, and
//! a failure to install one is logged. When the kernel itself wants an orderly power-off (thermal
//! or hardware protection), it runs `kernel.poweroff_cmd`, which init points at `/init poweroff`
//! ([`request_poweroff`]).

#![allow(unsafe_code)]

use std::io::Read;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use super::sys::Power;
use crate::{initlog, initwarn};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// Power off, reboot or kexec.
    Power(Power),
    /// A child exited (SIGCHLD): the main loop reaps it.
    Child,
    /// The liveness probe found s3d hung ([`super::liveness`]): kill it, the supervisor restarts it.
    KillHung,
}

/// What signal `sig` asks of init (none: nothing).
pub fn request_of(sig: libc::c_int) -> Option<Request> {
    match sig {
        libc::SIGCHLD => Some(Request::Child),
        libc::SIGINT | libc::SIGUSR1 => Some(Request::Power(Power::Reboot)),
        libc::SIGUSR2 => Some(Request::Power(Power::Kexec)),
        libc::SIGTERM | libc::SIGPWR => Some(Request::Power(Power::Off)),
        // SIGHUP (a console hangup) and anything else: nothing to do, PID 1 reloads nothing
        _ => None,
    }
}

/// The signals init installs a handler for. SIGHUP is here only so that it gets logged.
const SIGNALS: [libc::c_int; 7] = [
    libc::SIGTERM,
    libc::SIGPWR,
    libc::SIGINT,
    libc::SIGUSR1,
    libc::SIGUSR2,
    libc::SIGCHLD,
    libc::SIGHUP,
];

/// The write end of the self-pipe, -1 before it exists. The signal handler only loads it, which is
/// async-signal-safe.
static PIPE_W: AtomicI32 = AtomicI32::new(-1);

/// The signal handler. A handler may only call async-signal-safe functions, so it just writes the
/// signal number into the self-pipe, and the reader thread does the rest.
extern "C" fn on_signal(sig: libc::c_int) {
    let fd = PIPE_W.load(Ordering::Relaxed);
    if fd >= 0 {
        let b = sig as u8;
        // write(2) is async-signal-safe. A full pipe drops the byte. For SIGCHLD that is fine,
        // because the main loop reaps every 5 s anyway.
        unsafe {
            libc::write(fd, &b as *const u8 as *const libc::c_void, 1);
        }
    }
}

/// Installs the signal handlers and starts a thread that turns each signal into a `Request` on
/// `tx`.
pub fn install_signals(tx: Sender<Request>) {
    let mut fds = [-1 as libc::c_int; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        initwarn!(
            "signals: pipe2: {}: SIGTERM, SIGPWR and SIGINT are not handled",
            super::sys::errno()
        );
        return;
    }
    let [read_fd, write_fd] = fds;
    // Only the write end is non-blocking: the handler must never block, while the reader thread
    // may wait in read.
    if unsafe { libc::fcntl(write_fd, libc::F_SETFL, libc::O_NONBLOCK) } != 0 {
        initwarn!("signals: O_NONBLOCK: {}", super::sys::errno());
    }
    PIPE_W.store(write_fd, Ordering::Relaxed);
    let mut sa: libc::sigaction = unsafe { std::mem::zeroed() };
    sa.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
    sa.sa_flags = libc::SA_RESTART;
    unsafe {
        libc::sigemptyset(&mut sa.sa_mask);
    }
    for sig in SIGNALS {
        if unsafe { libc::sigaction(sig, &sa, std::ptr::null_mut()) } != 0 {
            initwarn!("signals: sigaction({sig}): {}", super::sys::errno());
        }
    }
    // With CAD off, ctrl-alt-del sends SIGINT to init instead of rebooting at once, so init can
    // shut down in order (see `man 2 reboot`).
    if unsafe { libc::reboot(libc::LINUX_REBOOT_CMD_CAD_OFF) } != 0 {
        initwarn!(
            "signals: ctrl-alt-del stays an immediate reboot: {}",
            super::sys::errno()
        );
    }
    let spawned = std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || {
            use std::os::unix::io::FromRawFd;
            // This thread owns read_fd from here on; nothing else uses it.
            let mut f = unsafe { std::fs::File::from_raw_fd(read_fd) };
            let mut buf = [0u8; 64];
            let mut failing = false;
            loop {
                match f.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        failing = false;
                        for &b in buf.get(..n).unwrap_or(&[]) {
                            let sig = b as libc::c_int;
                            let Some(req) = request_of(sig) else {
                                initlog!("signal {sig}: nothing to do (PID 1 reloads nothing)");
                                continue;
                            };
                            if tx.send(req).is_err() {
                                // The main loop is gone: init is going down.
                                return;
                            }
                        }
                    }
                    Ok(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => {
                        if !failing {
                            initwarn!("signals: read: {e}; retrying");
                            failing = true;
                        }
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    }
                }
            }
        });
    if let Err(e) = spawned {
        initwarn!("signals: no reader thread ({e}): SIGTERM, SIGPWR and SIGINT are not acted on");
    }
}

/// `azinit poweroff`, run by the kernel's `poweroff_cmd` or by hand. It sends SIGPWR, which asks
/// PID 1 for an orderly power-off.
pub fn request_poweroff() -> i32 {
    match super::sys::kill(1, rustix::process::Signal::POWER) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

/// Watches every `/dev/input/event*` for a power-button press. Devices can appear late: the ACPI
/// button registers after the console, and devtmpfs adds the node asynchronously. A rescan picks
/// them up, every 2 s for the first two minutes, then every 30 s. A device that went away is
/// watched again when it comes back.
pub fn watch_power_button(tx: Sender<Request>) {
    let spawned = std::thread::Builder::new()
        .name("evdev-scan".into())
        .spawn(move || {
            let watched: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
            let started = std::time::Instant::now();
            loop {
                for name in event_devices() {
                    let known = watched.lock().map(|w| w.contains(&name)).unwrap_or(true);
                    if known {
                        continue;
                    }
                    match std::fs::File::open(format!("/dev/input/{name}")) {
                        Ok(f) => {
                            initlog!("power button: watching /dev/input/{name}");
                            if let Ok(mut w) = watched.lock() {
                                w.push(name.clone());
                            }
                            watch_device(name, f, tx.clone(), watched.clone());
                        }
                        Err(e) => initwarn!("power button: /dev/input/{name}: {e}"),
                    }
                }
                let every = if started.elapsed().as_secs() < 120 {
                    2
                } else {
                    30
                };
                std::thread::sleep(std::time::Duration::from_secs(every));
            }
        });
    if let Err(e) = spawned {
        initwarn!("power button: no scanner thread ({e}): only signals shut the node down");
    }
}

fn event_devices() -> Vec<String> {
    std::fs::read_dir("/dev/input")
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.starts_with("event"))
                .collect()
        })
        .unwrap_or_default()
}

fn watch_device(
    name: String,
    mut f: std::fs::File,
    tx: Sender<Request>,
    watched: Arc<Mutex<Vec<String>>>,
) {
    let thread_name = format!("evdev-{name}");
    let spawned = std::thread::Builder::new()
        .name(thread_name)
        .spawn(move || {
            // struct input_event: timeval (16 bytes on 64-bit), type u16, code u16, value i32
            let mut buf = [0u8; 24];
            while f.read_exact(&mut buf).is_ok() {
                if super::parse::power_key_pressed(&buf) {
                    initlog!("power button pressed ({name})");
                    if tx.send(Request::Power(Power::Off)).is_err() {
                        break;
                    }
                }
            }
            // Gone (unplugged, or init is going down): the scanner may watch it again.
            if let Ok(mut w) = watched.lock() {
                w.retain(|n| n != &name);
            }
        });
    if let Err(e) = spawned {
        initwarn!("power button: no thread for a device ({e})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sigpwr_and_sigterm_power_off_and_an_unknown_signal_asks_for_nothing() {
        assert_eq!(request_of(libc::SIGPWR), Some(Request::Power(Power::Off)));
        assert_eq!(request_of(libc::SIGTERM), Some(Request::Power(Power::Off)));
        assert_eq!(
            request_of(libc::SIGINT),
            Some(Request::Power(Power::Reboot))
        );
        assert_eq!(
            request_of(libc::SIGUSR1),
            Some(Request::Power(Power::Reboot))
        );
        assert_eq!(
            request_of(libc::SIGUSR2),
            Some(Request::Power(Power::Kexec))
        );
        assert_eq!(request_of(libc::SIGCHLD), Some(Request::Child));
        assert_eq!(request_of(0), None);
        assert_eq!(request_of(99), None);
        assert_eq!(request_of(libc::SIGWINCH), None);
    }

    #[test]
    fn sighup_asks_pid_1_for_nothing_and_sigterm_powers_off() {
        assert_eq!(
            request_of(libc::SIGHUP),
            None,
            "a hangup must not power the node off"
        );
        assert_eq!(request_of(libc::SIGTERM), Some(Request::Power(Power::Off)));
        assert_eq!(
            request_of(libc::SIGINT),
            Some(Request::Power(Power::Reboot))
        );
        assert_eq!(
            request_of(libc::SIGUSR1),
            Some(Request::Power(Power::Reboot))
        );
        assert_eq!(
            request_of(libc::SIGUSR2),
            Some(Request::Power(Power::Kexec))
        );
        assert_eq!(request_of(libc::SIGCHLD), Some(Request::Child));
        assert_eq!(request_of(libc::SIGPIPE), None);
    }

    #[test]
    fn a_power_key_press_is_read_from_an_input_event_and_nothing_else_is() {
        let ev = |typ: u16, code: u16, value: i32| {
            let mut b = vec![0u8; 16];
            b.extend_from_slice(&typ.to_ne_bytes());
            b.extend_from_slice(&code.to_ne_bytes());
            b.extend_from_slice(&value.to_ne_bytes());
            b
        };
        assert!(super::super::parse::power_key_pressed(&ev(1, 116, 1)));
        assert!(
            !super::super::parse::power_key_pressed(&ev(1, 116, 0)),
            "the release"
        );
        assert!(
            !super::super::parse::power_key_pressed(&ev(1, 30, 1)),
            "another key"
        );
        assert!(
            !super::super::parse::power_key_pressed(&ev(4, 116, 1)),
            "not EV_KEY"
        );
        assert!(
            !super::super::parse::power_key_pressed(&ev(1, 116, 1)[..20]),
            "short"
        );
    }
}
