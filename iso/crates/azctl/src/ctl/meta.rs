//! `azctl meta skip` and `azctl meta retry`: an entry of the metadata group stops the servers, and the operator decides what becomes of it.
//!
//! All servers apply the same entries, one after the other. A server that one of them stops three times leaves it alone, and with it
//! everything behind it. Its status names the entry. Then the group stands still until the entry is out of the way:
//!
//! - **`skip`**: no server ever applies it. What it wrote is lost. The map key signs that, because whoever can say so can take a change
//!   back that somebody was told is saved.
//! - **`retry`**: the servers try it again. This is for a fault that lay in the server and is gone, such as a broken disk.
//!
//! Both are wrong when the servers do not all do the same: server 1 would then have a file that server 2 does not have, and nobody would
//! notice. So all servers are asked first how they stand to the entry, and one that does not answer means that no order goes out
//! ([`azlin_metasafety::preflight`]). They are asked again right before the first order, because the person took some time to say yes.
//!
//! Example: entry 50 stopped the servers 1 and 2, and server 3 is still at entry 48. `azctl meta skip 50` sends the signed word to server
//! 3 first: without it, server 3 would try the entry when it gets there. If the run breaks off after server 1, the same command sends the
//! word to the others. The servers 1 and 2 go on within half a minute.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use azlin_metasafety::skip::verify_skip;
use azlin_metasafety::{
    retry_preflight, skip_preflight, EntryHash, Preflight, RetryPreflight, ServerReport,
    SignedSkip, SkipPlace, SkipRecord, Stuck,
};
use azlin_proto::admin_doc::{
    LogEntryName, MetaRetryAnswer, MetaSkipAnswer, MetaSkipRequest, NodeAdminStatus, Route,
};
use azlin_proto::control::Node;
use azlin_proto::placement::map::{ClusterMap, ServerState};
use azlin_proto::placement::names::ClusterName;
use azlin_regbase::{DayStart, LeaderTime, LogIndex, MetaGroupId, VoterId};
use clap::Subcommand;
use futures::future::join_all;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use azinit::util::now;

use super::config::confirm;
use super::map;
use super::operation::{self, Operation};
use super::ops::Ops;
use super::out::{self, Action, Progress};
use super::signed::Signed;
use super::target::{Target, TargetKind, Targets};

/// How long a server may take for an order: it waits for the entry that it is applying, and writes the order to its disk.
const ORDER_WAIT: Duration = Duration::from_secs(60);

#[derive(Subcommand, Debug)]
pub enum MetaCmd {
    /// An entry stops the servers: no server ever applies it. What it wrote is lost. Signed with the map key
    Skip {
        /// The number of the entry, as the status of a server names it
        index: u64,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// An entry stopped the servers, and the fault is gone, such as a broken disk: they try it again
    Retry {
        /// The number of the entry, as the status of a server names it
        index: u64,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        #[arg(long)]
        dry_run: bool,
    },
}

/// What the lease of both commands is keyed by. One word for an entry goes out at a time: a new try beside a skip could let one server
/// apply what the others pass over.
#[must_use]
pub fn lease_target(cluster: &str) -> String {
    format!("log:{cluster}")
}

// ---- the servers --------------------------------------------------------------------------------------

/// An order that was not carried out.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NoOrder {
    /// The server said no.
    Refused(String),
    /// No answer came, so it may have been carried out.
    NotKnown(String),
}

/// How the commands reach the servers.
trait Door {
    /// The status of a server, or why there is none.
    async fn status(&self, server: u64) -> Result<NodeAdminStatus, String>;

    /// Gives a server an order. The answer is the text of its document.
    async fn order(&self, server: u64, route: Route, body: &Value) -> Result<String, NoOrder>;

    /// This run is still the only one that gives orders.
    async fn is_ours(&self) -> anyhow::Result<()>;
}

/// The admin ports.
struct AdminPorts<'a> {
    ops: &'a Ops,
    nodes: Vec<Signed<Node>>,
    /// None for a plan.
    run: Option<&'a Operation>,
}

impl AdminPorts<'_> {
    fn node(&self, server: u64) -> Result<&Signed<Node>, String> {
        let id = i64::try_from(server).ok();
        let row = self.nodes.iter().find(|n| Some(n.id) == id);
        row.ok_or_else(|| "the control database has no row for it".to_string())
    }
}

