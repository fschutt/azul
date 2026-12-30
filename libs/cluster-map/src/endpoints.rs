//! Where a server finds the databases of the operator, and with which token (`azlin-endpoints-v1`): one signed text for each server.
//!
//! The operator can have his databases at a provider, and one day at another one. The servers must hear of that without the database
//! that is being left, and nobody but the operator may send them somewhere else. So a map key signs the list, and the servers hand the
//! texts of all servers on to each other, as they do with the map.
//!
//! ```text
//! cluster eu1, server 7, list 4
//!   ctl    libsql://ctl.example.net     read    token sealed to server 7
//!   fleet  libsql://fleet.example.org   write   token sealed to server 7
//!          libsql://fleet.example.net   read, while the first one does not answer, with a token of its own
//! ```
//!
//! - **Who may read a token.** Each one is sealed to the key of the one server that the newest map names ([`ServerSeal`]). The control
//!   database holds that key as well, and whoever writes there could put his own in its place; so its word alone is not enough.
//! - **Where a token may be sent.** Cluster, server, number, database and address stand in the seal of a token. Whoever stole a map key
//!   and copies the sealed token into a list with an address of his own has a token that opens for nobody.
//! - **Which list counts.** The higher number ([`DatabaseList::beside`]). Two lists with one number are a fault that the operator hears
//!   of, and the server keeps the one that it has.
//! - **When a server changes over.** Not here: it tries every address and every token of the new list first, and works with the old list
//!   until all of them answered.

use std::collections::BTreeMap;
use std::fmt;

/// The plan's table of who opens which database, for whoever makes a list or opens one.
pub use azlin_contract::dbtokens::{access, Database, Grant, Principal, Roots, TokenScope};
use azlin_contract::dbtokens::{
    Auth, DbDescriptor, DescriptorDocument, DescriptorError, DescriptorType, Fallback,
};
use azul_crypto::kem::KemPublic;
use azul_crypto::rng::OsRng;
use azul_crypto::{seal, CryptoError, Policy};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
pub use zeroize::Zeroizing;

use crate::keys::{MapKey, MapTrust, NotSigned, Purpose};
use crate::map::{ClusterMap, NoSeal, ServerId};
use crate::names::ClusterName;

/// The most bytes of one list. Five databases with one old address each need about 40 KiB: a sealed token is about 3 KiB in base64.
pub const MAX_LIST: usize = 256 * 1024;
/// The longest address.
pub const MAX_URL: usize = 512;
/// The first part of what a token is sealed with.
const TOKEN_CONTEXT: &str = "azlin-endpoints-token-v1";

/// The list of one server as it travels, as it lies in the control database and on the disk of a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedDatabases {
    /// The generation of the map key that signed it.
    pub key_gen: u32,
    /// Both signatures of suite 3 over the bytes of `body`, base64.
    pub sig: String,
    /// The list as JSON.
    pub body: String,
}

/// What stands in the signed text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    cluster: ClusterName,
    server: ServerId,
    number: u64,
    /// When the operator made it, unix seconds. For people: the number says which list counts.
    made: i64,
    databases: DescriptorDocument,
}

/// A list that a map key of this cluster signed. Its tokens are still sealed, so every server may hold the lists of all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseList {
    signed: SignedDatabases,
    cluster: ClusterName,
    server: ServerId,
    number: u64,
    made: i64,
    databases: BTreeMap<Database, DbDescriptor>,
}

// ---- the key of the one server --------------------------------------------------------------------------------------------------

/// The key that a token for one server is sealed to: the one that the map names.
#[derive(Debug, Clone)]
pub struct ServerSeal {
    cluster: ClusterName,
    server: ServerId,
    key: KemPublic,
}

/// Why no token is sealed for a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NoTokens {
    #[error("the map has no server {server}")]
    NotInMap { server: ServerId },
    #[error("server {server}: {why}")]
    NoSeal { server: ServerId, why: NoSeal },
    #[error("the name of the cluster in the map is not one")]
    NotACluster,
}

