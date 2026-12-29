//! The consoles that init writes to: every screen and every serial port that the kernel uses as one.
//!
//! A server is read where it happens to be readable: on the screen at the rack, in the provider's web
//! console, over a serial cable. Nobody knows beforehand which of them a server has, so the boot menu
//! names them all to the kernel (`image/limine.conf`), the kernel takes those that are there, and init
//! asks it which:
//!
//! ```text
//! $ cat /sys/class/tty/console/active
//! tty0 ttyS0
//! ```
//!
//! `/dev/console` alone is not enough: it is one of them, the last in that list. A server whose
//! `/dev/console` was a serial port without a cable kept a dark screen, whatever init had to say.
//!
//! Each console is opened by itself and never waited for. One that takes no more text (a serial line that
//! is slow, a screen that somebody stopped with the Scroll Lock key) loses lines of its own and costs the
//! others neither a line nor time. The log ring has every line.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use rustix::fs::OFlags;

use super::page::{Facts, Painter, Size};
use crate::util::safe_fs::open_flags;

/// The kernel's list of the consoles it writes to.
pub const ACTIVE: &str = "/sys/class/tty/console/active";
/// Where the consoles' devices are.
pub const DEV: &str = "/dev";
/// The screen, as the kernel calls it.
const SCREEN: &str = "tty0";
/// How long one line waits, once, for the consoles that did not take it at once - all of them together.
const WAIT: Duration = Duration::from_millis(50);

/// What the kernel said when it was asked for its consoles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listed {
    /// Their names, like `ttyS0`.
    Names(Vec<String>),
    /// No list, or an empty one: why.
    Unknown(String),
}

/// Reads the kernel's list at `path` ([`ACTIVE`]).
pub fn listed(path: &Path) -> Listed {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            // a name is a file under /dev, so anything else than letters and digits is not one
            let names: Vec<String> = text
                .split_whitespace()
                .filter(|n| n.chars().all(|c| c.is_ascii_alphanumeric()))
                .map(str::to_string)
                .collect();
            if names.is_empty() {
                Listed::Unknown(format!("{}: names no console", path.display()))
            } else {
                Listed::Names(names)
            }
        }
        Err(e) => Listed::Unknown(format!("{}: {e}", path.display())),
    }
}

/// Whether it is said when a console cannot be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IfMissing {
    Say,
    /// The screen, when the kernel does not name it: a server without one is all right.
    Quiet,
}

impl Listed {
    /// The consoles to open: those the kernel names and the screen, which is written to even when the
    /// kernel does not (a boot menu of an older image names the serial port only). Without a list,
    /// `/dev/console` stands for it.
    fn wanted(&self) -> Vec<(String, IfMissing)> {
        let mut wanted: Vec<(String, IfMissing)> = match self {
            Listed::Names(names) => names.iter().map(|n| (n.clone(), IfMissing::Say)).collect(),
            Listed::Unknown(_) => vec![("console".to_string(), IfMissing::Say)],
        };
        // `tty0` is the screen that is in front, so with `tty1` in the list it would be written twice
        if !wanted.iter().any(|(n, _)| Kind::of(n).is_screen()) {
            wanted.push((SCREEN.to_string(), IfMissing::Quiet));
        }
        wanted
    }
}

/// Whether a console is a screen, which gets the page, or a line, which gets lines only.
#[derive(Debug)]
enum Kind {
    Screen(Painter),
    Line,
}

impl Kind {
    /// The kernel's screens are `tty0`, `tty1`, ...; a serial port has letters there: `ttyS0`, `ttyAMA0`.
    fn of(name: &str) -> Kind {
        match name.strip_prefix("tty") {
            Some(n) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => {
                Kind::Screen(Painter::default())
            }
            _ => Kind::Line,
        }
    }

    fn is_screen(&self) -> bool {
        match self {
            Kind::Screen(_) => true,
            Kind::Line => false,
        }
    }
}

/// How a console took the last line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Taking {
    Whole,
    /// It was full. The next line does not wait for it, so a stuck console costs one wait in all.
    Behind,
    /// It answered with an error, like a USB serial adapter that was pulled out. It is opened anew at
    /// the next look ([`Consoles::missing`]).
    Broken,
}

/// A console that is open.
#[derive(Debug)]
pub struct Console {
    name: String,
    file: File,
    kind: Kind,
    taking: Taking,
}

/// Opens `path`, a terminal or a pipe, for writing: non-blocking, and not as init's controlling
/// terminal. Its settings are changed so that a Ctrl-S cannot stop init's lines, and so that what
/// somebody types there is not shown.
pub fn open_console(path: &Path) -> std::io::Result<File> {
    let f = OpenOptions::new()
        .write(true)
        .custom_flags(open_flags(OFlags::NONBLOCK | OFlags::NOCTTY))
        .open(path)?;
    // A pipe or a file is not a terminal (ENOTTY) and has no such settings.
    let _ = super::sys::console_for_output(f.as_fd());
    Ok(f)
}

/// What became of a console that was to be opened.
pub type Opened = (String, Result<Console, String>);

/// Opens the consoles `names` in `dev` ([`DEV`]). A device may take its time to open, so this is done
/// without the log's lock.
pub fn open_in(dev: &Path, names: Vec<String>) -> Vec<Opened> {
    names
        .into_iter()
        .map(|name| {
            let path = dev.join(&name);
            let opened = open_console(&path)
                .map(|file| Console {
                    kind: Kind::of(&name),
                    name: name.clone(),
                    file,
                    taking: Taking::Whole,
                })
                .map_err(|e| format!("{}: {e}", path.display()));
            (name, opened)
        })
        .collect()
}