impl Door for AdminPorts<'_> {
    async fn status(&self, server: u64) -> Result<NodeAdminStatus, String> {
        self.ops.node_status(self.node(server)?).await
    }

    async fn order(&self, server: u64, route: Route, body: &Value) -> Result<String, NoOrder> {
        let node = self.node(server).map_err(NoOrder::Refused)?;
        let post = reqwest::Method::POST;
        let sent = self
            .ops
            .admin_send(node, post, route.path(), Some(body), ORDER_WAIT);
        match sent.await {
            Ok((200..=299, text)) => Ok(text),
            Ok((400..=499, why)) => Err(NoOrder::Refused(why.trim().to_string())),
            // a fault in the server, which may have come after it wrote the order to its disk
            Ok((code, why)) => Err(NoOrder::NotKnown(format!("{} (HTTP {code})", why.trim()))),
            Err(why) => Err(NoOrder::NotKnown(why)),
        }
    }

    async fn is_ours(&self) -> anyhow::Result<()> {
        let run = operation::require(self.run)?;
        run.own(&self.ops.ctl, Vec::new()).await?;
        Ok(())
    }
}

/// What one server says about an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Said {
    report: ServerReport,
    /// The servers that get the log, as this one knows them.
    group: Vec<u64>,
}

fn entry_of(name: &LogEntryName) -> Result<Stuck, String> {
    let entry = EntryHash::parse(&name.entry)
        .ok_or_else(|| format!("what it says about entry {} does not read", name.index))?;
    let index = LogIndex::new(name.index);
    Ok(Stuck { index, entry })
}

/// Reads out of the status of a server how it stands to the entry `index`.
///
/// # Errors
/// It does not say. That is never "it has not applied it".
fn said(index: LogIndex, status: &NodeAdminStatus) -> Result<Said, String> {
    let log = status.meta_log.as_ref();
    let log = log.ok_or("its release does not say how it stands to the log of the group")?;
    let state = log.state.as_ref();
    let state = state.ok_or("it cannot read its own metadata now")?;
    let this_one = |list: &[LogEntryName]| -> Result<Option<Stuck>, String> {
        let entries: Vec<Stuck> = list.iter().map(entry_of).collect::<Result<_, _>>()?;
        Ok(entries.into_iter().find(|at| at.index == index))
    };
    let passed = this_one(&state.passed_over)?;
    let waits = this_one(&log.skips)?;
    let stuck = log.stuck.as_ref().map(entry_of).transpose()?;
    let applied = LogIndex::new(log.applied);
    let report = match (passed, waits, stuck) {
        (Some(at), _, _) => ServerReport::PassedOver(at),
        (None, Some(at), _) => ServerReport::SkipWaits(at),
        (None, None, Some(at)) => ServerReport::Stuck(at),
        (None, None, None) => ServerReport::Running { applied },
    };
    Ok(Said {
        report,
        group: state.servers.clone(),
    })
}

/// What all servers say about an entry.
#[derive(Debug, Default)]
struct Heard {
    /// Those that count.
    servers: Vec<VoterId>,
    reports: Vec<(VoterId, ServerReport)>,
    /// Why one gave no answer.
    silent: BTreeMap<u64, String>,
    /// Those that the map has taken out of the cluster and that say nothing.
    left_out: Vec<u64>,
}

/// Asks every server of the map, and every other one that one of them names as a server of the group.
async fn ask(door: &impl Door, map: &ClusterMap, index: LogIndex) -> Heard {
    let mut servers: BTreeSet<u64> = map.members().map(|s| u64::from(s.id)).collect();
    let mut answers: BTreeMap<u64, Result<Said, String>> = BTreeMap::new();
    loop {
        let next: Vec<u64> = servers
            .iter()
            .copied()
            .filter(|server| !answers.contains_key(server))
            .collect();
        if next.is_empty() {
            break;
        }
        let asked = next.iter().map(|server| async move {
            let status = door.status(*server).await?;
            if status.node_id != *server {
                return Err(format!("server {} answers in its place", status.node_id));
            }
            said(index, &status)
        });
        for (server, answer) in next.iter().zip(join_all(asked).await) {
            if let Ok(said) = &answer {
                servers.extend(&said.group);
            }
            answers.insert(*server, answer);
        }
    }
    let mut heard = Heard::default();
    for (server, answer) in answers {
        let report = match answer {
            Ok(said) => said.report,
            // the operator has signed in the map that this one does not come back
            Err(_) if is_removed(map, server) => {
                heard.left_out.push(server);
                continue;
            }
            Err(why) => {
                heard.silent.insert(server, why);
                ServerReport::NoAnswer
            }
        };
        heard.servers.push(VoterId::new(server));
        heard.reports.push((VoterId::new(server), report));
    }
    heard
}

