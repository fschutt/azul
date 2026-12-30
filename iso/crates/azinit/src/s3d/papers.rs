//! The signed papers of the operator that every server holds: the newest map of the cluster, and for each server the list of the
//! databases it opens. The servers hand them on to each other.
//!
//! They must arrive when the control database is away, or is the one that is being left. Example: the operator moves his databases to
//! another provider and ends the old ones. AzCtl reaches server 1 only. Server 1 checks the papers and keeps them; server 2 asks it half
//! a minute later "I hold map 7, and list 4 of server 2", and gets map 8 and list 5.
//!
//! - **Nobody has to be trusted.** Each paper proves itself: the map and the lists are signed by a map key, and the root key vouches for
//!   that key. A server that somebody took over can keep a paper back. It cannot change one, and an old one changes nothing.
//! - **Every server holds the lists of all**, so that each can give each its own. The tokens in a list are sealed to the one server that
//!   it is for.
//! - **A new list is not used at once** ([`Papers::to_try`]): the server tries every database in it first, and goes on with the old list
//!   until all of them answered.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use azlin_proto::args;
use azlin_proto::hrana::Row;
use azlin_proto::outcome::Read;
use azlin_proto::placement::endpoints::{
    Beside, Database, DatabaseList, NotTaken, OpenAddress, OpenPlace, SignedDatabases, Zeroizing,
};
use azlin_proto::placement::map::{ServerId, ServerState};
use azlin_proto::placement::mark::MapMark;
use azlin_proto::placement::sign::{KeyRow, MapRow, MapTrust};
use azlin_proto::server_word::HeldList;
use serde::{Deserialize, Serialize};

use super::control::read_json_state;
use super::map::{MapState, Offered};
use super::Node;

/// The lists that this server holds, in the state home.
pub const LISTS_FILE: &str = "databases.json";
/// The most bytes of the papers in one answer. What does not fit comes with the next question.
pub const ANSWER_MAX: usize = 1 << 20;

// ---- what goes over the links ---------------------------------------------------------------------------------------------------

/// Which list somebody has of one server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListMark {
    pub number: u64,
    /// The generation of the map key that signed it. The same list signed by a later key is worth sending: the first key ends.
    pub key_gen: u32,
    /// BLAKE3 of the text, in hex: two lists with one number are a fault that the operator has to hear of.
    pub text: String,
}

impl ListMark {
    fn of(list: &DatabaseList) -> ListMark {
        let signed = list.signed();
        ListMark {
            number: list.number(),
            key_gen: signed.key_gen,
            text: blake3::hash(signed.body.as_bytes()).to_hex().to_string(),
        }
    }

    /// Whether somebody who has `theirs` has to hear of this one.
    fn is_news_beside(&self, theirs: Option<&ListMark>) -> bool {
        let Some(theirs) = theirs else {
            return true;
        };
        match self.number.cmp(&theirs.number) {
            std::cmp::Ordering::Greater => true,
            std::cmp::Ordering::Less => false,
            std::cmp::Ordering::Equal => self.text != theirs.text || self.key_gen > theirs.key_gen,
        }
    }
}

/// The question of `/rpc/papers`: what the one who asks has.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Have {
    pub map: Option<MapMark>,
    pub lists: BTreeMap<ServerId, ListMark>,
}

/// Whether the answer has everything.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rest {
    #[default]
    ThatIsAll,
    /// It was too much for one answer: ask again.
    MoreIsThere,
}

/// Papers on their way: the answer of `/rpc/papers`, and what AzCtl gives a server. Nobody has checked them yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bundle {
    /// The rows of the map keys, each with the word of the root key for it.
    #[serde(default)]
    pub keys: Vec<KeyRow>,
    #[serde(default)]
    pub map: Option<MapRow>,
    #[serde(default)]
    pub lists: Vec<SignedDatabases>,
    #[serde(default)]
    pub rest: Rest,
}

// ---- what became of them --------------------------------------------------------------------------------------------------------

/// What became of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakenList {
    New,
    /// The list that was here, signed by a later map key.
    SignedAgain,
    /// It was here, or a newer one was.
    Known,
    /// The list that was here has the same number and another text. It stays, and the operator hears of it.
    TwoOfOneNumber,
    /// The server that it is for was removed from the cluster.
    ServerIsGone,
    Refused(NotTaken),
}

