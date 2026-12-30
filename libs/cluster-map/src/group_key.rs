//! The first identity key of a metadata group, on its way from the server that made it into the map (`azlin-group-identity-v1`).
//!
//! The identity key certifies the keys that sign credentials. So whoever could put his own key into the map could sign in as everybody.
//! The first server of a cluster makes the key, and only the public half leaves it. The server signs that half with the key of its links,
//! whose name the map has ([`crate::map::Server::link`]), or, before there is a map, the row that the operator has signed.
//!
//! ```text
//! server 1:  {"cluster":"eu1","server":1,"group":0,"key":"..","made":1760000000}   signed with its link key
//! azctl:     is it the link key of server 1?  -->  the operator compares the check code  -->  the next map names the key
//! ```
//!
//! How the text travels does not matter: the control database may carry it, and it can change nothing in it.

use std::fmt;

use azul_crypto::rng::OsRng;
use azul_crypto::sig::{self, SigningKeys};
use azul_crypto::{CryptoError, Policy};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::keys::{PublicKeys, Purpose};
use crate::map::{Server, ServerId, ServerState};
use crate::names::ClusterName;

/// The most bytes of the signed text. A key has 3,500 in base64.
pub const MAX_TEXT: usize = 8 * 1024;

/// The public half of an identity key, and who made it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Made {
    pub cluster: ClusterName,
    /// The server that made it.
    pub server: ServerId,
    /// The number of the metadata group, as in [`crate::map::GroupKey::group`].
    pub group: u16,
    pub key: PublicKeys,
    /// When, unix seconds. For people.
    pub made: i64,
}

/// [`Made`] with the signature of its server.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    /// [`Made`] as JSON, in its one form.
    body: String,
    /// The public half of the server's key for its links.
    by: PublicKeys,
    /// Both signatures of suite 3 over the bytes of `body`, base64.
    sig: String,
}

/// Why a text gets into no map.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotMade {
    #[error("the text is longer than {MAX_TEXT} bytes")]
    TooLong,
    #[error("server {server} has another key for its links than the one that signed")]
    AnotherKey { server: ServerId },
    #[error("server {server} was removed from the cluster")]
    Removed { server: ServerId },
    #[error("the signature of server {server} does not hold")]
    BadSignature { server: ServerId },
    /// The signature holds, and the text is one that this program does not read: a newer server made it.
    #[error("server {server} signed a text that this program does not read: {why}")]
    Unreadable { server: ServerId, why: String },
    #[error("server {server} signed it for cluster {cluster}")]
    OtherCluster {
        server: ServerId,
        cluster: ClusterName,
    },
    #[error("server {server} signed it in the name of server {named}")]
    OtherServer { server: ServerId, named: ServerId },
}

impl Made {
    /// The text that is signed.
    fn text(&self) -> String {
        // a struct of numbers and names always has a JSON form
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Signs it with the server's key for its links.
    ///
    /// # Errors
    /// The random source fails, or the key is of another suite.
    pub fn sign(&self, link: &SigningKeys) -> Result<Signed, CryptoError> {
        let body = self.text();
        let by = PublicKeys::from_bytes(&link.verify_keys().to_bytes())
            .map_err(|_| CryptoError::BadKey("link"))?;
        let domain = Purpose::GroupIdentity.domain();
        let policy = Policy::strongest();
        let set = sig::sign(&policy, link, domain, body.as_bytes(), &mut OsRng)?;
        Ok(Signed {
            body,
            by,
            sig: STANDARD.encode(set.to_bytes()),
        })
    }
}

impl Signed {
    /// What `server` of `cluster` says that it made. `server` comes from the newest map, or before there is one, from the row of the server
    /// with the operator's signature.
    ///
    /// # Errors
    /// Why it gets into no map.
    pub fn check(&self, cluster: ClusterName, server: &Server) -> Result<Made, NotMade> {
        let id = server.id;
        if self.body.len() > MAX_TEXT {
            return Err(NotMade::TooLong);
        }
        match server.state {
            ServerState::Member => {}
            ServerState::Removed => return Err(NotMade::Removed { server: id }),
        }
        if self.by.link_id() != server.link {
            return Err(NotMade::AnotherKey { server: id });
        }
        self.by
            .verify(Purpose::GroupIdentity, self.body.as_bytes(), &self.sig)
            .map_err(|_| NotMade::BadSignature { server: id })?;
        let made: Made = serde_json::from_str(&self.body).map_err(|e| NotMade::Unreadable {
            server: id,
            why: e.to_string(),
        })?;
        if made.text() != self.body {
            return Err(NotMade::Unreadable {
                server: id,
                why: "it is not in its one form".to_string(),
            });
        }
        if made.cluster != cluster {
            return Err(NotMade::OtherCluster {
                server: id,
                cluster: made.cluster,
            });
        }
        if made.server != id {
            return Err(NotMade::OtherServer {
                server: id,
                named: made.server,
            });
        }
        Ok(made)
    }
}

impl fmt::Debug for Signed {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "Signed(.. by {})", self.by.link_id())
    }
}

#[cfg(test)]
#[path = "group_key_test.rs"]
mod tests;
