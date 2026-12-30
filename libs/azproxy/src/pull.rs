//! The pull of the control link: how the owner reaches a proxy that has no ssh open.
//!
//! The owner publishes a bundle of signed records ([`crate::records`]) at a public link, the same kind of link a page
//! has. The proxy asks it every `poll-seconds` with the ETag of the last bundle it took (an answer 304 costs one small
//! request), reads a new bundle into `control/download.part` with the same fetch code as the page link, and hands it to
//! [`control::apply`]. Every check of a record is made there: the signature, the proxy, the counter, the date. The link
//! is not trusted at all: whoever can write at it can only offer records that the owner key must have signed.
//!
//! The files, in `<root>/control/`:
//!
//! * `link.txt`: the link (`azproxy control-link`). A link has no `#pk`: the key a record is taken from is the owner key
//!   the proxy was given (`azproxy trust`, or `install`).
//! * `pull.txt`: the last look: when, how it went, the ETag of the bundle that was taken, one sentence. `azproxy status`
//!   prints it.
//!
//! What a look does with the answers:
//!
//! | answer | what it is |
//! |---|---|
//! | 304 | nothing new; the state of the last look stays |
//! | a bundle | every record is checked and applied or refused; a record that was applied before is no error (a bundle that is made again holds the records of before); the ETag is kept, so a bundle is read once |
//! | too big, no trusted owner key, damaged files | the sentence says what to do; a bundle that is refused as a whole is not asked for again until it changes, except when there is no owner key yet (a key that comes later must take it) |
//! | 404, 410 | the link is gone; the proxy keeps what it applied, and the status says so |
//! | cannot be reached, 5xx, 429 | down: the wait doubles up to `backoff-seconds` |
//!
//! New settings are read when the proxy starts. A bundle that changes them ends the running proxy with status 75, so that
//! the service manager starts it again (the unit has `Restart=on-failure`, after a second). A page that is served is
//! never touched by a refused bundle.
//!
//! What is not here yet: records sealed to the key of the proxy (a bundle at a public link shows its settings), and a
//! signed status that goes back to the owner.

use std::{
    fs,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azul_storage::Transport;

use crate::{
    clock::Clock,
    control,
    fetch::{Fetched, LinkFetch},
    limits::Limits,
    link::{self, PublicLink},
    records::MAX_BUNDLE_BYTES,
    store::{rooms, Store},
    strict::Lines,
};

/// The first line of `control/link.txt`.
pub const LINK_HEADER: &str = "azproxy-control-link 1";
/// The first line of `control/pull.txt`.
pub const PULL_HEADER: &str = "azproxy-pull 1";

fn link_file(store: &Store) -> std::path::PathBuf {
    control::dir(store).join("link.txt")
}

fn pull_file(store: &Store) -> std::path::PathBuf {
    control::dir(store).join("pull.txt")
}

/// The control link the proxy follows, when there is one.
///
/// # Errors
///
/// A config failure (78) for a file that is damaged.
pub fn read_link(store: &Store) -> Result<Option<PublicLink>, Failure> {
    let file = link_file(store);
    if !file.is_file() {
        return Ok(None);
    }
    let text = Store::read_text(&file)?;
    let mut lines = Lines::new("the control link file", &text, LINK_HEADER)?;
    let endpoint = lines.line("link")?;
    lines.end()?;
    PublicLink::parse_endpoint(endpoint).map(Some).map_err(|why| Failure::config("control-link", format!("{}: {why}", file.display())))
}

/// Reads a control link as the person gives it.
///
/// # Errors
///
/// A usage failure (64) for a link that is none, or that has a `#pk` (a control link has none: the owner key is the one the
/// proxy was given).
pub fn check_link(text: &str) -> Result<PublicLink, Failure> {
    let (found, publisher) = link::parse(text).map_err(|why| Failure::usage(format!("control-link: {why}")))?;
    if publisher.is_some() {
        return Err(Failure::usage("control-link: a control link has no #pk. The proxy takes records signed by the owner key it was given (azproxy trust, or install)"));
    }
    Ok(found)
}

/// Makes `text` the control link of the proxy. The ETag of the old link is dropped: it is another file.
///
/// # Errors
///
/// As [`check_link`], and an IO failure (74).
pub fn set_link(store: &Store, text: &str) -> Result<PublicLink, Failure> {
    let found = check_link(text)?;
    perm::make_private_dir(&control::dir(store))?;
    perm::write_file(&link_file(store), format!("{LINK_HEADER}\nlink {}\n", found.endpoint()).as_bytes(), 0o600, true)?;
    Pull { checked: 0, state: PullState::New, etag: None, note: "the link was just set".to_string() }.save(store)?;
    Ok(found)
}

/// Takes the control link away: the proxy takes records no more from a link. A bundle that was applied stays applied.
///
/// # Errors
///
/// An IO failure (74).
pub fn clear_link(store: &Store) -> Result<bool, Failure> {
    let file = link_file(store);
    if !file.is_file() {
        return Ok(false);
    }
    fs::remove_file(&file).map_err(|error| Failure::io(&file.display().to_string(), &error))?;
    let _ = fs::remove_file(pull_file(store));
    Ok(true)
}

/// How the last look went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullState {
    /// The link was set and not looked at yet.
    New,
    /// The bundle was taken, or there was nothing new.
    Ok,
    /// A record or the bundle was refused (the note says why).
    Refused,
    /// The link could not be reached, or the disk failed.
    Down,
    /// The link answered 404 or 410.
    Gone,
}

