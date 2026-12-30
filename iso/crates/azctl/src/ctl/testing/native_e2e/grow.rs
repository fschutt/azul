//! A cluster begins with two servers and takes in a third and a fourth while it runs.
//!
//! One, three or five servers vote on the metadata, never two or four: with four voters no more may be missing than
//! with three. So of two servers one has no vote, and so has the fourth. It has pieces like the others, answers
//! clients and repairs. For that it needs the metadata.
//!
//! | servers | vote | pieces of a chunk on one server | without one server |
//! |---|---|---|---|
//! | 2 | 1 | 3 | nothing can be read or written until it is back |
//! | 3 | 3 | 2 | everything goes on |
//! | 4 | 3 | 2 at most | everything goes on |
//!
//! With each number of servers the test does this:
//!
//! | what | who |
//! |---|---|
//! | one or three servers vote, as in the table above, and each says so itself | test |
//! | each server says that it is ready, and has everything that was confirmed in its own copy of the metadata | test |
//! | after a server has joined: everything is read through each server alone, while the new one has no piece | readers |
//! | new packs go in, and all pieces come home | writer |
//! | SIGKILL to a server: with two servers once to each, else to the newest one | test |
//! | the others go on, or say "not now" | reader and writer |
//! | the pieces on one disk of the killed server are deleted, and it starts again | test |
//! | it serves, has the metadata, and rebuilds the pieces | test |
//!
//! The repair is paused from before the kill until the disks have shown that the piece is gone. Otherwise it might
//! be back before the test looks, and nobody would know that it was ever missing. It is also paused while a server
//! joins, until everything was read with no piece on the new one.
//!
//! Two things that the test does not show. A server keeps in its memory what a client has read through it, so a second
//! read through the same server is no proof that the pieces are there; the disks are asked for that. And the emptied
//! disk is still the same disk for the server: its number, its index and the marker of its test stay. A disk that was
//! replaced by a new one is another case.

use std::time::{Duration, Instant};

use azlin_proto::outcome::Evidence;
use azlin_proto::placement::{DiskId, SHARDS};
use azlin_proto::units::{Millis, UnixSecs};

use super::client::Client;
use super::nodes::Repair;
use super::orders::{FailureKind, Orders, Told};
use super::pieces::{first_is_gone, too_few, ChunkId};
use super::report::Event;
use super::round::{busy, NoPlace, Placed, Reach, Reader, Round};
use super::verdict::{HeadIs, MayWait, Outcome, Thing, Up};
use super::Bench;

/// How many servers the cluster has in the end.
const MOST: usize = 4;
/// How many packs are there before the first server is taken in.
const FIRST_PACKS: u32 = 2;
/// How long a reader tries each of its steps while a server is down.
const READER_TRIES: Duration = Duration::from_secs(15);
/// How long the writer tries before the second of two servers comes back. A server may take 20 s for one answer.
const WRITER_TRIES: Duration = Duration::from_secs(45);
/// Once that server is open, the writer has to be ready within this time.
const READY_WITHIN: Duration = Duration::from_secs(60);
/// How many packs the test writes at most until there is a chunk for whose group a certain server does the repair.
/// Each pack brings three chunks or more, and of four servers each looks after about a fourth of the groups.
const PACKS_AT_MOST: u32 = 30;

/// The whole test, on a new space.
///
/// # Errors
/// A server does not get the metadata or does not serve, something confirmed is gone or cannot be read although
/// enough of it is there, or pieces that were deleted are not rebuilt.
pub async fn round(bench: &mut Bench<'_>, test: &str, round: u32) -> Result<Evidence, String> {
    let mut run = Round::begin(bench, format!("grow-{round}")).await?;
    let mut packs = 0;
    for _ in 0..FIRST_PACKS {
        run.write_one(&mut packs).await?;
    }
    run.until_in_place(Instant::now(), None).await?;
    let (mut kills, mut rebuilt) = (0, 0);
    loop {
        let servers = run.bench.nodes.names();
        let at = |why: String| format!("with {} servers: {why}", servers.len());
        run.the_right_ones_vote().await.map_err(at)?;
        run.all_have_the_metadata().await.map_err(at)?;
        let victims = match servers.as_slice() {
            [_, _] => servers.clone(),
            [.., newest] => vec![newest.clone()],
            [] => return Err("the cluster has no servers".to_string()),
        };
        for victim in victims {
            let name = format!("{}-{}-without-{victim}", run.name, servers.len());
            let pieces = run.goes_and_comes_back(&name, &victim, &mut packs).await;
            rebuilt += pieces.map_err(|why| at(format!("{victim}: {why}")))?;
            kills += 1;
        }
        if servers.len() >= MOST {
            break;
        }
        run.grows(&mut packs).await?;
    }
    run.say_the_times(test, round)?;
    let no_name = run.no_name(test, round).await?;
    run.drop_the_copies()?;
    let detail = format!(
        "from two servers to {MOST}, {packs} packs; {rebuilt} pieces rebuilt or brought home by the servers that were killed; home in {} s; {no_name} without a name",
        run.slowest.as_secs()
    );
    Evidence::looked(kills, "kills", detail)
}

