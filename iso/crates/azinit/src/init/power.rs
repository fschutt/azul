//! How a shutdown or a reboot is asked for. There are two ways in:
//!
//! - The power button, read over evdev. A cloud console's "shutdown" and QEMU's `system_powerdown`
//!   both press the ACPI button; on arm64 `virt` it is a gpio-keys device.
//! - Signals to PID 1. SIGTERM and SIGPWR power off, SIGINT (ctrl-alt-del) and SIGUSR1 reboot,
//!   SIGUSR2 kexecs into a staged kernel, and SIGCHLD means a child exited. SIGHUP asks for
//!   nothing.
//!
//! The kernel ignores every signal to PID 1 that has no handler, so each one is installed here, and
//! a failure to install one is logged. When the kernel itself wants an orderly power-off (thermal
//! or hardware protection), it runs `kernel.poweroff_cmd`, which init points at `/init poweroff`
//! ([`request_poweroff`]).

use std::io::Read;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use rustix::fs::OFlags;
use rustix::pipe::PipeFlags;
use rustix::process::Signal;
use rustix::system::RebootCommand;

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
pub fn request_of(sig: i32) -> Option<Request> {
    let is = |s: Signal| sig == s.as_raw();
    if is(Signal::CHILD) {
        Some(Request::Child)
    } else if is(Signal::INT) || is(Signal::USR1) {
        Some(Request::Power(Power::Reboot))
    } else if is(Signal::USR2) {
        Some(Request::Power(Power::Kexec))
    } else if is(Signal::TERM) || is(Signal::POWER) {
        Some(Request::Power(Power::Off))
    } else {
        // SIGHUP (a console hangup) and anything else: nothing to do, PID 1 reloads nothing
        None
    }
}

/// The signals init installs a handler for. SIGHUP is here only so that it gets logged.
const SIGNALS: [i32; 7] = [
    Signal::TERM.as_raw(),
    Signal::POWER.as_raw(),
    Signal::INT.as_raw(),
    Signal::USR1.as_raw(),
    Signal::USR2.as_raw(),
    Signal::CHILD.as_raw(),
    Signal::HUP.as_raw(),
];

/// Installs the signal handlers and starts a thread that turns each signal into a `Request` on
/// `tx`.
pub fn install_signals(tx: Sender<Request>) {
    let (read_end, write_end) = match rustix::pipe::pipe_with(PipeFlags::CLOEXEC) {
        Ok(ends) => ends,
        Err(e) => {
            initwarn!("signals: pipe2: {e}: SIGTERM, SIGPWR and SIGINT are not handled");
            return;
        }
    };
    // Only the write end is non-blocking: the handler must never block, while the reader thread
    // may wait in read.
    if let Err(e) = rustix::fs::fcntl_setfl(&write_end, OFlags::NONBLOCK) {
        initwarn!("signals: O_NONBLOCK: {e}");
    }
    match crate::util::sys_raw::forward_signals(write_end, &SIGNALS) {
        Ok(failed) => {
            for (sig, e) in failed {
                initwarn!("signals: sigaction({sig}): {e}");
            }
        }
        Err(e) => initwarn!("signals: {e}"),
    }
    // With CAD off, ctrl-alt-del sends SIGINT to init instead of rebooting at once, so init can
    // shut down in order (see `man 2 reboot`).
    if let Err(e) = rustix::system::reboot(RebootCommand::CadOff) {
        initwarn!("signals: ctrl-alt-del stays an immediate reboot: {e}");
    }
    let spawned = std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || {
            let mut f = std::fs::File::from(read_end);
            let mut buf = [0u8; 64];
            let mut failing = false;
            loop {
                match f.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        failing = false;
                        for &b in buf.get(..n).unwrap_or(&[]) {
                            let sig = i32::from(b);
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
    match super::sys::kill(1, Signal::POWER) {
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
        assert_eq!(
            request_of(Signal::POWER.as_raw()),
            Some(Request::Power(Power::Off))
        );
        assert_eq!(
            request_of(Signal::TERM.as_raw()),
            Some(Request::Power(Power::Off))
        );
        assert_eq!(
            request_of(Signal::INT.as_raw()),
            Some(Request::Power(Power::Reboot))
        );
        assert_eq!(
            request_of(Signal::USR1.as_raw()),
            Some(Request::Power(Power::Reboot))
        );
        assert_eq!(
            request_of(Signal::USR2.as_raw()),
            Some(Request::Power(Power::Kexec))
        );
        assert_eq!(request_of(Signal::CHILD.as_raw()), Some(Request::Child));
        assert_eq!(request_of(0), None);
        assert_eq!(request_of(99), None);
        assert_eq!(request_of(Signal::WINCH.as_raw()), None);
    }

    #[test]
    fn sighup_asks_pid_1_for_nothing_and_sigterm_powers_off() {
        assert_eq!(
            request_of(Signal::HUP.as_raw()),
            None,
            "a hangup must not power the node off"
        );
        assert_eq!(
            request_of(Signal::TERM.as_raw()),
            Some(Request::Power(Power::Off))
        );
        assert_eq!(
            request_of(Signal::INT.as_raw()),
            Some(Request::Power(Power::Reboot))
        );
        assert_eq!(
            request_of(Signal::USR1.as_raw()),
            Some(Request::Power(Power::Reboot))
        );
        assert_eq!(
            request_of(Signal::USR2.as_raw()),
            Some(Request::Power(Power::Kexec))
        );
        assert_eq!(request_of(Signal::CHILD.as_raw()), Some(Request::Child));
        assert_eq!(request_of(Signal::PIPE.as_raw()), None);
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