/// How much of a text a console took.
enum Sent {
    Whole,
    UpTo(usize),
    Broken,
}

/// Writes what `file` takes of `text` at once.
fn send(file: &mut File, text: &[u8]) -> Sent {
    let mut done = 0;
    while let Some(rest) = text.get(done..).filter(|r| !r.is_empty()) {
        match file.write(rest) {
            Ok(0) => return Sent::UpTo(done),
            Ok(n) => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Sent::UpTo(done),
            Err(_) => return Sent::Broken,
        }
    }
    Sent::Whole
}

/// Writes the rest of a line as `file` takes it, until `end`.
fn finish(file: &mut File, mut rest: &[u8], end: Instant) -> Taking {
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero()
            || !super::sys::wait_writable(
                file.as_fd(),
                Some(azlin_proto::units::Millis::from_duration(left)),
            )
        {
            return Taking::Behind;
        }
        match send(file, rest) {
            Sent::Whole => return Taking::Whole,
            // it said it had room and took no letter: it is not asked in a circle
            Sent::UpTo(0) => return Taking::Behind,
            Sent::UpTo(n) => rest = rest.get(n..).unwrap_or(&[]),
            Sent::Broken => return Taking::Broken,
        }
    }
}

/// What a look at the kernel's list changed.
pub struct Changed {
    /// Consoles that are given up. Closing a serial port can take half a minute, as the kernel waits
    /// until its last letters are out: the caller drops them where that disturbs nobody.
    pub closed: Vec<Console>,
    /// What to say in the log, each once in a boot.
    pub warnings: Vec<String>,
}

/// The consoles that are open.
#[derive(Debug, Default)]
pub struct Consoles {
    open: Vec<Console>,
    /// The warnings that were given: the list is looked at every few seconds, and a port that does not
    /// open is said once.
    said: Vec<String>,
}

impl Consoles {
    pub const fn none() -> Consoles {
        Consoles {
            open: Vec::new(),
            said: Vec::new(),
        }
    }

    /// The names in `listed` that are to be opened: the ones that are not open, and the broken ones.
    pub fn missing(&self, listed: &Listed) -> Vec<String> {
        let mut wanted: Vec<String> = listed.wanted().into_iter().map(|(n, _)| n).collect();
        wanted.retain(|n| {
            !self
                .open
                .iter()
                .any(|c| c.name == *n && c.taking != Taking::Broken)
        });
        wanted
    }

    /// Takes the consoles that were `opened`, in the place of broken ones of the same name, and gives
    /// up those that `listed` does not name any more.
    pub fn follow(&mut self, listed: &Listed, opened: Vec<Opened>) -> Changed {
        let wanted = listed.wanted();
        let mut closed = Vec::new();
        let mut warnings = Vec::new();
        for (name, console) in opened {
            match console {
                Ok(new) => {
                    if let Some(i) = self.open.iter().position(|c| c.name == name) {
                        closed.push(self.open.swap_remove(i));
                    }
                    self.open.push(new);
                }
                Err(why) => {
                    if wanted.contains(&(name, IfMissing::Say)) {
                        warnings.push(format!(
                            "a console cannot be opened: init's lines are not on it ({why})"
                        ));
                    }
                }
            }
        }
        let (stay, gone) = std::mem::take(&mut self.open)
            .into_iter()
            .partition(|c| wanted.iter().any(|(n, _)| *n == c.name));
        self.open = stay;
        closed.extend::<Vec<Console>>(gone);
        if let Listed::Unknown(why) = listed {
            warnings.push(format!(
                "the kernel does not say which consoles it has ({why}): init writes to /dev/console and to the screen"
            ));
        }
        warnings.retain(|w| !self.said.contains(w));
        self.said.extend(warnings.iter().cloned());
        Changed { closed, warnings }
    }

    /// Writes `text` as one line to every console. All of them are written to first; only then the ones
    /// that did not take it whole are waited for, at most [`WAIT`] together.
    pub fn line(&mut self, text: &str) {
        // a child's line may hold anything: none of it is a command to the terminal
        let mut line: String = text
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        line.push_str("\r\n");
        let line = line.as_bytes();
        let mut late = Vec::new();
        for c in &mut self.open {
            match (send(&mut c.file, line), c.taking) {
                (Sent::Whole, _) => c.taking = Taking::Whole,
                (Sent::UpTo(n), Taking::Whole) => late.push((c, n)),
                (Sent::UpTo(_), Taking::Behind | Taking::Broken) => c.taking = Taking::Behind,
                (Sent::Broken, _) => c.taking = Taking::Broken,
            }
        }
        let end = Instant::now() + WAIT;
        for (c, n) in late {
            c.taking = finish(&mut c.file, line.get(n..).unwrap_or(&[]), end);
        }
    }

    /// Shows the page of `facts` on every screen.
    pub fn page(&mut self, facts: &Facts) {
        for c in &mut self.open {
            let Kind::Screen(painter) = &mut c.kind else {
                continue;
            };
            let size = super::sys::terminal_size(c.file.as_fd()).unwrap_or(Size::PC);
            let text = painter.paint(facts, size);
            match send(&mut c.file, text.as_bytes()) {
                Sent::Whole => {}
                Sent::UpTo(_) => painter.forget(),
                Sent::Broken => {
                    painter.forget();
                    c.taking = Taking::Broken;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "consoles_test.rs"]
mod tests;