impl Round<'_, '_> {
    /// Takes in one more server. Everything from before is read through each server while the pieces are still where
    /// the map before wanted them, so the new one has to get every byte from the others.
    async fn grows(&mut self, packs: &mut u32) -> Result<(), String> {
        let before = self.bench.nodes.names();
        self.repair(&before, Repair::Paused).await?;
        let newest = self.bench.nodes.grow().await;
        let newest = newest.map_err(|e| format!("one more server: {e:#}"))?;
        let ready = self.bench.nodes.wait_open(&newest).await?;
        let votes = self.the_right_ones_vote().await?;
        self.bench.nodes.behind_their_locks()?;
        let (servers, homes) = (self.bench.nodes.names(), self.bench.nodes.homes());
        self.bench.files.say(&Event::Grown {
            servers: &servers,
            voting: &homes.voting(),
            ready_after_ms: Millis::from_duration(ready),
            votes_after_ms: Millis::from_duration(votes),
        })?;
        if servers.len() == MOST && homes.voting().contains(&newest) {
            return Err(format!(
                "{newest} votes, and this test is about a newest server without a vote, so the case was not reached"
            ));
        }
        if !homes.survives_a_server() {
            return Err(format!(
                "with {} servers the map lets one server hold more than two pieces of a chunk, so the loss of one is a loss of data",
                servers.len()
            ));
        }
        // the pause of the others began before the new one was there, and it is the same for all from here on
        self.repair(&servers, Repair::Paused).await?;
        self.all_have_the_metadata().await?;
        let name = format!("{}-{}-new", self.name, servers.len());
        self.from_every_node(&name).await?;
        let chunks = self.chunks().await?;
        let held = self.bench.nodes.held_by(std::slice::from_ref(&newest));
        let held = held.await?;
        if let Some(chunk) = chunks.iter().find(|chunk| held.different(chunk) > 0) {
            return Err(format!(
                "the repair is paused, and {newest} has a piece of chunk {chunk} already, so the case was not reached"
            ));
        }
        self.repair(&servers, Repair::Runs).await?;
        self.write_one(packs).await?;
        self.until_in_place(Instant::now(), None).await
    }

    /// One more pack and one more move of the head, by the writer.
    async fn write_one(&mut self, packs: &mut u32) -> Result<(), String> {
        let name = format!("{}-writes-{packs}", self.name);
        let orders = self.one_more(*packs)?;
        *packs += 1;
        let client = Client::start(self.bench.files.folder(), &name, &orders)?;
        self.finishes(&name, client, &orders).await
    }

    /// Waits until as many servers vote as [`voters`] says, by the map and by the word of each server. The answer is
    /// how long that took.
    async fn the_right_ones_vote(&self) -> Result<Duration, String> {
        let nodes = &self.bench.nodes;
        let (servers, voting) = (nodes.names().len(), nodes.homes().voting());
        if voting.len() != voters(servers) {
            return Err(format!(
                "of {servers} servers {} have to vote on the metadata, and by the map {voting:?} do",
                voters(servers)
            ));
        }
        nodes.vote_as_the_map_says().await
    }

    async fn all_have_the_metadata(&mut self) -> Result<(), String> {
        for node in self.bench.nodes.names() {
            self.has_the_metadata(&node).await?;
        }
        Ok(())
    }

    /// Waits until a server says that it is ready, and asks what its own copy of the metadata has of everything that
    /// was confirmed. Its word is not enough: a server that is no longer sent the metadata may go on saying so.
    async fn has_the_metadata(&mut self, node: &str) -> Result<(), String> {
        self.bench.nodes.wait_open(node).await?;
        let (started, alone) = (Instant::now(), [node.to_string()]);
        let confirmed = self.ledger.confirmed();
        for thing in &confirmed {
            let Err(why) = self.ask(&alone, thing).await else {
                continue;
            };
            let missing = match why {
                NoPlace::Lost(what) => what,
                NoPlace::NoAnswer(why) => return Err(why),
            };
            let (ready, reason) = self.bench.nodes.says_ready(node).await?;
            return Err(without_the_metadata(node, ready, &reason, &missing));
        }
        self.bench.files.say(&Event::HasTheMetadata {
            node,
            things: confirmed.len(),
            after_ms: Millis::from_duration(started.elapsed()),
        })
    }