fn is_removed(map: &ClusterMap, server: u64) -> bool {
    let row = map.servers.iter().find(|s| u64::from(s.id) == server);
    row.is_some_and(|row| match row.state {
        ServerState::Removed => true,
        ServerState::Member => false,
    })
}

/// `ams1-s1 (server 1)`, or `server 9` for one that the map does not name.
fn name(map: &ClusterMap, server: u64) -> String {
    match map.servers.iter().find(|s| u64::from(s.id) == server) {
        Some(row) => format!("{} (server {server})", row.name),
        None => format!("server {server}"),
    }
}

fn names(map: &ClusterMap, servers: &[VoterId]) -> String {
    let names: Vec<String> = servers.iter().map(|s| name(map, s.get())).collect();
    names.join(", ")
}

fn refused(why: String) -> anyhow::Error {
    out::err(out::REFUSED, why)
}

impl Heard {
    /// These did not say how they stand to the entry, each with why.
    fn no_answer(&self, map: &ClusterMap, from: &[VoterId]) -> anyhow::Error {
        let each = from.iter().map(|server| {
            let why = self.silent.get(&server.get());
            let why = why.map_or("no answer", String::as_str);
            format!("{}: {why}", name(map, server.get()))
        });
        out::err(
            out::UNREACHABLE,
            format!(
                "nothing was sent: every server has to say first how it stands to this entry.\n{}\nA server that never comes back is taken out of the cluster first: `azctl server remove`",
                each.collect::<Vec<_>>().join("\n")
            ),
        )
    }

    fn different_entries(
        &self,
        map: &ClusterMap,
        index: LogIndex,
        at: &[VoterId],
    ) -> anyhow::Error {
        refused(format!(
            "nothing was sent: {} have different entries with the number {index}, so their logs are not the same. That is a graver fault than an entry, and no order about one entry helps",
            names(map, at)
        ))
    }

    fn nobody_is_stuck(&self, index: LogIndex) -> anyhow::Error {
        let stuck = self.reports.iter().find_map(|(_, report)| match report {
            ServerReport::Stuck(at) => Some(at.index),
            ServerReport::Running { .. }
            | ServerReport::PassedOver(_)
            | ServerReport::SkipWaits(_)
            | ServerReport::NoAnswer => None,
        });
        let other = stuck.map_or(String::new(), |at| {
            format!(". There is one that stops at entry {at}")
        });
        refused(format!(
            "no server stops at entry {index}, so there is nothing to do{other}"
        ))
    }

    /// The warnings of a plan.
    fn left_out(&self, map: &ClusterMap) -> Vec<String> {
        let line = |server: &u64| {
            format!(
                "{} was taken out of the cluster and gives no answer: it does not count",
                name(map, *server)
            )
        };
        self.left_out.iter().map(line).collect()
    }
}

// ---- skip ---------------------------------------------------------------------------------------------

/// What `skip` finds before it asks.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ToSkip {
    /// This is to be signed, and sent to these servers in this order.
    Send(SkipRecord, Vec<u64>),
    /// Every server has passed it over, or will.
    Done,
}

fn to_skip(
    map: &ClusterMap,
    place: SkipPlace,
    index: LogIndex,
    day: DayStart,
    heard: &Heard,
) -> anyhow::Result<ToSkip> {
    match skip_preflight(place, index, day, &heard.servers, &heard.reports) {
        Preflight::Yes { record, order } => Ok(ToSkip::Send(record, numbers(&order))),
        Preflight::Done => Ok(ToSkip::Done),
        Preflight::Applied { by } => Err(refused(format!(
            "nothing was sent: {} applied entry {index}. If the others passed it over now, they would lack what these have. A server that stops at it needs a release that can apply it",
            names(map, &by)
        ))),
        Preflight::NoAnswer { from } => Err(heard.no_answer(map, &from)),
        Preflight::DifferentEntries { at } => Err(heard.different_entries(map, index, &at)),
        Preflight::NobodyIsStuck => Err(heard.nobody_is_stuck(index)),
    }
}

