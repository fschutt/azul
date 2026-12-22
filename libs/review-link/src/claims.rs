//! Who drives which screen of this computer. A screen belongs to the person in front of it. Another computer of the session may claim it:
//! one of the user's own gets it at once, another person's after a yes. Nobody shows a page on a screen without holding it, one computer
//! holds a screen at a time, and the person in front of it takes it back whenever he likes.

use std::collections::BTreeMap;

use crate::access::{ScreenId, TrustGroup};

/// What a claim came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claim {
    /// The screen is the claimer's now; `from` held it before and has to be told, and `waited` has asked for it and does not get it.
    Granted { from: Option<String>, waited: Option<String> },
    /// The person at the screen is to be asked.
    Asked,
    /// Somebody else drives the screen or is being asked about it.
    Busy,
}

/// The claims on the screens of this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Claims {
    held: BTreeMap<ScreenId, Holder>,
    asked: Option<(ScreenId, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Holder {
    peer: String,
    group: TrustGroup,
}

impl Claims {
    /// `peer`, which is in `group`, claims `screen` (one that exists: the caller looked).
    pub fn claim(&mut self, screen: ScreenId, peer: &str, group: TrustGroup) -> Claim {
        let holder = self.held.get(&screen);
        if holder.is_some_and(|h| h.peer == peer) {
            return Claim::Granted { from: None, waited: None };
        }
        match group {
            TrustGroup::MyDevices => {
                let from = self.held.insert(screen, Holder { peer: peer.to_string(), group }).map(|h| h.peer);
                let waited = self.asked.take_if(|(s, _)| *s == screen).map(|(_, p)| p);
                Claim::Granted { from, waited }
            }
            TrustGroup::Collaborator if holder.is_some() => Claim::Busy,
            TrustGroup::Collaborator => match &self.asked {
                Some((s, p)) if *s == screen && p == peer => Claim::Asked,
                Some(_) => Claim::Busy,
                None => {
                    self.asked = Some((screen, peer.to_string()));
                    Claim::Asked
                }
            },
        }
    }

    /// The question that waits for the person: the screen and who wants it.
    #[must_use]
    pub fn question(&self) -> Option<(ScreenId, &str)> {
        self.asked.as_ref().map(|(s, p)| (*s, p.as_str()))
    }

    /// The person answered the question; who asked and whether the screen is theirs now.
    pub fn answer(&mut self, yes: bool) -> Option<(ScreenId, String)> {
        let (screen, peer) = self.asked.take()?;
        if yes {
            self.held.insert(screen, Holder { peer: peer.clone(), group: TrustGroup::Collaborator });
        }
        Some((screen, peer))
    }

    /// Who drives `screen` (`None`: the person in front of it).
    #[must_use]
    pub fn holder(&self, screen: ScreenId) -> Option<&str> {
        self.held.get(&screen).map(|h| h.peer.as_str())
    }

    /// Whether `peer` may show pages on `screen`.
    #[must_use]
    pub fn may_drive(&self, screen: ScreenId, peer: &str) -> bool {
        self.holder(screen) == Some(peer)
    }

    /// `peer` lets go of `screen`, or no longer wants it. Whether it held it.
    pub fn release(&mut self, screen: ScreenId, peer: &str) -> bool {
        if self.asked.as_ref().is_some_and(|(s, p)| *s == screen && p == peer) {
            self.asked = None;
        }
        if self.may_drive(screen, peer) {
            self.held.remove(&screen);
            return true;
        }
        false
    }

    /// The person in front of `screen` takes it back; who held it.
    pub fn take_back(&mut self, screen: ScreenId) -> Option<String> {
        self.held.remove(&screen).map(|h| h.peer)
    }

    /// `peer` is gone (left, lost, forgotten): what it held is free, its question is no question any more.
    pub fn gone(&mut self, peer: &str) -> Vec<ScreenId> {
        if self.asked.as_ref().is_some_and(|(_, p)| p == peer) {
            self.asked = None;
        }
        let freed: Vec<ScreenId> = self.held.iter().filter(|(_, h)| h.peer == peer).map(|(s, _)| *s).collect();
        self.held.retain(|_, h| h.peer != peer);
        freed
    }

    /// The screens there are now: a claim on another one has nothing left to hold.
    pub fn keep_only(&mut self, screens: &[ScreenId]) {
        self.held.retain(|s, _| screens.contains(s));
        if self.asked.as_ref().is_some_and(|(s, _)| !screens.contains(s)) {
            self.asked = None;
        }
    }
}

#[cfg(test)]
#[path = "claims_test.rs"]
mod claims_test;
