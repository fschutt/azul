//! What the rest of the node asks about the keys of the metadata group.
//!
//! [`Keys`] has typed questions only: which key is open, write this credential, write this assertion, do this step for the group's keys.
//! It reads the rows that belong to a question, and whoever has the secret keys answers it ([`super::keeper`]).
//!
//! What it does for one credential:
//!
//! ```text
//!  open()        the rows of now ──► is the open key still the active one? ──► its id
//!  credential()  the id again ──► may it still sign by the numbers of the keeper? ──► signed
//! ```
//!
//! An example of the second line: key 5 is open, and the entry that revokes it is applied in the same second. The numbers were on the disk
//! before that entry counted, so key 5 signs nothing any more, whoever still asks for it.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use azlin_creds::{AssertionClaims, GrantClaims};
use azlin_proto::placement::ServerId;
use azlin_regbase::{LeaderTime, SignerId, SignerPublic, VoterId};
use azlin_registry::keys::{
    key_status, plan_rotation, KeyCmd, KeyStatus, Pinned, PlanError, RotationPlan,
};
use azlin_registry::{RegistryRead, StoreError};
use futures::future::BoxFuture;

use super::boxes::OpensBoxes as _;
use super::keeper::Keeper;
use super::way::Way;
use super::words::{
    AskNumbers, Asked, By, CatchUp, Disputed, IdentityToName, NoStep, Numbers, OpenKey, Rows, Says,
    Showed, SignAssertion, SignCredential, Step, TakeStep, WhoIsUnknown,
};
use super::{GROUP, RULES};
use crate::s3d::map::MapState;
use crate::s3d::meta::registry::issue::{NotSigned, Signs};
use crate::s3d::meta::registry::look::look;
use crate::s3d::meta::StateMachine;

/// The keys of the group on this server.
#[derive(Clone)]
pub struct Keys {
    way: Way,
    me: ServerId,
    maps: Arc<MapState>,
    sm: StateMachine,
    open: Arc<Mutex<Option<Open>>>,
    numbers: Arc<Mutex<Option<Told>>>,
}

/// The key that the keeper has opened, and the rows by which it did. While they stay as they are, it is not asked again.
struct Open {
    by: By,
    id: SignerId,
}

/// The numbers that the keeper has told, and the rows and the map that it looked at before.
struct Told {
    by: By,
    numbers: Numbers,
    at: Instant,
}

/// So long the numbers are not asked for again while the rows and the map stay as they are. Each client that says hello needs them.
const TOLD_FOR: Duration = Duration::from_secs(10);

impl Keys {
    /// `maps` are those of the store, and `sm` has the rows.
    #[must_use]
    pub fn new(way: Way, me: ServerId, maps: Arc<MapState>, sm: StateMachine) -> Keys {
        Keys {
            way,
            me,
            maps,
            sm,
            open: Arc::default(),
            numbers: Arc::default(),
        }
    }

    /// With the keeper in this process, for a test: `pins` are open already, and the clock is the one that the test sets.
    #[cfg(test)]
    pub(crate) fn with_clock(
        seed: &azlin_proto::keys::Seed,
        me: ServerId,
        home: &std::path::Path,
        pins: Arc<super::Pins>,
        maps: Arc<MapState>,
        sm: StateMachine,
        clock: super::clock::OwnClock,
    ) -> Keys {
        let keeper = Keeper::new(seed.clone(), me, home, Vec::new(), maps.clone(), clock);
        let way = Way::here(keeper.with_pins(pins), maps.clone());
        Keys::new(way, me, maps, sm)
    }

    /// What the leader has to do for the keys of the group at `now`. [`Keys::step`] does the parts of it that need a key.
    ///
    /// # Errors
    /// This server has no numbers, or the registry has not taken the newest map yet. Then it makes no key.
    pub async fn plan(&self, now: LeaderTime) -> Result<RotationPlan, NoStep> {
        let planned = self.with_numbers(move |view, pins| {
            match plan_rotation(&view, GROUP, now, &RULES, pins) {
                Ok(plan) => Ok(Ok(plan)),
                Err(PlanError::Store(why)) => Err(why),
                Err(why @ (PlanError::Pin(_) | PlanError::Anchors(_) | PlanError::Time)) => {
                    Ok(Err(NoStep::fault(why)))
                }
            }
        });
        planned.await?
    }

    /// What is wrong with the keys of the group, as this server sees it at `now`.
    ///
    /// # Errors
    /// This server's numbers are on no disk, or the database does not answer.
    pub async fn status(&self, now: LeaderTime) -> Result<KeyStatus, NoStep> {
        let me = VoterId::new(u64::from(self.me));
        self.with_numbers(move |view, pins| key_status(&view, GROUP, me, now, pins))
            .await
    }

    /// Runs `ask` with the rows about the keys from one state of the database, and with the numbers of the keys after a look at them and at
    /// the newest map. The rows are the keys, the voters and the anchors of the group, and no other ones.
    pub(super) async fn with_numbers<T: Send + 'static>(
        &self,
        ask: impl FnOnce(&dyn RegistryRead, &Pinned) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, NoStep> {
        let by = self.by().await?;
        let view = by.rows.view().map_err(NoStep::fault)?;
        let numbers = self.numbers_by(by).await?;
        ask(&view, &numbers.into()).map_err(NoStep::fault)
    }

    async fn numbers_by(&self, by: By) -> Result<Numbers, NoStep> {
        let told = || self.numbers.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(told) = &*told() {
            if told.by == by && told.at.elapsed() < TOLD_FOR {
                return Ok(told.numbers);
            }
        }
        let numbers = self.asked(AskNumbers { by: by.clone() }).await?;
        let at = Instant::now();
        *told() = Some(Told { by, numbers, at });
        Ok(numbers)
    }