impl ServerSeal {
    /// `key` as the row of the server has it. It counts only when `map` names it, and the caller has checked `map` as the newest signed
    /// one.
    ///
    /// # Errors
    /// Another key than the map's, or a server that is not in the cluster or not any more.
    pub fn in_map(
        map: &ClusterMap,
        server: ServerId,
        key: KemPublic,
    ) -> Result<ServerSeal, NoTokens> {
        let row = map.server(server).ok_or(NoTokens::NotInMap { server })?;
        row.takes_secrets_by(&key)
            .map_err(|why| NoTokens::NoSeal { server, why })?;
        Ok(ServerSeal {
            cluster: ClusterName::parse(&map.cluster).map_err(|_| NoTokens::NotACluster)?,
            server,
            key,
        })
    }

    #[must_use]
    pub const fn server(&self) -> ServerId {
        self.server
    }
}

// ---- the tokens in the clear ----------------------------------------------------------------------------------------------------

/// How a program proves itself to a database. In the clear, so it exists on the operator's computer and in the memory of the one
/// server, and is never written or printed.
#[derive(Clone, PartialEq, Eq)]
pub enum OpenAuth {
    Bearer(Zeroizing<String>),
    Basic {
        user: String,
        password: Zeroizing<String>,
    },
}

impl fmt::Debug for OpenAuth {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenAuth::Bearer(_) => out.write_str("Bearer(..)"),
            OpenAuth::Basic { user, password: _ } => write!(out, "Basic({user}, ..)"),
        }
    }
}

/// One address with its token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenAddress {
    /// `libsql://` or `https://host:port`.
    pub url: String,
    pub roots: Roots,
    pub auth: OpenAuth,
}

/// What answers at an address. All three speak the same protocol; `turso` and `sqld` say whose program it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteKind {
    Libsql,
    Turso,
    Sqld,
}

impl RemoteKind {
    const fn descriptor(self) -> DescriptorType {
        match self {
            RemoteKind::Libsql => DescriptorType::Libsql,
            RemoteKind::Turso => DescriptorType::Turso,
            RemoteKind::Sqld => DescriptorType::Sqld,
        }
    }
}

/// Where one database is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenPlace {
    /// A file on the server itself, in a cluster of one server at home. Written `file:/var/lib/azlin/fleet.db`.
    OnServer { file: String },
    Remote {
        kind: RemoteKind,
        at: OpenAddress,
        /// Where a server reads while `at` does not answer, the first one first. It never writes there.
        older: Vec<OpenAddress>,
    },
}

// ---- the operator's side --------------------------------------------------------------------------------------------------------

/// A list before it is signed.
#[derive(Debug, Clone, Copy)]
pub struct Draft<'a> {
    /// Higher than that of every list this server ever got.
    pub number: u64,
    /// Now, unix seconds.
    pub made: i64,
    pub databases: &'a BTreeMap<Database, OpenPlace>,
}

/// Why a list was not made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotMade {
    #[error("the map key signs for cluster {key}, and the server is in cluster {server}")]
    OtherCluster {
        key: ClusterName,
        server: ClusterName,
    },
    #[error("the lists of a server are numbered from 1 on")]
    NoNumber,
    #[error("{0}")]
    Databases(#[from] DescriptorError),
    #[error("an address has more than {MAX_URL} bytes or a line break in it")]
    BadUrl,
    #[error("a token has no text")]
    NoToken,
    #[error("a list of {bytes} bytes, and {MAX_LIST} are read")]
    TooLong { bytes: usize },
    #[error("a token could not be sealed or the list not signed: {0}")]
    Crypto(CryptoError),
    #[error("the list could not be written: {0}")]
    Json(String),
}

impl SignedDatabases {
    /// The list of the server of `to`, with every token of `draft` sealed to it, signed by `key`.
    ///
    /// # Errors
    /// The list would be refused by the server (a database is missing or one too many, a bad address), or the key is of another
    /// cluster.
    pub fn make(
        draft: &Draft<'_>,
        to: &ServerSeal,
        key: &MapKey,
    ) -> Result<SignedDatabases, NotMade> {
        let cluster = key.issuer().cluster;
        if cluster != to.cluster {
            return Err(NotMade::OtherCluster {
                key: cluster,
                server: to.cluster,
            });
        }
        if draft.number == 0 {
            return Err(NotMade::NoNumber);
        }
        let mut databases = BTreeMap::new();
        for (db, place) in draft.databases {
            let slot = Slot {
                cluster: &cluster,
                server: to.server,
                number: draft.number,
                db: *db,
            };
            databases.insert(db.name().to_string(), slot.sealed(place, to)?);
        }
        let databases = DescriptorDocument(databases);
        // read as the server reads it: a list that he would refuse is not signed
        databases.clone().for_holder(Principal::Node)?;
        let body = serde_json::to_string(&Body {
            cluster,
            server: to.server,
            number: draft.number,
            made: draft.made,
            databases,
        })
        .map_err(|e| NotMade::Json(e.to_string()))?;
        if body.len() > MAX_LIST {
            return Err(NotMade::TooLong { bytes: body.len() });
        }
        SignedDatabases::over(body, key).map_err(NotMade::Crypto)
    }