/// What became of a [`Bundle`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taken {
    /// None: there was no map in it.
    pub map: Option<Offered>,
    /// By the order in the bundle. A list that was refused is not named by a server, since nobody believes what it says of itself.
    pub lists: Vec<TakenList>,
}

impl Taken {
    /// Why lists did not count.
    pub fn refused(&self) -> impl Iterator<Item = &NotTaken> {
        self.lists.iter().filter_map(|list| match list {
            TakenList::Refused(why) => Some(why),
            TakenList::New
            | TakenList::SignedAgain
            | TakenList::Known
            | TakenList::TwoOfOneNumber
            | TakenList::ServerIsGone => None,
        })
    }

    /// Whether this server has a paper now that it did not have.
    #[must_use]
    pub fn brought_news(&self) -> bool {
        let map = match &self.map {
            Some(Offered::Took(_)) => true,
            Some(Offered::Same | Offered::Older | Offered::Refused(_)) | None => false,
        };
        map || self.lists.iter().any(TakenList::is_kept)
    }
}

impl TakenList {
    const fn is_kept(&self) -> bool {
        match self {
            TakenList::New | TakenList::SignedAgain => true,
            TakenList::Known
            | TakenList::TwoOfOneNumber
            | TakenList::ServerIsGone
            | TakenList::Refused(_) => false,
        }
    }
}

/// How a try of the databases in a new list ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tried {
    /// Every address answered to its token. The server uses the list from now on.
    AllAnswer,
    /// These did not. The server goes on with the list it had.
    Silent(Vec<String>),
}

// ---- what a server holds --------------------------------------------------------------------------------------------------------

/// The lists in memory, each one checked.
#[derive(Debug, Clone, Default)]
struct Lists {
    /// The newest of every server.
    newest: BTreeMap<ServerId, DatabaseList>,
    /// The one of this server that it works with. While a newer one is tried, or was refused, this is an older one.
    used: Option<DatabaseList>,
    /// The number of the newest list of this server that did not work, and the databases that did not answer.
    refused: Option<(u64, Vec<String>)>,
}

/// [`Lists`] as they stand in [`LISTS_FILE`].
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListsFile {
    newest: Vec<SignedDatabases>,
    used: Option<SignedDatabases>,
}

/// How [`LISTS_FILE`] stands to what is in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OnDisk {
    Same,
    /// The last write failed, for example on a full disk. The next round writes again.
    Behind,
}

/// The papers of this server. The map itself is in [`MapState`], which judges every map.
pub struct Papers {
    me: ServerId,
    /// None in tests that keep no files.
    dir: Option<PathBuf>,
    lists: RwLock<Lists>,
    disk: Mutex<OnDisk>,
    /// The servers and numbers of which the operator has heard already that there are two lists.
    told: Mutex<BTreeSet<(ServerId, u64)>>,
}

impl Papers {
    /// The papers in the state home `dir`, each checked again: a list that the disk changed is no list. The map key that signed one may be
    /// over by now, and the list still counts.
    pub fn load(me: ServerId, dir: Option<PathBuf>, map: &MapState) -> Papers {
        let read = dir
            .as_ref()
            .map_or(Read::Absent, |d| read_json_state(&d.join(LISTS_FILE)));
        let file = match read {
            Read::Found(file) => file,
            Read::Absent => ListsFile {
                newest: Vec::new(),
                used: None,
            },
            // the other servers have them all
            Read::Failed(why) => {
                log::error!(target: "azlin::papers", "the lists of the databases do not read ({why}): the other servers are asked for them");
                ListsFile {
                    newest: Vec::new(),
                    used: None,
                }
            }
        };
        let trust = map.trust(&[]);
        let checked = |signed: &SignedDatabases| match signed.check_kept(&trust) {
            Ok(list) => Some(list),
            Err(why) => {
                log::error!(target: "azlin::papers", "a list of databases in {LISTS_FILE} does not count: {why}");
                None
            }
        };
        let newest = file.newest.iter().filter_map(checked);
        let lists = Lists {
            newest: newest.map(|list| (list.server(), list)).collect(),
            used: file
                .used
                .as_ref()
                .and_then(checked)
                .filter(|list| list.server() == me),
            refused: None,
        };
        Papers {
            me,
            dir,
            lists: RwLock::new(lists),
            disk: Mutex::new(OnDisk::Same),
            told: Mutex::new(BTreeSet::new()),
        }
    }

