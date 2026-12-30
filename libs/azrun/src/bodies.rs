//! The bodies that still come. A visitor who sends his slowly holds a connection of the site and the version that let him in, but no place of the
//! app: that is taken when the body is there. So that a few of them take neither all connections nor the time of a version that is on its way out,
//! a body has a least speed ([`crate::http::Paced`]), and one address and one site have only so many of them at the same moment.
//!
//! A body over 1 MiB lies on the disk until the app has answered. Example: 100 visitors send 64 MiB each to one site. That is more than the site may
//! have there, so the later ones are told to try again, and the disk stays free for the databases and folders of all sites. The bytes are counted as
//! they come ([`Space`]), not as the visitor announced them: whoever announces much and sends little takes no place from the others.

use std::{
    collections::BTreeMap,
    net::IpAddr,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, PoisonError,
    },
};

use crate::{address::address_key, files};

/// How many bodies may come at the same moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Most {
    pub of_a_site: usize,
    pub of_an_address: usize,
}

/// Why one more body is not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum TooMany {
    OfTheAddress,
    OfTheSite,
}

impl TooMany {
    /// The sentence for the visitor. It names the settings that [`crate::limits::Limits::bodies`] makes `most` of: azproxy has a limit of its own for the
    /// uploads of one address (`bodies-each`), and a higher one there does not change this one.
    #[must_use]
    pub fn sentence(self, most: Most) -> String {
        match self {
            TooMany::OfTheAddress => format!("too many uploads from your address: the app runner takes at most {} at the same moment from one address for one site (the settings connections and instances of azrun); try again when one has ended", most.of_an_address),
            TooMany::OfTheSite => format!("too many uploads to this site: the app runner takes at most {} at the same moment for one site (the settings connections and instances of azrun); try again in a moment", most.of_a_site),
        }
    }
}

/// How many bytes of bodies may lie on the disk at the same moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MostBytes {
    pub of_all_sites: u64,
    pub of_a_site: u64,
    /// What stays free on the disk.
    pub stay_free: u64,
}

/// Why the disk takes no more of a body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum NoSpace {
    OfTheSite,
    OfAllSites,
    OnTheDisk,
}

impl NoSpace {
    /// The sentence for the visitor.
    pub fn sentence(self) -> &'static str {
        match self {
            NoSpace::OfTheSite => "the uploads to this site take as much of the disk as one site gets for them: try again in a moment",
            NoSpace::OfAllSites => "the uploads to this server take as much of its disk as there is for them: try again in a moment",
            NoSpace::OnTheDisk => "the disk of this server is nearly full: it takes no upload now",
        }
    }
}

/// The bytes that the bodies of a site, or of all sites, have on the disk.
#[derive(Debug, Default)]
pub struct OnDisk(AtomicU64);

impl OnDisk {
    /// Counts `bytes` more, when there are at most `most` then.
    fn take(&self, bytes: u64, most: u64) -> bool {
        self.0.try_update(Ordering::SeqCst, Ordering::SeqCst, |held| held.checked_add(bytes).filter(|sum| *sum <= most)).is_ok()
    }

    fn give_back(&self, bytes: u64) {
        self.0.fetch_sub(bytes, Ordering::SeqCst);
    }
}

/// The steps in which a body takes its space, so that the disk is not asked for each piece that comes over the line.
const STEP: u64 = 1024 * 1024;

/// The space that one body has on the disk; it is given back when this is dropped.
#[derive(Debug)]
pub struct Space {
    all: Arc<OnDisk>,
    site: Arc<OnDisk>,
    most: MostBytes,
    held: u64,
}

impl Space {
    /// Makes sure that the body may have `total` bytes in `folder`.
    ///
    /// # Errors
    ///
    /// [`NoSpace`] when the site or all sites have as much there as they get, or when too little would stay free on the disk. What the body has
    /// already stays counted until this is dropped.
    pub fn up_to(&mut self, total: u64, folder: &Path) -> Result<(), NoSpace> {
        let Some(more) = total.checked_sub(self.held).filter(|more| *more > 0) else { return Ok(()) };
        let more = more.next_multiple_of(STEP);
        if files::free(folder).is_some_and(|free| free < self.most.stay_free.saturating_add(more)) {
            return Err(NoSpace::OnTheDisk);
        }
        if !self.site.take(more, self.most.of_a_site) {
            return Err(NoSpace::OfTheSite);
        }
        if !self.all.take(more, self.most.of_all_sites) {
            self.site.give_back(more);
            return Err(NoSpace::OfAllSites);
        }
        self.held += more;
        Ok(())
    }
}

impl Drop for Space {
    fn drop(&mut self) {
        self.site.give_back(self.held);
        self.all.give_back(self.held);
    }
}

/// The bodies of the visitors of one site, by the address they come from. `None` is a visitor whose address the proxy did not tell.
#[derive(Debug, Default)]
pub struct Bodies {
    coming: Mutex<BTreeMap<Option<IpAddr>, usize>>,
    on_disk: Arc<OnDisk>,
}

/// One body that comes; it counts until this is dropped.
#[derive(Debug)]
pub struct Coming {
    bodies: Arc<Bodies>,
    from: Option<IpAddr>,
}

impl Bodies {
    /// One more body from this address.
    ///
    /// # Errors
    ///
    /// [`TooMany`] when the address or the site has as many as it gets.
    pub fn one_from(self: &Arc<Bodies>, address: Option<IpAddr>, most: Most) -> Result<Coming, TooMany> {
        let from = address.map(address_key);
        let mut coming = self.coming.lock().unwrap_or_else(PoisonError::into_inner);
        if coming.get(&from).copied().unwrap_or(0) >= most.of_an_address {
            return Err(TooMany::OfTheAddress);
        }
        if coming.values().sum::<usize>() >= most.of_a_site {
            return Err(TooMany::OfTheSite);
        }
        *coming.entry(from).or_default() += 1;
        Ok(Coming { bodies: Arc::clone(self), from })
    }

    /// The space on the disk for one more body: none yet. `all` counts the bodies of all sites.
    #[must_use]
    pub fn space(&self, all: &Arc<OnDisk>, most: MostBytes) -> Space {
        Space { all: Arc::clone(all), site: Arc::clone(&self.on_disk), most, held: 0 }
    }
}

impl Drop for Coming {
    fn drop(&mut self) {
        let mut coming = self.bodies.coming.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = coming.get_mut(&self.from) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                coming.remove(&self.from);
            }
        }
    }
}

#[cfg(test)]
#[path = "bodies_test.rs"]
mod tests;
