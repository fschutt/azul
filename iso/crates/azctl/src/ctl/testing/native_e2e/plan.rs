//! Which node is killed when: the plan of a run, made from one number.
//!
//! The same number gives the same plan, so a run that went red can be repeated: `azctl test native --seed N`.
//! Where exactly the node is then in its work still differs from run to run; what is killed, in which part of
//! an upload and how long after it does not.

use std::time::Duration;

use azlin_proto::units::{ByteSize, Millis};
use serde::Serialize;

/// In which part of an upload the node dies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    /// The node has this many percent of the pack.
    InTheMiddle { percent: u64 },
    /// It has confirmed the bytes, and the client has not asked for the commit.
    BeforeTheCommit,
    /// It was asked for the commit, and its answer does not reach the client.
    BeforeTheAnswer,
}

/// Which node dies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Whom {
    /// The one that the client speaks with.
    ItsNode,
    /// The first of the two others, which hold a part of the pack too.
    OneOther,
    /// The second of them.
    TheOther,
}

/// When the killed node comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Back {
    /// At once, before the client goes on.
    AtOnce,
    /// Only after the client has finished with the two others.
    AfterTheClient,
}

/// One kill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Kill {
    /// Its number in the round, from 0. The pack and the head of this kill have the same number.
    pub number: u32,
    pub when: When,
    pub whom: Whom,
    pub back: Back,
    /// How long after the moment of `when` the signal is sent: the commit takes a few milliseconds, and
    /// some kills have to come before it is on disk, others after.
    pub wait_ms: Millis,
    /// About how long the pack is.
    pub bytes: ByteSize,
}

impl Kill {
    pub fn wait(&self) -> Duration {
        self.wait_ms.to_duration()
    }
}

/// The shortest and the longest pack. A pack holds at most 4 MiB, with its padding.
const SHORTEST: ByteSize = ByteSize::kb(600);
const LONGEST: ByteSize = ByteSize::kb(3_600);
/// The longest wait before a signal.
const LONGEST_WAIT: Millis = Millis::new(60);

/// The number from `least` to `most`, both included, that the run `seed` draws for `what` of its kill
/// `number`. A hash of the three, so one kill can be repeated without those before it.
pub fn draw(seed: u64, number: u32, what: &str, (least, most): (u64, u64)) -> u64 {
    let hash = blake3::Hasher::new_derive_key("azctl test native, plan of the kills")
        .update(&seed.to_le_bytes())
        .update(&number.to_le_bytes())
        .update(what.as_bytes())
        .finalize();
    let drawn = hash
        .as_bytes()
        .iter()
        .take(8)
        .fold(0, |sum, byte| sum << 8 | u64::from(*byte));
    least + drawn % (most - least + 1)
}

/// The plan of `kills` kills. Each part of an upload, each node and each way back comes in turn, so that a
/// plan of 18 and more has every combination.
pub fn plan(seed: u64, kills: u32) -> Vec<Kill> {
    (0..kills)
        .map(|number| {
            let when = match number % 3 {
                0 => When::InTheMiddle {
                    percent: draw(seed, number, "percent", (5, 95)),
                },
                1 => When::BeforeTheCommit,
                _ => When::BeforeTheAnswer,
            };
            let back = match (number / 3) % 2 {
                0 => Back::AtOnce,
                _ => Back::AfterTheClient,
            };
            let whom = match (number / 6) % 3 {
                0 | 1 => Whom::ItsNode,
                _ if draw(seed, number, "whom", (0, 1)) == 0 => Whom::OneOther,
                _ => Whom::TheOther,
            };
            Kill {
                number,
                when,
                whom,
                back,
                wait_ms: Millis::new(draw(seed, number, "wait", (0, LONGEST_WAIT.get()))),
                bytes: ByteSize::new(draw(seed, number, "bytes", (SHORTEST.get(), LONGEST.get()))),
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
