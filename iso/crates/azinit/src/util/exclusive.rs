//! Single flight is a guard (ARCH28 RF25, AR1-4): work that must not overlap takes an
//! [`Exclusive`] BEFORE its slow checks and keeps the [`Running`] it gets for as long as the work
//! lasts, in the task that does it. The check and the record are one lock acquisition, so two
//! starts at once cannot both pass; the guard ends the run when it is dropped, so an error return,
//! a panic and a cancelled task all end it. Before, each place had its own idiom - a flag swapped
//! and cleared by hand (a panic left it set), a check and an insert apart (two starts both passed),
//! no guard at all - and every fix would have added a seventh.
//!
//! The guard owns its share of the table (an `Arc`), so it moves into a spawned task; the
//! cross-process form (a lock file) is `FileLock` in azctl.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// What runs for each key of one kind of work, and who started it (`W`: a name, or a typed holder
/// such as the disk a compaction is for).
#[derive(Debug)]
pub struct Exclusive<K: Ord + Clone, W = String> {
    held: Arc<Mutex<BTreeMap<K, W>>>,
}

impl<K: Ord + Clone, W> Default for Exclusive<K, W> {
    fn default() -> Self {
        Exclusive {
            held: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }
}

/// One run in progress: the key is free again when this is dropped, however the run ends.
#[must_use = "dropping it ends the run"]
#[derive(Debug)]
pub struct Running<K: Ord + Clone, W = String> {
    held: Arc<Mutex<BTreeMap<K, W>>>,
    key: K,
}

/// The refusal: the key is held, by `who`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlreadyRunning<W = String> {
    /// Whoever holds it, as it said when it began ("the daily job", the disk of a compaction).
    pub who: W,
}

impl<W: std::fmt::Display> std::fmt::Display for AlreadyRunning<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} is running", self.who)
    }
}

impl<K: Ord + Clone, W: Clone> Exclusive<K, W> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes `key` for `who`, or says who holds it. The check and the record are one step under
    /// one lock.
    ///
    /// # Errors
    ///
    /// [`AlreadyRunning`] with the holder when `key` is taken.
    pub fn begin(
        &self,
        key: K,
        who: impl Into<W>,
    ) -> Result<Running<K, W>, AlreadyRunning<W>> {
        let mut held = self.held.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(who) = held.get(&key) {
            return Err(AlreadyRunning { who: who.clone() });
        }
        held.insert(key.clone(), who.into());
        Ok(Running {
            held: self.held.clone(),
            key,
        })
    }

    /// Who holds `key` now, if anyone.
    pub fn holder(&self, key: &K) -> Option<W> {
        self.held
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(key)
            .cloned()
    }

    /// Whether `key` is held now.
    pub fn is_held(&self, key: &K) -> bool {
        self.holder(key).is_some()
    }
}

impl<K: Ord + Clone, W> Clone for Exclusive<K, W> {
    /// A handle on the same table: what one holds, the other sees held.
    fn clone(&self) -> Self {
        Exclusive {
            held: self.held.clone(),
        }
    }
}

impl<K: Ord + Clone, W> Running<K, W> {
    /// The key this run holds.
    pub fn key(&self) -> &K {
        &self.key
    }
}

impl<K: Ord + Clone, W> Drop for Running<K, W> {
    fn drop(&mut self) {
        // a poisoned table is still a table: the key must not stay held for a panic elsewhere
        self.held
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The check and the record are one step: of many threads that begin the same key at the same
    /// instant, exactly one gets it, and the others are told who.
    #[test]
    fn many_starts_at_once_get_one_run() {
        let all: Exclusive<()> = Exclusive::new();
        let barrier = Arc::new(std::sync::Barrier::new(8));
        let threads: Vec<_> = (0..8)
            .map(|n| {
                let (all, barrier) = (all.clone(), barrier.clone());
                std::thread::spawn(move || {
                    barrier.wait();
                    // kept alive until the thread ends, so a loser cannot win a second round
                    let r = all.begin((), format!("start {n}"));
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    r.map(|_| n).map_err(|e| e.who)
                })
            })
            .collect();
        let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        let won: Vec<_> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
        assert_eq!(won.len(), 1, "{results:?}");
        let who = format!("start {}", won[0]);
        for r in &results {
            if let Err(held_by) = r {
                assert_eq!(held_by, &who, "the refusal names the holder");
            }
        }
        assert!(!all.is_held(&()), "every guard is gone");
    }

    /// Different keys do not meet; dropping the guard frees the key; the refusal says who.
    #[test]
    fn a_key_is_held_until_its_guard_drops_and_other_keys_are_free() {
        let all: Exclusive<&'static str> = Exclusive::new();
        let a = all.begin("rows", "the daily job").unwrap();
        assert_eq!(a.key(), &"rows");
        assert_eq!(all.holder(&"rows").as_deref(), Some("the daily job"));
        let e = all.begin("rows", "the admin call").unwrap_err();
        assert_eq!(e.who, "the daily job");
        assert!(all.begin("rescan", "a rescan").is_ok(), "another key");
        drop(a);
        assert!(!all.is_held(&"rows"));
        assert!(all.begin("rows", "the admin call").is_ok());
    }

    /// A panic ends the run: the guard drops while the stack unwinds (the AtomicBool a task cleared
    /// at its end stayed set for good).
    #[test]
    fn a_panic_in_the_run_frees_the_key() {
        let all: Exclusive<u32> = Exclusive::new();
        let inner = all.clone();
        let result = std::thread::spawn(move || {
            let _run = inner.begin(7, "a doomed run").unwrap();
            panic!("the run failed");
        })
        .join();
        assert!(result.is_err());
        assert!(!all.is_held(&7), "the key stayed held after a panic");
        assert!(all.begin(7, "the next run").is_ok());
    }

    /// The guard moves into a spawned task and lives across its awaits: held while the task runs,
    /// free when it ends or is cancelled.
    #[tokio::test]
    async fn the_guard_lives_in_the_task_across_its_awaits() {
        let all: Exclusive<()> = Exclusive::new();
        let run = all.begin((), "a job").unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let _run = run;
            let _ = rx.await;
        });
        tokio::task::yield_now().await;
        assert!(all.is_held(&()), "held while the task waits");
        assert!(all.begin((), "a second").is_err());
        tx.send(()).unwrap();
        task.await.unwrap();
        assert!(!all.is_held(&()), "free when the task ended");
        // a cancelled task frees it too
        let run = all.begin((), "another job").unwrap();
        let task = tokio::spawn(async move {
            let _run = run;
            std::future::pending::<()>().await;
        });
        tokio::task::yield_now().await;
        assert!(all.is_held(&()));
        task.abort();
        let _ = task.await;
        assert!(!all.is_held(&()), "an aborted task kept the key");
    }
}
