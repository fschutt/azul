//! A storage operator other than Azlin, as the network of this device sees it: the hosts its drives and its token
//! server run on, and the keys its prices are signed with.
//!
//! An [`OperatorTrust`] is made from an operator's card after the card's signature was checked (`operators.rs` of
//! azlin-appkit-config, the only caller: `token_server_gate` counts it). A transport made for one is of the class
//! [`crate::trust::TrustClass::Operator`]: it sends to the hosts of that card and to no other, so neither
//! `drives.json` nor a node list nor an answer of the operator can send a signed request or a drive token elsewhere.
//!
//! The test cluster of a developer (`azctl dev up`) is an operator marked [`OperatorTrust::is_test`]. It is reached on
//! this computer only: `127.0.0.1`, `::1` and `localhost`. An operator that is no test cluster never is.

use std::fmt;

use azul_crypto::{registry::SUITE_STRONG_1024, sig::VerifyKeys};
use base64::{engine::general_purpose::STANDARD, Engine as _};

use crate::trust::{host_of_url, https_only, is_azlin_host, is_https};

/// The most host rules of one card.
pub const MAX_OPERATOR_HOSTS: usize = 16;
/// The most price keys of one card: the current one, the next, and the one before. One is 2,624 bytes long.
pub const MAX_PRICE_KEYS: usize = 3;
/// The hex digits of an operator's id.
pub const OPERATOR_ID_HEX: usize = 64;

/// A public key an operator signs its price ladder with: of suite 3, Ed25519 and ML-DSA-87, and a ladder counts only when both
/// signed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceKey {
    /// The key's generation: a signed ladder names it.
    pub generation: u32,
    pub key: VerifyKeys,
}

impl PriceKey {
    /// The key of `generation` with the public half `text`, base64.
    ///
    /// # Errors
    ///
    /// The text is no public key of suite 3.
    pub fn read(generation: u32, text: &str) -> Result<PriceKey, String> {
        let bytes = STANDARD
            .decode(text.trim())
            .map_err(|_| format!("the price key {generation} is no base64"))?;
        let key = VerifyKeys::from_bytes(SUITE_STRONG_1024, &bytes)
            .map_err(|_| format!("the price key {generation} has the wrong length"))?;
        Ok(PriceKey { generation, key })
    }
}

/// Where the requests of one operator's drives may go, and whose prices are its own.
#[derive(Clone, PartialEq, Eq)]
pub struct OperatorTrust {
    id: String,
    name: String,
    token_server: String,
    hosts: Vec<String>,
    test: bool,
    price_keys: Vec<PriceKey>,
}

impl fmt::Debug for OperatorTrust {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OperatorTrust")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("token_server", &self.token_server)
            .field("test", &self.test)
            .finish_non_exhaustive()
    }
}

/// Whether `host` (as [`host_of_url`] gives it) is this computer under one of the names no name server is asked for.
#[must_use]
pub fn is_this_computer(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "::1" | "localhost")
}

/// Whether `rule` may stand in a card: a host name (`storage.example.com`) or, with a dot in front, every name below
/// one (`.nodes.example.com`). Two labels at least, no address, no name of this computer, no Azlin host.
///
/// # Errors
///
/// Why not, as a sentence.
pub fn check_host_rule(rule: &str) -> Result<(), String> {
    let name = rule.strip_prefix('.').unwrap_or(rule);
    let label_ok = |label: &str| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    let labels: Vec<&str> = name.split('.').collect();
    let last_is_a_name = labels
        .last()
        .is_some_and(|l| l.bytes().any(|b| b.is_ascii_lowercase()));
    if name.len() > 253
        || labels.len() < 2
        || !labels.iter().all(|l| label_ok(l))
        || !last_is_a_name
    {
        return Err(format!("{rule:?} is no host name (storage.example.com, or .nodes.example.com for every name below)"));
    }
    if matches!(
        labels.last(),
        Some(&"localhost" | &"localdomain" | &"local")
    ) {
        return Err(format!(
            "{rule} is a name of this computer or of a home network, not of an operator"
        ));
    }
    if is_azlin_host(name) {
        return Err(format!(
            "{rule} is an Azlin host: it is no other operator's"
        ));
    }
    Ok(())
}

