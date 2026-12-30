//! The way of the store to whoever has the secret keys of this server.
//!
//! ```text
//!  a server          store ══ line `keys` ══► azinit keys, which has the seed ([`super::program`])
//!  a computer that   store ──────────────────► the [`Keeper`] in the same process: there is no init there, and nobody to lock out
//!  runs a test
//! ```
//!
//! [`Way::ask`] is the same for both. What the keeper wants to know first ([`First`]) it is told here, so the rest of the store never
//! hears of it: the map that is in use, and that this server took part before.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use azlin_mesh::{NetworkKind, NotProved, VerifyKeys, Wanted};
use azlin_proto::keys::BoxKey;
use azlin_proto::placement::endpoints::DatabaseList;
use azlin_proto::placement::sign::KeyRow;
use azlin_proto::Secret;
use azlin_registry::keys::KeyRows;
use azlin_registry::rows::KeyEpochRow;
use tokio::runtime::{Handle, RuntimeFlavor};
use tokio::sync::Semaphore;

use super::boxes::OpensBoxes;
use super::far::{self, Connects};
use super::keeper::Keeper;
use super::pins::{Before, NotKept, Remembers};
use super::words::{
    all_of, AskPublic, Asked, Begin, First, LinkEnd, OpenBlockKey, OpenDatabases, OpenToken,
    ProveLink, PublicKeys, Raise, Says, TakeMap,
};
use crate::s3d::cluster::net::NETWORK;
use crate::s3d::map::MapState;
use crate::s3d::node_rows::places::{Change, First as Knocks};

/// So long a question waits for its answer. init starts a program that has ended within a second or two.
const PATIENCE: Duration = Duration::from_secs(5);
/// So long the first questions wait. On a slow computer the other program may still be closing its locks.
const AT_THE_START: Duration = Duration::from_secs(120);
/// So long the state machine waits for the numbers. When it gives up, it stops before the entry and tries it again later.
const FOR_THE_NUMBERS: Duration = Duration::from_secs(60);
/// So many questions of [`Way::asked`] wait at the same time. Each holds a thread, and the disks need threads of the same kind.
const AT_ONCE: usize = 32;
/// So many opened block keys are kept: a cluster has a few blocks.
const BLOCK_KEYS: usize = 256;

/// The keeper gave no answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the program with the keys of this server gives no answer: {0}")]
pub struct NoAnswer(String);

impl NoAnswer {
    pub(super) fn because(why: impl std::fmt::Display) -> NoAnswer {
        NoAnswer(why.to_string())
    }
}

/// The way to the keeper. A copy of it is the same way.
#[derive(Clone)]
pub struct Way(Arc<Inner>);

struct Inner {
    whom: Whom,
    /// Those of the store.
    maps: Arc<MapState>,
    /// The public halves do not change while the server runs.
    public: PublicKeys,
    turns: Semaphore,
    /// The block keys that were opened already, by the text in which they were sealed. The store looks for them at every poll, and it goes
    /// on with the keys that it has when the other program is away for a moment.
    blocks: Mutex<HashMap<String, BoxKey>>,
    /// The rows of the newest [`Raise`] that was answered with yes. Most entries of the registry do not change a key, and those ask no
    /// second time.
    raised: Mutex<Option<Vec<KeyEpochRow>>>,
}

/// Where the keeper is.
enum Whom {
    Here(Box<Keeper>),
    There(Box<dyn Connects>),
}

/// Runs `work`, which waits for another program or for a disk, so that the other tasks of this runtime go on meanwhile.
fn waiting<T>(work: impl FnOnce() -> T) -> T {
    let runtime = Handle::try_current();
    match runtime.map(|runtime| runtime.runtime_flavor()) {
        Ok(RuntimeFlavor::MultiThread) => tokio::task::block_in_place(work),
        // a test with one thread, or a thread without a runtime
        Ok(_) | Err(_) => work(),
    }
}

