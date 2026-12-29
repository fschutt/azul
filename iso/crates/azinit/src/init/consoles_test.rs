//! The consoles, with named pipes in the place of serial ports: a pipe that is read is a port with a
//! cable, and one that is not read fills up like a port that takes no more.

use std::collections::BTreeMap;
use std::io::Read;

use super::super::page::Step;
use super::*;

/// A directory in the place of `/dev`.
struct Dev {
    dir: tempfile::TempDir,
    readers: BTreeMap<String, File>,
}

impl Dev {
    /// Makes a pipe for each of `names`, with somebody at its other end.
    fn with(names: &[&str]) -> Dev {
        let mut dev = Dev {
            dir: tempfile::tempdir().unwrap(),
            readers: BTreeMap::new(),
        };
        for n in names {
            dev.add(n);
        }
        dev
    }

    fn add(&mut self, name: &str) {
        let path = self.dir.path().join(name);
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &path,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o600),
            0,
        )
        .unwrap();
        let reader = OpenOptions::new()
            .read(true)
            .custom_flags(open_flags(OFlags::NONBLOCK))
            .open(&path)
            .unwrap();
        self.readers.insert(name.to_string(), reader);
    }

    /// What was written to `name` since the last call.
    fn read(&mut self, name: &str) -> String {
        let mut got = Vec::new();
        let mut buf = [0u8; 65_536];
        let reader = self.readers.get_mut(name).unwrap();
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
        }
        String::from_utf8(got).unwrap()
    }

    /// One look of init at the consoles, with `names` in the kernel's list.
    fn look(&self, consoles: &mut Consoles, listed: &Listed) -> Changed {
        let opened = open_in(self.dir.path(), consoles.missing(listed));
        consoles.follow(listed, opened)
    }
}

fn names(names: &[&str]) -> Listed {
    Listed::Names(names.iter().map(|n| n.to_string()).collect())
}

fn facts() -> Facts {
    Facts {
        version: "0.3.2".into(),
        processor: "x86-64",
        node: None,
        addresses: Vec::new(),
        step: Step::WaitingForSettings,
        step_for: Duration::from_secs(3),
        waits_for: None,
        fault: None,
        warning: None,
    }
}

/// The server that the owner could not read: `/dev/console` was a serial port that nobody had a cable at,
/// and the screen stayed dark. Every console in the kernel's list gets every line, whichever of them is
/// `/dev/console`, and the screen gets the page.
#[test]
fn every_console_gets_every_line_and_the_screen_gets_the_page() {
    for order in [["tty0", "ttyS0", "ttyAMA0"], ["ttyAMA0", "ttyS0", "tty0"]] {
        let mut dev = Dev::with(&order);
        let mut consoles = Consoles::none();
        let changed = dev.look(&mut consoles, &names(&order));
        assert_eq!(changed.warnings, Vec::<String>::new());
        consoles.line("azlin-init: one");
        consoles.page(&facts());
        consoles.line("azlin-init: two");
        for port in ["ttyS0", "ttyAMA0"] {
            assert_eq!(dev.read(port), "azlin-init: one\r\nazlin-init: two\r\n");
        }
        let screen = dev.read("tty0");
        for part in [
            "azlin-init: one\r\n",
            "not set up yet",
            "azlin-init: two\r\n",
        ] {
            assert!(screen.contains(part), "{part:?}: {screen:?}");
        }
    }
}

/// A port that takes no more text costs the others no line, and init one wait of 50 ms, not one for each
/// line. When it is read again, it gets the lines from then on.
#[test]
fn a_full_console_costs_the_others_no_line_and_no_time() {
    let mut dev = Dev::with(&["ttyS0", "ttyS1", "tty0"]);
    let mut consoles = Consoles::none();
    dev.look(&mut consoles, &names(&["ttyS0", "ttyS1", "tty0"]));
    let began = Instant::now();
    let mut waits = 0;
    for i in 0..2000 {
        let line = Instant::now();
        consoles.line(&format!("{i} {}", "x".repeat(200)));
        if line.elapsed() >= Duration::from_millis(40) {
            waits += 1;
        }
        // nobody reads ttyS0
        for port in ["ttyS1", "tty0"] {
            let got = dev.read(port);
            assert!(
                got.starts_with(&format!("{i} ")) && got.ends_with("x\r\n"),
                "{port}: {got}"
            );
        }
    }
    assert!(
        began.elapsed() < Duration::from_secs(20),
        "{:?}",
        began.elapsed()
    );
    // one, and room for a machine that is busy with other tests
    assert!((1..200).contains(&waits), "{waits} lines waited");
    let kept = dev.read("ttyS0");
    assert!(
        kept.len() > 4096 && !kept.contains("\n1999 "),
        "a full pipe took every line"
    );
    consoles.line("again");
    assert!(dev.read("ttyS0").ends_with("again\r\n"));
}

