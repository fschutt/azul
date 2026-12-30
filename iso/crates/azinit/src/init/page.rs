//! The page at the top of a server's screen. Somebody who stands in front of the server, or opens its
//! provider's web console, reads there what the server is, which step of its start it is at, what it
//! waits for and what they can do. init's own lines scroll below the page.
//!
//! ```text
//!  Azlin Storage 0.3.2 (x86-64)
//!  Name:     not set up yet
//!  Address:  no address yet, trying
//!  Now:      waiting for its settings, for 1 min 35 s
//!  Needs:    a file with its settings, on one of its disks or from the provider
//!  To do:    Set this server up in AzCtl on your computer. It looks for its settings again
//!            and again and needs no restart.
//! --------------------------------------------------------------------------------
//! azlin-init: dhcp: eth0: no answer
//! ```
//!
//! This file makes the page out of [`Facts`] and turns it into what a terminal is sent. It opens no
//! file and asks nobody, so its tests run without a server: `screen.rs` collects the facts once a
//! second, and `consoles.rs` writes the page to the screens.
//!
//! The page carries no key, no join code and no customer's data: its fixed sentences are the ones
//! below, and the free texts in it (a fault, a warning) have been through the log's scrubber.

use std::net::IpAddr;
use std::time::Duration;

/// The rows of the page, with the line that ends it. A PC's text screen has 25 rows, so eleven are
/// left there for init's lines.
pub const HEIGHT: usize = 14;
/// The rows that stay free for init's lines on a screen that is too small for the whole page.
const LINES_BELOW: usize = 5;
/// The first column of the texts: behind `Address:`, the longest name of a row.
const INDENT: usize = 11;

/// Where the start of this server is, as the page says it. `status.rs` finds it from the boot's phase
/// and from what became of node.toml.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The first moments: the watchdog, the kernel's settings, the first look for node.toml.
    Starting,
    /// No node.toml yet. It is looked for on every disk and at the provider's metadata service.
    WaitingForSettings,
    /// There is a node.toml, and it cannot be read: a line of it is wrong. The storage service does
    /// not start with it.
    SettingsUnreadable,
    /// node.toml is read, and the network is set up from it.
    Network,
    /// The disks are looked at, the clock is set and the firewall is put in place.
    DisksAndClock,
    /// The storage service was started and has not answered yet.
    StorageStarting,
    /// The storage service answers.
    Running,
    /// The storage service has answered in this boot and does not answer now.
    NotAnswering,
    /// The server was started from the ISO. It is no node, and stores nothing.
    FromIso(FromIso),
    /// A shutdown, a restart or the change to a new release.
    Stopping,
}

/// What a server does that was started from the ISO (`installer.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FromIso {
    /// AzCtl on the owner's computer sets it up from here.
    WaitsForAzCtl,
    /// The ISO is the one of the release, without the settings of a server, and no disk has a node.
    NoSettings,
    /// There is a node on a disk, and the ISO does not start it: it is older than it may be, or there are
    /// several.
    DiskNotStarted,
    /// The ISO has settings, and the server cannot take the orders of AzCtl with them.
    TakesNoOrders,
}

/// A warning of init, and how long ago it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub text: String,
    pub ago: Duration,
}

/// What the page says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The release that runs, like `0.3.2`.
    pub version: String,
    /// The processor the image is for, like `x86-64`.
    pub processor: &'static str,
    /// The server's number in its cluster. None until node.toml was read.
    pub node: Option<u64>,
    /// The addresses the kernel has on the network's interfaces now.
    pub addresses: Vec<IpAddr>,
    pub step: Step,
    /// How long the start has been at `step`.
    pub step_for: Duration,
    /// What the storage service's start waits for, in the words of `start.rs`.
    pub waits_for: Option<String>,
    /// A crash of this server that the start has found the record of. It stays until the next boot.
    pub fault: Option<String>,
    /// init's newest warning.
    pub warning: Option<Warning>,
}

/// How a row is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// The first row: dark letters on a light bar, over the whole width.
    Title,
    Plain,
    /// A fault: bright letters.
    Fault,
}

