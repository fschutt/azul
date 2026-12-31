//! A node gets SIGKILL in the middle of an upload, again and again.
//!
//! One writer stores a pack and moves the head for each kill of the [plan](super::plan). It is a new process
//! each time, on the same device, as an app that was started again. It reaches every node through a
//! [relay](super::relay) of its own.
//!
//! | what | who |
//! |---|---|
//! | the moment comes: a part of the bytes is there, or all, or the commit was asked for | writer |
//! | SIGKILL to one node; the line of the writer is dead | test |
//! | the disks of the others say how many pieces of everything they have | test |
//! | the node starts again now, or only when the writer has finished | test |
//! | the head and the pack are read and judged; while the node is down, the pack before it too | a reader |
//! | the line works again, and the writer finishes by itself | writer |
//! | all nodes run; the head and the pack are read again: both are there | another reader |
//! | the disks say that every piece is at home | test |
//!
//! At the end of a round every pack is read from every node.
//!
//! Between the kill and the first reader nobody writes, so the reader sees what the kill has left and not
//! what the writer has repaired since. The next kill comes only when every piece is at home: from then on the
//! loss of any server has to be without consequence, and with one down everything older has to be readable.
//!
//! With three datacenters ([`Rules::THREE_DATACENTERS`]) the two others do not take over the pieces of a server
//! at once, since its whole datacenter is away. A write then waits for some minutes, and has to end by itself.

use std::time::{Duration, Instant};

use azlin_proto::outcome::Evidence;
use azlin_proto::units::{Millis, UnixSecs};

use super::client::Client;
use super::nodes::Nodes;
use super::orders::{FailureKind, KnownNode, Line, Names, Orders, Pause, Step, Told};
use super::plan::{plan, Back, Kill, When, Whom};
use super::relay::{Passed, Passes, Relay};
use super::report::{Event, Seen};
use super::round::{busy, Reach, Reader, Round};
use super::verdict::{kept_at, Outcome, Up};
use super::{all_done, Bench};

/// How long a node may take for the connection of the writer, as in the apps.
pub const WRITER_CONNECT: Duration = Duration::from_secs(10);
/// How long a reader tries while a node is down. What needs that node does not come sooner by waiting.
const READER_PATIENCE: Duration = Duration::from_secs(30);
/// How long the moment of a kill may take to come.
const MOMENT: Duration = Duration::from_secs(60);
/// The question for a commit has the ids of the space and the pack and is longer than this; a
/// datagram that only confirms what has come is shorter.
const COMMIT_ASKS: u64 = 80;
/// How long the test listens after a kill for an answer that came before it.
const LISTEN: Duration = Duration::from_millis(200);
/// With this many kills between a commit and its answer, one at least has to come after the commit. With this
/// many readers while a node is down, one at least has to get an answer.
const ENOUGH: usize = 10;

/// What differs between the clusters.
#[derive(Debug, Clone, Copy)]
pub struct Rules {
    pub kills: u32,
    /// How long the writer tries one step. Within it a node starts again and a reader looks.
    patience: Duration,
    /// A writer whose line works again has to be ready after this time.
    ready_within: Duration,
    /// Whether a write has to wait while a server is away.
    away: Away,
}

/// What a server that is away means for a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Away {
    /// The two others take over its pieces at once.
    TakenOver,
    /// They do so only after some minutes. Until then the writer hears that it has to wait, and not that
    /// nobody answers.
    WritesWait,
}

impl Rules {
    /// Three servers in one datacenter: the two others take over at once.
    pub const fn one_datacenter(kills: u32) -> Rules {
        Rules {
            kills,
            patience: Duration::from_secs(300),
            ready_within: Duration::from_secs(300),
            away: Away::TakenOver,
        }
    }

    /// One server in each of three datacenters. The others take over its pieces after 5 minutes. Six kills
    /// have every moment with both ways back.
    pub const THREE_DATACENTERS: Rules = Rules {
        kills: 6,
        patience: Duration::from_secs(600),
        ready_within: Duration::from_secs(420),
        away: Away::WritesWait,
    };
}

