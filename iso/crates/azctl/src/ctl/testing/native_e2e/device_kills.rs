//! Two computers of a person sync a folder, and in each step something dies in the middle: a server, or the
//! program on one of the computers. It is the test of [`devices`](super::devices) once more, on three servers.
//!
//! | step | what |
//! |---|---|
//! | 1 | the laptop gets a new film, writes over a file and deletes one |
//! | 2 | one computer syncs, and when a part of the film is through, SIGKILL ends a server or that program |
//! | 3 | when it was the laptop, the phone syncs. What lies in its folder is whole: old files or new ones, no part of one |
//! | 4 | each computer syncs again until it says "done"; the two folders are the same, byte for byte |
//! | 5 | a server that was killed is back, and every piece is at home |
//!
//! A server comes back at once, or only after step 4: then all of it went on with two servers. At the end one
//! server is down, and a computer that comes in new gets everything from the two others.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use azlin_proto::outcome::Evidence;
use azlin_proto::units::ByteSize;
use serde::Serialize;

use super::computers::{Came, Computer};
use super::devices::{remove, since, went_over, Counted, Household, Lines, DONE_WITHIN};
use super::plan::{draw, Back};
use super::report::Event;
use super::round::busy;
use super::tree::{self, Tree};
use super::Bench;

/// How long the moment of a kill may take to come.
const MOMENT: Duration = Duration::from_secs(120);
/// The shortest and the longest film, longer than one pack and than two.
const SHORTEST: ByteSize = ByteSize::mb(5);
const LONGEST: ByteSize = ByteSize::mb(14);

/// What dies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Dies {
    /// The server that the computer speaks with, or another one.
    Server { its: bool, back: Back },
    /// The program on the computer that syncs. It is started again.
    Program,
}

/// Which sync it is in the middle of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum During {
    /// The laptop sends the film.
    Sending,
    /// The phone gets it.
    Getting,
}

/// One step of the test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Blow {
    /// Its number in the round, from 0.
    pub number: u32,
    pub dies: Dies,
    pub during: During,
    /// It comes when so many percent of the film have gone over the lines.
    pub percent: u64,
    pub film: ByteSize,
}

/// The plan of `kills` steps. Six in a row have everything: both directions, a server with both ways back, and
/// the program. In the next six it is another server.
pub fn plan(seed: u64, kills: u32) -> Vec<Blow> {
    (0..kills)
        .map(|number| {
            let its = (number / 6) % 2 == 0;
            let server = |back| Dies::Server { its, back };
            Blow {
                number,
                dies: match number / 2 % 3 {
                    0 => server(Back::AtOnce),
                    1 => Dies::Program,
                    _ => server(Back::AfterTheClient),
                },
                during: match number % 2 {
                    0 => During::Sending,
                    _ => During::Getting,
                },
                percent: draw(seed, number, "percent of the film", (5, 90)),
                film: ByteSize::new(draw(seed, number, "film", (SHORTEST.get(), LONGEST.get()))),
            }
        })
        .collect()
}

/// The test.
///
/// # Errors
/// Something that a sync called done is not on the other computer, a part of a file lies in a folder, or a sync
/// did not get to its end although the storage could work.
pub async fn round(
    bench: &mut Bench<'_>,
    program: &Path,
    round: u32,
    seed: u64,
    kills: u32,
) -> Result<Evidence, String> {
    let seed = seed.wrapping_add(u64::from(round.saturating_sub(1)));
    let mut house = Household::new(bench, program, format!("blows-{round}")).await?;
    let text = format!("blows of round {round}");
    let lines = Lines::to(&house.bench.nodes)?;
    let laptop = house.signs_up("laptop").await?;
    let (phone, _) = house.joins(&laptop, "phone").await?;
    tree::first(&laptop.folder(), &text)?;
    house.same_on_both(&laptop, &phone, &lines).await?;
    drop(lines);
    house.bench.everything_at_home().await?;

    let mut broken_off = 0;
    let mut ends = Vec::new();
    for blow in plan(seed, kills) {
        let came = house.blow(&laptop, &phone, &blow, &text).await;
        let came = came.map_err(|why| format!("seed {seed}, step {}: {why}", blow.number))?;
        broken_off += u32::from(!matches!(came, Came::Done(_)));
        ends.push((blow, came));
    }
    a_program_died_at_work(&ends).map_err(|why| format!("seed {seed}: {why}"))?;

    let lines = Lines::to(&house.bench.nodes)?;
    let nothing = lines.each();
    let (tablet, _) = house.joins(&laptop, "tablet").await?;
    // the node that let it in, which it would ask first
    let victim = lines.busiest(&nothing)?;
    house.kills(&victim)?;
    let down = house.syncs_until_done(&tablet, &lines).await?;
    house.are_the_same(&laptop, &tablet)?;
    let whole = Tree::of(&tablet.folder())?;
    went_over("a new computer, with one server down", down.down, &whole)?;
    house.bench.comes_back(&victim).await?;
    house.the_old_door_is_gone().await?;
    let kills = usize::try_from(kills).map_err(|e| e.to_string())?;
    let detail = format!(
        "seed {seed}; {broken_off} syncs were broken off, the others went on by themselves; {} files are the same on three computers",
        whole.files()
    );
    Evidence::looked(kills, "kills", detail)
}

