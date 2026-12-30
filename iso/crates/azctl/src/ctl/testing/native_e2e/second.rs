//! A second server dies before the pieces of what was written without the first one are at home.
//!
//! | what | who |
//! |---|---|
//! | the operator's pause of the repair, on all three servers | test |
//! | SIGKILL to the first server | test |
//! | a pack goes in, and the head moves: three pieces on each of the two others | writer |
//! | the first server is back, and none of these pieces moves | test |
//! | SIGKILL to the second one: of the new data one server has three pieces, one too few to read it | test |
//! | the head and the packs: the newest cannot be read now, and all that is older can | a reader |
//! | another pack | the writer, which has to keep trying |
//! | the second server is back, the two others were never stopped, and the repair goes on | test |
//! | everything is there without anybody's help | writer and another reader |
//!
//! So this is the case in which the storage may stand still. It may lose nothing, and it has to say "not now"
//! and never "there is nothing newer".
//!
//! The pause is `azctl repair pause`, the order that an operator gives before work on a server. Without it the
//! pieces would sometimes be at home before the second kill and sometimes not.

use std::time::{Duration, Instant};

use azlin_proto::outcome::Evidence;
use azlin_proto::units::{ByteSize, Millis, UnixSecs};

use super::client::Client;
use super::kills::WRITER_CONNECT;
use super::nodes::Repair;
use super::orders::{Names, Orders, Pause, Step};
use super::pieces::{as_confirmed, too_few, Stand};
use super::report::{Event, Left, Seen};
use super::round::{busy, Placed, Reach, Reader, Round};
use super::verdict::{kept_at, HeadIs, Outcome, Thing, Up};
use super::{all_done, Bench};

/// How long the writer tries one step.
const WRITER_PATIENCE: Duration = Duration::from_secs(300);
/// How long the reader tries each of its steps while the second server is down, and how long the writer tries
/// before that server comes back.
const TRIES: Duration = Duration::from_secs(15);
/// How long the first server is back before the second one is killed. A repair that did not keep to the pause
/// would begin within this time.
const HOLD: Duration = Duration::from_secs(5);
/// Once the second server is open, the writer has to be ready within this time.
const READY_WITHIN: Duration = Duration::from_secs(60);
/// About how long a pack is.
const PACK: ByteSize = ByteSize::kb(1_500);

/// One round of `steps` times two kills, on a new space.
///
/// # Errors
/// Something that was confirmed is gone or changed, somebody is shown an older head, something older cannot be
/// read, a client does not go on by itself, or the case was never reached.
pub async fn round(
    bench: &mut Bench<'_>,
    test: &str,
    round: u32,
    steps: u32,
) -> Result<Evidence, String> {
    let mut run = Round::begin(bench, format!("second-{round}")).await?;
    let mut stood_still = 0;
    for step in 0..steps {
        let waited = run.step(step).await;
        let waited = waited.map_err(|why| format!("step {step}: {why}"))?;
        stood_still += u32::from(waited);
    }
    run.every_pack_from_every_node().await?;
    if stood_still == 0 {
        return Err(format!(
            "in none of {steps} steps something could not be read with the second server down: the case was not reached"
        ));
    }
    run.say_the_times(test, round)?;
    let no_name = run.no_name(test, round).await?;
    run.drop_the_copies()?;
    let seen = usize::try_from(steps).map_err(|e| e.to_string())?;
    let detail = format!(
        "{stood_still} times something had to wait, and nothing was lost; home in {} s; {no_name} without a name",
        run.slowest.as_secs()
    );
    Evidence::looked(seen, "second kills", detail)
}

/// Which server is killed first in this step, and which second. Six steps have every pair.
fn pair(names: &[String], step: u32) -> Result<(String, String), String> {
    let [a, b, c] = names else {
        return Err(format!("this test needs three servers, not {names:?}"));
    };
    let (first, second) = match step % 6 {
        0 => (a, b),
        1 => (b, c),
        2 => (c, a),
        3 => (a, c),
        4 => (b, a),
        _ => (c, b),
    };
    Ok((first.clone(), second.clone()))
}