    fn read<R>(&self, look: impl FnOnce(&Lists) -> R) -> R {
        look(&self.lists.read().unwrap_or_else(|p| p.into_inner()))
    }

    /// What this server has, to ask another one for what is newer.
    pub fn have(&self, map: &MapState) -> Have {
        Have {
            map: map.memory().and_then(|held| held.mark().ok()),
            lists: self.read(|lists| {
                let marks = lists.newest.iter();
                marks
                    .map(|(server, l)| (*server, ListMark::of(l)))
                    .collect()
            }),
        }
    }

    /// The papers of this server that somebody with `theirs` does not have, at most about [`ANSWER_MAX`] bytes of them. The map goes
    /// first, because it says which servers there are.
    pub fn newer_than(&self, map: &MapState, theirs: &Have) -> Bundle {
        self.newer_within(map, theirs, ANSWER_MAX)
    }

    fn newer_within(&self, map: &MapState, theirs: &Have, max: usize) -> Bundle {
        let mut bundle = Bundle::default();
        let mut bytes = 0usize;
        if let Some(held) = map.current() {
            let mine = held.memory.mark().ok();
            // the same number with another hash goes too: then he sees both, and nobody deletes until the operator has settled it
            let is_news = match (mine, theirs.map) {
                (Some(mine), Some(theirs)) => mine != theirs && mine.number() >= theirs.number(),
                (Some(_), None) => true,
                (None, Some(_) | None) => false,
            };
            if is_news {
                bytes = bytes.saturating_add(held.row.body.len());
                bundle.map = Some(held.row.clone());
            }
        }
        self.read(|lists| {
            for (server, list) in &lists.newest {
                if !ListMark::of(list).is_news_beside(theirs.lists.get(server)) {
                    continue;
                }
                let more = list.signed().body.len();
                let first = bundle.map.is_none() && bundle.lists.is_empty();
                if !first && bytes.saturating_add(more) > max {
                    bundle.rest = Rest::MoreIsThere;
                    break;
                }
                bytes = bytes.saturating_add(more);
                bundle.lists.push(list.signed().clone());
            }
        });
        if bundle.map.is_some() || !bundle.lists.is_empty() {
            bundle.keys = map.key_rows();
        }
        bundle
    }

    /// Judges papers, whoever brought them: another server, AzCtl or the control database. A paper that does not count changes no other
    /// one.
    pub fn take(&self, map: &MapState, bundle: &Bundle, now: i64) -> Taken {
        let offered = bundle
            .map
            .as_ref()
            .map(|row| map.offered(&bundle.keys, row, now));
        let trust = map.trust(&bundle.keys);
        let taken = Taken {
            map: offered,
            lists: bundle
                .lists
                .iter()
                .map(|signed| self.take_list(map, &trust, signed, now))
                .collect(),
        };
        let behind = *self.disk.lock().unwrap_or_else(|p| p.into_inner()) == OnDisk::Behind;
        if behind || taken.lists.iter().any(TakenList::is_kept) {
            self.write();
        }
        taken
    }

    fn take_list(
        &self,
        map: &MapState,
        trust: &MapTrust,
        signed: &SignedDatabases,
        now: i64,
    ) -> TakenList {
        let list = match signed.check(trust, now) {
            Ok(list) => list,
            Err(why) => return TakenList::Refused(why),
        };
        let server = list.server();
        if is_removed(map, server) {
            self.forget(server);
            return TakenList::ServerIsGone;
        }
        let mut lists = self.lists.write().unwrap_or_else(|p| p.into_inner());
        let beside = match lists.newest.get(&server) {
            Some(held) => list.beside(held),
            None => Beside::Newer,
        };
        match beside {
            Beside::Newer => {
                let number = list.number();
                lists.newest.insert(server, list);
                log::info!(target: "azlin::papers", "list {number} of the databases of server {server} is here");
                TakenList::New
            }
            Beside::SignedAgain => {
                // the databases are the same, so the one in use changes its signature with it
                if lists.used.as_ref().is_some_and(|used| {
                    used.server() == server && used.signed().body == list.signed().body
                }) {
                    lists.used = Some(list.clone());
                }
                lists.newest.insert(server, list);
                TakenList::SignedAgain
            }
            Beside::TwoOfOneNumber => {
                let number = list.number();
                drop(lists);
                self.tell_of_two(server, number);
                TakenList::TwoOfOneNumber
            }
            Beside::Same | Beside::Older | Beside::OtherServer => TakenList::Known,
        }
    }

