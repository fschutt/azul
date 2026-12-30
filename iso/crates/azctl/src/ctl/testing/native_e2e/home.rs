//! Whether everything on the disks is at home, for a test that does not know what the storage has.
//!
//! The kill tests know every pack that a client was told is there, and ask for these. A synced folder is stored
//! by a program that says only "done". So here everything counts to which a name of the storage leads. A write
//! that was broken off leaves pieces without a name, and those hold nothing up.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use azlin_proto::units::Millis;

use super::pieces::{stand, ChunkId, Name, Stand};
use super::report::{Event, Files, Load};
use super::round::in_time;
use super::Bench;

impl Bench<'_> {
    /// Waits until every piece of every chunk that has a name is at home. From then on the loss of any one server
    /// has to be without consequence.
    ///
    /// # Errors
    /// Not within the time that the kill tests have for it.
    pub async fn everything_at_home(&self) -> Result<(), String> {
        let started = Instant::now();
        let mut first = None;
        loop {
            let now = self.where_everything_is().await;
            let why = match now {
                Ok(stand) => {
                    let first = first.get_or_insert_with(|| stand.clone());
                    if let Stand::InPlace { chunks } = stand {
                        let took = started.elapsed();
                        in_time(took)?;
                        return in_place(self.files, took, chunks, first);
                    }
                    format!("{stand:?}")
                }
                Err(why) => why,
            };
            in_time(started.elapsed()).map_err(|late| format!("{late}: {why}"))?;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    async fn where_everything_is(&self) -> Result<Stand, String> {
        let homes = self.nodes.homes();
        let held = self.nodes.held_by(&self.nodes.names()).await?;
        let mut chunks: BTreeSet<ChunkId> = BTreeSet::new();
        // the answer about one chunk has all the others of its group
        let mut asked: BTreeMap<u32, BTreeSet<ChunkId>> = BTreeMap::new();
        for (chunk, _) in held.chunks() {
            if held.away(chunk, &homes.homes(chunk)?).is_empty() {
                chunks.insert(chunk.clone());
                continue;
            }
            let group = homes.group(chunk)?;
            if !asked.contains_key(&group) {
                let found = self.nodes.check_beside(chunk).await?;
                let nameless = found
                    .into_iter()
                    .filter(|(_, checked)| checked.name == Name::None)
                    .map(|(chunk, _)| chunk);
                asked.insert(group, nameless.collect());
            }
            // what a node cannot tell about counts, and is asked for again
            let nameless = asked.get(&group);
            if !nameless.is_some_and(|nameless| nameless.contains(chunk)) {
                chunks.insert(chunk.clone());
            }
        }
        if chunks.is_empty() {
            return Err("nothing lies on the disks".to_string());
        }
        stand(&held, &chunks, |chunk| homes.homes(chunk))
    }
}

fn in_place(files: &Files, took: Duration, chunks: usize, first: &Stand) -> Result<(), String> {
    files.say(&Event::InPlace {
        after_ms: Millis::from_duration(took),
        chunks,
        first,
        load: Load::now(),
    })
}