/// A SIGKILL can come a moment after the program has done its work. When that happens in every step, the round has tested only servers that die.
fn a_program_died_at_work(ends: &[(Blow, Came)]) -> Result<(), String> {
    let of_programs = ends.iter().filter(|(blow, _)| blow.dies == Dies::Program);
    let died: Vec<bool> = of_programs
        .map(|(_, came)| matches!(came, Came::Killed))
        .collect();
    if died.is_empty() || died.contains(&true) {
        return Ok(());
    }
    Err(format!(
        "in {} steps the program on a computer was to die in the middle of its work, and each time it had ended before. The round says nothing about such a \
         death",
        died.len()
    ))
}

impl Household<'_, '_> {
    fn kills(&self, node: &str) -> Result<(), String> {
        self.bench.nodes.kill(node)?;
        self.bench.files.say(&Event::KilledBetween { node })
    }

    /// One step. The answer is how the sync ended in the middle of which something died.
    async fn blow(
        &mut self,
        laptop: &Computer,
        phone: &Computer,
        blow: &Blow,
        text: &str,
    ) -> Result<Came, String> {
        let number = blow.number;
        let step = format!("{text}, step {number}");
        tree::write(
            &laptop.folder(),
            &format!("film-{number}.bin"),
            blow.film,
            &step,
        )?;
        tree::write(&laptop.folder(), "read me.txt", ByteSize::kb(3), &step)?;
        match number.checked_sub(1) {
            Some(last) => remove(laptop, &format!("film-{last}.bin"))?,
            None => remove(laptop, "film.bin")?,
        }
        let wanted = Tree::of(&laptop.folder())?;
        self.versions.note(&wanted);

        // new lines for each step: what an earlier one has sent is not counted, and its clients are forgotten
        let lines = Lines::to(&self.bench.nodes)?;
        let who = match blow.during {
            During::Sending => laptop,
            During::Getting => {
                self.syncs_until_done(laptop, &lines).await?;
                phone
            }
        };
        let (came, down) = self.dies_in_the_middle(who, blow, &lines).await?;
        if blow.during == During::Sending {
            // what the laptop had sent until then: some files perhaps, and no part of one
            self.syncs_until_done(phone, &lines).await?;
        }
        self.versions
            .knows_all_of(&Tree::of(&phone.folder())?)
            .map_err(|why| format!("in the folder of the phone after the kill: {why}"))?;

        self.syncs_until_done(laptop, &lines).await?;
        self.syncs_until_done(phone, &lines).await?;
        self.are_the_same(laptop, phone)?;
        wanted
            .same_as(&Tree::of(&laptop.folder())?)
            .map_err(|why| format!("the folder of the laptop, which nobody touched: {why}"))?;
        // the next step begins only when the loss of any server is without consequence
        drop(lines);
        if let Some(victim) = down {
            self.bench.comes_back(&victim).await?;
        }
        self.bench.everything_at_home().await?;
        Ok(came)
    }

    /// Starts the sync of `who`, waits for the moment, and kills. With the answer comes the server that is still
    /// down.
    async fn dies_in_the_middle(
        &mut self,
        who: &Computer,
        blow: &Blow,
        lines: &Lines,
    ) -> Result<(Came, Option<String>), String> {
        let (begun, before, each) = (Instant::now(), lines.counted(), lines.each());
        let stop: Arc<AtomicBool> = Arc::default();
        let sync = {
            let (who, stop) = (who.clone(), Arc::clone(&stop));
            tokio::spawn(async move { who.syncs(DONE_WITHIN, stop).await })
        };
        let part = blow.film.get() * blow.percent / 100;
        while passed(blow.during, since(before, lines.counted())) < part {
            if sync.is_finished() || begun.elapsed() > MOMENT {
                let moved = since(before, lines.counted());
                stop.store(true, Ordering::SeqCst);
                let came = sync.await.map_err(|e| e.to_string())?;
                return Err(format!(
                    "{} has a film of {} bytes to move, and {moved:?} went over azlin/1 ({}): {came:?}",
                    who.name(),
                    blow.film.get(),
                    busy()
                ));
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let its = lines.busiest(&each)?;
        let mut down = None;
        let node = match blow.dies {
            Dies::Program => {
                stop.store(true, Ordering::SeqCst);
                None
            }
            Dies::Server { its: true, .. } => Some(its),
            Dies::Server { its: false, .. } => {
                let others = self.bench.nodes.names();
                let other = others.into_iter().find(|name| *name != its);
                Some(other.ok_or("the cluster has only one server")?)
            }
        };
        if let Some(node) = &node {
            self.bench.nodes.kill(node)?;
        }
        let moved = since(before, lines.counted());
        self.bench.files.say(&Event::Blow {
            computer: who.name(),
            blow,
            node: node.as_deref(),
            up: moved.up,
            down: moved.down,
        })?;
        match (blow.dies, node) {
            (Dies::Server { back, .. }, Some(node)) => match back {
                Back::AtOnce => self.bench.comes_back(&node).await?,
                Back::AfterTheClient => down = Some(node),
            },
            (Dies::Program | Dies::Server { .. }, _) => {}
        }
        let came = sync.await.map_err(|e| e.to_string())??;
        let moved = since(before, lines.counted());
        self.say(who, "sync", &came, moved, begun.elapsed())?;
        match (blow.dies, &came) {
            (Dies::Server { .. }, Came::Killed) => {
                Err(format!("{} was killed, and not by the test", who.name()))
            }
            (Dies::Program | Dies::Server { .. }, _) => Ok((came, down)),
        }
    }
}

/// The bytes in the direction in which the film goes.
fn passed(during: During, moved: Counted) -> u64 {
    match during {
        During::Sending => moved.up,
        During::Getting => moved.down,
    }
}

#[cfg(test)]
#[path = "device_kills_tests.rs"]
mod tests;
