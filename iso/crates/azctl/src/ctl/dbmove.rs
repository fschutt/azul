//! `azctl db token rotate` and `azctl db move`: new tokens for the servers, and an address of its own for a database.
//!
//! ```text
//! azctl db token rotate                      a new list with new tokens for every server; the old tokens run out by themselves
//! azctl db token rotate --server 4           the same for one server, such as a new one that has none yet
//! azctl db token rotate --stolen rel         ends every token of `rel` that there is, and makes new ones
//! azctl db move rel                          `rel` gets a database of its own, and leaves the one of `ctl`
//! ```
//!
//! **How a database moves.** Nobody may still read at the old place when its rows go, so the order is fixed, and each step begins only
//! with the proof that the one before is done:
//!
//! 1. The new database is made, gets its tables and a copy of the rows. From here on azctl uses it.
//! 2. Every server gets a list with the new address, and tokens that open the new place.
//! 3. Every server says with its own signature that it uses this list ([`EverybodyMoved`]).
//! 4. What was written at the old place in the meantime is copied, and then the old tables are deleted.
//!
//! The command does what it can and says what it waits for. Whoever runs it again goes on from there: it looks at what is there and keeps
//! no notes. So a run that is cut off does no harm.

pub mod lists;

use std::collections::{BTreeMap, BTreeSet};

use azlin_proto::args;
use azlin_proto::dbs::Target;
use azlin_proto::hrana::{Client, HttpPost, Stmt, Value};
use azlin_proto::placement::endpoints::{DatabaseList, Zeroizing};
use azlin_proto::placement::map::{ClusterMap, ServerId};
use azlin_proto::placement::sign::{MapKey, MapTrust};
use azlin_proto::q::Db;
use azlin_proto::server_word::{HeldList, NoWord};
use serde_json::json;

use azinit::s3d::papers::Bundle;
use azinit::util::http::control_client;
use azinit::util::now;

use super::account_order;
use super::config::{confirm, secret_name, CtlConfig};
use super::control::Ctl;
use super::dbcheck;
use super::dbsetup::{self, database_name, provider_name, TOKEN_DAYS};
use super::keychain;
use super::map::end_key::sign_ends_again;
use super::map::{own_trust, published, signing_key, DEFAULT_CLUSTER};
use super::out::{self, Action};
use super::providers::configured;
use super::secrets;
use super::target::{Target as Hit, TargetKind, Targets};
use super::turso::{May, Platform, Wire};

use lists::{Address, NewList, NotYet, ServerTokens, SignedAgain, Tokens};

/// So many rows are copied at a time. A part of a release has about a megabyte, and a request takes some dozens.
const ROWS_AT_A_TIME: u32 = 20;

// ---- the tokens that Turso makes -----------------------------------------------------------------------------------------------

/// The databases of one environment at Turso.
struct AtTurso<'a, W> {
    platform: &'a Platform,
    wire: &'a W,
    env: &'a str,
    /// The name of the database `ctl`.
    ctl: String,
}

impl<W: Wire> AtTurso<'_, W> {
    /// The name of `db` at Turso.
    fn name(&self, db: Db) -> String {
        match db {
            Db::Ctl => self.ctl.clone(),
            Db::Rel | Db::Ops | Db::Accounts | Db::Biz | Db::Fleet | Db::Tele | Db::Bulk => {
                database_name(self.env, db)
            }
        }
    }

    /// Ends every token of `db`, whoever has it.
    async fn end_all_tokens(&self, db: Db) -> anyhow::Result<()> {
        let ended = self.platform.invalidate(self.wire, &self.name(db)).await;
        ended.map_err(|why| {
            out::err(
                out::REFUSED,
                format!("the tokens of {} were not ended: {why}", db.name()),
            )
        })
    }

    /// A token with every right, for azctl or for the payments service.
    async fn full(&self, db: Db) -> anyhow::Result<Zeroizing<String>> {
        let name = self.name(db);
        let made = self.platform.mint(self.wire, &name, TOKEN_DAYS, May::Write);
        made.await
            .map(Zeroizing::new)
            .map_err(|why| out::err(out::REFUSED, format!("no token of {}: {why}", db.name())))
    }
}