/// How often a pack had to wait for the node that was down, by the moment of the kill.
#[derive(Debug, Default)]
struct Waited {
    in_the_middle: u32,
    before_the_commit: u32,
    before_the_answer: u32,
    /// Those of them of which the other nodes knew no commit.
    not_seen: u32,
}

/// What came of one kill.
struct Came {
    /// What the reader found right after it.
    found: Outcome,
    /// Whether the nodes that ran knew that the pack was committed.
    commit_seen: bool,
}

/// One round: every kill of the plan, on a new space.
///
/// # Errors
/// Something that was confirmed is gone, a half pack is there, the head is wrong, something cannot be read
/// although enough of it is there, the pieces do not go home, or the writer did not get to its end.
pub async fn round(
    bench: &mut Bench<'_>,
    test: &str,
    round: u32,
    seed: u64,
    rules: Rules,
) -> Result<Evidence, String> {
    // each round has a plan of its own, and `--seed` with the number in the error repeats it as the first
    let seed = seed.wrapping_add(u64::from(round.saturating_sub(1)));
    let mut run = Round::begin(bench, format!("kills-{round}")).await?;
    let (mut unanswered, mut with_one_down) = (Vec::new(), Vec::new());
    let mut waited = Waited::default();
    for kill in plan(seed, rules.kills) {
        let came = run.kill(&kill, rules).await;
        let came = came.map_err(|why| format!("seed {seed}, kill {}: {why}", kill.number))?;
        if came.found == Outcome::WaitsForItsNode {
            *match kill.when {
                When::InTheMiddle { .. } => &mut waited.in_the_middle,
                When::BeforeTheCommit => &mut waited.before_the_commit,
                When::BeforeTheAnswer => &mut waited.before_the_answer,
            } += 1;
            waited.not_seen += u32::from(!came.commit_seen);
        }
        if kill.when == When::BeforeTheAnswer {
            unanswered.push(came.found);
        }
        if kill.back == Back::AfterTheClient {
            with_one_down.push(came.found);
        }
    }
    run.every_pack_from_every_node().await?;
    let committed = unanswered
        .iter()
        .filter(|found| **found == Outcome::ThereUnconfirmed)
        .count();
    if unanswered.len() >= ENOUGH && committed == 0 {
        return Err(format!(
            "seed {seed}: none of {} kills came between a commit and its answer, so this round says nothing about them",
            unanswered.len()
        ));
    }
    let all_waited = with_one_down
        .iter()
        .all(|found| *found == Outcome::WaitsForItsNode);
    if with_one_down.len() >= ENOUGH && all_waited {
        return Err(format!(
            "seed {seed}: none of {} readers got the new pack while a node was down",
            with_one_down.len()
        ));
    }
    run.say_the_times(test, round)?;
    let no_name = run.no_name(test, round).await?;
    run.drop_the_copies()?;
    let kills = usize::try_from(rules.kills).map_err(|e| e.to_string())?;
    let Waited {
        in_the_middle,
        before_the_commit,
        before_the_answer,
        not_seen,
    } = waited;
    // short, since a terminal cuts the line off; the report has the rest
    let detail = format!(
        "seed {seed}; waited {in_the_middle}/{before_the_commit}/{before_the_answer} ({not_seen} not seen); {committed} of {} open commits done; home in {} s; {no_name} without a name",
        unanswered.len(),
        run.slowest.as_secs()
    );
    Evidence::looked(kills, "kills", detail)
}