    fn over(body: String, key: &MapKey) -> Result<SignedDatabases, CryptoError> {
        Ok(SignedDatabases {
            key_gen: key.gen,
            sig: key.sign_endpoints(&body)?,
            body,
        })
    }
}

/// The place of a token: what it is sealed with, besides the address.
struct Slot<'a> {
    cluster: &'a ClusterName,
    server: ServerId,
    number: u64,
    db: Database,
}

impl Slot<'_> {
    /// Six lines. The address comes last and has no line break in it ([`NotMade::BadUrl`]).
    fn context(&self, url: &str) -> Vec<u8> {
        format!(
            "{TOKEN_CONTEXT}\n{}\n{}\n{}\n{}\n{url}",
            self.cluster,
            self.server,
            self.number,
            self.db.name()
        )
        .into_bytes()
    }

    fn sealed(&self, place: &OpenPlace, to: &ServerSeal) -> Result<DbDescriptor, NotMade> {
        let access = match access(Principal::Node, self.db).token() {
            TokenScope::None => {
                return Err(DescriptorError::NotForHolder(self.db.name()).into());
            }
            TokenScope::ReadOnly => Grant::Read,
            TokenScope::ReadWrite => Grant::Write,
        };
        match place {
            OpenPlace::OnServer { file } => Ok(DbDescriptor {
                kind: DescriptorType::NodeLocal,
                url: file.clone(),
                access,
                auth: None,
                roots: None,
                fallback: Vec::new(),
            }),
            OpenPlace::Remote { kind, at, older } => Ok(DbDescriptor {
                kind: kind.descriptor(),
                url: at.url.clone(),
                access,
                auth: Some(self.sealed_auth(at, to)?),
                roots: Some(at.roots.clone()),
                fallback: older
                    .iter()
                    .map(|old| {
                        Ok(Fallback {
                            url: old.url.clone(),
                            auth: self.sealed_auth(old, to)?,
                            roots: old.roots.clone(),
                        })
                    })
                    .collect::<Result<_, NotMade>>()?,
            }),
        }
    }

    fn sealed_auth(&self, at: &OpenAddress, to: &ServerSeal) -> Result<Auth, NotMade> {
        if at.url.len() > MAX_URL || at.url.contains(['\n', '\r']) {
            return Err(NotMade::BadUrl);
        }
        let seal = |secret: &Zeroizing<String>| {
            if secret.is_empty() {
                return Err(NotMade::NoToken);
            }
            let envelope = seal::seal_to(
                &Policy::strongest(),
                &to.key,
                &self.context(&at.url),
                secret.as_bytes(),
                &mut OsRng,
            )
            .map_err(NotMade::Crypto)?;
            Ok(STANDARD.encode(envelope))
        };
        Ok(match &at.auth {
            OpenAuth::Bearer(token) => Auth::Bearer(seal(token)?),
            OpenAuth::Basic { user, password } => Auth::Basic {
                user: user.clone(),
                password_sealed: seal(password)?,
            },
        })
    }
}

// ---- the side of the servers ----------------------------------------------------------------------------------------------------

/// Why a text is no list of the operator's.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotTaken {
    #[error("a list of {bytes} bytes, and {MAX_LIST} are read")]
    TooLong { bytes: usize },
    /// The root vouched for no such key, or this server has not got its row yet.
    #[error("map key {gen} signed it, and this server knows no such key")]
    UnknownKey { gen: u32 },
    #[error("the root key does not let map key {gen} sign where the databases are")]
    NotItsUse { gen: u32 },
    #[error("the signature of map key {gen} does not hold")]
    BadSignature { gen: u32 },
    #[error("map key {gen} was replaced and no longer signs")]
    Replaced { gen: u32 },
    /// The signature holds, and the text is one that this program does not read: a newer AzCtl made it.
    #[error("the operator signed a list that this program does not read: {0}")]
    Unreadable(String),
    #[error("it is the list of a server in cluster {cluster}")]
    OtherCluster { cluster: ClusterName },
    #[error("a list without a number")]
    NoNumber,
    #[error("{0}")]
    Databases(#[from] DescriptorError),
}

