//! Which server runs a request of an app: a pure function of what is known about each server that could.
//!
//! The rules, in this order:
//!
//! 1. The best [`Fit`] wins, whatever the load: a server that has the same version ready, then one with another version. A server that
//!    cannot run the app is no offer at all.
//! 2. Of these, one that missed its last answer comes after the ones that did not.
//! 3. A visitor who has a cookie of the app goes to the server that set it, whatever the load: the app may know him there only ([`super::stay`]).
//! 4. The server that has the visitor keeps the request while it has a free place: passing it on costs a round trip.
//! 5. When it has none, the request goes to the least loaded server. Another server has to be less loaded by [`MARGIN`], because what is
//!    known about it is up to two seconds old.
//!
//! The load of a server is the greater of two shares: the requests of this site against the places of its app, and the requests of all
//! apps against the cores of the machine. A site that allows more requests than the machine has cores counts as the cores.

/// How well a server can answer a request, the best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    /// The same version is ready there.
    Same,
    /// Another version of the site is ready there.
    Other,
}

/// One server that could run the request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    /// The server that has the visitor.
    pub local: bool,
    pub fit: Fit,
    /// It missed the last answer: a server that hangs takes connections still, so it gets no request while another one can run it.
    pub doubtful: bool,
    /// The app set the cookies of this visitor there.
    pub knows: bool,
    /// The requests of this site that run there, and the places of its app.
    pub running: u32,
    pub places: u32,
    /// The requests of all apps that run there, and the cores of the machine.
    pub all_running: u32,
    pub cores: u32,
}

/// How much less loaded another server has to be, in thousandths.
pub const MARGIN: u64 = 125;

impl Offer {
    /// The load with one request more, in thousandths: 1000 is a server whose last place is taken by it.
    #[must_use]
    pub fn load(&self) -> u64 {
        let cores = u64::from(self.cores.max(1));
        let places = u64::from(self.places.max(1)).min(cores);
        let site = (u64::from(self.running) + 1) * 1000 / places;
        let all = (u64::from(self.all_running) + 1) * 1000 / cores;
        site.max(all)
    }
}

/// The offers in the order in which they are asked (the numbers are places in `offers`): the first runs the request, the next is asked
/// when it turns out that it cannot. `turn` is a number that changes with each request, so servers of the same load take turns.
#[must_use]
pub fn order(offers: &[Offer], turn: usize) -> Vec<usize> {
    let count = offers.len().max(1);
    let mut ranked: Vec<usize> = (0..offers.len()).collect();
    ranked.sort_by_key(|at| {
        let offer = &offers[*at];
        let load = offer.load();
        let weight = match (offer.local, load <= 1000) {
            (true, true) => 0,
            (true, false) => load,
            (false, _) => load + MARGIN,
        };
        (offer.fit, offer.doubtful, !offer.knows, weight, !offer.local, (at + turn) % count)
    });
    ranked
}

#[cfg(test)]
#[path = "choose_test.rs"]
mod tests;
