//! The proof of which node this is, made by whoever has the keys. The door asks for it and sees only the signature.
//!
//! On a server that is the program beside the store with the keys (`keyholder::program`). A node of the local test cluster has no such
//! program, and proves itself in the store.

use std::sync::Arc;

use azlin_mesh::me::{Keys, Wanted};
use azlin_mesh::proof::{Part, CLIENT_NETWORK};
use azlin_mesh::{Id, NetworkKind};
use tokio::sync::Semaphore;

use super::between::{ExporterValue, NotProved, Prove};

/// How many proofs are made at the same time. One takes a processor about a millisecond, and each
/// stranger can ask for one.
const AT_A_TIME: usize = 4;
/// How many may wait for their turn: what the processors do in a second, more than any client waits for.
const WAITING: usize = 2048;

/// The proofs for clients, from the keys of this node.
#[derive(Clone)]
pub struct OwnKeys {
    keys: Arc<dyn Keys>,
    /// The client knows no other server, so the proof names this one in both places.
    id: Id,
    turns: Arc<Semaphore>,
    line: Arc<Semaphore>,
}

impl OwnKeys {
    #[must_use]
    pub fn new(keys: impl Keys + 'static) -> OwnKeys {
        OwnKeys {
            id: Id::of(&keys.public()),
            keys: Arc::new(keys),
            turns: Arc::new(Semaphore::new(AT_A_TIME)),
            line: Arc::new(Semaphore::new(WAITING)),
        }
    }
}

impl Prove for OwnKeys {
    async fn prove(&self, exporter: ExporterValue) -> Result<Vec<u8>, NotProved> {
        let _place = self.line.try_acquire().map_err(|_| NotProved::Busy)?;
        let turn = Arc::clone(&self.turns).acquire_owned().await;
        let turn = turn.map_err(|_| NotProved::Busy)?;
        let (keys, id) = (Arc::clone(&self.keys), self.id);
        // a signature with ML-DSA-87 is too long for a thread that serves connections
        let made = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            keys.prove(&Wanted {
                part: Part::ForClient,
                kind: NetworkKind::Storage,
                network: CLIENT_NETWORK,
                other: &id,
                exporter: &exporter,
            })
        });
        match made.await {
            Ok(Ok(proof)) => Ok(proof),
            Ok(Err(why)) => Err(NotProved::Failed(why.to_string())),
            Err(broken) => Err(NotProved::Failed(broken.to_string())),
        }
    }
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;