impl<W: Wire> Tokens for AtTurso<'_, W> {
    async fn mint(&self, of: Db, may: May) -> Result<Zeroizing<String>, String> {
        let name = self.name(of);
        let made = self.platform.mint(self.wire, &name, TOKEN_DAYS, may).await;
        made.map(Zeroizing::new)
    }
}

/// The key of Turso's Platform API, and the name of the database `ctl` there.
fn at_turso(cfg: &CtlConfig, env: &str) -> anyhow::Result<(Platform, String)> {
    let missing = |what: &str| {
        out::err(
            out::NOT_CONFIGURED,
            format!("tokens are made with Turso's Platform API, and {env} has no {what}: the Setup page asks for it"),
        )
    };
    let platform = dbsetup::platform(cfg, env)?
        .ok_or_else(|| missing("Platform API token (or no turso_org)"))?;
    let ctl = secrets::get(cfg, &format!("{env}/token-server.turso_database"))
        .ok()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| missing("turso_database"))?;
    Ok((platform, ctl))
}

// ---- the cluster ------------------------------------------------------------------------------------------------------------------

/// The signed map of the cluster and the keys that count.
struct Cluster {
    map: ClusterMap,
    trust: MapTrust,
}

impl Cluster {
    async fn read(ctl: &Ctl, env: &str, name: &str) -> anyhow::Result<Cluster> {
        let trust = own_trust(ctl, env).await?;
        let (_, map) = published(ctl, env, name).await?.ok_or_else(|| {
            out::err(
                out::REFUSED,
                format!("cluster {name} has no map yet, and a list is sealed to the servers that the map names"),
            )
        })?;
        Ok(Cluster { map, trust })
    }

    /// The servers of the cluster by number and name: all, or the one that is named.
    fn servers(&self, only: Option<ServerId>) -> anyhow::Result<Vec<(ServerId, String)>> {
        let all = self.map.members().map(|s| (s.id, s.name.clone()));
        let servers: Vec<_> = all
            .filter(|(id, _)| only.is_none_or(|only| only == *id))
            .collect();
        match (servers.is_empty(), only) {
            (false, _) => Ok(servers),
            (true, Some(id)) => Err(out::err(
                out::REFUSED,
                format!("the map has no server {id}. `azctl map apply` takes a new one in"),
            )),
            (true, None) => Err(out::err(out::REFUSED, "the map has no server")),
        }
    }
}

/// New lists for `servers`, with a new token of every address, tried before anything is signed and handed out in one step.
async fn new_lists<T: Tokens>(
    cfg: &CtlConfig,
    ctl: &Ctl,
    cluster: &Cluster,
    key: &MapKey,
    tokens: &T,
    servers: &[(ServerId, String)],
) -> anyhow::Result<Vec<NewList>> {
    let addresses = lists::addresses_of(ctl);
    let mut made: Vec<ServerTokens> = Vec::new();
    for (server, name) in servers {
        made.push(lists::mint(tokens, &addresses, *server, name).await?);
    }
    let targets: Vec<Target> = dbcheck::descriptors(cfg, &ctl.env)?
        .into_iter()
        .filter(|d| d.described)
        .map(|d| Target {
            db: d.db,
            url: d.url,
        })
        .collect();
    let http = control_client(&ctl.url, None).http().clone();
    lists::prove(&http, &targets, &made).await?;
    let new = lists::sign(ctl, &cluster.map, &cluster.trust, key, &made).await?;
    lists::hand_out(ctl, &new).await?;
    Ok(new)
}

/// One line for each list: `server azlin1: list 4`.
fn lines(new: &[NewList]) -> Vec<String> {
    let line = |list: &NewList| format!("server {}: list {}", list.name, list.number);
    new.iter().map(line).collect()
}

// ---- azctl db token rotate --------------------------------------------------------------------------------------------------------

