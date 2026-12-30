//! The program that has the token of the database changes over to another one.
//!
//! The operator moves his databases, or replaces the tokens, and signs a new list for every server (`azlin-endpoints-v1`). The store
//! has the key to which the tokens in it are sealed, so it opens them and hands everything to this program. The store also reads what
//! strangers send, so this program does not believe it: it checks the signature on the list itself, from the root key in node.toml on.
//! What a store that somebody took over can do here is to name a list that the operator signed for this server before. It cannot have
//! an address of its own asked.
//!
//! ```text
//! store:    here are the list, the map keys and the opened tokens
//! program:  signed by the operator? for this server? -> asks every address for one row -> all let it in -> asks there from now on
//! ```

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use azlin_proto::hrana::{jwt_exp, Client, HttpPost};
use azlin_proto::placement::endpoints::{
    access, Database, DatabaseList, NotOpened, OpenAddress, OpenPlace, Principal, SignedDatabases,
    TokenScope, Zeroizing,
};
use azlin_proto::placement::map::ServerId;
use azlin_proto::placement::sign::{key_trust, Issuer, KeyRow};
use azlin_proto::q::Db;
use azlin_proto::Secret;
use serde::{Deserialize, Serialize};

/// The signed list of the databases on its way from the store to the program.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    /// The rows of the map keys, each with the word of the root key for it.
    pub keys: Vec<KeyRow>,
    pub list: SignedDatabases,
    /// What lay in the envelopes of the list.
    pub opened: Vec<Opened>,
    pub first: First,
}

/// What lay in one envelope: a token.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Opened {
    /// What the envelope was sealed with: cluster, server, number of the list, database and address. So each token finds its address.
    pub bound: String,
    #[serde(serialize_with = "azlin_proto::secret::exposed")]
    pub secret: Secret<String>,
}

/// What comes before the change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum First {
    /// Every address is asked for one row with its token. One that does not answer, and all stays as it was.
    Knock,
    /// The list was in use before this server started anew, so it is in use again, also while a database is away.
    NoQuestion,
}

/// What became of a [`Change`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Changed {
    /// The databases of list `number` are asked from now on.
    Now { number: u64 },
    /// These did not let the program in, so it asks the same ones as before.
    Stayed(Vec<Shut>),
    /// The list does not count here.
    Refused(String),
}

/// An address that did not let this server in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shut {
    /// The name of the database, `ctl`.
    pub database: String,
    /// The address and the reason. No token is in it.
    pub why: String,
}

impl Shut {
    fn new(database: Database, why: String) -> Shut {
        Shut {
            database: database.name().to_string(),
            why,
        }
    }
}

impl Change {
    /// The change to `list` of server `me`. `unseal` opens an envelope with the key of this server: it gets what the envelope was sealed
    /// with, and then the envelope.
    ///
    /// # Errors
    /// The list of another server, or a token that does not open here.
    pub fn open<E>(
        me: ServerId,
        list: &DatabaseList,
        keys: Vec<KeyRow>,
        first: First,
        unseal: impl Fn(&[u8], &[u8]) -> Result<Zeroizing<Vec<u8>>, E>,
    ) -> Result<Change, NotOpened> {
        let opened = RefCell::new(Vec::new());
        list.open(me, |bound, envelope| {
            let plain = unseal(bound, envelope).map_err(drop)?;
            let text = |bytes| std::str::from_utf8(bytes).map(str::to_string).map_err(drop);
            opened.borrow_mut().push(Opened {
                bound: text(bound)?,
                secret: Secret::new(text(&plain)?),
            });
            Ok::<_, ()>(plain)
        })?;
        Ok(Change {
            keys,
            list: list.signed().clone(),
            opened: opened.into_inner(),
            first,
        })
    }
}

/// Makes the client for one address, or says why this program cannot ask there.
type Makes<H> = Box<dyn Fn(&OpenAddress) -> Result<Client<H>, String> + Send + Sync>;

/// How the program finds other databases.
pub struct Places<H> {
    /// Who signs for this server: the root key and the cluster of node.toml.
    issuer: Issuer,
    makes: Makes<H>,
}

/// The databases of a list that counts.
pub struct Found<H> {
    pub number: u64,
    pub databases: Listed<H>,
}

/// The client of each database of a list, each with the token of its own.
pub struct Listed<H>(BTreeMap<Database, Client<H>>);

