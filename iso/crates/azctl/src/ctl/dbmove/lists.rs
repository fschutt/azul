//! The list of each server that says where its databases are, with a token of each: how it is made, signed and handed out.
//!
//! Example: the lists of the servers 1 to 3 get new tokens. Every server has its own token of every database, sealed to his key, so a disk
//! that is stolen from server 2 opens what server 2 opened and is ended alone.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::future::Future;

use azlin_proto::args;
use azlin_proto::dbs::{Moved, Subject};
use azlin_proto::hrana::{normalize_url, HttpPost, Row, Stmt};
use azlin_proto::placement::endpoints::{
    access, Database, DatabaseList, Draft, OpenAddress, OpenAuth, OpenPlace, Principal, RemoteKind,
    Roots, ServerSeal, SignedDatabases, TokenScope, Zeroizing, MAX_LIST,
};
use azlin_proto::placement::map::{ClusterMap, ServerId};
use azlin_proto::placement::sign::{MapKey, MapTrust};
use azlin_proto::q::Db;
use azlin_proto::server_word::{HeldList, NoWord, Word};
use azlin_proto::units::Secs;
use azlin_proto::Secret;

use azinit::util::now;

use super::super::control::Ctl;
use super::super::out;
use super::super::turso::May;
use super::super::words::Said;

/// A server says every few seconds which list it uses. One that has been quiet for longer may use any.
const FRESH: Secs = Secs::mins(10);
/// So many lists of a server are read at a time, the newest first, until one counts: somebody may have written others above it.
const LISTS_READ: usize = 8;
/// And so many times. Whoever writes more rows than that can hide a list, and then the person hears that no list counts.
const TIMES_READ: usize = 32;

const PUT: &str = "insert or replace into database_lists (server, number, key_gen, sig, body, made_at) values (?, ?, ?, ?, ?, ?)";
const READ: &str = "select number, key_gen, sig, body from database_lists where server = ? and typeof(number) = 'integer' and number < ? and length(cast(body as blob)) <= ? order by number desc limit ?";
/// A row that counts for nobody. It would stand in front of the new list.
const TAKE_AWAY: &str = "delete from database_lists where server = ? and number = ?";
/// Rows that [`READ`] passes over and that a server reads: a text sorts above every number.
const TAKE_STRANGE: &str = "delete from database_lists where server = ? and (typeof(number) <> 'integer' or length(cast(body as blob)) > ?)";

// ---- the addresses --------------------------------------------------------------------------------------------------------------

/// Where databases lie together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    /// The database that is named when somebody asks for a token there: `ctl` for all that lie beside it.
    pub of: Db,
    pub url: String,
    /// Those of a server that lie here.
    pub databases: Vec<Database>,
}

impl Address {
    /// What a server's token of this address may do: no more than the plan says for the databases here.
    #[must_use]
    pub fn may(&self) -> May {
        let scopes = |wanted: TokenScope| {
            let mut all = self.databases.iter();
            all.all(|db| access(Principal::Node, *db).token() == wanted)
        };
        if scopes(TokenScope::ReadOnly) {
            May::Read
        } else if scopes(TokenScope::ReadWrite) {
            May::Write
        } else {
            May::AsServer
        }
    }
}

/// The databases that a server has a token of.
pub fn of_a_server() -> impl Iterator<Item = Database> {
    let all = Database::ALL.iter().copied();
    all.filter(|db| match access(Principal::Node, *db).token() {
        TokenScope::None => false,
        TokenScope::ReadOnly | TokenScope::ReadWrite => true,
    })
}

/// `db` by the name that the signed lists have for it.
#[must_use]
pub fn listed(db: Db) -> Option<Database> {
    Database::parse(db.name())
}

