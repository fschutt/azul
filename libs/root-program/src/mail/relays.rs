//! The relays through which the mail server sends the mail of some domains. The mail of every other domain goes directly to the server of who gets it.

use std::{collections::BTreeSet, num::NonZeroU16};

use azlin_orders::SecretText;
use serde::{Deserialize, Serialize};

use crate::names::{DnsName, Host};

pub const RELAYS_MOST: usize = 64;
/// Characters.
pub const USER_MOST: usize = 256;
/// Characters.
pub const SECRET_MOST: usize = 512;

/// All relays of a mail server, each for another domain.
///
/// An order always has the whole list, so a relay that is not in it is one that goes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Relay>", into = "Vec<Relay>")]
pub struct Relays(Vec<Relay>);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relay {
    /// The mail from the addresses of this domain goes through the relay.
    pub domain: DnsName,
    pub host: Host,
    pub port: NonZeroU16,
    pub tls: Tls,
    pub user: String,
    #[serde(with = "azlin_orders::secret")]
    pub password: SecretText,
}

/// How a connection to a relay is protected. There is no way without, and a certificate that is not valid ends the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tls {
    FromTheStart,
    StartTls,
}

/// Why some relays are no list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoRelays {
    TooMany,
    /// Two are for one domain.
    Twice,
    /// The name or the password for the relay is empty, too long, or has a character in it that no keyboard types.
    SignIn,
}

impl std::fmt::Display for NoRelays {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NoRelays::TooMany => "more relays than a list holds",
            NoRelays::Twice => "two relays for one domain",
            NoRelays::SignIn => "no name and password for a relay",
        })
    }
}

impl std::error::Error for NoRelays {}

impl TryFrom<Vec<Relay>> for Relays {
    type Error = NoRelays;

    fn try_from(relays: Vec<Relay>) -> Result<Relays, NoRelays> {
        if relays.len() > RELAYS_MOST {
            return Err(NoRelays::TooMany);
        }
        if relays.iter().map(|relay| &relay.domain).collect::<BTreeSet<_>>().len() != relays.len() {
            return Err(NoRelays::Twice);
        }
        let fits = |text: &str, most: usize| !text.is_empty() && text.chars().take(most + 1).count() <= most && !text.chars().any(char::is_control);
        if relays.iter().any(|relay| !fits(&relay.user, USER_MOST) || !fits(relay.password.expose(), SECRET_MOST)) {
            return Err(NoRelays::SignIn);
        }
        Ok(Relays(relays))
    }
}

impl From<Relays> for Vec<Relay> {
    fn from(relays: Relays) -> Vec<Relay> {
        relays.0
    }
}

impl Relays {
    pub fn iter(&self) -> std::slice::Iter<'_, Relay> {
        self.0.iter()
    }
}

/// What became of the relays that are not in the list any more. The mail server holds their passwords as long as they are there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OldRelays {
    Gone,
    /// No mail goes through them, and at least one is still in the settings of the mail server. The same order again takes it out.
    Stay,
}

#[cfg(test)]
#[path = "relays_test.rs"]
mod relays_test;