    /// `victim` is killed, loses the pieces on one disk and comes back. The answer is how many pieces it says that it
    /// has rebuilt or brought home since.
    async fn goes_and_comes_back(
        &mut self,
        name: &str,
        victim: &str,
        packs: &mut u32,
    ) -> Result<u64, String> {
        let all = self.bench.nodes.names();
        let mut others = all.clone();
        others.retain(|node| node != victim);
        let (disk, chunk) = self.disk_to_empty(victim, packs).await?;

        self.repair(&all, Repair::Paused).await?;
        let killed_at = UnixSecs::new(azinit::util::now());
        self.bench.nodes.kill(victim)?;
        let killed = Event::KilledBetween { node: victim };
        self.bench.files.say(&killed)?;
        let watch = self.bench.nodes.who_notices(victim);
        let waiting = match others.as_slice() {
            [other] => Some(self.stands_still(name, other, packs).await?),
            _ => {
                self.what_is_left(victim, killed_at).await?;
                self.goes_on(name, packs).await?;
                None
            }
        };
        self.noticed(victim, watch).await?;

        let files = self.bench.nodes.take_pieces(victim, disk)?;
        self.bench.files.say(&Event::PiecesTaken {
            node: victim,
            disk,
            files,
            chunk: &chunk,
        })?;
        self.comes_back(victim).await?;
        let open = Instant::now();
        if let Some((name, client, orders)) = waiting {
            let ends = self.finishes(&name, client, &orders);
            let ends = tokio::time::timeout(READY_WITHIN, ends).await;
            ends.map_err(|_| {
                format!(
                    "{name} is not ready {} s after {victim} is back ({})",
                    open.elapsed().as_secs(),
                    busy()
                )
            })??;
        }
        self.the_right_ones_vote().await?;
        self.has_the_metadata(victim).await?;
        self.from_every_node(name).await?;

        let Placed { chunks, held, .. } = self.pieces().await?;
        let homes = self.bench.nodes.homes();
        let gone = first_is_gone(&held, &chunks, disk, |chunk| homes.homes(chunk))?;
        if !gone.contains(&chunk) {
            return Err(format!(
                "the first piece of chunk {chunk} was deleted on disk {disk}, and now the disks have {} different pieces of it, so the case was not reached",
                held.different(&chunk)
            ));
        }
        let lost = u64::try_from(gone.len()).map_err(|e| e.to_string())?;
        self.repair(&all, Repair::Runs).await?;
        self.until_in_place(Instant::now(), None).await?;
        let pieces = self.bench.nodes.has_repaired(victim, lost).await;
        let pieces = pieces.map_err(|why| format!("all pieces are back, but {why}"))?;
        self.bench.files.say(&Event::Rebuilt {
            node: victim,
            lost,
            pieces,
        })?;
        Ok(pieces)
    }

    /// Writes a pack, and more until there is a disk of `server` with the first piece of a chunk. The server with the
    /// first piece does the repair for the group of the chunk, so if this one is lost, the server itself has to
    /// rebuild it.
    ///
    /// Nobody has read the last pack yet. A server keeps in its memory what it has read, and could give an older one
    /// also when too few pieces are left.
    async fn disk_to_empty(
        &mut self,
        server: &str,
        packs: &mut u32,
    ) -> Result<(DiskId, ChunkId), String> {
        while *packs < PACKS_AT_MOST {
            self.write_one(packs).await?;
            self.until_in_place(Instant::now(), None).await?;
            let Placed { chunks, held, .. } = self.pieces().await?;
            let homes = self.bench.nodes.homes();
            for chunk in &chunks {
                let [first, ..] = homes.homes(chunk)?;
                let there = held.has(chunk, 0, first) && held.different(chunk) == SHARDS;
                if homes.answers_for(chunk)? == server && there {
                    return Ok((first, chunk.clone()));
                }
            }
        }
        Err(format!(
            "after {packs} packs {server} still does the repair for none of their chunks, so the case was not reached"
        ))
    }

