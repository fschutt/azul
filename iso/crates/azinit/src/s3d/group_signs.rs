//! What the metadata group signs for the devices: how far a list goes, and what time it is.
//!
//! ```text
//!  a new laptop: "which files has this folder?"
//!  the server:   "none", and the head of the space, signed by the group two minutes ago
//! ```
//!
//! Without the signature the laptop would have only the word of one server, and that server could hide the files.
//!
//! Two things keep the work small. A signed head is given out again as long as it is young, the list has not moved, and the key
//! that signed it is the one of now: when somebody takes a key back, no server gives out what it signed. And one signature gives
//! the time to everybody who asked while the last one was made: the group signs a tree over the questions, and each device gets the
//! way from its question to the root.

use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use azlin_chain::{
    Signed, SignedEnds, SignedTime, SpaceHead, TeamHead, TimeAnswer, TimeQuestion, TimeQuestions,
};
use azlin_known::{Read, Why};
use azlin_regbase::{AccountId, LeaderTime, MetaGroupId, SignerId, SpaceId};
use tokio::sync::oneshot::{self, error::TryRecvError};

use super::keyholder::Keys;
use super::meta::registry::issue::{NotSigned, Signs as _};

/// How long a signed head is given out again. A device takes none that is older than ten minutes.
const YOUNG: Duration = Duration::from_secs(180);

/// The most heads of one kind that are kept. One has about 5,000 bytes.
const HEADS_MOST: usize = 2_000;

/// The most logs that all kept tables have together. A log has 84 bytes in a table and as many in the signed text, so the tables
/// take at most 34 MB. The longest one has a quarter of that.
const ENDS_MOST: usize = 200_000;

/// The most questions for the time that wait at a time.
const QUESTIONS_MOST: usize = 10_000;

/// A document about a list, without the time at which it was signed.
trait Head: Clone {
    /// Which list it is about.
    type Of: Copy + Eq + Hash;

    fn of(&self) -> Self::Of;

    fn signed_at(&self) -> LeaderTime;

    /// Whether both say the same of their list.
    fn says_the_same(&self, other: &Self) -> bool;

    /// How much of the memory it takes. All heads have the same length, and a table is as long as the space has logs.
    fn weight(&self) -> usize {
        1
    }
}

impl Head for SpaceHead {
    type Of = (AccountId, SpaceId);

    fn of(&self) -> (AccountId, SpaceId) {
        (self.account, self.space)
    }

    fn signed_at(&self) -> LeaderTime {
        self.signed
    }

    fn says_the_same(&self, other: &SpaceHead) -> bool {
        let signed = self.signed;
        *self == SpaceHead { signed, ..*other }
    }
}

impl Head for TeamHead {
    type Of = AccountId;

    fn of(&self) -> AccountId {
        self.account
    }

    fn signed_at(&self) -> LeaderTime {
        self.signed
    }

    fn says_the_same(&self, other: &TeamHead) -> bool {
        let signed = self.signed;
        *self == TeamHead { signed, ..*other }
    }
}

impl Head for SignedEnds {
    type Of = (AccountId, SpaceId);

    fn of(&self) -> (AccountId, SpaceId) {
        (self.account, self.space)
    }

    fn signed_at(&self) -> LeaderTime {
        self.at
    }

    fn says_the_same(&self, other: &SignedEnds) -> bool {
        self.of() == other.of() && self.ends == other.ends
    }

    fn weight(&self) -> usize {
        self.ends.len().max(1)
    }
}

/// The signed heads of one kind.
struct Kept<T: Head> {
    heads: Mutex<HashMap<T::Of, (T, Signed<T>)>>,
    /// How much all of them may weigh together ([`Head::weight`]).
    most: usize,
}

impl<T: Head> Kept<T>
where
    Signed<T>: Clone,
{
    fn new(most: usize) -> Kept<T> {
        Kept {
            heads: Mutex::new(HashMap::new()),
            most,
        }
    }

    /// The signed head that says what `head` says, when there is a young one that `key` has signed. `head` has the time of now, and
    /// `key` is the one that signs now.
    fn find(&self, head: &T, key: SignerId) -> Option<Signed<T>> {
        let kept = held(&self.heads);
        let (says, signed) = kept.get(&head.of())?;
        let counts = is_young(says, head.signed_at()) && signed.signer() == key;
        (counts && says.says_the_same(head)).then(|| signed.clone())
    }

    fn keep(&self, head: T, signed: Signed<T>) {
        let mut kept = held(&self.heads);
        // the head of before says nothing any more
        kept.remove(&head.of());
        let room = self.most.saturating_sub(head.weight());
        let is_full = |kept: &HashMap<T::Of, (T, Signed<T>)>| {
            let weights = kept.values().map(|(says, _)| says.weight());
            weights.sum::<usize>() > room
        };
        if is_full(&kept) {
            kept.retain(|_, (says, _)| is_young(says, head.signed_at()));
        }
        if is_full(&kept) {
            // each of them can be signed again
            kept.clear();
        }
        kept.insert(head.of(), (head, signed));
    }
}

fn is_young(says: &impl Head, now: LeaderTime) -> bool {
    // a time that is ahead of now is no young one: the clock of this server was set back
    now.as_secs()
        .checked_sub(says.signed_at().as_secs())
        .is_some_and(|age| age < YOUNG.as_secs())
}

/// Somebody who waits for the time.
struct Asks {
    question: TimeQuestion,
    answer: oneshot::Sender<TimeAnswer>,
}

