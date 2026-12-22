//! The hold ticket: what a node of Azlin needs before it takes a job. It names the hold, the cap,
//! the class, the two prices the cap is counted with and the end, and no account; the token server
//! signs it. It opens a hold for one node: the one that asks `start` first.

use azlin_contract::credits::TICKET_DOMAIN;
use azul_crypto::{policy::Policy, rng::OsRng, sig::{self, SigningKeys}, SuiteId};

use super::{hex, request::signed_by, unhex};
use crate::price::{ClassPrice, Prices};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    pub hold: String,
    pub cap_micros: u64,
    pub currency: String,
    pub class: String,
    pub cpu_s: u64,
    /// Billionths of a unit for a CPU second, and micro-units for a GiB sent out: the node stops
    /// the job before both together come to the cap.
    pub cpu_nanos: u64,
    pub egress_micros: u64,
    /// Unix seconds: the node stops the job here.
    pub expires_at: u64,
}

const FIRST_LINE: &str = "azlin-credits-hold 1";

impl Ticket {
    /// The text the signature covers.
    #[must_use]
    pub fn text(&self) -> String {
        format!(
            "{FIRST_LINE}\nhold={}\ncap_micros={}\ncurrency={}\nclass={}\ncpu_s={}\ncpu_nanos={}\negress_micros_per_gib={}\nexpires={}\n",
            self.hold, self.cap_micros, self.currency, self.class, self.cpu_s, self.cpu_nanos, self.egress_micros, self.expires_at
        )
    }

    /// Reads a ticket's text: every line, in its order, and nothing else.
    #[must_use]
    pub fn parse(text: &str) -> Option<Ticket> {
        let mut lines = text.strip_suffix('\n')?.split('\n');
        (lines.next()? == FIRST_LINE).then_some(())?;
        let mut field = |name: &str| lines.next()?.strip_prefix(name)?.strip_prefix('=').map(str::to_string);
        let ticket = Ticket {
            hold: field("hold")?,
            cap_micros: field("cap_micros")?.parse().ok()?,
            currency: field("currency")?,
            class: field("class")?,
            cpu_s: field("cpu_s")?.parse().ok()?,
            cpu_nanos: field("cpu_nanos")?.parse().ok()?,
            egress_micros: field("egress_micros_per_gib")?.parse().ok()?,
            expires_at: field("expires")?.parse().ok()?,
        };
        (lines.next().is_none() && ticket.text() == text).then_some(ticket)
    }

    /// What the job used of the cap so far. The node ends it before this passes `cap_micros`.
    #[must_use]
    pub fn used_micros(&self, cpu_s: u64, egress_bytes: u64) -> u64 {
        let prices = Prices {
            classes: vec![ClassPrice { class: self.class.clone(), nanos_per_cpu_s: self.cpu_nanos }],
            egress_micros_per_gib: self.egress_micros,
            ..Prices::default()
        };
        prices.run_cost(&self.class, cpu_s, egress_bytes).map_or(u64::MAX, |m| m.0)
    }

    /// Signs the ticket: its text and the signature set, hex.
    ///
    /// # Errors
    /// The key or the randomness failed.
    pub fn sign(&self, key: &TicketKey, now_s: u64) -> Result<(String, String), String> {
        let text = self.text();
        let policy = Policy::strongest().at(now_s);
        let set = sig::sign(&policy, &key.0, TICKET_DOMAIN, text.as_bytes(), &mut OsRng).map_err(|e| e.to_string())?;
        Ok((text, hex(&set.to_bytes())))
    }

    /// What a node does with a ticket: the signature against the server's public keys, and the end.
    #[must_use]
    pub fn open(text: &str, signature_hex: &str, suite: u16, keys_hex: &str, now_s: u64) -> Option<Ticket> {
        let signature = unhex(signature_hex, super::request::MAX_SIG_BYTES)?;
        if !signed_by(suite, keys_hex, TICKET_DOMAIN, text.as_bytes(), &signature, now_s) {
            return None;
        }
        Ticket::parse(text).filter(|t| now_s <= t.expires_at)
    }
}

/// The key the token server signs tickets with.
pub struct TicketKey(SigningKeys);

impl TicketKey {
    /// From the setting `<suite>:<hex of the seeds>`.
    ///
    /// # Errors
    /// What is wrong with it, without a character of it.
    pub fn parse(text: &str) -> Result<TicketKey, String> {
        let (suite, seeds) = text.trim().split_once(':').ok_or("the ticket key is <suite>:<hex>")?;
        let suite: u16 = suite.parse().map_err(|_| "the ticket key's suite is no number")?;
        let bytes = unhex(seeds, 16 << 10).ok_or("the ticket key's seeds are no hex")?;
        SigningKeys::from_bytes(SuiteId(suite), &bytes).map(TicketKey).map_err(|e| format!("the ticket key does not read: {e}"))
    }

    /// A new key of the strongest suite.
    ///
    /// # Errors
    /// The system gave no randomness.
    pub fn generate() -> Result<TicketKey, String> {
        let suite = azul_crypto::registry::SUITE_STRONG_1024;
        sig::sig_keygen(suite, &mut OsRng).map(|(_, k)| TicketKey(k)).map_err(|e| e.to_string())
    }

    /// The setting's text: secret.
    #[must_use]
    pub fn to_text(&self) -> String {
        format!("{}:{}", self.0.suite().0, hex(&self.0.to_bytes()))
    }

    /// The suite and the public keys, hex: what the nodes check tickets with.
    #[must_use]
    pub fn public(&self) -> (u16, String) {
        let keys = self.0.verify_keys();
        (keys.suite.0, hex(&keys.to_bytes()))
    }
}