    /// Three servers or more, and one is down: everything is read, and a new pack goes in and is read.
    async fn goes_on(&mut self, name: &str, packs: &mut u32) -> Result<(), String> {
        for when in ["before", "after"] {
            let written: Vec<u32> = (0..*packs).collect();
            let how = Reader {
                up: Up::AllButOne,
                from: Reach::AnyNode,
                patience: Some(READER_TRIES),
            };
            let found = self.read(&format!("{name}-{when}"), &written, how).await?;
            let kept = found.packs.iter().all(|found| *found == Outcome::Kept);
            if !kept || found.head != HeadIs::Right || found.entry_waits {
                return Err(format!("one server is down, and a reader finds {found:?}"));
            }
            if when == "before" {
                self.write_one(packs).await?;
            }
        }
        Ok(())
    }

    /// Of two servers only `other` runs. It has three pieces of everything, one too few. The reader and the writer
    /// have to hear that they wait. The writer goes on trying; it is the answer, with its name and its orders.
    async fn stands_still(
        &mut self,
        name: &str,
        other: &str,
        packs: &mut u32,
    ) -> Result<(String, Client, Orders), String> {
        let alone = [other.to_string()];
        let held = self.bench.nodes.held_by(&alone).await?;
        for thing in self.ledger.confirmed() {
            let named = self.ask(&alone, &thing).await?;
            let pieces = held.fewest(&named.chunks)?;
            if !too_few(pieces) {
                return Err(format!(
                    "{other} alone has {pieces} different pieces of {thing:?}, so the case was not reached"
                ));
            }
        }
        self.ledger.one_is_down(MayWait {
            packs: (0..*packs).collect(),
            head: true,
        });
        let written: Vec<u32> = (0..*packs).collect();
        let how = Reader {
            up: Up::AllButOne,
            from: Reach::AnyNode,
            patience: Some(READER_TRIES),
        };
        let found = self.read(&format!("{name}-reads"), &written, how).await?;
        let waited = found.head == HeadIs::Waits
            || found.entry_waits
            || found.packs.contains(&Outcome::WaitsForItsNode);
        if !waited {
            return Err(format!(
                "one server of two gave everything ({found:?}), so the case was not reached"
            ));
        }

        let pack = *packs;
        *packs += 1;
        let orders = self.one_more(pack)?;
        let name = format!("{name}-writes");
        let mut client = Client::start(self.bench.files.folder(), &name, &orders)?;
        let mut tries = Vec::new();
        let until = tokio::time::Instant::now() + WRITER_TRIES;
        while let Ok(line) = tokio::time::timeout_at(until, client.line()).await {
            let line = line?.ok_or_else(|| format!("{name} ended with one server of two"))?;
            self.hears(&name, &line)?;
            if let Told::TriesAgain { why } = line.told {
                tries.push(why.kind);
            }
        }
        let confirmed = self.ledger.confirmed();
        let is_it = |thing: &Thing| matches!(thing, Thing::Pack { number, .. } if *number == pack);
        if confirmed.iter().any(is_it) {
            return Err(format!(
                "LOST: pack {pack} was confirmed by one server of two, which has a disk for only three of its pieces"
            ));
        }
        was_told_to_wait(&tries).map_err(|why| format!("{name}: {why}"))?;
        Ok((name, client, orders))
    }
}

/// How many of so many servers vote on the metadata, as the table at the top has it.
fn voters(servers: usize) -> usize {
    match servers {
        0..=2 => 1,
        3 | 4 => 3,
        _ => 5,
    }
}

/// The sentence about a server whose copy of the metadata lacks something that was confirmed. One that says all the
/// same that it is ready is a fault of its own: whoever asks it believes that nothing is missing.
fn without_the_metadata(node: &str, ready: bool, reason: &str, missing: &str) -> String {
    if ready {
        format!("READY WITHOUT THE METADATA: {node} says that it is ready: {missing}")
    } else {
        format!(
            "WITHOUT THE METADATA: {node} says that it is not ready ({reason}), and also after its time: {missing}"
        )
    }
}

/// # Errors
/// A writer that cannot go on was never told that it has to wait.
fn was_told_to_wait(tries: &[FailureKind]) -> Result<(), String> {
    if tries.contains(&FailureKind::NotNow) {
        return Ok(());
    }
    Err(format!(
        "one server of two is down, so a write has to wait and to hear that it waits, and the writer heard {tries:?}"
    ))
}

#[cfg(test)]
#[path = "grow_tests.rs"]
mod tests;