/// One row of the page: text of at most the screen's width, in plain ASCII.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub text: String,
    pub look: Look,
}

impl Row {
    fn plain(text: impl Into<String>) -> Row {
        Row {
            text: text.into(),
            look: Look::Plain,
        }
    }
}

/// `d` for a person: `35 s`, `3 min 20 s`, `2 h 5 min`, `3 days 2 h`.
pub fn duration(d: Duration) -> String {
    let s = d.as_secs();
    let (min, h, days) = (s / 60, s / 3600, s / 86_400);
    match (days, h, min) {
        (0, 0, 0) => format!("{s} s"),
        (0, 0, _) => format!("{min} min {} s", s % 60),
        (0, _, _) => format!("{h} h {} min", min % 60),
        (1, _, _) => format!("1 day {} h", h % 24),
        (_, _, _) => format!("{days} days {} h", h % 24),
    }
}

/// `text` as every screen can show it: ASCII, without line breaks and without the characters that a
/// terminal takes as a command.
fn ascii(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            ' '..='~' => c,
            c if c.is_whitespace() || c.is_control() => ' ',
            _ => '?',
        })
        .collect()
}

/// `text` in rows of at most `width` characters, cut between words; a word that is longer than a row
/// is cut where the row ends. With more than `most` rows, the last one ends in `...`.
fn wrapped(text: &str, width: usize, most: usize) -> Vec<String> {
    let width = width.max(8);
    let mut rows: Vec<String> = Vec::new();
    let mut row = String::new();
    for word in ascii(text).split_whitespace() {
        let mut word = word;
        if !row.is_empty() && row.len() + 1 + word.len() > width {
            rows.push(std::mem::take(&mut row));
        }
        // ASCII only, so a byte is a character and any place is a place to cut
        while let (true, Some((head, tail))) = (word.len() > width, word.split_at_checked(width)) {
            rows.push(head.to_string());
            word = tail;
        }
        if !row.is_empty() {
            row.push(' ');
        }
        row.push_str(word);
    }
    if !row.is_empty() {
        rows.push(row);
    }
    if rows.len() > most {
        rows.truncate(most);
        if let Some(last) = rows.last_mut() {
            last.truncate(width.saturating_sub(4));
            last.push_str(" ...");
        }
    }
    rows
}

/// The rows of one entry: its name in front of the first, the others under the text.
fn entry(name: &str, text: &str, look: Look, width: usize, most: usize) -> Vec<Row> {
    wrapped(text, width.saturating_sub(INDENT), most)
        .into_iter()
        .enumerate()
        .map(|(i, text)| {
            let name = if i == 0 { name } else { "" };
            Row {
                text: format!(" {name:<w$}{text}", w = INDENT - 1),
                look,
            }
        })
        .collect()
}

impl Facts {
    fn address(&self) -> String {
        if !self.addresses.is_empty() {
            let all: Vec<String> = self.addresses.iter().map(IpAddr::to_string).collect();
            return all.join(", ");
        }
        match self.step {
            Step::Starting
            | Step::FromIso(
                FromIso::NoSettings | FromIso::DiskNotStarted | FromIso::TakesNoOrders,
            )
            | Step::Stopping => "no address".to_string(),
            Step::WaitingForSettings
            | Step::FromIso(FromIso::WaitsForAzCtl)
            | Step::SettingsUnreadable
            | Step::Network
            | Step::DisksAndClock
            | Step::StorageStarting
            | Step::Running
            | Step::NotAnswering => "no address yet, trying".to_string(),
        }
    }

