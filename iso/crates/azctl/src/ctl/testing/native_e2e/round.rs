//! One round of a test that kills servers: one space, one writer, what it was told, and the questions that are
//! the same for every kill.
//!
//! The promise that is tested: what was confirmed is never lost. It can be read while one server is away, as
//! soon as its pieces are at home. For what was confirmed just before a kill the disks are asked: only with
//! fewer than four pieces on the servers that run may a reader have to wait ([`Round::what_is_left`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use azlin_proto::units::{Millis, Secs, UnixSecs};
use azlin_regbase::SpaceId;

use super::keys::Flaw;
use super::orders::{Device, Line, Orders, Step};
use super::pieces::{stand, too_few, ChunkId, Held, Lies, Name, Named, Stand};
use super::report::{Event, Left, Load, Seen};
use super::verdict::{Ledger, MayWait, Outcome, Thing, Up};
use super::{Bench, Looked};

/// Within this time after a return every piece has to be at home.
const HOME_WITHIN: Duration = Duration::from_secs(120);
/// Something that was committed longer than this before a kill has to be readable with the two others.
const NEW: Secs = Secs::new(60);
/// How long the metadata of the servers that run may be behind about something that a client was told is there.
/// Two of three are the majority that confirmed it, so one of them has it.
const BEHIND: Duration = Duration::from_secs(10);

/// Why the test does not know where something lies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoPlace {
    /// A client was told that it is there, and no server knows it: the worst that can happen.
    Lost(String),
    /// A server gave no whole answer. It may do so the next time.
    NoAnswer(String),
}

impl From<NoPlace> for String {
    fn from(why: NoPlace) -> String {
        match why {
            NoPlace::Lost(text) => format!("LOST: {text}"),
            NoPlace::NoAnswer(text) => text,
        }
    }
}

/// What stays the same over the kills of one round.
pub struct Round<'a, 'b> {
    pub bench: &'a mut Bench<'b>,
    pub name: String,
    pub space: SpaceId,
    pub writer: Device,
    /// The folder with the copies of what was sent.
    pub kept: PathBuf,
    pub ledger: Ledger,
    /// What the metadata said of the packs and entries. It never changes for these.
    named: BTreeMap<Thing, Named>,
    /// The number of the head, and what the metadata said of it then.
    head: Option<(u64, Named)>,
    /// The longest time until every piece was at home.
    pub slowest: Duration,
}

/// Which node a reader reaches.
#[derive(Clone, Copy)]
pub enum Reach<'a> {
    AnyNode,
    Only(&'a str),
}

/// How a reader looks.
#[derive(Clone, Copy)]
pub struct Reader<'a> {
    pub up: Up,
    pub from: Reach<'a>,
    /// How long it tries each step; none: as long as a client that nothing is in the way of.
    pub patience: Option<Duration>,
}

impl<'a, 'b> Round<'a, 'b> {
    /// A new space with a writer.
    ///
    /// # Errors
    /// The system gives no random bytes, or the disk is full.
    pub fn begin(bench: &'a mut Bench<'b>, name: String) -> Result<Round<'a, 'b>, String> {
        let space = bench.keys.space()?;
        Ok(Round {
            writer: bench.keys.device(space, Flaw::None)?,
            kept: bench.files.kept(&name)?,
            ledger: Ledger::default(),
            named: BTreeMap::new(),
            head: None,
            slowest: Duration::ZERO,
            bench,
            name,
            space,
        })
    }

    /// The orders of the writer. It is the same device each time, in the same folder: it goes on where its
    /// last process has ended.
    ///
    /// # Errors
    /// The disk.
    pub fn writes(
        &self,
        patience: Duration,
        connect: Duration,
        steps: Vec<Step>,
    ) -> Result<Orders, String> {
        let folder = format!("{}-writer", self.name);
        let writer = &self.writer;
        let orders = self
            .bench
            .orders(writer, writer, &folder, self.space, steps)?;
        Ok(Orders {
            patience_secs: Secs::from_duration(patience),
            connect_ms: Millis::from_duration(connect),
            ..orders
        })
    }

    /// Writes down one line of the writer, in the report and in the ledger.
    ///
    /// # Errors
    /// The line shows a fault of the storage.
    pub fn hears(&mut self, name: &str, line: &Line) -> Result<(), String> {
        self.bench.files.say(&Event::Told { client: name, line })?;
        let heard = self.ledger.hear(&line.told, &self.kept);
        heard.map_err(|why| why.to_string())
    }

