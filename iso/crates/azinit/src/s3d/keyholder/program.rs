//! `azinit keys`: the program that has the secret keys of a server.
//!
//! What it has: the seed, and a folder of its own on each disk. What it does not have: the network, and a right to any other file. It hears the
//! store on one line and the door on another one, and whatever comes there can be from a program that somebody took over. So each question is read
//! with a limit and a time, and the [`Keeper`] decides about it.
//!
//! When this program ends, init starts it again, and the store asks the same question once more. The numbers of the keys, the newest map and an
//! identity key that waits lie in its folders, so it goes on where it was. The open key of the group it opens anew.

use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use azlin_orders::Zeroizing;
use azlin_proto::keys::Seed;
use azlin_proto::node_toml::{MapToml, NodeToml};
use azlin_proto::placement::ServerId;
use serde::{Deserialize, Serialize};

use super::clock::OwnClock;
use super::keeper::Keeper;
use super::pins::{self, Before};
use super::words::{Question, QUESTION_MAX};
use crate::contract::exit::Fault;
use crate::contract::started::{LineName, Started};
use crate::s3d::map::MapState;
use crate::s3d::node_rows::line::Wires;
use crate::s3d::node_rows::talk::{self, Stream};

/// In so many folders the numbers of the keys lie at most. They have a few hundred bytes, and each new number is on all of these disks before
/// anybody goes by it.
pub const FOLDERS_MOST: usize = 4;
/// So many questions are answered at the same time. The store asks no more than that ([`super::way`]).
const AT_ONCE: usize = 32;
/// How long a question may take until it is there, and the answer until it is taken.
const WITHIN: Duration = Duration::from_secs(10);

/// What the program is started with.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeysSettings {
    /// The number of the server. It stands in the tag of its files.
    pub node_id: u64,
    pub seed: Seed,
    /// node.toml's `[map]`: the root key by which a signed map counts. The program takes it from init and not from the store.
    pub map: MapToml,
    /// One on each disk, [`FOLDERS_MOST`] at most. init has made them, and no other program can open one.
    pub folders: Vec<PathBuf>,
    pub proves: Proves,
    /// node.toml's `[dev] clock_offset_secs`. It is 0 in a build for servers.
    pub clock_offset_secs: i64,
}

/// To whom the program proves which server this is, besides the other servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Proves {
    /// To the clients of `azlin/1`. The door asks for it on a line of its own.
    ToClients,
    /// There is no door for `azlin/1` on this server.
    ToNoClient,
}

impl KeysSettings {
    /// The part of `node` for this program, which gets `folders`.
    #[must_use]
    pub fn of(node: &NodeToml, folders: Vec<PathBuf>) -> KeysSettings {
        let (dev, _) = crate::s3d::dev_knobs(node.dev.clone(), crate::s3d::BUILD);
        KeysSettings {
            node_id: node.node_id,
            seed: node.seed.clone(),
            map: node.map.clone(),
            folders,
            proves: match node.native {
                Some(_) => Proves::ToClients,
                None => Proves::ToNoClient,
            },
            clock_offset_secs: dev.clock_offset_secs,
        }
    }

    /// The keeper with these keys, on what its folders have.
    ///
    /// # Errors
    /// [`Fault::Environment`]: no folder can be read.
    pub fn keeper(&self) -> anyhow::Result<Keeper> {
        let me = ServerId::try_from(self.node_id).map_err(|_| {
            Fault::environment(format!(
                "the cluster map has no room for the number {} of this server",
                self.node_id
            ))
        })?;
        let (home, maps) = self.home()?;
        let (seed, places) = (self.seed.clone(), self.folders.clone());
        let clock = OwnClock::of_this_server();
        let keeper = Keeper::new(seed, me, &home, places, Arc::new(maps), clock);
        // With a file there the answer of the store changes nothing, so the numbers are open before the first question. A file that cannot be
        // looked at is one too
        let has_numbers = |folder: &PathBuf| match folder.join(pins::FILE).try_exists() {
            Ok(there) => there,
            Err(_) => true,
        };
        if self.folders.iter().any(has_numbers) {
            keeper.begin(Before::Known);
        }
        Ok(keeper)
    }