    /// The step in words, without how long it has taken.
    fn now(&self) -> &'static str {
        match self.step {
            Step::Starting => "starting",
            Step::WaitingForSettings => "waiting for its settings",
            Step::SettingsUnreadable => "its settings cannot be read",
            Step::Network => "setting up the network",
            Step::DisksAndClock => "looking at the disks, the clock and the firewall",
            Step::StorageStarting => "starting the storage service",
            Step::Running => "the storage service is running",
            Step::NotAnswering => "the storage service does not answer",
            Step::FromIso(FromIso::WaitsForAzCtl) => "started from the ISO, ready to be set up",
            Step::FromIso(FromIso::NoSettings) => "started from an ISO without settings",
            Step::FromIso(FromIso::DiskNotStarted) => "started from the ISO, not from its disk",
            Step::FromIso(FromIso::TakesNoOrders) => {
                "started from the ISO, and AzCtl cannot reach it"
            }
            Step::Stopping => "stopping",
        }
    }

    /// What the step needs to go on; none when it needs no more than time.
    fn needs(&self) -> Option<String> {
        match self.step {
            Step::WaitingForSettings => Some(
                "a file with its settings, on one of its disks or from the provider".to_string(),
            ),
            Step::SettingsUnreadable => Some("a file with its settings that is right".to_string()),
            Step::Network if self.addresses.is_empty() => {
                Some("an address in this network".to_string())
            }
            Step::DisksAndClock
            | Step::FromIso(FromIso::DiskNotStarted | FromIso::TakesNoOrders) => {
                self.waits_for.clone()
            }
            Step::StorageStarting | Step::NotAnswering => {
                Some("the storage service's answer".to_string())
            }
            Step::FromIso(FromIso::NoSettings) => {
                Some("the ISO that AzCtl makes for this server".to_string())
            }
            Step::FromIso(FromIso::WaitsForAzCtl)
            | Step::Starting
            | Step::Network
            | Step::Running
            | Step::Stopping => None,
        }
    }

    /// What the person in front of the screen can do.
    fn to_do(&self) -> String {
        const CABLE: &str =
            "Check the network cable, and that this network gives out addresses (DHCP).";
        match (self.step, self.addresses.is_empty()) {
            (Step::Starting, _) => "Please wait: this takes less than a minute.".to_string(),
            (Step::WaitingForSettings, no_address) => {
                let set_up = "Set this server up in AzCtl on your computer. It looks for its settings again and again and needs no restart.";
                if no_address {
                    format!("{set_up} {CABLE}")
                } else {
                    set_up.to_string()
                }
            }
            (Step::SettingsUnreadable, _) => {
                "Write the settings again with AzCtl on your computer, then restart this server."
                    .to_string()
            }
            (Step::Network, true) => {
                format!("{CABLE} An address of its own is in its settings: check it in AzCtl.")
            }
            (Step::Network, false) => "Please wait.".to_string(),
            (Step::DisksAndClock | Step::StorageStarting, _) => {
                "Please wait. If this takes more than 10 minutes, look at this server's log in AzCtl on your computer."
                    .to_string()
            }
            (Step::Running, _) => {
                "AzCtl on your computer shows how this server is doing.".to_string()
            }
            (Step::NotAnswering, _) => {
                "It is started again by itself. If this takes more than 10 minutes, look at this server's log in AzCtl on your computer."
                    .to_string()
            }
            (Step::FromIso(FromIso::WaitsForAzCtl), false) => {
                "Go on in AzCtl on your computer.".to_string()
            }
            (Step::FromIso(FromIso::WaitsForAzCtl), true) => {
                format!("{CABLE} An address of its own is in the ISO: check it in AzCtl.")
            }
            (Step::FromIso(FromIso::NoSettings), _) => {
                "Make the ISO for this server in AzCtl on your computer, and start the server from that one."
                    .to_string()
            }
            (Step::FromIso(FromIso::TakesNoOrders), _) => {
                "Make a new ISO for this server in AzCtl on your computer, and start the server from that one."
                    .to_string()
            }
            (Step::FromIso(FromIso::DiskNotStarted), _) => {
                "Take the ISO out of the drive, then restart this server.".to_string()
            }
            (Step::Stopping, _) => {
                "Please leave the power on: it turns off or starts again by itself.".to_string()
            }
        }
    }

    /// The page for a screen of `width` columns: [`HEIGHT`] rows, the last one a line.
    pub fn rows(&self, width: usize) -> Vec<Row> {
        let title = format!(" Azlin Storage {} ({})", self.version, self.processor);
        let mut rows = vec![Row {
            text: format!("{:<width$}", ascii(&title)),
            look: Look::Title,
        }];
        let name = match self.node {
            Some(id) => format!("n{id}"),
            None => "not set up yet".to_string(),
        };
        rows.extend(entry("Name:", &name, Look::Plain, width, 1));
        rows.extend(entry("Address:", &self.address(), Look::Plain, width, 2));
        let now = format!("{}, for {}", self.now(), duration(self.step_for));
        rows.extend(entry("Now:", &now, Look::Plain, width, 1));
        if let Some(needs) = self.needs() {
            let label = match self.step {
                // here it is the reason why it does not go on
                Step::FromIso(FromIso::DiskNotStarted | FromIso::TakesNoOrders) => "Reason:",
                _ => "Needs:",
            };
            rows.extend(entry(label, &needs, Look::Plain, width, 2));
        }
        rows.extend(entry("To do:", &self.to_do(), Look::Plain, width, 3));
        if let Some(fault) = &self.fault {
            rows.extend(entry("Fault:", fault, Look::Fault, width, 2));
        }
        if let Some(w) = &self.warning {
            let text = format!("({} ago) {}", duration(w.ago), w.text);
            rows.extend(entry("Warning:", &text, Look::Plain, width, 2));
        }
        rows.truncate(HEIGHT - 1);
        rows.resize(HEIGHT - 1, Row::plain(""));
        rows.push(Row::plain("-".repeat(width)));
        for row in &mut rows {
            row.text.truncate(width);
        }
        rows
    }
}