impl SignedDatabases {
    /// What a server does with a list that somebody shows it: another server, the control database, or AzCtl. It may be the list of any
    /// server of the cluster; whether it is newer says [`DatabaseList::beside`].
    ///
    /// # Errors
    /// Why it does not count.
    pub fn check(&self, trust: &MapTrust, now: i64) -> Result<DatabaseList, NotTaken> {
        let list = self.check_kept(trust)?;
        if !trust.accepts(self.key_gen, now) {
            return Err(NotTaken::Replaced { gen: self.key_gen });
        }
        Ok(list)
    }

    /// The same for the list that a server took before and has read from its own disk again. The map key that signed it may be over by
    /// now: a server that starts the day after a new map key still has to find its databases.
    ///
    /// # Errors
    /// Why it does not count.
    pub fn check_kept(&self, trust: &MapTrust) -> Result<DatabaseList, NotTaken> {
        let gen = self.key_gen;
        if self.body.len() > MAX_LIST {
            return Err(NotTaken::TooLong {
                bytes: self.body.len(),
            });
        }
        let pin = trust.pin(gen).ok_or(NotTaken::UnknownKey { gen })?;
        pin.verify(Purpose::Endpoints, self.body.as_bytes(), &self.sig)
            .map_err(|why| match why {
                NotSigned::NotItsUse => NotTaken::NotItsUse { gen },
                NotSigned::BadSignature => NotTaken::BadSignature { gen },
            })?;
        let body: Body =
            serde_json::from_str(&self.body).map_err(|e| NotTaken::Unreadable(e.to_string()))?;
        if trust.issuer().map(|issuer| issuer.cluster) != Some(body.cluster) {
            return Err(NotTaken::OtherCluster {
                cluster: body.cluster,
            });
        }
        if body.number == 0 {
            return Err(NotTaken::NoNumber);
        }
        Ok(DatabaseList {
            signed: self.clone(),
            cluster: body.cluster,
            server: body.server,
            number: body.number,
            made: body.made,
            databases: body.databases.for_holder(Principal::Node)?,
        })
    }
}

/// What an offered list is, beside the one that is there for the same server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beside {
    /// A higher number: try it, and take it when all of it answers.
    Newer,
    /// The same text, signed by a later map key. Keep it instead of the one that is there: the others can still check it when the
    /// first key is over. The databases are the same, so there is no address to try.
    SignedAgain,
    /// The same list, or the same text by an older key.
    Same,
    Older,
    /// The same number and another text. The operator's AzCtl never makes one, so the one that is there stays, and the operator hears
    /// of it.
    TwoOfOneNumber,
    /// The list of another server.
    OtherServer,
}

/// Why a list does not open.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotOpened {
    #[error("it is the list of server {server}")]
    OtherServer { server: ServerId },
    /// Sealed to another key, or for another list, database or address.
    #[error("the token of `{db}` does not open with the key of this server")]
    Sealed { db: &'static str },
}

impl DatabaseList {
    /// What to store and what to hand on.
    #[must_use]
    pub const fn signed(&self) -> &SignedDatabases {
        &self.signed
    }

    #[must_use]
    pub const fn server(&self) -> ServerId {
        self.server
    }

    #[must_use]
    pub const fn number(&self) -> u64 {
        self.number
    }

    /// When the operator made it, unix seconds.
    #[must_use]
    pub const fn made(&self) -> i64 {
        self.made
    }

    /// The addresses that a server uses first, to show them to the operator. No token is in it.
    pub fn addresses(&self) -> impl Iterator<Item = (Database, &str)> {
        self.databases.iter().map(|(db, d)| (*db, d.url.as_str()))
    }