impl Way {
    /// The keeper in this process.
    #[must_use]
    pub fn here(keeper: Keeper, maps: Arc<MapState>) -> Way {
        let public = keeper.public();
        Way::of(Whom::Here(Box::new(keeper)), maps, public)
    }

    /// The keeper at the other end of the line. It is asked for the public keys at once, so a server without it does not start.
    ///
    /// # Errors
    /// It gives no answer.
    pub fn there(connects: impl Connects, maps: Arc<MapState>) -> Result<Way, NoAnswer> {
        let until = Instant::now() + AT_THE_START;
        let public = waiting(|| far::ask(&connects, AskPublic {}, until))?;
        let public = public.map_err(needs)?;
        Ok(Way::of(Whom::There(Box::new(connects)), maps, public))
    }

    fn of(whom: Whom, maps: Arc<MapState>, public: PublicKeys) -> Way {
        Way(Arc::new(Inner {
            whom,
            maps,
            public,
            turns: Semaphore::new(AT_ONCE),
            blocks: Mutex::default(),
            raised: Mutex::default(),
        }))
    }

    /// Says whether this server took part in the cluster before this start. The store does it once, before its first question about the
    /// keys of the group.
    ///
    /// # Errors
    /// No answer.
    pub fn begin(&self, before: Before) -> Result<(), NoAnswer> {
        self.ask_for(Begin { before }, AT_THE_START)
    }

    /// Asks, and waits for the answer on this thread.
    ///
    /// # Errors
    /// No answer.
    pub fn ask<Q>(&self, asked: Q) -> Result<Q::Answer, NoAnswer>
    where
        Q: Asked + Clone,
        Keeper: Says<Q>,
    {
        self.ask_for(asked, PATIENCE)
    }

    /// The same for a caller that goes on with other things meanwhile.
    ///
    /// # Errors
    /// No answer.
    pub async fn asked<Q>(&self, asked: Q) -> Result<Q::Answer, NoAnswer>
    where
        Q: Asked + Clone + Send + 'static,
        Q::Answer: Send + 'static,
        Keeper: Says<Q>,
    {
        let _turn = self.0.turns.acquire().await.map_err(NoAnswer::because)?;
        let way = self.clone();
        let answer = tokio::task::spawn_blocking(move || way.ask(asked)).await;
        answer.map_err(NoAnswer::because)?
    }

    fn ask_for<Q>(&self, asked: Q, patience: Duration) -> Result<Q::Answer, NoAnswer>
    where
        Q: Asked + Clone,
        Keeper: Says<Q>,
    {
        waiting(|| {
            let until = Instant::now() + patience;
            let mut told = Vec::new();
            loop {
                let first = match self.once(asked.clone(), until)? {
                    Ok(answer) => return Ok(answer),
                    Err(first) if told.contains(&first) => return Err(needs(first)),
                    Err(first) => first,
                };
                told.push(first);
                self.tell(first, until)?;
            }
        })
    }

    fn once<Q>(&self, asked: Q, until: Instant) -> Result<Result<Q::Answer, First>, NoAnswer>
    where
        Q: Asked,
        Keeper: Says<Q>,
    {
        match &self.0.whom {
            Whom::Here(keeper) => Ok(keeper.says(asked)),
            Whom::There(connects) => far::ask(&**connects, asked, until),
        }
    }

    /// Tells the keeper what it wants to know first.
    fn tell(&self, first: First, until: Instant) -> Result<(), NoAnswer> {
        match first {
            // the store has said at its start whether this server is new. A keeper that knows nothing now had its numbers and lost them
            First::Begin => {
                let before = Before::Known;
                self.once(Begin { before }, until)?.map_err(needs)
            }
            First::Map => {
                let current = self.0.maps.current();
                let current = current.ok_or_else(|| needs(first))?;
                let shown = TakeMap {
                    keys: self.0.maps.key_rows(),
                    row: current.row.clone(),
                };
                let taken = self.once(shown, until)?.map_err(needs)?;
                taken.map_err(NoAnswer::because)
            }
        }
    }

