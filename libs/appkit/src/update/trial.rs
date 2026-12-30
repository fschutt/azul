//! The way back: a new version is on trial until it came up on this computer.
//!
//! [`install::place`] opens the trial when it puts a version over another one (`trial.json`). Two look at it:
//!
//! - The app. It writes down that it was started and that its first window was drawn (`trial-app.json`), and 60 seconds later it closes the trial
//!   ([`InApp`]). From then on [`is_accepted`] is true.
//! - AzWorkspace, when it started the app after an "Update now" ([`Watch`]). When no window comes in 60 seconds, or the program
//!   crashes, the version before goes back in place ([`go_back`]) and is started. A person who closes the app in that time ends the
//!   trial as well: the program ended by itself with the code 0, and that is no failure.
//!
//! After an update from the list in AzWorkspace nobody starts the app but the person, whenever that is. When its window did not come then,
//! AzWorkspace says so beside the app and offers the way back ([`did_not_open`]). It opens nothing, and the person decides.
//!
//! The version that did not start is written down (`did-not-start.json`). It is not offered to this computer again, a higher one is,
//! and the version that came back says what happened.
//!
//! The time is counted in steps, not read from a clock: a computer that sleeps takes no steps. When AzWorkspace ends in the middle,
//! the trial stays open, and the next AzWorkspace starts the app once more if nobody has seen its window yet ([`unwatched`]).
//!
//! No azul types here: tested without a window and without a program.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use azul_app_release::list::List;
use serde::{Deserialize, Serialize};

use super::{install, read_json, write_json, AppPaths, Registration, Release, RELEASE_FILE};

const TRIAL_FILE: &str = "trial.json";
const APP_FILE: &str = "trial-app.json";
const DID_NOT_START_FILE: &str = "did-not-start.json";

/// How often both sides look.
pub const STEP: Duration = Duration::from_millis(500);
/// How long a trial lasts, in steps: 60 seconds.
pub const LASTS: u32 = 120;

/// `trial.json`: a version that was put over another one and did not come up yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trial {
    /// The new version.
    pub version: String,
    /// The one that it replaced, and that goes back.
    pub before: String,
    pub began: Began,
}

/// Who started the new version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Began {
    /// Nobody whom AzWorkspace knows of. When the person starts it, the app closes the trial alone.
    ByNobody,
    /// AzWorkspace, as this process.
    ByAzWorkspace { pid: u32 },
}

/// `trial-app.json`: what the app itself writes when it starts and when its first window was drawn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Said {
    version: String,
    pid: u32,
    window: Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Window {
    /// The app was started at this time, in seconds since 1970.
    NotYet {
        since_unix: u64,
    },
    Drawn,
}

/// `did-not-start.json`: a version that was taken back because it did not start here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DidNotStart {
    pub version: String,
    /// The version that is back.
    pub back: String,
    /// Whether the version that is back has a security hole that the signed list names.
    pub hole: Hole,
    pub told: Told,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Hole {
    Known,
    NoneKnown,
}

/// Whether the person has closed the notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Told {
    NotYet,
    Yes,
}

fn remove(path: &Path) {
    if let Err(e) = std::fs::remove_file(path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            eprintln!("[update] {}: {e}", path.display());
        }
    }
}

/// The files of this module in the folder of an app: an uninstall takes them along.
#[must_use]
pub fn files(paths: &AppPaths) -> [PathBuf; 3] {
    [TRIAL_FILE, APP_FILE, DID_NOT_START_FILE].map(|name| paths.registry.join(name))
}

/// Ends the trial, however it went.
pub fn close(paths: &AppPaths) {
    remove(&paths.registry.join(TRIAL_FILE));
    remove(&paths.registry.join(APP_FILE));
}

/// Opens the trial of `version` before it is put in place of `before`. Without a version before there is no way back, so there is
/// no trial.
///
/// # Errors
///
/// The trial could not be written. The version must not be put in place then: nobody would take it back.
pub(super) fn prepare(
    paths: &AppPaths,
    version: &str,
    before: Option<&str>,
) -> std::io::Result<()> {
    close(paths);
    match before.filter(|before| *before != version) {
        Some(before) => {
            let trial = Trial {
                version: version.to_string(),
                before: before.to_string(),
                began: Began::ByNobody,
            };
            write_json(&paths.registry.join(TRIAL_FILE), &trial)
        }
        None => Ok(()),
    }
}