/// The addresses of a server's databases: that of `ctl`, with everything that lies beside it, and one for each database that has moved.
#[must_use]
pub fn addresses(ctl_url: &str, moved: &Moved) -> Vec<Address> {
    let mut all = vec![Address {
        of: Db::Ctl,
        url: ctl_url.to_string(),
        databases: Vec::new(),
    }];
    for (db, place) in moved.iter() {
        all.push(Address {
            of: db,
            url: place.url().to_string(),
            databases: Vec::new(),
        });
    }
    for database in of_a_server() {
        let own = all
            .iter()
            .position(|a| a.of != Db::Ctl && listed(a.of) == Some(database));
        if let Some(address) = all.get_mut(own.unwrap_or(0)) {
            address.databases.push(database);
        }
    }
    all.retain(|address| !address.databases.is_empty());
    all
}

/// The addresses of the environment that `ctl` is connected to.
#[must_use]
pub fn addresses_of(ctl: &Ctl) -> Vec<Address> {
    addresses(&ctl.url, ctl.client.moved())
}

/// Whether `list` leads to the databases of the operator and to no other address.
#[must_use]
pub fn leads_to(list: &DatabaseList, addresses: &[Address]) -> bool {
    let ours = |database: Database| {
        let mut all = addresses.iter();
        all.find(|a| a.databases.contains(&database))
            .map(|a| normalize_url(&a.url))
    };
    let mut listed = list.addresses();
    listed.all(|(database, url)| ours(database) == Some(normalize_url(url)))
}

// ---- the tokens ------------------------------------------------------------------------------------------------------------------

/// Who makes tokens of the databases.
pub trait Tokens: Sync {
    /// A new token that opens the database `of` and no other.
    fn mint(
        &self,
        of: Db,
        may: May,
    ) -> impl Future<Output = Result<Zeroizing<String>, String>> + Send;
}

/// The tokens of one server, one for each address.
pub struct ServerTokens {
    pub server: ServerId,
    pub name: String,
    tokens: Vec<(Address, Zeroizing<String>)>,
}

/// The server and the databases, and no token.
impl fmt::Debug for ServerTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let of = self.tokens.iter().map(|(address, _)| address.of.name());
        f.debug_struct("ServerTokens")
            .field("server", &self.server)
            .field("of", &of.collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

/// New tokens for the server `name`, each for one of `addresses`.
///
/// # Errors
/// What the provider said.
pub async fn mint<T: Tokens>(
    tokens: &T,
    addresses: &[Address],
    server: ServerId,
    name: &str,
) -> anyhow::Result<ServerTokens> {
    let mut made = Vec::new();
    for address in addresses {
        let token = tokens
            .mint(address.of, address.may())
            .await
            .map_err(|why| {
                let of = address.of.name();
                out::err(
                    out::REFUSED,
                    format!("no token of {of} for server {name}: {why}"),
                )
            })?;
        made.push((address.clone(), token));
    }
    Ok(ServerTokens {
        server,
        name: name.to_string(),
        tokens: made,
    })
}

impl ServerTokens {
    /// The tokens for the check that each opens its own database and no other ([`azlin_proto::dbs::check_scope`]).
    pub fn subjects(&self) -> impl Iterator<Item = Subject> + '_ {
        self.tokens.iter().map(|(address, token)| Subject {
            label: format!("server {} {}", self.name, address.of.name()),
            own: address.of,
            token: Secret::new(token.as_str().to_string()),
        })
    }

    /// The databases as they stand in the list.
    fn places(&self) -> BTreeMap<Database, OpenPlace> {
        let of = |(address, token): &(Address, Zeroizing<String>)| {
            let place = OpenPlace::Remote {
                kind: RemoteKind::Turso,
                at: OpenAddress {
                    url: address.url.clone(),
                    roots: Roots::Turso,
                    auth: OpenAuth::Bearer(token.clone()),
                },
                older: Vec::new(),
            };
            let databases = address.databases.clone();
            databases.into_iter().map(move |db| (db, place.clone()))
        };
        self.tokens.iter().flat_map(of).collect()
    }
}

// ---- the lists that there are ---------------------------------------------------------------------------------------------------

