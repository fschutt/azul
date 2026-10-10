//! Shutdown requests: the power button over evdev (Hetzner Cloud's "shutdown" is an ACPI press, QEMU's
//! `system_powerdown` too; gpio-keys on arm64 virt), and the signals PID 1 receives (SIGTERM, SIGINT
//! from ctrl-alt-del, SIGUSR1 for a reboot, SIGUSR2 for kexec, SIGCHLD for reaping).

#![allow(unsafe_code)]

use std::io::Read;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::Sender;

use super::sys::Power;
use crate::initlog;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Power(Power),
    Child,
}

/// What signal `sig` asks of init.
pub fn request_of(sig: libc::c_int) -> Option<Request> {
    Some(match sig {
        libc::SIGCHLD => Request::Child,
        libc::SIGINT | libc::SIGUSR1 => Request::Power(Power::Reboot),
        libc::SIGUSR2 => Request::Power(Power::Kexec),
        _ => Request::Power(Power::Off),
    })
}

static LAST_SIGNAL: AtomicI32 = AtomicI32::new(0);
static mut PIPE_W: libc::c_int = -1;

extern "C" fn on_signal(sig: libc::c_int) {
    LAST_SIGNAL.store(sig, Ordering::SeqCst);
    let b = sig as u8;
    unsafe {
        if PIPE_W >= 0 {
            libc::write(PIPE_W, &b as *const u8 as *const libc::c_void, 1);
        }
    }
}

/// Installs the handlers and forwards every signal as a `Request` on the channel.
pub fn install_signals(tx: Sender<Request>) {
    let mut fds = [0 as libc::c_int; 2];
    unsafe {
        if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) != 0 {
            return;
        }
        PIPE_W = fds[1];
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
        sa.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut sa.sa_mask);
        for sig in [
            libc::SIGTERM,
            libc::SIGINT,
            libc::SIGUSR1,
            libc::SIGUSR2,
            libc::SIGCHLD,
            libc::SIGHUP,
        ] {
            libc::sigaction(sig, &sa, std::ptr::null_mut());
        }
        // ctrl-alt-del reaches init as SIGINT instead of rebooting at once
        libc::reboot(libc::LINUX_REBOOT_CMD_CAD_OFF);
    }
    let read_fd = fds[0];
    std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || {
            use std::os::unix::io::FromRawFd;
            let mut f = unsafe { std::fs::File::from_raw_fd(read_fd) };
            let mut buf = [0u8; 64];
            loop {
                match f.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        for &b in &buf[..n] {
                            let req = match b as libc::c_int {
                                libc::SIGCHLD => Request::Child,
                                libc::SIGINT | libc::SIGUSR1 => Request::Power(Power::Reboot),
                                libc::SIGUSR2 => Request::Power(Power::Kexec),
                                _ => Request::Power(Power::Off),
                            };
                            let _ = tx.send(req);
                        }
                    }
                    Ok(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(50))
                    }
                    Err(_) => return,
                }
            }
        })
        .ok();
}

const EV_KEY: u16 = 1;
const KEY_POWER: u16 = 116;

/// Watches every `/dev/input/event*` for a power-button press. Devices that appear later (the ACPI
/// button registers after the console, devtmpfs adds the node asynchronously) are picked up by a rescan:
/// every 2 s for the first two minutes, then every 30 s.
pub fn watch_power_button(tx: Sender<Request>) {
    std::thread::Builder::new()
        .name("evdev-scan".into())
        .spawn(move || {
            let mut watched: Vec<String> = Vec::new();
            let started = std::time::Instant::now();
            loop {
                for name in event_devices() {
                    if watched.contains(&name) {
                        continue;
                    }
                    if let Ok(f) = std::fs::File::open(format!("/dev/input/{name}")) {
                        initlog!("power button: watching /dev/input/{name}");
                        watch_device(name.clone(), f, tx.clone());
                        watched.push(name);
                    }
                }
                let every = if started.elapsed().as_secs() < 120 {
                    2
                } else {
                    30
                };
                std::thread::sleep(std::time::Duration::from_secs(every));
            }
        })
        .ok();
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

fn watch_device(name: String, mut f: std::fs::File, tx: Sender<Request>) {
    std::thread::Builder::new()
        .name(format!("evdev-{name}"))
        .spawn(move || {
            // struct input_event: timeval (16 bytes on 64-bit), type u16, code u16, value i32
            let mut buf = [0u8; 24];
            while f.read_exact(&mut buf).is_ok() {
                let typ = u16::from_ne_bytes([buf[16], buf[17]]);
                let code = u16::from_ne_bytes([buf[18], buf[19]]);
                let value = i32::from_ne_bytes([buf[20], buf[21], buf[22], buf[23]]);
                if typ == EV_KEY && code == KEY_POWER && value == 1 {
                    initlog!("power button pressed ({name})");
                    let _ = tx.send(Request::Power(Power::Off));
                }
            }
        })
        .ok();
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
