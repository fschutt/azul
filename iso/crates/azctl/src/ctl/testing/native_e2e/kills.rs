//! The second test: a node gets SIGKILL in the middle of an upload, again and again.
//!
//! One writer stores a pack and moves the head for each kill of the [plan](super::plan). It is a new process
//! each time, on the same device, as an app that was started again. It reaches every node through a
//! [relay](super::relay) of its own.
//!
//! | what | who |
//! |---|---|
//! | the moment comes: a part of the bytes is there, or all, or the commit was asked for | writer |
//! | SIGKILL to one node; the line of the writer is dead | test |
//! | the node starts again now, or only when the writer has finished | test |
//! | the head and the pack are read and judged | a reader |
//! | the line works again, and the writer finishes by itself | writer |
//! | all nodes run; the head and the pack are read again: both are there | another reader |
//!
//! At the end of a round every pack is read from every node.
//!
//! Between the kill and the first reader nobody writes, so the reader sees what the kill has left and not
//! what the writer has repaired since.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use azlin_proto::outcome::Evidence;
use azlin_proto::units::{Millis, Secs};
use azlin_regbase::SpaceId;

use super::client::Client;
use super::keys::Flaw;
use super::nodes::Nodes;
use super::orders::{Device, KnownNode, Line, Orders, Pause, Step, Told};
use super::plan::{plan, Back, Kill, When, Whom};
use super::relay::{Passed, Passes, Relay};
use super::report::Event;
use super::verdict::{kept_at, Ledger, Outcome, Up};
use super::{all_done, Args, Bench};

/// How long the writer tries one step. Within it a node starts again and a reader looks.
const WRITER_PATIENCE: Duration = Duration::from_secs(300);
/// How long a node may take for the connection of the writer, as in the apps.
const WRITER_CONNECT: Duration = Duration::from_secs(10);
/// How long a reader tries while a node is down. What needs that node does not come sooner by waiting.
const READER_PATIENCE: Duration = Duration::from_secs(30);
/// How long the moment of a kill may take to come.
const MOMENT: Duration = Duration::from_secs(60);
/// What a client sends to a node before its pack: the handshake, its credential of about 12.5 KB, its key and
/// its signatures.
const BEFORE_THE_PACK: u64 = 30_000;
/// The question for a commit has the ids of the space and the pack and is longer than this; a
/// datagram that only confirms what has come is shorter.
const COMMIT_ASKS: u64 = 80;
/// How long the test listens after a kill for an answer that came before it.
const LISTEN: Duration = Duration::from_millis(200);
/// With this many kills between a commit and its answer, one at least has to come after the commit. With this
/// many readers while a node is down, one at least has to get an answer.
const ENOUGH: usize = 10;