/// What the table has for some servers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Newest {
    /// The newest list of each server that counts.
    pub lists: BTreeMap<ServerId, DatabaseList>,
    /// The servers that have rows, and none of them counts.
    pub none_counts: BTreeSet<ServerId>,
    /// The rows above the list that counts, by server and number: no key of the operator has signed them, or one that has ended.
    in_front: Vec<(ServerId, i64)>,
}

/// The newest list of each of `servers` that a map key of the operator signed, and `counts` says of the number of this key whether it is
/// taken: whoever stole a map key that ended a year ago can still sign a list with a higher number and put it into the table.
///
/// # Errors
/// The table could not be read. A row in it that is no list of the operator's is no error: it counts for nobody.
pub async fn newest(
    ctl: &Ctl,
    trust: &MapTrust,
    servers: &[ServerId],
    counts: impl Fn(u32) -> bool,
) -> anyhow::Result<Newest> {
    let longest = i64::try_from(MAX_LIST)?;
    let most = i64::try_from(LISTS_READ)?;
    let mut found = Newest::default();
    // each server with the number below which its next rows are read
    let mut open: Vec<(ServerId, i64)> = servers.iter().map(|id| (*id, i64::MAX)).collect();
    for _ in 0..TIMES_READ {
        if open.is_empty() {
            break;
        }
        let reads: Vec<Stmt> = open
            .iter()
            .map(|(server, below)| Stmt::new(READ, args![*server, *below, longest, most]))
            .collect();
        let pages = ctl.client.execute_many(&reads).await?;
        let mut next = Vec::new();
        for ((server, below), rows) in open.into_iter().zip(pages) {
            let mut last = below;
            let mut list = None;
            for row in rows.iter() {
                last = row.int("number")?;
                match read(&row, server, trust) {
                    Some(signed) if counts(signed.signed().key_gen) => {
                        list = Some(signed);
                        break;
                    }
                    Some(_) | None => found.in_front.push((server, last)),
                }
            }
            match list {
                Some(list) => {
                    found.lists.insert(server, list);
                }
                None if rows.len() == LISTS_READ => next.push((server, last)),
                None if last == i64::MAX => {}
                None => {
                    found.none_counts.insert(server);
                }
            }
        }
        open = next;
    }
    found.none_counts.extend(open.into_iter().map(|(id, _)| id));
    Ok(found)
}

/// The list in `row`, when a key of the operator, one of today or an ended one, has signed it for `server`. Azctl writes no other row, so one
/// with a text in place of a number is somebody else's and not a damaged one of ours.
fn read(row: &Row<'_>, server: ServerId, trust: &MapTrust) -> Option<DatabaseList> {
    let signed = SignedDatabases {
        key_gen: u32::try_from(row.int("key_gen").ok()?).ok()?,
        sig: row.text("sig").ok()?,
        body: row.text("body").ok()?,
    };
    let list = signed.check_kept(trust).ok()?;
    (list.server() == server).then_some(list)
}

/// The highest number that a server names when it says which list it uses.
#[must_use]
pub fn number_in(held: &HeldList) -> u64 {
    match held {
        HeldList::None => 0,
        HeldList::Uses { number } => *number,
        HeldList::Refused { uses, offered, .. } => *uses.max(offered),
    }
}

/// The number of the next list of a server: above that of the list that the database has and of every list that the server has seen.
/// None: there is no higher one, or the database cannot store it. [`READ`] begins below the highest number of the database, so no list has
/// that one.
#[must_use]
pub fn next_number(there: Option<&DatabaseList>, says: Option<&HeldList>) -> Option<u64> {
    let highest = there
        .map_or(0, DatabaseList::number)
        .max(says.map_or(0, number_in));
    let next = highest.checked_add(1)?;
    let stored = i64::try_from(next).ok()?;
    (stored < i64::MAX).then_some(next)
}