impl<H: HttpPost> Listed<H> {
    /// The client for statements about the databases in `about`; `ctl` when they are about none.
    ///
    /// As long as several databases lie at one address, a statement about two of them works, and so does one call with statements about
    /// several. Then the token that may write is the one to send: an example is `ctl`, which a server only reads, beside `tele`, where it
    /// writes its events.
    ///
    /// # Errors
    /// They lie at two addresses, or this server has no token for one of them.
    pub fn client(&self, about: &BTreeSet<Db>) -> Result<Client<H>, String> {
        let ctl = BTreeSet::from([Db::Ctl]);
        let about = if about.is_empty() { &ctl } else { about };
        let mut found: Option<(Database, &Client<H>)> = None;
        for db in about {
            let listed = Database::parse(db.name()).and_then(|name| self.0.get_key_value(&name));
            let Some((database, client)) = listed else {
                return Err(format!("this server has no token for `{}`", db.name()));
            };
            match found {
                Some((other, before)) if before.base_url() != client.base_url() => {
                    return Err(format!(
                        "`{}` and `{}` lie at two addresses, and one call asks about both",
                        other.name(),
                        database.name()
                    ))
                }
                Some((other, _)) if writes(other) => {}
                Some(_) | None => found = Some((*database, client)),
            }
        }
        let (_, client) = found.ok_or("the statement is about no database")?;
        Ok(client.clone())
    }

    /// When the first of the tokens ends, in seconds since 1970. None: they have no end.
    pub fn end(&self) -> Option<i64> {
        let tokens = self.0.values().filter_map(Client::token);
        tokens.filter_map(|token| jwt_exp(&token)).min()
    }
}

/// Whether the token of a server may write in `database`.
fn writes(database: Database) -> bool {
    match access(Principal::Node, database).token() {
        TokenScope::ReadWrite => true,
        TokenScope::ReadOnly | TokenScope::None => false,
    }
}

impl<H: HttpPost> Places<H> {
    #[must_use]
    pub fn new(
        issuer: Issuer,
        makes: impl Fn(&OpenAddress) -> Result<Client<H>, String> + Send + Sync + 'static,
    ) -> Places<H> {
        Places {
            issuer,
            makes: Box::new(makes),
        }
    }

    /// The databases of `change`, when it counts for server `me` and its addresses let this program in.
    ///
    /// # Errors
    /// What to answer the store.
    pub async fn find(&self, me: u64, change: &Change) -> Result<Found<H>, Changed> {
        let (number, places) = self.read(me, change).map_err(Changed::Refused)?;
        let mut databases = BTreeMap::new();
        let mut shut = Vec::new();
        for (database, place) in &places {
            let (at, older) = match place {
                OpenPlace::Remote { kind: _, at, older } => (at, older),
                // this program opens no file
                OpenPlace::OnServer { file } => {
                    shut.push(Shut::new(
                        *database,
                        format!("{file}: a file on this server"),
                    ));
                    continue;
                }
            };
            match (self.makes)(at) {
                Ok(client) => {
                    databases.insert(*database, client);
                }
                Err(why) => shut.push(Shut::new(*database, format!("{}: {why}", at.url))),
            }
            if change.first == First::Knock {
                for address in std::iter::once(at).chain(older) {
                    if let Err(why) = self.knock(address).await {
                        shut.push(Shut::new(*database, format!("{}: {why}", address.url)));
                    }
                }
            }
        }
        if shut.is_empty() {
            let databases = Listed(databases);
            Ok(Found { number, databases })
        } else {
            Err(Changed::Stayed(shut))
        }
    }

    /// The list, checked as every server checks it.
    fn read(
        &self,
        me: u64,
        change: &Change,
    ) -> Result<(u64, BTreeMap<Database, OpenPlace>), String> {
        let me = ServerId::try_from(me).map_err(|_| format!("{me} is no number of a server"))?;
        let trust = key_trust(Some(&self.issuer), &[], &change.keys);
        // whether the key that signed was replaced since is for the store to say: after a restart the list in use still counts
        let list = change.list.check_kept(&trust).map_err(|e| e.to_string())?;
        let places = list.open(me, |bound, _| {
            let mut opened = change.opened.iter();
            let found = opened.find(|o| o.bound.as_bytes() == bound).ok_or(())?;
            Ok::<_, ()>(Zeroizing::new(found.secret.expose().as_bytes().to_vec()))
        });
        Ok((list.number(), places.map_err(|e| e.to_string())?))
    }

    /// Asks an address for one row: a token that has ended or is for another database shows itself here.
    async fn knock(&self, at: &OpenAddress) -> Result<(), String> {
        let client = (self.makes)(at)?;
        match client.query("select 1", Vec::new()).await {
            Ok(_) => Ok(()),
            Err(why) => Err(why.to_string()),
        }
    }
}

#[cfg(test)]
#[path = "places_test.rs"]
mod tests;