/// One round: every kill of the plan, on a new space.
///
/// # Errors
/// Something that was confirmed is gone, a half pack is there, the head is wrong, or the writer did not get
/// to its end.
pub async fn round(bench: &mut Bench<'_>, round: u32, args: &Args) -> Result<Evidence, String> {
    // each round has a plan of its own, and `--seed` with the number in the error repeats it as the first
    let seed = args.seed.wrapping_add(u64::from(round.saturating_sub(1)));
    let name = format!("kills-{round}");
    let space = bench.keys.space()?;
    let mut run = Round {
        writer: bench.keys.device(space, Flaw::None)?,
        kept: bench.files.kept(&name)?,
        ledger: Ledger::default(),
        bench,
        name,
        space,
    };
    let (mut unanswered, mut with_one_down) = (Vec::new(), Vec::new());
    for kill in plan(seed, args.kills) {
        let found = run.kill(&kill).await;
        let found = found.map_err(|why| format!("seed {seed}, kill {}: {why}", kill.number))?;
        if kill.when == When::BeforeTheAnswer {
            unanswered.push(found);
        }
        if kill.back == Back::AfterTheClient {
            with_one_down.push(found);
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
    let waited = with_one_down
        .iter()
        .filter(|found| **found == Outcome::WaitsForItsNode)
        .count();
    if with_one_down.len() >= ENOUGH && waited == with_one_down.len() {
        return Err(format!(
            "seed {seed}: none of {waited} readers got an answer while a node was down: three servers have to go on with two"
        ));
    }
    for (_, _, kept) in run.ledger.packs() {
        std::fs::remove_file(&kept).map_err(|e| format!("{}: {e}", kept.display()))?;
    }
    let kills = usize::try_from(args.kills).map_err(|e| e.to_string())?;
    let detail = format!(
        "nothing that was confirmed was lost; {committed} of {} unanswered commits had happened, and {waited} of {} packs waited for the node that was down (seed {seed})",
        unanswered.len(),
        with_one_down.len()
    );
    Evidence::looked(kills, "kills", detail)
}

/// What stays the same over the kills of one round.
struct Round<'a, 'b> {
    bench: &'a mut Bench<'b>,
    name: String,
    space: SpaceId,
    writer: Device,
    kept: PathBuf,
    ledger: Ledger,
}

impl Round<'_, '_> {
    /// One kill, from the start of the writer until both readers have found what they must. The answer is
    /// what the first of them found.
    async fn kill(&mut self, kill: &Kill) -> Result<Outcome, String> {
        let name = format!("{}-{}", self.name, kill.number);
        let wires = Wires::to(&self.bench.nodes, kill)?;
        let orders = self.orders(kill, &wires)?;
        let leader = self.bench.nodes.view.leader().await;
        let mut client = Client::start(self.bench.files.folder(), &name, &orders)?;

        let (its, stored_at) = self.moment(&name, &mut client, kill, &wires).await?;
        tokio::time::sleep(kill.wait()).await;
        let victim = self.victim(kill.whom, &its)?;
        self.bench.nodes.kill(&victim)?;
        wires.let_pass(Passes::Nothing);
        self.bench.files.say(&Event::Killed {
            client: &name,
            kill,
            node: &victim,
            leader: leader.as_deref(),
            passed: wires.relay(&its)?.passed(),
        })?;
        self.nothing_came_through(&name, &mut client).await?;

        let up = match kill.back {
            Back::AtOnce => {
                self.comes_back(&victim).await?;
                Up::All
            }
            Back::AfterTheClient => Up::AllButOne,
        };
        let reader = format!("{name}-after");
        let after = self.look(&reader, kill, up, Reach::AnyNode).await?;

        wires.let_pass(Passes::All);
        if kill.when == When::BeforeTheCommit {
            client.go().await?;
        }
        let (ledger, kept) = (&mut self.ledger, &self.kept);
        let hear = |line: &Line| ledger.hear(&line.told, kept).map_err(|why| why.to_string());
        let end = self.bench.to_the_end(&name, client, &orders, hear).await?;
        all_done(&name, &end)?;
        self.bench.files.say(&Event::Finished {
            client: &name,
            sent: wires.sent(),
            sent_after_stored: stored_at.map(|at| wires.sent().saturating_sub(at)),
        })?;
        // from here on the fronts lead nowhere, and the last reader reaches the node that it is sent to
        wires.let_pass(Passes::Nothing);
        drop(wires);

        if kill.back == Back::AfterTheClient {
            self.comes_back(&victim).await?;
        }
        let reader = format!("{name}-end");
        // from the node that was killed, which has to have everything again
        let from = Reach::Only(&victim);
        let end = self.look(&reader, kill, Up::All, from).await?;
        let moves = u64::from(kill.number) + 1;
        if end != Outcome::Kept || self.ledger.moves() != moves {
            return Err(format!(
                "the writer ended well, and the pack is {end:?}, the head has moved {} times and not {moves}",
                self.ledger.moves()
            ));
        }
        Ok(after)
    }

    /// What the writer does at this kill.
    fn orders(&self, kill: &Kill, wires: &Wires) -> Result<Orders, String> {
        let pause = match kill.when {
            When::InTheMiddle { .. } => Pause::Nowhere,
            When::BeforeTheCommit | When::BeforeTheAnswer => Pause::BeforeCommit,
        };
        Ok(Orders {
            // the same folder at each kill: the device goes on where its last process has ended
            folder: self.bench.files.device(&format!("{}-writer", self.name))?,
            root: self.bench.nodes.root()?,
            nodes: wires.known.clone(),
            device: self.writer.clone(),
            space: self.space.to_string(),
            writers: vec![self.writer.who.clone()],
            patience_secs: Secs::from_duration(WRITER_PATIENCE),
            connect_ms: Millis::from_duration(WRITER_CONNECT),
            attempts: None,
            steps: vec![
                Step::Store {
                    pack: kill.number,
                    bytes: kill.bytes,
                    kept: kept_at(&self.kept, kill.number),
                    pause,
                },
                Step::MoveHead { mark: kill.number },
            ],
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
        match kill.when {
            When::InTheMiddle { .. } => Ok((wires.cut().await?, None)),
            When::BeforeTheCommit => {
                self.until_stored(name, client, kill.number).await?;
                Ok((wires.busiest()?, Some(wires.sent())))
            }
            When::BeforeTheAnswer => {
                self.until_stored(name, client, kill.number).await?;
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

    /// Writes down one line of the writer, in the report and in the ledger.
    fn hears(&mut self, name: &str, line: &Line) -> Result<(), String> {
        self.bench.files.say(&Event::Told { client: name, line })?;
        let heard = self.ledger.hear(&line.told, &self.kept);
        heard.map_err(|why| why.to_string())
    }

    /// Hears the writer until the storage has the bytes of its pack.
    async fn until_stored(
        &mut self,
        name: &str,
        client: &mut Client,
        pack: u32,
    ) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + MOMENT;
        loop {
            let line = tokio::time::timeout_at(deadline, client.line()).await;
            let line = line.map_err(|_| format!("{name}: its pack was not stored in time"))??;
            let line = line.ok_or_else(|| format!("{name} ended before its pack was stored"))?;
            self.hears(name, &line)?;
            if line.told == (Told::Stored { pack }) {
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

    /// Starts the killed node again and waits until it serves, behind its locks as before.
    async fn comes_back(&mut self, node: &str) -> Result<(), String> {
        let started = Instant::now();
        self.bench.nodes.start_again(node)?;
        self.bench.nodes.wait_open(node).await?;
        self.bench.files.say(&Event::Back {
            node,
            after_ms: Millis::from_duration(started.elapsed()),
        })?;
        self.bench.nodes.behind_their_locks().map(|_| ())
    }

    /// Reads the head and the pack of this kill on a new device.
    async fn look(
        &mut self,
        name: &str,
        kill: &Kill,
        up: Up,
        from: Reach<'_>,
    ) -> Result<Outcome, String> {
        let mut packs = self.ledger.packs();
        packs.retain(|(pack, ..)| *pack == kill.number);
        let found = self.read(name, &packs, up, from).await?;
        found
            .first()
            .copied()
            .ok_or_else(|| format!("{name}: the writer had sealed no pack"))
    }

    /// Reads the head and `packs` on a new device, and judges what comes.
    async fn read(
        &mut self,
        name: &str,
        packs: &[(u32, String, PathBuf)],
        up: Up,
        from: Reach<'_>,
    ) -> Result<Vec<Outcome>, String> {
        let device = self.bench.keys.device(self.space, Flaw::None)?;
        let mut orders = self
            .bench
            .orders(&device, &self.writer, name, self.space, vec![])?;
        if up == Up::AllButOne {
            orders.patience_secs = Secs::from_duration(READER_PATIENCE);
        }
        if let Reach::Only(node) = from {
            orders.nodes = self.bench.only(node)?;
        }
        let look = self.bench.look(name, orders, packs, &mut self.ledger, up);
        look.await
    }

    /// Reads everything that the round has written, from each node alone.
    async fn every_pack_from_every_node(&mut self) -> Result<(), String> {
        let packs = self.ledger.packs();
        for node in self.bench.nodes.names() {
            let name = format!("{}-all-from-{node}", self.name);
            let found = self
                .read(&name, &packs, Up::All, Reach::Only(&node))
                .await?;
            if found.len() != packs.len() || found.iter().any(|found| *found != Outcome::Kept) {
                return Err(format!("{name}: {found:?}"));
            }
        }
        Ok(())
    }
}

/// Which node a reader reaches.
#[derive(Clone, Copy)]
enum Reach<'a> {
    AnyNode,
    Only(&'a str),
}

/// The lines between the writer and the nodes: one relay for each node, new at each kill.
struct Wires {
    relays: Vec<(String, Relay)>,
    /// The nodes as the writer knows them: at their fronts, behind which the relays stand. The signed map
    /// has the same addresses, so the writer has no other way to a node.
    known: Vec<KnownNode>,
}

impl Wires {
    /// Lays the lines. For a kill in the middle each of them lets through only a part of the pack. Which
    /// node the writer takes is up to the client library: it begins at another one each time.
    fn to(nodes: &Nodes, kill: &Kill) -> Result<Wires, String> {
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
        if let When::InTheMiddle { percent } = kill.when {
            let part = kill.bytes.get() * percent / 100;
            wires.let_pass(Passes::QuestionsUpTo(BEFORE_THE_PACK + part));
        }
        Ok(wires)
    }

    fn let_pass(&self, passes: Passes) {
        for (_, relay) in &self.relays {
            relay.let_pass(passes);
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