/// The servers whose row the operator signed, each with what it says.
///
/// # Errors
/// The servers or their reports could not be read.
pub async fn words(ctl: &Ctl) -> anyhow::Result<BTreeMap<ServerId, Said>> {
    let words = ctl.words().await?.into_iter();
    let numbered = words.filter_map(|said| Some((ServerId::try_from(said.node.id).ok()?, said)));
    Ok(numbered.collect())
}

// ---- the new lists ---------------------------------------------------------------------------------------------------------------

/// A list on its way to its server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewList {
    pub server: ServerId,
    pub name: String,
    pub number: u64,
    pub list: SignedDatabases,
}

/// A server that gets no new list, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Without {
    pub server: ServerId,
    pub name: String,
    pub why: String,
}

impl fmt::Display for Without {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "server {} gets no new list: {}", self.name, self.why)
    }
}

/// The new lists, and the servers that get none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Signed {
    pub lists: Vec<NewList>,
    pub without: Vec<Without>,
    in_front: Vec<(ServerId, i64)>,
}

/// The lists for `tokens`, each sealed to the server that `map` names, signed by `key`.
///
/// Each server is judged by itself. *Example:* server 2 was taken over, and its word names the highest number there is. Then server 2 gets no
/// list, and the others get theirs.
///
/// # Errors
/// The rows could not be read, or this computer does not know where a database is today ([`elsewhere`]).
pub async fn sign(
    ctl: &Ctl,
    map: &ClusterMap,
    trust: &MapTrust,
    key: &MapKey,
    tokens: &[ServerTokens],
) -> anyhow::Result<Signed> {
    let servers: Vec<ServerId> = tokens.iter().map(|t| t.server).collect();
    let there = newest(ctl, trust, &servers, |gen| trust.accepts(gen, now())).await?;
    let ours = addresses_of(ctl);
    if let Some((db, url)) = there.lists.values().find_map(|l| elsewhere(l, &ours)) {
        return Err(out::err(
            out::REFUSED,
            format!(
                "the lists of the servers have {} at {}, and this computer looks for it at the address of ctl. No list was signed. `azctl db move {0}` makes the address known here",
                db.name(),
                azlin_proto::scrub::visible(&url)
            ),
        ));
    }
    let said = words(ctl).await?;
    let mut signed = Signed {
        in_front: there.in_front,
        ..Signed::default()
    };
    for tokens in tokens {
        let server = tokens.server;
        let list = there.lists.get(&server);
        match sign_one(map, key, tokens, list, said.get(&server)) {
            Ok(list) => signed.lists.push(list),
            Err(why) => signed.without.push(Without {
                server,
                name: tokens.name.clone(),
                why,
            }),
        }
    }
    Ok(signed)
}

/// The next list of one server.
///
/// # Errors
/// It has no row that counts or no strong key, or the list cannot be made. In words for the person.
fn sign_one(
    map: &ClusterMap,
    key: &MapKey,
    tokens: &ServerTokens,
    there: Option<&DatabaseList>,
    said: Option<&Said>,
) -> Result<NewList, String> {
    let server = tokens.server;
    let row = said.ok_or("it has no row that the operator signed")?;
    let seal = azlin_proto::keys::strong_public_of(&row.node.box_pubkey)
        .map_err(|_| "its row names no strong key that secrets are sealed to")?;
    let seal = ServerSeal::in_map(map, server, seal).map_err(|e| e.to_string())?;
    let says = row.word.as_ref().ok().map(|word| &word.facts().databases);
    let number = next_number(there, says).ok_or(
        "it says that it has a list with the highest number there is, so no list can follow. Set the server up again",
    )?;
    let draft = Draft {
        number,
        made: now(),
        databases: &tokens.places(),
    };
    let list = SignedDatabases::make(&draft, &seal, key).map_err(|e| e.to_string())?;
    Ok(NewList {
        server,
        name: tokens.name.clone(),
        number,
        list,
    })
}

