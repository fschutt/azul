//! So many at the same time on the whole node, shared out among its customers.
//!
//! The rule: a customer may take one more place as long as he holds fewer than are free. Example with 8 places, and
//! customers who want as many as they can get:
//!
//! - One customer alone gets 4, and 4 stay free. Whoever comes next gets a place at once.
//! - With three of them each has 2 after a while, and 2 stay free.
//! - Whoever holds none gets the last free place. He is refused only when all are taken.
//!
//! So nobody has to say how many customers a node has, and a customer who is alone is not held to the share he would
//! have on a full node. It counts whose places they are and not over how many connections he asks: a second connection
//! brings him none.
//!
//! Some places are held for hours, a connection for example. There the first customer would keep his half for hours, so
//! he gets less from the start: [`Size::part`].

use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::oneshot;

/// So many wait in the line for each place there is. Whoever comes after them hears it at once.
const WAITING_FOR_EACH_PLACE: usize = 4;

/// How many places there are, and how many of them stay free for others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub all: NonZeroUsize,
    /// A customer takes one more only while `part` times what he holds is less than what is free. With 1 a single
    /// customer gets a half of the places, with 4 a fifth.
    pub part: NonZeroUsize,
}

impl Size {
    /// Whether somebody who holds `own` may have one more when `free` are free.
    const fn allows(self, own: usize, free: usize) -> bool {
        own.saturating_mul(self.part.get()) < free
    }

    /// The same rule for the line in front of the places.
    const fn lets_wait(self, own: usize, waiting: usize) -> bool {
        let line = self.all.get().saturating_mul(WAITING_FOR_EACH_PLACE);
        self.allows(own, line.saturating_sub(waiting))
    }
}

/// Why somebody gets no place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoPlace {
    /// He holds some already, and as many as he can have now. He gets the next one when one of them is free again.
    Share,
    /// All places are taken, and he holds none of them.
    Full,
}

/// Whoever places are counted for: an account, for example.
pub trait Customer: Clone + Eq + Hash + Send + Sync + 'static {}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Customer for K {}

/// The places of a node for one thing.
#[derive(Debug)]
pub struct Places<K: Customer> {
    inner: Arc<Inner<K>>,
}

/// One place. Free again when it is dropped, however the work ended.
#[derive(Debug)]
#[must_use = "whoever drops it at once has no place"]
pub struct Place<K: Customer> {
    who: K,
    of: Arc<Inner<K>>,
}

#[derive(Debug)]
struct Inner<K: Customer> {
    size: Size,
    now: Mutex<Now<K>>,
}

#[derive(Debug)]
struct Now<K: Customer> {
    taken: usize,
    /// Whoever holds none and waits for none has no entry.
    of: HashMap<K, Own>,
    /// In the order in which they came.
    line: BTreeMap<u64, Waiting<K>>,
    next_number: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Own {
    held: usize,
    waiting: usize,
}

#[derive(Debug)]
struct Waiting<K: Customer> {
    who: K,
    tell: oneshot::Sender<Place<K>>,
}

/// A number in the line. Dropping it leaves the line.
struct Number<'a, K: Customer> {
    number: u64,
    of: &'a Inner<K>,
}

/// What somebody gets who is ready to wait.
enum Queued<'a, K: Customer> {
    Place(Place<K>),
    Waits(Number<'a, K>, oneshot::Receiver<Place<K>>),
}

impl<K: Customer> Now<K> {
    fn own(&self, who: &K) -> Own {
        self.of.get(who).copied().unwrap_or_default()
    }

    /// Changes the numbers of one customer, and forgets him when both are zero.
    fn change(&mut self, who: &K, change: impl FnOnce(&mut Own)) {
        let mut own = self.own(who);
        change(&mut own);
        if own == Own::default() {
            self.of.remove(who);
        } else {
            self.of.insert(who.clone(), own);
        }
    }

    const fn free(&self, size: Size) -> usize {
        size.all.get().saturating_sub(self.taken)
    }

    /// Takes a place, if `who` may have one.
    fn take(&mut self, who: &K, size: Size) -> Result<(), NoPlace> {
        let held = self.own(who).held;
        if size.allows(held, self.free(size)) {
            self.taken = self.taken.saturating_add(1);
            self.change(who, |own| own.held = own.held.saturating_add(1));
            Ok(())
        } else if held == 0 {
            Err(NoPlace::Full)
        } else {
            Err(NoPlace::Share)
        }
    }

