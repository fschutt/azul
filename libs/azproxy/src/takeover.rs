//! A site takes over the files of the network that the server was in before.
//!
//! The owner was asked and said yes ([`crate::netsite::Start::FromBefore`]). The uploads and the secrets that azproxy made for the app lie in the folder of the
//! network from before, and the site of now begins with copies of them. Nothing in the folder from before is changed.
//!
//! What happens, once a second until it is done:
//!
//! 1. The site of now has a version, its sign-in and its other secrets ([`served::waits`] names the files as the last thing that is missing).
//! 2. The note `start/HOST` says `copying`. From now on the app of the copy of before does not run ([`crate::store::served::OldSite::app`]): a file that it wrote
//!    after the copy would be lost. Its visitors get the pages that need no app.
//! 3. The runner ends that app, copies its folders and says when they are on the disk ([`azrun::bring`]).
//! 4. The secrets are copied, then the note says `brought`, and the site of now answers.
//!
//! When the runner says that the copy failed (the disk is full), the note says `not-copied`, the app of before runs again, and the copy is tried again after
//! [`AGAIN`]. Any other trouble keeps the note `copying`, and with it the app of before stopped: the files may be copied already, and what the app wrote from
//! then on would be missing. Example: the copy is done, and the secrets cannot be written for want of room. The next look tries that step again. A server that
//! is switched off in the middle goes on at the step where it was.

use std::time::Duration;

use azdrive_cli::tools::exit::Failure;
use azrun::bring::Brings;

use crate::{
    netsite,
    peers::secrets,
    runner_says,
    store::{
        served::{self, OldSite, Start, Waits},
        Store,
    },
};

/// How long the runner may take for an answer. The copy goes on without us.
const ANSWER: Duration = Duration::from_secs(10);
/// How long after a copy that failed it is tried again.
pub const AGAIN: Duration = Duration::from_secs(600);

/// How far it is.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Copy {
    /// Nothing is copied now.
    No,
    /// The files are being copied: look again in a second.
    UnderWay,
}

/// One look for the site whose copy of before answers.
pub fn look(old: &OldSite, log: &mut dyn FnMut(&str)) -> Copy {
    let Some(site) = old.site_of_now() else { return Copy::No };
    let now = site.proxy();
    let ask = || {
        // A server that never had a runner has no files of an app, and its secrets come all the same.
        if !runner_says::can_run_apps(now.base_root()) {
            return Ok(Brings::Done { files: 0 });
        }
        runner_says::link(&now).bring(old.host(), &runner_says::network_of(old.site()), ANSWER)
    };
    look_with(old, &now, AGAIN, &ask, log)
}

/// [`look`] with the way to the runner, and the time after which a copy that failed is tried again.
fn look_with(old: &OldSite, now: &Store, again: Duration, ask: &dyn Fn() -> Result<Brings, String>, log: &mut dyn FnMut(&str)) -> Copy {
    let host = old.host();
    match step(old, now, again, ask) {
        Ok(Step::Nothing) => Copy::No,
        Ok(Step::Begun) => {
            log("its files are copied from the network before; the app of the old copy has ended for that");
            Copy::UnderWay
        }
        Ok(Step::UnderWay) => Copy::UnderWay,
        Ok(Step::Done { files, secrets }) => {
            log(&format!("the files from the network before are here ({files} files, {secrets} secrets of the app), and the site of now answers"));
            Copy::No
        }
        Ok(Step::Not(why)) => {
            log(&format!("the files from the network before are not copied, and the old copy goes on: {why}. It is tried again in {} minutes; azproxy site uploads {host} --empty begins without them", again.as_secs().div_ceil(60)));
            Copy::No
        }
        Ok(Step::Later(why)) => later(now, host, &why, log),
        Err(failure) => later(now, host, &failure.message, log),
    }
}

/// Says once that a step did not work. The next look tries it again.
fn later(now: &Store, host: &str, why: &str, log: &mut dyn FnMut(&str)) -> Copy {
    if let Some(line) = netsite::say_once(now, &format!("-files-{host}"), format!("the files from the network before are not here yet, and the app of the old copy waits for them: {why}")) {
        log(&line);
    }
    Copy::No
}

enum Step {
    /// The site does not wait for its files, or the last try was a moment ago.
    Nothing,
    Begun,
    UnderWay,
    Done { files: usize, secrets: usize },
    /// The runner did not copy the files, and the app of before runs again.
    Not(String),
    /// Nobody can say that the files are not copied, so the app of before stays stopped.
    Later(String),
}

fn step(old: &OldSite, now: &Store, again: Duration, ask: &dyn Fn() -> Result<Brings, String>) -> Result<Step, Failure> {
    let host = old.host();
    match served::waits(now, host, old) {
        Some(Waits::ForTheUploads) => {}
        Some(Waits::ForItsFirstVersion | Waits::ForItsSignIn | Waits::ForItsSecrets(_) | Waits::ForTheAnswerAboutTheUploads | Waits::NotRead(_)) | None => return Ok(Step::Nothing),
    }
    let noted = served::start_of(now, host)?;
    if noted == Some(Start::NotCopied) && served::since_noted(now, host).is_some_and(|since| since < again) {
        return Ok(Step::Nothing);
    }
    // The note first: when this program ends here, the next one does not start the app of before while the runner copies its files.
    if noted != Some(Start::Copying) {
        served::note_start(now, host, Start::Copying)?;
    }
    match ask() {
        Ok(Brings::Copying) => Ok(if noted == Some(Start::Copying) { Step::UnderWay } else { Step::Begun }),
        Ok(Brings::Done { files }) => {
            let secrets = secrets::bring(&old.site().proxy(), now, host)?;
            served::note_start(now, host, Start::Brought)?;
            Ok(Step::Done { files, secrets })
        }
        Ok(Brings::Refused { why } | Brings::Failed { why }) => served::note_start(now, host, Start::NotCopied).map(|()| Step::Not(why)),
        Err(why) => Ok(Step::Later(why)),
    }
}

#[cfg(test)]
#[path = "takeover_test.rs"]
pub(crate) mod tests;