/// The signatures of the group, for the questions of this server.
pub struct GroupSigns {
    keys: Keys,
    spaces: Kept<SpaceHead>,
    teams: Kept<TeamHead>,
    ends: Kept<SignedEnds>,
    waiting: Mutex<Vec<Asks>>,
    /// One signature for the time at a time. The questions that come meanwhile share the next one.
    one_at_a_time: tokio::sync::Mutex<()>,
}

impl GroupSigns {
    #[must_use]
    pub fn new(keys: Keys) -> GroupSigns {
        GroupSigns {
            keys,
            spaces: Kept::new(HEADS_MOST),
            teams: Kept::new(HEADS_MOST),
            ends: Kept::new(ENDS_MOST),
            waiting: Mutex::new(Vec::new()),
            one_at_a_time: tokio::sync::Mutex::new(()),
        }
    }

    /// The signed head of a space. `head` was read from the rows of now.
    pub async fn space_head(&self, head: SpaceHead) -> Read<Signed<SpaceHead>> {
        let signed = match self.keys.open().await {
            Ok(key) => match self.spaces.find(&head, key) {
                Some(signed) => return Read::Known(signed),
                None => self.keys.space_head(head).await,
            },
            Err(why) => Err(why),
        };
        known(signed, |signed| self.spaces.keep(head, signed))
    }

    /// The signed head of a team log. `head` was read from the rows of now.
    pub async fn team_head(&self, head: TeamHead) -> Read<Signed<TeamHead>> {
        let signed = match self.keys.open().await {
            Ok(key) => match self.teams.find(&head, key) {
                Some(signed) => return Read::Known(signed),
                None => self.keys.team_head(head).await,
            },
            Err(why) => Err(why),
        };
        known(signed, |signed| self.teams.keep(head, signed))
    }

    /// The signed table of the ends of the logs of a space. It was read from the rows of now.
    ///
    /// Everybody who reads in a space may ask for it, a guest too, and an account gets only so many signatures in an hour. So
    /// the same table is given out again: otherwise one guest could ask until the owner gets no signature any more.
    pub async fn log_ends(&self, table: SignedEnds) -> Read<Signed<SignedEnds>> {
        let signed = match self.keys.open().await {
            Ok(key) => match self.ends.find(&table, key) {
                Some(signed) => return Read::Known(signed),
                None => self.keys.log_ends(table.clone()).await,
            },
            Err(why) => Err(why),
        };
        known(signed, |signed| self.ends.keep(table, signed))
    }

    /// The time for this question. `now` asks the leader of the group for his clock.
    ///
    /// Whoever has the turn signs for all that wait by then, and the others find their answer when the turn comes to them.
    /// So nobody hangs on somebody who no longer waits: a verb that took too long is dropped, also in the middle of this.
    pub async fn time<F>(
        &self,
        question: TimeQuestion,
        now: impl FnOnce() -> F + Send,
    ) -> Read<TimeAnswer>
    where
        F: Future<Output = Read<LeaderTime>> + Send,
    {
        let (answer, mut hears) = oneshot::channel();
        {
            let mut waiting = held(&self.waiting);
            if waiting.len() >= QUESTIONS_MOST {
                waiting.retain(|asks| !asks.answer.is_closed());
            }
            if waiting.len() >= QUESTIONS_MOST {
                return Read::NotKnown(Why::NoAnswer);
            }
            waiting.push(Asks { question, answer });
        }
        let _turn = self.one_at_a_time.lock().await;
        match hears.try_recv() {
            Ok(answer) => return Read::Known(answer),
            // somebody signed for this question and could not
            Err(TryRecvError::Closed) => return Read::NotKnown(Why::NoAnswer),
            Err(TryRecvError::Empty) => {}
        }
        // whoever came until this moment is in the tree, and whoever comes later begins the next one
        let all = std::mem::take(&mut *held(&self.waiting));
        self.sign_time(all, now().await).await;
        hears
            .try_recv()
            .map_or(Read::NotKnown(Why::NoAnswer), Read::Known)
    }

    /// Answers everybody in `all`. Whoever gets nothing hears that by the end of his channel.
    async fn sign_time(&self, all: Vec<Asks>, now: Read<LeaderTime>) {
        let Read::Known(now) = now else {
            return;
        };
        // somebody who has left needs no place in the tree
        let all: Vec<Asks> = all
            .into_iter()
            .filter(|asks| !asks.answer.is_closed())
            .collect();
        let answers = match self
            .answers(all.iter().map(|asks| &asks.question), now)
            .await
        {
            Ok(answers) => answers,
            Err(why) => {
                log::info!(target: "azlin::group_keys", "nobody gets the time now: {why}");
                return;
            }
        };
        for (asks, answer) in all.into_iter().zip(answers) {
            // drop: he left while it was signed
            let _ = asks.answer.send(answer);
        }
    }

    async fn answers<'a>(
        &self,
        questions: impl IntoIterator<Item = &'a TimeQuestion>,
        now: LeaderTime,
    ) -> Result<Vec<TimeAnswer>, NotSigned> {
        let fault = |why: azlin_chain::NoTime| NotSigned::Fault(why.to_string());
        let questions = TimeQuestions::new(questions).map_err(fault)?;
        let says: SignedTime = questions.time(MetaGroupId::FIRST, now);
        let signed = self.keys.signed_time(says).await?;
        questions.answers(&signed).map_err(fault)
    }
}

fn known<T: Clone>(signed: Result<T, NotSigned>, keep: impl FnOnce(T)) -> Read<T> {
    match signed {
        Ok(signed) => {
            keep(signed.clone());
            Read::Known(signed)
        }
        Err(why) => {
            log::info!(target: "azlin::group_keys", "a head was not signed: {why}");
            Read::NotKnown(Why::NoAnswer)
        }
    }
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[path = "group_signs_test.rs"]
mod tests;