/// What `azctl db token rotate` replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renew {
    /// The tokens of every server.
    Servers,
    /// Those of one server.
    Server(ServerId),
    /// Every token of this database: somebody else may have one.
    Stolen(Db),
}

/// What the person says after `azctl db token rotate`.
#[derive(clap::Args, Debug, Clone)]
pub struct RotateTokens {
    /// This server alone, by its number: one that has no list yet, for example.
    #[arg(long, conflicts_with = "stolen")]
    pub server: Option<ServerId>,
    /// End every token of this database at once, because somebody else may have one: ctl, rel, ops and so on.
    #[arg(long, value_parser = database)]
    pub stolen: Option<Db>,
    #[arg(long, default_value = DEFAULT_CLUSTER)]
    pub cluster: String,
    #[arg(long)]
    pub dry_run: bool,
}

impl RotateTokens {
    #[must_use]
    pub fn renew(&self) -> Renew {
        match (self.stolen, self.server) {
            (Some(db), _) => Renew::Stolen(db),
            (None, Some(server)) => Renew::Server(server),
            (None, None) => Renew::Servers,
        }
    }
}

/// What the person says after `azctl db move`.
#[derive(clap::Args, Debug, Clone)]
pub struct MoveDatabase {
    /// The database that gets an address of its own: rel.
    #[arg(value_parser = database)]
    pub database: Db,
    #[arg(long, default_value = DEFAULT_CLUSTER)]
    pub cluster: String,
    #[arg(long)]
    pub dry_run: bool,
}

/// The database with the name `text`.
///
/// # Errors
/// There is none; the answer has the names of all.
pub fn database(text: &str) -> Result<Db, String> {
    let named = Db::ALL.into_iter().find(|db| db.name() == text);
    named.ok_or_else(|| {
        let names: Vec<&str> = Db::ALL.into_iter().map(Db::name).collect();
        format!("the databases are {}", names.join(", "))
    })
}

/// `azctl db token rotate`: new tokens for the servers, and after a theft for everybody. The plan (`dry_run`) changes nothing.
///
/// # Errors
/// There is no Platform API token, no map, or no such server; Turso or the database refuses. After [`Renew::Stolen`] has ended the old
/// tokens, a second run goes on where the first one stopped.
pub async fn rotate_tokens(
    cfg: &mut CtlConfig,
    ctl: &Ctl,
    cluster: &str,
    renew: Renew,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let env = ctl.env.clone();
    let (platform, ctl_name) = at_turso(cfg, &env)?;
    let wire = super::http::shared();
    let turso = AtTurso {
        platform: &platform,
        wire: &wire,
        env: &env,
        ctl: ctl_name,
    };
    let what = match renew {
        Renew::Servers => "make new tokens for every server".to_string(),
        Renew::Server(server) => format!("make new tokens for server {server}"),
        Renew::Stolen(db) => format!("end every token of {} and make new ones", db.name()),
    };
    let mut a = match renew {
        Renew::Servers | Renew::Server(_) => Action::new("db token rotate", dry_run, what.clone()),
        Renew::Stolen(db) => {
            let of = address_of(ctl, db);
            let mut a = Action::destructive(
                "db token rotate",
                dry_run,
                what.clone(),
                Targets::one(Hit::own(
                    TargetKind::Key,
                    format!("every token of the database {}", turso.name(of)),
                )),
            );
            a.steps
                .push(format!("end the tokens of {}", turso.name(of)));
            a.steps.extend(holders(of).iter().map(|h| h.step(of)));
            if of != db {
                a.warnings.push(format!(
                    "{} lies beside ctl, so this ends the tokens of ctl too, and those of everything else that lies there",
                    db.name()
                ));
            }
            a
        }
    };
    a.steps.push(
        "make a token of every address for each server, and try that it opens its own database and no other".to_string(),
    );
    a.steps
        .push("sign the lists with the map key and put them into the control database".to_string());
    if dry_run {
        return Ok(a);
    }
    if !confirm(&format!("{what}?"), yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }

    if let Renew::Stolen(db) = renew {
        let of = address_of(ctl, db);
        a.warnings
            .extend(renew_everybody(cfg, ctl, &turso, of).await?);
    }
    let own = Ctl::connect(cfg, &env)?;
    let found = Cluster::read(&own, &env, cluster).await?;
    let only = match renew {
        Renew::Server(server) => Some(server),
        Renew::Servers | Renew::Stolen(_) => None,
    };
    let servers = found.servers(only)?;
    let key = signing_key(&own, &env).await?;
    let new = new_lists(cfg, &own, &found, &key, &turso, &servers).await?;
    match renew {
        Renew::Servers | Renew::Server(_) => a.warnings.push(
            "the tokens before stay good until they run out: `--stolen` ends them at once".to_string(),
        ),
        Renew::Stolen(db) if address_of(ctl, db) == Db::Ctl => a.warnings.push(
            "the servers cannot ask the control database now, because their tokens have ended. Give one of them the new lists (`papers` in the answer with --json): the others get them from it"
                .to_string(),
        ),
        Renew::Stolen(_) => {}
    }
    // the tokens in it are sealed, each to its server
    let papers = Bundle {
        keys: found.trust.rows().to_vec(),
        lists: new.iter().map(|new| new.list.clone()).collect(),
        ..Bundle::default()
    };
    a.finish(json!({ "lists": lines(&new), "papers": papers }));
    Ok(a)
}