    /// Starts the killed node again and waits until it serves, behind its locks as before.
    ///
    /// # Errors
    /// It does not come, or stands open.
    pub async fn comes_back(&mut self, node: &str) -> Result<(), String> {
        let started = Instant::now();
        self.bench.nodes.start_again(node)?;
        self.bench.nodes.wait_open(node).await?;
        self.bench.files.say(&Event::Back {
            node,
            after_ms: Millis::from_duration(started.elapsed()),
        })?;
        self.bench.nodes.behind_their_locks().map(|_| ())
    }

    /// Reads the head and these packs on a new device, and judges what comes.
    ///
    /// # Errors
    /// Something is not as it has to be.
    pub async fn read(
        &mut self,
        name: &str,
        packs: &[u32],
        how: Reader<'_>,
    ) -> Result<Looked, String> {
        let mut known = self.ledger.packs();
        known.retain(|(pack, ..)| packs.contains(pack));
        if known.len() != packs.len() {
            return Err(format!(
                "{name}: not all of the packs {packs:?} were sealed"
            ));
        }
        let device = self.bench.keys.device(self.space, Flaw::None)?;
        let orders = self
            .bench
            .orders(&device, &self.writer, name, self.space, vec![]);
        let mut orders = orders?;
        if let Some(patience) = how.patience {
            orders.patience_secs = Secs::from_duration(patience);
        }
        if let Reach::Only(node) = how.from {
            orders.nodes = self.bench.only(node)?;
        }
        let look = self
            .bench
            .look(name, orders, &known, &mut self.ledger, how.up);
        look.await
    }

    /// Asks the disks of the nodes that run, right after `victim` was killed at `killed_at`, what is left of
    /// everything. From that follows what a reader may miss until the node is back.
    ///
    /// # Errors
    /// Something confirmed is unknown to them, or was confirmed long ago and has too few pieces left.
    pub async fn what_is_left(
        &mut self,
        victim: &str,
        killed_at: UnixSecs,
    ) -> Result<Vec<Left>, String> {
        let mut living = self.bench.nodes.names();
        living.retain(|name| name != victim);
        let held = self.bench.nodes.held_by(&living).await?;
        let mut left = Vec::new();
        let mut may_wait = MayWait::default();
        for thing in self.ledger.confirmed() {
            let named = self.confirmed(&living, &thing).await?;
            left.push(left_of(thing, Some(&named), &held, killed_at));
        }
        for thing in self.ledger.open() {
            // nobody was told of it, so no answer is right or wrong here
            let key = self.key(&thing);
            let account = self.bench.keys.account();
            let named = self.bench.nodes.named(&living, &account, &key).await?;
            left.push(left_of(thing, named.as_ref(), &held, killed_at));
        }
        let newest = self.ledger.moves();
        for Left { thing, seen } in &left {
            match seen {
                Seen::Committed { pieces, .. } if !too_few(*pieces) => continue,
                Seen::Committed { before, pieces } if *before >= NEW => {
                    return Err(format!(
                        "WAITS: {thing:?} was committed {} s before {victim} was killed, and the others have only {pieces} different pieces of it",
                        before.get()
                    ));
                }
                Seen::Committed { .. } | Seen::CommitNotSeen => {}
            }
            match thing {
                Thing::Pack { number, .. } => {
                    may_wait.packs.insert(*number);
                }
                Thing::Head => may_wait.head = true,
                Thing::Entry { number, .. } if *number == newest => may_wait.head = true,
                // a new reader asks for the newest entry only
                Thing::Entry { .. } => {}
            }
        }
        // of the many that have been at home for long nothing has to be said
        left.retain(|left| match left.seen {
            Seen::Committed { before, pieces } => before < NEW || too_few(pieces),
            Seen::CommitNotSeen => true,
        });
        self.bench.files.say(&Event::Left {
            on: &living,
            things: &left,
            may_wait: &may_wait,
        })?;
        self.ledger.one_is_down(may_wait);
        Ok(left)
    }