/// A database that `list` has at an address of its own and that lies beside `ctl` for this computer. The next list from here would send the
/// server back to the old address, where the tables are gone.
fn elsewhere(list: &DatabaseList, ours: &[Address]) -> Option<(Database, String)> {
    let ctl = ours.iter().find(|address| address.of == Db::Ctl)?;
    let at_ctl = |url: &str| normalize_url(url) == normalize_url(&ctl.url);
    let mut listed = list.addresses();
    // a list for another `ctl` says how it was there
    if !listed.any(|(db, url)| db == Database::Ctl && at_ctl(url)) {
        return None;
    }
    let mut listed = list.addresses();
    listed
        .find(|(db, url)| ctl.databases.contains(db) && !at_ctl(url))
        .map(|(db, url)| (db, url.to_string()))
}

/// Puts the new lists into the control database, all of them or none. The servers ask for them every five minutes, and tell each other.
///
/// A server reads its newest rows only. So the rows that stand in front of its list and count for nobody go in the same step. The answer is
/// how many they were.
///
/// # Errors
/// The database does not take them.
pub async fn hand_out(ctl: &Ctl, signed: &Signed) -> anyhow::Result<u64> {
    let longest = i64::try_from(MAX_LIST)?;
    let gets_one = |server: &ServerId| signed.lists.iter().any(|new| new.server == *server);
    let in_front = signed.in_front.iter().filter(|(id, _)| gets_one(id));
    let mut rows: Vec<Stmt> = in_front
        .map(|(server, number)| Stmt::new(TAKE_AWAY, args![*server, *number]))
        .collect();
    let strange = signed.lists.iter().map(|new| new.server);
    rows.extend(strange.map(|server| Stmt::new(TAKE_STRANGE, args![server, longest])));
    let deletes = rows.len();
    for new in &signed.lists {
        rows.push(put(new.server, new.number, &new.list)?);
    }
    let done = ctl.client.transaction(&rows).await?;
    Ok(done.iter().take(deletes).map(|r| r.affected_rows).sum())
}

fn put(server: ServerId, number: u64, list: &SignedDatabases) -> anyhow::Result<Stmt> {
    let row = args![
        server,
        i64::try_from(number)?,
        list.key_gen,
        list.sig.as_str(),
        list.body.as_str(),
        now()
    ];
    Ok(Stmt::new(PUT, row))
}

// ---- who uses them ---------------------------------------------------------------------------------------------------------------

/// Why a server does not count as one that has changed over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotYet {
    /// It has not reported, or its report does not count.
    NoWord(NoWord),
    /// Its last word is older than [`FRESH`].
    Quiet,
    /// It still goes by the address in its `node.toml`.
    NoList,
    /// It uses a list, and a later one is there.
    OlderList { uses: u64, wanted: u64 },
    /// It tried a list and stayed with the one before, because these databases did not answer.
    DidNotOpen {
        offered: u64,
        databases: Vec<String>,
    },
}

/// What stands behind `server 2: ` in the answer of the command.
impl fmt::Display for NotYet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotYet::NoWord(why) => write!(f, "{why}"),
            NotYet::Quiet => {
                let minutes = FRESH.get() / 60;
                write!(f, "its last report is older than {minutes} minutes")
            }
            NotYet::NoList => f.write_str("it still goes by the address in its node.toml"),
            NotYet::OlderList { uses, wanted } => {
                write!(f, "it still uses list {uses}, and list {wanted} is there")
            }
            NotYet::DidNotOpen { offered, databases } => {
                let databases = databases.join(", ");
                write!(
                    f,
                    "it tried list {offered}, and these databases did not answer: {databases}"
                )
            }
        }
    }
}

/// Which list the server uses that says `word`.
///
/// # Errors
/// Its word does not count, or it is an old one.
pub fn says(word: Result<Word, NoWord>) -> Result<HeldList, NotYet> {
    let word = word.map_err(NotYet::NoWord)?;
    if word.within(FRESH) {
        Ok(word.facts().databases.clone())
    } else {
        Err(NotYet::Quiet)
    }
}