impl PullState {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            PullState::New => "new",
            PullState::Ok => "ok",
            PullState::Refused => "refused",
            PullState::Down => "down",
            PullState::Gone => "gone",
        }
    }

    fn from_word(word: &str) -> Option<PullState> {
        [PullState::New, PullState::Ok, PullState::Refused, PullState::Down, PullState::Gone].into_iter().find(|state| state.word() == word)
    }
}

/// The result of the last look at the control link, with the ETag of the bundle that was taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pull {
    /// When, in seconds since 1970; 0 before the first look.
    pub checked: u64,
    pub state: PullState,
    pub etag: Option<String>,
    pub note: String,
}

impl Pull {
    #[must_use]
    pub fn to_text(&self) -> String {
        let note: String = self.note.chars().map(|c| if c.is_control() { ' ' } else { c }).take(500).collect();
        let etag: String = self.etag.as_deref().unwrap_or("-").chars().filter(|c| !c.is_control() && !c.is_whitespace()).collect();
        format!("{PULL_HEADER}\nchecked {}\nstate {}\netag {}\nnote {}\n", self.checked, self.state.word(), if etag.is_empty() { "-" } else { &etag }, if note.is_empty() { "-" } else { &note })
    }

    /// # Errors
    ///
    /// A config failure (78) for a file that is not a pull file.
    pub fn parse(text: &str) -> Result<Pull, Failure> {
        let mut lines = Lines::new("the pull file", text, PULL_HEADER)?;
        let bad = || Failure::config("file-line", "the pull file has a value that is not what its line holds");
        let checked = lines.line("checked")?.parse().map_err(|_| bad())?;
        let state = PullState::from_word(lines.line("state")?).ok_or_else(bad)?;
        let etag = match lines.line("etag")? {
            "-" => None,
            text if text.len() <= crate::fetch::ETAG_MAX => Some(text.to_string()),
            _ => return Err(bad()),
        };
        let note = match lines.line("note")? {
            "-" => String::new(),
            note => note.to_string(),
        };
        lines.end()?;
        Ok(Pull { checked, state, etag, note })
    }

    /// Writes the file (mode 0600).
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save(&self, store: &Store) -> Result<(), Failure> {
        perm::make_private_dir(&control::dir(store))?;
        perm::write_file(&pull_file(store), self.to_text().as_bytes(), 0o600, true)
    }

    /// Reads the file; `None` before the first look.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a damaged file.
    pub fn load(store: &Store) -> Result<Option<Pull>, Failure> {
        let file = pull_file(store);
        if !file.is_file() {
            return Ok(None);
        }
        Pull::parse(&Store::read_text(&file)?).map(Some)
    }
}

/// The lines of `azproxy status` for the control plane: the owner key, the link, the last look.
#[must_use]
pub fn describe(store: &Store, now: u64) -> Vec<String> {
    let mut lines = Vec::new();
    let owner = control::has_owner(store);
    let link = match read_link(store) {
        Ok(link) => link,
        Err(failure) => {
            lines.push(format!("control       the link file is damaged: {}", failure.message));
            None
        }
    };
    match (&link, owner) {
        (None, false) => lines.push("control       no owner key and no link: records are taken from nobody (azproxy trust KEYFILE)".to_string()),
        (None, true) => lines.push("control       takes records from the owner key it was given; no control link (azproxy control-link LINK)".to_string()),
        (Some(link), false) => lines.push(format!("control       follows {}, and has no owner key: nothing is taken (azproxy trust KEYFILE)", link.endpoint())),
        (Some(link), true) => {
            let pull = Pull::load(store).ok().flatten();
            let looked = match &pull {
                Some(pull) if pull.checked > 0 => format!("{}, looked {} s ago: {}", pull.state.word(), now.saturating_sub(pull.checked), pull.note),
                _ => "not looked at yet".to_string(),
            };
            lines.push(format!("control       follows {}: {looked}", link.endpoint()));
        }
    }
    lines
}

/// What a look did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Looked {
    pub pull: Pull,
    /// One line for each record that was applied or refused, for the log.
    pub lines: Vec<String>,
    /// New settings were written: the proxy must start again to read them.
    pub restart: bool,
}