fn numbers(servers: &[VoterId]) -> Vec<u64> {
    servers.iter().map(|server| server.get()).collect()
}

/// `azctl meta skip`: no server ever applies the entry `index`.
///
/// # Errors
/// A server has applied it or gives no answer, or no server stops at it. Or the order did not reach every server: then the error says
/// which ones have it, and the same command goes on from there.
pub async fn skip(
    ops: &Ops,
    cluster: &str,
    index: u64,
    yes: bool,
    dry_run: bool,
    run: Option<&Operation>,
) -> anyhow::Result<Action> {
    let index = LogIndex::new(index);
    let (map, door) = group(ops, cluster, run).await?;
    let place = place_of(cluster)?;
    let day = DayStart::of(clock()?);
    let heard = ask(&door, &map, index).await;
    let (record, order) = match to_skip(&map, place, index, day, &heard)? {
        ToSkip::Send(record, order) => (record, order),
        ToSkip::Done => {
            let summary =
                format!("every server has passed entry {index} over, or will when it gets there");
            let mut a = Action::new("meta skip", dry_run, summary);
            a.finish(json!({ "cluster": cluster, "index": index.get(), "servers": [] }));
            return Ok(a);
        }
    };
    let short = record.entry.short();
    let mut a = Action::destructive(
        "meta skip",
        dry_run,
        format!("no server of cluster {cluster} ever applies entry {index} ({short})"),
        Targets::one(Target::own(
            TargetKind::Database,
            format!("cluster {cluster}'s metadata: what entry {index} wrote is lost for good"),
        )),
    );
    a.steps.push(format!(
        "sign with the map key that entry {index} is passed over"
    ));
    a.steps.extend(order.iter().map(|server| {
        format!(
            "send this to {}, which keeps it on its disk",
            name(&map, *server)
        )
    }));
    a.warnings
        .push("somebody may have been told that this change is saved".to_string());
    a.warnings.extend(heard.left_out(&map));
    a.details = json!({
        "cluster": cluster,
        "index": index.get(),
        "entry": record.entry.to_string(),
        "servers": order,
    });
    if dry_run {
        return Ok(a);
    }
    if !yes {
        a.warnings.iter().for_each(|line| say!("{line}"));
    }
    if !confirm(&format!("pass entry {index} ({short}) over for good?"), yes)? {
        return Err(refused("cancelled".into()));
    }
    let signed = sign(ops, cluster, &record).await?;

    // the person took some time, and a server may have applied the entry since
    let heard = ask(&door, &map, index).await;
    let order = match to_skip(&map, place, index, day, &heard)? {
        ToSkip::Send(again, order) if again == record => order,
        ToSkip::Send(..) => {
            return Err(refused(format!(
            "nothing was sent: another entry stands at number {index} now. Run the command again"
        )))
        }
        ToSkip::Done => Vec::new(),
    };
    send_skip(&door, &map, &record, &order, signed).await?;
    let detail = format!("{cluster}: entry {index} {}", record.entry);
    ops.ctl.log_done("ctl", "meta-skip", Some(&detail)).await;
    a.finish(json!({
        "cluster": cluster,
        "index": index.get(),
        "entry": record.entry.to_string(),
        "servers": order,
    }));
    Ok(a)
}

/// The operator's signature under `record`. It is checked as a server checks it, so a key that no longer counts is found before the first
/// server has the word.
async fn sign(ops: &Ops, cluster: &str, record: &SkipRecord) -> anyhow::Result<String> {
    map::keys::of_cluster(map::own_issuer(&ops.env)?, &ops.env, cluster)?;
    let key = map::signing_key(&ops.ctl, &ops.env).await?;
    let trust = map::own_trust(&ops.ctl, &ops.env).await?;
    let bytes = record.to_bytes();
    let signed = SignedSkip {
        signature: key
            .sign_skip(&bytes)
            .map_err(|why| anyhow::anyhow!("the map key does not sign: {why}"))?,
        key: key.public().map_key_id(),
        record: bytes,
    };
    verify_skip(&signed, &record.place, &trust, clock()?)
        .map_err(|why| refused(format!("no server would take this: {why}")))?;
    Ok(String::from_utf8(signed.to_bytes())?)
}