/// Whether a server that uses `held` has list `wanted` or a later one.
///
/// # Errors
/// Why it does not count.
pub fn uses(held: &HeldList, wanted: u64) -> Result<(), NotYet> {
    match held {
        HeldList::None => Err(NotYet::NoList),
        HeldList::Uses { number } if *number >= wanted => Ok(()),
        HeldList::Uses { number } => Err(NotYet::OlderList {
            uses: *number,
            wanted,
        }),
        // a later list did not open, and it stays with one that is new enough
        HeldList::Refused { uses, .. } if *uses >= wanted => Ok(()),
        HeldList::Refused {
            offered, databases, ..
        } => Err(NotYet::DidNotOpen {
            offered: *offered,
            databases: databases.clone(),
        }),
    }
}

// ---- a new map key --------------------------------------------------------------------------------------------------------------

/// What became of the lists, of the words about ended keys and of the orders about accounts when the map key was replaced.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignedAgain {
    pub lists: usize,
    /// The ended keys whose word was signed again, a sentence for each: the person reads whether each of them is right.
    pub ends: Vec<String>,
    /// The orders about accounts that were signed again, a sentence for each, to be read in the same way.
    pub orders: Vec<String>,
    /// What got no new signature, a sentence for each.
    pub left: Vec<String>,
}

/// Signs the newest list of each of `servers` again with `key`, the map key that takes the place of the one before. The numbers and the
/// tokens stay, so no server has to try anything.
///
/// The key before may have been stolen, and the thief can have signed a list that leads the servers to a database of his. So a list is
/// signed again only when every address in it is one of `ours`, the operator's own. A list that is signed by a key from before that one is
/// passed over.
///
/// # Errors
/// The database does not answer, or `key` is of another cluster.
pub async fn sign_lists_again(
    ctl: &Ctl,
    trust: &MapTrust,
    key: &MapKey,
    ours: &[Address],
    servers: &[ServerId],
) -> anyhow::Result<SignedAgain> {
    let mut again = SignedAgain::default();
    let mut rows = Vec::new();
    let gens = trust.trusted().iter().map(|pin| pin.gen);
    let before = gens.filter(|gen| *gen < key.gen).max();
    let counts = |gen: u32| Some(gen) == before || trust.accepts(gen, now());
    let there = newest(ctl, trust, servers, counts).await?;
    again.left.extend(there.none_counts.iter().map(|server| {
        format!("server {server} has lists, and no key that counts has signed one of them: `azctl db token rotate --server {server}` makes a new one")
    }));
    for (server, list) in there.lists {
        if list.signed().key_gen >= key.gen {
            continue;
        }
        if !leads_to(&list, ours) {
            again.left.push(format!(
                "list {} of server {server} names an address that is none of ours. It keeps the signature of the old key and ends with it: `azctl db token rotate --server {server}` makes a new one",
                list.number()
            ));
            continue;
        }
        let signed = list
            .sign_again(key)
            .map_err(|e| out::err(out::REFUSED, format!("the list of server {server}: {e}")))?;
        rows.push(put(server, list.number(), &signed)?);
    }
    again.lists = rows.len();
    if !rows.is_empty() {
        ctl.client.transaction(&rows).await?;
    }
    Ok(again)
}

/// Whether `http` finds each of `tokens` to open its own database and none of `targets` beside it.
///
/// # Errors
/// The first token that opens too much or too little, in words.
pub async fn prove<H: HttpPost + Clone>(
    http: &H,
    targets: &[azlin_proto::dbs::Target],
    tokens: &[ServerTokens],
) -> anyhow::Result<()> {
    let subjects: Vec<Subject> = tokens.iter().flat_map(ServerTokens::subjects).collect();
    let verdict = azlin_proto::dbs::check_scope(http, targets, &subjects).await;
    match verdict.stop {
        None => Ok(()),
        Some(why) => Err(out::err(
            out::REFUSED,
            format!("the new tokens were not handed out: {why}"),
        )),
    }
}

#[cfg(test)]
#[path = "lists_tests.rs"]
mod tests;