/// The trial that is open: the version in place is the one on trial, and the one before it is still there. The record of an update
/// that was stopped before the swap names a version that is not in place, and is none.
#[must_use]
pub fn open(paths: &AppPaths) -> Option<Trial> {
    let trial: Trial = read_json(&paths.registry.join(TRIAL_FILE))?;
    let there: Release = read_json(&paths.current().join(RELEASE_FILE))?;
    let before = install::previous_release(paths)?;
    (there.version == trial.version && before.version == trial.before).then_some(trial)
}

/// Whether the running `version` of the app has come up on this computer, so that no other version goes back in its place by itself.
/// An app changes the form of a file that it keeps only then: until then the version before may have to read the file again.
#[must_use]
pub fn is_accepted(paths: &AppPaths, version: &str) -> bool {
    open(paths).is_none_or(|trial| trial.version != version)
}

/// What the app has written about the last start of `version`.
fn said(paths: &AppPaths, version: &str) -> Option<Said> {
    read_json::<Said>(&paths.registry.join(APP_FILE)).filter(|said| said.version == version)
}

fn say(paths: &AppPaths, version: &str, window: Window) -> std::io::Result<()> {
    let said = Said {
        version: version.to_string(),
        pid: std::process::id(),
        window,
    };
    write_json(&paths.registry.join(APP_FILE), &said)
}

/// Whether the app has written that its first window was drawn.
fn is_up(paths: &AppPaths, version: &str) -> bool {
    said(paths, version).is_some_and(|said| said.window == Window::Drawn)
}

/// The running `version` was started. Until its window is drawn ([`InApp`]) this is all that AzWorkspace knows of it.
pub fn started(paths: &AppPaths, version: &str, now_unix: u64) {
    if is_accepted(paths, version) {
        return;
    }
    if let Err(e) = say(
        paths,
        version,
        Window::NotYet {
            since_unix: now_unix,
        },
    ) {
        eprintln!("[update] {}: {}: {e}", paths.key, paths.registry.display());
    }
}

/// Ends the trial of `version` well. What did not start before it is of no interest any more.
fn accept(paths: &AppPaths, version: &str) {
    if open(paths).is_some_and(|trial| trial.version == version) {
        remove(&paths.registry.join(DID_NOT_START_FILE));
        close(paths);
    }
}

/// Writes down who started the version on trial.
fn note(paths: &AppPaths, trial: &Trial, began: Began) {
    let trial = Trial {
        began,
        ..trial.clone()
    };
    if let Err(e) = write_json(&paths.registry.join(TRIAL_FILE), &trial) {
        eprintln!(
            "[update] {}: the trial of {}: {e}",
            paths.key, trial.version
        );
    }
}

// ---------------------------------------------------------------------------
// In the app
// ---------------------------------------------------------------------------

/// The trial as the app itself sees it, one look each [`STEP`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InApp {
    /// No window was drawn yet.
    #[default]
    NoWindow,
    /// It was, so many steps ago.
    Up(u32),
    /// The trial is over, or there was none.
    Over,
}

impl InApp {
    /// One look: `frames` pictures of the window have been shown so far.
    #[must_use]
    pub fn look(self, paths: &AppPaths, version: &str, frames: u64) -> InApp {
        if is_accepted(paths, version) {
            return InApp::Over;
        }
        match self {
            InApp::NoWindow if frames == 0 => InApp::NoWindow,
            InApp::NoWindow => match say(paths, version, Window::Drawn) {
                Ok(()) => InApp::Up(0),
                Err(e) => {
                    // AzWorkspace would take a version back that runs, so the next step tries it again.
                    eprintln!("[update] {}: {}: {e}", paths.key, paths.registry.display());
                    InApp::NoWindow
                }
            },
            InApp::Up(steps) if steps < LASTS => InApp::Up(steps + 1),
            InApp::Up(_) | InApp::Over => {
                accept(paths, version);
                InApp::Over
            }
        }
    }
}

// ---------------------------------------------------------------------------
// In AzWorkspace
// ---------------------------------------------------------------------------

/// How a program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// By itself, with the code 0: the person closed it.
    Well,
    /// The system told it to end, for example at a shutdown.
    Told,
    /// Somebody ended it by force, for example in the list of programs.
    Killed,
    Crashed,
}

impl Ended {
    #[must_use]
    pub fn of(status: std::process::ExitStatus) -> Ended {
        if status.success() {
            return Ended::Well;
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt as _;
            match status.signal() {
                // SIGHUP, SIGINT, SIGTERM
                Some(1 | 2 | 15) => Ended::Told,
                // SIGKILL
                Some(9) => Ended::Killed,
                Some(_) | None => Ended::Crashed,
            }
        }
        #[cfg(not(unix))]
        {
            // DBG_TERMINATE_PROCESS and STATUS_CONTROL_C_EXIT. A program that is ended in the Task Manager has the code 1, and so has one that
            // stops with an error: it counts as a crash.
            match status.code() {
                Some(code) if [0x4001_0004, 0xC000_013A].contains(&code.cast_unsigned()) => {
                    Ended::Told
                }
                Some(_) | None => Ended::Crashed,
            }
        }
    }
}