    /// Takes the places for all who can go on now, out of the line: first whoever holds the fewest, and among those
    /// whoever came first.
    fn go_on(&mut self, size: Size) -> Vec<Waiting<K>> {
        let mut go = Vec::new();
        loop {
            let free = self.free(size);
            let next = self
                .line
                .iter()
                .map(|(number, waiting)| (self.own(&waiting.who).held, *number))
                .min();
            // whoever holds the fewest may not: then nobody else may either
            let Some((_, number)) = next.filter(|(held, _)| size.allows(*held, free)) else {
                return go;
            };
            let Some(waiting) = self.line.remove(&number) else {
                return go;
            };
            self.taken = self.taken.saturating_add(1);
            self.change(&waiting.who, |own| {
                own.held = own.held.saturating_add(1);
                own.waiting = own.waiting.saturating_sub(1);
            });
            go.push(waiting);
        }
    }
}

impl<K: Customer> Inner<K> {
    /// The numbers are whole after every step, so they still hold when somebody panicked beside them.
    fn now(&self) -> MutexGuard<'_, Now<K>> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<K: Customer> Places<K> {
    #[must_use]
    pub fn new(size: Size) -> Places<K> {
        let now = Now {
            taken: 0,
            of: HashMap::new(),
            line: BTreeMap::new(),
            next_number: 0,
        };
        Places {
            inner: Arc::new(Inner {
                size,
                now: Mutex::new(now),
            }),
        }
    }

    /// A place for `who`, now or not at all.
    ///
    /// # Errors
    /// Why he gets none.
    pub fn take(&self, who: &K) -> Result<Place<K>, NoPlace> {
        // Nobody in the line is passed over: whoever waits there may not have a free place, and `who` may only have
        // one when he holds fewer.
        self.inner.now().take(who, self.inner.size)?;
        Ok(self.place(who))
    }

    /// A place for `who`, at the latest after `most`.
    ///
    /// # Errors
    /// The time is over, or too many wait already. The second one comes at once.
    pub async fn wait(&self, who: &K, most: Duration) -> Result<Place<K>, NoPlace> {
        let (number, comes) = match self.queue(who)? {
            Queued::Place(place) => return Ok(place),
            Queued::Waits(number, comes) => (number, comes),
        };
        let came = tokio::time::timeout(most, comes).await;
        drop(number);
        match came {
            Ok(Ok(place)) => Ok(place),
            // The time is over. A place that comes in this moment is dropped with `comes` and goes to the next one.
            Ok(Err(_)) | Err(_) => Err(self.why_none(who)),
        }
    }

    fn queue(&self, who: &K) -> Result<Queued<'_, K>, NoPlace> {
        let size = self.inner.size;
        let mut now = self.inner.now();
        let Err(why) = now.take(who, size) else {
            drop(now);
            return Ok(Queued::Place(self.place(who)));
        };
        if !size.lets_wait(now.own(who).waiting, now.line.len()) {
            return Err(why);
        }
        let number = now.next_number;
        now.next_number = number.wrapping_add(1);
        let (tell, comes) = oneshot::channel();
        let who = who.clone();
        now.change(&who, |own| own.waiting = own.waiting.saturating_add(1));
        now.line.insert(number, Waiting { who, tell });
        let number = Number {
            number,
            of: &self.inner,
        };
        Ok(Queued::Waits(number, comes))
    }

    fn place(&self, who: &K) -> Place<K> {
        Place {
            who: who.clone(),
            of: Arc::clone(&self.inner),
        }
    }

    fn why_none(&self, who: &K) -> NoPlace {
        if self.inner.now().own(who).held == 0 {
            NoPlace::Full
        } else {
            NoPlace::Share
        }
    }

    /// How many places are free now.
    #[must_use]
    pub fn free(&self) -> usize {
        self.inner.now().free(self.inner.size)
    }

    #[must_use]
    pub fn all(&self) -> usize {
        self.inner.size.all.get()
    }

    /// How many places `who` holds now.
    #[must_use]
    pub fn held_by(&self, who: &K) -> usize {
        self.inner.now().own(who).held
    }
}

impl<K: Customer> Drop for Place<K> {
    fn drop(&mut self) {
        let mut now = self.of.now();
        now.taken = now.taken.saturating_sub(1);
        now.change(&self.who, |own| own.held = own.held.saturating_sub(1));
        let go = now.go_on(self.of.size);
        drop(now);
        for Waiting { who, tell } in go {
            let place = Place {
                who,
                of: Arc::clone(&self.of),
            };
            // Whoever left in this moment does not take it. Then it is dropped here, and the next one goes on.
            drop(tell.send(place));
        }
    }
}

impl<K: Customer> Drop for Number<'_, K> {
    fn drop(&mut self) {
        let mut now = self.of.now();
        // whoever got his place is out of the line already
        if let Some(gone) = now.line.remove(&self.number) {
            now.change(&gone.who, |own| {
                own.waiting = own.waiting.saturating_sub(1);
            });
        }
    }
}

#[cfg(test)]
#[path = "places_test.rs"]
mod tests;