/// Looks whether the disks show the case that this test is about: of the newest pack and its entry the servers that run
/// have too few pieces. Whether a reader then gets nothing is another question: a server
/// may still have the bytes in its memory, and gives the right ones.
///
/// # Errors
/// The case was not reached.
fn reached(left: &[Left], pack: u32, head: u64) -> Result<(), String> {
    let new = |thing: &Thing| match thing {
        Thing::Pack { number, .. } => *number == pack,
        Thing::Entry { number, .. } => *number == head,
    };
    let new: Vec<&Left> = left.iter().filter(|left| new(&left.thing)).collect();
    let few =
        |left: &&Left| matches!(&left.seen, Seen::Committed { pieces, .. } if too_few(*pieces));
    if new.len() == 2 && new.iter().all(few) {
        return Ok(());
    }
    Err(format!(
        "of the newest pack and its entry the others must have fewer than four pieces, so the case was not reached: {new:?}"
    ))
}

impl Round<'_, '_> {
    /// One step; the answer is whether something had to wait for the second server.
    async fn step(&mut self, step: u32) -> Result<bool, String> {
        let all = self.bench.nodes.names();
        let (first, second) = pair(&all, step)?;
        let mut others = all.clone();
        others.retain(|name| *name != second);
        let (without_first, without_second) = (step * 2, step * 2 + 1);
        let name = format!("{}-{step}", self.name);

        self.repair(&all, Repair::Paused).await?;
        self.bench.nodes.kill(&first)?;
        self.bench
            .files
            .say(&Event::KilledBetween { node: &first })?;
        let writes = format!("{name}-writes");
        let orders = self.one_more(without_first)?;
        let client = Client::start(self.bench.files.folder(), &writes, &orders)?;
        self.finishes(&writes, client, &orders).await?;

        self.comes_back(&first).await?;
        let Placed {
            chunks,
            held: then,
            stand,
        } = self.pieces().await?;
        self.bench.files.say(&Event::Pieces {
            on: &all,
            stand: &stand,
        })?;
        as_confirmed(&then, &chunks)?;
        if let Stand::InPlace { chunks } = stand {
            return Err(format!(
                "{first} is just back, the repair is paused, and the disks say that all of {chunks} chunks are at home"
            ));
        }
        tokio::time::sleep(HOLD).await;
        self.nothing_moved(&then, &all).await?;

        let mut processes = Vec::new();
        for name in &others {
            processes.push(self.bench.nodes.process(name)?);
        }
        let killed_at = UnixSecs::new(azinit::util::now());
        self.bench.nodes.kill(&second)?;
        self.bench
            .files
            .say(&Event::KilledBetween { node: &second })?;
        let watch = self.bench.nodes.who_notices(&second);
        let left = self.what_is_left(&second, killed_at).await?;
        reached(&left, without_first, self.ledger.moves())?;
        let mut packs: Vec<u32> = without_first.checked_sub(1).into_iter().collect();
        packs.push(without_first);
        let how = Reader {
            up: Up::AllButOne,
            from: Reach::AnyNode,
            patience: Some(TRIES),
        };
        let found = self.read(&format!("{name}-between"), &packs, how).await?;
        // the pack before it was at home on all three, so its two or more pieces on each of the others are enough
        let (newest, older) = found.packs.split_last().ok_or("the reader read no pack")?;
        if older.iter().any(|older| *older != Outcome::Kept) {
            return Err(format!("an older pack is {older:?} with {second} down"));
        }
        let waited =
            found.head == HeadIs::Waits || found.entry_waits || *newest == Outcome::WaitsForItsNode;

        let goes_on = format!("{name}-goes-on");
        let orders = self.one_more(without_second)?;
        let mut client = Client::start(self.bench.files.folder(), &goes_on, &orders)?;
        let until = tokio::time::Instant::now() + TRIES;
        while let Ok(line) = tokio::time::timeout_at(until, client.line()).await {
            match line? {
                Some(line) => self.hears(&goes_on, &line)?,
                // its output has ended: it was ready with two servers, and its end is judged below
                None => break,
            }
        }
        tokio::time::sleep_until(until).await;

        // until now the pause has held, by the word of the servers and by their disks
        self.says_repair(&others, Repair::Paused).await?;
        self.nothing_moved(&then, &others).await?;
        self.repair(&others, Repair::Runs).await?;
        self.noticed(&second, watch).await?;
        self.comes_back(&second).await?;
        let open = Instant::now();
        self.repair(std::slice::from_ref(&second), Repair::Runs)
            .await?;
        let left = READY_WITHIN.saturating_sub(open.elapsed());
        let ends = self.finishes(&goes_on, client, &orders);
        let ends = tokio::time::timeout(left, ends).await;
        ends.map_err(|_| {
            format!(
                "{goes_on} is not ready {} s after {second} is back ({})",
                READY_WITHIN.as_secs(),
                busy()
            )
        })??;

        let how = Reader {
            up: Up::All,
            from: Reach::AnyNode,
            patience: None,
        };
        let packs = [without_first, without_second];
        let found = self.read(&format!("{name}-end"), &packs, how).await?;
        let moves = u64::from(without_second) + 1;
        if found.packs != [Outcome::Kept; 2] || self.ledger.moves() != moves {
            return Err(format!(
                "all servers run, and the packs are {:?}, the head has moved {} times and not {moves}",
                found.packs,
                self.ledger.moves()
            ));
        }
        for (name, process) in others.iter().zip(processes) {
            let now = self.bench.nodes.process(name)?;
            if now != process {
                return Err(format!(
                    "{name} had to keep running, and it is process {now} and no longer {process}"
                ));
            }
        }
        self.until_in_place(open, None).await?;
        self.says_repair(&all, Repair::Runs).await?;
        Ok(waited)
    }