    /// The folder with the newest map, and that map. The other files of the keeper lie there too. An example: the disk with the newest one breaks.
    /// The next one has an older map or none, and the keeper then asks the store for the map that is in use.
    fn home(&self) -> anyhow::Result<(PathBuf, MapState)> {
        let mut newest: Option<(u64, PathBuf, MapState)> = None;
        let mut unread = Vec::new();
        for folder in &self.folders {
            let MapToml { root, cluster } = &self.map;
            let maps = MapState::load(cluster, *root, crate::s3d::BUILD, Some(folder.clone()));
            let bad = maps.unreadable_state();
            if !bad.is_empty() {
                let why = format!("{}: {}", folder.display(), bad.join("; "));
                crate::event!(
                    log::Level::Error,
                    "group_keys",
                    "the files of the program with the keys do not read, and it goes on with another disk: {why}"
                );
                unread.push(why);
                continue;
            }
            let number = maps.memory().map_or(0, |memory| memory.epoch);
            if newest.as_ref().is_none_or(|(best, ..)| number > *best) {
                newest = Some((number, folder.clone(), maps));
            }
        }
        match newest {
            Some((_, folder, maps)) => Ok((folder, maps)),
            None if unread.is_empty() => Err(Fault::environment(
                "no disk is there yet on which the numbers of the keys can lie",
            )),
            None => Err(Fault::environment(format!(
                "no folder of the program with the keys reads: {}",
                unread.join("; ")
            ))),
        }
    }
}

/// Answers every question whose connection `next` brings, until there is none any more.
///
/// # Errors
/// What `next` says.
pub async fn serve<N>(keeper: Arc<Keeper>, next: impl FnMut() -> N) -> io::Result<()>
where
    N: Future<Output = io::Result<Option<Box<dyn Stream>>>>,
{
    talk::each(AT_ONCE, next, |connection| {
        let keeper = Arc::clone(&keeper);
        async move {
            if let Err(why) = answer(keeper, connection).await {
                log::warn!(target: "azlin::keys", "a question of the store got no answer: {why}");
            }
        }
    })
    .await
}

/// The one question of a connection.
async fn answer(keeper: Arc<Keeper>, mut connection: Box<dyn Stream>) -> io::Result<()> {
    let late = |_| io::Error::new(io::ErrorKind::TimedOut, "it took longer than ten seconds");
    let question = talk::take::<Question>(&mut connection, QUESTION_MAX);
    let question = tokio::time::timeout(WITHIN, question)
        .await
        .map_err(late)??;
    // it waits for a disk, or for a signature
    let answer = tokio::task::spawn_blocking(move || question.answered_by(&keeper));
    let answer = answer.await.map_err(io::Error::other)?;
    // it can be a token, or the key of a block
    let answer = Zeroizing::new(answer?);
    let sent = talk::put_text(&mut connection, &answer);
    tokio::time::timeout(WITHIN, sent).await.map_err(late)?
}

/// The program, behind its locks. It ends when init says so.
///
/// # Errors
/// Its folders do not read, or a line is broken.
pub async fn main(started: Started<KeysSettings>) -> anyhow::Result<i32> {
    // `init` is the line to it, open for as long as this runs
    let Started {
        settings,
        locks,
        mut handed,
        init: _init,
    } = started;
    let prefix = format!("[n{} keys] ", settings.node_id);
    crate::util::logging::init(&prefix, log::LevelFilter::Info, true);
    log::info!(target: "azlin::locks", "{locks}");
    crate::util::set_clock_offset(settings.clock_offset_secs);
    let keeper = Arc::new(settings.keeper()?);
    #[cfg(target_os = "linux")]
    let _proves = match settings.proves {
        Proves::ToClients => {
            let line = handed.lines.take(LineName::Proofs);
            let line = line.ok_or_else(|| anyhow::anyhow!("init gave no line `proofs`"))?;
            let keys = crate::s3d::native::keys::OwnKeys::new(Arc::clone(keeper.links()));
            Some(crate::s3d::native::served::prove_for(line, keys)?)
        }
        Proves::ToNoClient => None,
    };
    let wires = Wires::of(&mut handed.lines, LineName::Keys)?;
    serve(keeper, || wires.next()).await?;
    Ok(0)
}

#[cfg(test)]
#[path = "program_test.rs"]
mod tests;
