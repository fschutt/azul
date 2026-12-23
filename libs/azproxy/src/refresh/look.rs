//! The look of the running server at what the owner asked for.

use std::{path::Path, time::SystemTime};

use super::{file_of, SOMETHING};
use crate::server::Shared;

/// What the proxy saw of the file of one site.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Seen {
    /// Nobody has looked yet: what was asked for before the proxy started was asked of the one before.
    #[default]
    NotYet,
    /// Nobody ever asked.
    Never,
    /// Somebody asked at this time.
    At(SystemTime),
    /// The disk does not say.
    Unreadable,
}

impl Seen {
    pub(super) fn of(file: &Path) -> Seen {
        match std::fs::metadata(file).and_then(|meta| meta.modified()) {
            Ok(at) => Seen::At(at),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Seen::Never,
            Err(_) => Seen::Unreadable,
        }
    }
}

#[derive(Debug, Default)]
pub struct Refresh {
    seen: Seen,
}

impl Refresh {
    /// Makes everything old when somebody asked for it since the last look.
    pub fn look(&mut self, site: &Path, shared: &Shared, log: &mut dyn FnMut(&str)) {
        let now = Seen::of(&file_of(site));
        match (std::mem::replace(&mut self.seen, now), now) {
            // After a time in which the disk did not say, it is made again once too often and not once too few.
            (before @ (Seen::Never | Seen::At(_) | Seen::Unreadable), Seen::At(_)) if before != now => {
                make_old(shared);
                log("pages: everything that is kept is made again, as the owner asked");
            }
            (Seen::NotYet | Seen::Never | Seen::At(_), Seen::Unreadable) => log("pages: the disk does not say whether the owner asked for new pages"),
            (_, Seen::NotYet | Seen::Never | Seen::At(_) | Seen::Unreadable) => {}
        }
    }
}

/// Every page and every answer of the database that is kept of a site.
fn make_old(shared: &Shared) {
    shared.everything_changed(|| {
        if let Some(relay) = shared.relay() {
            relay.visitors().into_iter().for_each(|relay| relay.app_wrote(SOMETHING));
            // The other servers of the network hear of this too.
            relay.answers().into_iter().for_each(|answers| answers.ran(SOMETHING));
        }
        shared.kept.marks.all_changed();
        if let Some(live) = shared.kept.live() {
            shared.kept.all_old(&live.root);
        }
    });
}
