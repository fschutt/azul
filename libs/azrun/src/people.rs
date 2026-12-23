//! Who goes first when several requests wait for a place of an app: somebody who writes, and somebody whom the app knows. A reader gets most pages
//! from the memory of the proxy.
//!
//! Whom an app knows is seen from its answers: who writes something, signs in or puts something into a cart gets a cookie for it, and a request that
//! comes with a cookie of this name is one of somebody who did. A site names the cookies of its sign-in in `run.cookies`, so they count from the first
//! request on, also after a start of the runner.

use std::{
    collections::VecDeque,
    sync::{Mutex, PoisonError},
};

use azlin_sdt::sitemeta_run::{glob_matches, Cookies};

use crate::{gate::Rank, http::Request};

/// The names that are remembered. An app that makes up a new one each time loses its oldest.
const MOST_NAMES: usize = 32;
/// The longest name that is remembered.
const LONGEST: usize = 200;

/// Whether a request with this method may change something.
fn writes(request: &Request) -> bool {
    !matches!(request.method.as_str(), "GET" | "HEAD" | "OPTIONS")
}

/// The cookies by which one version of an app knows somebody.
#[derive(Debug, Default)]
pub struct People {
    /// The ones that the site names.
    named: Vec<String>,
    /// The ones that came with an answer to somebody who wrote, the last one at the end.
    given: Mutex<VecDeque<String>>,
}

impl People {
    #[must_use]
    pub fn new(cookies: &Cookies) -> People {
        People { named: cookies.person.clone(), given: Mutex::default() }
    }

    /// The rank of a request at the gate.
    #[must_use]
    pub fn rank(&self, request: &Request) -> Rank {
        let of = |wanted: &'static str| request.headers.iter().filter(move |(name, _)| name.eq_ignore_ascii_case(wanted)).map(|(_, value)| value.as_str());
        if writes(request) || of("authorization").next().is_some() {
            return Rank::First;
        }
        let given = self.given.lock().unwrap_or_else(PoisonError::into_inner);
        let is_known = |name: &str| given.iter().any(|given| given == name) || self.named.iter().any(|pattern| glob_matches(pattern, name));
        let mut names = of("cookie").flat_map(|line| line.split(';')).filter_map(|pair| pair.split_once('=')).map(|(name, _)| name.trim());
        if names.any(is_known) {
            Rank::First
        } else {
            Rank::Reader
        }
    }

    /// The app answered: the names of the cookies in an answer to somebody who wrote are remembered.
    pub fn answered(&self, request: &Request, headers: &[(String, String)]) {
        if !writes(request) {
            return;
        }
        let lines = headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("set-cookie"));
        for name in lines.filter_map(|(_, line)| line.split_once('=')).map(|(name, _)| name.trim()).filter(|name| !name.is_empty() && name.len() <= LONGEST) {
            let mut given = self.given.lock().unwrap_or_else(PoisonError::into_inner);
            given.retain(|given| given != name);
            given.push_back(name.to_string());
            if given.len() > MOST_NAMES {
                given.pop_front();
            }
        }
    }
}

#[cfg(test)]
#[path = "people_test.rs"]
mod tests;