    /// The change to the databases of `list`, with the tokens in it opened by the keeper. It waits for the answer on this thread.
    ///
    /// # Errors
    /// The list is not signed for this server, a token in it does not open, or there is no answer.
    pub fn change_to(
        &self,
        list: &DatabaseList,
        keys: Vec<KeyRow>,
        first: Knocks,
    ) -> Result<Change, String> {
        let list = list.signed().clone();
        let asked = OpenDatabases { keys, list, first };
        self.ask(asked).map_err(|why| why.to_string())?
    }

    /// What proves to the other servers which server this is.
    #[must_use]
    pub fn links(&self) -> Links {
        Links(self.clone())
    }

    /// The keeper itself, for a test in the same process.
    #[cfg(test)]
    pub(super) fn keeper(&self) -> &Keeper {
        match &self.0.whom {
            Whom::Here(keeper) => keeper,
            Whom::There(_) => panic!("the keeper of this test is another program"),
        }
    }
}

fn needs(first: First) -> NoAnswer {
    NoAnswer::because(format!("it needs to know {first}"))
}

impl Remembers for Way {
    fn remember(&self, rows: &KeyRows) -> Result<(), NotKept> {
        let keys = all_of(rows);
        // one at a time: the numbers of the older rows are never the last ones that are written down here
        let mut raised = self.0.raised.lock().unwrap_or_else(PoisonError::into_inner);
        if raised.as_ref() == Some(&keys) {
            return Ok(());
        }
        let asked = Raise { keys: keys.clone() };
        self.ask_for(asked, FOR_THE_NUMBERS)
            .map_err(NotKept::because)??;
        *raised = Some(keys);
        Ok(())
    }
}

impl OpensBoxes for Way {
    fn public(&self) -> String {
        self.0.public.sealed_to.clone()
    }

    fn block_key(&self, sealed: &str) -> Result<BoxKey, String> {
        let kept = |blocks: &HashMap<String, BoxKey>| blocks.get(sealed).cloned();
        let blocks = || self.0.blocks.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(key) = kept(&blocks()) {
            return Ok(key);
        }
        let asked = OpenBlockKey {
            sealed: sealed.to_string(),
        };
        let key = self.ask(asked).map_err(|why| why.to_string())??.0;
        let mut blocks = blocks();
        if blocks.len() >= BLOCK_KEYS {
            blocks.clear();
        }
        blocks.insert(sealed.to_string(), key.clone());
        Ok(key)
    }

    fn token(&self, sealed: &str) -> Result<Secret<String>, String> {
        let asked = OpenToken {
            sealed: sealed.to_string(),
        };
        let token = self.ask(asked).map_err(|why| why.to_string())??;
        Ok(token.0)
    }
}

/// Proves to the other servers of the cluster which server this is.
pub struct Links(Way);

impl azlin_mesh::Keys for Links {
    fn public(&self) -> VerifyKeys {
        self.0 .0.public.links.clone()
    }

    fn prove(&self, wanted: &Wanted<'_>) -> Result<Vec<u8>, NotProved> {
        let no = |why: &str| Err(NotProved::NoAnswer(why.to_string()));
        if let Whom::Here(keeper) = &self.0 .0.whom {
            return keeper.links().prove(wanted);
        }
        let end = match wanted.part {
            azlin_mesh::proof::Part::Caller => LinkEnd::Caller,
            azlin_mesh::proof::Part::Answerer => LinkEnd::Answerer,
            azlin_mesh::proof::Part::ForClient => {
                return no("the door asks for the proofs for clients itself")
            }
        };
        if wanted.kind != NetworkKind::Storage || wanted.network != NETWORK {
            return no("this server proves itself in the network of the storage alone");
        }
        let asked = ProveLink {
            end,
            other: *wanted.other,
            exporter: wanted.exporter.to_vec(),
        };
        match self.0.ask(asked) {
            Ok(Ok(proof)) => Ok(proof.0),
            Ok(Err(why)) => no(&why),
            Err(why) => no(&why.to_string()),
        }
    }
}

#[cfg(test)]
#[path = "way_test.rs"]
mod tests;