/// The app that AzWorkspace started. A test puts its own in.
pub trait Started {
    /// The number of the process.
    fn pid(&self) -> u32;
    /// How it ended; `None` while it runs.
    fn ended(&mut self) -> Option<Ended>;
    /// Ends it by force and waits until it is gone.
    fn end(&mut self);
}

impl Started for std::process::Child {
    fn pid(&self) -> u32 {
        self.id()
    }

    fn ended(&mut self) -> Option<Ended> {
        match self.try_wait() {
            Ok(status) => status.map(Ended::of),
            Err(e) => {
                eprintln!("[update] process {}: {e}", self.id());
                None
            }
        }
    }

    fn end(&mut self) {
        let gone = self.kill().and_then(|()| self.wait().map(drop));
        if let Err(e) = gone {
            eprintln!("[update] process {}: {e}", self.id());
        }
    }
}

/// What a step of a [`Watch`] came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Look again after the next [`STEP`].
    GoOn,
    /// The new version stays.
    Stays,
    /// The new version did not start: [`go_back`]. It does not run any more.
    Fails,
    /// It was ended from outside before anybody could tell. The next start decides.
    Open,
}

/// The new version of an app that was just started, and is looked at each [`STEP`].
pub struct Watch {
    trial: Trial,
    app: Box<dyn Started>,
    steps: u32,
}

impl Watch {
    /// Starts the version on trial with `start`, and looks at it from now on.
    ///
    /// # Errors
    ///
    /// It did not start at all: [`go_back`].
    pub fn start(
        paths: &AppPaths,
        trial: &Trial,
        start: impl FnOnce() -> Result<Box<dyn Started>, String>,
    ) -> Result<Watch, String> {
        // The word of an earlier run says nothing about this one.
        remove(&paths.registry.join(APP_FILE));
        let app = start()?;
        note(paths, trial, Began::ByAzWorkspace { pid: app.pid() });
        Ok(Watch {
            trial: trial.clone(),
            app,
            steps: 0,
        })
    }

    #[must_use]
    pub fn trial(&self) -> &Trial {
        &self.trial
    }

    /// Looks once.
    pub fn step(&mut self, paths: &AppPaths) -> Verdict {
        // First how it ended, then its word: it wrote the word before it ended.
        let ended = self.app.ended();
        let version = &self.trial.version;
        self.steps += 1;
        let verdict = judge(ended, word_of(paths, version), self.steps);
        match verdict {
            Verdict::GoOn => {}
            Verdict::Stays => accept(paths, version),
            Verdict::Fails => {
                if ended.is_none() {
                    self.app.end();
                }
            }
            Verdict::Open => {
                remove(&paths.registry.join(APP_FILE));
                note(paths, &self.trial, Began::ByNobody);
            }
        }
        verdict
    }
}

/// What the app has said so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Word {
    Nothing,
    /// Its first window was drawn.
    Up,
    /// It ran for [`LASTS`] after that, and closed the trial.
    Accepted,
}

fn word_of(paths: &AppPaths, version: &str) -> Word {
    if is_accepted(paths, version) {
        Word::Accepted
    } else if is_up(paths, version) {
        Word::Up
    } else {
        Word::Nothing
    }
}

fn judge(ended: Option<Ended>, word: Word, steps: u32) -> Verdict {
    match (ended, word) {
        (_, Word::Accepted) => Verdict::Stays,
        (Some(Ended::Crashed), Word::Up | Word::Nothing) => Verdict::Fails,
        (Some(Ended::Well), Word::Up) => Verdict::Stays,
        // It ended by itself and nobody saw a window.
        (Some(Ended::Well), Word::Nothing) => Verdict::Fails,
        (Some(Ended::Told), Word::Up | Word::Nothing) => Verdict::Open,
        (Some(Ended::Killed), Word::Up) => Verdict::Open,
        // The person waited for a window and gave up.
        (Some(Ended::Killed), Word::Nothing) => Verdict::Fails,
        (None, Word::Nothing) if steps < LASTS => Verdict::GoOn,
        (None, Word::Nothing) => Verdict::Fails,
        // The app closes the trial itself. One that crashed may still show the message about it, and then it ends when the person closes that:
        // so it gets the time twice. A window that hangs is no failure.
        (None, Word::Up) if steps < 2 * LASTS => Verdict::GoOn,
        (None, Word::Up) => Verdict::Stays,
    }
}