impl OperatorTrust {
    /// The operator `id` (64 hex digits: the hash of its public keys) called `name`, whose token server is at
    /// `token_server` and whose storage is at `hosts` ([`check_host_rule`]; the token server's own host is always one of
    /// them). `test`: the test cluster of this computer; its card names no hosts.
    ///
    /// # Errors
    ///
    /// An id that is none, an address that is no plain `https://host[:port]` (a test cluster: `http://127.0.0.1:port`),
    /// a host rule that may not stand in a card, too many of them.
    pub fn new(
        id: &str,
        name: &str,
        token_server: &str,
        hosts: &[String],
        test: bool,
        price_keys: Vec<PriceKey>,
    ) -> Result<OperatorTrust, String> {
        let id_ok = id.len() == OPERATOR_ID_HEX
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !id_ok {
            return Err(String::from("the operator has no id"));
        }
        if hosts.len() > MAX_OPERATOR_HOSTS || price_keys.len() > MAX_PRICE_KEYS {
            return Err(format!(
                "a card names at most {MAX_OPERATOR_HOSTS} hosts and {MAX_PRICE_KEYS} price keys"
            ));
        }
        let token_server = token_server.trim();
        let (scheme, authority) = token_server
            .split_once("://")
            .ok_or_else(|| format!("{token_server:?} is no address of a token server"))?;
        let plain = !authority.is_empty() && !authority.contains(['/', '?', '#', '@', '\\', '%']);
        let host = host_of_url(token_server).filter(|_| plain).ok_or_else(|| {
            format!("{token_server:?} is no address of a token server (https://token.example.com)")
        })?;
        let mut rules = Vec::new();
        if test {
            if !is_this_computer(&host) || !hosts.is_empty() {
                return Err(String::from("a test cluster runs on this computer (http://127.0.0.1:8081) and names no hosts"));
            }
            if scheme != "http" && scheme != "https" {
                return Err(format!("{token_server:?} is no web address"));
            }
        } else {
            if scheme != "https" {
                return Err(format!(
                    "{token_server:?}: a token server is reached over https://"
                ));
            }
            for rule in hosts {
                check_host_rule(rule)?;
                rules.push(rule.clone());
            }
            check_host_rule(&host)?;
            if !rules.contains(&host) {
                rules.push(host);
            }
        }
        Ok(OperatorTrust {
            id: id.to_string(),
            name: name.to_string(),
            token_server: token_server.to_string(),
            hosts: rules,
            test,
            price_keys,
        })
    }

    /// The operator's id: the hash of its public keys, 64 hex digits.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The name on its card.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The one address its drive tokens go to.
    #[must_use]
    pub fn token_server(&self) -> &str {
        &self.token_server
    }

    /// The hosts its drives may be on.
    #[must_use]
    pub fn hosts(&self) -> &[String] {
        &self.hosts
    }

    /// The test cluster of this computer.
    #[must_use]
    pub fn is_test(&self) -> bool {
        self.test
    }

    /// The keys its prices are signed with.
    #[must_use]
    pub fn price_keys(&self) -> &[PriceKey] {
        &self.price_keys
    }

    /// Whether an address from a node list may stand in for `host` when its name does not answer: for a host of the card
    /// only, whose certificate the connection checks all the same. Never for the test cluster: it is this computer, and
    /// speaks without encryption.
    #[must_use]
    pub fn takes_addresses_for(&self, host: &str) -> bool {
        let url = format!("https://{host}/");
        !self.test && host_of_url(&url).as_deref() == Some(host) && self.admits(&url).is_ok()
    }

    /// Whether a request for `url` may leave through this operator's transport.
    ///
    /// # Errors
    ///
    /// Why not, as a sentence (the host only: a URL may hold a password).
    pub fn admits(&self, url: &str) -> Result<(), String> {
        let Some(host) = host_of_url(url) else {
            return Err(String::from("the request names no host"));
        };
        if self.test {
            return if is_this_computer(&host) {
                Ok(())
            } else {
                Err(format!(
                    "{host} is not this computer: a test cluster is reached here only"
                ))
            };
        }
        if !is_https(url) {
            return Err(https_only(&host));
        }
        let named = self.hosts.iter().any(|rule| match rule.strip_prefix('.') {
            Some(_) => host.len() > rule.len() && host.ends_with(rule.as_str()),
            None => host == *rule,
        });
        if named {
            Ok(())
        } else {
            Err(format!(
                "{host} is not on the card of {}: nothing is sent there",
                self.name
            ))
        }
    }
}

#[cfg(test)]
#[path = "operator_test.rs"]
mod operator_test;