    /// What this list is beside `held`.
    #[must_use]
    pub fn beside(&self, held: &DatabaseList) -> Beside {
        if self.server != held.server || self.cluster != held.cluster {
            return Beside::OtherServer;
        }
        match self.number.cmp(&held.number) {
            std::cmp::Ordering::Greater => Beside::Newer,
            std::cmp::Ordering::Less => Beside::Older,
            std::cmp::Ordering::Equal if self.signed.body != held.signed.body => {
                Beside::TwoOfOneNumber
            }
            std::cmp::Ordering::Equal if self.signed.key_gen > held.signed.key_gen => {
                Beside::SignedAgain
            }
            std::cmp::Ordering::Equal => Beside::Same,
        }
    }

    /// The same list signed by `key`, for the day on which a map key is replaced: the numbers and the sealed tokens stay, so no server
    /// has to try anything.
    ///
    /// # Errors
    /// The key is of another cluster, or the random source fails.
    pub fn sign_again(&self, key: &MapKey) -> Result<SignedDatabases, NotMade> {
        let cluster = key.issuer().cluster;
        if cluster != self.cluster {
            return Err(NotMade::OtherCluster {
                key: cluster,
                server: self.cluster,
            });
        }
        SignedDatabases::over(self.signed.body.clone(), key).map_err(NotMade::Crypto)
    }

    /// The places with their tokens, for server `me`. `unseal` opens an envelope of suite 3 with the key of this server: it gets what
    /// the token was sealed with, and then the envelope.
    ///
    /// # Errors
    /// The list of another server, or a token that does not open here. One bad token refuses the whole list: a server that went on
    /// with the other four would find out on the day on which it needs the fifth.
    pub fn open<E>(
        &self,
        me: ServerId,
        unseal: impl Fn(&[u8], &[u8]) -> Result<Zeroizing<Vec<u8>>, E>,
    ) -> Result<BTreeMap<Database, OpenPlace>, NotOpened> {
        if self.server != me {
            return Err(NotOpened::OtherServer {
                server: self.server,
            });
        }
        self.databases
            .iter()
            .map(|(db, descriptor)| {
                let slot = Slot {
                    cluster: &self.cluster,
                    server: self.server,
                    number: self.number,
                    db: *db,
                };
                let place = slot.opened(descriptor, &unseal);
                Ok((*db, place.ok_or(NotOpened::Sealed { db: db.name() })?))
            })
            .collect()
    }
}

impl Slot<'_> {
    fn opened<E>(
        &self,
        descriptor: &DbDescriptor,
        unseal: &impl Fn(&[u8], &[u8]) -> Result<Zeroizing<Vec<u8>>, E>,
    ) -> Option<OpenPlace> {
        let kind = match descriptor.kind {
            DescriptorType::NodeLocal => {
                return Some(OpenPlace::OnServer {
                    file: descriptor.url.clone(),
                })
            }
            DescriptorType::Libsql => RemoteKind::Libsql,
            DescriptorType::Turso => RemoteKind::Turso,
            DescriptorType::Sqld => RemoteKind::Sqld,
        };
        // both are there: `DbDescriptor::check` has refused a remote one without them
        let (auth, roots) = (descriptor.auth.as_ref()?, descriptor.roots.as_ref()?);
        let older = descriptor
            .fallback
            .iter()
            .map(|old| self.address(&old.url, &old.auth, &old.roots, unseal))
            .collect::<Option<Vec<_>>>()?;
        Some(OpenPlace::Remote {
            kind,
            at: self.address(&descriptor.url, auth, roots, unseal)?,
            older,
        })
    }

    fn address<E>(
        &self,
        url: &str,
        auth: &Auth,
        roots: &Roots,
        unseal: &impl Fn(&[u8], &[u8]) -> Result<Zeroizing<Vec<u8>>, E>,
    ) -> Option<OpenAddress> {
        let open = |sealed: &str| {
            let envelope = STANDARD.decode(sealed).ok()?;
            let plain = unseal(&self.context(url), &envelope).ok()?;
            let text = std::str::from_utf8(&plain).ok()?;
            Some(Zeroizing::new(text.to_string()))
        };
        Some(OpenAddress {
            url: url.to_string(),
            roots: roots.clone(),
            auth: match auth {
                Auth::Bearer(sealed) => OpenAuth::Bearer(open(sealed)?),
                Auth::Basic {
                    user,
                    password_sealed,
                } => OpenAuth::Basic {
                    user: user.clone(),
                    password: open(password_sealed)?,
                },
            },
        })
    }
}

#[cfg(test)]
#[path = "endpoints_test.rs"]
mod tests;