    /// Once for each number: the other servers bring the second list again and again.
    fn tell_of_two(&self, server: ServerId, number: u64) {
        let mut told = self.told.lock().unwrap_or_else(|p| p.into_inner());
        if told.insert((server, number)) {
            crate::event!(
                log::Level::Error,
                "map_refused",
                "there are two lists of the databases with the number {number} for server {server}, both signed by the operator: this server keeps the first one. A new list ends it (`azctl db token rotate`)"
            );
        }
    }

    fn forget(&self, server: ServerId) {
        let mut lists = self.lists.write().unwrap_or_else(|p| p.into_inner());
        let had = lists.newest.remove(&server).is_some();
        drop(lists);
        if had {
            self.write();
        }
    }

    /// Writes the lists down. When the disk does not take them they count all the same, and the next round writes again: after a restart
    /// this server asks the others for what is missing.
    fn write(&self) {
        let Some(dir) = &self.dir else {
            return;
        };
        // held until the file is written: of two writes at once the one with the newer lists has to be the last
        let mut disk = self.disk.lock().unwrap_or_else(|p| p.into_inner());
        let file = self.read(|lists| ListsFile {
            newest: lists.newest.values().map(|l| l.signed().clone()).collect(),
            used: lists.used.as_ref().map(|l| l.signed().clone()),
        });
        let written = serde_json::to_vec(&file)
            .map_err(std::io::Error::other)
            .and_then(|b| crate::util::durable::DurableFile::new(dir.join(LISTS_FILE)).replace(&b));
        *disk = match written {
            Ok(()) => OnDisk::Same,
            Err(e) => {
                log::error!(target: "azlin::papers", "{LISTS_FILE} is not written: {e}; the next round writes it again");
                OnDisk::Behind
            }
        };
    }

    /// The list that this server works with. None: it works with the address and the token of its node.toml.
    pub fn used(&self) -> Option<DatabaseList> {
        self.read(|lists| lists.used.clone())
    }

    /// The newest list of this server, when it does not work with it yet. One whose databases did not answer comes again with every
    /// round: a database that was away for a minute is no reason to stay with the old one for ever.
    pub fn to_try(&self) -> Option<DatabaseList> {
        self.read(|lists| {
            let newest = lists.newest.get(&self.me)?;
            let used = lists.used.as_ref().map_or(0, DatabaseList::number);
            (newest.number() > used).then(|| newest.clone())
        })
    }

    /// How the try of `list` ended. From [`Tried::AllAnswer`] on it is the one in use, unless a newer one has come meanwhile; that one is
    /// tried next.
    pub fn tried(&self, list: &DatabaseList, how: Tried) {
        let mut lists = self.lists.write().unwrap_or_else(|p| p.into_inner());
        match how {
            Tried::AllAnswer => {
                lists.used = Some(list.clone());
                lists.refused = None;
            }
            Tried::Silent(databases) => lists.refused = Some((list.number(), databases)),
        }
        drop(lists);
        self.write();
    }

    /// What this server says about its list in its signed report: AzCtl ends an old database when every server uses the new list.
    pub fn held(&self) -> HeldList {
        self.read(|lists| {
            let uses = lists.used.as_ref().map(DatabaseList::number);
            match (&lists.refused, uses) {
                (Some((offered, databases)), _) if *offered > uses.unwrap_or(0) => {
                    HeldList::Refused {
                        uses: uses.unwrap_or(0),
                        offered: *offered,
                        databases: databases.clone(),
                    }
                }
                (Some(_) | None, Some(number)) => HeldList::Uses { number },
                (Some(_) | None, None) => HeldList::None,
            }
        })
    }
}

// ---- into use -------------------------------------------------------------------------------------------------------------------

/// What an address of a database said to this server and its token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Knock {
    LetIn,
    /// It did not answer, or it did not let this server in: the reason, without the token.
    Not(String),
}

/// Whoever reaches the databases for this server: the program that holds the tokens, and in tests a list of names.
pub trait Doors {
    /// Asks the database for one row, so that a token that has ended shows itself.
    fn knock(&self, database: Database, at: &OpenAddress) -> impl Future<Output = Knock> + Send;