/// The database at whose address `db` lies.
fn address_of(ctl: &Ctl, db: Db) -> Db {
    if ctl.is_here(db) {
        Db::Ctl
    } else {
        db
    }
}

/// Who has a token of a database besides the servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holder {
    AzCtl,
    PaymentsService,
    Watcher,
}

/// The holders of a token of the database `of`, AzCtl first: without its own token it can give the others none.
fn holders(of: Db) -> &'static [Holder] {
    match of {
        Db::Ctl => &[Holder::AzCtl, Holder::PaymentsService, Holder::Watcher],
        Db::Accounts | Db::Biz => &[Holder::AzCtl, Holder::PaymentsService],
        Db::Rel | Db::Ops | Db::Fleet | Db::Tele | Db::Bulk => &[Holder::AzCtl],
    }
}

impl Holder {
    fn step(self, of: Db) -> String {
        let of = of.name();
        match self {
            Holder::AzCtl => format!("make a new token of {of} for azctl"),
            Holder::PaymentsService => format!("make a new token of {of} for the payments service"),
            Holder::Watcher => format!("make a new token of {of} for the watcher"),
        }
    }

    /// Keeps `token` where this holder finds it. The answer is what the person still has to do.
    fn keep(
        self,
        cfg: &mut CtlConfig,
        env: &str,
        of: Db,
        token: &str,
    ) -> anyhow::Result<Option<String>> {
        let secret = |file: &str| {
            let key = match of {
                Db::Ctl => "control_token".to_string(),
                Db::Rel | Db::Ops | Db::Accounts | Db::Biz | Db::Fleet | Db::Tele | Db::Bulk => {
                    format!("{}_token", of.name())
                }
            };
            format!("{env}/{file}.{key}")
        };
        match (self, of) {
            (Holder::AzCtl, Db::Ctl) => {
                keychain::put(&secret_name(env, "turso-token"), "the Turso token", token)?;
                Ok(None)
            }
            (Holder::AzCtl, _) => {
                let values = BTreeMap::from([("token".to_string(), token.to_string())]);
                configured::set(cfg, env, &provider_name(of), &values, false)?;
                Ok(None)
            }
            (Holder::PaymentsService, _) => {
                secrets::set(cfg, &secret("token-server"), token)?;
                Ok(Some("the payments service has no access until it gets its new token: `azctl secrets push token-server`".to_string()))
            }
            (Holder::Watcher, _) => {
                secrets::set(cfg, &secret("watcher"), token)?;
                Ok(Some("the watcher has no access until it gets its new token: `azctl secrets push watcher`".to_string()))
            }
        }
    }
}