impl Round<'_, '_> {
    /// One kill, from the start of the writer until every piece is at home again.
    async fn kill(&mut self, kill: &Kill, rules: Rules) -> Result<Came, String> {
        let name = format!("{}-{}", self.name, kill.number);
        let wires = Wires::to(&self.bench.nodes)?;
        let orders = self.orders(kill, &wires, rules)?;
        let leader = self.bench.nodes.view.leader().await;
        let mut client = Client::start(self.bench.files.folder(), &name, &orders)?;

        let (its, stored_at) = self.moment(&name, &mut client, kill, &wires).await?;
        tokio::time::sleep(kill.wait()).await;
        let victim = self.victim(kill.whom, &its)?;
        let killed_at = UnixSecs::new(azinit::util::now());
        self.bench.nodes.kill(&victim)?;
        wires.let_pass(Passes::Nothing);
        self.bench.files.say(&Event::Killed {
            client: &name,
            kill,
            node: &victim,
            leader: leader.as_deref(),
            passed: wires.relay(&its)?.passed(),
        })?;
        let watch = match kill.back {
            Back::AtOnce => None,
            Back::AfterTheClient => Some(self.bench.nodes.who_notices(&victim)),
        };
        self.nothing_came_through(&name, &mut client).await?;
        let left = self.what_is_left(&victim, killed_at).await?;
        let mut commit_seen = !left.iter().any(|left| left.seen == Seen::CommitNotSeen);

        let up = match kill.back {
            Back::AtOnce => {
                self.comes_back(&victim).await?;
                // nobody has written meanwhile, so what was at home is at home
                self.until_in_place(Instant::now(), None).await?;
                Up::All
            }
            Back::AfterTheClient => Up::AllButOne,
        };
        let found = self
            .after_the_kill(&format!("{name}-after"), kill, up)
            .await?;

        if found == Outcome::WaitsForItsNode && !commit_seen {
            commit_seen = self.known_by_now(&victim, kill.number).await?;
        }

        let works_again = Instant::now();
        wires.let_pass(Passes::All);
        if kill.when == When::BeforeTheCommit {
            client.go().await?;
        }
        let (ledger, kept) = (&mut self.ledger, &self.kept);
        let mut tries = Vec::new();
        let hear = |line: &Line| {
            if let Told::TriesAgain { why } = &line.told {
                tries.push(why.kind.clone());
            }
            ledger.hear(&line.told, kept).map_err(|why| why.to_string())
        };
        let end = self.bench.to_the_end(&name, client, &orders, hear).await?;
        all_done(&name, &end)?;
        let took = works_again.elapsed();
        self.bench.files.say(&Event::Finished {
            client: &name,
            sent: wires.sent(),
            sent_after_stored: stored_at.map(|at| wires.sent().saturating_sub(at)),
            after_ms: Millis::from_duration(took),
        })?;
        if took > rules.ready_within {
            return Err(format!(
                "{name} was ready after {} s and not within {} s ({})",
                took.as_secs(),
                rules.ready_within.as_secs(),
                busy()
            ));
        }
        if kill.back == Back::AfterTheClient {
            waits_clearly(rules.away, &tries).map_err(|why| format!("{name}: {why}"))?;
        }
        // from here on the fronts lead nowhere, and the last reader reaches the node that it is sent to
        wires.let_pass(Passes::Nothing);
        drop(wires);

        if let Some(watch) = watch {
            // the node is down until here, so the watch had the whole time
            self.noticed(&victim, watch).await?;
            self.comes_back(&victim).await?;
        }
        // the time counts from the return, or from the end of the writer when that came later
        let all_run = Instant::now();
        let first = Some(self.pieces().await?.stand);
        // from the node that was killed, which has to have everything again
        let how = Reader {
            up: Up::All,
            from: Reach::Only(&victim),
            patience: None,
        };
        let end = self
            .read(&format!("{name}-end"), &[kill.number], how)
            .await?;
        let moves = u64::from(kill.number) + 1;
        if end.packs != [Outcome::Kept] || self.ledger.moves() != moves {
            return Err(format!(
                "the writer ended well, and the pack is {:?}, the head has moved {} times and not {moves}",
                end.packs,
                self.ledger.moves()
            ));
        }
        self.until_in_place(all_run, first).await?;
        Ok(Came { found, commit_seen })
    }