    /// Writes the numbers of the keys once more where that failed before.
    pub async fn catch_up(&self) {
        if let Err(why) = self.way.asked(CatchUp {}).await {
            log::warn!(target: "azlin::group_keys", "the numbers of the group's keys were not looked after: {why}");
        }
    }

    /// One step, and the command that the leader logs. `now` is the leader's stamp.
    ///
    /// # Errors
    /// Nothing was made. The leader asks for a plan again at its next look.
    pub async fn step(&self, step: Step, now: LeaderTime) -> Result<KeyCmd, NoStep> {
        let by = self.by().await?;
        let made = self.way.asked(TakeStep { step, now, by }).await;
        Ok(made.map_err(NoStep::fault)??.0)
    }

    /// The public half of a new identity key for the operator, who signs a map that names it. It is the same one until it is in the
    /// registry.
    ///
    /// # Errors
    /// No key could be made or written down.
    pub async fn identity_to_name(&self) -> Result<SignerPublic, NoStep> {
        Ok(self.asked(IdentityToName {}).await?.0)
    }

    /// The public half of this server's box key, which another voter asks for before it seals a key of the group to this one.
    pub fn box_key(&self) -> String {
        self.way.public()
    }

    /// The other voters to which nothing can be sealed before they have shown their box key.
    ///
    /// # Errors
    /// The database does not answer.
    pub async fn to_ask(&self) -> Result<Vec<ServerId>, NoStep> {
        let by = self.by().await?;
        self.asked(WhoIsUnknown { by }).await
    }

    /// Keeps the box key that `server` has shown, when it is the one that the newest signed map names.
    ///
    /// # Errors
    /// It is not.
    pub async fn showed(&self, server: ServerId, key: String) -> Result<(), NoStep> {
        self.asked(Showed { server, key }).await
    }

    /// The maps of the store.
    pub(super) const fn maps(&self) -> &Arc<MapState> {
        &self.maps
    }

    /// Asks something that has a reason in words when it does not work.
    async fn asked<Q, T>(&self, asked: Q) -> Result<T, NoStep>
    where
        Q: Asked<Answer = Result<T, String>> + Clone + Send + 'static,
        T: Send + 'static,
        Keeper: Says<Q>,
    {
        let answer = self.way.asked(asked).await;
        answer.map_err(NoStep::fault)?.map_err(NoStep::Fault)
    }

    /// What the answers go by now: the rows of one state of the database, and the map in use.
    async fn by(&self) -> Result<By, NoStep> {
        // the map comes first: a newer one that comes in between is told with the next question
        let current = self.maps.current();
        let map = current.map(|current| current.memory.mark());
        let map = map.transpose().map_err(NoStep::fault)?;
        let disputed = match self.maps.dispute() {
            Some(_) => Disputed::Yes,
            None => Disputed::No,
        };
        let rows = look(&self.sm, |view| Rows::of(view)).await;
        Ok(By {
            rows: rows.map_err(NoStep::fault)?,
            map,
            disputed,
        })
    }

    /// The key that is active in the rows of now.
    pub(super) async fn active(&self) -> Result<SignerId, NotSigned> {
        let by = self.by().await;
        let by = by.map_err(|why| NotSigned::Fault(why.to_string()))?;
        if let Some(open) = &*self.opened() {
            if open.by == by {
                return Ok(open.id);
            }
        }
        self.open_by(by).await
    }

    fn opened(&self) -> std::sync::MutexGuard<'_, Option<Open>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn open_by(&self, by: By) -> Result<SignerId, NotSigned> {
        // whatever comes now, the old one does not count any more
        *self.opened() = None;
        let answer = self.way.asked(OpenKey { by: by.clone() }).await;
        let id = answer.map_err(no_answer)??.0;
        *self.opened() = Some(Open { by, id });
        Ok(id)
    }

    /// Has something signed by `key`.
    ///
    /// A keeper that has started anew has no open key. Then the same key is opened by the rows of now and asked once more. When the rows
    /// name another one meanwhile, the caller hears that.
    pub(super) async fn signed<Q, T>(&self, key: SignerId, asked: Q) -> Result<T, NotSigned>
    where
        Q: Asked<Answer = Result<T, NotSigned>> + Clone + Send + 'static,
        T: Send + 'static,
        Keeper: Says<Q>,
    {
        let first = self.way.asked(asked.clone()).await.map_err(no_answer)?;
        let was_open = self.opened().as_ref().is_some_and(|open| open.id == key);
        match first {
            Err(NotSigned::NoKey) if was_open => {
                *self.opened() = None;
                if self.active().await? != key {
                    return Err(NotSigned::AnotherKey);
                }
                self.way.asked(asked).await.map_err(no_answer)?
            }
            answer => answer,
        }
    }

    /// The way itself, for a test that looks at the keeper.
    #[cfg(test)]
    pub(super) const fn way(&self) -> &Way {
        &self.way
    }
}

fn no_answer(why: super::way::NoAnswer) -> NotSigned {
    NotSigned::Fault(why.to_string())
}

impl Signs for Keys {
    fn open(&self) -> BoxFuture<'_, Result<SignerId, NotSigned>> {
        Box::pin(self.active())
    }

    fn credential(
        &self,
        key: SignerId,
        facts: GrantClaims,
    ) -> BoxFuture<'_, Result<Vec<u8>, NotSigned>> {
        Box::pin(async move { Ok(self.signed(key, SignCredential { key, facts }).await?.0) })
    }

    fn assertion(
        &self,
        key: SignerId,
        facts: AssertionClaims,
    ) -> BoxFuture<'_, Result<Vec<u8>, NotSigned>> {
        Box::pin(async move { Ok(self.signed(key, SignAssertion { key, facts }).await?.0) })
    }
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;