/// Ends every token of the database `of` and gives everybody but the servers a new one.
///
/// A run that was cut off may have ended them already. Then azctl's own token does not open the database, and ending them again does no
/// harm: nobody has a new one yet.
async fn renew_everybody<W: Wire>(
    cfg: &mut CtlConfig,
    ctl: &Ctl,
    turso: &AtTurso<'_, W>,
    of: Db,
) -> anyhow::Result<Vec<String>> {
    turso.end_all_tokens(of).await?;
    let mut left = Vec::new();
    for holder in holders(of) {
        let token = turso.full(of).await?;
        left.extend(holder.keep(cfg, &ctl.env, of, &token)?);
    }
    Ok(left)
}

/// Signs the lists of all servers, the words about ended keys and the orders about accounts again with `key`, when it takes the place of
/// the map key before (`azctl map key rotate` calls it).
///
/// # Errors
/// The database does not answer, or the cluster of `key` has no map.
pub async fn sign_lists_again(ctl: &Ctl, key: &MapKey) -> anyhow::Result<SignedAgain> {
    let name = key.issuer().cluster.to_string();
    let cluster = Cluster::read(ctl, &ctl.env, &name).await?;
    // a removed server keeps the list that it has, and nobody makes it good for longer
    let servers: Vec<ServerId> = cluster.map.members().map(|s| s.id).collect();
    let ours = lists::addresses_of(ctl);
    let mut again = lists::sign_lists_again(ctl, &cluster.trust, key, &ours, &servers).await?;
    let ends = sign_ends_again(ctl, &cluster.trust, key).await?;
    again.ends = ends.signed;
    again.left.extend(ends.left);
    let orders = account_order::sign_again(ctl, &cluster.trust, key).await?;
    again.orders = orders.signed;
    again.left.extend(orders.left);
    Ok(again)
}

// ---- azctl db move ----------------------------------------------------------------------------------------------------------------

/// Whether `db` can get an address of its own.
///
/// # Errors
/// Why not, for the person who asked.
pub fn may_move(db: Db) -> Result<(), &'static str> {
    match db {
        Db::Rel => Ok(()),
        Db::Ctl => Err("ctl stays where it is, and the others leave it"),
        Db::Ops | Db::Accounts | Db::Biz => {
            Err("it has a database of its own from the start: `azctl db setup` makes it")
        }
        Db::Fleet => Err("the restores and the frozen files are still read together with tables of ctl, in one statement"),
        Db::Tele => Err("the watcher and the renewal of the tokens still read it together with the servers of ctl, in one statement"),
        Db::Bulk => Err("the watcher still reads the starts of the servers at the address of ctl"),
    }
}

/// How far a move is, as it is found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// The database has no address of its own yet.
    NotBegun,
    /// These servers have no list with the new address.
    ListsMissing(Vec<ServerId>),
    /// These servers do not use their new list yet.
    Waiting(Vec<(ServerId, NotYet)>),
    /// Every server says that it uses the new address.
    Changed(EverybodyMoved),
}

/// The proof that no server reads or writes at the old address: each has said so with its own signature. Only [`stage`] makes one, and
/// without one nothing is deleted at the old place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EverybodyMoved(());

/// How far the move of `db` is. `lists`: the newest list of each server that the operator signed. `says`: which list each server uses, or
/// why its word does not count.
///
/// A server that knows a list with a higher number than the newest one here gets a new list. Somebody has deleted its row, and nobody can
/// say to which address that list leads.
#[must_use]
pub fn stage(
    db: Db,
    addresses: &[Address],
    servers: &[ServerId],
    lists: &BTreeMap<ServerId, DatabaseList>,
    says: &BTreeMap<ServerId, Result<HeldList, NotYet>>,
) -> Stage {
    if !addresses.iter().any(|address| address.of == db) {
        return Stage::NotBegun;
    }
    let missing: Vec<ServerId> = servers
        .iter()
        .copied()
        .filter(|server| {
            let knows = says.get(server).and_then(|says| says.as_ref().ok());
            let knows = knows.map_or(0, lists::number_in);
            !lists
                .get(server)
                .is_some_and(|list| lists::leads_to(list, addresses) && knows <= list.number())
        })
        .collect();
    if !missing.is_empty() {
        return Stage::ListsMissing(missing);
    }
    let waiting: Vec<(ServerId, NotYet)> = servers
        .iter()
        .filter_map(|server| {
            let wanted = lists.get(server).map_or(u64::MAX, DatabaseList::number);
            let not_yet = match says.get(server) {
                Some(Ok(held)) => lists::uses(held, wanted).err()?,
                Some(Err(why)) => why.clone(),
                None => NotYet::NoWord(NoWord::NoRow),
            };
            Some((*server, not_yet))
        })
        .collect();
    if waiting.is_empty() {
        Stage::Changed(EverybodyMoved(()))
    } else {
        Stage::Waiting(waiting)
    }
}