    /// The key of something in the bucket of the account, as the node makes it.
    fn key(&self, thing: &Thing) -> String {
        let space = &self.space;
        match thing {
            Thing::Pack { id, .. } => {
                // two digits in front, so that no folder of a file system gets too many entries
                let two: String = id.chars().take(2).collect();
                format!("s/{space}/p/{two}/{id}")
            }
            Thing::Entry { object, .. } => format!("s/{space}/.azlin/meta/{object}"),
            Thing::Head => format!("s/{space}/.azlin/head"),
        }
    }

    /// What the metadata of these nodes has for something that a client was told is there.
    ///
    /// # Errors
    /// All have answered for [`BEHIND`], and none knows it: that is the worst that can happen. Or one of them
    /// does not answer.
    async fn confirmed(&mut self, nodes: &[String], thing: &Thing) -> Result<Named, NoPlace> {
        if let Some(known) = self.named.get(thing) {
            return Ok(known.clone());
        }
        let (key, account) = (self.key(thing), self.bench.keys.account());
        let number = self.ledger.moves();
        // every move of the head writes it anew, with a higher version
        let after = match &self.head {
            Some((then, named)) if *thing == Thing::Head && number > *then => named.version,
            _ => 0,
        };
        let (started, behind) = (Instant::now(), BEHIND.as_secs());
        loop {
            let found = self.bench.nodes.named(nodes, &account, &key).await;
            let why = match found {
                Ok(Some(named)) if named.version > after => {
                    match thing {
                        Thing::Head => self.head = Some((number, named.clone())),
                        Thing::Pack { .. } | Thing::Entry { .. } => {
                            self.named.insert(thing.clone(), named.clone());
                        }
                    }
                    return Ok(named);
                }
                Ok(Some(older)) => {
                    let version = older.version;
                    NoPlace::Lost(format!(
                        "{thing:?} was confirmed, and after {behind} s {nodes:?} know only version {version}, from before it"
                    ))
                }
                Ok(None) => NoPlace::Lost(format!(
                    "{thing:?} was confirmed, and after {behind} s none of {nodes:?} knows it"
                )),
                Err(why) => NoPlace::NoAnswer(why),
            };
            if started.elapsed() > BEHIND {
                return Err(why);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// The chunks of everything that was confirmed in this round.
    async fn chunks(&mut self) -> Result<BTreeSet<ChunkId>, NoPlace> {
        let all = self.bench.nodes.names();
        let mut chunks = BTreeSet::new();
        for thing in self.ledger.confirmed() {
            chunks.extend(self.confirmed(&all, &thing).await?.chunks);
        }
        Ok(chunks)
    }

    /// What lies on all disks now, and whether everything that was confirmed is at home. All nodes run.
    ///
    /// # Errors
    /// [`NoPlace`].
    pub async fn pieces(&mut self) -> Result<(Held, Stand), NoPlace> {
        let chunks = self.chunks().await?;
        let nodes = &self.bench.nodes;
        let held = nodes.held_by(&nodes.names()).await;
        let held = held.map_err(NoPlace::NoAnswer)?;
        let stand = stand(&held, &chunks, |chunk| nodes.homes().homes(chunk));
        Ok((held, stand.map_err(NoPlace::NoAnswer)?))
    }

    /// Waits until every piece of everything that was confirmed is at home. `first` is the answer right after
    /// the return, and `since` the moment from which the time counts.
    ///
    /// # Errors
    /// Not within [`HOME_WITHIN`].
    pub async fn until_in_place(
        &mut self,
        since: Instant,
        first: Option<Stand>,
    ) -> Result<(), String> {
        let mut first = first;
        loop {
            let why = match self.pieces().await {
                Ok((_, now)) => {
                    let first = first.get_or_insert_with(|| now.clone());
                    if let Stand::InPlace { chunks } = now {
                        let took = since.elapsed();
                        self.slowest = self.slowest.max(took);
                        return self.bench.files.say(&Event::InPlace {
                            after_ms: Millis::from_duration(took),
                            chunks,
                            first,
                            load: Load::now(),
                        });
                    }
                    format!("{now:?}")
                }
                Err(why @ NoPlace::Lost(_)) => return Err(why.into()),
                Err(NoPlace::NoAnswer(why)) => why,
            };
            if since.elapsed() > HOME_WITHIN {
                return Err(format!(
                    "not every piece is at home after {} s ({}): {why}",
                    HOME_WITHIN.as_secs(),
                    busy()
                ));
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    /// Reads everything that the round has written, from each node alone.
    ///
    /// # Errors
    /// Something is not there.
    pub async fn every_pack_from_every_node(&mut self) -> Result<(), String> {
        let packs = self.ledger.packs();
        let packs: Vec<u32> = packs.iter().map(|(number, ..)| *number).collect();
        for node in self.bench.nodes.names() {
            let name = format!("{}-all-from-{node}", self.name);
            let how = Reader {
                up: Up::All,
                from: Reach::Only(&node),
                patience: None,
            };
            let found = self.read(&name, &packs, how).await?.packs;
            if found.len() != packs.len() || found.iter().any(|found| *found != Outcome::Kept) {
                return Err(format!("{name}: {found:?}"));
            }
        }
        Ok(())
    }

    /// Lists the chunks on the disks to which no name leads, at the end of a round. The answer is how many
    /// there are.
    ///
    /// # Errors
    /// The metadata does not lead to something that was confirmed, or a node cannot tell of a chunk whether
    /// a name leads to it.
    pub async fn no_name(&mut self, test: &str, round: u32) -> Result<usize, String> {
        // asked anew, also what was known before
        self.named.clear();
        let known = self.chunks().await?;
        let (held, _) = self.pieces().await?;
        let mut groups: BTreeMap<u32, BTreeMap<ChunkId, Name>> = BTreeMap::new();
        let mut none: Vec<(ChunkId, Lies)> = Vec::new();
        for (chunk, lies) in held.chunks() {
            if known.contains(chunk) || self.bench.led_to.contains(chunk) {
                continue;
            }
            if !groups.contains_key(&lies.group) {
                let names = self.bench.nodes.names_beside(chunk).await?;
                groups.insert(lies.group, names);
            }
            let name = groups.get(&lies.group).and_then(|names| names.get(chunk));
            match name {
                Some(Name::Leads) => {
                    self.bench.led_to.insert(chunk.clone());
                }
                Some(Name::None) => none.push((chunk.clone(), lies.clone())),
                Some(Name::NotKnown) | None => {
                    // the cleaning of the disks may have taken it between the two questions
                    let nodes = &self.bench.nodes;
                    if nodes.held_by(&nodes.names()).await?.different(chunk) == 0 {
                        continue;
                    }
                    return Err(format!(
                        "no node can tell whether a name leads to chunk {chunk}: {lies:?}"
                    ));
                }
            }
        }
        for chunk in &known {
            let names = groups.values().find_map(|names| names.get(chunk));
            if names == Some(&Name::None) {
                return Err(format!(
                    "LOST: chunk {chunk} belongs to something that was confirmed, and no name leads to it"
                ));
            }
        }
        self.bench.led_to.extend(known);
        self.bench.files.say(&Event::NoName {
            test,
            round,
            chunks: &none,
        })?;
        Ok(none.len())
    }

    /// Deletes the copies of what was sent, after a round that was green.
    ///
    /// # Errors
    /// The disk.
    pub fn drop_the_copies(&self) -> Result<(), String> {
        for (_, _, kept) in self.ledger.packs() {
            std::fs::remove_file(&kept).map_err(|e| format!("{}: {e}", kept.display()))?;
        }
        Ok(())
    }
}

/// What the disks in `held` have of a thing. An object is as good as its worst chunk.
fn left_of(thing: Thing, named: Option<&Named>, held: &Held, killed_at: UnixSecs) -> Left {
    let seen = match named {
        None => Seen::CommitNotSeen,
        Some(named) => {
            let pieces = named.chunks.iter().map(|chunk| held.different(chunk));
            Seen::Committed {
                // both are whole seconds of one clock, so a commit just before the kill has the same one
                before: killed_at.since(named.committed_at).unwrap_or(Secs::new(0)),
                pieces: pieces.min().unwrap_or(0),
            }
        }
    };
    Left { thing, seen }
}

/// How busy the computer is, for the sentence about a limit of time that was missed.
pub fn busy() -> String {
    match Load::now() {
        Some(load) if load.is_high() => {
            format!("{load}, more than twice the cores: this run has to be repeated")
        }
        Some(load) => load.to_string(),
        None => "this system does not say its load".to_string(),
    }
}

#[cfg(test)]
#[path = "round_tests.rs"]
mod tests;