    /// Reads the head and the pack of this kill. While the node is down also the pack before it, which was at
    /// home on all three: it may not wait for the node.
    async fn after_the_kill(&mut self, name: &str, kill: &Kill, up: Up) -> Result<Outcome, String> {
        let before = kill.number.checked_sub(1);
        let mut packs: Vec<u32> = before.filter(|_| up == Up::AllButOne).into_iter().collect();
        packs.push(kill.number);
        let how = Reader {
            up,
            from: Reach::AnyNode,
            patience: match up {
                Up::All => None,
                Up::AllButOne => Some(READER_PATIENCE),
            },
        };
        let found = self.read(name, &packs, how).await?.packs;
        match found[..] {
            [found] | [Outcome::Kept, found] => Ok(found),
            // drop: every other list is a fault, and the text says what stands in it
            _ => Err(format!("{name}: {found:?} for the packs {packs:?}")),
        }
    }

    /// What the writer does at this kill.
    fn orders(&self, kill: &Kill, wires: &Wires, rules: Rules) -> Result<Orders, String> {
        let pause = match kill.when {
            When::InTheMiddle { .. } => Pause::BeforeTheFirstByte,
            When::BeforeTheCommit | When::BeforeTheAnswer => Pause::BeforeCommit,
        };
        let store = Step::Store {
            pack: kill.number,
            bytes: kill.bytes,
            kept: kept_at(&self.kept, kill.number),
            pause,
        };
        let head = Step::MoveHead {
            mark: kill.number,
            names: Names::WhatWasStored,
        };
        let steps = vec![store, head];
        let orders = self.writes(rules.patience, WRITER_CONNECT, steps)?;
        Ok(Orders {
            nodes: wires.known.clone(),
            ..orders
        })
    }

    /// Waits for the moment of the kill. The answer is the node that the writer speaks with and, once the
    /// pack was stored, how many bytes the writer had sent until then.
    async fn moment(
        &mut self,
        name: &str,
        client: &mut Client,
        kill: &Kill,
        wires: &Wires,
    ) -> Result<(String, Option<u64>), String> {
        let stored = |told: &Told| *told == Told::Stored { pack: kill.number };
        match kill.when {
            When::InTheMiddle { percent } => {
                let sealed =
                    |told: &Told| matches!(told, Told::Sealed { pack, .. } if *pack == kill.number);
                self.until(name, client, "sealed", sealed).await?;
                // each line lets through only a part of the pack. Which node the writer takes is up to the client
                // library: it begins at another one each time
                wires.let_pass_more(kill.bytes.get() * percent / 100);
                client.go().await?;
                Ok((wires.cut().await?, None))
            }
            When::BeforeTheCommit => {
                self.until(name, client, "stored", stored).await?;
                Ok((wires.busiest()?, Some(wires.sent())))
            }
            When::BeforeTheAnswer => {
                self.until(name, client, "stored", stored).await?;
                let (its, sent) = (wires.busiest()?, wires.sent());
                let relay = wires.relay(&its)?;
                let before = relay.passed().to_node;
                wires.let_pass(Passes::NoAnswers);
                client.go().await?;
                let asked = |passed: &Passed| passed.to_node >= before + COMMIT_ASKS;
                relay
                    .wait_until("the question for the commit", MOMENT, asked)
                    .await?;
                Ok((its, Some(sent)))
            }
        }
    }

    /// Hears the writer until it says that its pack is sealed, or that the storage has the bytes of it.
    async fn until(
        &mut self,
        name: &str,
        client: &mut Client,
        what: &str,
        is_it: impl Fn(&Told) -> bool,
    ) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + MOMENT;
        loop {
            let line = tokio::time::timeout_at(deadline, client.line()).await;
            let line = line.map_err(|_| format!("{name}: its pack was not {what} in time"))??;
            let line = line.ok_or_else(|| format!("{name} ended before its pack was {what}"))?;
            self.hears(name, &line)?;
            if is_it(&line.told) {
                return Ok(());
            }
        }
    }

    /// Hears what the writer said until the kill. It cannot have been told that its pack is committed:
    /// then the kill came at another moment than the plan says.
    async fn nothing_came_through(
        &mut self,
        name: &str,
        client: &mut Client,
    ) -> Result<(), String> {
        let until = tokio::time::Instant::now() + LISTEN;
        while let Ok(line) = tokio::time::timeout_at(until, client.line()).await {
            let line = line?.ok_or_else(|| format!("{name} ended at the kill of a node"))?;
            self.hears(name, &line)?;
            if matches!(line.told, Told::Committed { .. }) {
                return Err(format!("{name} was told of its commit before the kill"));
            }
        }
        Ok(())
    }

    /// The node to kill.
    fn victim(&self, whom: Whom, its: &str) -> Result<String, String> {
        let names = self.bench.nodes.names();
        let mut others = names.iter().filter(|name| *name != its);
        let victim = match whom {
            Whom::ItsNode => return Ok(its.to_string()),
            Whom::OneOther => others.next(),
            Whom::TheOther => others.next_back(),
        };
        victim
            .cloned()
            .ok_or_else(|| "the cluster has only one node".to_string())
    }
}