/// The stage of the move of `db` in `cluster`.
async fn stage_of(ctl: &Ctl, cluster: &Cluster, db: Db) -> anyhow::Result<Stage> {
    let servers: Vec<ServerId> = cluster.map.members().map(|s| s.id).collect();
    let trust = &cluster.trust;
    let there = lists::newest(ctl, trust, &servers, |gen| trust.accepts(gen, now())).await?;
    let words = lists::words(ctl).await?.into_iter();
    let says = words
        .map(|(server, said)| (server, lists::says(said.word)))
        .collect();
    let addresses = lists::addresses_of(ctl);
    Ok(stage(db, &addresses, &servers, &there, &says))
}

/// `azctl db move`: brings the move of `db` as far as it goes now. The plan (`dry_run`) says how far it is and changes nothing.
///
/// # Errors
/// [`may_move`]; there is no Platform API token; a database or Turso refuses. Whatever was done stays, and the next run goes on.
pub async fn move_database(
    cfg: &mut CtlConfig,
    ctl: &Ctl,
    cluster: &str,
    db: Db,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let name = db.name();
    may_move(db).map_err(|why| out::err(out::REFUSED, format!("{name} does not move: {why}")))?;
    let env = ctl.env.clone();
    let found = Cluster::read(ctl, &env, cluster).await?;
    let mut at = stage_of(ctl, &found, db).await?;
    let mut a = Action::destructive(
        "db move",
        dry_run,
        format!("give {name} a database of its own"),
        Targets::one(Hit::own(
            TargetKind::Database,
            format!("the tables of {name} at the address of ctl, when every server has left it"),
        )),
    );
    a.steps = steps_from(&at, name);
    if dry_run {
        a.warnings.extend(who_is_waited_for(&at));
        return Ok(a);
    }
    if !confirm(&format!("go on with the move of {name}?"), yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }

    let (platform, ctl_name) = at_turso(cfg, &env)?;
    let wire = super::http::shared();
    let turso = AtTurso {
        platform: &platform,
        wire: &wire,
        env: &env,
        ctl: ctl_name,
    };
    let mut done = Vec::new();
    let mut moved = Ctl::connect(cfg, &env)?;
    if at == Stage::NotBegun {
        let rows = make_apart(cfg, ctl, &turso, db).await?;
        done.push(format!("{name} has a database of its own with {rows} rows"));
        moved = Ctl::connect(cfg, &env)?;
        at = stage_of(&moved, &found, db).await?;
    }
    if let Stage::ListsMissing(missing) = &at {
        let missing: BTreeSet<ServerId> = missing.iter().copied().collect();
        let mut servers = found.servers(None)?;
        servers.retain(|(id, _)| missing.contains(id));
        let key = signing_key(&moved, &env).await?;
        let new = new_lists(cfg, &moved, &found, &key, &turso, &servers).await?;
        done.extend(lines(&new));
        at = stage_of(&moved, &found, db).await?;
    }
    let ended = match &at {
        Stage::Changed(everybody) => {
            let rows = leave_old_place(&moved, db, everybody).await?;
            done.push(format!(
                "the tables of {name} with {rows} rows were deleted at the old place"
            ));
            true
        }
        Stage::NotBegun | Stage::ListsMissing(_) | Stage::Waiting(_) => {
            a.warnings.extend(who_is_waited_for(&at));
            false
        }
    };
    a.finish(json!({ "done": done, "moved": ended }));
    Ok(a)
}

