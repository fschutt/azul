//! The keys that are pressed on the server. A character goes as itself (a Unicode key event), so the layout of the keyboard there is of no matter: `\` is
//! `\` on a German server too. Only the keys that stand for no character go by their place on the keyboard.

use std::time::Duration;

use ironrdp_pdu::input::fast_path::{FastPathInputEvent, KeyboardFlags, SynchronizeFlags};

/// Keys that go out together, and how long to wait before them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Press {
    pub(crate) after: Duration,
    pub(crate) keys: Vec<FastPathInputEvent>,
}

/// So many characters go out at once. The server puts keys into a queue; a pause between the parts keeps it short.
const TOGETHER: usize = 16;
const PAUSE: Duration = Duration::from_millis(80);

/// A key by its place on the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Escape,
    Backspace,
    Enter,
    R,
    Left,
    Windows,
}

impl Key {
    /// The number of the place and whether it is one of the keys that came later than the first PC keyboard.
    fn place(self) -> (u8, KeyboardFlags) {
        match self {
            Key::Escape => (0x01, KeyboardFlags::empty()),
            Key::Backspace => (0x0e, KeyboardFlags::empty()),
            Key::R => (0x13, KeyboardFlags::empty()),
            Key::Enter => (0x1c, KeyboardFlags::empty()),
            Key::Left => (0x4b, KeyboardFlags::EXTENDED),
            Key::Windows => (0x5b, KeyboardFlags::EXTENDED),
        }
    }

    fn down(self) -> FastPathInputEvent {
        let (place, flags) = self.place();
        FastPathInputEvent::KeyboardEvent(flags, place)
    }

    fn up(self) -> FastPathInputEvent {
        let (place, flags) = self.place();
        FastPathInputEvent::KeyboardEvent(flags | KeyboardFlags::RELEASE, place)
    }

    fn press(self) -> [FastPathInputEvent; 2] {
        [self.down(), self.up()]
    }
}

fn after(milliseconds: u64, keys: impl IntoIterator<Item = FastPathInputEvent>) -> Press {
    Press { after: Duration::from_millis(milliseconds), keys: keys.into_iter().collect() }
}

fn text(line: &str) -> Vec<Press> {
    let units: Vec<u16> = line.encode_utf16().collect();
    let part = |units: &[u16]| Press {
        after: PAUSE,
        keys: units.iter().flat_map(|unit| [FastPathInputEvent::UnicodeKeyboardEvent(KeyboardFlags::empty(), *unit), FastPathInputEvent::UnicodeKeyboardEvent(KeyboardFlags::RELEASE, *unit)]).collect(),
    };
    units.chunks(TOGETHER).map(part).collect()
}

/// Opens "Run" with Windows+R and types the line there.
pub(crate) fn run_box(line: &str) -> Vec<Press> {
    let mut all = vec![
        // says that no lock key is on and no key is held down
        after(0, [FastPathInputEvent::SyncEvent(SynchronizeFlags::empty())]),
        // closes a menu that a key of an earlier try has opened
        after(100, Key::Escape.press()),
        after(300, [Key::Windows.down(), Key::R.down(), Key::R.up(), Key::Windows.up()]),
        // On a server without a desktop there is no "Run", and a console got an `r`: this takes it away again. "Run" itself loses the line it
        // remembers from the last time, which is replaced anyway.
        after(2500, Key::Backspace.press()),
    ];
    all.extend(text(line));
    all.push(after(300, Key::Enter.press()));
    all
}

/// Types the line into a console. A server without a desktop shows its menu (`SConfig`) after the sign-in since Windows Server 2022; `15` leaves it to
/// PowerShell. An older one shows a command line, which says that it knows no `15`.
pub(crate) fn console(line: &str) -> Vec<Press> {
    let mut all = vec![after(0, Key::Escape.press())];
    all.extend(text("15"));
    all.push(after(200, Key::Enter.press()));
    // PowerShell takes a few seconds to start
    all.push(after(6000, Key::Enter.press()));
    all.extend(text(line));
    all.push(after(300, Key::Enter.press()));
    all
}

/// Says yes to the question whether the script may have the rights of the administrator. "No" is chosen when it opens, and "Yes" is on its left in every
/// language. The screen turns dark first and the question comes a moment later, on a slow server perhaps after the first keys: they are pressed once more.
/// The second time is left out when the script has the rights by then.
pub(crate) fn consent() -> Vec<Press> {
    [3_000, 15_000].into_iter().flat_map(|pause| [after(pause, Key::Left.press()), after(300, Key::Enter.press())]).collect()
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod keys_test;