/// Judges what the writer heard while a server was away and it tried again.
///
/// # Errors
/// It had to wait, and did not or was not told so.
fn waits_clearly(away: Away, tries: &[FailureKind]) -> Result<(), String> {
    match away {
        Away::TakenOver => Ok(()),
        Away::WritesWait if tries.contains(&FailureKind::NotNow) => Ok(()),
        Away::WritesWait => Err(format!(
            "a whole datacenter is away, so a write has to wait and to hear that it waits, and the writer heard {tries:?}"
        )),
    }
}

/// The lines between the writer and the nodes: one relay for each node, new at each kill.
struct Wires {
    relays: Vec<(String, Relay)>,
    /// The nodes as the writer knows them: at their fronts, behind which the relays stand. The signed map
    /// has the same addresses, so the writer has no other way to a node.
    known: Vec<KnownNode>,
}

impl Wires {
    /// Lays the lines. Everything passes.
    fn to(nodes: &Nodes) -> Result<Wires, String> {
        let mut wires = Wires {
            relays: Vec::new(),
            known: Vec::new(),
        };
        for name in nodes.names() {
            let door = nodes.door(&name)?;
            let relay = Relay::behind(nodes.front(&name)?, door.address);
            let relay = relay.map_err(|e| format!("a relay to {name}: {e}"))?;
            wires.known.push(KnownNode {
                id: door.node.clone(),
                address: relay.address(),
            });
            wires.relays.push((name, relay));
        }
        Ok(wires)
    }

    fn let_pass(&self, passes: Passes) {
        for (_, relay) in &self.relays {
            relay.let_pass(passes);
        }
    }

    /// So many bytes more go to each node than have gone there, and then none.
    fn let_pass_more(&self, bytes: u64) {
        for (_, relay) in &self.relays {
            let until_now = relay.passed().to_node;
            relay.let_pass(Passes::QuestionsUpTo(until_now.saturating_add(bytes)));
        }
    }

    fn relay(&self, node: &str) -> Result<&Relay, String> {
        let found = self.relays.iter().find(|(name, _)| name == node);
        found
            .map(|(_, relay)| relay)
            .ok_or_else(|| format!("no relay leads to {node}"))
    }

    /// The bytes that the writer has sent over all of them.
    fn sent(&self) -> u64 {
        self.relays
            .iter()
            .map(|(_, relay)| relay.passed().to_node)
            .sum()
    }

    /// The node that got the most, which is the one that the pack went to.
    fn busiest(&self) -> Result<String, String> {
        let most = self
            .relays
            .iter()
            .max_by_key(|(_, relay)| relay.passed().to_node);
        most.map(|(name, _)| name.clone())
            .ok_or_else(|| "the cluster has no node".to_string())
    }

    /// Waits until one of the lines has let through its part of the pack and drops the rest; the answer is
    /// the node at its end.
    async fn cut(&self) -> Result<String, String> {
        let started = Instant::now();
        loop {
            let full = |(_, relay): &&(String, Relay)| relay.passed().questions_dropped > 0;
            if let Some((name, _)) = self.relays.iter().find(full) {
                return Ok(name.clone());
            }
            if started.elapsed() > MOMENT {
                return Err(format!(
                    "the writer sent only {} bytes in {} s",
                    self.sent(),
                    MOMENT.as_secs()
                ));
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
}

#[cfg(test)]
#[path = "kills_tests.rs"]
mod tests;