/// What is still to do, for the plan.
fn steps_from(at: &Stage, name: &str) -> Vec<String> {
    let all = [
        format!("make a database for {name}, with its tables and a copy of the rows"),
        "give every server a list with the new address and new tokens".to_string(),
        "wait until every server says that it uses the list".to_string(),
        format!("copy what came in the meantime, and delete the tables of {name} at the old place"),
    ];
    let done = match at {
        Stage::NotBegun => 0,
        Stage::ListsMissing(_) => 1,
        Stage::Waiting(_) => 2,
        Stage::Changed(_) => 3,
    };
    all.into_iter().skip(done).collect()
}

fn who_is_waited_for(at: &Stage) -> Vec<String> {
    match at {
        Stage::NotBegun | Stage::ListsMissing(_) | Stage::Changed(_) => Vec::new(),
        Stage::Waiting(servers) => {
            let line = |(server, why): &(ServerId, NotYet)| format!("server {server}: {why}");
            let mut lines: Vec<String> = servers.iter().map(line).collect();
            lines.push("a server looks for its list every five minutes. Run the command again: it goes on from here".to_string());
            lines
        }
    }
}

/// Makes the database of `db`, copies its rows and tells azctl where it is. The answer: how many rows.
///
/// A run that was cut off may have made it already; then it is taken, and rows that are in it stay.
async fn make_apart<W: Wire>(
    cfg: &mut CtlConfig,
    ctl: &Ctl,
    turso: &AtTurso<'_, W>,
    db: Db,
) -> anyhow::Result<u64> {
    let name = turso.name(db);
    let refused = |why: String| out::err(out::REFUSED, format!("{name}: {why}"));
    let there = turso.platform.address(turso.wire, &name).await;
    let url = match there.map_err(refused)? {
        Some(url) => url,
        None => {
            let made = turso.platform.create_database(turso.wire, &name).await;
            made.map_err(refused)?
        }
    };
    let token = turso.full(db).await?;
    // no server and no command knows the address before its tables and rows are there
    let new = dbsetup::handle_apart(db, &url, &token);
    dbsetup::apply(&new).await?;
    let rows = copy_rows(&old_place(ctl), new.client(), db).await?;
    let made = dbsetup::Made {
        db,
        name,
        url,
        token: azlin_proto::Secret::new(token.as_str().to_string()),
        server_token: None,
    };
    dbsetup::store(cfg, &ctl.env, &[made])?;
    Ok(rows)
}

/// The address of `ctl` alone: here the rows of a database that has moved are still at the old place.
fn old_place(ctl: &Ctl) -> azinit::util::http::ControlClient {
    control_client(&ctl.url, ctl.client.token())
}

/// Copies what was written at the old place since the first copy, and then deletes the tables there. The answer: how many rows were in
/// them.
async fn leave_old_place(ctl: &Ctl, db: Db, _: &EverybodyMoved) -> anyhow::Result<i64> {
    if ctl.is_here(db) {
        let why = format!("{} has no address of its own", db.name());
        return Err(out::err(out::REFUSED, why));
    }
    // azctl's connection asks for the tables of `db` at the new place
    let old = old_place(ctl);
    copy_rows(&old, &ctl.client, db).await?;
    drop_tables(&old, &ctl.client, db).await
}

/// The tables of `db`, and those that name rows of others last: `images` comes before `image_sigs`.
fn tables(db: Db) -> Vec<String> {
    azlin_proto::hrana::split_sql(azlin_proto::schema::own_sql(db))
        .iter()
        .filter_map(|statement| azlin_proto::hrana::table_of(statement))
        .collect()
}

