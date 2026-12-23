//! One look at a public link: is there a newer file than the live version, and is it one this proxy may serve?
//!
//! The look asks with the ETag of the last file (`fetch.rs`). 304 is nothing to do and costs one small request. A new
//! file is read into `incoming/download.part` and taken in by `adopt.rs`. The publisher is the key of the link
//! (`#pk=`), written into the place file; the proxy does not learn it from a file.

use std::fs;

use azdrive_cli::tools::exit::Failure;
use azul_storage::Transport;

use crate::{
    adopt::{Adopter, Already},
    fetch::{Fetched, LinkFetch},
    limits::Limits,
    place::{Place, Source},
    plan::{Mode, Plan},
    site::{Live, Site},
    status::{Seen, State, Status},
    store::Store,
    sync::{pass_of, Outcome, Pass},
};

/// Everything a look at a link needs.
pub struct LinkSyncer<'a> {
    pub store: &'a Store,
    pub place: &'a Place,
    pub transport: &'a dyn Transport,
    pub limits: &'a Limits,
}

impl LinkSyncer<'_> {
    /// Looks once, and writes `state/status.txt`.
    #[must_use]
    pub fn pass(&self, now: u64, current: Option<&Site>) -> Pass {
        pass_of(self.store, now, current, self.look(current), "the link has no file yet")
    }

    /// Looks once.
    ///
    /// # Errors
    ///
    /// A failure of the link (see `fetch.rs`) or of the disk (74).
    pub fn look(&self, current: Option<&Site>) -> Result<Outcome, Failure> {
        let Source::Url(link) = &self.place.source else {
            return Err(Failure::config("place-url", "this place is not a public link"));
        };
        let adopter = Adopter { store: self.store, limits: self.limits, publisher: self.place.publisher, what: "the link", remember: true, stage: false, now: crate::clock::now(), already: Already::NotKnown, key: None };
        let refused_before = Status::load(self.store).ok().flatten().is_some_and(|status| status.state == State::Refused);
        // The ETag is sent only when "nothing changed" is an answer the proxy can use: a page is live, or the last
        // file was refused and is not asked for again until it changes.
        let staged = Plan::load(self.store).is_ok_and(|plan| plan.mode == Mode::Staged);
        let known = Seen::load(self.store).and_then(|seen| seen.etag).filter(|_| current.is_some() || refused_before || staged);
        self.store.ensure()?;
        let part = self.store.incoming_dir().join("download.part");
        let fetched = LinkFetch { transport: self.transport, link, limits: self.limits }.fetch(known.as_deref(), &part);
        let result = match fetched {
            Ok(Fetched::NotModified) => Ok(Outcome::Unchanged),
            Ok(Fetched::Gone(code, text)) => Ok(Outcome::Gone(code, text)),
            Ok(Fetched::Changed) => Ok(Outcome::Busy),
            Ok(Fetched::TooBig { etag, size }) => adopter.refuse(&Seen { size, etag: Some(etag), modified: None }, format!("the file is {size} bytes and the limit is {}: raise it with --limit container-bytes=VALUE", self.limits.sdt.container_bytes)),
            Ok(Fetched::Downloaded { etag, size }) => adopter.adopt(&part, &Seen { size, etag: Some(etag), modified: None }, current.map(Live::of).as_ref()),
            Err(failure) => Err(failure),
        };
        let _ = fs::remove_file(&part);
        result
    }
}

#[cfg(test)]
#[path = "follow_test.rs"]
mod tests;