/// The trial that AzWorkspace began and did not see to its end, because it was closed or the computer was switched off: it is started
/// once more. Not when its window was drawn: then the app closes the trial, now or after its next start. `is_running` says whether a
/// process is still there.
#[must_use]
pub fn unwatched(paths: &AppPaths, is_running: impl FnOnce(u32) -> bool) -> Option<Trial> {
    let trial = open(paths)?;
    match trial.began {
        Began::ByNobody => None,
        Began::ByAzWorkspace { pid } => {
            // The person may have started it since: then that one counts.
            let pid = said(paths, &trial.version).map_or(pid, |said| said.pid);
            (!is_up(paths, &trial.version) && !is_running(pid)).then_some(trial)
        }
    }
}

/// The version that the person has started after an update from the list, when no window came: 60 seconds have passed since the last start,
/// or the program has ended. A person who closed it before its window came is told as well, and that does no harm.
#[must_use]
pub fn did_not_open(
    paths: &AppPaths,
    now_unix: u64,
    is_running: impl FnOnce(u32) -> bool,
) -> Option<Trial> {
    let trial = open(paths)?;
    let said = said(paths, &trial.version)?;
    let is_late = match (trial.began, said.window) {
        // `Watch` and `unwatched` look at that one.
        (Began::ByAzWorkspace { .. }, _) | (Began::ByNobody, Window::Drawn) => false,
        (Began::ByNobody, Window::NotYet { since_unix }) => {
            now_unix.saturating_sub(since_unix) > 60 || !is_running(said.pid)
        }
    };
    is_late.then_some(trial)
}

/// Puts the version before `trial` back in place, writes down that the other one did not start here, and ends the trial. It goes back
/// to a version with a known hole too: an app that does not start helps nobody.
///
/// # Errors
///
/// The text of a refusal; the new version is still there and on trial. A caller that starts it by itself has to [`close`] the trial, or it
/// would start for ever.
pub fn go_back(
    paths: &AppPaths,
    name: &str,
    trial: &Trial,
    now_unix: u64,
) -> Result<(DidNotStart, Registration), String> {
    let record = DidNotStart {
        version: trial.version.clone(),
        back: trial.before.clone(),
        hole: hole_of(paths, &trial.before),
        told: Told::NotYet,
    };
    // Before the swap: a computer that stops right after it knows why the old version is there. A record beside the new version says
    // nothing (`came_back`), and is taken away again below.
    let file = paths.registry.join(DID_NOT_START_FILE);
    if let Err(e) = write_json(&file, &record) {
        eprintln!("[update] {}: {e}", file.display());
    }
    match install::revert(paths, name, now_unix) {
        Ok((_, registration)) => Ok((record, registration)),
        Err(why) => {
            remove(&file);
            Err(why)
        }
    }
}

/// Whether the signed list that came with the version in place names a hole in `version`.
fn hole_of(paths: &AppPaths, version: &str) -> Hole {
    let there: Option<Release> = read_json(&paths.current().join(RELEASE_FILE));
    let list = there
        .and_then(|release| release.proof)
        .and_then(|bundle| List::parse(&bundle.list.text).ok());
    match list {
        Some(list) if list.safe_from(&paths.key).has_hole(version) => Hole::Known,
        Some(_) | None => Hole::NoneKnown,
    }
}

fn did_not_start(paths: &AppPaths) -> Option<DidNotStart> {
    read_json(&paths.registry.join(DID_NOT_START_FILE))
}

/// Whether `version` was taken back on this computer because it did not start. It is not offered here again.
#[must_use]
pub fn failed_here(paths: &AppPaths, version: &str) -> bool {
    did_not_start(paths).is_some_and(|record| record.version == version)
}

/// What the running `version` has to tell: it is back, because a newer one did not start. `None` once the person has closed the notice.
#[must_use]
pub fn came_back(paths: &AppPaths, version: &str) -> Option<DidNotStart> {
    did_not_start(paths).filter(|record| record.back == version && record.told == Told::NotYet)
}

/// The person has closed the notice.
///
/// # Errors
///
/// It could not be written, and the notice comes again at the next start.
pub fn told(paths: &AppPaths, record: &DidNotStart) -> std::io::Result<()> {
    write_json(
        &paths.registry.join(DID_NOT_START_FILE),
        &DidNotStart {
            told: Told::Yes,
            ..record.clone()
        },
    )
}

#[cfg(test)]
#[path = "trial_test.rs"]
mod tests;
