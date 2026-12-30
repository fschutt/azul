//! What a server has sent beside "you have no right any more", until somebody checks it.
//!
//! Example: Carl takes Anna's laptop out of the team. The next answer to the laptop is `revoked`, and behind it come the entry that Carl has
//! signed and the entries that made him an admin. Any question can bring this answer, also `hello`, so it is kept here. A server alone could
//! say `revoked` to every computer of a company. So nothing is deleted before these entries are checked, and that is the work of `proof`.

use std::{collections::BTreeMap, sync::Mutex};

use azlin_seams::SpaceId;
use azlin_wire::{
    claimed::Claimed,
    refuse::{Forbidden, ProofSent, Refusal, Revoked, WhyForbidden},
    values::Setting,
    verbs::RightProof,
};

use crate::{client::Client, turns::held};

/// The most ends that are kept. A server can make up any number of spaces.
const MOST: usize = 1_024;

/// Where a right has ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EndOf {
    /// In the whole account: the device was taken out, or its person.
    Account,
    Space(SpaceId),
}

/// The last proof of each end that a server has sent.
#[derive(Debug, Default)]
pub(crate) struct ShownEnds(Mutex<BTreeMap<EndOf, Claimed<RightProof>>>);

impl ShownEnds {
    /// Takes the body of a refusal, when it is such a proof. Bytes that are none are like no proof: the device closes and deletes nothing.
    pub(crate) fn hears(&self, why: &Refusal, body: &[u8]) {
        let has_proof = matches!(
            why,
            Refusal::Revoked(Revoked {
                proof: ProofSent::Follows,
                ..
            }) | Refusal::Forbidden(Forbidden {
                why: WhyForbidden::Ended { .. }
            })
        );
        if !has_proof {
            return;
        }
        let Ok(proof) = Claimed::<RightProof>::read(body) else {
            return;
        };
        let of = match &proof.to_ask_next().space_head {
            Setting::Unset => EndOf::Account,
            Setting::Is(head) => EndOf::Space(head.told().space),
        };
        let mut ends = held(&self.0);
        if ends.len() < MOST || ends.contains_key(&of) {
            ends.insert(of, proof);
        }
    }

    /// The client speaks for another account from now on.
    pub(crate) fn forget(&self) {
        held(&self.0).clear();
    }
}

impl Client {
    /// The signed entries with which a server has shown that this device has no right any more. Nobody has checked them yet. `None`: no server
    /// has sent any since [`Client::sign_in`], so it is only a word, and the device closes and keeps everything.
    #[must_use]
    pub fn shown_end(&self, of: EndOf) -> Option<Claimed<RightProof>> {
        held(&self.pool.ends().0).get(&of).cloned()
    }
}

#[cfg(test)]
#[path = "ends_test.rs"]
mod tests;