    /// From now on the databases are asked here, and nowhere else.
    fn use_from_now_on(
        &self,
        places: &BTreeMap<Database, OpenPlace>,
    ) -> impl Future<Output = Result<(), String>> + Send;
}

/// How a server came to its databases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entered {
    /// It works with this list from now on.
    With { number: u64 },
    /// There was no newer list than the one in use.
    NoNewList,
    /// Some addresses did not let it in, so it goes on as before. The reasons, by database.
    Stayed(Vec<(Database, String)>),
}

/// Tries the newest list of this server and changes over when every address in it lets the server in, the older addresses too: a
/// server that finds out later that the way back is shut finds out on the wrong day.
///
/// `unseal` opens what is sealed to the key of this server.
pub async fn enter<E>(
    papers: &Papers,
    unseal: impl Fn(&[u8], &[u8]) -> Result<Zeroizing<Vec<u8>>, E>,
    doors: &impl Doors,
) -> Entered {
    let Some(list) = papers.to_try() else {
        return Entered::NoNewList;
    };
    let mut shut = Vec::new();
    match list.open(papers.me, unseal) {
        Ok(places) => {
            for (database, place) in &places {
                for why in knock_at(*database, place, doors).await {
                    shut.push((*database, why));
                }
            }
            if shut.is_empty() {
                match doors.use_from_now_on(&places).await {
                    Ok(()) => {
                        papers.tried(&list, Tried::AllAnswer);
                        return Entered::With {
                            number: list.number(),
                        };
                    }
                    Err(why) => shut.extend(places.keys().map(|db| (*db, why.clone()))),
                }
            }
        }
        // the list is of this server, so what remains is a token that does not open: the reason names the database
        Err(why) => shut.extend(list.addresses().map(|(db, _)| (db, why.to_string()))),
    }
    let mut names: Vec<_> = shut.iter().map(|(db, _)| db.name().to_string()).collect();
    names.dedup();
    papers.tried(&list, Tried::Silent(names));
    Entered::Stayed(shut)
}

/// Why addresses of one database did not let this server in; empty when all did.
async fn knock_at(database: Database, place: &OpenPlace, doors: &impl Doors) -> Vec<String> {
    let mut shut = Vec::new();
    let (at, older) = match place {
        // no address: it shows itself when it is used
        OpenPlace::OnServer { file: _ } => return shut,
        OpenPlace::Remote { kind: _, at, older } => (at, older),
    };
    for at in std::iter::once(at).chain(older) {
        match doors.knock(database, at).await {
            Knock::LetIn => {}
            Knock::Not(why) => shut.push(format!("{}: {why}", at.url)),
        }
    }
    shut
}

/// The list that this server used before it stopped, brought into use again. Without this its first question would go to the address
/// of its node.toml, which may be over for a year.
///
/// # Errors
/// Why it is not in use. The newest list is tried with the next round all the same.
pub async fn enter_again<E>(
    papers: &Papers,
    unseal: impl Fn(&[u8], &[u8]) -> Result<Zeroizing<Vec<u8>>, E>,
    doors: &impl Doors,
) -> Result<Entered, String> {
    let Some(list) = papers.used() else {
        return Ok(Entered::NoNewList);
    };
    let places = list.open(papers.me, unseal).map_err(|e| e.to_string())?;
    doors.use_from_now_on(&places).await?;
    Ok(Entered::With {
        number: list.number(),
    })
}

// ---- from server to server ------------------------------------------------------------------------------------------------------

/// So often this server asks others for papers.
const ASK_EVERY: Duration = Duration::from_secs(30);
/// So many it asks each time, the next ones in turn.
const ASKED_AT_ONCE: usize = 3;
/// It reads its own list in the control database every so many rounds: that is every five minutes.
const DATABASE_EVERY: u32 = 10;
/// At most so many answers in a row from one server. 1024 lists of 40 KiB are 40 answers.
const ANSWERS_IN_A_ROW: u32 = 64;

/// The answer to `/rpc/papers`: the papers that the other server lacks.
///
/// # Errors
/// The question does not read.
pub fn answer(papers: &Papers, map: &MapState, question: &[u8]) -> Result<Vec<u8>, String> {
    let theirs: Have = serde_json::from_slice(question).map_err(|e| format!("papers: {e}"))?;
    serde_json::to_vec(&papers.newer_than(map, &theirs)).map_err(|e| format!("papers: {e}"))
}

