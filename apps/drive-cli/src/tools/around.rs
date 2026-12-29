//! The commands around a backup, `--pre` and `--post`, and when old backups may go.
//!
//! ```text
//! --pre "/usr/bin/systemctl stop shop"  --post "/usr/bin/systemctl start shop"  --keep-daily 7
//! ```
//!
//! * A job of the system may run only some commands ([`super::started`]). Both are judged together before the first one starts, and
//!   when one is refused neither runs: a shop that is stopped is started again.
//! * The backup is made without refused commands, but it can lack what they do. So nothing old is removed after such a run, and it
//!   ends as a failed one. The same holds for a `--post` that fails, and for a backup that is not whole.
//!
//! [`AllWorked`] says it in one type: the keep rules ask for one, and only [`after`] makes it.

use super::{
    backup::{run_hook, warn, Common},
    exit::Failure,
    platform::Platform,
    started::{self, StartsFor},
    Ctx,
};

/// The commands around a backup.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Around {
    NoneGiven,
    Allowed { pre: Option<String>, post: Option<String> },
    /// One of them is refused, so neither runs. The text names the flag, the argument, whose it is and the way out.
    Refused(String),
}

impl Around {
    /// Judges both commands.
    pub(super) fn judge(platform: &Platform, starts_for: StartsFor, pre: Option<&str>, post: Option<&str>) -> Around {
        if pre.is_none() && post.is_none() {
            return Around::NoneGiven;
        }
        let refused: Vec<String> = [("--pre", pre), ("--post", post)]
            .into_iter()
            .filter_map(|(flag, text)| Some((flag, started::check_text(platform, starts_for, text?).err()?)))
            .map(|(flag, why)| format!("{flag}: {why}"))
            .collect();
        if refused.is_empty() {
            Around::Allowed { pre: pre.map(str::to_string), post: post.map(str::to_string) }
        } else {
            Around::Refused(refused.join(". "))
        }
    }
}

/// Runs `--pre`. When it fails, the run ends and stores nothing: it can be the command that mounts the disk.
///
/// # Errors
///
/// How the command ended.
pub(super) fn before(cx: &mut Ctx<'_, '_>, common: &Common) -> Result<(), Failure> {
    match &common.around {
        Around::Allowed { pre: Some(pre), .. } => run_hook(cx, "pre", pre, &[]),
        Around::Allowed { pre: None, .. } | Around::NoneGiven => Ok(()),
        Around::Refused(why) => {
            warn(cx, &none_ran(why));
            Ok(())
        }
    }
}

/// What a run says when a command is refused.
fn none_ran(why: &str) -> String {
    format!("no command of --pre or --post ran. {why}")
}

/// The backup of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stored {
    Whole,
    /// There is none, it lacks files, or it is the copy of a damaged database.
    NotWhole,
}

/// Proof that a run did everything that it was asked for. Only then may an old backup go.
#[derive(Debug)]
pub(super) struct AllWorked(());

/// How a run stands after `--post`.
#[derive(Debug)]
pub(super) enum After {
    Worked(AllWorked),
    NotWhole,
    /// The commands were refused, and the backup was made without them.
    Refused(String),
    PostFailed(String),
}

impl After {
    /// Why the run counts as a failed one although its backup is stored: the stable word and the sentence.
    pub(super) fn fault(&self) -> Option<(&'static str, String)> {
        match self {
            After::Worked(_) | After::NotWhole => None,
            After::Refused(why) => Some(("command-refused", none_ran(why))),
            After::PostFailed(why) => Some(("hook-failed", why.clone())),
        }
    }
}

/// Runs `--post`, which gets the state of the backup and its name `key`. It comes before the keep rules.
pub(super) fn after(cx: &mut Ctx<'_, '_>, common: &Common, stored: Stored, key: &str) -> After {
    let post = match &common.around {
        Around::Refused(why) => return After::Refused(why.clone()),
        Around::Allowed { post, .. } => post.as_deref(),
        Around::NoneGiven => None,
    };
    if let Some(post) = post {
        let state = match stored {
            Stored::Whole => "ok",
            Stored::NotWhole => "failed",
        };
        let env = [("AZDRIVE_BACKUP_STATUS", state), ("AZDRIVE_BACKUP_SET", common.set.as_str()), ("AZDRIVE_BACKUP_KEY", key)];
        if let Err(failure) = run_hook(cx, "post", post, &env) {
            warn(cx, &failure.message);
            return After::PostFailed(failure.message);
        }
    }
    match stored {
        Stored::Whole => After::Worked(AllWorked(())),
        Stored::NotWhole => After::NotWhole,
    }
}
