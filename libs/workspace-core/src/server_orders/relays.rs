//! The order that sets the relays of a mail server.

use std::num::NonZeroU16;

pub use azlin_root::mail::relays::OldRelays;
use azlin_root::{
    mail::{
        relays::{Relay, Relays, Tls},
        Done, Order,
    },
    names::{DnsName, Host},
};
use azlin_orders::SecretText;

use super::{Known, OwnedServer, Rng};
use crate::{
    mail_relay::RelayEntry,
    mail_settings::Security,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// A relay with its key.
#[derive(Clone, Copy)]
pub struct Active<'a> {
    pub entry: &'a RelayEntry,
    pub secret: &'a Secret,
}

impl std::fmt::Debug for Active<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Active").field("domain", &self.entry.domain).finish_non_exhaustive()
    }
}

impl Active<'_> {
    fn relay(&self) -> Outcome<Relay> {
        let RelayEntry { domain, preset: _, host, port, security, username } = self.entry;
        let unfit = |field: &str| Words::new("azworkspace-relay-setup-invalid").arg("field", field);
        Ok(Relay {
            domain: DnsName::try_from(domain.clone()).map_err(|_| unfit("domain"))?,
            host: Host::try_from(host.as_str()).map_err(|_| unfit("host"))?,
            port: NonZeroU16::new(*port).ok_or_else(|| unfit("port"))?,
            tls: match security {
                Security::Tls => Tls::FromTheStart,
                Security::Starttls => Tls::StartTls,
            },
            user: username.clone(),
            password: SecretText::new(self.secret.expose().to_string()),
        })
    }
}

impl OwnedServer<'_> {
    /// The mail of these domains goes through their relays from now on, and the mail of all others goes directly.
    ///
    /// # Errors
    ///
    /// `azworkspace-relay-setup-invalid`, `azworkspace-relay-plan-unsafe` when they are no list for the server, the words of the connection, or
    /// `azworkspace-orders-<reason>`.
    pub fn set_relays(&self, known: &mut Known, relays: &[Active<'_>], rng: &mut dyn Rng) -> Outcome<OldRelays> {
        let relays = relays.iter().map(Active::relay).collect::<Outcome<Vec<Relay>>>()?;
        let relays = Relays::try_from(relays).map_err(|_| Words::new("azworkspace-relay-plan-unsafe"))?;
        let sent = self.mail(known, Order::SetRelays { relays }, rng);
        let Done::Relays(old) = self.mail_done("", sent)? else { return Err(self.no_answer()) };
        Ok(old)
    }
}

#[cfg(test)]
#[path = "relays_test.rs"]
mod relays_test;
