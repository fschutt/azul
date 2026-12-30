//! A loop of the node that a test turns: its wait lets it through once each time the test says so.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

pub(crate) struct Turns {
    go: tokio::sync::Semaphore,
    /// How many times the loop reached its wait.
    waits: AtomicU64,
    /// How many turns the test asked for.
    asked: AtomicU64,
}

impl Default for Turns {
    fn default() -> Turns {
        Turns {
            go: tokio::sync::Semaphore::new(0),
            waits: AtomicU64::new(0),
            asked: AtomicU64::new(0),
        }
    }
}

impl Turns {
    /// What the loop waits for.
    pub async fn wait(&self) {
        self.waits.fetch_add(1, Ordering::SeqCst);
        if let Ok(permit) = self.go.acquire().await {
            permit.forget();
        }
    }

    /// Lets the loop turn once. When this returns the loop waits again, so what the turn did is done.
    pub async fn one(&self) {
        let turn = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
        self.go.add_permits(1);
        let back = async {
            while self.waits.load(Ordering::SeqCst) < turn + 1 {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(300), back)
            .await
            .expect("the loop did not come back to its wait");
    }
}
