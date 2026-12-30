//! The mail to the drive: whether the storage answers, how long the oldest sealed file has waited,
//! how many files are stuck, and what the deliver side did with the mail.
//!
//! Each side writes a status of its own, and the server gives both with one signed order ([`crate::server_orders::drive`]), as the Sync tab gets
//! them. The history timer of the server sees only the spool folder (the files and their ages): it cannot know
//! whether the storage answers, so `drive.storage.down` is taken by the app while it runs
//! ([`app_only_gaps`]).

use std::sync::Arc;

use azlin_metrics::{Kind, Limits};
use serde::{de::DeserializeOwned, Deserialize};

use crate::{
    metrics::source::{Collected, Context, Gap, Part, Source},
    server_orders::{
        drive::{Looked, Service},
        watch::{Asks, Silent},
        Seen,
    },
    words::Words,
};

/// The mail to the drive on one server.
#[derive(Clone)]
pub struct DriveSource {
    /// The id of the server in the workspace (the label `server`).
    pub server: String,
    pub asks: Arc<dyn Asks>,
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

fn status<T: DeserializeOwned>(service: &Service) -> Option<T> {
    match &service.status {
        Seen::Known(text) => serde_json::from_str(text.trim()).ok(),
        Seen::NotKnown => None,
    }
}

/// The samples of what the server says about the two services.
#[must_use]
pub fn samples_of(looked: &Looked, server: &str, limits: &Limits) -> Collected {
    let mut out = Collected::default();
    let source = format!("drive:{server}");
    let services = match looked {
        Looked::There(services) => services,
        Looked::NoProgram => {
            out.gaps.push(Gap::not_available(Part::Drive, &source, "all", Words::new("azworkspace-gap-drive-missing")));
            return out;
        }
    };
    match status::<UploadStatus>(&services.sends) {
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
    match status::<DeliverStatus>(&services.reads) {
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
        match self.asks.look_drive() {
            Ok(looked) => samples_of(&looked, &self.server, &ctx.limits),
            Err(why) => {
                let gap = match Silent::of(&why) {
                    Silent::Unreachable => Gap::unreachable(Part::Drive, &self.id(), "all", why),
                    Silent::NoAnswer | Silent::NotAsked => Gap::not_available(Part::Drive, &self.id(), "all", why),
                };
                Collected { gaps: vec![gap], ..Collected::default() }
            }
        }
    }
}
