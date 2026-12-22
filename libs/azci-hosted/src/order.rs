//! The client's side: what it asks for, and what it believes of the answer.
//!
//! The client trusts the release key and nothing else. The entry may name a server; its address and its key come from the
//! signed list, and a ticket or a placement that is not about this job is no answer. So a false entry can refuse a job, and
//! cannot send its files anywhere.

use azlin_contract::credits::{CreditsRefusal, HoldRequest};
use azlin_credits::server::ticket::Ticket;

use crate::{
    entry::{PlaceAnswer, PlaceRequest},
    gate::Offer,
    is_spec_digest,
    nodes::{Node, NodeList},
    placement::Placement,
};

/// The exit code of a refusal for money: the balance, a limit.
pub const EXIT_SPEND: u8 = 9;
/// The exit code of every other refusal.
pub const EXIT_REFUSED: u8 = 2;
/// The longest a job may run on a hosted server, in seconds.
pub const MAX_LEASE_S: u64 = azlin_credits::server::config::MAX_LEASE_S;

/// A job that is to run on a hosted server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub account: String,
    pub project: String,
    /// The id of this run. The same id asked again is the same hold.
    pub job: String,
    pub class: String,
    pub spec: String,
    /// What it is expected to use, and whether that comes from earlier runs of it.
    pub cpu_s: u64,
    pub known: bool,
    pub lease_s: u64,
}

/// A refusal, as `azci` ends with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub exit: u8,
    pub line: String,
    /// The same request may work later.
    pub later: bool,
}

/// A job that has its server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub node: Node,
    pub hold: String,
    /// The most it can cost.
    pub cap_micros: u64,
    pub currency: String,
    /// What the server is shown with the job.
    pub offer: Offer,
}

impl Order {
    /// The body of the hold, to be signed as `POST /v1/credits/hold`, and the entry's request around it.
    ///
    /// # Errors
    /// An order nobody could take.
    pub fn request(&self) -> Result<(String, PlaceRequest), String> {
        if !is_spec_digest(&self.spec) {
            return Err("the job has no digest".into());
        }
        if self.lease_s == 0 || self.lease_s > MAX_LEASE_S {
            return Err(format!("a job on a hosted server runs {} hours at the most", MAX_LEASE_S / 3600));
        }
        let hold = serde_json::to_string(&HoldRequest {
            account: self.account.clone(),
            project: self.project.clone(),
            job: self.job.clone(),
            class: self.class.clone(),
            cpu_s: self.cpu_s.max(1),
            egress_bytes: 0,
            known: self.known,
            lease_s: self.lease_s,
        })
        .map_err(|e| e.to_string())?;
        Ok((hold.clone(), PlaceRequest { spec: self.spec.clone(), hold }))
    }

    /// Reads the entry's answer against the signed list. `device`: this machine.
    ///
    /// # Errors
    /// The refusal, or why the answer is not believed.
    pub fn placed(&self, list: &NodeList, device: &str, status: u16, body: &[u8], now_s: u64) -> Result<Placed, Refused> {
        if !(200..300).contains(&status) {
            return Err(refusal(status, body));
        }
        let wrong = |what: &str| Refused { exit: EXIT_REFUSED, line: format!("The answer of {} is not believed: {what}.", crate::NAME), later: false };
        let answer: PlaceAnswer = serde_json::from_slice(body).map_err(|_| wrong("it does not read"))?;
        let node = list.node(&answer.node).ok_or_else(|| wrong("the server is not on the signed list"))?;
        let hold = &answer.hold;
        let ticket = Ticket::open(&hold.ticket, &hold.signature, list.ticket.suite, &list.ticket.keys, now_s)
            .ok_or_else(|| wrong("the ticket does not verify"))?;
        let placement = Placement::open(&answer.placement, &answer.placement_signature, &list.entry, now_s)
            .ok_or_else(|| wrong("the placement does not verify"))?;
        if ticket.class != self.class || node.class != self.class {
            return Err(wrong("the server is of another kind"));
        }
        if placement.hold != ticket.hold || placement.node != node.id || placement.device != device || placement.spec != self.spec {
            return Err(wrong("it is about another job"));
        }
        Ok(Placed {
            node: node.clone(),
            hold: ticket.hold,
            cap_micros: ticket.cap_micros,
            currency: ticket.currency,
            offer: Offer {
                ticket: answer.hold.ticket,
                signature: answer.hold.signature,
                placement: answer.placement,
                placement_signature: answer.placement_signature,
            },
        })
    }
}

/// A refusal of the entry or of the token server behind it. 402 is money: the balance or a limit.
fn refusal(status: u16, body: &[u8]) -> Refused {
    let later = status == 429 || status >= 500;
    match serde_json::from_slice::<CreditsRefusal>(body) {
        Ok(why) => Refused { exit: if status == 402 { EXIT_SPEND } else { EXIT_REFUSED }, line: why.message, later },
        Err(_) => Refused { exit: EXIT_REFUSED, line: format!("{} answered {status}.", crate::NAME), later },
    }
}

#[cfg(test)]
#[path = "order_test.rs"]
mod tests;