/// How many letters a screen has room for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub rows: u16,
    pub cols: u16,
}

impl Size {
    /// A PC's text screen, and what a screen counts as that does not say its size.
    pub const PC: Size = Size { rows: 25, cols: 80 };
}

/// Draws the page on one screen. It remembers what the screen shows, so a page that is the same but for
/// its seconds costs one row and not the whole screen.
#[derive(Debug, Default)]
pub struct Painter {
    /// The size the page was drawn for. None: the screen has no page yet.
    drawn_for: Option<Size>,
    /// The rows on the screen.
    shown: Vec<Row>,
}

impl Painter {
    /// The screen may show anything now: the next page is drawn whole.
    pub fn forget(&mut self) {
        *self = Painter::default();
    }

    /// What a screen of `size` is sent so that it shows the page of `facts` afterwards; empty when it
    /// shows it already. These are the commands of every terminal since the VT100:
    ///
    /// - `ESC [ 15 ; 25 r`: only the rows 15 to 25 scroll, so init's lines never push the page away.
    /// - `ESC 7`, `ESC 8`: keep the cursor's place, and go back to it. init's next line goes on where
    ///   the last one ended.
    /// - `ESC [ 3 ; 1 H`: go to row 3. `ESC [ 2 K`: clear it.
    pub fn paint(&mut self, facts: &Facts, size: Size) -> String {
        let mut page = facts.rows(usize::from(size.cols));
        page.truncate(usize::from(size.rows).saturating_sub(LINES_BELOW));
        let mut out = String::new();
        if page.is_empty() {
            return out;
        }
        if self.drawn_for != Some(size) {
            self.drawn_for = Some(size);
            self.shown.clear();
            // the letters as usual, no cursor, the lines below the page, the cursor in the last row
            let (first, last) = (page.len() + 1, size.rows);
            out.push_str(&format!(
                "\x1b[0m\x1b[?25l\x1b[{first};{last}r\x1b[{last};1H"
            ));
        }
        let mut changed = String::new();
        for (i, row) in page.iter().enumerate() {
            if self.shown.get(i) == Some(row) {
                continue;
            }
            let look = match row.look {
                Look::Title => "\x1b[7m",
                Look::Plain => "",
                Look::Fault => "\x1b[1m",
            };
            changed.push_str(&format!(
                "\x1b[{};1H\x1b[2K{look}{}\x1b[0m",
                i + 1,
                row.text
            ));
        }
        if !changed.is_empty() {
            out.push_str("\x1b7");
            out.push_str(&changed);
            out.push_str("\x1b8");
        }
        self.shown = page;
        out
    }
}

#[cfg(test)]
#[path = "page_test.rs"]
mod tests;