/// Everything a look needs.
pub struct Puller<'a> {
    pub store: &'a Store,
    pub limits: &'a Limits,
    /// How a public link is asked (the same one the page links use).
    pub transport: &'a dyn Transport,
}

impl Puller<'_> {
    fn looked(&self, pull: Pull, lines: Vec<String>, restart: bool) -> Looked {
        // A file that cannot be written is not a reason to stop: the look is still the answer, and the next one writes again.
        let _ = pull.save(self.store);
        Looked { pull, lines, restart }
    }

    fn down(&self, now: u64, note: String, etag: Option<String>) -> Looked {
        self.looked(Pull { checked: now, state: PullState::Down, etag, note }, Vec::new(), false)
    }

    /// One look. `None` when the proxy has no control link.
    #[must_use]
    pub fn look(&self, now: u64) -> Option<Looked> {
        let link = match read_link(self.store) {
            Ok(Some(link)) => link,
            Ok(None) => return None,
            Err(failure) => return Some(self.down(now, failure.message, None)),
        };
        let before = Pull::load(self.store).ok().flatten();
        let known = before.as_ref().and_then(|pull| pull.etag.clone());
        let mut limits = self.limits.clone();
        limits.sdt.container_bytes = MAX_BUNDLE_BYTES as u64;
        if let Err(failure) = perm::make_private_dir(&control::dir(self.store)) {
            return Some(self.down(now, failure.message, known));
        }
        let part = control::dir(self.store).join("download.part");
        let fetched = LinkFetch { transport: self.transport, link: &link, limits: &limits }.fetch(known.as_deref(), &part);
        let looked = match fetched {
            Ok(Fetched::NotModified) => {
                let (state, note) = match &before {
                    Some(pull) if matches!(pull.state, PullState::Ok | PullState::Refused) => (pull.state, pull.note.clone()),
                    _ => (PullState::Ok, "no change since the last bundle".to_string()),
                };
                self.looked(Pull { checked: now, state, etag: known, note }, Vec::new(), false)
            }
            Ok(Fetched::Gone(code, text)) => {
                let said = if text.is_empty() { String::new() } else { format!(" The server says: \"{text}\".") };
                self.looked(Pull { checked: now, state: PullState::Gone, etag: known, note: format!("the control link answered {code}: nothing new can come from it.{said}") }, Vec::new(), false)
            }
            Ok(Fetched::Changed) => self.down(now, "the bundle changed while it was read; looking again at the next look".to_string(), known),
            Ok(Fetched::TooBig { etag, size }) => self.looked(Pull { checked: now, state: PullState::Refused, etag: Some(etag), note: format!("the bundle is {size} bytes and the most is {MAX_BUNDLE_BYTES}") }, Vec::new(), false),
            Ok(Fetched::Downloaded { etag, size }) => self.take(now, &part, etag, size, known),
            Err(failure) => self.down(now, failure.message, known),
        };
        let _ = fs::remove_file(&part);
        Some(looked)
    }

    /// Applies the bundle that was downloaded.
    fn take(&self, now: u64, part: &std::path::Path, etag: String, size: u64, known: Option<String>) -> Looked {
        // The orders are for the network of now. In a folder that the server went out of they would be lost, and their numbers would be used up.
        let _stays = match rooms::stays_in(self.store) {
            Ok(stays) => stays,
            Err(failure) => return self.down(now, failure.message, known),
        };
        match control::read_bundle(part).and_then(|text| control::apply_with(self.store, &text, now, self.limits.record_days)) {
            Ok(report) => {
                let refused = report.refused - report.replayed;
                let mut note = format!("a bundle of {size} bytes: {} applied", report.applied);
                if report.replayed > 0 {
                    note.push_str(&format!(", {} already applied", report.replayed));
                }
                note.push_str(&format!(", {refused} refused"));
                let state = if refused == 0 { PullState::Ok } else { PullState::Refused };
                // A record for a site that is not here yet waits: the same bundle is taken again at the next look.
                let kept = if report.waiting > 0 { known } else { Some(etag) };
                self.looked(Pull { checked: now, state, etag: kept, note }, report.lines, report.restart)
            }
            // Nobody is trusted yet: the same bundle must be taken when a key comes, so its ETag is not kept.
            Err(failure) if failure.code == "no-owner-control-key" => self.looked(Pull { checked: now, state: PullState::Refused, etag: known, note: failure.message }, Vec::new(), false),
            Err(failure) if failure.exit == exit::REFUSED => self.looked(Pull { checked: now, state: PullState::Refused, etag: Some(etag), note: failure.message }, Vec::new(), false),
            Err(failure) => self.down(now, failure.message, known),
        }
    }

    /// Looks until `stop` is set: `poll-seconds` apart, longer while the link cannot be reached, and every second while
    /// there is no link (one that is set while the proxy runs is taken at once). Says on `log` each record that was applied
    /// or refused, and what a look found when it changes. Sets `restart` and returns when new settings were written.
    pub fn run(&self, clock: &Clock, stop: &AtomicBool, restart: &AtomicBool, log: &mut dyn FnMut(&str)) {
        let mut last: Option<(PullState, String)> = None;
        let mut failures = 0u32;
        let mut round = 0u64;
        while !stop.load(Ordering::SeqCst) {
            round = round.wrapping_add(1);
            let wait = match self.look(clock()) {
                None => 1,
                Some(looked) => {
                    for line in &looked.lines {
                        log(line);
                    }
                    let now = (looked.pull.state, looked.pull.note.clone());
                    if last.as_ref() != Some(&now) {
                        log(&format!("{}: {}", now.0.word(), now.1));
                        last = Some(now);
                    }
                    if looked.restart {
                        log("the settings changed: the proxy ends now, and the service manager starts it again with them");
                        restart.store(true, Ordering::SeqCst);
                        return;
                    }
                    failures = if looked.pull.state == PullState::Down { failures.saturating_add(1) } else { 0 };
                    self.limits.wait_spread(failures, crate::limits::seed_of(self.store.root(), round))
                }
            };
            for _ in 0..wait.saturating_mul(10) {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

#[cfg(feature = "install")]
pub use remote_link::link_remote;

#[cfg(feature = "install")]
pub(crate) mod remote_link {
    use std::io::Write;

    use azdrive_cli::tools::exit::{self, Failure};
    use azworkspace_core::{
        ssh::{SshTransport, Target},
        stalwart_plan::sh_quote,
    };

    use crate::{
        home::{split_login, Home},
        remote::{pick, trust_host, Remote, SCRIPT_SECONDS},
        unit::Instance,
    };

    /// The script that sets (or, with no link, takes away) the control link of the proxy of the instance `instance`, as the
    /// user the proxy runs as. The running proxy takes the new link within a second.
    #[must_use]
    pub fn link_script(instance: &Instance, link: Option<&str>) -> String {
        let what = link.map_or_else(|| "--remove".to_string(), sh_quote);
        format!(
            "set -eu\n{as_line}\
             ROOT={root}\nBIN={binary}\n\
             if [ ! -x \"$BIN\" ] || [ ! -d \"$ROOT\" ]; then echo 'AZ-ERROR=not-installed' >&2; exit 40; fi\n\
             RC=0\n\
             OUT=$($AS \"$BIN\" control-link {what} --root \"$ROOT\" </dev/null 2>&1) || RC=$?\n\
             echo \"AZ-RC=$RC\"\n\
             echo \"AZ-NOTE=$(printf '%s' \"$OUT\" | tail -n 1)\"\n\
             echo 'AZ-STATE=changed'\n",
            root = instance.root_word(),
            as_line = instance.as_line(),
            binary = instance.binary(),
        )
    }

    /// Sets the control link of the proxy `name` of this computer (`None` takes it away).
    ///
    /// # Errors
    ///
    /// A failure for an unknown proxy (2), a connection that does not work, a host key that is not the one that was confirmed
    /// (77), a proxy that is not installed, and (2) a link the proxy refused, with its sentence.
    pub fn link_remote(ssh: &dyn SshTransport, home: &Home, name: &str, link: Option<&str>, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
        let record = home.record(name)?;
        let (user, host) = split_login(&record.login)?;
        let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
        let remote = Remote::new(ssh, target);
        remote.validate()?;
        let _ = writeln!(err, "[1/2] checking the host key of {host}");
        let mut never = |_: &azworkspace_core::ssh::HostKey| false;
        trust_host(ssh, home, host, record.ssh_port, None, &mut never)?;
        let _ = writeln!(err, "[2/2] the proxy {name} takes the control link");
        let output = remote.run_ok(&link_script(&record.server()?, link), SCRIPT_SECONDS, "control link")?;
        let code = pick(&output, "AZ-RC").and_then(|text| text.parse::<i32>().ok()).unwrap_or(1);
        let note = pick(&output, "AZ-NOTE").unwrap_or_default();
        let note = note.strip_prefix("azproxy: ").unwrap_or(&note).to_string();
        match code {
            0 => {
                let _ = writeln!(out, "{name}: {note}");
                let _ = writeln!(out, "Next: azproxy status --proxy {name}");
                Ok(())
            }
            2 | 64 => Err(Failure::new(exit::REFUSED, "refused", format!("the proxy refused the link: {note}"))),
            other => Err(Failure::new(exit::FAILED, "control-link", format!("the proxy could not take the link (status {other}): {note}"))),
        }
    }
}

#[cfg(test)]
#[path = "pull_test.rs"]
mod tests;
