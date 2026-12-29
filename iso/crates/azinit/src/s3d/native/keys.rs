//! The proof of which node this is, made by the program that holds the keys. The door asks for it and sees
//! only the signature.

use std::sync::Arc;

use azlin_mesh::Me;
use tokio::sync::Semaphore;

use super::between::{NotProved, Prove, EXPORTER_BYTES};

/// How many proofs are made at the same time. One takes a processor about a millisecond, and each
/// stranger can ask for one.
const AT_A_TIME: usize = 4;
/// How many may wait for their turn: what the processors do in a second, more than any client waits for.
const WAITING: usize = 2048;

/// The keys of this node, in this program.
#[derive(Clone)]
pub struct OwnKeys {
    me: Arc<Me>,
    turns: Arc<Semaphore>,
    line: Arc<Semaphore>,
}

impl OwnKeys {
    #[must_use]
    pub fn new(me: Arc<Me>) -> OwnKeys {
        OwnKeys {
            me,
            turns: Arc::new(Semaphore::new(AT_A_TIME)),
            line: Arc::new(Semaphore::new(WAITING)),
        }
    }
}

impl Prove for OwnKeys {
    async fn prove(&self, exporter: [u8; EXPORTER_BYTES]) -> Result<Vec<u8>, NotProved> {
        let _place = self.line.try_acquire().map_err(|_| NotProved::Busy)?;
        let turn = Arc::clone(&self.turns).acquire_owned().await;
        let turn = turn.map_err(|_| NotProved::Busy)?;
        let me = Arc::clone(&self.me);
        // a signature with ML-DSA-87 is too long for a thread that serves connections
        let made = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            me.prove_to_client(&exporter)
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
