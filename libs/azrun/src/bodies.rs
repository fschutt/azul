//! The bodies that still come. A visitor who sends his slowly holds a connection of the site and the version that let him in, but no place of the
//! app: that is taken when the body is there. So that a few of them take neither all connections nor the time of a version that is on its way out,
//! a body has a least speed ([`crate::http::Paced`]), and one address and one site have only so many of them at the same moment.

use std::{
    collections::BTreeMap,
    net::IpAddr,
    sync::{Arc, Mutex, PoisonError},
};

use crate::address::address_key;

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
    /// The sentence for the visitor.
    pub fn sentence(self) -> &'static str {
        match self {
            TooMany::OfTheAddress => "too many uploads from your address are on their way: try again when they are done",
            TooMany::OfTheSite => "this site has as many uploads on their way as one site gets: try again in a moment",
        }
    }
}

/// The bodies of the visitors of one site, by the address they come from. `None` is a visitor whose address the proxy did not tell.
#[derive(Debug, Default)]
pub struct Bodies {
    coming: Mutex<BTreeMap<Option<IpAddr>, usize>>,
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