/// Asks `server` until it has no more news. `ask` carries the question there.
///
/// # Errors
/// It did not answer.
pub async fn ask_one<A, F, E>(
    papers: &Papers,
    map: &MapState,
    server: u64,
    now: impl Fn() -> i64,
    ask: A,
) -> Result<(), E>
where
    A: Fn(u64, Have) -> F,
    F: Future<Output = Result<Bundle, E>>,
{
    for _ in 0..ANSWERS_IN_A_ROW {
        let bundle = ask(server, papers.have(map)).await?;
        let taken = papers.take(map, &bundle, now());
        for why in taken.refused() {
            log::warn!(target: "azlin::papers", "server {server} brought a list of databases that does not count: {why}");
        }
        match bundle.rest {
            Rest::ThatIsAll => break,
            // it would bring the same ones again
            Rest::MoreIsThere if !taken.brought_news() => break,
            Rest::MoreIsThere => {}
        }
    }
    Ok(())
}

/// The other servers of the newest map, by their numbers.
fn others(map: &MapState, me: ServerId) -> Vec<u64> {
    let Some(held) = map.current() else {
        return Vec::new();
    };
    let members = held.map.members().map(|s| s.id);
    members.filter(|id| *id != me).map(u64::from).collect()
}

/// Asks others for papers for as long as the server runs, and the control database for the own list.
pub async fn papers_loop(node: Arc<Node>) {
    let (Some(papers), Some(map)) = (&node.papers, node.control.map()) else {
        return;
    };
    let (mut turn, mut round) = (0usize, 0u32);
    loop {
        tokio::time::sleep(ASK_EVERY).await;
        let others = others(map, papers.me);
        let asked = others.iter().cycle().skip(turn);
        for server in asked.take(ASKED_AT_ONCE.min(others.len())) {
            let ask = |server: u64, have: Have| {
                let node = Arc::clone(&node);
                async move { node.cluster.papers(server, &have).await }
            };
            if let Err(e) = ask_one(papers, map, *server, crate::util::now, ask).await {
                log::debug!(target: "azlin::papers", "server {server} gave no papers: {e}");
            }
        }
        turn = turn
            .saturating_add(ASKED_AT_ONCE)
            .checked_rem(others.len())
            .unwrap_or(0);
        if round.is_multiple_of(DATABASE_EVERY) {
            match from_database(&node, papers.me).await {
                Read::Found(list) => {
                    let bundle = Bundle {
                        lists: vec![list],
                        ..Bundle::default()
                    };
                    for why in papers.take(map, &bundle, crate::util::now()).refused() {
                        log::warn!(target: "azlin::papers", "the list of the databases in the control database does not count: {why}");
                    }
                }
                Read::Absent => {}
                // the other servers bring it
                Read::Failed(e) => {
                    log::warn!(target: "azlin::papers", "the list of the databases is not read from the control database: {e}");
                }
            }
        }
        round = round.wrapping_add(1);
    }
}

/// The newest list of this server in the control database.
async fn from_database(node: &Node, me: ServerId) -> Read<SignedDatabases> {
    let Some(client) = node.control.client() else {
        return Read::Absent;
    };
    let rows = client
        .query(
            "select key_gen, sig, body from database_lists where server = ? order by number desc limit 1",
            args![i64::from(me)],
        )
        .await;
    let rows = match rows {
        Ok(rows) => rows,
        Err(e) => return Read::Failed(e.to_string()),
    };
    match rows.first() {
        Some(row) => Read::total(list_of(&row)),
        None => Read::Absent,
    }
}

fn list_of(row: &Row<'_>) -> Result<SignedDatabases, String> {
    let gen = row.int("key_gen").map_err(|e| e.to_string())?;
    Ok(SignedDatabases {
        key_gen: u32::try_from(gen).map_err(|_| format!("{gen} is no number of a map key"))?,
        sig: row.text("sig").map_err(|e| e.to_string())?,
        body: row.text("body").map_err(|e| e.to_string())?,
    })
}

/// Whether the newest map says that `server` was removed. One that the map does not name yet may be a new one.
fn is_removed(map: &MapState, server: ServerId) -> bool {
    let state = map
        .current()
        .and_then(|held| held.map.server(server).map(|s| s.state));
    match state {
        Some(ServerState::Removed) => true,
        Some(ServerState::Member) | None => false,
    }
}

#[cfg(test)]
#[path = "papers_test.rs"]
mod tests;