    /// The writer stores one more pack and moves the head to it.
    pub fn one_more(&self, pack: u32) -> Result<Orders, String> {
        let store = Step::Store {
            pack,
            bytes: PACK,
            kept: kept_at(&self.kept, pack),
            pause: Pause::Nowhere,
        };
        let head = Step::MoveHead {
            mark: pack,
            names: Names::WhatWasStored,
        };
        let steps = vec![store, head];
        self.writes(WRITER_PATIENCE, WRITER_CONNECT, steps)
    }

    /// Hears the writer to its end. It has done all its steps then.
    pub async fn finishes(
        &mut self,
        name: &str,
        client: Client,
        orders: &Orders,
    ) -> Result<(), String> {
        let (ledger, kept) = (&mut self.ledger, &self.kept);
        let hear = |line: &super::orders::Line| {
            let heard = ledger.hear(&line.told, kept);
            heard.map_err(|why| why.to_string())
        };
        let end = self.bench.to_the_end(name, client, orders, hear).await?;
        all_done(name, &end)
    }

    /// Every piece that lay on the disks of these servers `then` lies there now, and nowhere else.
    async fn nothing_moved(&self, then: &super::pieces::Held, on: &[String]) -> Result<(), String> {
        let nodes = &self.bench.nodes;
        let now = nodes.held_by(on).await?;
        match now.moved_since(then, &nodes.disks_of(on)?) {
            None => Ok(()),
            Some(moved) => Err(format!(
                "the repair is paused, and a piece has moved, so the case was not reached: {moved}"
            )),
        }
    }

    /// Gives the order about the repair, and waits until the status of the servers says so.
    pub async fn repair(&self, nodes: &[String], repair: Repair) -> Result<(), String> {
        let took = self.bench.nodes.repair(nodes, repair).await?;
        self.say_repair(nodes, repair, took)
    }

    /// Asks what the status of the servers says about the repair.
    async fn says_repair(&self, nodes: &[String], repair: Repair) -> Result<(), String> {
        let took = self.bench.nodes.repair_is(nodes, repair).await?;
        self.say_repair(nodes, repair, took)
    }

    fn say_repair(&self, nodes: &[String], repair: Repair, took: Duration) -> Result<(), String> {
        self.bench.files.say(&Event::RepairIs {
            nodes,
            repair,
            after_ms: Millis::from_duration(took),
        })
    }
}

#[cfg(test)]
#[path = "second_tests.rs"]
mod tests;