/// Sends the signed word to one server after the other. The first one that does not take it ends the run.
async fn send_skip(
    door: &impl Door,
    map: &ClusterMap,
    record: &SkipRecord,
    order: &[u64],
    signed: String,
) -> anyhow::Result<()> {
    let index = record.index;
    let mut progress = Progress::new();
    progress.next(format!("azctl meta skip {index}"));
    let body = json!(MetaSkipRequest { signed });
    for server in order {
        let who = name(map, *server);
        let step = format!("{who} passes entry {index} over");
        let route = Route::MetaSkip;
        let answer: MetaSkipAnswer =
            give(door, &mut progress, &who, *server, route, &body, &step).await?;
        match answer {
            MetaSkipAnswer::Waits | MetaSkipAnswer::WaitedAlready => {}
            MetaSkipAnswer::BehindUs { applied } => {
                let now = door.status(*server).await.and_then(|s| said(index, &s));
                match now.map(|said| said.report) {
                    // the word came there before, and the first answer to it was lost
                    Ok(ServerReport::PassedOver(at)) if at.entry == record.entry => {}
                    Ok(
                        ServerReport::PassedOver(_)
                        | ServerReport::Stuck(_)
                        | ServerReport::Running { .. }
                        | ServerReport::SkipWaits(_)
                        | ServerReport::NoAnswer,
                    )
                    | Err(_) => {
                        return Err(progress.fail(refused(format!(
                            "{who} is at entry {applied} and does not say that it passed entry {index} over: it applied it in the meantime. The servers that pass it over now lack what this one has, and have to get their metadata from it again"
                        ))));
                    }
                }
            }
        }
        say!("{step}");
        progress.did(step);
    }
    Ok(())
}

// ---- retry --------------------------------------------------------------------------------------------

/// The entry, and the servers that try it again. An error says why none of them may.
fn to_retry(
    map: &ClusterMap,
    index: LogIndex,
    heard: &Heard,
) -> anyhow::Result<(EntryHash, Vec<u64>)> {
    match retry_preflight(index, &heard.servers, &heard.reports) {
        RetryPreflight::Yes { entry, order } => Ok((entry, numbers(&order))),
        RetryPreflight::PassedOver { by } => Err(refused(format!(
            "nothing was sent: {} passed entry {index} over, or will. A server that applied it now would have what these lack. `azctl meta skip {index}` sends the same word to the others",
            names(map, &by)
        ))),
        RetryPreflight::NoAnswer { from } => Err(heard.no_answer(map, &from)),
        RetryPreflight::DifferentEntries { at } => Err(heard.different_entries(map, index, &at)),
        RetryPreflight::NobodyIsStuck => Err(heard.nobody_is_stuck(index)),
    }
}

/// `azctl meta retry`: the servers that entry `index` stopped try it again.
///
/// # Errors
/// A server has passed it over or gives no answer, or no server stops at it. Or the order did not reach every server.
pub async fn retry(
    ops: &Ops,
    cluster: &str,
    index: u64,
    yes: bool,
    dry_run: bool,
    run: Option<&Operation>,
) -> anyhow::Result<Action> {
    let index = LogIndex::new(index);
    let (map, door) = group(ops, cluster, run).await?;
    let heard = ask(&door, &map, index).await;
    let (entry, order) = to_retry(&map, index, &heard)?;
    let short = entry.short();
    let mut a = Action::new(
        "meta retry",
        dry_run,
        format!("the servers of cluster {cluster} try entry {index} ({short}) again"),
    );
    a.steps.extend(
        order
            .iter()
            .map(|server| format!("{} tries it within half a minute", name(&map, *server))),
    );
    a.warnings
        .push("a server that the entry stops three more times leaves it alone again".to_string());
    a.warnings.extend(heard.left_out(&map));
    a.details = json!({
        "cluster": cluster,
        "index": index.get(),
        "entry": entry.to_string(),
        "servers": order,
    });
    if dry_run {
        return Ok(a);
    }
    if !confirm(&format!("try entry {index} ({short}) again?"), yes)? {
        return Err(refused("cancelled".into()));
    }
    let heard = ask(&door, &map, index).await;
    let (again, order) = to_retry(&map, index, &heard)?;
    if again != entry {
        return Err(refused(format!(
            "nothing was sent: another entry stands at number {index} now. Run the command again"
        )));
    }
    send_retry(&door, &map, Stuck { index, entry }, &order).await?;
    let detail = format!("{cluster}: entry {index} {entry}");
    ops.ctl.log_done("ctl", "meta-retry", Some(&detail)).await;
    a.finish(json!({
        "cluster": cluster,
        "index": index.get(),
        "entry": entry.to_string(),
        "servers": order,
    }));
    Ok(a)
}