/// Without the kernel's list, init writes to `/dev/console` and to the screen, and says so once.
#[test]
fn without_the_kernels_list_the_console_and_the_screen_are_tried() {
    let mut dev = Dev::with(&["console", "tty0"]);
    let missing = listed(&dev.dir.path().join("no-such-file"));
    assert!(matches!(missing, Listed::Unknown(_)), "{missing:?}");
    let empty = dev.dir.path().join("active");
    std::fs::write(&empty, "\n").unwrap();
    assert!(matches!(listed(&empty), Listed::Unknown(_)));
    let mut consoles = Consoles::none();
    let changed = dev.look(&mut consoles, &missing);
    assert_eq!(changed.warnings.len(), 1, "{:?}", changed.warnings);
    assert!(
        changed.warnings[0].contains("does not say which consoles"),
        "{:?}",
        changed.warnings
    );
    assert!(
        dev.look(&mut consoles, &missing).warnings.is_empty(),
        "said twice"
    );
    consoles.line("a line");
    assert_eq!(dev.read("console"), "a line\r\n");
    assert_eq!(dev.read("tty0"), "a line\r\n");
}

/// The kernel's list as it is written, and the screen beside it: a boot menu that names a serial port only
/// does not leave the screen dark, and a server without a screen is no warning.
#[test]
fn the_screen_is_written_to_when_the_kernel_does_not_name_it() {
    let mut dev = Dev::with(&["ttyS0", "tty0"]);
    let active = dev.dir.path().join("active");
    std::fs::write(&active, "ttyS0\n").unwrap();
    let list = listed(&active);
    assert_eq!(list, names(&["ttyS0"]));
    let mut consoles = Consoles::none();
    dev.look(&mut consoles, &list);
    consoles.line("a line");
    assert_eq!(dev.read("tty0"), "a line\r\n");
    // another screen is named: `tty0` is the same one, and is not written to a second time
    assert_eq!(names(&["tty1", "ttyS0"]).wanted().len(), 2);

    let dev = Dev::with(&["ttyS0"]);
    let mut consoles = Consoles::none();
    let changed = dev.look(&mut consoles, &list);
    assert_eq!(changed.warnings, Vec::<String>::new());
}

/// A port that cannot be opened is said once and costs the others none of their lines. A port that comes
/// late is opened at the next look, one whose other end went away is opened again when it is back, and one
/// that the kernel has no more is given up.
#[test]
fn consoles_come_and_go() {
    let mut dev = Dev::with(&["ttyS0"]);
    let both = names(&["ttyS0", "ttyUSB0"]);
    let mut consoles = Consoles::none();
    let changed = dev.look(&mut consoles, &both);
    assert_eq!(changed.warnings.len(), 1, "{:?}", changed.warnings);
    assert!(
        changed.warnings[0].contains("ttyUSB0"),
        "{:?}",
        changed.warnings
    );
    assert!(
        dev.look(&mut consoles, &both).warnings.is_empty(),
        "said twice"
    );
    consoles.line("one");
    assert_eq!(dev.read("ttyS0"), "one\r\n");

    dev.add("ttyUSB0");
    dev.look(&mut consoles, &both);
    consoles.line("two");
    assert_eq!(dev.read("ttyUSB0"), "two\r\n");

    // the adapter is pulled out, and put back in
    dev.readers.remove("ttyUSB0");
    std::fs::remove_file(dev.dir.path().join("ttyUSB0")).unwrap();
    consoles.line("three");
    assert_eq!(
        consoles.missing(&both),
        vec!["ttyUSB0".to_string(), "tty0".to_string()]
    );
    dev.add("ttyUSB0");
    let changed = dev.look(&mut consoles, &both);
    assert_eq!(changed.closed.len(), 1, "the broken one is given up");
    consoles.line("four");
    assert_eq!(dev.read("ttyUSB0"), "four\r\n");
    assert_eq!(dev.read("ttyS0"), "two\r\nthree\r\nfour\r\n");

    let changed = dev.look(&mut consoles, &names(&["ttyS0"]));
    assert_eq!(changed.closed.len(), 1);
    consoles.line("five");
    assert_eq!(dev.read("ttyUSB0"), "");
}

/// What a child prints cannot command a terminal: a line with the name of a file that somebody chose does
/// not clear the screen or change the title of the window that the console is open in.
#[test]
fn a_line_cannot_command_the_terminal() {
    let mut dev = Dev::with(&["ttyS0"]);
    let mut consoles = Consoles::none();
    dev.look(&mut consoles, &names(&["ttyS0"]));
    consoles.line("GET /a\x1b[2J\x07b\r\nc");
    assert_eq!(dev.read("ttyS0"), "GET /a [2J b  c\r\n");
}
