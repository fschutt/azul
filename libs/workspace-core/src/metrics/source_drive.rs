//! The mail to the drive: whether the storage answers, how long the oldest sealed file has waited,
//! how many files are stuck, and what the deliver side did with the mail.
//!
//! The state of each side is private to its user, so the app asks `azdrive sync status --json` and
//! `azdrive deliver status --json` as the user of each side, the way the Sync tab does. The history
//! timer of the server sees only the spool folder (the files and their ages): it cannot know
//! whether the storage answers, so `drive.storage.down` is taken by the app while it runs
//! ([`app_only_gaps`]).

use std::{sync::Arc, time::Duration};

use serde::Deserialize;

use crate::{
    metrics::source::{Collected, Context, Gap, Part, Source},
    ssh::{SshTransport, Target},
    words::Words,
};
use azlin_metrics::{Kind, Limits};

/// How long the look may take.
pub const LOOK_TIMEOUT: Duration = Duration::from_secs(30);

/// The most bytes of each part of the answer that are read.
pub const PART_MAX: usize = 4 * 1024 * 1024;

/// The mail to the drive on one server.
#[derive(Clone)]
pub struct DriveSource {
    /// The id of the server in the workspace (the label `server`).
    pub server: String,
    pub ssh: Arc<dyn SshTransport>,
    pub target: Target,
}

/// The parts of `azdrive sync status --json` the numbers come from. Every field has a default: the
/// side may have written an older file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct UploadStatus {
    pub state: String,
    pub waiting: Option<String>,
    pub oldest_pending_age: Option<u64>,
    pub failed_files: u64,
    pub unreachable_since: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
struct Counts {
    verified: u64,
    deleted: u64,
    kept: u64,
    failed: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Mailbox {
    counts: Counts,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct DeliverStatus {
    mailboxes: Vec<Mailbox>,
}

/// The script: the two statuses, each between markers.
#[must_use]
pub fn script() -> String {
    let bin = crate::metrics::source_server::PROGRAM;
    format!(
        "set -u\nif [ \"$(id -u)\" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi\n\
         if [ ! -x {bin} ]; then echo AZ-DRIVE=missing; exit 0; fi\necho AZ-DRIVE=ok\n\
         echo AZ-UPLOAD-BEGIN\n$SUDO runuser -u azlin-sync -- {bin} sync status --json 2>/dev/null || true\necho AZ-UPLOAD-END\n\
         echo AZ-DELIVER-BEGIN\n$SUDO runuser -u azlin-deliver -- {bin} deliver status --json 2>/dev/null || true\necho AZ-DELIVER-END\n"
    )
}

fn between<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let begin = format!("AZ-{name}-BEGIN\n");
    let end = format!("AZ-{name}-END");
    let start = text.find(&begin)? + begin.len();
    let stop = text[start..].find(&end)? + start;
    let part = &text[start..stop];
    (part.len() <= PART_MAX).then_some(part)
}

/// The samples of the answer of [`script`].
#[must_use]
pub fn parse(stdout: &str, server: &str, limits: &Limits) -> Collected {
    let mut out = Collected::default();
    let source = format!("drive:{server}");
    if stdout.contains("AZ-DRIVE=missing") {
        out.gaps.push(Gap::not_available(Part::Drive, &source, "all", Words::new("azworkspace-gap-drive-missing")));
        return out;
    }
    let upload = between(stdout, "UPLOAD").and_then(|t| serde_json::from_str::<UploadStatus>(t.trim()).ok());
    match upload {
        Some(s) => {
            let down = if s.unreachable_since.is_some() {
                2.0
            } else if s.waiting.is_some() {
                1.0
            } else {
                0.0
            };
            out.put(limits, "drive.storage.down", &[("server", server)], Kind::State, down);
            out.put(limits, "drive.unsynced.oldest.seconds", &[("server", server)], Kind::Gauge, s.oldest_pending_age.unwrap_or(0) as f64);
            out.put(limits, "drive.failed.files", &[("server", server)], Kind::Gauge, s.failed_files as f64);
        }
        None => out.gaps.push(Gap::not_available(Part::Drive, &source, "upload", Words::new("azworkspace-gap-drive-upload"))),
    }
    let deliver = between(stdout, "DELIVER").and_then(|t| serde_json::from_str::<DeliverStatus>(t.trim()).ok());
    match deliver {
        Some(d) => {
            let delivered: u64 = d.mailboxes.iter().map(|m| m.counts.verified + m.counts.deleted + m.counts.kept).sum();
            let failed: u64 = d.mailboxes.iter().map(|m| m.counts.failed).sum();
            out.put(limits, "mail.delivered.count", &[("server", server)], Kind::Counter, delivered as f64);
            out.put(limits, "mail.failed.count", &[("server", server)], Kind::Gauge, failed as f64);
        }
        None => out.gaps.push(Gap::not_available(Part::Drive, &source, "deliver", Words::new("azworkspace-gap-drive-deliver"))),
    }
    out
}

/// The gap of the one number that the history timer of the server cannot take.
#[must_use]
pub fn app_only_gaps(server: &str) -> Vec<Gap> {
    vec![Gap::not_available(Part::Drive, &format!("drive:{server}"), "storage", Words::new("azworkspace-gap-app-only-storage"))]
}

impl Source for DriveSource {
    fn id(&self) -> String {
        format!("drive:{}", self.server)
    }

    fn part(&self) -> Part {
        Part::Drive
    }

    fn collect(&self, ctx: &Context) -> Collected {
        match self.ssh.run(&self.target, &script(), LOOK_TIMEOUT) {
            Ok(output) => parse(&output.stdout, &self.server, &ctx.limits),
            Err(why) => {
                let mut out = Collected::default();
                out.gaps.push(Gap::unreachable(Part::Drive, &self.id(), "all", why));
                out
            }
        }
    }
}