/// Copies every row of the tables of `db` from one database into another. A row that is there already stays as it is: whoever has moved
/// before writes at the new place, and his row is the newer one.
///
/// # Errors
/// One of the databases does not answer. What was copied stays, and another run copies the rest.
pub async fn copy_rows<A: HttpPost, B: HttpPost>(
    from: &Client<A>,
    to: &Client<B>,
    db: Db,
) -> anyhow::Result<u64> {
    let mut copied = 0;
    let there = tables_in(from).await?;
    for table in tables(db).into_iter().filter(|t| there.contains(t)) {
        let read = format!(
            "select rowid as copied_rowid, * from {table} where rowid > ? order by rowid limit ?"
        );
        let mut last = i64::MIN;
        loop {
            let page = from
                .query(&read, args![last, ROWS_AT_A_TIME])
                .await
                .map_err(|e| super::schema::hint(e, &table))?;
            let mut rows = Vec::new();
            for row in page.iter() {
                last = row.int("copied_rowid")?;
                rows.push(insert(&table, row.cols, row.values)?);
            }
            if rows.is_empty() {
                break;
            }
            let written = to.transaction(&rows).await?;
            copied += written.iter().map(|w| w.affected_rows).sum::<u64>();
        }
    }
    Ok(copied)
}

/// The statement that puts one row of a page into the other database. The first column of the page is the number of the row, which is only
/// for the order.
fn insert(table: &str, cols: &[String], values: &[Value]) -> anyhow::Result<Stmt> {
    let (Some((_, cols)), Some((_, values))) = (cols.split_first(), values.split_first()) else {
        anyhow::bail!("{table}: a row without columns");
    };
    let names: Vec<String> = cols.iter().map(|col| format!("\"{col}\"")).collect();
    let places = vec!["?"; values.len()].join(", ");
    let sql = format!(
        "insert or ignore into {table} ({}) values ({places})",
        names.join(", ")
    );
    Ok(Stmt::new(sql, values.to_vec()))
}

/// Deletes the tables of `db` in `old`, each one only when `new` has at least as many rows. The answer: how many rows were in them.
///
/// The tables go and not only their rows: a computer that still asks at the old place hears "no such table", and not that there is no
/// release.
///
/// # Errors
/// A table has fewer rows in `new`: it stays.
pub async fn drop_tables<A: HttpPost, B: HttpPost>(
    old: &Client<A>,
    new: &Client<B>,
    db: Db,
) -> anyhow::Result<i64> {
    let mut deleted = 0;
    let there = tables_in(old).await?;
    // the rows that name others go before the ones that they name
    for table in tables(db).into_iter().rev().filter(|t| there.contains(t)) {
        let count = format!("select count(*) as n from {table}");
        let (before, now) = (count_of(old, &count).await?, count_of(new, &count).await?);
        if now < before {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "{table} has {before} rows at the old place and {now} at the new one: it stays"
                ),
            ));
        }
        old.execute(&format!("drop table {table}"), vec![]).await?;
        deleted += before;
    }
    Ok(deleted)
}

/// The names of the tables that `client` has. A run that was cut off has deleted some already.
async fn tables_in<H: HttpPost>(client: &Client<H>) -> anyhow::Result<BTreeSet<String>> {
    let sql = "select name from sqlite_master where type = 'table'";
    let rows = client.query(sql, vec![]).await?;
    let names: Result<_, _> = rows.iter().map(|row| row.text("name")).collect();
    Ok(names?)
}

async fn count_of<H: HttpPost>(client: &Client<H>, sql: &str) -> anyhow::Result<i64> {
    let rows = client.query(sql, vec![]).await?;
    let first = rows
        .first()
        .ok_or_else(|| anyhow::anyhow!("a count without a row"))?;
    Ok(first.int("n")?)
}

/// What the commands print when they are done.
#[must_use]
pub fn done_text(a: &Action) -> String {
    let lines = ["done", "lists"].iter().flat_map(|key| {
        let list = a.result[*key].as_array().cloned().unwrap_or_default();
        list.into_iter()
            .filter_map(|line| line.as_str().map(String::from))
    });
    lines.map(|line| format!("{line}\n")).collect()
}

#[cfg(test)]
#[path = "dbmove_tests.rs"]
mod tests;