async fn send_retry(
    door: &impl Door,
    map: &ClusterMap,
    at: Stuck,
    order: &[u64],
) -> anyhow::Result<()> {
    let index = at.index;
    let mut progress = Progress::new();
    progress.next(format!("azctl meta retry {index}"));
    let body = json!(LogEntryName {
        index: index.get(),
        entry: at.entry.to_string(),
    });
    for server in order {
        let who = name(map, *server);
        let step = format!("{who} tries entry {index} again");
        let route = Route::MetaRetry;
        let answer: MetaRetryAnswer =
            give(door, &mut progress, &who, *server, route, &body, &step).await?;
        let done = match answer {
            MetaRetryAnswer::TriesAgain => step,
            // a new release came in between
            MetaRetryAnswer::NotStuck { applied } => {
                format!("{who} does not stop at entry {index} any more, it is at {applied}")
            }
            MetaRetryAnswer::SkipWaits => {
                return Err(progress.fail(refused(format!(
                    "{who} has the signed word that entry {index} is passed over, so it does not try it. If one of the others applies it now, their metadata is not the same"
                ))));
            }
        };
        say!("{done}");
        progress.did(done);
    }
    Ok(())
}

// ---- both ---------------------------------------------------------------------------------------------

/// The map of the cluster, and the way to its servers.
async fn group<'a>(
    ops: &'a Ops,
    cluster: &str,
    run: Option<&'a Operation>,
) -> anyhow::Result<(ClusterMap, AdminPorts<'a>)> {
    let Some((_, map)) = map::published(&ops.ctl, &ops.env, cluster).await? else {
        return Err(out::err(
            out::NOT_FOUND,
            format!("cluster {cluster} has no published map, so nobody knows which servers it has"),
        ));
    };
    let nodes = ops.ctl.nodes(None).await?;
    Ok((map, AdminPorts { ops, nodes, run }))
}

fn place_of(cluster: &str) -> anyhow::Result<SkipPlace> {
    let cluster = ClusterName::parse(cluster).map_err(|why| refused(why.to_string()))?;
    Ok(SkipPlace {
        cluster,
        group: MetaGroupId::FIRST,
    })
}

/// The clock of this computer.
fn clock() -> anyhow::Result<LeaderTime> {
    let secs = u64::try_from(now())
        .map_err(|_| refused("the clock of this computer is not set".into()))?;
    Ok(LeaderTime::from_secs(secs))
}

/// Gives one server an order and reads its answer. An order that may have come there is said to be one.
async fn give<T: DeserializeOwned>(
    door: &impl Door,
    progress: &mut Progress,
    who: &str,
    server: u64,
    route: Route,
    body: &Value,
    step: &str,
) -> anyhow::Result<T> {
    progress.check(door.is_ours().await)?;
    let why = match door.order(server, route, body).await {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(answer) => return Ok(answer),
            Err(why) => NoOrder::NotKnown(format!("its answer does not read: {why}")),
        },
        Err(why) => why,
    };
    Err(match why {
        NoOrder::Refused(why) => progress.fail(refused(format!("{who} refused the order: {why}"))),
        NoOrder::NotKnown(why) => {
            progress.maybe(step);
            progress.fail(out::err(out::UNREACHABLE, format!("{who}: {why}")))
        }
    })
}

/// What `skip` prints when it is done.
#[must_use]
pub fn skip_text(a: &Action) -> String {
    format!(
        "{}\nthe servers that stopped there go on within half a minute\n",
        a.summary
    )
}

/// What `retry` prints when it is done.
#[must_use]
pub fn retry_text(a: &Action) -> String {
    format!(
        "{}\n`azctl status` shows in a minute whether they went on\n",
        a.summary
    )
}

#[cfg(test)]
#[path = "meta_tests.rs"]
mod tests;
